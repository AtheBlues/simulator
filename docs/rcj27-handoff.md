# RCJ27 simulator handoff

## Verified public source pin

On 2026-12-12, the public `AtheBlues/simulator` branch `refs/heads/main`
resolved to `dea735f237197c00f1235909e436528d9acf4591`. This worktree is at
the same commit. It is a reachable public source pin implementing
[dataset v1](contracts/dataset-v1.md) and [runtime v1](contracts/runtime-v1.md).
This verifies source availability and the documented interface; it does not
reproduce the acceptance measurements below or establish private consumer
integration.

Use a fresh checkout to reproduce the public baseline. No source bundle is
needed.

```sh
set -eu
public_revision=dea735f237197c00f1235909e436528d9acf4591
git clone https://github.com/AtheBlues/simulator.git simulator-public
git -C simulator-public checkout --detach "$public_revision"
[ "$(git -C simulator-public rev-parse HEAD)" = "$public_revision" ]
(cd simulator-public && ATHEBLUES_GENERATOR_COMMIT="$public_revision" cargo build --locked --release)
sim="$PWD/simulator-public/target/release/atheblues-simulator"
mkdir -p simulator-public/output
out="$(mktemp -d simulator-public/output/rcj27-acceptance.XXXXXX)"
"$sim" dataset --seed 42 --samples 24 --workers 2 --out "$out/dataset"
"$sim" validate --dataset "$out/dataset"
"$sim" fixture --turn left --out "$out/left.json"
"$sim" fixture --turn right --out "$out/right.json"
python3 simulator-public/examples/runtime_client.py --simulator "$sim" \
  --course "$out/left.json" --steps 2 --record "$out/left-runtime" \
  --evaluator-out "$out/left-truth.jsonl"
python3 simulator-public/examples/runtime_client.py --simulator "$sim" \
  --replay "$out/left-runtime" --course "$out/left.json"
```

The example runtime client has a 1,000-step limit. These commands exercise the
public interface; they do not establish the separate five-map, 1,500-step
runtime-smoke acceptance target. That target needs a dedicated client and
evidence before it can be claimed. The runtime has no wall-clock pacing.

The subprocess protocol uses LF-delimited JSON headers and then exactly the
declared RGB payload bytes. Send `{"id":0,"op":"hello","version":1}`
followed by `{"id":1,"op":"reset","seed":42,"scenario":"file"}`.
Read one JSON header per reply, then consume exactly the declared byte count
before reading another header. A 320×240 frame has 960-byte stride and 230,400
RGB bytes. Each step uses a monotonically increasing request ID and a bounded
command:

```json
{"id":2,"op":"step","command":{"linear_m_s":0.1,"angular_rad_s":0.2},"dt_s":0.02}
```

Course schema 2 is used by the explicit planar T fixtures. Positive heading
rotates from world X east toward Y south. Approaching from north, the left
fixture selects east and the right fixture selects west. The 25 mm green
square is visible in RGB and has class 2 in the separate labeled gallery.
Dataset v1 classes remain 0 background and 1 visible black line. Course
selection, pose and scoring remain on the launcher and evaluator side.

## Historical M2 client pins and reports

The tested public source revision for the completion-aware runtime client and
strict dataset v1 validator was
`ed8fa2d8e5ef8c696440e8981ddbd9c2d21e1a7a`, based on M1
`a9f27c07439d9c7625cf69e7d714edb1fdcd1b07`. It writes a completion marker
that replay requires and checks encoded PNG bit depth and colour type before
decoding. The older integrated acceptance revision
`d0ffb0f108677d5eb0597991a7406ca42f3580ea` does not check recording
completion; treat recordings made with it as unverified and re-record them
before relying on them as complete. See [M2 verification](m2-verification.md)
for the historical public acceptance record.

An earlier pre-integration source patch linked M1 to runtime revision
`663d2cca779f29554dc65b4fd69e7b1f821fb990`. The second source patch linked
that runtime to mirrored integration revision
`4cbc97c25fbac08aecfb104a15932b7f464d7459`. The RCJ27 manager reported a
private observed closed loop on `663d2cc` covering 0.761 m in 4.4 s,
repeatable commands and evaluator output across reset, and a safe stop on the
ambiguous generated seed-42 junction. Those are historical reports from the
private consumer, not measurements reproduced by this public pin.

The [training migration record](training-migration.md) tracks the public
source pin, license declaration, and still-missing private import and gate
evidence. Keep captures, geometry, policy and model artifacts in their
authorized storage; they are not needed to use the public simulator contract.
