# Dataset format v1

This document defines the on-disk dataset format. The normative contract, including compatibility rules and validation requirements, is recorded in [Dataset contract v1](contracts/dataset-v1.md). A small checked-in example is available at [`fixtures/dataset-v1`](../fixtures/dataset-v1), and [`examples/read_dataset.py`](../examples/read_dataset.py) shows a model-neutral Python reader.

## Files and versions

A dataset directory contains `dataset.json`, `samples.jsonl`, course JSON files under `courses/`, RGB PNGs under `images/`, and label PNGs under `masks/`. Generated previews are optional conveniences and are not sample data.

`dataset.json.schema` and each course file's `schema` are integer version `1`. A consumer must reject an unsupported schema version with an error that names the artifact and version. `generator_version` identifies the producing package; it does not select or change the dataset schema. `generator_commit` is optional provenance and may be absent from builds without `ATHEBLUES_GENERATOR_COMMIT` set.

`dataset.json` contains the ordered class names, effective generation options, rule profile, camera calibration and counts by split. Class position is the exact label ID: ID 0 is `background`, ID 1 is `visible_black_line`. The default image size is 320 by 240; consumers must read dimensions from metadata and files instead of assuming that size.

`options.render_profile` is optional. Missing and `baseline` select the original renderer. `varied-v1` derives repeatable camera and appearance perturbations from each recorded sample seed and generator revision. In v1, camera, pose and domain metadata describe the inputs before these perturbations. Geometry is shared by RGB and mask rendering; photometric changes affect RGB only.

## Sample rows

Each line in `samples.jsonl` is one JSON object. The row carries the sample, course and scene IDs; relative RGB and mask paths; frame index and seed; split and source kind; width and height; robot pose; and appearance domain values.

| Field | Type and meaning |
| --- | --- |
| `sample_id` | Required format is `frame-<course-index>-<frame-index>`, with both decimal indices zero-padded to six digits (for example, `frame-000000-000000`). The course index identifies `course-<course-index>` and the frame index matches `frame_index`. |
| `image`, `mask` | Required paths are exactly `images/<sample_id>.png` and `masks/<sample_id>.png`. They are normalized relative paths to PNG files within this dataset. Images are RGB8. Masks are L8 with only IDs 0 and 1. |
| `course_id`, `scene_id` | Strings. In generated v1 data, one course is one scene and these values match. |
| `frame_index`, `seed` | Nonnegative integers. The sample seed is `course_seed * 0x9e3779b97f4a7c15 + frame_index` modulo 2^64. |
| `split` | `train`, `val` or `test`; all frames from a course share its split. |
| `source_kind` | `synthetic` for the public exporter. |
| `width`, `height` | Positive integer pixel dimensions, equal to the camera and both PNG dimensions. |
| `pose` | `xy_m` is world position in metres and `heading_rad` is heading in radians. All values are finite. |
| `domain` | Finite appearance inputs for floor/ink brightness, exposure, noise, shadow and RGB tint. |

All v1 numeric pose, domain and camera values must be finite. Camera width and height are bounded to 8–4096 pixels by the current producer and validator. Consumers should avoid assuming a particular resolution, camera, architecture or preprocessing pipeline.

There is no ignore label in v1. The value 255 is invalid, as are all mask values other than 0 and 1. A richer label vocabulary or ignore value requires an explicit future schema version or an explicit class registry; it must not redefine these v1 IDs.

## Paths, images and validation

Sample paths must be exactly `images/<sample_id>.png` and `masks/<sample_id>.png`; alternate contained paths are not valid in v1. A validator resolves each path and rejects traversal and symlinks that escape the dataset directory. Paths must resolve to regular files contained within the dataset root.

RGB files must decode as RGB8 and masks as single-channel L8. Both files must have the dimensions stated in the row and `dataset.json`. Mask bytes must be exactly 0 or 1. Unknown dataset and course schema versions, invalid class names, missing or duplicate rows, invalid split counts, non-finite numeric data, invalid PNGs and path escapes are errors.

Run the built-in validator with:

```sh
cargo run -- validate --dataset fixtures/dataset-v1
```

The validator also checks each recorded sample seed against its course seed and frame index, verifies finite pose/domain metadata, confirms that all expected frames are present, and rejects equivalent full route families that cross splits. Pose/domain values are provenance-bearing metadata; validators do not assume that a newer v1 implementation can reproduce values from an older sampler revision.

## Splits and reproducibility

The exporter assigns complete courses to splits: the first `test_courses` indices are test, the next `val_courses` are validation, and all later indices are training. No frame from a course may appear in multiple splits.

The v1 layout-family key is the full signed turn sequence of a route, canonicalized across global rotation, translation, reversal and reflection. A repeated canonical sequence may be assigned only to one split. The key captures exact route-shape equivalence; it does not claim that layouts with shared local motifs are independent. Producers should allocate future split groups by independent world/layout family and real capture session, rather than randomizing frames.

Each course has its own recorded seed. Frame seeds derive from that course seed and frame index, so image, mask, course and sample-row bytes are deterministic across worker counts. `dataset.json` records the selected worker count, so that one option differs when worker counts differ. Reproducibility also depends on the generator version/commit, rule profile, camera and render profile.

World axes are X east, Y south, with height up. Positive heading turns from X toward Y. Camera forward/right offsets are robot-relative; camera yaw is relative to robot heading, pitch is positive downward, and roll rotates image axes clockwise in the projection calculation. Intrinsics use pixels and rays through pixel centers. Distances are metres and angles radians except camera configuration fields explicitly named with `_deg`.

Course files contain the course schema, seed, effective rules, grid and ordered route. Tiles contain integer cell coordinates, catalogue kind, quarter-turn rotation, entry and exit port IDs, and gap in metres. The course catalogue and tile fields define the line segments; the first and last route ports are entry and exit termini.
