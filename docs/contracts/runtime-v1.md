# Simulator subprocess runtime v1

The runtime is a local executable interface for model-independent controllers. Build and exercise it with Python 3 and the Rust toolchain.

```sh
cargo build --locked -j 1
python3 examples/runtime_client.py --ppm /tmp/simulator-runtime.ppm
```

The client drives a fixed command sequence twice and hashes the observation metadata and RGB bytes to check replay. It also checks that `observe` repeats the current frame. The fixed command sequence is a transport demonstration. M1's built-in `simulate` command provides a separate RGB-driven demonstration.

The dedicated, frozen five-map transport/physics smoke fixture is documented
in [Runtime v1 transport smoke fixture](../runtime-smoke.md). It uses the
public stdin/stdout interface and keeps the example client's 1,000-step
record/replay limit unchanged.

Run against an existing course by passing its path to the launcher. The optional evaluator file must be a fresh path.

```sh
target/debug/atheblues-simulator generate --seed 42 --out /tmp/simulator-course.json
python3 examples/runtime_client.py --course /tmp/simulator-course.json --no-reflectance --evaluator-out /tmp/simulator-truth.jsonl
```

To capture commands, observation metadata and raw camera bytes, run the
example with `--record`, then use `--replay` to rerun those requests and
compare every observation and RGB payload.

```sh
set -eu
mkdir -p output
test ! -e output/runtime-record
python3 examples/runtime_client.py --record output/runtime-record
python3 examples/runtime_client.py --replay output/runtime-record
```

Use a new directory for the recording; the example refuses an existing path.
It contains `trace.jsonl` with requests and observations, `frames.rgb` with
their consecutive packed RGB8 payloads, and `complete.json` written only after
both trace files close successfully. Replay requires this completion record.
Use the same build and supply the same `--course` for a file-mode replay. The
example allows up to 1,000 steps. At the default size, each recorded frame
occupies 230,400 RGB bytes. The recording contains only data available to the
controller.

## Framing and negotiation

Send UTF-8 JSON objects, one per LF-terminated line on stdin. The request limit is 16,384 bytes including LF. Use one outstanding request and flush each write. Read one JSON header line from stdout, then read exactly `observation.camera.bytes` bytes when the header contains an observation. Pixel bytes can contain LF or any other value. The next header starts immediately after the final pixel byte. Drain that payload before sending another request. Stderr is reserved for process diagnostics. EOF or `close` ends the subprocess.

Every request has an integer `id` in 0 through 9,007,199,254,740,991, strictly increasing within the subprocess, plus an `op`. Every response echoes the ID and includes `ok` and `version`. Send `hello` with an unsigned 64-bit integer `version` before using the episode operations. Version `1` is supported; any other value in that range returns `unsupported_version` after validating and consuming the request ID. A negative, fractional or larger-than-64-bit version is an `invalid_request` with a null response ID and does not consume an ID. `observe` and `close` accept only `id` and `op`; other fields return `invalid_request` with a null response ID and leave the session open. A successful hello describes the selected scenario mode, protocol limits and optional sensors. Send `close` at any time.

Here is a request sequence for the generated scenario.

```jsonl
{"id":0,"op":"hello","version":1}
{"id":1,"op":"reset","seed":42}
{"id":2,"op":"observe"}
{"id":3,"op":"step","command":{"linear_m_s":0.1,"angular_rad_s":0.2},"dt_s":0.02}
{"id":4,"op":"close"}
```

`reset` accepts a nonnegative safe integer `seed` and optional `scenario` (`"generated"` or `"file"`), `robot`, `camera` and `sensors`. Scenario defaults to the launched mode and must match when supplied. Generated mode uses the stable M1 generator and bundled rules, with 12 tiles on an 8×8 grid. File mode loads and validates a schema 1 or 2 course, limited to 256 KiB, from the path supplied at process launch. The reset seed drives disturbances and camera appearance in both modes. Initial position and heading come from the first tile's path.

Responses to `reset`, `observe` and `step` carry a frame. Frame IDs and integer-microsecond timestamps start at zero on reset and advance once per successful step. `observe` repeats the same frame and measurements. Request IDs continue across resets and serve as command sequence IDs. Replay uses the same reset settings, input course, build and sequence of accepted steps. The simulator never consults elapsed wall time. Pair frames by reset request ID and episode-local `frame_id`.

The following is the JSON header for the default seed-42 reset (pretty-printed here). The five reflectance readings describe the initial sensor bar. The wire payload immediately following this header is 230,400 bytes.

```json
{
  "id": 1,
  "ok": true,
  "version": 1,
  "observation": {
    "frame_id": 0,
    "time_us": 0,
    "time_s": 0,
    "camera": {"width": 320, "height": 240, "format": "RGB8", "stride": 960, "bytes": 230400, "time_s": 0},
    "reflectance": [0.9, 0.9, 0.1, 0.9, 0.9]
  },
  "sensors": {
    "enabled": true,
    "encoders": false,
    "positions_m": [[0.07,-0.04],[0.07,-0.02],[0.07,0],[0.07,0.02],[0.07,0.04]],
    "radius_m": 0.003,
    "black": 0.1,
    "white": 0.9,
    "ambient": 0.45,
    "noise_amplitude": 0
  }
}
```

Image coordinates start at the upper left, with columns rightward and rows downward. Pixel centers are at half-integer coordinates. Channels are red, green and blue, with 8 bits per channel and no row padding. Stride is width × 3. Resolution is limited to 640×480 and each dimension is at least 8. Give the complete [M1 camera object](../../configs/cameras/default.json) to override its defaults. The camera schema uses degrees for mount angles. Runtime limits focal lengths to 0.001–10,000 px, principal points to ±10,000 px, height to 0.001–5 m, offsets to ±5 m, pitch to 0–90° and yaw and roll to ±360°.

## Drive and measurements

World X points east and Y south. In the chassis frame, X points forward and Y right. Positive linear velocity drives forward. Positive angular velocity turns clockwise when viewed from above, toward chassis right. Wheel order is left, then right. A positive in-place turn requests a positive left wheel speed and negative right wheel speed.

Both command velocities are required and finite. `stop: true` requests zero wheel targets subject to the same acceleration and lag as other commands. Timesteps range from 0.001 to 0.100 seconds in whole microseconds. The runtime first clamps chassis velocities, then scales both wheel targets together to respect their speed limit. It applies the first-order motor response and per-step acceleration limit, then integrates an arc using the resulting speeds. Slip independently multiplies each wheel's ground speed by a seeded factor in `[1-slip_fraction, 1]` per step. The robot's center is constrained to the course grid rectangle. This is a planar kinematic model with ideal wheel rate measurements and no object collision physics.

Partial `robot` and `sensors` objects override individual defaults.

| Robot field | Default | Range |
| --- | ---: | ---: |
| `track_m` | 0.13 | 0.02–2 |
| `wheel_radius_m` | 0.03 | 0.005–0.5 |
| `max_linear_m_s` | 0.5 | 0.01–5 |
| `max_angular_rad_s` | 5 | 0.01–40 |
| `max_wheel_m_s` | 0.6 | 0.01–10 |
| `max_wheel_accel_m_s2` | 3 | 0.01–100 |
| `lag_s` | 0.05 | 0–2 |
| `slip_fraction` | 0 | 0–0.5 |

Reflectance is enabled by default. Provide 1–16 `positions_m` pairs in `[forward, right]` metres, each coordinate in ±1 m, sorted by strictly increasing right coordinate. Readings follow that order. The simulator averages five samples in a cross within `radius_m` (0–0.05 m), using `black` on ink, `white` on modeled flooring and `ambient` outside flooring. Calibration values are in [0, 1] with black strictly below white. Seeded uniform noise of up to ±`noise_amplitude` (0–1) is added before clipping to [0, 1]. This is monochrome normalized reflectance. The full effective sensor configuration accompanies reset. Optional `wheel_rad_s` contains signed pre-slip left and right shaft rates at the frame timestamp. Disabled measurements are absent. Present measurements are valid in this model.

For example, the following reset requests three reflectance sensors and wheel rates.

```jsonl
{"id":1,"op":"reset","seed":42,"sensors":{"positions_m":[[0.07,-0.02],[0.07,0],[0.07,0.02]],"encoders":true}}
```

## Errors and evaluator output

```json
{"id":3,"ok":false,"version":1,"error":{"code":"invalid_step","message":"dt_s must be 0.001 to 0.1 seconds in whole microseconds"}}
```

Errors carry no binary payload. Invalid JSON, unknown operation or command fields, and unparseable numbers return `invalid_request` with a null ID. A parsed ID beyond the safe integer range returns `invalid_id`. Negative and noninteger IDs return `invalid_request` with a null ID. A reused or decreasing ID returns `stale_id`. Unsupported hello versions return `unsupported_version`. Missing handshake and reset return `hello_required` and `reset_required`. Invalid configuration and timestep return `invalid_reset` and `invalid_step`. A syntactically valid request with a fresh in-range ID consumes that ID even if the operation fails. Rejected operations leave the episode intact. An oversized line or EOF mid-line receives a final `request_too_large` or `unterminated_request` error, respectively, and terminates the stream.

Controller observations include only modeled sensor measurements and framing metadata. An evaluator can launch the simulator with `--evaluator-out PATH` to stream JSONL records after successful resets and steps. Each record retains the accepted input fields and adds `frame_id`, `time_us`, `pose` and `wheel_m_s`. Keep the launcher arguments and input course alongside these records to reproduce a run. The process exits on a log write failure. Evaluator logs grow with the number of steps. Keep the evaluator path on the trusted side of the process boundary and apply filesystem permissions when clients are untrusted. Access to the log and launcher course is controlled outside the protocol.
