# Roadmap

- M0 implemented locally. Generate and validate flat courses, export PNG/JSONL data, and train and evaluate line segmentation on CPU.
- M1 local. Reproduce the [synthetic training and closed-loop demo](docs/m1-integration.md) with randomized camera and lighting, classical and learned perception, and deterministic replay. The camera and effective drive width are editable in the [provisional robot profile](configs/robot/provisional.toml).
- M2 planned. Verify raw capture on the selected camera, measure the chassis and camera mount, evaluate on separate real layouts and capture sessions, and benchmark on the onboard CPU. Add calibrated height, ramps, obstacles and occlusion after validating the flat-floor loop.
- M3 research. Evaluate reusable scenario interfaces, other sensors and reproducible reinforcement-learning environments once the perception contract is stable.
