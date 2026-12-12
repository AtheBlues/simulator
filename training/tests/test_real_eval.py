# SPDX-License-Identifier: AGPL-3.0-only
import json
import tempfile
import unittest
from pathlib import Path

from PIL import Image

from atheblues_training.real_eval import evaluate_capture, read_capture_set


class EncodedMaskPredictor:
    def predict_with_confidence(self, image):
        return image.getchannel("R"), 1.0


class RealEvaluationTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "images").mkdir()
        (self.root / "masks").mkdir()
        (self.root / "capture.json").write_text(json.dumps({
            "schema": 1,
            "sessions": [{
                "session_id": "session-a",
                "source": "local camera recording",
                "camera": {"model": "test camera", "resolution": [12, 8], "fps": 30},
            }],
        }))
        rows = []
        for index, layout in enumerate(("layout-a", "layout-b")):
            mask = Image.new("L", (12, 8), 0)
            mask.paste(1, (index + 2, 1, index + 5, 7))
            image = Image.new("RGB", mask.size)
            image.putdata([(value, 0, 0) for value in mask.getdata()])
            image.save(self.root / "images" / f"frame-{index}.png")
            mask.save(self.root / "masks" / f"frame-{index}.png")
            rows.append({
                "sample_id": f"frame-{index}",
                "image": f"images/frame-{index}.png",
                "mask": f"masks/frame-{index}.png",
                "session_id": "session-a",
                "layout_id": layout,
                "split": "test",
            })
        (self.root / "samples.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))

    def test_per_session_and_layout_metrics(self):
        scores = evaluate_capture(EncodedMaskPredictor(), self.root, predictions=self.root / "predictions")
        self.assertEqual(scores["samples"], 2)
        self.assertEqual(scores["foreground_iou"], 1.0)
        self.assertEqual(set(scores["per_layout"]), {"layout-a", "layout-b"})
        self.assertEqual(scores["per_session"]["session-a"]["samples"], 2)
        self.assertTrue((self.root / "predictions" / "frame-0.png").is_file())

    def test_rejects_split_leakage_by_session_or_layout(self):
        rows = [json.loads(line) for line in (self.root / "samples.jsonl").read_text().splitlines()]
        rows[1]["split"] = "train"
        (self.root / "samples.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
        with self.assertRaisesRegex(ValueError, "leaks across splits"):
            read_capture_set(self.root)

    def test_predictions_cannot_overwrite_capture_masks(self):
        with self.assertRaisesRegex(ValueError, "overwrite an input file"):
            evaluate_capture(EncodedMaskPredictor(), self.root, predictions=self.root / "masks")


if __name__ == "__main__":
    unittest.main()
