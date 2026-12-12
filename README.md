# AtheBlues Simulator

A deterministic simulator for autonomous robotics projects. Generate a flat
world, render RGB observations and aligned labels with configurable camera
calibration, export grouped datasets, or run a controller against a local
simulation. Rescue Line is one scenario profile. The public simulator needs
Rust and no private model, calibration or controller.

## Quick start

From the repository root with Rust 1.98.1 and Python 3.11 for the optional
reader and controller examples. Use a fresh path for each run.

```sh
ATHEBLUES_GENERATOR_COMMIT="$(git rev-parse HEAD)" cargo build --locked --release
sim=target/release/atheblues-simulator
out=output/quickstart
"$sim" generate --seed 42 --out "$out/course.json"
"$sim" render --course "$out/course.json" --out "$out/preview"
"$sim" dataset --seed 42 --samples 24 --workers 2 --out "$out/dataset"
"$sim" validate --dataset "$out/dataset"
"$sim" simulate --out "$out/drive" --frames
"$sim" replay --input "$out/drive/straight-gap/frames" --out "$out/replay.jsonl"
```

Run the public subprocess and model-neutral dataset reader.

```sh
python3 examples/runtime_client.py --simulator "$sim" --record "$out/runtime"
python3 examples/runtime_client.py --simulator "$sim" --replay "$out/runtime"
python3 -m venv "$out/reader-venv"
"$out/reader-venv/bin/python" -m pip install Pillow==11.3.0
"$out/reader-venv/bin/python" examples/read_dataset.py "$out/dataset" --limit 3
```

Generate either mirrored intersection or use the alternate rule profile.

```sh
"$sim" fixture --turn left --out "$out/left.json"
"$sim" fixture --turn right --out "$out/right.json"
python3 examples/runtime_client.py --simulator "$sim" --course "$out/left.json"
"$sim" generate --rules configs/rules/generic-flat-v1.json --out "$out/generic.json"
```

Open the PNG previews for the top-down layout, camera RGB and pixel label
overlay. The dataset contains relative RGB8 and L8 PNG paths in
`samples.jsonl`, with 0 for background and 1 for the visible black line.
`simulate` runs the built-in RGB perception demo and a separately scored
route oracle. Recorded camera frames support offline replay of the
observation-driven run.

Keep generated data under ignored `output/` or outside the checkout.
The M1 export measured about 120 kB per PNG pair. Budget around 1.2 GB for
10,000 frames plus metadata and previews, then check available space.
Remove individual generated run directories after reviewing or saving the
artifacts you need.

## Dev container

Use **Dev Containers: Reopen in Container** for the pinned Rust and Python
tools. The container also provides Bun, Node.js and `uv`. Run
`bash .devcontainer/setup.sh` if you want the optional development agent
CLIs. The simulator CI builds, tests and validates a synthetic dataset
with no PyTorch installation.

## Optional legacy training environment

The retained M1 training recipes use a separate CPU environment. From the
repository root, create it before following the [training](docs/training.md)
or [M1 integration](docs/m1-integration.md) recipes. Run the training recipe
from `training/`; its dataset path refers to the quick-start output above. Run
the M1 integration recipe from the repository root.

```sh
python3.11 -m venv .venv
.venv/bin/python -m pip install --extra-index-url https://download.pytorch.org/whl/cpu -r training/requirements-cpu.txt
```

## Interfaces and scope

- [Public contracts](docs/contracts/README.md)
- [Runtime v1 transport smoke fixture](docs/runtime-smoke.md)
- [RCJ27 handoff](docs/rcj27-handoff.md) and [M2 verification](docs/m2-verification.md)
- [Dataset format and coordinates](docs/dataset-format.md)
- [Rules and geometry](docs/rules-and-geometry.md)
- [Sim-to-real evaluation](docs/sim-to-real.md)
- [M1 verification](docs/m1-integration.md)
- [Deprecated training migration](docs/training-migration.md)
- [Roadmap](ROADMAP.md) and [Changelog](CHANGELOG.md)
- [Contributing](CONTRIBUTING.md) and [Security](SECURITY.md)
- [AGPL-3.0-only](LICENSE) and [Dependency and artifact licensing](docs/licensing.md)
