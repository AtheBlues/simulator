# Rules and geometry

## Rule sources and scope

The profile is based on the official English [RoboCupJunior Rescue Line Rules 2027](https://junior.robocup.org/wp-content/uploads/2026/11/RCJRescueLine2027-final.pdf), last updated **2026-11-12**. Section 3.1 (p. 15) specifies 30 cm square tiles; section 3.3 (p. 16) specifies a 1–2 cm black line; section 3.6 (p. 17) specifies perpendicular intersections with three or four branches. That section specifies green 25 × 25 mm direction markers placed just before intersections, says to continue straight when an intersection has no green marker, and describes two markers on opposite sides of the line as a dead-end U-turn cue. The configured 30 cm tiles and 1.5 cm line fit those dimensions.

As checked on **2026-12-11**, RoboCup Germany's [Junior Finals 2027 rules page](https://robocup.de/en/junior/rescue/line/regelwerke) says the international 2027 rules apply to **Rescue Line** at the Junior Finale; it lists 2024 rules separately for Rescue Line Entry. This documents the national finals page only. It does not establish the rules or supplements for an individual qualifier: the [Hamburg qualifier page](https://robocup.de/events/junior-finale-2027/qualifikationsturniere/hamburg) lists Rescue Line (Entry) without naming its applicable rule edition. Check the event organizer's instructions before using this profile as a competition-field specification. The international rules also direct teams to check later corrections and clarifications.

## Coordinate and tile geometry

Ports 0 through 3 are north, east, south and west in the simulator's X-east, Y-south world frame. Heading increases clockwise. Quarter-turns rotate catalogue ports. Straight and corner route tiles preserve the existing M1 geometry: corners use quadratic Bézier segments whose endpoints meet tile edges perpendicularly; straight-line gaps omit an explicit interval.

`Kind::Junction` retains the M1 route-plus-spur primitive. `Kind::Intersection` adds a planar T tile in course schema 2: `rotation` identifies its missing arm, all other three arms are rendered, and `entry`/`exit` select the traversed pair. Existing generated courses remain schema 1. The mirrored fixture is available as `Course::mirrored_fixture(false)` for a robot approaching from north and turning left onto the east arm, and `Course::mirrored_fixture(true)` for the reflected right turn onto the west arm. Each fixture includes a straight approach, the selected intersection route, a straight exit and an M1 quadratic corner.

The fixture places one 25 mm green square just before the intersection, offset to the side of its selected turn. This gives it a deterministic world-space center through `Tile::marker_center`. The side-offset position is a simulator fixture convention, not a reconstruction of every marker layout in the official diagrams and not a complete dead-end or four-way intersection model. The marker appears in RGB and has class ID 2 in `Scene::render_labeled`; that method's class IDs are 0 for other pixels, 1 for the black line, and 2 for the green marker. Existing `Scene::render` remains a binary 0/1 line-mask API. These fixtures make no claim about ramp height, obstacles, floor relief, or robot dynamics.

Run the gallery with one build job to emit rendered RGB, label, overlay and overview PNGs for both fixtures, along with marker coordinates in JSON:

```sh
cargo run --locked -j 1 --example render_gallery -- output/m2-worlds
```

Generated outputs are local artifacts; the images show the actual renderer output, not a hand-drawn mockup.


To use the fixtures from the public CLI:

```sh
sim=target/release/atheblues-simulator
"$sim" fixture --turn left --out output/left.json
"$sim" fixture --turn right --out output/right.json
"$sim" simulate --course output/left.json --out output/left-drive --frames
```

Dataset v1 exports continue to use course schema 1 and exact binary labels.
The standalone mirrored course files use schema 2. For a different planar
scale and line width, generate a course with
`--rules configs/rules/generic-flat-v1.json` and load it with `runtime --course`.
