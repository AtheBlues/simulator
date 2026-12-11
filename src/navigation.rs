// SPDX-License-Identifier: AGPL-3.0-only
//! Headless flat-floor navigation. World +y points down in the overview, so
//! positive heading and angular velocity turn toward image right.
#[path = "navigation_pipe.rs"]
mod pipe;
#[path = "navigation_run.rs"]
mod runner;

pub use runner::{ReplayArgs, SimulateArgs, replay, simulate};

use crate::render::{Camera, Pose};
use anyhow::Result;
use image::RgbImage;
use serde::Serialize;

const STEP_MS: u64 = 50;
const DT: f64 = STEP_MS as f64 / 1000.0;
const MAX_SPEED: f64 = 0.19;
const MAX_TURN: f64 = 2.4;
const MAX_WHEEL_SPEED: f64 = 0.30;
const MIN_FORWARD_M: f64 = 0.01;
#[cfg(test)]
fn camera() -> Result<Camera> {
    Ok(crate::robot::RobotProfile::load(None)?.camera)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Observation {
    forward_m: f64,
    right_m: f64,
    confidence: f64,
}

/// Backends receive a single RGB8 frame and the fixed camera geometry contract.
trait Perception {
    fn observe(&mut self, rgb: &RgbImage) -> Result<Option<Observation>>;

    fn check_interrupted(&self) -> Result<()> {
        Ok(())
    }
}

struct Classical(Camera);

impl Perception for Classical {
    fn observe(&mut self, rgb: &RgbImage) -> Result<Option<Observation>> {
        if rgb.dimensions() != (self.0.width, self.0.height) {
            return Ok(None);
        }

        Ok(extract_line(
            self.0,
            |x, y| {
                let [r, g, b] = rgb.get_pixel(x, y).0.map(u16::from);
                (r + 2 * g + b) / 4
            },
            76,
            19,
        ))
    }
}

struct MaskPerception {
    camera: Camera,
    process: pipe::MaskProcess,
}

impl Perception for MaskPerception {
    fn observe(&mut self, rgb: &RgbImage) -> Result<Option<Observation>> {
        let mask = self.process.mask(rgb)?;
        Ok(extract_line(
            self.camera,
            |x, y| {
                if mask.get_pixel(x, y).0[0] == 1 {
                    0
                } else {
                    255
                }
            },
            76,
            19,
        ))
    }

    fn check_interrupted(&self) -> Result<()> {
        self.process.check_interrupted()
    }
}

/// Follow a narrow dark run from nearby rows to the lookahead. Ground distances
/// use the nominal pinhole model, so image perspective does not distort steering.
fn extract_line(
    camera: Camera,
    pixel: impl Fn(u32, u32) -> u16,
    threshold: u16,
    contrast: u16,
) -> Option<Observation> {
    let projection = camera.ground_projection(Pose {
        xy_m: [0.0; 2],
        heading_rad: 0.0,
    });
    let (width, height) = (camera.width, camera.height);
    let mut support = 0_u32;
    let mut target: Option<Observation> = None;
    for y in (0..height).rev().step_by((height / 36).max(1) as usize) {
        let row = f64::from(y) + 0.5;
        let pixel_stride = (width / 32).max(1);
        let mut best: Option<(f64, f64)> = None;
        let mut x = 0;
        let mut forward_at_best = 0.0;
        while x < width {
            if pixel(x, y) > threshold {
                x += 1;
                continue;
            }
            let start = x;
            while x < width && pixel(x, y) <= threshold {
                x += 1;
            }
            if start == 0 || x == width {
                continue;
            }
            let (Some(a), Some(b), Some([forward, offset])) = (
                projection(f64::from(start), row),
                projection(f64::from(x), row),
                projection(f64::from(start + x) / 2.0, row),
            ) else {
                continue;
            };
            let width_m = (a[0] - b[0]).hypot(a[1] - b[1]);
            if !(0.004..=0.052).contains(&width_m) || !(MIN_FORWARD_M..=0.185).contains(&forward) {
                continue;
            }
            let luminance = (start..x).map(|p| u32::from(pixel(p, y))).sum::<u32>() / (x - start);
            let left = pixel(start.saturating_sub(pixel_stride), y);
            let right = pixel((x + pixel_stride - 1).min(width - 1), y);
            if u32::from(left.min(right)) < luminance + u32::from(contrast) {
                continue;
            }
            let error = (offset - target.map_or(0.0, |p| p.right_m)).abs();
            let allowed = target.map_or(0.085, |p| 0.013 + 1.5 * (forward - p.forward_m));
            if error <= allowed && best.is_none_or(|(score, _)| error < score) {
                best = Some((error, offset));
                forward_at_best = forward;
            }
        }
        if let Some((_, right_m)) = best {
            support += 1;
            target = Some(Observation {
                forward_m: forward_at_best,
                right_m,
                confidence: (f64::from(support) / 8.0).min(1.0),
            });
            if forward_at_best >= 0.135 && support >= 3 {
                break;
            }
        }
    }
    target.filter(|_| support >= 2)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Follow,
    Uncertain,
    Recover,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
struct Command {
    speed_mps: f64,
    angular_radps: f64,
}

impl Command {
    fn bounded(speed: f64, angular: f64, track: f64) -> Self {
        let speed = speed.clamp(0.0, MAX_SPEED);
        let angular = angular.clamp(-MAX_TURN, MAX_TURN);
        let wheel_peak = speed + angular.abs() * track / 2.0;
        let scale = MAX_WHEEL_SPEED / wheel_peak.max(MAX_WHEEL_SPEED);
        Self {
            speed_mps: speed * scale,
            angular_radps: angular * scale,
        }
    }

    fn advance(self, pose: &mut Pose) {
        let delta = self.angular_radps * DT;
        let (sin, cos) = (pose.heading_rad + delta / 2.0).sin_cos();
        // Exact constant-wheel-speed arc, using the straight-line limit.
        let half = delta / 2.0;
        let distance = self.speed_mps * DT * if half == 0.0 { 1.0 } else { half.sin() / half };
        pose.xy_m[0] += distance * cos;
        pose.xy_m[1] += distance * sin;
        pose.heading_rad = (pose.heading_rad + delta + std::f64::consts::PI)
            .rem_euclid(std::f64::consts::TAU)
            - std::f64::consts::PI;
    }
}

struct Controller {
    state: State,
    last_tick: Option<u64>,
    last_good: Option<u64>,
    angular: f64,
    track_m: f64,
}

impl Controller {
    fn new(track_m: f64) -> Self {
        Self {
            state: State::Uncertain,
            last_tick: None,
            last_good: None,
            angular: 0.0,
            track_m,
        }
    }

    fn step(&mut self, tick: u64, frame: Option<(u64, Observation)>) -> Command {
        if self.state == State::Stop {
            return Command::default();
        }
        if self
            .last_tick
            .is_some_and(|last| tick != last.saturating_add(1))
        {
            self.state = State::Stop;
            return Command::default();
        }
        self.last_tick = Some(tick);
        if let Some((_, observation)) = frame.filter(|(stamp, o)| {
            *stamp == tick
                && o.forward_m.is_finite()
                && o.right_m.is_finite()
                && (MIN_FORWARD_M..=1.0).contains(&o.forward_m)
                && o.right_m.abs() <= 1.0
                && (0.25..=1.0).contains(&o.confidence)
        }) {
            self.last_good = Some(tick);
            self.state = if observation.confidence >= 0.6 {
                State::Follow
            } else {
                State::Uncertain
            };
            let curvature = 2.0 * observation.right_m
                / (observation.forward_m.powi(2) + observation.right_m.powi(2));
            let speed =
                MAX_SPEED * (0.45 + 0.55 * observation.confidence) / (1.0 + 0.09 * curvature.abs());
            self.angular = speed * curvature;
            return Command::bounded(speed, self.angular, self.track_m);
        }

        let absent = tick.saturating_sub(self.last_good.unwrap_or(0));
        if self.last_good.is_none() && absent < 20 {
            self.state = State::Uncertain;
            return Command::default();
        }
        let (speed, angular) = match absent {
            0..=7 => {
                self.state = State::Uncertain;
                (0.10, self.angular * 0.45)
            }
            8..=19 => {
                self.state = State::Recover;
                let direction = if self.angular < 0.0 { -1.0 } else { 1.0 };
                let sweep = if absent < 12 { direction } else { -direction };
                (0.0, 0.65 * sweep)
            }
            _ => {
                self.state = State::Stop;
                (0.0, 0.0)
            }
        };
        Command::bounded(speed, angular, self.track_m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    fn line(x: u32) -> RgbImage {
        let camera = camera().unwrap();
        RgbImage::from_fn(camera.width, camera.height, |u, _| {
            Rgb([if u.abs_diff(x) <= 3 { 20 } else { 230 }; 3])
        })
    }

    #[test]
    fn mirrored_rgb_lines_produce_opposite_steering() {
        let rgb = line(58);
        let mirror = image::imageops::flip_horizontal(&rgb);
        let mut backend = Classical(camera().unwrap());
        let right = backend.observe(&rgb).unwrap().unwrap();
        let left = backend.observe(&mirror).unwrap().unwrap();
        let a = Controller::new(0.14).step(0, Some((0, right)));
        let b = Controller::new(0.14).step(0, Some((0, left)));
        assert!(a.angular_radps > 0.0);
        assert_eq!(a.angular_radps, -b.angular_radps);
        assert_eq!(a.speed_mps, b.speed_mps);
    }

    #[test]
    fn empty_dark_uniform_and_wrong_size_frames_have_no_line() {
        let camera = camera().unwrap();
        let mut backend = Classical(camera);
        let (width, height) = (camera.width, camera.height);
        for rgb in [
            RgbImage::new(0, 0),
            RgbImage::new(width, height),
            RgbImage::from_pixel(width, height, Rgb([255; 3])),
            RgbImage::new(width - 1, height),
        ] {
            assert!(backend.observe(&rgb).unwrap().is_none());
        }
    }

    #[test]
    fn near_field_runs_do_not_hide_a_usable_target() {
        let camera: Camera = serde_json::from_value(serde_json::json!({
            "width": 96,
            "height": 72,
            "fx": 100.0,
            "fy": 100.0,
            "cx": 48.0,
            "cy": 36.0,
            "height_m": 0.17,
            "pitch_deg": 90.0,
            "yaw_deg": 0.0,
            "roll_deg": 0.0,
            "forward_m": 0.005,
            "right_m": 0.0
        }))
        .unwrap();
        let observation = extract_line(
            camera,
            |x, y| {
                let near = matches!(y, 33 | 35 | 37) && (45..52).contains(&x);
                let usable = matches!(y, 27 | 29 | 31) && (65..72).contains(&x);
                if near || usable { 0 } else { 255 }
            },
            76,
            19,
        )
        .unwrap();
        assert!(observation.forward_m >= MIN_FORWARD_M);
        assert!(observation.right_m.abs() > 0.01);
    }

    #[test]
    fn stale_future_and_missing_frames_lead_to_latched_stop() {
        let observation = Classical(camera().unwrap())
            .observe(&line(58))
            .unwrap()
            .unwrap();
        let mut controller = Controller::new(0.14);
        assert_eq!(controller.step(0, None), Command::default());
        assert_eq!(
            controller.step(1, Some((9, observation))),
            Command::default()
        );
        assert!(controller.step(2, Some((2, observation))).speed_mps > 0.0);
        for tick in 3..22 {
            let cmd = controller.step(tick, Some((2, observation)));
            assert!(cmd.speed_mps <= 0.10);
            assert!(cmd.angular_radps.abs() <= MAX_TURN);
        }
        assert_eq!(controller.state, State::Recover);
        assert_eq!(controller.step(22, None), Command::default());
        assert_eq!(controller.state, State::Stop);
        assert_eq!(
            controller.step(23, Some((23, observation))),
            Command::default()
        );
    }

    #[test]
    fn duplicate_tick_stops_and_wheel_speed_is_bounded() {
        let track = 0.5;
        let command = Command::bounded(100.0, -100.0, track);
        assert!(command.speed_mps <= MAX_SPEED);
        assert!(command.angular_radps.abs() <= MAX_TURN);
        assert!(command.speed_mps + command.angular_radps.abs() * track / 2.0 <= MAX_WHEEL_SPEED);
        let mut controller = Controller::new(track);
        controller.step(0, None);
        controller.step(0, None);
        assert_eq!(controller.state, State::Stop);
    }
}
