# M2 local verification

## Recovered baseline

The integration base is `3db8be25788afea8643fd5ec13a8bfe905900923`, the
tip of the prior M1 integration branch and of `origin/m1/integration` at
inspection. `origin/main` still pointed to the M0-era `5328098`. The M1
worktrees, local outputs and the existing devcontainer lockfile newline
edit in the original checkout were preserved. M2 work was performed from
the integration base in isolated worktrees.

Baseline verification with Rust 1.98.1 passed 16 application tests. The
existing release executable (generator code `d509fad`) generated, rendered
and validated a fresh seed-42 dataset of 24 samples across six layouts.
The RGB demo completed eight out of eight baseline cases. The separate
oracle also completed eight. Offline replay reproduced all 153 straight-gap
timestamps, observations and commands. Telemetry included evaluator pose
and route metrics only in the scenario run logs, outside the replay input.

CPython 3.11.18 in the existing legacy CPU environment passed the six
training-package unit tests. The old one-epoch train/evaluate CI smoke
also executed successfully against the 24-frame dataset and produced a
local checkpoint and overlay. Its four test frames scored zero foreground
IoU after one epoch. This exercise checked migration commands and I/O.

```sh
cargo test --locked
PYTHONPATH=training .venv/bin/python -m unittest discover -s training/tests -v
```

## Integrated acceptance

The executable used for the acceptance and performance runs was built at
`d0ffb0f108677d5eb0597991a7406ca42f3580ea`. This historical runtime client
does not write or require a recording completion marker, so those trace
directories cannot establish that an interrupted recording is complete.
Re-record any trace used as complete evidence with the client pinned in the
[RCJ27 handoff](rcj27-handoff.md). The branch combines worlds
`640e22c00dda54009ff1a20c6ac18d11a0fece0f`, the runtime
`663d2cca779f29554dc65b4fd69e7b1f821fb990`, and the dataset
`565c5f7ea0adb36d58d293e36028e8e0498d9299`.

```sh
cargo fmt --check
cargo clippy --locked -j 1 --all-targets -- -D warnings
cargo test --locked -j 1 --all-targets
ATHEBLUES_GENERATOR_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -j 1
```

All 28 simulator tests and 12 gallery-module tests passed. The documented
public quickstart and the CI smoke commands ran locally. The Python examples
used CPython 3.11.18 in a fresh environment with Pillow 11.3.0 and no
PyTorch. Both the generated 24-frame dataset and the checked-in 32×24
three-frame fixture validated. The M0 120-frame export and both 1,200-frame
M1 exports validated with the integrated binary. The fresh seed-42 baseline
run preserved prior samples, courses, preview and image/mask PNGs byte for byte.

The RGB-driven suite completed 8/8 existing cases. The separate oracle also
completed 8/8. Offline replay reproduced all 153 straight-gap observations
and commands. The two new schema-2 courses loaded through the public
runtime. At that revision, their RGB frames contained 279 and 277 marker pixels,
with mean columns 130.46 and 182.55 in 320-pixel frames. The subsequent
placement correction moved the squares flush against both black edges. The built-in
line follower stopped with zero command at tick 59 in both intersection
cases. The route oracle completed both. The public controller demonstration
does not implement green-marker branch selection.

Runtime v1 record/replay matched every observation and RGB payload for the
generated case and both mirrored cases. The traces held camera, reflectance
and clock fields. Evaluator logs separately held the pose and accepted
commands. The generic 40 cm profile also loaded and stepped with reflectance
disabled. The gallery was generated from the same world/render implementation
and visually checked for marker placement and label alignment.

```sh
sim=target/release/atheblues-simulator
out=output/m2-repro
"$sim" fixture --turn left --out "$out/left.json"
"$sim" fixture --turn right --out "$out/right.json"
cargo run --locked --release -j 1 --example render_gallery -- "$out/gallery"
for turn in left right; do
  "$sim" simulate --course "$out/$turn.json" --out "$out/$turn-drive" --frames
  python3 examples/runtime_client.py --simulator "$sim" --course "$out/$turn.json" \
    --record "$out/$turn-runtime" --evaluator-out "$out/$turn-truth.jsonl"
  python3 examples/runtime_client.py --simulator "$sim" --course "$out/$turn.json" \
    --replay "$out/$turn-runtime"
done
```

Local evidence is under ignored `output/m2/`. The logs are
`integrated-rust.log`, `integrated-acceptance.log` and `ci-smoke.log`.
`acceptance/gallery/intersection-gallery.png` is the rendered three-column
sheet. Its JSON metadata records the world-space centers and exact marker
class. The camera suite's `acceptance/drive/summary.json` and the mirrored
suite's `acceptance/{left,right}-drive/summary.json` include all outcomes.

## Export benchmark

Release build on four logical CPUs (AMD EPYC 7763), with 16 GiB free disk
before export. Each run rendered 240 varied-v1 frames at 320×240 across 12
layouts, using seed 42 and eight train, two validation and two test layouts.

```sh
sim=target/release/atheblues-simulator
for workers in 1 2; do
  time "$sim" dataset --seed 42 --samples 240 --courses 12 --val-courses 2 \
    --test-courses 2 --render-profile varied-v1 --workers "$workers" \
    --out "output/m2-repro/bench-$workers"
  "$sim" validate --dataset "output/m2-repro/bench-$workers"
done
```

| Workers | Wall time | Frames/s | Mean PNG pair bytes | Dataset bytes |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 3.29 s | 73.0 | 122,884 | 29,765,028 |
| 2 | 1.94 s | 123.4 | 122,884 | 29,765,028 |

All PNGs, course files, previews and sample rows matched byte for byte. The
manifest differed only in worker count. These are local CPU measurements.
The raw log is `output/m2/benchmark/benchmark.log`.

The model remains planar. The render gallery includes lighting and camera
variation, with no modeled relief or physical occlusion. Runtime v1 models
monochrome reflectance and optional ideal wheel rates. Object collisions,
ramps, IMU, sensor dropouts and hardware fidelity are outside this run.
