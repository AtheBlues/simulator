# Dataset interchange contract v1

**Status:** public, implemented on the M1 baseline
**Schema:** `dataset.json.schema = 1`; course JSON uses `schema = 1`
**Normative format guide:** [Dataset format v1](../dataset-format.md)

This contract is an implementation-neutral interchange format for synthetic RGB observations and ground-truth labels. It does not impose a model, input resolution, image normalization, resize policy, architecture or training method. A consumer may use the RGB data with classical vision, a neural network, a simulator replay tool or another task-specific pipeline.

## Package layout

```text
dataset/
  dataset.json
  samples.jsonl
  courses/
    course-000000.json
  images/
    frame-000000-000000.png
  masks/
    frame-000000-000000.png
```

`dataset.json` describes the run and its effective generation configuration. `samples.jsonl` has one JSON object per sample. Course JSON records the generated route. `previews/` may be present but is not part of the interchange contract.

## Compatibility rules

1. A v1 consumer accepts only integer schema version 1 for the dataset and course artifacts. It reports an unsupported version with the artifact name and version. `generator_version` is producer provenance, not a schema selector.
2. The class list is exactly `["background", "visible_black_line"]`. A label PNG is single-channel 8-bit, where pixel value 0 means background and pixel value 1 means visible black line. No other value, including 255, has a v1 meaning.
3. RGB PNGs are 8-bit three-channel RGB. Rows declare positive `width` and `height`; these match the camera metadata and both PNG files. There is no fixed resolution.
4. Image and mask names in generated v1 data are `images/<sample_id>.png` and `masks/<sample_id>.png`. Paths are relative to the dataset root, normalized, and must resolve to regular files contained within that root. Absolute paths, traversal, and symlink escapes are invalid.
5. Pose, domain and camera numbers are finite. `pose.xy_m` is a world position in metres and `pose.heading_rad` is in radians. All numeric units and axis conventions are described in the format guide.
6. Generated rows use `source_kind = "synthetic"`, and `scene_id` equals `course_id`. `sample_id` is unique. The row split agrees with its course's split, and all expected frames appear exactly once.
7. Unsupported schema versions, class tables, split names, inconsistent counts, invalid dimensions, malformed PNG types, labels outside 0/1, non-finite numeric values, and paths outside the package are validation errors.

V1 class IDs are stable. New classes, instance labels, ignore IDs or task-specific masks require a separately identified registry and/or an explicit schema extension. They must not silently change the meaning of class 1 or add 255 as an implicit ignore value.

## Splits and determinism

Every frame from one course belongs to the same split. The v1 route-family key is the complete signed turn sequence canonicalized across translation, global rotation, traversal reversal and reflection. A canonical family may not appear in more than one split. The key captures full route-shape equivalence; it does not identify every pair of layouts that share only a local motif. A downstream producer that adds real captures must group by independent layout family and capture session before assigning splits.

Each sample seed is derived from its course seed and frame index modulo 2^64. Rendering, course files, sample rows and image/mask artifacts are byte-stable across worker counts for the same generator, seed, camera, rules and render profile. The metadata records the worker count, so `dataset.json` itself is expected to differ when only worker count changes.

## Minimal consumer example

The public [Python reader](../../examples/read_dataset.py) uses Pillow only for PNG decoding. It checks each visited row, referenced course schema, classes, dimensions, and PNG encoding; it returns original RGB pixels and integer masks without resizing or normalization. It is a row reader, not the complete package validator. Before using a dataset for training, evaluation, or split-sensitive work, run the simulator's full `validate` command; a limited read can stop before package-wide counts and route-family boundaries are checked.

```sh
python -m pip install Pillow
python examples/read_dataset.py fixtures/dataset-v1
```

The checked-in fixture is a small validation target that does not require network access, model files or training dependencies. Rust users can validate it using `cargo run -- validate --dataset fixtures/dataset-v1`.

## Producer validation

Before sharing a dataset, run the simulator's `validate` command. It verifies schema versions, producer metadata, camera and course settings, exact classes, family split boundaries, sample IDs and seed derivation, finite pose/domain metadata, path containment, RGB8/L8 encoding, dimensions and mask IDs. Pose/domain values are recorded provenance; the validator does not require a current sampler to reproduce metadata from another generator revision. A consumer should still enforce filesystem containment and image validity when opening data supplied by another party.
