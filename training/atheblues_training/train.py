# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import fcntl
import hashlib
import json
import os
import platform
import sys
import tempfile
from pathlib import Path

import torch
from safetensors.torch import save
from torch.utils.data import DataLoader, Subset

from .data import Frames
from .evaluate import evaluate
from .model import Segmenter


def sha256_file(path):
    digest = hashlib.sha256()
    with Path(path).open("rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def dataset_provenance(root):
    root = Path(root)
    digest = hashlib.sha256()
    for name in ("dataset.json", "samples.jsonl"):
        content = (root / name).read_bytes()
        digest.update(name.encode("utf-8") + b"\0" + content)
    metadata = json.loads((root / "dataset.json").read_text(encoding="utf-8"))
    return {
        "sha256": digest.hexdigest(),
        "schema": metadata["schema"],
        "generator_version": metadata.get("generator_version"),
        "generator_commit": metadata.get("generator_commit"),
        "options": metadata.get("options"),
        "counts": metadata.get("counts"),
    }


def publish_checkpoint(checkpoint, manifest_path, weights, manifest):
    with tempfile.TemporaryDirectory(prefix=f".{checkpoint.name}.", dir=checkpoint.parent) as staging:
        staged_checkpoint = Path(staging) / checkpoint.name
        with staged_checkpoint.open("xb") as file:
            file.write(weights)
            file.flush()
            os.fsync(file.fileno())
        manifest["weights_sha256"] = sha256_file(staged_checkpoint)
        staged_manifest = Path(staging) / manifest_path.name
        with staged_manifest.open("x", encoding="utf-8") as file:
            json.dump(manifest, file, indent=2, sort_keys=True)
            file.write("\n")
            file.flush()
            os.fsync(file.fileno())
        manifest_published = False
        try:
            os.link(staged_manifest, manifest_path)
            manifest_published = True
            os.link(staged_checkpoint, checkpoint)
        except OSError:
            if manifest_published:
                manifest_path.unlink(missing_ok=True)
            raise


def train_checkpoint(args, checkpoint, parser):
    if checkpoint.exists():
        parser.error("Checkpoint already exists; choose a new path or remove the old checkpoint")
    manifest_path = Path(str(checkpoint) + ".manifest.json")
    if manifest_path.exists():
        try:
            orphan = json.loads(manifest_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            parser.error("Checkpoint manifest already exists and is not a recoverable orphan")
        if isinstance(orphan, dict) and orphan.get("schema") == 1 and orphan.get("weights") == checkpoint.name:
            manifest_path.unlink()
        else:
            parser.error("Checkpoint manifest already exists")
    torch.set_num_threads(1)
    torch.manual_seed(args.seed)
    torch.use_deterministic_algorithms(True)
    size = (args.width, args.height)
    train = Frames(args.dataset, "train", size, augment=not args.overfit)
    validation = Frames(args.dataset, "val", size)
    if args.overfit:
        train = Subset(train, range(min(args.overfit, len(train))))
        validation = train
    batches = DataLoader(train, batch_size=args.batch_size, num_workers=args.workers, shuffle=True,
                         generator=torch.Generator().manual_seed(args.seed))
    val_batches = DataLoader(validation, batch_size=args.batch_size, num_workers=args.workers)
    model = Segmenter(args.channels).to(args.device)
    optimizer = torch.optim.Adam(model.parameters(), lr=0.003)
    criterion = torch.nn.CrossEntropyLoss(weight=torch.tensor([1.0, 5.0], device=args.device), ignore_index=255)
    final_scores = None
    for epoch in range(args.epochs):
        model.train()
        total = 0.0
        for x, y in batches:
            optimizer.zero_grad()
            loss = criterion(model(x.to(args.device)), y.to(args.device))
            loss.backward()
            optimizer.step()
            total += loss.item() * len(x)
        scores = evaluate(model, val_batches, args.device)
        final_scores = scores
        print(json.dumps({"epoch": epoch + 1, "train_samples": len(train), "loss": total / len(train),
                          "evaluation": "training_subset" if args.overfit else "validation", **scores}))
    state = {key: value.detach().cpu().contiguous() for key, value in model.state_dict().items()}
    metadata = {
        "model_manifest_schema": "1",
        "model_version": "segmenter-v1",
        "architecture": "Segmenter",
        "channels": str(args.channels),
        "width": str(args.width),
        "height": str(args.height),
        "class_ids": "[0,1]",
        "normalization": "rgb8_divide_by_255",
        "letterbox": "fit_bilinear_fill_115_centered",
        "seed": str(args.seed),
        "epochs": str(args.epochs),
        "batch_size": str(args.batch_size),
        "workers": str(args.workers),
    }
    weights = save(state, metadata=metadata)
    manifest = {
        "schema": 1,
        "model_version": "segmenter-v1",
        "weights": checkpoint.name,
        "architecture": {"name": "Segmenter", "channels": args.channels},
        "input": {
            "width": args.width,
            "height": args.height,
            "color": "RGB8",
            "normalization": "float32 RGB divided by 255 to [0,1]",
            "letterbox": {
                "scale": "min(target_width/source_width, target_height/source_height)",
                "rounding": "Python round (ties to even), minimum 1",
                "centering": "integer floor offset on left and top",
                "rgb_fill": [115, 115, 115],
                "resize": "PIL bilinear",
            },
        },
        "classes": [
            {"id": 0, "name": "background"},
            {"id": 1, "name": "visible_black_line"},
        ],
        "output": {"format": "PNG", "mode": "L", "ids": [0, 1], "coordinates": "original image"},
        "training": {
            "seed": args.seed,
            "epochs": args.epochs,
            "batch_size": args.batch_size,
            "workers": args.workers,
            "device": args.device,
            "cpu_threads": 1,
            "learning_rate": 0.003,
            "optimizer": "Adam",
            "loss": "weighted cross entropy, class weights [1.0, 5.0], ignore_index 255",
            "deterministic_algorithms": True,
            "augmentation": "paired horizontal flip with probability 0.5 unless --overfit is nonzero",
            "options": {
                "overfit": args.overfit,
                "width": args.width,
                "height": args.height,
                "channels": args.channels,
            },
        },
        "dataset": dataset_provenance(args.dataset),
        "evaluation": {
            "split": "train subset" if args.overfit else "val",
            "metrics": final_scores,
        },
        "runtime": {"python": platform.python_version(), "torch": torch.__version__, "platform": sys.platform},
    }
    publish_checkpoint(checkpoint, manifest_path, weights, manifest)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--device", default="cpu", choices=["cpu", "cuda"])
    parser.add_argument("--epochs", type=int, default=2)
    parser.add_argument("--batch-size", type=int, default=8)
    parser.add_argument("--workers", type=int, default=0)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--width", type=int, default=128)
    parser.add_argument("--height", type=int, default=96)
    parser.add_argument("--channels", type=int, default=12)
    parser.add_argument("--overfit", type=int, default=0, help="Train and score on the first N training frames")
    args = parser.parse_args()
    if min(args.epochs, args.batch_size, args.channels) < 1 or min(args.workers, args.overfit) < 0:
        parser.error("Invalid training counts")
    checkpoint = Path(args.checkpoint).resolve()
    lock_path = checkpoint.with_name(checkpoint.name + ".lock")
    with lock_path.open("a+b") as lock_file:
        try:
            fcntl.flock(lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            parser.error(f"A training run is already active for checkpoint: {checkpoint}")
        train_checkpoint(args, checkpoint, parser)


if __name__ == "__main__":
    main()
