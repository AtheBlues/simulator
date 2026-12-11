# SPDX-License-Identifier: AGPL-3.0-only
"""Measure model masks in source pixels and group errors by layout and shadow."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import json
import math
import statistics
import time

from PIL import Image
import torch

from .data import Frames, tensor
from .inference import load_predictor


@dataclass
class Counts:
    frames: int = 0
    intersection: int = 0
    union: int = 0
    pixels: int = 0
    visible_rows: int = 0
    overlapping_rows: int = 0
    compared_rows: int = 0
    position_error_px: float = 0.0
    missed_frames: int = 0

    def report(self):
        return {
            "frames": self.frames,
            "foreground_iou": self.intersection / self.union if self.union else None,
            "foreground_dice": 2 * self.intersection / self.pixels if self.pixels else None,
            "visible_rows": self.visible_rows,
            "overlapping_row_fraction": (
                self.overlapping_rows / self.visible_rows if self.visible_rows else None
            ),
            "compared_rows": self.compared_rows,
            "row_centroid_mae_px": (
                self.position_error_px / self.compared_rows if self.compared_rows else None
            ),
            "missed_frames": self.missed_frames,
        }

    def add(self, frame):
        self.frames += 1
        self.intersection += frame.intersection
        self.union += frame.union
        self.pixels += frame.pixels
        self.visible_rows += frame.visible_rows
        self.overlapping_rows += frame.overlapping_rows
        self.compared_rows += frame.compared_rows
        self.position_error_px += frame.position_error_px
        self.missed_frames += frame.missed_frames


def compare(prediction, truth):
    expected = tensor(truth).view(truth.height, truth.width).bool()
    observed = tensor(prediction).view(truth.height, truth.width).bool()
    both = expected & observed
    counts = expected.sum(dim=1)
    found = observed.sum(dim=1)
    rows = (counts > 0) & (found > 0)
    columns = torch.arange(truth.width)
    expected_x = (expected[rows] * columns).sum(dim=1) / counts[rows]
    observed_x = (observed[rows] * columns).sum(dim=1) / found[rows]
    return Counts(
        frames=1,
        intersection=int(both.sum()),
        union=int((expected | observed).sum()),
        pixels=int(counts.sum() + found.sum()),
        visible_rows=int((counts > 0).sum()),
        overlapping_rows=int(both.any(dim=1).sum()),
        compared_rows=int(rows.sum()),
        position_error_px=float((observed_x - expected_x).abs().sum()),
        missed_frames=int(bool(expected.any()) and not bool(both.any())),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", required=True)
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--split", choices=("train", "val", "test"), default="test")
    args = parser.parse_args()
    torch.set_num_threads(1)
    frames = Frames(args.dataset, args.split)
    predict = load_predictor(args.checkpoint, device="cpu")
    total = Counts()
    layouts = defaultdict(Counts)
    shadows = defaultdict(Counts)
    latency = []
    for row in frames.rows:
        with (
            Image.open(frames.file(row["image"])) as rgb,
            Image.open(frames.file(row["mask"])) as truth,
        ):
            if rgb.mode != "RGB" or truth.mode != "L" or rgb.size != truth.size:
                raise ValueError(f"Invalid frame pair: {row['sample_id']}")
            if truth.getextrema()[1] > 1:
                raise ValueError(f"Invalid mask IDs: {row['sample_id']}")
            rgb.load()
            started = time.perf_counter()
            prediction = predict(rgb)
            latency.append((time.perf_counter() - started) * 1000)
            result = compare(prediction, truth)
        total.add(result)
        layouts[row["course_id"]].add(result)
        shadow = "shadow_multiplier_below_0.72" if row["domain"]["shadow"] < 0.72 else "other"
        shadows[shadow].add(result)
    print(json.dumps({
        **total.report(),
        "predict_ms_median": statistics.median(latency),
        "predict_ms_p95": sorted(latency)[math.ceil(len(latency) * 0.95) - 1],
        "by_layout": {key: counts.report() for key, counts in sorted(layouts.items())},
        "by_shadow": {key: counts.report() for key, counts in sorted(shadows.items())},
    }, indent=2))


if __name__ == "__main__":
    main()
