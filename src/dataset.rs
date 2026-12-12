// SPDX-License-Identifier: AGPL-3.0-only
use crate::{
    render::{Camera, Domain, Pose, RenderVariation, Scene, overlay},
    track::{Course, Rules},
};
use anyhow::{Context, Result, ensure};
use image::{ColorType, GrayImage, RgbImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, BufWriter, Read, Write},
    path::{Component, Path},
    time::Instant,
};

const SPLITS: [&str; 3] = ["train", "val", "test"];
const CLASSES: [&str; 2] = ["background", "visible_black_line"];
const PNG_COLOR_TYPE_GRAYSCALE: u8 = 0;
const PNG_COLOR_TYPE_TRUECOLOR: u8 = 2;

#[derive(Clone, Copy, Default, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum RenderProfile {
    #[default]
    Baseline,
    VariedV1,
}

impl RenderProfile {
    pub fn is_baseline(&self) -> bool {
        matches!(self, Self::Baseline)
    }

    pub fn render(
        self,
        scene: &Scene<'_>,
        camera: Camera,
        pose: Pose,
        domain: Domain,
        seed: u64,
        variation_seed: u64,
    ) -> Result<(RgbImage, GrayImage)> {
        match self {
            Self::Baseline => Ok(scene.render(camera, pose, domain, seed)),
            Self::VariedV1 => scene.render_with_variation(
                camera,
                pose,
                domain,
                RenderVariation::sample_for_camera(variation_seed, camera)?,
                seed,
            ),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Dataset {
    schema: u32,
    generator_version: String,
    generator_commit: Option<String>,
    classes: [String; 2],
    options: Options,
    rules: Rules,
    camera: Camera,
    counts: BTreeMap<String, usize>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Options {
    pub seed: u64,
    pub samples: usize,
    pub courses: usize,
    pub length: usize,
    pub grid: i32,
    pub workers: usize,
    pub val_courses: usize,
    pub test_courses: usize,
    #[serde(default, skip_serializing_if = "RenderProfile::is_baseline")]
    pub render_profile: RenderProfile,
}
impl Options {
    fn validate(self) -> Result<()> {
        ensure!(
            self.val_courses > 0
                && self.test_courses > 0
                && self.val_courses.saturating_add(self.test_courses) < self.courses
                && self.courses <= self.samples
                && self.samples <= 1_000_000
                && (1..=32).contains(&self.workers),
            "invalid sample, course, partition or worker counts"
        );
        ensure!(
            (3..=128).contains(&self.length)
                && (3..=128).contains(&self.grid)
                && self.length <= (self.grid * self.grid) as usize,
            "invalid course length or grid bounds"
        );
        Ok(())
    }
    fn split(self, i: usize) -> &'static str {
        if i < self.test_courses {
            "test"
        } else if i - self.test_courses < self.val_courses {
            "val"
        } else {
            "train"
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Sample {
    sample_id: String,
    image: String,
    mask: String,
    course_id: String,
    scene_id: String,
    frame_index: usize,
    split: String,
    source_kind: String,
    width: u32,
    height: u32,
    seed: u64,
    pose: Pose,
    domain: Domain,
}
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_reader(BufReader::new(
        File::open(path).with_context(|| path.display().to_string())?,
    ))
    .with_context(|| path.display().to_string())
}
pub fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut file = BufWriter::new(File::create_new(path)?);
    serde_json::to_writer_pretty(&mut file, value)?;
    file.flush()?;
    Ok(())
}
fn course_id(i: usize) -> String {
    format!("course-{i:06}")
}
fn sample_id(i: usize, j: usize) -> String {
    format!("frame-{i:06}-{j:06}")
}

pub fn export(out: &Path, options: Options, rules: Rules, camera: Camera) -> Result<()> {
    options.validate()?;
    camera.validate()?;
    let started = Instant::now();
    ensure!(!out.exists(), "output already exists");
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    let root = staging.path();
    for dir in ["images", "masks", "courses", "previews"] {
        fs::create_dir(root.join(dir))?;
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(options.workers)
        .build()?;
    let mut manifest = BufWriter::new(File::create(root.join("samples.jsonl"))?);
    let mut layouts = HashSet::new();
    let mut cursor = options.seed;
    let mut counts = BTreeMap::new();
    let mut bytes = 0u64;
    for i in 0..options.courses {
        let mut unique = None;
        for _ in 0..1024 {
            let course = Course::generate(cursor, options.length, options.grid, rules.clone())?;
            cursor = cursor.wrapping_add(1);
            if layouts.insert(course.layout_key()) {
                unique = Some(course);
                break;
            }
        }
        let course =
            unique.context("could not find enough distinct layouts; increase course length")?;
        let cid = course_id(i);
        write(&root.join(format!("courses/{cid}.json")), &course)?;
        let scene = Scene::new(&course);
        let count =
            options.samples / options.courses + usize::from(i < options.samples % options.courses);
        let split = options.split(i);
        *counts.entry(split.to_owned()).or_insert(0) += count;
        for start in (0..count).step_by(options.workers) {
            let end = (start + options.workers).min(count);
            let batch = pool.install(|| {
                (start..end)
                    .into_par_iter()
                    .map(|j| {
                        let seed = course
                            .seed
                            .wrapping_mul(0x9e3779b97f4a7c15)
                            .wrapping_add(j as u64);
                        let (pose, domain) = scene.sample(seed);
                        let (rgb, mask) = options
                            .render_profile
                            .render(&scene, camera, pose, domain, seed, seed)
                            .with_context(|| format!("rendering frame {cid}/{j}"))?;
                        let id = sample_id(i, j);
                        let image = format!("images/{id}.png");
                        let labels = format!("masks/{id}.png");
                        rgb.save(root.join(&image))?;
                        mask.save(root.join(&labels))?;
                        if i == 0 && j == 0 {
                            overlay(&rgb, &mask).save(root.join("previews/overlay.png"))?;
                            scene.overview().save(root.join("previews/course.png"))?;
                        }
                        let bytes = fs::metadata(root.join(&image))?.len()
                            + fs::metadata(root.join(&labels))?.len();
                        Ok::<_, anyhow::Error>((
                            Sample {
                                sample_id: id,
                                image,
                                mask: labels,
                                course_id: cid.clone(),
                                scene_id: cid.clone(),
                                frame_index: j,
                                split: split.to_owned(),
                                source_kind: "synthetic".into(),
                                width: camera.width,
                                height: camera.height,
                                seed,
                                pose,
                                domain,
                            },
                            bytes,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()
            })?;
            for (sample, size) in batch {
                serde_json::to_writer(&mut manifest, &sample)?;
                writeln!(manifest)?;
                bytes += size;
            }
        }
    }
    manifest.flush()?;
    write(
        &root.join("dataset.json"),
        &Dataset {
            schema: 1,
            generator_version: env!("CARGO_PKG_VERSION").into(),
            generator_commit: option_env!("ATHEBLUES_GENERATOR_COMMIT").map(str::to_owned),
            classes: CLASSES.map(str::to_owned),
            options,
            rules,
            camera,
            counts,
        },
    )?;
    // Reserve the output name before publishing so an existing run cannot be overwritten.
    fs::create_dir(out)?;
    if let Err(err) = fs::rename(root, out) {
        let _ = fs::remove_dir(out);
        return Err(err.into());
    }
    println!(
        "{} samples, {:.1} samples/s, {:.0} image+mask bytes/sample",
        options.samples,
        options.samples as f64 / started.elapsed().as_secs_f64(),
        bytes as f64 / options.samples as f64
    );
    Ok(())
}

fn checked_file(root: &Path, relative: &str) -> Result<std::path::PathBuf> {
    let relative_path = Path::new(relative);
    ensure!(
        !relative_path.as_os_str().is_empty()
            && relative_path
                .components()
                .all(|part| matches!(part, Component::Normal(_))),
        "dataset path must be a normalized relative path: {relative}"
    );
    let path = root
        .join(relative_path)
        .canonicalize()
        .with_context(|| format!("dataset file does not exist: {relative}"))?;
    ensure!(
        path.starts_with(root) && path.is_file(),
        "dataset path escapes its root or is not a file: {relative}"
    );
    Ok(path)
}

fn require_png_encoding(path: &Path, sample_id: &str, expected_color_type: u8) -> Result<()> {
    let mut header = [0; 26];
    File::open(path)?.read_exact(&mut header)?;
    ensure!(
        &header[..8] == b"\x89PNG\r\n\x1a\n"
            && &header[8..12] == b"\0\0\0\r"
            && &header[12..16] == b"IHDR"
            && header[24] == 8
            && header[25] == expected_color_type,
        "invalid PNG encoding: {sample_id}"
    );
    Ok(())
}

fn require_schema(
    value: &serde_json::Value,
    artifact: &str,
    file_name: Option<&str>,
) -> Result<()> {
    let schema = value
        .get("schema")
        .and_then(serde_json::Value::as_u64)
        .with_context(|| format!("{artifact} is missing a nonnegative integer schema version"))?;
    ensure!(
        schema == 1,
        "unsupported {artifact} schema version {schema}{}; this validator supports version 1",
        file_name
            .map(|file| format!(" in {file}"))
            .unwrap_or_default()
    );
    Ok(())
}

fn json_numbers_are_finite(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Number(number) => number.as_f64().is_some_and(|n| n.is_finite()),
        serde_json::Value::Array(values) => values.iter().all(json_numbers_are_finite),
        serde_json::Value::Object(values) => values.values().all(json_numbers_are_finite),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::String(_) => true,
    }
}

fn expected_counts(options: Options) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for i in 0..options.courses {
        let count =
            options.samples / options.courses + usize::from(i < options.samples % options.courses);
        *counts.entry(options.split(i).to_owned()).or_insert(0) += count;
    }
    counts
}

pub fn validate(root: &Path) -> Result<()> {
    let root = root.canonicalize()?;
    ensure!(root.is_dir(), "dataset root is not a directory");
    let meta_path = checked_file(&root, "dataset.json")?;
    let meta_value: serde_json::Value = read(&meta_path)?;
    require_schema(&meta_value, "dataset", None)?;
    let meta: Dataset = serde_json::from_value(meta_value).context("invalid dataset.json")?;
    ensure!(
        meta.schema == 1,
        "unsupported dataset schema version {}; this validator supports version 1",
        meta.schema
    );
    ensure!(
        meta.classes == CLASSES,
        "unsupported dataset classes; schema v1 requires IDs 0=background and 1=visible_black_line"
    );
    ensure!(
        !meta.generator_version.trim().is_empty(),
        "dataset generator_version must be a non-empty producer version"
    );
    meta.options.validate()?;
    meta.camera.validate()?;
    let expected_counts = expected_counts(meta.options);
    ensure!(
        meta.counts == expected_counts,
        "dataset split counts do not match course partitions"
    );
    let mut layouts = HashMap::new();
    let mut courses = HashMap::new();
    for i in 0..meta.options.courses {
        let id = course_id(i);
        let course_path = checked_file(&root, &format!("courses/{id}.json"))?;
        let course_value: serde_json::Value = read(&course_path)?;
        require_schema(&course_value, "course", Some(&format!("{id}.json")))?;
        let course: Course =
            serde_json::from_value(course_value).with_context(|| format!("invalid {id}.json"))?;
        course.validate()?;
        ensure!(
            course.rules == meta.rules
                && course.route.len() == meta.options.length
                && course.grid == meta.options.grid,
            "course configuration mismatch"
        );
        let split = meta.options.split(i);
        if let Some(previous) = layouts.insert(course.layout_key(), split) {
            ensure!(
                previous == split,
                "equivalent course layouts leak across splits"
            );
        }
        courses.insert(id, (i, course));
    }
    let mut ids = HashSet::new();
    let mut counts = BTreeMap::new();
    let mut per_course = HashMap::new();
    for line in BufReader::new(File::open(checked_file(&root, "samples.jsonl")?)?).lines() {
        let s: Sample = serde_json::from_str(&line?)?;
        let (i, course) = courses.get(&s.course_id).context("unknown course")?;
        let id = sample_id(*i, s.frame_index);
        let seed = course
            .seed
            .wrapping_mul(0x9e3779b97f4a7c15)
            .wrapping_add(s.frame_index as u64);
        let expected = meta.options.samples / meta.options.courses
            + usize::from(*i < meta.options.samples % meta.options.courses);
        ensure!(
            s.frame_index < expected
                && s.sample_id == id
                && ids.insert(id.clone())
                && s.scene_id == s.course_id
                && s.split == meta.options.split(*i)
                && s.source_kind == "synthetic"
                && s.seed == seed
                && s.width > 0
                && s.height > 0
                && (s.width, s.height) == (meta.camera.width, meta.camera.height)
                && s.image == format!("images/{id}.png")
                && s.mask == format!("masks/{id}.png"),
            "invalid sample metadata: {id}"
        );
        ensure!(
            s.pose.xy_m.iter().all(|value| value.is_finite()) && s.pose.heading_rad.is_finite(),
            "non-finite sample pose: {id}"
        );
        let domain_value = serde_json::to_value(s.domain)?;
        ensure!(
            json_numbers_are_finite(&domain_value),
            "non-finite sample domain values: {id}"
        );
        let rgb_path = checked_file(&root, &s.image)?;
        let mask_path = checked_file(&root, &s.mask)?;
        require_png_encoding(&rgb_path, &id, PNG_COLOR_TYPE_TRUECOLOR)?;
        require_png_encoding(&mask_path, &id, PNG_COLOR_TYPE_GRAYSCALE)?;
        let rgb = image::open(rgb_path)?;
        let mask = image::open(mask_path)?;
        ensure!(
            rgb.color() == ColorType::Rgb8
                && mask.color() == ColorType::L8
                && (rgb.width(), rgb.height()) == (s.width, s.height)
                && (mask.width(), mask.height()) == (s.width, s.height)
                && mask.as_bytes().iter().all(|&c| c <= 1),
            "invalid PNG dimensions or classes: {id}"
        );
        *per_course.entry(*i).or_insert(0usize) += 1;
        *counts.entry(s.split).or_insert(0usize) += 1;
    }
    ensure!(
        ids.len() == meta.options.samples
            && counts == meta.counts
            && counts == expected_counts
            && per_course.len() == meta.options.courses
            && SPLITS.iter().all(|&s| counts.contains_key(s)),
        "missing samples or incorrect counts"
    );
    println!(
        "Validated {} samples across {} courses: {:?}",
        ids.len(),
        courses.len(),
        counts
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_camera() -> Camera {
        serde_json::from_value(serde_json::json!({
            "width":32,"height":24,"fx":24.0,"fy":24.0,"cx":16.0,"cy":12.0,
            "height_m":0.17,"pitch_deg":45.0,"yaw_deg":0.0,"roll_deg":0.0,
            "forward_m":0.035,"right_m":0.0
        }))
        .unwrap()
    }

    fn fixture_options(workers: usize) -> Options {
        Options {
            seed: 42,
            samples: 6,
            courses: 3,
            length: 12,
            grid: 8,
            workers,
            val_courses: 1,
            test_courses: 1,
            render_profile: RenderProfile::Baseline,
        }
    }

    fn fixture_rules() -> Rules {
        serde_json::from_str(include_str!("../configs/rules/rcj-2027.json")).unwrap()
    }

    fn files(root: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
        fn collect(
            root: &Path,
            dir: &Path,
            out: &mut Vec<std::path::PathBuf>,
        ) -> std::io::Result<()> {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    collect(root, &path, out)?;
                } else {
                    out.push(path.strip_prefix(root).unwrap().to_owned());
                }
            }
            Ok(())
        }
        let mut result = Vec::new();
        collect(root, root, &mut result)?;
        result.sort();
        Ok(result)
    }

    #[test]
    fn roundtrip_and_reject_corruption() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("dataset");
        export(&root, fixture_options(2), fixture_rules(), fixture_camera())?;
        validate(&root)?;

        let course = root.join("courses/course-000001.json");
        let before = fs::read(&course)?;
        fs::copy(root.join("courses/course-000000.json"), &course)?;
        assert!(validate(&root).unwrap_err().to_string().contains("leak"));
        fs::write(course, before)?;

        let manifest = root.join("samples.jsonl");
        let before = fs::read_to_string(&manifest)?;
        fs::write(
            &manifest,
            before.replacen("images/frame-000000-000000.png", "../outside.png", 1),
        )?;
        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("metadata")
        );
        fs::write(manifest, before)?;

        let rgb_path = root.join("images/frame-000000-000000.png");
        let valid_rgb = fs::read(&rgb_path)?;
        image::RgbImage::from_pixel(31, 24, image::Rgb([0, 0, 0])).save(&rgb_path)?;
        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("dimensions or classes")
        );
        fs::write(&rgb_path, valid_rgb)?;

        image::GrayImage::from_pixel(32, 24, image::Luma([255]))
            .save(root.join("masks/frame-000000-000000.png"))?;
        assert!(validate(&root).unwrap_err().to_string().contains("classes"));
        Ok(())
    }

    #[test]
    fn rejects_one_bit_grayscale_png_mask() -> Result<()> {
        const ONE_BIT_GRAY_PNG: &[u8] = &[
            0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x18, 0x01, 0x00, 0x00, 0x00,
            0x00, 0xb3, 0x28, 0xc2, 0x99, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9c, 0x63, 0x60, 0x18, 0x18, 0x00, 0x00, 0x00, 0x78, 0x00, 0x01, 0x0b, 0xce, 0xbd,
            0x08, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
        ];
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("dataset");
        export(&root, fixture_options(2), fixture_rules(), fixture_camera())?;

        let mask_path = root.join("masks/frame-000000-000000.png");
        fs::write(&mask_path, ONE_BIT_GRAY_PNG)?;
        let decoded = image::open(&mask_path)?;
        assert_eq!(decoded.color(), ColorType::L8);
        assert!(decoded.as_bytes().iter().all(|&value| value == 0));

        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("invalid PNG encoding")
        );
        Ok(())
    }

    #[test]
    fn checked_in_v1_fixture_validates() -> Result<()> {
        validate(&Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/dataset-v1"))
    }

    #[test]
    fn accepts_finite_pose_and_domain_metadata_from_another_sampler() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("dataset");
        export(&root, fixture_options(1), fixture_rules(), fixture_camera())?;

        let manifest = root.join("samples.jsonl");
        let mut lines: Vec<serde_json::Value> = fs::read_to_string(&manifest)?
            .lines()
            .map(serde_json::from_str)
            .collect::<std::result::Result<_, _>>()?;
        lines[0]["pose"]["xy_m"][0] = serde_json::json!(12.5);
        lines[0]["domain"]["floor"] = serde_json::json!(0.75);
        fs::write(
            &manifest,
            lines
                .iter()
                .map(serde_json::to_string)
                .collect::<std::result::Result<Vec<_>, _>>()?
                .join("\n")
                + "\n",
        )?;

        validate(&root)
    }

    #[test]
    fn output_is_worker_count_independent() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let single = temp.path().join("single");
        let multiple = temp.path().join("multiple");
        export(
            &single,
            fixture_options(1),
            fixture_rules(),
            fixture_camera(),
        )?;
        export(
            &multiple,
            fixture_options(3),
            fixture_rules(),
            fixture_camera(),
        )?;

        let mut single_meta: serde_json::Value = read(&single.join("dataset.json"))?;
        let mut multiple_meta: serde_json::Value = read(&multiple.join("dataset.json"))?;
        single_meta["options"]["workers"] = serde_json::json!(0);
        multiple_meta["options"]["workers"] = serde_json::json!(0);
        assert_eq!(single_meta, multiple_meta);

        let relative_files = files(&single)?;
        assert_eq!(relative_files, files(&multiple)?);
        for relative in relative_files {
            if relative == Path::new("dataset.json") {
                continue;
            }
            assert_eq!(
                fs::read(single.join(&relative))?,
                fs::read(multiple.join(&relative))?,
                "worker count changed {}",
                relative.display()
            );
        }
        Ok(())
    }

    #[test]
    fn unsupported_dataset_and_course_versions_are_actionable() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("dataset");
        export(&root, fixture_options(1), fixture_rules(), fixture_camera())?;

        let dataset = root.join("dataset.json");
        let original_dataset = fs::read_to_string(&dataset)?;
        let mut meta: serde_json::Value = serde_json::from_str(&original_dataset)?;
        meta["schema"] = serde_json::json!(2);
        fs::write(&dataset, serde_json::to_vec(&meta)?)?;
        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("unsupported dataset schema version 2")
        );
        fs::write(&dataset, original_dataset)?;

        let course = root.join("courses/course-000000.json");
        let original_course = fs::read_to_string(&course)?;
        let mut course_value: serde_json::Value = serde_json::from_str(&original_course)?;
        course_value["schema"] = serde_json::json!(2);
        fs::write(&course, serde_json::to_vec(&course_value)?)?;
        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("unsupported course schema version 2")
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_outside_dataset_root() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("dataset");
        export(&root, fixture_options(1), fixture_rules(), fixture_camera())?;

        let image_path = root.join("images/frame-000000-000000.png");
        fs::remove_file(&image_path)?;
        let outside = temp.path().join("outside.png");
        image::RgbImage::from_pixel(32, 24, image::Rgb([0, 0, 0])).save(&outside)?;
        std::os::unix::fs::symlink(&outside, &image_path)?;

        assert!(
            validate(&root)
                .unwrap_err()
                .to_string()
                .contains("escapes its root")
        );
        Ok(())
    }
}
