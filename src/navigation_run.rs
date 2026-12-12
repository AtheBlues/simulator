// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use crate::{
    dataset::RenderProfile,
    render::Scene,
    robot::{RobotProfile, valid_track},
    track::{Course, Kind, Point, Rules, Tile},
};
use anyhow::{Context, ensure};
use clap::Args;
use image::Rgb;
use std::{
    collections::HashSet,
    ffi::OsString,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct SimulateArgs {
    /// New directory for summaries, tick telemetry, and overview traces.
    #[arg(long)]
    out: PathBuf,
    /// Save every RGB8 camera frame for exact replay.
    #[arg(long)]
    frames: bool,
    /// Evaluate only this generated 8-tile course seed.
    #[arg(long)]
    seed: Option<u64>,
    /// Evaluate a saved, explicitly selected course.
    #[arg(long, conflicts_with = "seed")]
    course: Option<PathBuf>,
    /// Effective differential-drive track width in metres.
    #[arg(long, value_parser = parse_track)]
    track_m: Option<f64>,
    /// Camera and effective track width from a TOML robot profile.
    #[arg(long)]
    robot: Option<PathBuf>,
    /// Render variation sampled once per episode.
    #[arg(long, value_enum, default_value = "baseline")]
    render_profile: RenderProfile,
    #[command(flatten)]
    mask: MaskArgs,
}

#[derive(Args)]
pub struct ReplayArgs {
    /// Directory of sequentially named RGB8 PNGs from the navigation camera.
    #[arg(long)]
    input: PathBuf,
    /// New JSONL file for reconstructed observations and commands.
    #[arg(long)]
    out: PathBuf,
    /// Effective track width used when recording the frames.
    #[arg(long, value_parser = parse_track)]
    track_m: Option<f64>,
    /// TOML robot profile used when recording the frames.
    #[arg(long)]
    robot: Option<PathBuf>,
    #[command(flatten)]
    mask: MaskArgs,
}

#[derive(Args, Default)]
struct MaskArgs {
    /// Local executable that reads RGB frames and returns masks.
    #[arg(long)]
    mask_program: Option<PathBuf>,
    /// Argument for the mask program, for example --mask-arg=-m.
    #[arg(long, requires = "mask_program", allow_hyphen_values = true)]
    mask_arg: Vec<OsString>,
}

impl MaskArgs {
    fn backend(&self, camera: Camera) -> Result<Box<dyn Perception>> {
        match &self.mask_program {
            Some(program) => Ok(Box::new(MaskPerception {
                camera,
                process: pipe::MaskProcess::spawn(program, &self.mask_arg)?,
            })),
            None => Ok(Box::new(Classical(camera))),
        }
    }

    fn name(&self) -> &'static str {
        if self.mask_program.is_some() {
            "external-mask"
        } else {
            "classical"
        }
    }
}

fn parse_track(input: &str) -> Result<f64> {
    let width: f64 = input.parse()?;
    ensure!(valid_track(width), "track width must be 0.05–0.5 m");
    Ok(width)
}

#[derive(Serialize)]
struct Step {
    tick: u64,
    time_ms: u64,
    state: State,
    observation: Option<Observation>,
    command: Command,
}

impl Step {
    fn new(tick: u64, observation: Option<Observation>, controller: &mut Controller) -> Self {
        let command = controller.step(tick, observation.map(|o| (tick, o)));
        Self {
            tick,
            time_ms: tick * STEP_MS,
            state: controller.state,
            observation,
            command,
        }
    }
}

#[derive(Serialize)]
struct Telemetry {
    #[serde(flatten)]
    step: Step,
    pose: Pose,
    progress_m: f64,
    cross_track_m: f64,
    command_applied: bool,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Completed,
    LineLost,
    Timeout,
}

#[derive(Serialize)]
struct Run {
    outcome: Outcome,
    steps: u64,
    elapsed_ms: u64,
    travelled_m: f64,
    progress_m: f64,
    route_m: f64,
    rms_cross_track_m: f64,
    max_cross_track_m: f64,
    line_losses: u64,
    frames_without_line: u64,
}

#[derive(Serialize)]
struct CaseReport {
    name: String,
    seed: u64,
    layout_key: Vec<u8>,
    straight_tiles: usize,
    left_turns: usize,
    right_turns: usize,
    gaps: usize,
    junctions: usize,
    intersections: usize,
    pixel: Run,
    oracle_diagnostic: Run,
}

#[derive(Serialize)]
struct Report {
    schema: u32,
    tick_ms: u64,
    track_m: f64,
    camera: Camera,
    perception_backend: &'static str,
    render_profile: RenderProfile,
    pixel_completed: usize,
    oracle_completed: usize,
    cases: Vec<CaseReport>,
}

struct PathSample {
    point: Point,
    distance: f64,
}

struct Route {
    samples: Vec<PathSample>,
    progress: f64,
}

impl Route {
    fn new(course: &Course) -> Self {
        let size = course.rules.tile_m;
        let mut samples = vec![PathSample {
            point: course.route[0].path(0.0, size),
            distance: 0.0,
        }];
        for tile in &course.route {
            for i in 1..=64 {
                let point = tile.path(f64::from(i) / 64.0, size);
                let last = samples.last().unwrap();
                samples.push(PathSample {
                    point,
                    distance: last.distance + norm(delta(point, last.point)),
                });
            }
        }
        Self {
            samples,
            progress: 0.0,
        }
    }

    fn length(&self) -> f64 {
        self.samples.last().unwrap().distance
    }

    fn initialize(&mut self, position: Point) -> f64 {
        // Spawn is defined on the first tile. Project over that tile only so
        // a nearby later section cannot move the cursor forward at startup.
        let mut best = (f64::INFINITY, self.progress);
        for pair in self.samples[..=64].windows(2) {
            let [a, b] = pair else { unreachable!() };
            let segment = delta(b.point, a.point);
            let relative = delta(position, a.point);
            let t = (dot(segment, relative) / dot(segment, segment)).clamp(0.0, 1.0);
            let error = norm(std::array::from_fn(|i| relative[i] - t * segment[i]));
            if error < best.0 {
                best = (error, a.distance + t * (b.distance - a.distance));
            }
        }
        if best.0 <= 0.06 {
            self.progress = best.1;
        }
        best.0
    }

    fn measure(&mut self, position: Point) -> f64 {
        // Restrict projection to neighboring route segments so a nearby parallel
        // or folded section cannot jump the completion cursor.
        let start = self
            .samples
            .partition_point(|p| p.distance < self.progress - 0.12);
        let end = self
            .samples
            .partition_point(|p| p.distance <= self.progress + 0.09);
        let mut best = (f64::INFINITY, self.progress);
        for pair in self.samples[start.saturating_sub(1)..end].windows(2) {
            let [a, b] = pair else { unreachable!() };
            let segment = delta(b.point, a.point);
            let relative = delta(position, a.point);
            let t = (dot(segment, relative) / dot(segment, segment)).clamp(0.0, 1.0);
            let error = norm(std::array::from_fn(|i| relative[i] - t * segment[i]));
            if error < best.0 {
                best = (error, a.distance + t * (b.distance - a.distance));
            }
        }
        // Freeze progress during a departure so a path off the course cannot
        // accumulate traversal credit.
        if best.0 <= 0.06 {
            self.progress = self.progress.max(best.1);
        }
        best.0
    }

    fn finished(&self, cross_track: f64) -> bool {
        self.progress >= self.length() - 0.045 && cross_track <= 0.045
    }

    fn oracle_target(&self, pose: Pose) -> Option<Observation> {
        let index = self
            .samples
            .partition_point(|p| p.distance < self.progress + 0.135);
        let point = self.samples[index.min(self.samples.len() - 1)].point;
        let [dx, dy] = delta(point, pose.xy_m);
        let (sin, cos) = pose.heading_rad.sin_cos();
        let forward_m = dx * cos + dy * sin;
        (forward_m > 0.0).then_some(Observation {
            forward_m,
            right_m: -dx * sin + dy * cos,
            confidence: 1.0,
        })
    }
}

fn delta(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn norm(p: Point) -> f64 {
    p[0].hypot(p[1])
}

fn append(writer: &mut impl Write, value: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut *writer, value)?;
    writer.write_all(b"\n")?;
    Ok(())
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let mut writer = BufWriter::new(File::create_new(path)?);
    serde_json::to_writer_pretty(&mut writer, value)?;
    writer.flush()?;
    Ok(())
}

fn frame_name(tick: u64) -> String {
    format!("{tick:08}.png")
}

fn run(
    course: &Course,
    case_dir: &Path,
    args: &SimulateArgs,
    robot: &RobotProfile,
    mut perception: Option<&mut dyn Perception>,
) -> Result<Run> {
    let scene = Scene::new(course);
    let mut route = Route::new(course);
    let mut controller = Controller::new(args.track_m.unwrap_or(robot.drive.track_m));
    let size = course.rules.tile_m;
    let first = &course.route[0];
    let position = first.path(0.15, size);
    let [dx, dy] = delta(first.path(0.16, size), position);
    let heading = dy.atan2(dx);
    let mut pose = Pose {
        xy_m: [
            position[0] - 0.014 * heading.sin(),
            position[1] + 0.014 * heading.cos(),
        ],
        heading_rad: heading + 0.08,
    };
    let (_, domain) = scene.sample(course.seed ^ 0x021a_37dd);
    let prefix = if perception.is_some() {
        args.mask.name()
    } else {
        "oracle"
    };
    let frames = args.frames && perception.is_some();
    let frame_dir = case_dir.join("frames");
    if frames {
        fs::create_dir(&frame_dir)?;
    }
    let mut trace = scene.overview();
    let mut log = BufWriter::new(File::create_new(case_dir.join(format!("{prefix}.jsonl")))?);
    let mut metrics = Run {
        outcome: Outcome::Timeout,
        steps: 0,
        elapsed_ms: 0,
        travelled_m: 0.0,
        progress_m: 0.0,
        route_m: route.length(),
        rms_cross_track_m: 0.0,
        max_cross_track_m: 0.0,
        line_losses: 0,
        frames_without_line: 0,
    };
    let initial_progress = {
        route.initialize(pose.xy_m);
        route.progress
    };
    let step_limit = (route.length() / (0.055 * DT)).ceil() as u64 + 20;
    let mut previous_seen = true;
    for tick in 0..step_limit {
        let error = route.measure(pose.xy_m);
        let finished = route.finished(error);
        let observation = if let Some(backend) = &mut perception {
            let (rgb, _) = args.render_profile.render(
                &scene,
                robot.camera,
                pose,
                domain,
                course.seed.wrapping_add(tick),
                course.seed,
            )?;
            if frames {
                save_rgb_png(&frame_dir.join(frame_name(tick)), &rgb)?;
            }
            backend.observe(&rgb)?
        } else {
            route.oracle_target(pose)
        };
        let step = Step::new(tick, observation, &mut controller);
        metrics.steps += 1;
        metrics.rms_cross_track_m += error * error;
        metrics.max_cross_track_m = metrics.max_cross_track_m.max(error);
        metrics.frames_without_line += u64::from(observation.is_none());
        metrics.line_losses += u64::from(previous_seen && observation.is_none());
        previous_seen = observation.is_some();
        let [x, y] = pose
            .xy_m
            .map(|p| (p * f64::from(trace.width()) / (size * f64::from(course.grid))) as i32);
        if x >= 0 && y >= 0 && x < trace.width() as i32 && y < trace.height() as i32 {
            trace.put_pixel(x as u32, y as u32, Rgb([236, 70, 40]));
        }
        let command = step.command;
        let command_applied = !finished && controller.state != State::Stop && tick + 1 < step_limit;
        append(
            &mut log,
            &Telemetry {
                step,
                pose,
                progress_m: route.progress - initial_progress,
                cross_track_m: error,
                command_applied,
            },
        )?;
        if finished || controller.state == State::Stop {
            metrics.outcome = if finished {
                Outcome::Completed
            } else {
                Outcome::LineLost
            };
            break;
        }
        if !command_applied {
            break;
        }
        command.advance(&mut pose);
        metrics.travelled_m += command.speed_mps * DT;
        metrics.elapsed_ms += STEP_MS;
    }
    if let Some(perception) = perception.as_deref() {
        perception.check_interrupted()?;
    }
    metrics.progress_m = route.progress - initial_progress;
    metrics.rms_cross_track_m = (metrics.rms_cross_track_m / metrics.steps as f64).sqrt();
    log.flush()?;
    save_rgb_png(&case_dir.join(format!("{prefix}-trace.png")), &trace)?;
    Ok(metrics)
}

fn save_rgb_png(path: &Path, image: &image::RgbImage) -> Result<()> {
    use png::{BitDepth, ColorType, Encoder};
    use std::{fs::OpenOptions, io::BufWriter};

    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let mut writer = BufWriter::new(file);
    let mut encoder = Encoder::new(&mut writer, image.width(), image.height());
    encoder.set_color(ColorType::Rgb);
    encoder.set_depth(BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(image.as_raw())?;
    png_writer.finish()?;
    writer.flush()?;
    Ok(())
}

const HOLDOUT_SEEDS: [u64; 6] = [11001, 11002, 11003, 11004, 11006, 11007];

fn fixture(name: &str, ports: &[usize], rules: Rules) -> (String, Course) {
    let mut cell = [2, 2];
    let route = ports
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let entry = (pair[0] + 2) % 4;
            let exit = pair[1];
            let turn = (exit + 4 - entry) % 4;
            let tile = Tile {
                cell,
                kind: if turn == 2 {
                    Kind::Straight
                } else {
                    Kind::Corner
                },
                rotation: if turn == 3 { exit } else { entry },
                entry,
                exit,
                gap_m: if name == "straight-gap" && i == 2 {
                    rules.tile_m * 0.25
                } else {
                    0.0
                },
            };
            let step = [[0, -1], [1, 0], [0, 1], [-1, 0]][exit];
            cell = [cell[0] + step[0], cell[1] + step[1]];
            tile
        })
        .collect();
    (
        name.to_owned(),
        Course {
            schema: 1,
            seed: 84,
            rules,
            grid: 9,
            route,
        },
    )
}

fn evaluation_courses(args: &SimulateArgs) -> Result<Vec<(String, Course)>> {
    if let Some(path) = &args.course {
        let course = crate::dataset::read::<Course>(path)?;
        course.validate()?;
        return Ok(vec![("custom".into(), course)]);
    }

    let rules: Rules = serde_json::from_str(include_str!("../configs/rules/rcj-2027.json"))?;
    let seeds = args.seed.as_slice();
    let mut courses = if seeds.is_empty() {
        vec![
            fixture("straight-gap", &[1, 1, 1, 1, 1, 1], rules.clone()),
            fixture("left-right", &[1, 1, 0, 0, 1, 1, 1], rules.clone()),
        ]
    } else {
        Vec::new()
    };
    let mut layouts = HashSet::new();
    for &seed in if seeds.is_empty() {
        &HOLDOUT_SEEDS
    } else {
        seeds
    } {
        let course = Course::generate(seed, 8, 8, rules.clone())?;
        ensure!(
            layouts.insert(course.layout_key()),
            "duplicate holdout layout for seed {seed}"
        );
        courses.push((format!("seed-{seed}"), course));
    }
    Ok(courses)
}

pub fn simulate(args: SimulateArgs) -> Result<()> {
    let robot = RobotProfile::load(args.robot.as_deref())?;
    let courses = evaluation_courses(&args)?;
    create_parent(&args.out)?;
    fs::create_dir(&args.out).with_context(|| format!("creating {}", args.out.display()))?;
    let mut report = Report {
        schema: 1,
        tick_ms: STEP_MS,
        track_m: args.track_m.unwrap_or(robot.drive.track_m),
        camera: robot.camera,
        perception_backend: args.mask.name(),
        render_profile: args.render_profile,
        pixel_completed: 0,
        oracle_completed: 0,
        cases: Vec::new(),
    };
    for (name, course) in courses {
        course.validate()?;
        let dir = args.out.join(&name);
        fs::create_dir(&dir)?;
        write_json(&dir.join("course.json"), &course)?;
        let pixel = {
            let mut backend = args.mask.backend(robot.camera)?;
            let result = run(&course, &dir, &args, &robot, Some(backend.as_mut()))?;
            backend.check_interrupted()?;
            result
        };
        pipe::check_interrupted()?;
        let oracle_diagnostic = run(&course, &dir, &args, &robot, None)?;
        report.pixel_completed += usize::from(pixel.outcome == Outcome::Completed);
        report.oracle_completed += usize::from(oracle_diagnostic.outcome == Outcome::Completed);
        report.cases.push(CaseReport {
            name,
            seed: course.seed,
            layout_key: course.layout_key(),
            straight_tiles: course
                .route
                .iter()
                .filter(|t| t.kind == Kind::Straight)
                .count(),
            left_turns: course
                .route
                .iter()
                .filter(|t| (t.exit + 4 - t.entry) % 4 == 1)
                .count(),
            right_turns: course
                .route
                .iter()
                .filter(|t| (t.exit + 4 - t.entry) % 4 == 3)
                .count(),
            gaps: course.route.iter().filter(|t| t.gap_m > 0.0).count(),
            junctions: course
                .route
                .iter()
                .filter(|t| t.kind == Kind::Junction)
                .count(),
            intersections: course
                .route
                .iter()
                .filter(|t| t.kind == Kind::Intersection)
                .count(),
            pixel,
            oracle_diagnostic,
        });
    }
    write_json(&args.out.join("summary.json"), &report)?;
    println!(
        "{} completed {}/{}. Oracle completed {}/{}.",
        report.perception_backend,
        report.pixel_completed,
        report.cases.len(),
        report.oracle_completed,
        report.cases.len()
    );
    Ok(())
}

fn create_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}

pub fn replay(args: ReplayArgs) -> Result<()> {
    let robot = RobotProfile::load(args.robot.as_deref())?;
    let mut paths = Vec::new();
    for entry in fs::read_dir(&args.input)? {
        let path = entry?.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            paths.push(path);
        }
    }
    paths.sort_unstable();
    ensure!(!paths.is_empty(), "replay directory has no PNG frames");
    for (tick, path) in paths.iter().enumerate() {
        let expected = frame_name(tick as u64);
        ensure!(
            path.file_name()
                .is_some_and(|name| name == expected.as_str()),
            "expected contiguous frame {expected}, found {}",
            path.display()
        );
    }
    create_parent(&args.out)?;
    // Publish only fully decoded replays, without overwriting existing output.
    let parent = args
        .out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    let mut output = BufWriter::new(temporary.as_file_mut());
    let mut controller = Controller::new(args.track_m.unwrap_or(robot.drive.track_m));
    let mut backend = args.mask.backend(robot.camera)?;
    for (tick, path) in paths.iter().enumerate() {
        let image = image::open(path)?;
        let rgb = image
            .as_rgb8()
            .with_context(|| format!("{} requires RGB8", path.display()))?;
        ensure!(
            rgb.dimensions() == (robot.camera.width, robot.camera.height),
            "{} requires {}x{}",
            path.display(),
            robot.camera.width,
            robot.camera.height,
        );
        let observation = backend.observe(rgb)?;
        append(
            &mut output,
            &Step::new(tick as u64, observation, &mut controller),
        )?;
    }
    drop(backend);
    output.flush()?;
    drop(output);
    // Disarming the handler drains any active forwarder; check immediately
    // before publication so a late Ctrl-C cannot publish a successful replay.
    pipe::check_interrupted()?;
    temporary.persist_noclobber(&args.out)?;
    if let Err(interrupted) = pipe::check_interrupted() {
        let _ = fs::remove_file(&args.out);
        return Err(interrupted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_start_cursor_uses_the_spawn_position_on_the_first_tile() {
        let course = Course {
            schema: 1,
            seed: 1,
            rules: Rules {
                id: "route-start-test".into(),
                tile_m: 2.0,
                line_m: 0.015,
                source: "test".into(),
            },
            grid: 4,
            route: (0..3)
                .map(|x| Tile {
                    cell: [x, 1],
                    kind: Kind::Straight,
                    rotation: 3,
                    entry: 3,
                    exit: 1,
                    gap_m: 0.0,
                })
                .collect(),
        };
        course.validate().unwrap();
        let start = course.route[0].path(0.15, course.rules.tile_m);
        let pose = Pose {
            xy_m: start,
            heading_rad: 0.0,
        };
        let mut route = Route::new(&course);

        route.measure(start);
        assert_eq!(route.progress, 0.0);
        assert!(route.oracle_target(pose).is_none());

        route.initialize(start);
        assert!((route.progress - 0.30).abs() < 1e-9);
        assert!(route.oracle_target(pose).is_some());
    }

    #[test]
    fn replay_is_deterministic_and_rejects_missing_frame() {
        let temp = tempfile::tempdir().unwrap();
        let input = temp.path().join("frames");
        fs::create_dir(&input).unwrap();
        let camera = camera().unwrap();
        let rgb = RgbImage::from_fn(camera.width, camera.height, |x, _| {
            Rgb([if x.abs_diff(camera.width / 2) <= 3 {
                22
            } else {
                230
            }; 3])
        });
        for tick in 0..3 {
            rgb.save(input.join(frame_name(tick))).unwrap();
        }
        let replay_to = |file: &str| {
            replay(ReplayArgs {
                input: input.clone(),
                out: temp.path().join(file),
                track_m: None,
                robot: None,
                mask: MaskArgs::default(),
            })
        };
        replay_to("first.jsonl").unwrap();
        replay_to("second.jsonl").unwrap();
        let read = |file| fs::read_to_string(temp.path().join(file)).unwrap();
        let first = read("first.jsonl");
        assert_eq!(first, read("second.jsonl"));
        let ticks: Vec<_> = first
            .lines()
            .map(|line| {
                let frame: serde_json::Value = serde_json::from_str(line).unwrap();
                assert!(frame["observation"].is_object());
                frame["time_ms"].as_u64().unwrap()
            })
            .collect();
        assert_eq!(ticks, [0, STEP_MS, 2 * STEP_MS]);
        fs::remove_file(input.join(frame_name(1))).unwrap();
        assert!(replay_to("incomplete.jsonl").is_err());
        assert!(!temp.path().join("incomplete.jsonl").exists());
    }
}
