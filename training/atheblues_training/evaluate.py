# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import json
from pathlib import Path
from collections import defaultdict

import torch
from PIL import Image
from safetensors import safe_open
from torch.utils.data import DataLoader

from .data import Frames
from .inference import validate_checkpoint_manifest
from .model import Segmenter


def confusion_for(prediction, labels):
    valid = labels != 255
    values = 2 * labels[valid] + prediction[valid]
    return torch.bincount(values, minlength=4).reshape(2, 2)


def scores_for(confusion):
    scores = {}
    for label, name in enumerate(("background", "foreground")):
        tp = int(confusion[label, label])
        total = int(confusion[label].sum() + confusion[:, label].sum())
        scores[f"{name}_iou"] = tp / (total - tp) if total else None
        scores[f"{name}_dice"] = 2 * tp / total if total else None
    return scores


def _rows(dataset):
    if hasattr(dataset, "rows"):
        return dataset.rows
    if hasattr(dataset, "dataset") and hasattr(dataset.dataset, "rows"):
        return [dataset.dataset.rows[index] for index in dataset.indices]
    return None


def evaluate(model, batches, device, overlay=None):
    model.eval()
    confusion = torch.zeros((2, 2), dtype=torch.long)
    rows = _rows(batches.dataset)
    layout_confusions = defaultdict(lambda: torch.zeros((2, 2), dtype=torch.long))
    layout_samples = defaultdict(int)
    offset = 0
    with torch.inference_mode():
        for x, y in batches:
            prediction = model(x.to(device)).argmax(1).cpu()
            confusion += confusion_for(prediction, y)
            if rows is not None:
                for index in range(len(x)):
                    row = rows[offset + index]
                    layout = row.get("course_id", row.get("layout_id"))
                    if layout is not None:
                        layout_confusions[str(layout)] += confusion_for(prediction[index], y[index])
                        layout_samples[str(layout)] += 1
            offset += len(x)
            if overlay is not None:
                rgb = (x[0].permute(1, 2, 0) * 255).to(torch.uint8)
                foreground = (prediction[0] == 1) & (y[0] != 255)
                rgb[foreground] = rgb[foreground] // 2 + torch.tensor([127, 0, 127], dtype=torch.uint8)
                height, width = rgb.shape[:2]
                image = Image.frombytes("RGB", (width, height), bytes(rgb.flatten().tolist()))
                with Path(overlay).open("xb") as file:
                    image.save(file, format="PNG")
                overlay = None
    scores = {"samples": len(batches.dataset), **scores_for(confusion)}
    if layout_confusions:
        scores["per_layout"] = {
            layout: {"samples": layout_samples[layout], **scores_for(layout_confusions[layout])}
            for layout in sorted(layout_confusions)
        }
    return scores


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--device", default="cpu", choices=["cpu", "cuda"])
    parser.add_argument("--split", default="test", choices=["train", "val", "test"])
    parser.add_argument("--overlay")
    args = parser.parse_args()
    torch.set_num_threads(1)
    with safe_open(args.checkpoint, framework="pt") as checkpoint:
        meta = checkpoint.metadata() or {}
        validate_checkpoint_manifest(args.checkpoint, meta)
        model = Segmenter(int(meta["channels"]))
        model.load_state_dict({name: checkpoint.get_tensor(name) for name in checkpoint.keys()})
    frames = Frames(args.dataset, args.split, (int(meta["width"]), int(meta["height"])))
    scores = evaluate(model.to(args.device), DataLoader(frames, batch_size=8), args.device, args.overlay)
    print(json.dumps(scores))


if __name__ == "__main__":
    main()
