# Licensing

First-party Rust and Python code uses AGPL-3.0-only. See the [official license](../LICENSE) and [GNU application guidance](https://www.gnu.org/licenses/gpl-howto.html). The license permits commercial use subject to its terms. A future modified network service must offer corresponding source to remote users under section 13.

No legacy monorepo code or third-party tile artwork was imported. Cargo metadata for the locked graph declares permissive terms including MIT, Apache-2.0, BSD, Zlib and Unicode terms, with permissive alternatives on selectable dual-licensed crates. The pinned Python distributions include their own notices. PyTorch uses BSD-3-Clause and carries bundled component notices. Pillow declares MIT-CMU, and SafeTensors ships Apache-2.0 terms. Keep upstream notices with any distributions and inventory bundled native/Python notices before shipping binaries.

Generated datasets and model weights require separate provenance and terms before distribution. Consider CC0 for wholly original synthetic data, subject to maintainer approval. Local samples and weights are review artifacts. Public release requires team approval coordinated with the website.

## M2 inventory

The baseline `3db8be2` and locally known branch and remote refs were scanned
for model files, footage, generated datasets, environment files and large
blobs. The largest Git blob in those refs was the 34,523-byte AGPL license.
No matching artifact path, tracked LFS pointer or recognizable private-key
or token pattern was found in the baseline checkout. This was a targeted
scan of available refs and file patterns. The prior M1 workspace contains
ignored synthetic datasets, PNG replays and SafeTensors checkpoints. They
are local artifacts. The CI workflow contains no artifact upload step.
`output/`, virtual environments and common checkpoint and environment file
patterns are ignored.

The locked Cargo license inventory was collected with
`cargo metadata --locked --offline --format-version 1`. Its third-party
licenses offer permissive options, including MIT/Apache-2.0 alternatives
and platform-specific Unicode-3.0 terms. The optional legacy training
packages retain their pinned dependency and license notices. See the
[training migration](training-migration.md) for provenance and the
private import gate.
