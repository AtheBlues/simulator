# Contributing

Follow the README setup and use English for code and documentation. Run
`cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`
and `cargo test --locked --all-targets`. For changes to an integration
interface, also run the small public client or dataset example in the
[contracts](docs/contracts/README.md). Changes to the deprecated training
package should use the checks in the [migration manifest](docs/training-migration.md).

Discuss contribution and publication through the team's review workflow.
Include a seed, command and expected behavior for bugs. Keep private robot
data, weights and generated bulk artifacts out of patches. Submit original
or authorized contributions under AGPL-3.0-only and identify any third-party
material and its terms.
