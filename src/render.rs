// SPDX-License-Identifier: AGPL-3.0-only
use crate::track::{Course, Point};
use anyhow::{Result, ensure};
use image::{GrayImage, Luma, Rgb, RgbImage};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub width: u32,
    pub height: u32,
    fx: f64,
    fy: f64,
    cx: f64,
    cy: f64,
    height_m: f64,
    pitch_deg: f64,
    yaw_deg: f64,
    roll_deg: f64,
    forward_m: f64,
    right_m: f64,
}
impl Camera {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (8..=4096).contains(&self.width) && (8..=4096).contains(&self.height),
            "invalid camera dimensions"
        );
        ensure!(
            [
                self.fx,
                self.fy,
                self.cx,
                self.cy,
                self.height_m,
                self.pitch_deg,
                self.yaw_deg,
                self.roll_deg,
                self.forward_m,
                self.right_m
            ]
            .iter()
            .all(|x| x.is_finite())
                && self.fx > 0.0
                && self.fy > 0.0
                && self.height_m > 0.0
                && (0.0..=90.0).contains(&self.pitch_deg),
            "invalid intrinsics or extrinsics"
        );
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub xy_m: Point,
    pub heading_rad: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Domain {
    floor: f64,
    ink: f64,
    exposure: f64,
    tint: [f64; 3],
    noise: f64,
    shadow: f64,
}

pub struct Scene<'a> {
    course: &'a Course,
    cells: HashMap<[i32; 2], Vec<(Point, Point)>>,
}
impl<'a> Scene<'a> {
    pub fn new(course: &'a Course) -> Self {
        let cells = course
            .route
            .iter()
            .map(|tile| (tile.cell, tile.segments(course.rules.tile_m)))
            .collect();
        Self { course, cells }
    }

    fn surface(&self, point: Point) -> (bool, bool) {
        let size = self.course.rules.tile_m;
        let cell = point.map(|v| (v / size).floor() as i32);
        let Some(segments) = self.cells.get(&cell) else {
            return (false, false);
        };
        let line = segments.iter().any(|&(a, b)| {
            let d = [b[0] - a[0], b[1] - a[1]];
            let q = [point[0] - a[0], point[1] - a[1]];
            let t = ((q[0] * d[0] + q[1] * d[1]) / (d[0] * d[0] + d[1] * d[1])).clamp(0.0, 1.0);
            (q[0] - d[0] * t).powi(2) + (q[1] - d[1] * t).powi(2)
                < (self.course.rules.line_m * 0.5).powi(2)
        });
        (true, line)
    }

    pub fn overview(&self) -> RgbImage {
        let pixels = 24;
        let side = self.course.grid as u32 * pixels;
        RgbImage::from_fn(side, side, |x, y| {
            let p =
                [x, y].map(|v| (f64::from(v) + 0.5) / f64::from(pixels) * self.course.rules.tile_m);
            let (tile, line) = self.surface(p);
            Rgb(if line {
                [22, 22, 22]
            } else if tile && (x % pixels == 0 || y % pixels == 0) {
                [95, 140, 165]
            } else if tile {
                [245, 245, 240]
            } else {
                [55, 63, 68]
            })
        })
    }

    pub fn sample(&self, seed: u64) -> (Pose, Domain) {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let tile = &self.course.route[rng.random_range(0..self.course.route.len() - 1)];
        let t = rng.random_range(0.08..0.83);
        let p = tile.path(t, self.course.rules.tile_m);
        let q = tile.path(t + 0.01, self.course.rules.tile_m);
        let heading = (q[1] - p[1]).atan2(q[0] - p[0]);
        let lateral = rng.random_range(-0.12..0.12) * self.course.rules.tile_m;
        let pose = Pose {
            xy_m: [
                p[0] - lateral * heading.sin(),
                p[1] + lateral * heading.cos(),
            ],
            heading_rad: heading + rng.random_range(-0.22..0.22),
        };
        let domain = Domain {
            floor: rng.random_range(180.0..245.0),
            ink: rng.random_range(8.0..65.0),
            exposure: rng.random_range(0.75..1.2),
            tint: std::array::from_fn(|_| rng.random_range(0.9..1.1)),
            noise: rng.random_range(0.0..9.0),
            shadow: rng.random_range(0.55..1.0),
        };
        (pose, domain)
    }

    pub fn render(
        &self,
        camera: Camera,
        pose: Pose,
        domain: Domain,
        seed: u64,
    ) -> (RgbImage, GrayImage) {
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0x54bef3bf);
        let mut mask = GrayImage::new(camera.width, camera.height);
        let (rs, rc) = camera.roll_deg.to_radians().sin_cos();
        let (ps, pc) = camera.pitch_deg.to_radians().sin_cos();
        let (hs, hc) = pose.heading_rad.sin_cos();
        let (ys, yc) = (pose.heading_rad + camera.yaw_deg.to_radians()).sin_cos();
        let origin = [
            pose.xy_m[0] + camera.forward_m * hc - camera.right_m * hs,
            pose.xy_m[1] + camera.forward_m * hs + camera.right_m * hc,
        ];
        let rgb = RgbImage::from_fn(camera.width, camera.height, |x, y| {
            let u = (f64::from(x) + 0.5 - camera.cx) / camera.fx;
            let v = (f64::from(y) + 0.5 - camera.cy) / camera.fy;
            let right = rc * u - rs * v;
            let down = rs * u + rc * v;
            let z = ps + pc * down;
            let forward = pc - ps * down;
            let (tile, line, texture) = if z > 0.00001 {
                let t = camera.height_m / z;
                let p = [
                    origin[0] + t * (yc * forward - ys * right),
                    origin[1] + t * (ys * forward + yc * right),
                ];
                let (tile, line) = self.surface(p);
                (
                    tile,
                    line,
                    (p[0] * 221.0).sin() * (p[1] * 157.0).cos() * 4.0,
                )
            } else {
                (false, false, 0.0)
            };
            mask.put_pixel(x, y, Luma([u8::from(line)]));
            let base = if line {
                domain.ink
            } else if tile {
                domain.floor + texture
            } else {
                115.0 + texture
            };
            let shadow = if f64::from(x) + 0.4 * f64::from(y) < f64::from(camera.width) * 0.44 {
                domain.shadow
            } else {
                1.0
            };
            let noise = rng.random_range(-1.0..1.0) * domain.noise;
            Rgb(domain.tint.map(|t| {
                (base * t * domain.exposure * shadow + noise)
                    .round()
                    .clamp(0.0, 255.0) as u8
            }))
        });
        (rgb, mask)
    }
}

pub fn overlay(rgb: &RgbImage, mask: &GrayImage) -> RgbImage {
    RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let p = *rgb.get_pixel(x, y);
        if mask.get_pixel(x, y)[0] == 1 {
            Rgb([p[0] / 2, p[1] / 2 + 127, p[2] / 2])
        } else {
            p
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::Rules;
    #[test]
    fn projection_shares_rgb_and_mask_coordinates() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        let course = Course::generate(42, 12, 8, rules).unwrap();
        let camera: Camera =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        let scene = Scene::new(&course);
        let (pose, _) = scene.sample(42);
        let domain = Domain {
            floor: 240.0,
            ink: 0.0,
            exposure: 1.0,
            tint: [1.0; 3],
            noise: 0.0,
            shadow: 1.0,
        };
        let (rgb, mask) = scene.render(camera, pose, domain, 42);
        assert!(mask.pixels().any(|p| p[0] == 1));
        for (pixel, label) in rgb.pixels().zip(mask.pixels()) {
            assert_eq!(pixel[0] == 0, label[0] == 1);
        }
    }
}
