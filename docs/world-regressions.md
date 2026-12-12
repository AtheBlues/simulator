# Planar world regressions

The reported RCJ27 stop at the ambiguous generated seed-42 junction is
historical evidence from the private consumer, recorded in the
[public handoff](rcj27-handoff.md). The fixtures here are independently
authored public regressions. Further shareable RCJ27 failure evidence was
unavailable during this implementation.

Runtime generated mode retains the existing generator and rules. Seeds
42, 137, 2027, 4096 and 9001 generate five distinct canonical layout groups.
The hand-authored [schema 2 courses](../fixtures/worlds-v1) are standalone
regressions. Both extended T mirrors share one canonical layout group.
The dataset generator and its split logic retain their existing inputs and
rules. Dataset v1 uses binary 0/1 masks even where a green marker appears in
RGB. The separate labeled gallery retains its existing marker class.

| Course | Seed | Coverage |
| --- | ---: | --- |
| `extended-t-left.json` | 2701 | Marked left turn, two straight exit tiles, then a curve and two post-curve tiles |
| `extended-t-right.json` | 2702 | Exact reflected layout with a right turn |
| `unmarked-junctions-gap.json` | 2703 | Two T junctions traversed straight with no markers, a 75 mm gap in the line centerline between them, and ordinary turns |
| `boundary-recovery.json` | 2704 | End-on approach to the grid boundary and reversal away from the boundary |

The international 2027 rules specify 30 cm tiles, a 1–2 cm line, up to 20 cm
in a straight-line gap with at least 5 cm of straight line before it, and
25 mm direction markers placed before perpendicular intersections. An
unmarked intersection calls for going straight. Two markers on opposite
sides of a line are a U-turn cue under §3.6. The stress cases here use a
choice of arms with absent markers and a synthetic hard grid clamp. The
boundary fixture deliberately reaches the field edge. These are partial
layouts with no competition-field certification. German Junior Finals
Rescue Line uses the international 2027 profile. Local qualifier supplements
remain unverified. [International 2027 rules, §§3.1–3.6](https://junior.robocup.org/wp-content/uploads/2026/11/RCJRescueLine2027-final.pdf)
· [German Junior Finals rules](https://robocup.de/en/junior/rescue/line/regelwerke)

Run the executable through the integration tests, including boundary
recovery, camera capture delay and dropout, evaluator isolation, and repeated
runs with a synthetic fault profile. Run the mirror geometry and gap checks
with the second command.

```sh
cargo test --locked -j 1 --test worlds
cargo test --locked -j 1 route::tests
```

To collect trusted truth in your own launcher, use a fresh output path and
send runtime v2 requests according to the
[fault contract](contracts/runtime-v2-faults.md).

```sh
target/debug/atheblues-simulator runtime \
  --course fixtures/worlds-v1/extended-t-left.json \
  --fault-profile configs/faults/planar-smoke-v1.json \
  --evaluate-route --evaluator-out /tmp/simulator-world-truth.jsonl
```

Physics remain planar with wheel kinematics and a robot-center grid clamp.
Ramps, obstacles, 3D occlusion, floor relief, recovery from physical drop-offs,
cross intersections, dual-marker U-turn scenes, and official scoring and
restart procedures are outside this slice.
