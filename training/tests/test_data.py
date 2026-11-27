# SPDX-License-Identifier: AGPL-3.0-only
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import torch
from PIL import Image

from atheblues_training.data import Frames
from atheblues_training.model import Segmenter


class FramesTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "dataset.json").write_text(json.dumps({
            "schema": 1, "classes": ["background", "visible_black_line"],
        }))
        self.row = {
            "course_id": "c0", "split": "train", "sample_id": "s0",
            "width": 32, "height": 16, "image": "rgb.png", "mask": "mask.png",
        }
        self.manifest = self.root / "samples.jsonl"
        self.manifest.write_text(json.dumps(self.row) + "\n")
        rgb = Image.new("RGB", (32, 16))
        mask = Image.new("L", rgb.size)
        rgb.paste((255, 0, 0), (0, 0, 16, 16))
        mask.paste(1, (0, 0, 16, 16))
        rgb.save(self.root / "rgb.png")
        mask.save(self.root / "mask.png")

    def test_pair_resize_and_flip(self):
        x, y = Frames(self.root, "train", (16, 16))[0]
        self.assertEqual(x.shape, (3, 16, 16))
        self.assertEqual(x.dtype, torch.float32)
        self.assertEqual(y.dtype, torch.long)
        self.assertEqual(set(y.unique().tolist()), {0, 1, 255})
        self.assertTrue(torch.equal(x[0, 4:12] > 0.5, y[4:12] == 1))
        with patch("torch.rand", return_value=torch.tensor(0.0)):
            fx, fy = Frames(self.root, "train", (16, 16), augment=True)[0]
        self.assertTrue(torch.equal(x.flip(-1), fx))
        self.assertTrue(torch.equal(y.flip(-1), fy))
        self.assertEqual(Segmenter()(x.unsqueeze(0)).shape, (1, 2, 16, 16))

    def test_reject_course_leak(self):
        with self.manifest.open("a") as file:
            file.write(json.dumps({**self.row, "split": "test"}) + "\n")
        with self.assertRaisesRegex(ValueError, "leaks"):
            Frames(self.root, "train")


if __name__ == "__main__":
    unittest.main()
