// SPDX-License-Identifier: AGPL-3.0-only
#[path = "runtime_faults.rs"]
mod faults;

use crate::{
    render::{Camera, Domain, Pose, Scene},
    track::{Course, Point, Rules},
};
use anyhow::{Result, ensure};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    f64::consts::PI,
    fs::{File, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    rc::Rc,
};

const VERSION: u64 = 1;
const MAX_REQUEST: usize = 16 * 1024;
const MAX_COURSE: u64 = 256 * 1024;
const MAX_SAFE_INT: u64 = (1 << 53) - 1;
const MAX_WIDTH: u32 = 640;
const MAX_HEIGHT: u32 = 480;
const MAX_REFLECTANCE: usize = 16;

#[derive(clap::Args)]
pub struct Args {
    /// Use a validated M1 course file instead of the seed-generated course.
    #[arg(long)]
    course: Option<PathBuf>,
    /// Write evaluator-only true state to a fresh JSONL file.
    #[arg(long)]
    evaluator_out: Option<PathBuf>,
    /// Enable trusted route metrics in the evaluator log.
    #[arg(long, requires = "evaluator_out")]
    evaluate_route: bool,
    /// Use runtime v2 with a versioned simulator fault profile.
    #[arg(long)]
    fault_profile: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Request {
    id: u64,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Hello {
        version: u64,
    },
    Reset {
        seed: u64,
        scenario: Option<Scenario>,
        #[serde(default)]
        robot: Drive,
        camera: Option<Value>,
        #[serde(default)]
        sensors: Sensors,
    },
    Observe,
    Step {
        command: Command,
        dt_s: f64,
    },
    Close,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Scenario {
    Generated,
    File,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Drive {
    track_m: f64,
    wheel_radius_m: f64,
    max_linear_m_s: f64,
    max_angular_rad_s: f64,
    max_wheel_m_s: f64,
    max_wheel_accel_m_s2: f64,
    lag_s: f64,
    slip_fraction: f64,
}

impl Default for Drive {
    fn default() -> Self {
        Self {
            track_m: 0.13,
            wheel_radius_m: 0.03,
            max_linear_m_s: 0.5,
            max_angular_rad_s: 5.0,
            max_wheel_m_s: 0.6,
            max_wheel_accel_m_s2: 3.0,
            lag_s: 0.05,
            slip_fraction: 0.0,
        }
    }
}

impl Drive {
    fn validate(self) -> Result<()> {
        ensure!(
            (0.02..=2.0).contains(&self.track_m)
                && (0.005..=0.5).contains(&self.wheel_radius_m)
                && (0.01..=5.0).contains(&self.max_linear_m_s)
                && (0.01..=40.0).contains(&self.max_angular_rad_s)
                && (0.01..=10.0).contains(&self.max_wheel_m_s)
                && (0.01..=100.0).contains(&self.max_wheel_accel_m_s2)
                && (0.0..=2.0).contains(&self.lag_s)
                && (0.0..=0.5).contains(&self.slip_fraction),
            "drive setting out of range"
        );
        Ok(())
    }

    fn targets(self, command: Command) -> [f64; 2] {
        if command.stop {
            return [0.0; 2];
        }
        let v = command
            .linear_m_s
            .clamp(-self.max_linear_m_s, self.max_linear_m_s);
        let turn = command
            .angular_rad_s
            .clamp(-self.max_angular_rad_s, self.max_angular_rad_s)
            * self.track_m
            * 0.5;
        let scale = self.max_wheel_m_s / (v.abs() + turn.abs()).max(self.max_wheel_m_s);
        [(v + turn) * scale, (v - turn) * scale]
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    linear_m_s: f64,
    angular_rad_s: f64,
    #[serde(default)]
    stop: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Sensors {
    enabled: bool,
    encoders: bool,
    positions_m: Vec<Point>,
    radius_m: f64,
    black: f64,
    white: f64,
    ambient: f64,
    noise_amplitude: f64,
}

impl Default for Sensors {
    fn default() -> Self {
        Self {
            enabled: true,
            encoders: false,
            positions_m: [-0.04, -0.02, 0.0, 0.02, 0.04]
                .map(|right| [0.07, right])
                .to_vec(),
            radius_m: 0.003,
            black: 0.1,
            white: 0.9,
            ambient: 0.45,
            noise_amplitude: 0.0,
        }
    }
}

impl Sensors {
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX_REFLECTANCE).contains(&self.positions_m.len())
                && self
                    .positions_m
                    .iter()
                    .flatten()
                    .all(|v| (-1.0..=1.0).contains(v))
                && self.positions_m.windows(2).all(|p| p[0][1] < p[1][1])
                && (0.0..=0.05).contains(&self.radius_m)
                && (0.0..self.white).contains(&self.black)
                && (0.0..=1.0).contains(&self.white)
                && (0.0..=1.0).contains(&self.ambient)
                && (0.0..=1.0).contains(&self.noise_amplitude),
            "invalid reflectance calibration or positions"
        );
        Ok(())
    }
}

struct Motion {
    pose: Pose,
    wheel_m_s: [f64; 2],
}

impl Motion {
    fn advance(
        &mut self,
        drive: Drive,
        command: Command,
        dt: f64,
        travel_scale: [f64; 2],
        edge: f64,
        lag_s: [f64; 2],
    ) {
        let max_change = drive.max_wheel_accel_m_s2 * dt;
        let targets = drive.targets(command);
        for ((rate, target), lag) in self.wheel_m_s.iter_mut().zip(targets).zip(lag_s) {
            let response = if lag == 0.0 {
                1.0
            } else {
                -(-dt / lag).exp_m1()
            };
            *rate += ((target - *rate) * response).clamp(-max_change, max_change);
        }
        let [left, right] = std::array::from_fn(|i| self.wheel_m_s[i] * travel_scale[i]);
        let turn = (left - right) / drive.track_m * dt;
        let mid = self.pose.heading_rad + turn * 0.5;
        let half = turn * 0.5;
        let arc_scale = if half.abs() < 1e-8 {
            1.0
        } else {
            half.sin() / half
        };
        let distance = (left + right) * 0.5 * dt * arc_scale;
        self.pose.xy_m[0] = (self.pose.xy_m[0] + distance * mid.cos()).clamp(0.0, edge);
        self.pose.xy_m[1] = (self.pose.xy_m[1] + distance * mid.sin()).clamp(0.0, edge);
        self.pose.heading_rad = (self.pose.heading_rad + turn + PI).rem_euclid(2.0 * PI) - PI;
    }
}

fn runtime_camera(camera: Option<Value>) -> Result<Camera> {
    let Some(fields) = camera else {
        return Ok(serde_json::from_str(include_str!(
            "../configs/cameras/default.json"
        ))?);
    };
    let object = fields
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("camera must be an object"))?;
    for (field, value) in object {
        let limits = match field.as_str() {
            "width" => 8.0..=f64::from(MAX_WIDTH),
            "height" => 8.0..=f64::from(MAX_HEIGHT),
            "fx" | "fy" => 0.001..=10_000.0,
            "cx" | "cy" => -10_000.0..=10_000.0,
            "height_m" => 0.001..=5.0,
            "pitch_deg" => 0.0..=90.0,
            "forward_m" | "right_m" => -5.0..=5.0,
            "yaw_deg" | "roll_deg" => -360.0..=360.0,
            _ => anyhow::bail!("unknown camera field"),
        };
        ensure!(
            value
                .as_f64()
                .is_some_and(|number| limits.contains(&number)),
            "camera field {field} out of range"
        );
    }
    let camera: Camera = serde_json::from_value(fields)?;
    camera.validate()?;
    Ok(camera)
}

struct Episode {
    course: Rc<Course>,
    camera: Camera,
    sensors: Sensors,
    drive: Drive,
    domain: Domain,
    motion: Motion,
    seed: u64,
    frame_id: u64,
    time_us: u64,
    faults: Option<faults::Profile>,
    camera_history: faults::CameraHistory,
}

impl Episode {
    fn new(
        course: Rc<Course>,
        seed: u64,
        drive: Drive,
        camera: Option<Value>,
        sensors: Sensors,
        faults: Option<faults::Profile>,
    ) -> Result<Self> {
        drive.validate()?;
        sensors.validate()?;
        let camera = runtime_camera(camera)?;
        let size = course.rules.tile_m;
        let tile = &course.route[0];
        let xy_m = tile.path(0.25, size);
        let ahead = tile.path(0.26, size);
        let pose = Pose {
            xy_m,
            heading_rad: (ahead[1] - xy_m[1]).atan2(ahead[0] - xy_m[0]),
        };
        let (_, domain) = Scene::new(&course).sample(seed);
        let mut episode = Self {
            course,
            camera,
            sensors,
            drive,
            domain,
            seed,
            motion: Motion {
                pose,
                wheel_m_s: [0.0; 2],
            },
            frame_id: 0,
            time_us: 0,
            faults,
            camera_history: faults::CameraHistory::default(),
        };
        episode.record_capture();
        Ok(episode)
    }

    fn step(&mut self, command: Command, dt_s: f64) -> Result<()> {
        ensure!(
            command.linear_m_s.is_finite() && command.angular_rad_s.is_finite(),
            "command velocities must be finite"
        );
        let us = dt_s * 1_000_000.0;
        ensure!(
            (0.001..=0.1).contains(&dt_s) && (us - us.round()).abs() < 1e-8,
            "dt_s must be 0.001 to 0.1 seconds in whole microseconds"
        );
        let time_us = self.time_us + us.round() as u64;
        ensure!(
            time_us <= MAX_SAFE_INT,
            "episode clock limit reached; reset required"
        );
        let mut rng = self.rng(0x736c_6970);
        let profile = self.faults.unwrap_or_default();
        let slip = profile
            .wheel_slip_fraction
            .unwrap_or([self.drive.slip_fraction; 2]);
        let travel_scale = slip.map(|fraction| 1.0 - rng.random::<f64>() * fraction);
        let edge = f64::from(self.course.grid) * self.course.rules.tile_m;
        self.motion.advance(
            self.drive,
            command,
            us.round() / 1_000_000.0,
            travel_scale,
            edge,
            profile.wheel_lag_s.unwrap_or([self.drive.lag_s; 2]),
        );
        self.time_us = time_us;
        self.frame_id += 1;
        self.record_capture();
        Ok(())
    }

    fn record_capture(&mut self) {
        if let Some(profile) = self.faults {
            self.camera_history.push(self.capture(), profile);
        }
    }

    fn capture(&self) -> faults::Capture {
        faults::Capture {
            frame_id: self.frame_id,
            time_us: self.time_us,
            pose: self.motion.pose,
        }
    }

    fn rng(&self, stream: u64) -> ChaCha8Rng {
        self.frame_rng(self.frame_id, stream)
    }

    fn frame_rng(&self, frame_id: u64, stream: u64) -> ChaCha8Rng {
        ChaCha8Rng::seed_from_u64(self.seed ^ frame_id.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ stream)
    }

    fn reflectance(&self, scene: &Scene<'_>) -> Vec<f64> {
        let (sin, cos) = self.motion.pose.heading_rad.sin_cos();
        let [x, y] = self.motion.pose.xy_m;
        let r = self.sensors.radius_m;
        let mut rng = self.rng(0x7265_666c);
        self.sensors
            .positions_m
            .iter()
            .map(|&[forward, right]| {
                let center = [
                    x + cos * forward - sin * right,
                    y + sin * forward + cos * right,
                ];
                let (dx, dy) = (r * cos, r * sin);
                let samples = [[0.0, 0.0], [-dx, -dy], [dx, dy], [dy, -dx], [-dy, dx]];
                let mean = samples
                    .into_iter()
                    .map(
                        |[dx, dy]| match scene.surface([center[0] + dx, center[1] + dy]) {
                            (_, true) => self.sensors.black,
                            (true, false) => self.sensors.white,
                            (false, false) => self.sensors.ambient,
                        },
                    )
                    .sum::<f64>()
                    / 5.0;
                let noise = (2.0 * rng.random::<f64>() - 1.0) * self.sensors.noise_amplitude;
                (mean + noise).clamp(0.0, 1.0)
            })
            .collect()
    }

    fn observe(&self) -> (Value, Vec<u8>) {
        let scene = Scene::new(&self.course);
        let time_s = self.time_us as f64 / 1_000_000.0;
        let mut observation = json!({
            "frame_id": self.frame_id, "time_s": time_s, "time_us": self.time_us,
        });
        let capture = match self.faults {
            Some(profile) => self.camera_history.delivered(self.frame_id, profile),
            None => Ok(self.capture()),
        };
        let rgb = match capture {
            Ok(capture) => {
                let (rgb, _) = scene.render(
                    self.camera,
                    capture.pose,
                    self.domain,
                    self.frame_rng(capture.frame_id, 0x7267_6221).random(),
                );
                let rgb = rgb.into_raw();
                observation["camera"] = json!({
                    "format": "RGB8", "width": self.camera.width, "height": self.camera.height,
                    "stride": self.camera.width * 3, "bytes": rgb.len(),
                    "time_s": capture.time_us as f64 / 1_000_000.0,
                });
                if self.faults.is_some() {
                    observation["camera_status"] = json!(if capture.frame_id == self.frame_id {
                        "current"
                    } else {
                        "delayed"
                    });
                    observation["camera"]["frame_id"] = json!(capture.frame_id);
                    observation["camera"]["time_us"] = json!(capture.time_us);
                }
                rgb
            }
            Err(status) => {
                observation["camera_status"] = json!(status);
                Vec::new()
            }
        };
        if self.sensors.enabled {
            observation["reflectance"] = json!(self.reflectance(&scene));
        }
        if self.sensors.encoders {
            observation["wheel_rad_s"] = json!(
                self.motion
                    .wheel_m_s
                    .map(|rate| rate / self.drive.wheel_radius_m)
            );
        }
        (observation, rgb)
    }
}

#[derive(Default)]
struct Session {
    ready: bool,
    last_id: Option<u64>,
    course_file: Option<Rc<Course>>,
    episode: Option<Episode>,
    faults: Option<faults::Profile>,
    evaluator_route: Option<crate::route::Route>,
    evaluate_route: bool,
}

#[derive(Default)]
struct Reply {
    fields: Value,
    rgb: Vec<u8>,
    close: bool,
}

impl Reply {
    fn observation(episode: &Episode) -> Self {
        let (info, rgb) = episode.observe();
        Self {
            fields: json!({"observation": info}),
            rgb,
            close: false,
        }
    }
}

type ProtocolResult = std::result::Result<Reply, (&'static str, String)>;

impl Session {
    fn version(&self) -> u64 {
        if self.faults.is_some() {
            faults::VERSION
        } else {
            VERSION
        }
    }

    fn handle(&mut self, Request { id, operation }: Request) -> ProtocolResult {
        let error = |code, message: &str| (code, message.to_owned());
        if id > MAX_SAFE_INT {
            return Err(error("invalid_id", "id must be a nonnegative safe integer"));
        }
        if self.last_id.is_some_and(|last| id <= last) {
            return Err(error("stale_id", "id must increase within the connection"));
        }
        self.last_id = Some(id);
        if matches!(operation, Operation::Close) {
            return Ok(Reply {
                close: true,
                ..Reply::default()
            });
        }
        if let Operation::Hello { version } = operation {
            if version != self.version() {
                return Err((
                    "unsupported_version",
                    format!("supported version is {}", self.version()),
                ));
            }
            self.ready = true;
            return Ok(Reply {
                fields: json!({"capabilities": {
                    "transport": "jsonl+rgb8", "max_request_bytes": MAX_REQUEST,
                    "max_width": MAX_WIDTH, "max_height": MAX_HEIGHT,
                    "max_reflectance_count": MAX_REFLECTANCE, "encoders": true,
                    "scenario": if self.course_file.is_some() {"file"} else {"generated"},
                    "min_dt_us": 1000, "max_dt_us": 100000,
                }}),
                ..Reply::default()
            });
        }
        if !self.ready {
            return Err((
                "hello_required",
                format!("send hello with version {} first", self.version()),
            ));
        }
        match operation {
            Operation::Reset {
                seed,
                scenario,
                robot,
                camera,
                sensors,
            } => {
                let active = if self.course_file.is_some() {
                    Scenario::File
                } else {
                    Scenario::Generated
                };
                if scenario.is_some_and(|scenario| scenario != active) {
                    return Err(error(
                        "invalid_reset",
                        "scenario does not match the launched mode",
                    ));
                }
                if seed > MAX_SAFE_INT {
                    return Err(error(
                        "invalid_reset",
                        "seed must be a nonnegative safe integer",
                    ));
                }
                let reset = || {
                    let course = match &self.course_file {
                        Some(course) => Rc::clone(course),
                        None => {
                            let rules: Rules = serde_json::from_str(include_str!(
                                "../configs/rules/rcj-2027.json"
                            ))?;
                            Rc::new(Course::generate(seed, 12, 8, rules)?)
                        }
                    };
                    Episode::new(course, seed, robot, camera, sensors, self.faults)
                };
                let episode = reset().map_err(|err| ("invalid_reset", err.to_string()))?;
                let mut reply = Reply::observation(&episode);
                reply.fields["sensors"] = json!(episode.sensors);
                self.evaluator_route = self.evaluate_route.then(|| {
                    let mut route = crate::route::Route::new(&episode.course);
                    route.initialize(episode.motion.pose.xy_m);
                    route
                });
                self.episode = Some(episode);
                Ok(reply)
            }
            Operation::Observe | Operation::Step { .. } => {
                let episode = self
                    .episode
                    .as_mut()
                    .ok_or_else(|| error("reset_required", "send a successful reset first"))?;
                if let Operation::Step { command, dt_s } = operation {
                    episode
                        .step(command, dt_s)
                        .map_err(|err| ("invalid_step", err.to_string()))?;
                }
                Ok(Reply::observation(episode))
            }
            Operation::Hello { .. } | Operation::Close => unreachable!(),
        }
    }
}

fn send(
    output: &mut impl Write,
    version: u64,
    id: Option<u64>,
    result: ProtocolResult,
) -> Result<bool> {
    let (header, bytes, close) = match result {
        Ok(mut reply) => {
            if reply.fields.is_null() {
                reply.fields = json!({});
            }
            reply.fields["id"] = json!(id);
            reply.fields["version"] = json!(version);
            reply.fields["ok"] = json!(true);
            (reply.fields, reply.rgb, reply.close)
        }
        Err((code, message)) => (
            json!({"id": id, "version": version, "ok": false, "error": {"code": code, "message": message}}),
            Vec::new(),
            false,
        ),
    };
    serde_json::to_writer(&mut *output, &header)?;
    output.write_all(b"\n")?;
    output.write_all(&bytes)?;
    output.flush()?;
    Ok(close)
}

fn parse_request(line: &[u8]) -> std::result::Result<Request, serde_json::Error> {
    let value: Value = serde_json::from_slice(line)?;
    if matches!(
        value.get("op").and_then(Value::as_str),
        Some("observe" | "close")
    ) && value
        .as_object()
        .is_some_and(|request| request.keys().any(|key| key != "id" && key != "op"))
    {
        return Err(<serde_json::Error as serde::de::Error>::custom(
            "unit operation contains unknown fields",
        ));
    }
    serde_json::from_value(value)
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut session: Session,
    mut evaluator: Option<&mut dyn Write>,
) -> Result<()> {
    let version = session.version();
    let mut line = Vec::new();
    loop {
        line.clear();
        // Take includes one sentinel byte and does not drain an oversized request.
        let count = (&mut input)
            .take((MAX_REQUEST + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if count == 0 {
            return Ok(());
        }
        if count > MAX_REQUEST || !line.ends_with(b"\n") {
            let code = if count > MAX_REQUEST {
                "request_too_large"
            } else {
                "unterminated_request"
            };
            send(
                &mut output,
                version,
                None,
                Err((
                    code,
                    "expected a newline-terminated request of at most 16384 bytes".into(),
                )),
            )?;
            return Ok(());
        }
        match parse_request(&line) {
            Ok(request) => {
                let id = (request.id <= MAX_SAFE_INT).then_some(request.id);
                let updates_state = matches!(
                    request.operation,
                    Operation::Reset { .. } | Operation::Step { .. }
                );
                let result = session.handle(request);
                if let (Ok(_), Some(evaluator), true, Some(episode)) = (
                    &result,
                    evaluator.as_deref_mut(),
                    updates_state,
                    &session.episode,
                ) {
                    let mut event: Value = serde_json::from_slice(&line)?;
                    event["frame_id"] = json!(episode.frame_id);
                    event["time_us"] = json!(episode.time_us);
                    event["pose"] = json!(episode.motion.pose);
                    event["wheel_m_s"] = json!(episode.motion.wheel_m_s);
                    if let Some(route) = &mut session.evaluator_route {
                        let position = episode.motion.pose.xy_m;
                        let error = route.measure(position);
                        let edge = f64::from(episode.course.grid) * episode.course.rules.tile_m;
                        event["route"] = json!({
                            "cross_track_m": error,
                            "progress_m": route.progress,
                            "length_m": route.length(),
                            "outcome": if route.finished(error) { "finished" } else { "running" },
                            "at_grid_boundary": position.into_iter().any(|v| v <= 0.0 || v >= edge),
                        });
                    }
                    serde_json::to_writer(&mut *evaluator, &event)?;
                    evaluator.write_all(b"\n")?;
                    evaluator.flush()?;
                }
                if send(&mut output, version, id, result)? {
                    return Ok(());
                }
            }
            Err(_) => {
                send(
                    &mut output,
                    version,
                    None,
                    Err(("invalid_request", "invalid JSON or request fields".into())),
                )?;
            }
        }
    }
}

pub fn run(args: Args) -> Result<()> {
    let faults = args
        .fault_profile
        .map(|path| -> Result<_> {
            let mut bytes = Vec::new();
            File::open(path)?.take(4097).read_to_end(&mut bytes)?;
            ensure!(bytes.len() <= 4096, "fault profile exceeds 4 KiB");
            let profile: faults::Profile = serde_json::from_slice(&bytes)?;
            profile.validate()?;
            Ok(profile)
        })
        .transpose()?;
    let course_file = if let Some(path) = args.course {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_COURSE + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_COURSE,
            "course file exceeds 256 KiB"
        );
        let course: Course = serde_json::from_slice(&bytes)?;
        course.validate()?;
        Some(Rc::new(course))
    } else {
        None
    };
    let mut evaluator = args
        .evaluator_out
        .map(|path| OpenOptions::new().write(true).create_new(true).open(path))
        .transpose()?;
    serve(
        io::stdin().lock(),
        io::BufWriter::new(io::stdout().lock()),
        Session {
            course_file,
            faults,
            evaluate_route: args.evaluate_route,
            ..Session::default()
        },
        evaluator.as_mut().map(|file| file as &mut dyn Write),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn exchange(requests: &[Value]) -> (Vec<(Value, Vec<u8>)>, Vec<Value>) {
        let input: String = requests
            .iter()
            .map(|request| format!("{request}\n"))
            .collect();
        let mut output = Vec::new();
        let mut truth = Vec::new();
        serve(
            Cursor::new(input),
            &mut output,
            Session::default(),
            Some(&mut truth),
        )
        .unwrap();
        let mut output = Cursor::new(output);
        let mut replies = Vec::new();
        loop {
            let mut line = String::new();
            if output.read_line(&mut line).unwrap() == 0 {
                break;
            }
            let reply: Value = serde_json::from_str(&line).unwrap();
            let bytes = reply["observation"]["camera"]["bytes"]
                .as_u64()
                .unwrap_or(0);
            let mut rgb = vec![0; bytes as usize];
            output.read_exact(&mut rgb).unwrap();
            replies.push((reply, rgb));
        }
        let truth = io::BufReader::new(truth.as_slice())
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        (replies, truth)
    }

    fn reset(id: u64) -> Value {
        let mut camera: Value =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        camera["width"] = json!(16);
        camera["height"] = json!(12);
        camera["fx"] = json!(12);
        camera["fy"] = json!(12);
        camera["cx"] = json!(8);
        camera["cy"] = json!(6);
        json!({"op":"reset","id":id,"seed":42,"camera":camera,
            "sensors":{"encoders":true}, "robot":{"slip_fraction":0.1}})
    }

    fn hello(id: u64) -> Value {
        json!({"op":"hello","version":1,"id":id})
    }

    fn step(id: u64, dt_s: f64) -> Value {
        json!({"op":"step","id":id,"dt_s":dt_s,
            "command":{"linear_m_s":0.2,"angular_rad_s":1.0}})
    }

    #[test]
    fn replay_framing_reflectance_and_truth_separation() {
        let (replies, truth) = exchange(&[
            hello(0),
            reset(1),
            step(2, 0.02),
            json!({"op":"observe","id":3}),
            reset(4),
            step(5, 0.02),
            json!({"op":"close","id":6}),
            reset(7),
        ]);
        assert_eq!(replies.len(), 7);
        let (reset, rgb) = &replies[1];
        assert_eq!(rgb.len(), 16 * 12 * 3);
        assert!(rgb.windows(2).any(|p| p[0] != p[1]));
        assert_eq!(
            reset["observation"]["reflectance"],
            json!([0.9, 0.9, 0.1, 0.9, 0.9])
        );
        for (a, b) in [(1, 4), (2, 3), (2, 5)] {
            assert_eq!(replies[a].0["observation"], replies[b].0["observation"]);
            assert_eq!(replies[a].1, replies[b].1);
        }
        let obs = &replies[2].0["observation"];
        assert_eq!(obs["time_us"], 20_000);
        assert_eq!(obs["camera"]["time_s"], obs["time_s"]);
        assert_eq!(obs["frame_id"], 1);
        assert_eq!(obs["camera"]["stride"], 48);
        assert_eq!(
            obs.as_object().unwrap().keys().cloned().collect::<Vec<_>>(),
            [
                "camera",
                "frame_id",
                "reflectance",
                "time_s",
                "time_us",
                "wheel_rad_s"
            ]
        );
        assert_eq!(
            obs["camera"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            ["bytes", "format", "height", "stride", "time_s", "width"]
        );
        assert_eq!(truth.len(), 4);
        assert_eq!(truth[1]["pose"], truth[3]["pose"]);
        assert_eq!(truth[1]["time_us"], obs["time_us"]);
    }

    #[test]
    fn unknown_fields_on_unit_operations_are_rejected_without_closing() {
        let (replies, _) = exchange(&[
            hello(0),
            json!({"op":"close","id":1,"extra":true}),
            reset(1),
            json!({"op":"observe","id":2,"extra":true}),
            json!({"op":"observe","id":2}),
            json!({"op":"close","id":3}),
        ]);
        assert_eq!(replies.len(), 6);
        for index in [1, 3] {
            assert!(replies[index].0["id"].is_null());
            assert_eq!(replies[index].0["error"]["code"], "invalid_request");
        }
        assert_eq!(replies[2].0["id"], 1);
        assert!(replies[2].0["ok"].as_bool().unwrap());
        assert_eq!(replies[4].0["id"], 2);
        assert!(replies[4].0["ok"].as_bool().unwrap());
    }

    #[test]
    fn hello_version_outside_u64_is_invalid_without_consuming_request_id() {
        let input = concat!(
            "{\"id\":0,\"op\":\"hello\",\"version\":18446744073709551616}\n",
            "{\"id\":0,\"op\":\"hello\",\"version\":1}\n",
        );
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, Session::default(), None).unwrap();
        let replies: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(replies.len(), 2);
        assert!(replies[0]["id"].is_null());
        assert_eq!(replies[0]["error"]["code"], "invalid_request");
        assert_eq!(replies[1]["id"], 0);
        assert!(replies[1]["ok"].as_bool().unwrap());
    }

    #[test]
    fn invalid_commands_leave_episode_unchanged() {
        let mut invalid_reset = reset(7);
        invalid_reset["sensors"]["positions_m"] = json!(vec![[0.0, 0.0]; 17]);
        let mut three_sensors = reset(9);
        three_sensors["sensors"]["positions_m"] = json!([[0.07, 0.0], [0.07, 0.02], [0.07, 0.04]]);
        let (replies, truth) = exchange(&[
            json!({"op":"hello","version":99,"id":0}),
            reset(1),
            hello(2),
            json!({"op":"observe","id":3}),
            reset(4),
            step(5, 0.02),
            step(5, 0.02),
            step(6, 0.0200001),
            invalid_reset,
            json!({"op":"observe","id":8}),
            three_sensors,
        ]);
        for (index, error) in [
            (0, "unsupported_version"),
            (1, "hello_required"),
            (3, "reset_required"),
            (6, "stale_id"),
            (7, "invalid_step"),
            (8, "invalid_reset"),
        ] {
            assert_eq!(replies[index].0["error"]["code"], error);
            assert!(replies[index].1.is_empty());
        }
        assert_eq!(replies[9].0["observation"], replies[5].0["observation"]);
        assert_eq!(truth.len(), 3);
        assert_eq!(
            replies[10].0["observation"]["reflectance"],
            json!([0.1, 0.9, 0.9])
        );
    }

    #[test]
    fn rejects_nonfinite_and_oversized_input() {
        let mut input = b"{\"op\":\"step\",\"id\":0,\"dt_s\":0.02,\"command\":{\"linear_m_s\":1e999,\"angular_rad_s\":0}}\n".to_vec();
        input.extend(vec![b' '; MAX_REQUEST + 1]);
        input.extend(b"\n{\"op\":\"hello\",\"id\":1,\"version\":1}\n");
        let mut output = Vec::new();
        serve(Cursor::new(input), &mut output, Session::default(), None).unwrap();
        let codes: Vec<Value> = output
            .lines()
            .map(|line| {
                serde_json::from_str::<Value>(&line.unwrap()).unwrap()["error"]["code"].clone()
            })
            .collect();
        assert_eq!(codes, ["invalid_request", "request_too_large"]);
    }

    #[test]
    fn differential_drive_turns_right_with_faster_left_wheel() {
        let drive = Drive {
            lag_s: 0.0,
            max_wheel_accel_m_s2: 100.0,
            ..Drive::default()
        };
        let start = || Motion {
            pose: Pose {
                xy_m: [1.0, 1.0],
                heading_rad: 0.0,
            },
            wheel_m_s: [0.0; 2],
        };
        let mut right = start();
        let mut left = start();
        let mut straight = start();
        let command = |angular_rad_s| Command {
            linear_m_s: 0.2,
            angular_rad_s,
            stop: false,
        };
        right.advance(drive, command(1.0), 0.1, [1.0; 2], 2.0, [drive.lag_s; 2]);
        left.advance(drive, command(-1.0), 0.1, [1.0; 2], 2.0, [drive.lag_s; 2]);
        straight.advance(drive, command(0.0), 0.1, [1.0; 2], 2.0, [drive.lag_s; 2]);
        assert!(right.wheel_m_s[0] > right.wheel_m_s[1]);
        assert!(right.pose.heading_rad > 0.0 && right.pose.xy_m[1] > 1.0);
        assert_eq!(right.pose.xy_m[0], left.pose.xy_m[0]);
        assert!((right.pose.xy_m[1] + left.pose.xy_m[1] - 2.0).abs() < 1e-12);
        assert_eq!(straight.pose.xy_m, [1.02, 1.0]);
        let saturated = Command {
            linear_m_s: f64::MAX,
            angular_rad_s: f64::MAX,
            stop: false,
        };
        straight.advance(drive, saturated, 0.1, [1.0; 2], 2.0, [drive.lag_s; 2]);
        assert_eq!(straight.wheel_m_s[0], drive.max_wheel_m_s);
        straight.advance(
            drive,
            Command {
                stop: true,
                ..saturated
            },
            0.1,
            [1.0; 2],
            2.0,
            [drive.lag_s; 2],
        );
        assert_eq!(straight.wheel_m_s, [0.0; 2]);
    }
}
