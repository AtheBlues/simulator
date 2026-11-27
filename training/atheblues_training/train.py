# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import json
from pathlib import Path

import torch
from safetensors.torch import save
from torch.utils.data import DataLoader, Subset

from .data import Frames
from .evaluate import evaluate
from .model import Segmenter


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
    checkpoint = Path(args.checkpoint)
    if checkpoint.exists():
        parser.error("Checkpoint already exists")
    torch.set_num_threads(2)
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
        print(json.dumps({"epoch": epoch + 1, "train_samples": len(train), "loss": total / len(train),
                          "evaluation": "training_subset" if args.overfit else "validation", **scores}))
    state = {key: value.detach().cpu().contiguous() for key, value in model.state_dict().items()}
    metadata = {key: str(value) for key, value in vars(args).items()}
    with checkpoint.open("xb") as file:
        file.write(save(state, metadata=metadata))


if __name__ == "__main__":
    main()
