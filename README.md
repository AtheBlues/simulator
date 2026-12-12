# AtheBlues vision simulator

AtheBlues is building this tool for RoboCupJunior Rescue Line perception experiments. The project is intended for open source after team review. The local M0 implementation generates square-tile courses, renders a robot camera view and pixel labels, exports grouped datasets, and trains a small PyTorch segmentation model on CPU.

## Quick start

From the repository root, with Rust, Python 3.11 and uv installed:

```sh
cargo run --locked -- generate --seed 42 --out output/course.json
cargo run --locked -- render --course output/course.json --out output/preview
cargo run --locked --release -- dataset --seed 42 --samples 120 --out output/demo
cargo run --locked --release -- validate --dataset output/demo

uv venv --python 3.11 .venv
uv pip install --python .venv/bin/python --extra-index-url https://download.pytorch.org/whl/cpu -r training/requirements-cpu.txt
cd training
../.venv/bin/python -m atheblues_training.train --dataset ../output/demo --epochs 2 --checkpoint ../output/demo.safetensors
../.venv/bin/python -m atheblues_training.evaluate --dataset ../output/demo --checkpoint ../output/demo.safetensors --overlay ../output/prediction.png
```

## Dev container

Open this repository in VS Code and choose **Dev Containers: Reopen in Container**. Rust 1.98.1 and Python 3.11 match CI. The image includes Bun, Node.js and `uv`. First setup installs the CPU training dependencies and the Codex, Claude Code and Mistral Vibe CLIs. It downloads the PyTorch CPU wheel, so it can take several minutes.

The commands from the quick start work from the repository root inside the container. Start the agent CLIs with `codex`, `claude` or `vibe` and complete their account sign-in inside the container when prompted. Keep API keys and other credentials out of the repository.

Use fresh output paths when repeating these commands. Open the PNG files under `output/preview` for the tile overview, camera RGB, and overlay. Raw masks have values 0 and 1. The overlay marks foreground in green for inspection.

`src/track.rs` generates and validates the course. `src/render.rs` projects each pixel onto a flat floor with configurable camera intrinsics and extrinsics. `src/dataset.rs` writes PNG pairs and JSON metadata. The Python loader preserves the pair through resizing and augmentation. Use `--help` for CLI flags.

The 2027 profile borrows dimensions from the international rules. The modeled scenes cover straight lines, turns, explicit gaps and short junction spurs on flat tiles. Full competition geometry, calibrated cameras, ramps, obstacles, lens distortion and evaluation on real camera data remain future work.

The [M1 demo](docs/m1-integration.md) trains a perception model and runs a headless fixed-tick line follower from rendered RGB. The [provisional TOML profile](configs/robot/provisional.toml) sets the simulated camera and track width. Use `--render-profile varied-v1` for repeatable camera and appearance variation.

- [Dataset format](docs/dataset-format.md)
- [Rules and geometry](docs/rules-and-geometry.md)
- [Training](docs/training.md)
- [Sim-to-real plan](docs/sim-to-real.md)
- [Architecture decision](docs/decisions/0001-cpu-and-files.md)
- [Roadmap](ROADMAP.md)
- [Contributing](CONTRIBUTING.md)
- [AGPL-3.0-only](LICENSE) and [dependency and artifact licensing](docs/licensing.md)
