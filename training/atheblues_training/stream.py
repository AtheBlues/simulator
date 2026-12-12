# SPDX-License-Identifier: AGPL-3.0-only
"""Read packed RGB frames and write binary masks over a local process pipe."""

import argparse
import struct
import sys

import torch
from PIL import Image

from .inference import load_predictor

HEADER = struct.Struct("<II")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--checkpoint", required=True)
    args = parser.parse_args()
    torch.set_num_threads(1)
    predict = load_predictor(args.checkpoint, device="cpu")
    source, destination = sys.stdin.buffer, sys.stdout.buffer
    while header := source.read(HEADER.size):
        if len(header) != HEADER.size:
            raise ValueError("Truncated RGB frame header")
        width, height = HEADER.unpack(header)
        if not (8 <= width <= 4096 and 8 <= height <= 4096):
            raise ValueError("RGB dimensions outside 8 to 4096 pixels")
        size = width * height * 3
        pixels = source.read(size)
        if len(pixels) != size:
            raise ValueError("Truncated RGB frame")
        mask = predict(Image.frombytes("RGB", (width, height), pixels))
        destination.write(mask.tobytes())
        destination.flush()


if __name__ == "__main__":
    main()
