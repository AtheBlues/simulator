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

## Verification

The local changes came from the navigation worktree (`4a18ed6`, with the writer fix and distinct-layout correction from `73bce58` and `6a730a1`), perception (`f8739f9`), and rendering (`13a0973`). The render worker's standalone unused-code annotations were unnecessary after integration. The integrated generator code is at `d509fad`.

- Rust 1.98.1 passed `cargo fmt --check`, `cargo clippy --locked -j 1 --all-targets -- -D warnings`, and `cargo test --locked -j 1 --all-targets`. The latter ran 16 application tests and nine tests shared with the gallery example. CPython 3.11.18 with PyTorch 2.7.1+cpu passed all six Python tests with `PYTHONPATH=training .venv/bin/python -m unittest discover -s training/tests -v`.
- The baseline exporter reproduced all M0 course data, sample rows, RGB PNGs, masks and previews byte for byte. The six-frame varied export produced matching files with one and two workers. Rust validation accepted all exports. After canonicalizing topology under rotation, reflection and reversal, the M0, M1 and navigation layout sets were mutually disjoint. Both M1 profiles had identical course files and sample rows and used the same 28 training, six validation and six test layouts.
- The eight nominal classical cases were byte-identical across repeated summaries, telemetry and traces. PNG replay reproduced all 1,947 observations and commands exactly. Blacking out RGB at tick 10 latched a zero command at tick 29 and the controller stayed stopped after valid input resumed at tick 35. A TOML configuration with 128×96 projection and 0.16 m effective track width completed seed 11001 and its frames replayed with that profile.
- A capture-interface smoke test scored 12 explicitly synthetic frames from six layouts and sessions at original resolution. The simulator has no assembled-robot measurements or real capture results.

The Codespace reported two available logical CPUs, 7.8 GiB installed RAM and about 21 GiB free disk at start. PyTorch reported CUDA unavailable. The 1,200-frame varied export measured 49.4 frames/s and 123,493 PNG bytes per image/mask pair with one export worker. For a renderer-only comparison, `cargo run --locked --release -j 1 --example render_gallery -- output/m1-benchmark/gallery` produced a five-row RGB/mask/overlay gallery and course overview. With concurrent local jobs, the 96-render benchmark measured 39.6 baseline and 31.2 varied frames/s. These are local measurements under shared load.

## Segmentation results

The seed-42 M0 reproduction trained for 12 epochs on 80 frames. It scored 0.829 foreground IoU and 0.906 Dice on 20 test frames from one layout, with 73.3 s elapsed and 411 MiB peak process RSS during training. A four-frame overfit check reached 0.903 IoU on its own training frames.

Both bigger runs retained the 12-channel Segmenter and paired horizontal flip. Each ran eight epochs with seed 42 on 840 training frames. The baseline run used the M0 trainer pinned to one logical CPU and took 347.5 s. The varied run used the integrated one-thread trainer and took 207.4 s, peaking at 393 MiB RSS. Different concurrent jobs and thread settings limit the timing comparison. The following measures use 128×96 letterboxed labels and 180 frames across six independent test layouts per profile.

| Training set | Baseline test IoU / Dice | Varied test IoU / Dice |
| --- | ---: | ---: |
| M0, six layouts total | 0.825 / 0.904 | 0.681 / 0.810 |
| M1 baseline renders, 40 layouts total | 0.941 / 0.970 | 0.907 / 0.951 |
| M1 varied renders, 40 layouts total | 0.919 / 0.958 | 0.913 / 0.954 |

For comparison, repeat the dataset command with `--render-profile baseline` and a fresh output directory. Evaluate both checkpoints on both held-out profiles. `PYTHONPATH=training .venv/bin/python -m atheblues_training.mask_report --dataset DATASET --checkpoint WEIGHTS` measures predictions after inverse letterbox mapping. It groups by layout and by the baseline shadow multiplier recorded in sample metadata. Row coverage counts the ground-truth foreground rows with any overlap. Centroid error uses rows where both masks have foreground.

On the varied test profile, the bigger baseline model and varied-trained model scored source-resolution IoUs of 0.8712 and 0.8715. On the 72 frames with shadow multiplier below 0.72, IoU rose from 0.839 to 0.867. Across all 180 frames, the varied-trained model's centroid error rose from 2.52 px to 4.00 px. Its overlapping row fraction was 99.70%, with zero frames having visible labels and no overlap. The original M0 model missed one such frame and averaged 9.42 px on the compared rows. The smallest varied-trained layout score was 0.889 IoU at model resolution. The cached CPU predictor measured 14.6 ms median and 23.2 ms p95 on 320×240 varied frames under shared load, including preprocessing and mask restoration. The entire source-resolution scoring process peaked at 229 MiB RSS. These measurements do not establish Raspberry Pi performance.

## Navigation results

The fixed suite has six generated eight-tile layouts and two fixtures for a straight gap and left/right turns. The evaluator's separate route oracle completed 8/8 in every run with RMS cross-track error of 0.50–1.45 cm per case. The results below used camera pixels and the same bounded steering code. The external-mask runs streamed RGB through the cached SafeTensors model.

| Perception and camera profile | Completed | RMS cross-track per case | Peak cross-track |
| --- | ---: | ---: | ---: |
| Classical, nominal | 8/8 | 0.51–1.69 cm | 3.80 cm |
| Classical, varied | 8/8 | 1.13–2.10 cm | 5.07 cm |
| Baseline-trained model, nominal | 8/8 | 0.51–1.68 cm | 3.79 cm |
| Baseline-trained model, varied | 8/8 | 1.12–2.11 cm | 5.09 cm |
| Varied-trained model, nominal | 8/8 | 0.50–1.67 cm | 3.80 cm |
| Varied-trained model, varied | 8/8 | 1.12–2.10 cm | 5.08 cm |

The nominal varied-trained run took 29.1 s wall time including PNG recording for 1,950 ticks. A neural replay reproduced the 154 straight-gap observations and commands exactly. Predicted masks were inspected through an offline replay of the 153-tick classical pass and through the saved single-image prediction and overlays. In these flat cases both perception paths completed the suite, with nominal losses at the finish where the line ends. Cross-track error increased with camera variation. The test suite also includes a bounded stop on sustained RGB loss.

## Local artifacts and remaining gates

The main evidence is under ignored `output/m1-benchmark/`. Open `classical/summary.json`, `neural-varied-model/summary.json`, and `neural-varied-camera/summary.json` for per-case metrics. `gallery/gallery.png` shows geometry and appearance, `varied-on-varied-overlay.png` shows a predicted mask, and `replay.html` plays the recorded RGB, predicted masks and classical telemetry. `rust-checks.log`, `python-tests.log`, `replay-parity.log`, and `neural-replay-parity.log` record local verification. The SafeTensors manifest fixes preprocessing, generator revision, split counts and the run settings. All data, weights, images and logs stay local.

The simulated floor is flat. Junction spurs have no branch-selection semantics, and height, marker signalling, collisions, motion blur, and lens distortion are outside the verified geometry. The lighting perturbations approximate sensor and environmental effects. The verified model runtime is CPU PyTorch with SafeTensors. ONNX parity was not run because its dependencies were absent from the pinned environment. The next measurement is raw camera access and a calibration and evaluation set across separate days and layouts, followed by inference latency on the Pi 4. Verify the Hamburg rules with the qualifier before testing competition-specific behavior.
