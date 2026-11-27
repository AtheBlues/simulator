# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import json
from pathlib import Path

import torch
from PIL import Image
from safetensors import safe_open
from torch.utils.data import DataLoader

from .data import Frames
from .model import Segmenter


def evaluate(model, batches, device, overlay=None):
    model.eval()
    confusion = torch.zeros((2, 2), dtype=torch.long)
    with torch.inference_mode():
        for x, y in batches:
            prediction = model(x.to(device)).argmax(1).cpu()
            valid = y != 255
            confusion += torch.bincount((2 * y[valid] + prediction[valid]), minlength=4).reshape(2, 2)
            if overlay is not None:
                rgb = (x[0].permute(1, 2, 0) * 255).to(torch.uint8)
                foreground = (prediction[0] == 1) & valid[0]
                rgb[foreground] = rgb[foreground] // 2 + torch.tensor([127, 0, 127], dtype=torch.uint8)
                height, width = rgb.shape[:2]
                image = Image.frombytes("RGB", (width, height), bytes(rgb.flatten().tolist()))
                with Path(overlay).open("xb") as file:
                    image.save(file, format="PNG")
                overlay = None
    scores = {"samples": len(batches.dataset)}
    for label, name in enumerate(("background", "foreground")):
        tp = int(confusion[label, label])
        total = int(confusion[label].sum() + confusion[:, label].sum())
        scores[f"{name}_iou"] = tp / (total - tp) if total else None
        scores[f"{name}_dice"] = 2 * tp / total if total else None
    return scores


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--device", default="cpu", choices=["cpu", "cuda"])
    parser.add_argument("--split", default="test", choices=["train", "val", "test"])
    parser.add_argument("--overlay")
    args = parser.parse_args()
    torch.set_num_threads(2)
    with safe_open(args.checkpoint, framework="pt") as checkpoint:
        meta = checkpoint.metadata()
        model = Segmenter(int(meta["channels"]))
        model.load_state_dict({name: checkpoint.get_tensor(name) for name in checkpoint.keys()})
    frames = Frames(args.dataset, args.split, (int(meta["width"]), int(meta["height"])))
    scores = evaluate(model.to(args.device), DataLoader(frames, batch_size=8), args.device, args.overlay)
    print(json.dumps(scores))


if __name__ == "__main__":
    main()
