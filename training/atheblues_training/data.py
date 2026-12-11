# SPDX-License-Identifier: AGPL-3.0-only
import json
from pathlib import Path

import torch
from PIL import Image
from torch.utils.data import Dataset


def tensor(image):
    return torch.frombuffer(bytearray(image.tobytes()), dtype=torch.uint8)


def letterbox_geometry(source_size, target_size):
    source_width, source_height = source_size
    width, height = target_size
    if min(source_width, source_height, width, height) < 1:
        raise ValueError("Image dimensions must be positive")
    scale = min(width / source_width, height / source_height)
    scaled = (max(1, round(source_width * scale)), max(1, round(source_height * scale)))
    offset = ((width - scaled[0]) // 2, (height - scaled[1]) // 2)
    return scaled, offset


def letterbox(image, target_size, fill):
    scaled, offset = letterbox_geometry(image.size, target_size)
    resampling = Image.Resampling.BILINEAR if image.mode == "RGB" else Image.Resampling.NEAREST
    canvas = Image.new(image.mode, target_size, fill)
    canvas.paste(image.resize(scaled, resampling), offset)
    return canvas, scaled, offset


class Frames(Dataset):
    def __init__(self, root, split, size=(128, 96), augment=False):
        self.root = Path(root).resolve()
        self.size = size
        self.augment = augment
        if min(size) < 8 or max(size) > 4096:
            raise ValueError("Invalid training resolution")
        meta = json.loads(self.file("dataset.json").read_text())
        if meta["schema"] != 1 or meta["classes"] != ["background", "visible_black_line"]:
            raise ValueError("Unsupported dataset schema or classes")
        self.rows = []
        groups = {}
        with self.file("samples.jsonl").open() as manifest:
            for line in manifest:
                row = json.loads(line)
                group = row["course_id"]
                assigned = groups.setdefault(group, row["split"])
                if assigned != row["split"]:
                    raise ValueError("Course leaks across splits")
                if assigned == split:
                    self.rows.append(row)
        if not self.rows:
            raise ValueError(f"Empty split: {split}")

    def file(self, relative):
        path = Path(relative)
        if path.is_absolute() or ".." in path.parts:
            raise ValueError(f"Unsafe path: {relative}")
        resolved = (self.root / path).resolve()
        if not resolved.is_relative_to(self.root):
            raise ValueError(f"Unsafe path: {relative}")
        return resolved

    def __len__(self):
        return len(self.rows)

    def __getitem__(self, index):
        row = self.rows[index]
        with Image.open(self.file(row["image"])) as rgb, Image.open(self.file(row["mask"])) as mask:
            source_size = (row["width"], row["height"])
            if rgb.mode != "RGB" or mask.mode != "L" or rgb.size != source_size or mask.size != source_size:
                raise ValueError(f"Invalid image/mask pair: {row['sample_id']}")
            if mask.getextrema()[1] > 1:
                raise ValueError(f"Invalid mask IDs: {row['sample_id']}")
            picture, _, _ = letterbox(rgb, self.size, (115, 115, 115))
            target, _, _ = letterbox(mask, self.size, 255)
            width, height = self.size
        x = tensor(picture).view(height, width, 3).permute(2, 0, 1).float().div_(255)
        y = tensor(target).view(height, width).long()
        if self.augment and torch.rand(()) < 0.5:
            x, y = x.flip(-1), y.flip(-1)
        return x, y
