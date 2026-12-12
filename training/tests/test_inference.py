# SPDX-License-Identifier: AGPL-3.0-only
import tempfile
import json
import unittest
from pathlib import Path
from unittest.mock import patch

import torch
from PIL import Image
from safetensors.torch import save

from atheblues_training.infer import run
from atheblues_training.inference import load_predictor
from atheblues_training.model import Segmenter


class InferenceTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.checkpoint = self.root / "model.safetensors"
        model = Segmenter(2)
        metadata = {
            "channels": "2", "width": "16", "height": "16",
            "class_ids": "[0,1]", "model_version": "segmenter-v1",
        }
        self.checkpoint.write_bytes(save(model.state_dict(), metadata=metadata))

    def test_inverse_letterbox_discards_padding_and_restores_size(self):
        predictor = load_predictor(self.checkpoint)
        self.assertIs(predictor, load_predictor(self.checkpoint))
        logits = torch.zeros((1, 2, 16, 16))
        logits[:, 0] = 2
        logits[:, 1, :4] = 5
        logits[:, 1, 4:12, 4:8] = 5
        logits[:, 1, 12:] = 5
        with patch.object(predictor.model, "forward", return_value=logits):
            mask, confidence = predictor.predict_with_confidence(Image.new("RGB", (32, 16)))
        self.assertEqual(mask.mode, "L")
        self.assertEqual(mask.size, (32, 16))
        self.assertEqual(set(mask.getdata()), {0, 1})
        self.assertEqual(mask.getpixel((1, 8)), 0)
        self.assertEqual(mask.getpixel((10, 8)), 1)
        self.assertEqual(mask.getpixel((1, 0)), 0)
        self.assertEqual(mask.getpixel((1, 15)), 0)
        self.assertGreaterEqual(confidence, 0.0)
        self.assertLessEqual(confidence, 1.0)

    def test_sequence_cli_writes_original_sized_binary_pngs(self):
        frames = self.root / "frames"
        frames.mkdir()
        Image.new("RGB", (23, 11), (20, 20, 20)).save(frames / "frame-02.png")
        Image.new("RGB", (17, 29), (240, 240, 240)).save(frames / "frame-01.png")
        result = run(self.checkpoint, frames, self.root / "masks")
        self.assertEqual(result["frames"], 2)
        records = [json.loads(line) for line in (self.root / "masks" / "predictions.jsonl").read_text().splitlines()]
        self.assertEqual([row["input"] for row in records],
                         ["frame-01.png", "frame-02.png"])
        for frame in frames.iterdir():
            with Image.open(self.root / "masks" / f"{frame.stem}.png") as mask, Image.open(frame) as source:
                self.assertEqual(mask.mode, "L")
                self.assertEqual(mask.size, source.size)
                self.assertLessEqual(mask.getextrema()[1], 1)

    def test_cli_rejects_output_that_aliases_an_input_frame(self):
        source = self.root / "source.png"
        Image.new("RGB", (12, 8), (40, 50, 60)).save(source)
        with self.assertRaisesRegex(ValueError, "overwrite an input file"):
            run(self.checkpoint, source, source)
        with Image.open(source) as image:
            self.assertEqual(image.mode, "RGB")

    def test_manifested_checkpoint_requires_its_provenance_sidecar(self):
        checkpoint = self.root / "manifested.safetensors"
        checkpoint.write_bytes(save(Segmenter(2).state_dict(), metadata={
            "channels": "2",
            "width": "16",
            "height": "16",
            "class_ids": "[0,1]",
            "model_version": "segmenter-v1",
            "model_manifest_schema": "1",
        }))
        with self.assertRaisesRegex(ValueError, "missing a valid provenance manifest"):
            load_predictor(checkpoint)


if __name__ == "__main__":
    unittest.main()
