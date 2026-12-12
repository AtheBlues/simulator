# Runtime v2 fault scenarios

Runtime v2 is selected by the trusted launcher with
`runtime --fault-profile PATH`. Send `hello` with integer `version: 2` on
that process. All reply headers carry version 2, including errors and
replies before a successful hello. The default launcher accepts only
[version 1](runtime-v1.md) and uses its existing observation and evaluator
formats. A version mismatch returns `unsupported_version`.

Version 2 inherits the v1 request schema, request IDs, operations, step limits,
and JSON-line framing. Read one reply header, then drain exactly
`observation.camera.bytes` bytes when the camera object is present. A camera
object always has a packed RGB8 payload. When absent, the header LF is
immediately followed by the next reply header when a new request is sent.
Continue using one outstanding request.

## Camera sampling and delivery

The top-level observation clock and frame ID track accepted simulation steps.
Reflectance and wheel rates, when enabled, sample that current state.
Version 2 always supplies an observation `camera_status`.

| Status | Camera object and payload | Meaning |
| --- | --- | --- |
| `current` | Present | Capture and observation frame IDs match |
| `delayed` | Present | Capture belongs to an earlier simulation frame |
| `warming_up` | Absent | The episode has too few frames to deliver a delayed capture |
| `dropout` | Absent | The scheduled delivery for this observation was dropped |

A present camera includes capture `frame_id` and `time_us` in addition
to the existing metadata. Its `time_s` is capture time in seconds.
The renderer uses the capture's pose and frame seed. A delay of N frames
delivers capture k−N at observation k once k reaches N. This is measured in
accepted steps, even with variable timesteps. At positive frame IDs that
are multiples of the dropout period, `dropout` takes precedence over warm-up
and affects delivery only. The capture taken at a dropped delivery tick can
still appear later. Rejected requests and `observe` do not advance capture or
delivery. Repeated `observe` reproduces the same status, metadata and bytes.
Reset clears the capture history and returns frame zero.

## Fault profile and dynamics

The launcher reads a JSON object up to 4 KiB. Unknown fields and out-of-range
values are rejected before the runtime serves requests. The bundled
[smoke profile](../../configs/faults/planar-smoke-v1.json) uses synthetic values.

| Field | Default | Accepted values |
| --- | --- | --- |
| `schema` | Required | Integer 1 |
| `camera_delay_frames` | 0 | Integer 0–32 |
| `camera_drop_every` | No dropout | Positive unsigned 64-bit integer |
| `wheel_lag_s` | Reset robot's scalar lag on both wheels | Two values in [0, 2] s |
| `wheel_slip_fraction` | Reset robot's scalar slip on both wheels | Two values in [0, 0.5] |

Omit a wheel pair to use the reset setting. Pair order is left then right.
Each wheel uses its own first-order lag before acceleration limiting.
The seeded ground travel loss for each wheel is independently drawn
uniformly from zero to that wheel's slip fraction each step. Encoder readings
are signed shaft rates before slip. The v1 reset field
`sensors.noise_amplitude` works in both versions and adds independently
seeded noise to reflectance. The same build, profile, course, reset inputs
and accepted step sequence reproduce results on the tested platform.

## Trusted evaluation

Add `--evaluate-route --evaluator-out FRESH_PATH` with either runtime version.
This extends successful reset and step records in the existing trusted JSONL
log. The `route` object records `cross_track_m`, the approximate distance to
the centerline near the route cursor, `progress_m`, the monotonic distance
along that centerline from the first tile entrance, and `length_m`, the total
centerline length. The per-sample `outcome` is `running` or `finished`.
`at_grid_boundary` indicates center contact with the grid boundary.

The route cursor starts on the first tile and freezes when the robot is more
than 6 cm from the local route projection. Finish requires progress within
4.5 cm of the route end and local cross-track error of at most 4.5 cm. Large
movements or excursions can exceed the local projection window. The finish
flag is a geometric evaluator result and does not stop or change the runtime.
The route centerline continues through gaps. Ground truth, route intent and
course identity stay out of public responses. Keep the evaluator path, course
and launcher arguments on the trusted side. See the [regression world
reproduction](../world-regressions.md) for executable checks.
