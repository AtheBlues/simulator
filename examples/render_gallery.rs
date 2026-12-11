// SPDX-License-Identifier: AGPL-3.0-only
#[path = "../src/render.rs"]
mod render;
#[path = "../src/track.rs"]
mod track;

use anyhow::Result;
use image::{GrayImage, Rgb, RgbImage};
use render::{Camera, Domain, Pose, RenderVariation, Scene, overlay};
use serde::Serialize;
use std::{fs, hint::black_box, path::PathBuf, time::Instant};
use track::{Course, Rules};

const ROWS: usize = 5;
const VARIATION_SEEDS: [u64; ROWS - 1] = [1901, 1902, 1903, 1904];
const BENCHMARK_ITERATIONS: usize = 96;

#[derive(Serialize)]
struct GalleryMetadata {
    description: &'static str,
    baseline_seed: u64,
    layout_key: Vec<u8>,
    rows: Vec<GalleryRow>,
    benchmark_iterations: usize,
    baseline_samples_per_second: f64,
    varied_samples_per_second: f64,
}

#[derive(Serialize)]
struct GalleryRow {
    label: String,
    variation: RenderVariation,
}

fn blit(target: &mut RgbImage, source: &RgbImage, left: u32, top: u32) {
    for (x, y, pixel) in source.enumerate_pixels() {
        target.put_pixel(left + x, top + y, *pixel);
    }
}

fn mask_rgb(mask: &GrayImage) -> RgbImage {
    RgbImage::from_fn(mask.width(), mask.height(), |x, y| {
        let value = if mask.get_pixel(x, y)[0] == 1 { 255 } else { 0 };
        Rgb([value; 3])
    })
}

fn render_rate<F>(inputs: &[(Pose, Domain, RenderVariation, u64)], mut render: F) -> f64
where
    F: FnMut(Pose, Domain, RenderVariation, u64),
{
    let started = Instant::now();
    for &(pose, domain, variation, seed) in inputs {
        render(pose, domain, variation, seed);
    }
    inputs.len() as f64 / started.elapsed().as_secs_f64()
}

fn main() -> Result<()> {
    let requested_out = std::env::args().nth(1).map(PathBuf::from);
    let default_out = if requested_out.is_none() {
        Some(
            tempfile::Builder::new()
                .prefix("atheblues-m1-render-gallery-")
                .tempdir()?,
        )
    } else {
        None
    };
    let out = requested_out.unwrap_or_else(|| {
        default_out
            .as_ref()
            .expect("default output directory was created")
            .path()
            .to_path_buf()
    });
    fs::create_dir_all(&out)?;

    let rules: Rules = serde_json::from_str(include_str!("../configs/rules/rcj-2027.json"))?;
    let camera: Camera = serde_json::from_str(include_str!("../configs/cameras/default.json"))?;
    camera.validate()?;
    let course = Course::generate(42, 12, 8, rules)?;
    let scene = Scene::new(&course);
    let (pose, domain) = scene.sample(42);
    let (base_rgb, base_mask) = scene.render(camera, pose, domain, 42);

    let mut gallery = RgbImage::new(camera.width * 3, camera.height * ROWS as u32);
    let mut rows = Vec::with_capacity(ROWS);
    let neutral = RenderVariation::default();
    let base_overlay = overlay(&base_rgb, &base_mask);
    blit(&mut gallery, &base_rgb, 0, 0);
    blit(&mut gallery, &mask_rgb(&base_mask), camera.width, 0);
    blit(&mut gallery, &base_overlay, camera.width * 2, 0);
    rows.push(GalleryRow {
        label: "M0 baseline: RGB | mask | overlay".into(),
        variation: neutral,
    });

    for (index, seed) in VARIATION_SEEDS.into_iter().enumerate() {
        let variation = RenderVariation::sample_for_camera(seed, camera)?;
        let (rgb, mask) = scene.render_with_variation(camera, pose, domain, variation, seed)?;
        let top = camera.height * (index as u32 + 1);
        blit(&mut gallery, &rgb, 0, top);
        blit(&mut gallery, &mask_rgb(&mask), camera.width, top);
        blit(&mut gallery, &overlay(&rgb, &mask), camera.width * 2, top);
        rows.push(GalleryRow {
            label: format!("seed {seed}: RGB | mask | overlay"),
            variation,
        });
    }
    gallery.save(out.join("gallery.png"))?;
    scene.overview().save(out.join("course.png"))?;

    let mut inputs = Vec::with_capacity(BENCHMARK_ITERATIONS);
    for index in 0..BENCHMARK_ITERATIONS {
        let seed = 10_000 + index as u64;
        let (pose, domain) = scene.sample(seed);
        inputs.push((
            pose,
            domain,
            RenderVariation::sample_for_camera(seed, camera)?,
            seed,
        ));
    }
    let baseline_rate = render_rate(&inputs, |pose, domain, _, seed| {
        let (rgb, mask) = scene.render(camera, pose, domain, seed);
        black_box((rgb.as_raw()[0], mask.as_raw()[0]));
    });
    let varied_rate = render_rate(&inputs, |pose, domain, variation, seed| {
        let (rgb, mask) = scene
            .render_with_variation(camera, pose, domain, variation, seed)
            .expect("sampled render variation must be valid");
        black_box((rgb.as_raw()[0], mask.as_raw()[0]));
    });

    #[derive(Serialize)]
    struct Benchmark {
        baseline_samples_per_second: f64,
        varied_samples_per_second: f64,
    }
    // Keep a separate small benchmark file convenient for scripts and reports.
    let benchmark = Benchmark {
        baseline_samples_per_second: baseline_rate,
        varied_samples_per_second: varied_rate,
    };
    serde_json::to_writer_pretty(fs::File::create(out.join("throughput.json"))?, &benchmark)?;

    let metadata = GalleryMetadata {
        description: "Rows show RGB, binary mask, and overlay; first row preserves M0.",
        baseline_seed: 42,
        layout_key: course.layout_key(),
        rows,
        benchmark_iterations: BENCHMARK_ITERATIONS,
        baseline_samples_per_second: baseline_rate,
        varied_samples_per_second: varied_rate,
    };
    serde_json::to_writer_pretty(fs::File::create(out.join("gallery.json"))?, &metadata)?;
    println!("gallery: {}", out.join("gallery.png").display());
    println!("course: {}", out.join("course.png").display());
    println!("M0: {baseline_rate:.1} samples/s; varied: {varied_rate:.1} samples/s");
    if let Some(default_out) = default_out {
        let _ = default_out.keep();
    }
    Ok(())
}
