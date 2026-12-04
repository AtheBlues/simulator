# Contributing

Follow the README setup and use English for code and developer documentation. Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` and, from training, `../.venv/bin/python -m unittest discover -s tests`. Run a small export and CPU train/evaluate cycle for changes that cross the Rust and Python boundary.

Discuss changes with the team through its private review workflow while development is unpublished. Include a seed, command and expected behavior for bugs. Keep private robot data and generated bulk artifacts out of patches. Submit original or authorized contributions under AGPL-3.0-only and identify any third-party material and its terms.
