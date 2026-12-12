#!/usr/bin/env python3
"""Read dataset v1 PNG/JSONL samples without model-specific assumptions."""

from __future__ import annotations

import argparse
import json
import math
import re
from collections import Counter
from pathlib import Path
from typing import Any, Iterator

from PIL import Image


CLASSES = ["background", "visible_black_line"]
SPLITS = {"train", "val", "test"}


def _parse_float(value: str) -> float:
    number = float(value)
    if not math.isfinite(number):
        raise ValueError(f"non-finite JSON number: {value}")
    return number


def _reject_constant(value: str) -> None:
    raise ValueError(f"non-standard JSON number: {value}")


def _load_json(path: Path) -> Any:
    with path.open("r", encoding="utf-8") as source:
        return json.load(
            source,
            parse_float=_parse_float,
            parse_constant=_reject_constant,
        )


def _json_line(line: str, line_number: int) -> dict[str, Any]:
    value = json.loads(
        line,
        parse_float=_parse_float,
        parse_constant=_reject_constant,
    )
    if not isinstance(value, dict):
        raise ValueError(f"samples.jsonl line {line_number} is not a JSON object")
    return value


def _validate_referenced_course_schemas(root: Path, samples_path: Path) -> None:
    """Reject unsupported referenced course schemas before yielding any rows."""
    course_ids: set[str] = set()
    with samples_path.open("r", encoding="utf-8") as source:
        for line_number, line in enumerate(source, start=1):
            if not line.strip():
                raise ValueError(f"samples.jsonl line {line_number} is empty")
            row = _json_line(line, line_number)
            course_id = row.get("course_id")
            if not isinstance(course_id, str) or not re.fullmatch(r"course-\d{6}", course_id):
                raise ValueError(
                    f"samples.jsonl line {line_number} has an invalid course_id"
                )
            course_ids.add(course_id)

    for course_id in sorted(course_ids):
        course_path = _safe_file(root, f"courses/{course_id}.json")
        try:
            course = _load_json(course_path)
        except (OSError, ValueError) as error:
            raise ValueError(f"could not read {course_path.name}: {error}") from error
        schema = course.get("schema") if isinstance(course, dict) else None
        if type(schema) is not int or schema != 1:
            raise ValueError(
                f"unsupported course schema version {schema!r} in {course_path.name}; "
                "supported version is 1"
            )


def _require_rgb8_png(path: Path, sample_id: str) -> None:
    """Check PNG encoding before Pillow can down-convert 16-bit RGB data."""
    with path.open("rb") as source:
        header = source.read(26)
    if (
        len(header) != 26
        or header[:8] != b"\x89PNG\r\n\x1a\n"
        or header[8:12] != b"\x00\x00\x00\r"
        or header[12:16] != b"IHDR"
        or header[24] != 8
        or header[25] != 2
    ):
        raise ValueError(f"sample {sample_id} image must be an 8-bit truecolour PNG")


def _require_l8_png(path: Path, sample_id: str) -> None:
    """Require encoded grayscale PNG data, not another format Pillow can decode."""
    with path.open("rb") as source:
        header = source.read(26)
    if (
        len(header) != 26
        or header[:8] != b"\x89PNG\r\n\x1a\n"
        or header[8:12] != b"\x00\x00\x00\r"
        or header[12:16] != b"IHDR"
        or header[24] != 8
        or header[25] != 0
    ):
        raise ValueError(f"sample {sample_id} mask must be an 8-bit grayscale PNG")


def _finite_tree(value: Any) -> bool:
    if type(value) in (int, float):
        return math.isfinite(value)
    if isinstance(value, list):
        return all(_finite_tree(item) for item in value)
    if isinstance(value, dict):
        return all(_finite_tree(item) for item in value.values())
    return False


def _safe_file(root: Path, relative: str) -> Path:
    if (
        not isinstance(relative, str)
        or not relative
        or relative.startswith("/")
        or "\\" in relative
        or any(part in {"", ".", ".."} for part in relative.split("/"))
    ):
        raise ValueError(f"dataset path is not a normalized relative path: {relative!r}")
    path = (root / relative).resolve(strict=True)
    try:
        path.relative_to(root)
    except ValueError as error:
        raise ValueError(f"dataset path escapes its root: {relative}") from error
    if not path.is_file():
        raise ValueError(f"dataset path is not a regular file: {relative}")
    return path


def iter_samples(dataset_dir: Path) -> Iterator[dict[str, Any]]:
    """Yield metadata and original RGB/L images after checking each v1 row."""
    root = dataset_dir.resolve(strict=True)
    if not root.is_dir():
        raise ValueError(f"dataset root is not a directory: {root}")

    meta = _load_json(_safe_file(root, "dataset.json"))
    if not isinstance(meta, dict) or type(meta.get("schema")) is not int:
        raise ValueError("dataset.json must have an integer schema version")
    if meta["schema"] != 1:
        raise ValueError(
            f"unsupported dataset schema version {meta['schema']}; supported version is 1"
        )
    if meta.get("classes") != CLASSES:
        raise ValueError("dataset v1 classes must be [background, visible_black_line]")
    camera = meta.get("camera")
    options = meta.get("options")
    if not isinstance(camera, dict) or not isinstance(options, dict):
        raise ValueError("dataset.json is missing camera or options metadata")
    image_size = (camera.get("width"), camera.get("height"))
    if any(type(size) is not int or not 8 <= size <= 4096 for size in image_size):
        raise ValueError("camera width and height must be integers from 8 to 4096")
    if not _finite_tree(camera):
        raise ValueError("camera metadata contains a non-finite value")

    samples_path = _safe_file(root, "samples.jsonl")
    _validate_referenced_course_schemas(root, samples_path)
    seen_ids: set[str] = set()
    split_counts: Counter[str] = Counter()
    rows = 0
    with samples_path.open("r", encoding="utf-8") as source:
        for line_number, line in enumerate(source, start=1):
            if not line.strip():
                raise ValueError(f"samples.jsonl line {line_number} is empty")
            row = _json_line(line, line_number)
            sample_id = row.get("sample_id")
            if (
                not isinstance(sample_id, str)
                or not (sample_match := re.fullmatch(r"frame-(\d{6})-(\d{6})", sample_id))
                or sample_id in seen_ids
            ):
                raise ValueError(
                    f"samples.jsonl line {line_number} has a missing or duplicate sample_id"
                )
            seen_ids.add(sample_id)
            split = row.get("split")
            if not isinstance(split, str) or split not in SPLITS:
                raise ValueError(f"sample {sample_id} has an unsupported split")
            if row.get("source_kind") != "synthetic":
                raise ValueError(f"sample {sample_id} has an unsupported source_kind")
            if row.get("scene_id") != row.get("course_id"):
                raise ValueError(
                    f"sample {sample_id} scene_id must match course_id in generated v1 data"
                )
            frame_index = row.get("frame_index")
            seed = row.get("seed")
            if type(frame_index) is not int or frame_index < 0:
                raise ValueError(f"sample {sample_id} frame_index must be a nonnegative integer")
            course_id = row.get("course_id")
            if (
                not isinstance(course_id, str)
                or course_id != f"course-{int(sample_match.group(1)):06}"
                or frame_index != int(sample_match.group(2))
            ):
                raise ValueError(f"sample {sample_id} IDs disagree with course_id or frame_index")
            if type(seed) is not int or not 0 <= seed < 2**64:
                raise ValueError(f"sample {sample_id} seed must be an unsigned 64-bit integer")
            pose = row.get("pose")
            domain = row.get("domain")
            if not isinstance(pose, dict) or not isinstance(domain, dict):
                raise ValueError(f"sample {sample_id} must have pose and domain objects")
            if (
                not isinstance(pose.get("xy_m"), list)
                or len(pose["xy_m"]) != 2
                or any(type(value) not in (int, float) for value in pose["xy_m"])
                or type(pose.get("heading_rad")) not in (int, float)
            ):
                raise ValueError(f"sample {sample_id} has invalid pose fields")
            if not _finite_tree(pose) or not _finite_tree(domain):
                raise ValueError(f"sample {sample_id} contains a non-finite pose or domain value")
            if (
                type(row.get("width")) is not int
                or type(row.get("height")) is not int
                or (row["width"], row["height"]) != image_size
            ):
                raise ValueError(f"sample {sample_id} dimensions disagree with camera metadata")

            image_name = f"images/{sample_id}.png"
            mask_name = f"masks/{sample_id}.png"
            if row.get("image") != image_name or row.get("mask") != mask_name:
                raise ValueError(f"sample {sample_id} has unexpected image or mask paths")
            rgb_path = _safe_file(root, image_name)
            mask_path = _safe_file(root, mask_name)
            _require_rgb8_png(rgb_path, sample_id)
            _require_l8_png(mask_path, sample_id)
            with Image.open(rgb_path) as source_image:
                if source_image.mode != "RGB" or source_image.size != image_size:
                    raise ValueError(f"sample {sample_id} image must be RGB8 at {image_size}")
                rgb = source_image.copy()
            with Image.open(mask_path) as source_mask:
                if source_mask.mode != "L" or source_mask.size != image_size:
                    raise ValueError(f"sample {sample_id} mask must be L8 at {image_size}")
                mask = source_mask.copy()
            if any(label not in (0, 1) for label in mask.getdata()):
                raise ValueError(f"sample {sample_id} mask contains an ID outside 0 and 1")

            rows += 1
            split_counts[row["split"]] += 1
            yield {"metadata": row, "rgb": rgb, "mask": mask}

    if type(options.get("samples")) is not int or rows != options["samples"]:
        raise ValueError(f"manifest row count {rows} disagrees with dataset options")
    if meta.get("counts") != dict(split_counts):
        raise ValueError("manifest split counts disagree with dataset.json")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dataset", type=Path, help="dataset directory")
    parser.add_argument("--limit", type=int, help="display at most this many samples")
    args = parser.parse_args()
    if args.limit is not None and args.limit < 0:
        parser.error("--limit must be nonnegative")
    if args.limit == 0:
        return

    for index, sample in enumerate(iter_samples(args.dataset)):
        row = sample["metadata"]
        print(
            f"{row['sample_id']}: split={row['split']} "
            f"rgb={sample['rgb'].size} labels={sorted(set(sample['mask'].getdata()))}"
        )
        if args.limit is not None and index + 1 >= args.limit:
            break


if __name__ == "__main__":
    main()
