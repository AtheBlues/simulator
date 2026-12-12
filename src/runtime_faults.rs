// SPDX-License-Identifier: AGPL-3.0-only
use crate::render::Pose;
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::VecDeque;

pub const VERSION: u64 = 2;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    schema: u8,
    #[serde(default)]
    camera_delay_frames: u32,
    camera_drop_every: Option<u64>,
    pub wheel_lag_s: Option<[f64; 2]>,
    pub wheel_slip_fraction: Option<[f64; 2]>,
}

impl Profile {
    pub fn validate(self) -> Result<()> {
        ensure!(self.schema == 1, "unsupported fault profile schema");
        ensure!(
            self.camera_delay_frames <= 32,
            "camera delay exceeds 32 frames"
        );
        ensure!(
            self.camera_drop_every != Some(0),
            "camera dropout period must be positive"
        );
        for (pair, max) in [(self.wheel_lag_s, 2.0), (self.wheel_slip_fraction, 0.5)] {
            ensure!(
                pair.into_iter().flatten().all(|v| (0.0..=max).contains(&v)),
                "fault profile wheel setting out of range"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Capture {
    pub frame_id: u64,
    pub time_us: u64,
    pub pose: Pose,
}

#[derive(Default)]
pub struct CameraHistory {
    captures: VecDeque<Capture>,
}

impl CameraHistory {
    pub fn push(&mut self, capture: Capture, profile: Profile) {
        self.captures.push_back(capture);
        if self.captures.len() > profile.camera_delay_frames as usize + 1 {
            self.captures.pop_front();
        }
    }

    pub fn delivered(&self, frame_id: u64, profile: Profile) -> Result<Capture, &'static str> {
        if frame_id > 0
            && profile
                .camera_drop_every
                .is_some_and(|n| frame_id.is_multiple_of(n))
        {
            return Err("dropout");
        }
        if self.captures.len() <= profile.camera_delay_frames as usize {
            return Err("warming_up");
        }
        Ok(self.captures[0])
    }
}
