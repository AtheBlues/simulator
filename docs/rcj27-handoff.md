# RCJ27 simulator handoff

The tested public source revision for the completion-aware runtime client and
strict dataset v1 validator is
`ed8fa2d8e5ef8c696440e8981ddbd9c2d21e1a7a`, based on M1
`a9f27c07439d9c7625cf69e7d714edb1fdcd1b07`. It implements
[dataset v1](contracts/dataset-v1.md) and [runtime v1](contracts/runtime-v1.md),
writes a completion marker that replay requires, and checks the encoded PNG
bit depth and colour type before decoding. The older
integrated acceptance revision `d0ffb0f108677d5eb0597991a7406ca42f3580ea`
does not check recording completion; treat recordings made with it as
unverified and re-record them before relying on them as complete. The source
bundle can be transferred privately to a simulator checkout that already has
the M1 base. No remote branch or release is required.

Run these command blocks from the private checkout root in one shell session.
The source is extracted into a detached worktree at the exact tested commit,
so local edits in the checkout cannot change the acceptance build. Each run
uses a new acceptance directory, so rerunning the setup after cleanup does not
collide with datasets or traces from an earlier run.

```sh
set -eu
tested_revision=ed8fa2d8e5ef8c696440e8981ddbd9c2d21e1a7a
git bundle verify /path/to/m2-source.bundle
git fetch --force /path/to/m2-source.bundle HEAD:refs/rcj27/m2-candidate
[ "$(git rev-parse refs/rcj27/m2-candidate)" = "$tested_revision" ] || { echo "bundle HEAD is not the tested revision" >&2; exit 1; }
mkdir -p output
source_dir="$(mktemp -d output/m2-source.XXXXXX)"
rmdir "$source_dir"
git worktree add --detach "$source_dir" "$tested_revision"
[ "$(git -C "$source_dir" rev-parse HEAD)" = "$tested_revision" ] || { echo "worktree is not the tested revision" >&2; exit 1; }
(cd "$source_dir" && ATHEBLUES_GENERATOR_COMMIT="$tested_revision" cargo build --locked --release)
sim="$source_dir/target/release/atheblues-simulator"
out="$(mktemp -d output/rcj27-acceptance.XXXXXX)"
"$sim" dataset --seed 42 --samples 24 --workers 2 --out "$out/dataset"
"$sim" validate --dataset "$out/dataset"
"$sim" fixture --turn left --out "$out/left.json"
"$sim" fixture --turn right --out "$out/right.json"
python3 "$source_dir/examples/runtime_client.py" --simulator "$sim" --course "$out/left.json" \
  --record "$out/left-runtime" --evaluator-out "$out/left-truth.jsonl"
```

For the private adapter, spawn the simulator in the simulator checkout
with the selected course, emitting evaluator truth to a fresh local path
accessible to the evaluator.

```sh
"$sim" runtime \
  --course "$out/right.json" \
  --evaluator-out "$out/right-truth.jsonl"
```

Send `{"id":0,"op":"hello","version":1}` followed by
`{"id":1,"op":"reset","seed":42,"scenario":"file"}`. Read one JSON header
per reply, then exactly the declared RGB bytes if the header has an
observation. A 320×240 frame has 960-byte stride and 230,400 RGB bytes.
A step sends a monotonically increasing request ID and a bounded command.

```json
{"id":2,"op":"step","command":{"linear_m_s":0.1,"angular_rad_s":0.2},"dt_s":0.02}
```

Course schema 2 is for the explicit planar T fixtures. Positive heading
rotates from world X east toward Y south. Approaching from north, the left
fixture selects east and the right fixture selects west. The 25 mm green
square is visible in RGB with class 2 in the separate labeled gallery.
Dataset v1 classes remain 0 background and 1 visible black line. Course
selection, pose and scoring remain on the launcher and evaluator side.

An earlier pre-integration source patch linked M1 to runtime revision
`663d2cca779f29554dc65b4fd69e7b1f821fb990`. The second source patch linked
that runtime to mirrored integration revision
`4cbc97c25fbac08aecfb104a15932b7f464d7459`. The RCJ27 manager reported a
private observed closed loop on `663d2cc` covering 0.761 m in 4.4 s,
repeatable commands and evaluator output across reset, and a safe stop on
the ambiguous generated seed-42 junction. Those measurements came from the
private consumer. The public simulator acceptance is recorded separately in
[M2 verification](m2-verification.md).

The [training migration manifest](training-migration.md) records the source,
dependencies and private confirmation gate. Keep private captures, geometry,
policy and model artifacts in the private checkout.

After the simulator and client commands finish, remove the temporary source
worktree while retaining the generated acceptance outputs. This also removes
the built binary. To restore it, rerun the setup block with the same bundle;
it creates a new worktree and a new acceptance directory.

```sh
git worktree remove --force "$source_dir"
```
