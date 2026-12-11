// SPDX-License-Identifier: AGPL-3.0-only
use crate::render::Camera;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RobotProfile {
    pub camera: Camera,
    pub drive: Drive,
    hardware: Hardware,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Drive {
    pub track_m: f64,
    wheelbase_m: f64,
    wheel_diameter_m: f64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Hardware {
    camera_model: String,
    camera_interface: String,
    raw_frames: String,
    capture_width: u32,
    capture_height: u32,
    capture_fps: f64,
    motor: String,
    driver: String,
    compute: String,
    future_compute: String,
    accelerator: String,
}

impl RobotProfile {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let profile: Self = match path {
            Some(path) => {
                let source = fs::read_to_string(path)
                    .with_context(|| format!("reading robot profile {}", path.display()))?;
                toml::from_str(&source)
                    .with_context(|| format!("parsing robot profile {}", path.display()))?
            }
            None => toml::from_str(include_str!("../configs/robot/provisional.toml"))?,
        };
        profile.camera.validate()?;
        ensure!(
            valid_track(profile.drive.track_m),
            "track width must be 0.05–0.5 m"
        );
        ensure!(
            positive(profile.drive.wheelbase_m) && positive(profile.drive.wheel_diameter_m),
            "wheelbase and wheel diameter must be finite and positive"
        );
        ensure!(
            profile.hardware.capture_width > 0
                && profile.hardware.capture_height > 0
                && positive(profile.hardware.capture_fps),
            "invalid capture dimensions or FPS"
        );
        Ok(profile)
    }
}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

pub fn valid_track(track_m: f64) -> bool {
    (0.05..=0.5).contains(&track_m)
}
