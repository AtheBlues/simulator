# Dataset format v1

`dataset.json` records the integer schema version, generator package version, optional compile-time `ATHEBLUES_GENERATOR_COMMIT`, effective options, camera, rule profile and counts by split. The two class names are ordered by IDs 0 and 1. The default image size is 320 by 240.

The optional `options.render_profile` selects the rendering algorithm. Missing and `baseline` both select M0. `varied-v1` derives repeatable camera and appearance perturbations from the recorded frame seed and generator revision. The camera, pose and domain in v1 remain the inputs before these perturbations. Geometry is shared by the RGB image and visible-line mask. Photometric effects are applied to RGB.

Each `samples.jsonl` line contains:

| Field | Type and meaning |
| --- | --- |
| `sample_id` | String, unique in the run. Course and frame indices are zero-padded. |
| `image`, `mask` | Relative PNG paths. Images are RGB8. Masks are L8 with exact IDs 0 background and 1 visible black line. |
| `course_id`, `scene_id` | Strings. In v1 each course is one scene. |
| `frame_index`, `seed` | Nonnegative integers. The sample seed is course seed multiplied by 0x9e3779b97f4a7c15 plus frame index modulo 2^64. |
| `split` | String, train, val or test, assigned by course index. |
| `source_kind` | String, synthetic. |
| `width`, `height` | Positive integer pixel dimensions. |
| `pose` | `xy_m` with two floats, and `heading_rad`. |
| `domain` | Floats describing floor and ink brightness, exposure, noise amplitude and shadow multiplier. `tint` is an RGB multiplier triple. |

Course files contain the version, seed, effective rules, grid and ordered route. Each tile stores integer cell coordinates, catalogue kind, quarter-turn rotation, entry and exit port IDs, and gap in metres. The catalogue and tile fields define the line segments. The two outer route ports are entry and exit termini.

World X points east, Y south, and height increases up. Positive heading rotates from X toward Y. Camera offset is in the robot's forward and right directions, yaw is relative to heading, pitch is positive downward, and roll rotates image-plane axes clockwise in the ray calculation. Intrinsics use pixel units and sample pixel centers.

Equivalent turn sequences under rotation, translation, reversal and reflection are grouped by layout. The exporter chooses a unique sequence for each course. Different courses can still share local motifs. Export writes in worker-sized batches into a staging directory and publishes after writing the metadata. The validator checks containment, schema, partition counts, layout leakage and PNG types/classes. Validate unfamiliar runs before training.
