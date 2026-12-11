// SPDX-License-Identifier: AGPL-3.0-only
//! Headless flat-floor navigation. World +y points down in the overview, so
//! positive heading and angular velocity turn toward image right.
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
const WIDTH: u32 = 96;
const HEIGHT: u32 = 72;
const FOCAL: f64 = 72.0;
const CAMERA_HEIGHT: f64 = 0.17;
const PITCH_DEG: f64 = 55.0;
const CAMERA_FORWARD: f64 = 0.02;

fn camera() -> Result<Camera> {
    Ok(serde_json::from_value(serde_json::json!({
        "width": WIDTH, "height": HEIGHT, "fx": FOCAL, "fy": FOCAL,
        "cx": f64::from(WIDTH) / 2.0, "cy": f64::from(HEIGHT) / 2.0,
        "height_m": CAMERA_HEIGHT, "pitch_deg": PITCH_DEG, "forward_m": CAMERA_FORWARD,
        "yaw_deg": 0.0, "roll_deg": 0.0, "right_m": 0.0
    }))?)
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
}

struct Classical;

impl Perception for Classical {
    fn observe(&mut self, rgb: &RgbImage) -> Result<Option<Observation>> {
        if rgb.dimensions() != (WIDTH, HEIGHT) {
            return Ok(None);
        }

        Ok(extract_line(
            |x, y| {
                let [r, g, b] = rgb.get_pixel(x, y).0.map(u16::from);
                (r + 2 * g + b) / 4
            },
            76,
            19,
        ))
    }
}

/// Follow a narrow dark run from nearby rows to the lookahead. Ground distances
/// use the nominal pinhole model, so image perspective does not distort steering.
fn extract_line(
    pixel: impl Fn(u32, u32) -> u16,
    threshold: u16,
    contrast: u16,
) -> Option<Observation> {
    let (sin, cos) = PITCH_DEG.to_radians().sin_cos();
    let mut support = 0_u32;
    let mut target: Option<Observation> = None;
    for y in (0..HEIGHT).rev().step_by(2) {
        let v = (f64::from(y) + 0.5 - f64::from(HEIGHT) / 2.0) / FOCAL;
        let scale = CAMERA_HEIGHT / (sin + cos * v);
        let forward = CAMERA_FORWARD + scale * (cos - sin * v);
        if forward > 0.185 {
            break;
        }
        let metres_per_pixel = scale / FOCAL;
        let mut best: Option<(f64, f64)> = None;
        let mut x = 0;
        while x < WIDTH {
            if pixel(x, y) > threshold {
                x += 1;
                continue;
            }
            let start = x;
            while x < WIDTH && pixel(x, y) <= threshold {
                x += 1;
            }
            let width_m = f64::from(x - start) * metres_per_pixel;
            if start == 0 || x == WIDTH || !(0.004..=0.052).contains(&width_m) {
                continue;
            }
            let luminance = (start..x).map(|p| pixel(p, y)).sum::<u16>() / (x - start) as u16;
            let left = pixel(start.saturating_sub(3), y);
            let right = pixel((x + 2).min(WIDTH - 1), y);
            if left.min(right) < luminance + contrast {
                continue;
            }
            let offset = (f64::from(start + x) / 2.0 - f64::from(WIDTH) / 2.0) * metres_per_pixel;
            let error = (offset - target.map_or(0.0, |p| p.right_m)).abs();
            let allowed = target.map_or(0.085, |p| 0.013 + 1.5 * (forward - p.forward_m));
            if error <= allowed && best.is_none_or(|(score, _)| error < score) {
                best = Some((error, offset));
            }
        }
        if let Some((_, right_m)) = best {
            support += 1;
            target = Some(Observation {
                forward_m: forward,
                right_m,
                confidence: (f64::from(support) / 8.0).min(1.0),
            });
            if forward >= 0.135 && support >= 3 {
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
                && (0.01..=1.0).contains(&o.forward_m)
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
        RgbImage::from_fn(WIDTH, HEIGHT, |u, _| {
            Rgb([if u.abs_diff(x) <= 3 { 20 } else { 230 }; 3])
        })
    }

    #[test]
    fn mirrored_rgb_lines_produce_opposite_steering() {
        let rgb = line(58);
        let mirror = image::imageops::flip_horizontal(&rgb);
        let right = Classical.observe(&rgb).unwrap().unwrap();
        let left = Classical.observe(&mirror).unwrap().unwrap();
        let a = Controller::new(0.14).step(0, Some((0, right)));
        let b = Controller::new(0.14).step(0, Some((0, left)));
        assert!(a.angular_radps > 0.0);
        assert_eq!(a.angular_radps, -b.angular_radps);
        assert_eq!(a.speed_mps, b.speed_mps);
    }

    #[test]
    fn empty_dark_uniform_and_wrong_size_frames_have_no_line() {
        for rgb in [
            RgbImage::new(0, 0),
            RgbImage::new(WIDTH, HEIGHT),
            RgbImage::from_pixel(WIDTH, HEIGHT, Rgb([255; 3])),
            RgbImage::new(WIDTH - 1, HEIGHT),
        ] {
            assert!(Classical.observe(&rgb).unwrap().is_none());
        }
    }

    #[test]
    fn stale_future_and_missing_frames_lead_to_latched_stop() {
        let observation = Classical.observe(&line(58)).unwrap().unwrap();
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
