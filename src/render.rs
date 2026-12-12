// SPDX-License-Identifier: AGPL-3.0-only
use crate::track::{Course, Point};
use anyhow::{Result, ensure};
use image::{GrayImage, Luma, Rgb, RgbImage};
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const INTERSECTION_MARKER_SIZE_M: f64 = 0.025;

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
    /// Project continuous image coordinates to floor coordinates in metres.
    pub fn ground_projection(self, pose: Pose) -> impl Fn(f64, f64) -> Option<Point> {
        let (rs, rc) = self.roll_deg.to_radians().sin_cos();
        let (ps, pc) = self.pitch_deg.to_radians().sin_cos();
        let (hs, hc) = pose.heading_rad.sin_cos();
        let (ys, yc) = (pose.heading_rad + self.yaw_deg.to_radians()).sin_cos();
        let origin = [
            pose.xy_m[0] + self.forward_m * hc - self.right_m * hs,
            pose.xy_m[1] + self.forward_m * hs + self.right_m * hc,
        ];
        move |x, y| {
            let u = (x - self.cx) / self.fx;
            let v = (y - self.cy) / self.fy;
            let right = rc * u - rs * v;
            let down = rs * u + rc * v;
            let z = ps + pc * down;
            if z > 0.00001 {
                let t = self.height_m / z;
                let forward = pc - ps * down;
                Some([
                    origin[0] + t * (yc * forward - ys * right),
                    origin[1] + t * (ys * forward + yc * right),
                ])
            } else {
                None
            }
        }
    }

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

/// A reproducible set of opt-in camera and photometric changes.
///
/// `Default` is neutral and keeps the existing M0 pixels unchanged. Camera
/// offsets are applied before ray projection, so geometric changes affect RGB
/// and labels together. Photometric fields affect RGB only.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderVariation {
    pub camera_height_offset_m: f64,
    pub camera_pitch_offset_deg: f64,
    pub camera_yaw_offset_deg: f64,
    pub camera_roll_offset_deg: f64,
    pub camera_forward_offset_m: f64,
    pub camera_right_offset_m: f64,
    /// Scale applied to both focal lengths; 1.0 preserves the supplied camera.
    pub focal_scale: f64,
    /// Pixel offsets added to the principal point `[cx, cy]`.
    pub principal_offset_px: [f64; 2],
    /// RGB gain and color balance. Neutral values are 1.0.
    pub exposure_scale: f64,
    pub color_gain: [f64; 3],
    /// Linear illumination slope across normalized image coordinates.
    pub illumination_gradient: [f64; 2],
    /// Additional soft shadow, defined in normalized image coordinates.
    pub shadow_strength: f64,
    pub shadow_angle_deg: f64,
    pub shadow_position: f64,
    pub shadow_softness: f64,
    pub vignette_strength: f64,
    /// Uniform per-channel sensor noise half-range in RGB levels.
    pub sensor_noise_sigma: f64,
}

impl Default for RenderVariation {
    fn default() -> Self {
        Self {
            camera_height_offset_m: 0.0,
            camera_pitch_offset_deg: 0.0,
            camera_yaw_offset_deg: 0.0,
            camera_roll_offset_deg: 0.0,
            camera_forward_offset_m: 0.0,
            camera_right_offset_m: 0.0,
            focal_scale: 1.0,
            principal_offset_px: [0.0; 2],
            exposure_scale: 1.0,
            color_gain: [1.0; 3],
            illumination_gradient: [0.0; 2],
            shadow_strength: 0.0,
            shadow_angle_deg: 0.0,
            shadow_position: 0.0,
            shadow_softness: 0.0,
            vignette_strength: 0.0,
            sensor_noise_sigma: 0.0,
        }
    }
}

impl RenderVariation {
    /// Sample a moderate, repeatable variation profile from a seed.
    pub fn sample(seed: u64) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0xc36d_2941_5e77_50b9);
        Self {
            camera_height_offset_m: rng.random_range(-0.012..0.012),
            camera_pitch_offset_deg: rng.random_range(-3.0..3.0),
            camera_yaw_offset_deg: rng.random_range(-2.0..2.0),
            camera_roll_offset_deg: rng.random_range(-2.0..2.0),
            camera_forward_offset_m: rng.random_range(-0.015..0.015),
            camera_right_offset_m: rng.random_range(-0.012..0.012),
            focal_scale: rng.random_range(0.97..1.03),
            principal_offset_px: std::array::from_fn(|_| rng.random_range(-2.0..2.0)),
            exposure_scale: rng.random_range(0.82..1.18),
            color_gain: std::array::from_fn(|_| rng.random_range(0.92..1.08)),
            illumination_gradient: std::array::from_fn(|_| rng.random_range(-0.35..0.35)),
            shadow_strength: rng.random_range(0.0..0.42),
            shadow_angle_deg: rng.random_range(0.0..360.0),
            shadow_position: rng.random_range(-0.25..0.25),
            shadow_softness: rng.random_range(0.06..0.2),
            vignette_strength: rng.random_range(0.0..0.24),
            sensor_noise_sigma: rng.random_range(0.0..4.0),
        }
    }

    /// Sample repeatable variation while keeping the resulting camera pitch valid.
    pub fn sample_for_camera(seed: u64, camera: Camera) -> Result<Self> {
        camera.validate()?;
        let mut variation = Self::sample(seed);
        variation.camera_pitch_offset_deg = variation
            .camera_pitch_offset_deg
            .clamp(-camera.pitch_deg, 90.0 - camera.pitch_deg);
        Ok(variation)
    }

    fn validate(self) -> Result<()> {
        let values = [
            self.camera_height_offset_m,
            self.camera_pitch_offset_deg,
            self.camera_yaw_offset_deg,
            self.camera_roll_offset_deg,
            self.camera_forward_offset_m,
            self.camera_right_offset_m,
            self.focal_scale,
            self.principal_offset_px[0],
            self.principal_offset_px[1],
            self.exposure_scale,
            self.color_gain[0],
            self.color_gain[1],
            self.color_gain[2],
            self.illumination_gradient[0],
            self.illumination_gradient[1],
            self.shadow_strength,
            self.shadow_angle_deg,
            self.shadow_position,
            self.shadow_softness,
            self.vignette_strength,
            self.sensor_noise_sigma,
        ];
        ensure!(
            values.iter().all(|value| value.is_finite()),
            "non-finite render variation"
        );
        ensure!(
            self.focal_scale > 0.0
                && self.exposure_scale >= 0.0
                && self.color_gain.iter().all(|gain| *gain >= 0.0)
                && (0.0..=1.0).contains(&self.shadow_strength)
                && (-1.0..=1.0).contains(&self.shadow_position)
                && (0.0..=1.0).contains(&self.shadow_softness)
                && (0.0..=1.0).contains(&self.vignette_strength)
                && self.sensor_noise_sigma >= 0.0,
            "render variation values out of range"
        );
        Ok(())
    }

    fn has_photometric_effects(self) -> bool {
        let neutral = Self::default();
        self.exposure_scale != neutral.exposure_scale
            || self.color_gain != neutral.color_gain
            || self.illumination_gradient != neutral.illumination_gradient
            || self.shadow_strength != neutral.shadow_strength
            || self.vignette_strength != neutral.vignette_strength
            || self.sensor_noise_sigma != neutral.sensor_noise_sigma
    }
}

pub struct Scene<'a> {
    course: &'a Course,
    cells: HashMap<[i32; 2], Vec<(Point, Point)>>,
    markers: Vec<Point>,
}
impl<'a> Scene<'a> {
    pub fn new(course: &'a Course) -> Self {
        let cells = course
            .route
            .iter()
            .map(|tile| (tile.cell, tile.segments(course.rules.tile_m)))
            .collect();
        let markers = course
            .route
            .iter()
            .filter_map(|tile| tile.marker_center(&course.rules, INTERSECTION_MARKER_SIZE_M))
            .collect();
        Self {
            course,
            cells,
            markers,
        }
    }

    pub(crate) fn surface(&self, point: Point) -> (bool, bool) {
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

    fn marker_surface(&self, point: Point) -> bool {
        let half = INTERSECTION_MARKER_SIZE_M * 0.5;
        self.markers.iter().any(|center| {
            (point[0] - center[0]).abs() <= half && (point[1] - center[1]).abs() <= half
        })
    }

    pub fn overview(&self) -> RgbImage {
        let pixels = 24;
        let side = self.course.grid as u32 * pixels;
        RgbImage::from_fn(side, side, |x, y| {
            let p =
                [x, y].map(|v| (f64::from(v) + 0.5) / f64::from(pixels) * self.course.rules.tile_m);
            let (tile, line) = self.surface(p);
            Rgb(if self.marker_surface(p) {
                [38, 172, 58]
            } else if line {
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
        let project = camera.ground_projection(pose);
        let rgb = RgbImage::from_fn(camera.width, camera.height, |x, y| {
            let (tile, line, marker, texture) =
                if let Some(p) = project(f64::from(x) + 0.5, f64::from(y) + 0.5) {
                    let (tile, line) = self.surface(p);
                    (
                        tile,
                        line,
                        self.marker_surface(p),
                        (p[0] * 221.0).sin() * (p[1] * 157.0).cos() * 4.0,
                    )
                } else {
                    (false, false, false, 0.0)
                };
            mask.put_pixel(x, y, Luma([u8::from(line && !marker)]));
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
            if marker {
                let marker_color = [38.0, 172.0, 58.0];
                Rgb(std::array::from_fn(|channel| {
                    (marker_color[channel] * domain.tint[channel] * domain.exposure * shadow
                        + noise)
                        .round()
                        .clamp(0.0, 255.0) as u8
                }))
            } else {
                Rgb(domain.tint.map(|t| {
                    (base * t * domain.exposure * shadow + noise)
                        .round()
                        .clamp(0.0, 255.0) as u8
                }))
            }
        });
        (rgb, mask)
    }

    /// Render RGB and an additional semantic mask with stable IDs: 0 is all
    /// other pixels, 1 is the visible black line and 2 is a green marker.
    /// The existing `render` API continues to return its binary 0/1 line mask.
    #[allow(dead_code)] // Used by the gallery now and fixture consumers after integration.
    pub fn render_labeled(
        &self,
        camera: Camera,
        pose: Pose,
        domain: Domain,
        seed: u64,
    ) -> (RgbImage, GrayImage) {
        let (rgb, line_mask) = self.render(camera, pose, domain, seed);
        let mut labels = line_mask.clone();
        let project = camera.ground_projection(pose);
        for y in 0..camera.height {
            for x in 0..camera.width {
                if project(f64::from(x) + 0.5, f64::from(y) + 0.5)
                    .is_some_and(|point| self.marker_surface(point))
                {
                    labels.put_pixel(x, y, Luma([2]));
                }
            }
        }
        (rgb, labels)
    }

    /// Render with explicit deterministic camera and photometric variation.
    ///
    /// Camera changes are applied before the existing shared RGB/mask
    /// projection. Lighting, gain, vignette and noise are then applied to RGB
    /// only, so mask values remain exact class IDs 0 and 1.
    pub fn render_with_variation(
        &self,
        camera: Camera,
        pose: Pose,
        domain: Domain,
        variation: RenderVariation,
        seed: u64,
    ) -> Result<(RgbImage, GrayImage)> {
        variation.validate()?;
        let mut varied_camera = camera;
        varied_camera.height_m += variation.camera_height_offset_m;
        varied_camera.pitch_deg += variation.camera_pitch_offset_deg;
        varied_camera.yaw_deg += variation.camera_yaw_offset_deg;
        varied_camera.roll_deg += variation.camera_roll_offset_deg;
        varied_camera.forward_m += variation.camera_forward_offset_m;
        varied_camera.right_m += variation.camera_right_offset_m;
        varied_camera.fx *= variation.focal_scale;
        varied_camera.fy *= variation.focal_scale;
        varied_camera.cx += variation.principal_offset_px[0];
        varied_camera.cy += variation.principal_offset_px[1];
        varied_camera.validate()?;

        // Keep the M0 rendering path byte-for-byte identical for neutral
        // variation, including its existing random-number sequence.
        let (mut rgb, mask) = self.render(varied_camera, pose, domain, seed);
        if variation.has_photometric_effects() {
            apply_photometric_variation(&mut rgb, variation, seed);
        }
        Ok((rgb, mask))
    }
}

fn apply_photometric_variation(rgb: &mut RgbImage, variation: RenderVariation, seed: u64) {
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0xb4e3_8291_0df6_a265);
    let (angle_sin, angle_cos) = variation.shadow_angle_deg.to_radians().sin_cos();
    let width = f64::from(rgb.width());
    let height = f64::from(rgb.height());
    for y in 0..rgb.height() {
        let ny = (f64::from(y) + 0.5) / height - 0.5;
        for x in 0..rgb.width() {
            let nx = (f64::from(x) + 0.5) / width - 0.5;
            let gradient = (1.0
                + variation.illumination_gradient[0] * nx
                + variation.illumination_gradient[1] * ny)
                .max(0.0);
            let shadow_coordinate = nx * angle_cos + ny * angle_sin;
            let shadow_coverage = if variation.shadow_softness == 0.0 {
                if shadow_coordinate >= variation.shadow_position {
                    1.0
                } else {
                    0.0
                }
            } else {
                let edge = ((shadow_coordinate - variation.shadow_position
                    + variation.shadow_softness)
                    / (2.0 * variation.shadow_softness))
                    .clamp(0.0, 1.0);
                edge * edge * (3.0 - 2.0 * edge)
            };
            let shadow = 1.0 - variation.shadow_strength * shadow_coverage;
            let vignette = 1.0 - 2.0 * variation.vignette_strength * (nx * nx + ny * ny);
            let gain = variation.exposure_scale * gradient * shadow * vignette;
            let pixel = rgb.get_pixel_mut(x, y);
            for channel in 0..3 {
                let noise = if variation.sensor_noise_sigma == 0.0 {
                    0.0
                } else {
                    rng.random_range(-variation.sensor_noise_sigma..=variation.sensor_noise_sigma)
                };
                pixel[channel] = (f64::from(pixel[channel]) * gain * variation.color_gain[channel]
                    + noise)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
}

pub fn overlay(rgb: &RgbImage, mask: &GrayImage) -> RgbImage {
    RgbImage::from_fn(rgb.width(), rgb.height(), |x, y| {
        let p = *rgb.get_pixel(x, y);
        if mask.get_pixel(x, y)[0] == 1 {
            Rgb([p[0] / 2, p[1] / 2 + 127, p[2] / 2])
        } else if mask.get_pixel(x, y)[0] == 2 {
            Rgb([p[0] / 3, p[1] / 2 + 80, p[2] / 3])
        } else {
            p
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::{Kind, Rules};

    fn fnv1a(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }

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

    #[test]
    fn neutral_variation_preserves_the_m0_render() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        let course = Course::generate(42, 12, 8, rules).unwrap();
        let camera: Camera =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        let scene = Scene::new(&course);
        let (pose, domain) = scene.sample(42);
        let (rgb, mask) = scene.render(camera, pose, domain, 42);
        let (neutral_rgb, neutral_mask) = scene
            .render_with_variation(camera, pose, domain, RenderVariation::default(), 42)
            .unwrap();
        assert_eq!(neutral_rgb, rgb);
        assert_eq!(neutral_mask, mask);
        assert_eq!(fnv1a(rgb.as_raw()), 0x6049_f6fa_5aa0_a581);
        assert_eq!(fnv1a(mask.as_raw()), 0x19cc_5ea4_9934_94f9);
    }

    #[test]
    fn sampled_camera_variation_is_repeatable_and_keeps_binary_labels() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        let course = Course::generate(42, 12, 8, rules).unwrap();
        let camera: Camera =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        let scene = Scene::new(&course);
        let (pose, domain) = scene.sample(42);
        let variation = RenderVariation::sample_for_camera(1234, camera).unwrap();
        assert_eq!(variation, RenderVariation::sample(1234));
        assert_ne!(variation, RenderVariation::sample(1235));

        let (rgb, mask) = scene
            .render_with_variation(camera, pose, domain, variation, 5678)
            .unwrap();
        let (again_rgb, again_mask) = scene
            .render_with_variation(camera, pose, domain, variation, 5678)
            .unwrap();
        assert_eq!(rgb, again_rgb);
        assert_eq!(mask, again_mask);
        assert!(mask.pixels().all(|pixel| pixel[0] <= 1));
        assert!(mask.pixels().any(|pixel| pixel[0] == 1));

        let boundary_camera = Camera {
            pitch_deg: 90.0,
            ..camera
        };
        let boundary_variation = RenderVariation::sample_for_camera(1234, boundary_camera).unwrap();
        assert!(boundary_camera.pitch_deg + boundary_variation.camera_pitch_offset_deg <= 90.0);
        assert!(
            scene
                .render_with_variation(boundary_camera, pose, domain, boundary_variation, 5678)
                .is_ok()
        );
    }

    #[test]
    fn camera_variation_uses_one_projection_for_rgb_and_mask() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        let course = Course::generate(42, 12, 8, rules).unwrap();
        let camera: Camera =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        let scene = Scene::new(&course);
        let (pose, domain) = scene.sample(42);
        let variation = RenderVariation {
            camera_pitch_offset_deg: 1.5,
            camera_yaw_offset_deg: -1.0,
            camera_roll_offset_deg: 0.5,
            camera_right_offset_m: 0.004,
            focal_scale: 1.01,
            principal_offset_px: [0.5, -0.5],
            ..RenderVariation::default()
        };
        let mut projected_camera = camera;
        projected_camera.pitch_deg += variation.camera_pitch_offset_deg;
        projected_camera.yaw_deg += variation.camera_yaw_offset_deg;
        projected_camera.roll_deg += variation.camera_roll_offset_deg;
        projected_camera.right_m += variation.camera_right_offset_m;
        projected_camera.fx *= variation.focal_scale;
        projected_camera.fy *= variation.focal_scale;
        projected_camera.cx += variation.principal_offset_px[0];
        projected_camera.cy += variation.principal_offset_px[1];
        let expected = scene.render(projected_camera, pose, domain, 99);
        let actual = scene
            .render_with_variation(camera, pose, domain, variation, 99)
            .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn photometric_variation_changes_rgb_without_moving_labels() {
        let rules: Rules =
            serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap();
        let course = Course::generate(42, 12, 8, rules).unwrap();
        let camera: Camera =
            serde_json::from_str(include_str!("../configs/cameras/default.json")).unwrap();
        let scene = Scene::new(&course);
        let (pose, domain) = scene.sample(42);
        let (base_rgb, base_mask) = scene.render(camera, pose, domain, 77);
        let variation = RenderVariation {
            exposure_scale: 0.92,
            color_gain: [1.05, 0.96, 1.08],
            illumination_gradient: [0.2, -0.15],
            shadow_strength: 0.32,
            shadow_angle_deg: 35.0,
            shadow_position: 0.05,
            shadow_softness: 0.14,
            vignette_strength: 0.16,
            sensor_noise_sigma: 1.5,
            ..RenderVariation::default()
        };
        let (varied_rgb, varied_mask) = scene
            .render_with_variation(camera, pose, domain, variation, 77)
            .unwrap();
        assert_ne!(varied_rgb, base_rgb);
        assert_eq!(varied_mask, base_mask);
        assert!(varied_mask.pixels().all(|pixel| pixel[0] <= 1));
    }

    #[test]
    fn mirrored_intersections_render_markers_with_aligned_semantic_classes() {
        let camera = Camera {
            width: 200,
            height: 160,
            fx: 60.0,
            fy: 60.0,
            cx: 100.0,
            cy: 80.0,
            height_m: 0.3,
            pitch_deg: 90.0,
            yaw_deg: 0.0,
            roll_deg: 0.0,
            forward_m: 0.0,
            right_m: 0.0,
        };
        camera.validate().unwrap();
        let domain = Domain {
            floor: 230.0,
            ink: 10.0,
            exposure: 1.0,
            tint: [1.0; 3],
            noise: 0.0,
            shadow: 1.0,
        };

        for mirrored in [false, true] {
            let course = Course::mirrored_fixture(mirrored);
            let intersection = &course.route[1];
            assert_eq!(intersection.kind, Kind::Intersection);
            let marker = intersection
                .marker_center(&course.rules, INTERSECTION_MARKER_SIZE_M)
                .unwrap();
            let scene = Scene::new(&course);
            let pose = Pose {
                xy_m: marker,
                heading_rad: 0.0,
            };
            let (rgb, semantic) = scene.render_labeled(camera, pose, domain, 7);
            let (_, binary) = scene.render(camera, pose, domain, 7);

            assert_eq!(semantic.get_pixel(99, 79)[0], 2);
            assert_eq!(binary.get_pixel(99, 79)[0], 0);
            assert!(semantic.pixels().any(|pixel| pixel[0] == 1));
            assert!(semantic.pixels().any(|pixel| pixel[0] == 2));
            assert!(semantic.pixels().all(|pixel| pixel[0] <= 2));
            for (rgb_pixel, label) in rgb.pixels().zip(semantic.pixels()) {
                if label[0] == 2 {
                    assert!(rgb_pixel[1] > rgb_pixel[0]);
                }
            }
            for y in 0..camera.height {
                for x in 0..camera.width {
                    if binary.get_pixel(x, y)[0] == 1 {
                        assert_eq!(semantic.get_pixel(x, y)[0], 1);
                    }
                }
            }
        }
    }

    #[test]
    fn marker_pixels_are_excluded_from_binary_mask_when_covering_a_line() {
        let course = Course {
            schema: 2,
            seed: 1,
            rules: crate::track::Rules {
                id: "small-scale-test".into(),
                tile_m: 0.05,
                line_m: 0.009,
                source: "test".into(),
            },
            grid: 4,
            route: vec![
                crate::track::Tile {
                    cell: [2, 0],
                    kind: Kind::Straight,
                    rotation: 1,
                    entry: 1,
                    exit: 3,
                    gap_m: 0.0,
                },
                crate::track::Tile {
                    cell: [1, 0],
                    kind: Kind::Corner,
                    rotation: 1,
                    entry: 1,
                    exit: 2,
                    gap_m: 0.0,
                },
                crate::track::Tile {
                    cell: [1, 1],
                    kind: Kind::Intersection,
                    rotation: 2,
                    entry: 0,
                    exit: 1,
                    gap_m: 0.0,
                },
                crate::track::Tile {
                    cell: [2, 1],
                    kind: Kind::Straight,
                    rotation: 3,
                    entry: 3,
                    exit: 1,
                    gap_m: 0.0,
                },
            ],
        };
        course.validate().unwrap();
        let camera = Camera {
            width: 200,
            height: 160,
            fx: 60.0,
            fy: 60.0,
            cx: 100.0,
            cy: 80.0,
            height_m: 0.3,
            pitch_deg: 90.0,
            yaw_deg: 0.0,
            roll_deg: 0.0,
            forward_m: 0.0,
            right_m: 0.0,
        };
        let scene = Scene::new(&course);
        let pose = Pose {
            xy_m: [0.07702, 0.0505],
            heading_rad: 0.0,
        };
        let domain = Domain {
            floor: 230.0,
            ink: 10.0,
            exposure: 1.0,
            tint: [1.0; 3],
            noise: 0.0,
            shadow: 1.0,
        };
        let (_, binary) = scene.render(camera, pose, domain, 7);
        let (_, labeled) = scene.render_labeled(camera, pose, domain, 7);
        assert_eq!(binary.get_pixel(99, 79)[0], 0);
        assert_eq!(labeled.get_pixel(99, 79)[0], 2);
    }
}
