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
