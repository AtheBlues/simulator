# SPDX-License-Identifier: AGPL-3.0-only
import argparse
import json
from pathlib import Path

from PIL import Image

from .inference import load_predictor
from .paths import reject_input_overwrite


IMAGE_SUFFIXES = {".bmp", ".jpeg", ".jpg", ".png", ".tif", ".tiff"}


def input_frames(source):
    if source.is_file():
        if source.suffix.lower() not in IMAGE_SUFFIXES:
            raise ValueError(f"Unsupported image type: {source.suffix}")
        return [source], False
    if source.is_dir():
        frames = sorted(
            (path for path in source.iterdir() if path.is_file() and path.suffix.lower() in IMAGE_SUFFIXES),
            key=lambda path: path.name,
        )
        if not frames:
            raise ValueError(f"No supported images in sequence directory: {source}")
        return frames, True
    raise ValueError(f"Input does not exist: {source}")


def run(checkpoint, source, output, device="cpu"):
    source = Path(source).resolve(strict=True)
    output = Path(output).resolve()
    frames, is_sequence = input_frames(source)
    if is_sequence:
        if output.suffix.lower() == ".png":
            raise ValueError("Sequence output must be a directory")
        outputs = [output / f"{frame.stem}.png" for frame in frames]
        if len({path.name for path in outputs}) != len(outputs):
            raise ValueError("Sequence contains duplicate file stems")
        results_path = output / "predictions.jsonl"
    else:
        if output.suffix.lower() == ".png" and not output.is_dir():
            outputs = [output]
        else:
            outputs = [output / f"{source.stem}.png"]
        results_path = None

    predictor = load_predictor(checkpoint, device)
    destinations = [*outputs, *([results_path] if results_path is not None else [])]
    reject_input_overwrite([*frames, *predictor.protected_model_paths()], destinations)
    if is_sequence and any(
        path.exists() or path.is_symlink() for path in [*outputs, results_path]
    ):
        raise ValueError("Sequence output already contains predictions; choose a fresh directory")
    if is_sequence or output.suffix.lower() != ".png" or output.is_dir():
        output.mkdir(parents=True, exist_ok=True)
    else:
        output.parent.mkdir(parents=True, exist_ok=True)

    records = []
    for frame, destination in zip(frames, outputs):
        with Image.open(frame) as source_image:
            rgb = source_image.convert("RGB")
        mask, confidence = predictor.predict_with_confidence(rgb)
        mask.save(destination, format="PNG")
        records.append({
            "input": frame.name if is_sequence else str(frame),
            "output": destination.name if is_sequence else str(destination),
            "width": mask.width,
            "height": mask.height,
            "confidence": confidence,
        })

    if results_path is not None:
        with results_path.open("w", encoding="utf-8") as manifest:
            for record in records:
                manifest.write(json.dumps(record, sort_keys=True) + "\n")
        return {"frames": len(records), "output_directory": str(output), "manifest": str(results_path)}
    return records[0]


def main():
    parser = argparse.ArgumentParser(description="Run SafeTensors line segmentation on an image or ordered image directory")
    parser.add_argument("--checkpoint", required=True)
    parser.add_argument("--input", required=True, help="RGB image or directory of ordered image frames")
    parser.add_argument("--output", required=True, help="Output PNG for one frame or directory for a sequence")
    parser.add_argument("--device", default="cpu", choices=("cpu", "cuda"))
    args = parser.parse_args()
    try:
        result = run(args.checkpoint, args.input, args.output, args.device)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
