# RCJ27 training migration

## Status

The public `training/` package remains deprecated and retained. The migration
gate is not complete, so this record does not propose deleting or relocating
it. Preserve its AGPL-3.0-only terms, upstream dependency notices, and public
history. Keep the model-neutral simulator client and public build independent
of PyTorch.

On 2026-12-12, public `AtheBlues/simulator` `refs/heads/main` was verified at
`dea735f237197c00f1235909e436528d9acf4591`; the current public handoff pin is
recorded in [RCJ27 simulator handoff](rcj27-handoff.md). The original public
training package first appears at
`cc17231d25feccebdb585f607edabdf8f1dfb54b`; the M1 integration revision is
`a9f27c07439d9c7625cf69e7d714edb1fdcd1b07`. These reachable public commits
identify the public source history. They do not identify a private import
commit or prove which exact files were imported into the RCJ27 checkout.

The public root license and `training/pyproject.toml` declare
`AGPL-3.0-only`. Keep that license and its notices with the public code.
No public record found here establishes the private import's source mapping,
any modifications made during import, or the complete provenance statement
from the importing maintainer.

The retained public package contains:

| Source under `training/` | Purpose |
| --- | --- |
| `pyproject.toml`, `requirements-cpu.txt` | Package metadata and pinned Python dependencies |
| `atheblues_training/__init__.py`, `data.py`, `model.py`, `train.py` | Package, paired source reader, preprocessing, network and training |
| `atheblues_training/evaluate.py`, `mask_report.py`, `real_eval.py` | Synthetic, full-resolution and capture evaluation |
| `atheblues_training/infer.py`, `inference.py`, `stream.py` | CLI, cached inference and binary perception subprocess |
| `tests/test_data.py`, `tests/test_inference.py`, `tests/test_real_eval.py` | Data, inference and capture-evaluation tests |

## Evidence and remaining gates

| Gate | Public evidence | Status |
| --- | --- | --- |
| Exact private source and import revision | Public source tree is reachable at `a9f27c07439d9c7625cf69e7d714edb1fdcd1b07`; no private import commit or source mapping is recorded. | Missing |
| License and provenance for the import | Public source declares AGPL-3.0-only and the root license applies to the public tree. No confirmation for the private import or its provenance is recorded. | Partial; private confirmation missing |
| Manifested checkpoint sidecar rejection | A public test covers a missing sidecar. The loader code also checks sidecar schema, filename, and digest, but no public tests exercise a mismatched filename or wrong digest. | Partial; two rejection cases missing |
| Interrupted publication | The publisher stages files and creates the manifest link before the weights link. No public fault-injection tests cover interruption at each final-path publication boundary or prove weights are never left visible without their matching manifest. | Missing |
| Orphan-safe retry | The code has a matching-orphan cleanup path. No public test proves retry removes only a recoverable orphan and never replaces an unrelated checkpoint. | Missing |
| Same-target concurrency | The publisher takes a nonblocking file lock. No public concurrent-writer test proves serialization or failure before publication. | Missing |

The M2 record reports six passing legacy Python tests and a local one-epoch
train/evaluate smoke. That is historical public evidence for the then-run
suite and basic I/O only; it is not evidence for the missing rejection,
interruption, retry, or concurrency cases above. The implementation and
current tests can be inspected in `training/atheblues_training/` and
`training/tests/`.

Until the missing evidence is supplied and the maintainer approves cleanup,
retain `training/`, its existing public tests and dependencies. Keep the
devcontainer and public CI model-free; they must not install or require
PyTorch. Do not copy private weights, captures, geometry, controller policy,
or credentials into this repository.

## Public source checkout

The public baseline is reachable directly; a source bundle is unnecessary.
For checkout and simulator reproduction commands pinned to the current public
main revision, see [RCJ27 simulator handoff](rcj27-handoff.md). The historical
M1 training source pin remains useful for review:

```sh
git clone https://github.com/AtheBlues/simulator.git simulator-public
git -C simulator-public checkout --detach a9f27c07439d9c7625cf69e7d714edb1fdcd1b07
test "$(git -C simulator-public rev-parse HEAD)" = \
  a9f27c07439d9c7625cf69e7d714edb1fdcd1b07
```

## Draft message to the RCJ27 manager

**Draft only; not sent.**

> Hi Jack,
>
> The public simulator is pinned at `dea735f237197c00f1235909e436528d9acf4591`,
> and the public training source is available at
> `a9f27c07439d9c7625cf69e7d714edb1fdcd1b07`. We are keeping `training/` in
> place until the private migration gates have independent evidence. Could you
> provide a redacted report with the exact source and import commits, any
> import changes, license/provenance confirmation, and test/tool versions?
>
> Please include separate pass/fail results for: rejection of a missing
> sidecar, a sidecar naming different weights, and a wrong weights digest;
> interruption at each publication boundary with no weights visible without
> the matching manifest; retry of a matching orphan without replacing an
> unrelated checkpoint; and two writers targeting the same path. A concise
> redacted summary is enough; no weights, captures, geometry, controller
> policy, or other private artifacts need to be transferred.
>
> Thanks.
