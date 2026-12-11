# M1 integration

The local integration branch starts at M0 commit `5328098c45cca7388ffb8bc214e9044bb66ffae1`. Rendering and flat geometry, Python perception, and navigation run in isolated worktrees. The integration branch owns CLI wiring and end-to-end verification.

## Interface agreement

- World coordinates are metres, with X east, Y south and positive heading turning clockwise in the ground plane. Heading and angular velocity use radians and radians per second. Linear speed uses metres per second.
- The simulator advances a fixed time step. A frame belongs to the current tick, with its timestamp derived from the tick index. Missing, stale, and invalid inputs enter bounded recovery or stop according to the navigation state.
- The runtime observation is RGB8 in image coordinates. Segmentation uses L8 class IDs 0 (background) and 1 (visible black line), with 255 reserved for ignored training pixels. Masks returned by inference are in the original image coordinates. Confidence is a finite score in [0, 1].
- Navigation produces bounded linear and angular velocity, with a zero command in the stopped state. Course centreline, route intent, and rendered truth masks are available to the evaluator and explicit oracle diagnostics only.
- Synthetic data retains the v1 partitioning and schema. Any additional render options must be recorded with sufficient information to reproduce a frame.

## Reproduce the integrated demo

Install the CPU Python environment from the [README](../README.md), then run from the repository root with a fresh output directory.

```sh
export PYTHONPATH=training
ATHEBLUES_GENERATOR_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release -j 1
sim=target/release/atheblues-simulator
demo=output/m1-demo
mkdir -p "$demo"
"$sim" generate --seed 42 --out "$demo/course.json"
"$sim" render --course "$demo/course.json" --render-profile varied-v1 --out "$demo/preview"
"$sim" dataset --seed 20271211 --length 13 --samples 1200 --courses 40 \
  --val-courses 6 --test-courses 6 --workers 1 --render-profile varied-v1 \
  --out "$demo/dataset"
"$sim" validate --dataset "$demo/dataset"
.venv/bin/python -m atheblues_training.train --dataset "$demo/dataset" \
  --epochs 8 --checkpoint "$demo/model.safetensors"
.venv/bin/python -m atheblues_training.evaluate --dataset "$demo/dataset" \
  --checkpoint "$demo/model.safetensors" --overlay "$demo/prediction.png"
.venv/bin/python -m atheblues_training.infer --checkpoint "$demo/model.safetensors" \
  --input "$demo/preview/rgb.png" --output "$demo/predicted-mask.png"
"$sim" simulate --out "$demo/classical" --frames
"$sim" replay --input "$demo/classical/straight-gap/frames" --out "$demo/replay.jsonl"
"$sim" simulate --out "$demo/neural" --mask-program .venv/bin/python \
  --mask-arg=-m --mask-arg=atheblues_training.stream --mask-arg=--checkpoint \
  --mask-arg="$demo/model.safetensors"
```

`simulate` reports the selected pixel-driven run and a separately named route-oracle diagnostic. The benchmark includes two component fixtures and six generated eight-tile layouts. The segmentation partitions use thirteen-tile layouts. The optional `--robot` selects a [TOML robot profile](../configs/robot/provisional.toml). The optional `--render-profile varied-v1` on `simulate` varies the scene once per course while the controller uses the nominal camera calibration.

The local external mask process receives a little-endian 32-bit width and height followed by packed RGB8 bytes for each frame. It returns one byte per pixel (0 or 1) at original resolution. There is one outstanding frame per process and a 15-second response limit. The bundled Python process loads the weights once and sends predicted masks to the same geometry extraction used by the classical controller. Rust receives the mask and computes observation confidence from line support. It has no access to model weights or probabilities.
