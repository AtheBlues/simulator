# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import json
from collections import defaultdict
from pathlib import Path

import torch
from PIL import Image

from .evaluate import confusion_for, scores_for
from .inference import load_predictor
from .paths import reject_existing_outputs, reject_input_overwrite, save_png_new
from .data import tensor


SPLITS = {"train", "val", "test"}


def _safe_file(root, relative):
    path = Path(relative)
    if path.is_absolute() or ".." in path.parts:
        raise ValueError(f"Unsafe capture path: {relative}")
    resolved = (root / path).resolve(strict=True)
    if not resolved.is_relative_to(root) or not resolved.is_file():
        raise ValueError(f"Unsafe capture path: {relative}")
    return resolved


def read_capture_set(root):
    root = Path(root).resolve(strict=True)
    manifest_path = _safe_file(root, "capture.json")
    metadata = json.loads(manifest_path.read_text(encoding="utf-8"))
    if metadata.get("schema") != 1 or not isinstance(metadata.get("sessions"), list):
        raise ValueError("Unsupported capture manifest schema")
    sessions = {}
    for session in metadata["sessions"]:
        session_id = session.get("session_id")
        if not isinstance(session_id, str) or not session_id or session_id in sessions:
            raise ValueError("Capture session IDs must be unique non-empty strings")
        if not isinstance(session.get("camera"), dict):
            raise ValueError(f"Capture session {session_id} must record camera configuration")
        sessions[session_id] = session

    rows = []
    sample_ids = set()
    session_splits = {}
    layout_splits = {}
    with _safe_file(root, "samples.jsonl").open(encoding="utf-8") as source:
        for line_number, line in enumerate(source, start=1):
            if not line.strip():
                continue
            row = json.loads(line)
            required = ("sample_id", "image", "mask", "session_id", "layout_id", "split")
            if any(key not in row for key in required):
                raise ValueError(f"Missing capture sample fields on line {line_number}")
            for key in ("sample_id", "session_id", "layout_id"):
                if not isinstance(row[key], str) or not row[key]:
                    raise ValueError(f"Invalid {key} on line {line_number}")
            if (Path(row["sample_id"]).name != row["sample_id"]
                    or "/" in row["sample_id"] or "\\" in row["sample_id"]
                    or row["sample_id"] in {".", ".."}):
                raise ValueError(f"Unsafe capture sample ID on line {line_number}")
            if row["sample_id"] in sample_ids:
                raise ValueError(f"Duplicate capture sample ID: {row['sample_id']}")
            if row["session_id"] not in sessions:
                raise ValueError(f"Unknown capture session: {row['session_id']}")
            if row["split"] not in SPLITS:
                raise ValueError(f"Invalid capture split on line {line_number}")
            for values, key, label in ((session_splits, "session_id", "session"),
                                       (layout_splits, "layout_id", "layout")):
                previous = values.setdefault(row[key], row["split"])
                if previous != row["split"]:
                    raise ValueError(f"Capture {label} leaks across splits: {row[key]}")
            row["image_path"] = _safe_file(root, row["image"])
            row["mask_path"] = _safe_file(root, row["mask"])
            sample_ids.add(row["sample_id"])
            rows.append(row)
    if not rows:
        raise ValueError("Capture set has no samples")
    return root, metadata, sessions, rows


def _confusion_for_images(prediction, labels):
    pred = tensor(prediction).long()
    truth = tensor(labels).long()
    if prediction.size != labels.size or prediction.mode != "L" or labels.mode != "L":
        raise ValueError("Prediction and annotation must be same-sized L8 masks")
    if prediction.getextrema()[1] > 1 or labels.getextrema()[1] > 1:
        raise ValueError("Real-capture annotations and predictions must use IDs 0/1")
    return confusion_for(pred, truth)


def evaluate_capture(predictor, root, split="test", predictions=None):
    if split not in SPLITS:
        raise ValueError(f"Invalid split: {split}")
    root, metadata, sessions, rows = read_capture_set(root)
    selected = [row for row in rows if row["split"] == split]
    if not selected:
        raise ValueError(f"Capture set has no samples in split: {split}")
    output = Path(predictions).resolve() if predictions else None
    prediction_paths = {}
    if output:
        prediction_paths = {
            row["sample_id"]: output / f"{row['sample_id']}.png"
            for row in selected
        }
        input_paths = [
            root / "capture.json",
            root / "samples.jsonl",
            *(
                predictor.protected_model_paths()
                if hasattr(predictor, "protected_model_paths")
                else ()
            ),
            *(
                path
                for row in rows
                for path in (row["image_path"], row["mask_path"])
            ),
        ]
        reject_input_overwrite(input_paths, prediction_paths.values())
        reject_existing_outputs(prediction_paths.values())
        output.mkdir(parents=True, exist_ok=True)

    total = torch.zeros((2, 2), dtype=torch.long)
    by_layout = defaultdict(lambda: torch.zeros((2, 2), dtype=torch.long))
    by_session = defaultdict(lambda: torch.zeros((2, 2), dtype=torch.long))
    layout_counts = defaultdict(int)
    session_counts = defaultdict(int)
    confidence_sum = 0.0
    for row in selected:
        with Image.open(row["image_path"]) as source:
            rgb = source.convert("RGB")
        with Image.open(row["mask_path"]) as source:
            if source.mode != "L":
                raise ValueError(f"Annotation must be L8: {row['mask_path']}")
            labels = source.copy()
        prediction, confidence = predictor.predict_with_confidence(rgb)
        if prediction.size != labels.size:
            raise ValueError(f"Annotation dimensions differ from image: {row['sample_id']}")
        confusion = _confusion_for_images(prediction, labels)
        total += confusion
        layout = row["layout_id"]
        session = row["session_id"]
        by_layout[layout] += confusion
        by_session[session] += confusion
        layout_counts[layout] += 1
        session_counts[session] += 1
        confidence_sum += confidence
        if output:
            save_png_new(prediction, prediction_paths[row["sample_id"]])

    return {
        "split": split,
        "samples": len(selected),
        "mean_confidence": confidence_sum / len(selected),
        **scores_for(total),
        "per_layout": {
            layout: {"samples": layout_counts[layout], **scores_for(by_layout[layout])}
            for layout in sorted(by_layout)
        },
        "per_session": {
            session: {"samples": session_counts[session], **scores_for(by_session[session])}
            for session in sorted(by_session)
        },
        "sessions": [sessions[key] for key in sorted(sessions)],
        "capture_manifest_schema": metadata["schema"],
        "predictions": str(output) if output else None,
    }


def main():
    parser = argparse.ArgumentParser(description="Evaluate a SafeTensors model on locally annotated camera captures")
    parser.add_argument("--capture", required=True, help="Capture-set directory with capture.json and samples.jsonl")
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--split", default="test", choices=sorted(SPLITS))
    parser.add_argument("--predictions", help="Optional directory for predicted L8 PNG masks")
    parser.add_argument("--device", default="cpu", choices=("cpu", "cuda"))
    args = parser.parse_args()
    try:
        result = evaluate_capture(load_predictor(args.checkpoint, args.device), args.capture,
                                  args.split, args.predictions)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
