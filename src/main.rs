// SPDX-License-Identifier: AGPL-3.0-only
mod dataset;
mod navigation;
mod render;
mod robot;
mod route;
mod runtime;
mod track;

use anyhow::Result;
use clap::{Parser, Subcommand};
use dataset::{Options, RenderProfile, read, write};
use render::{Camera, Scene, overlay};
use std::{
    fs,
    path::{Path, PathBuf},
};
use track::{Course, Rules};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(clap::Args)]
struct TrackArgs {
    #[arg(long, default_value_t = 42)]
    seed: u64,
    #[arg(long, default_value_t = 12)]
    length: usize,
    #[arg(long, default_value_t = 8)]
    grid: i32,
    #[arg(long)]
    rules: Option<PathBuf>,
}
impl TrackArgs {
    fn rules(&self) -> Result<Rules> {
        match &self.rules {
            Some(path) => read(path),
            None => Ok(serde_json::from_str(include_str!(
                "../configs/rules/rcj-2027.json"
            ))?),
        }
    }
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum Turn {
    Left,
    Right,
}

#[derive(Subcommand)]
enum Command {
    Runtime(runtime::Args),
    Simulate(navigation::SimulateArgs),
    Replay(navigation::ReplayArgs),
    Generate {
        #[command(flatten)]
        track: TrackArgs,
        #[arg(long)]
        out: PathBuf,
    },
    /// Write a mirrored flat intersection fixture as a course file.
    Fixture {
        #[arg(long, value_enum)]
        turn: Turn,
        #[arg(long)]
        out: PathBuf,
    },
    Render {
        #[arg(long)]
        course: PathBuf,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        camera: Option<PathBuf>,
        #[arg(long, conflicts_with = "camera")]
        robot: Option<PathBuf>,
        #[arg(long, default_value_t = 42)]
        seed: u64,
        #[arg(long, value_enum, default_value = "baseline")]
        render_profile: RenderProfile,
    },
    Dataset {
        #[command(flatten)]
        track: TrackArgs,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        camera: Option<PathBuf>,
        #[arg(long, conflicts_with = "camera")]
        robot: Option<PathBuf>,
        #[arg(long, default_value_t = 120)]
        samples: usize,
        #[arg(long, default_value_t = 6)]
        courses: usize,
        #[arg(long, default_value_t = 1)]
        val_courses: usize,
        #[arg(long, default_value_t = 1)]
        test_courses: usize,
        #[arg(long, default_value_t = 2)]
        workers: usize,
        #[arg(long, value_enum, default_value = "baseline")]
        render_profile: RenderProfile,
    },
    Validate {
        #[arg(long)]
        dataset: PathBuf,
    },
}

fn camera(path: Option<&Path>, robot: Option<&Path>) -> Result<Camera> {
    if let Some(robot) = robot {
        return Ok(robot::RobotProfile::load(Some(robot))?.camera);
    }
    let camera: Camera = match path {
        Some(path) => read(path)?,
        None => serde_json::from_str(include_str!("../configs/cameras/default.json"))?,
    };
    camera.validate()?;
    Ok(camera)
}
fn parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    Ok(())
}
fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Runtime(args) => runtime::run(args),
        Command::Simulate(args) => navigation::simulate(args),
        Command::Replay(args) => navigation::replay(args),
        Command::Generate { track, out } => {
            let course = Course::generate(track.seed, track.length, track.grid, track.rules()?)?;
            parent(&out)?;
            write(&out, &course)
        }
        Command::Fixture { turn, out } => {
            let course = Course::mirrored_fixture(matches!(turn, Turn::Right));
            course.validate()?;
            parent(&out)?;
            write(&out, &course)
        }
        Command::Render {
            course,
            out,
            camera: path,
            robot,
            seed,
            render_profile,
        } => {
            let course: Course = read(&course)?;
            course.validate()?;
            let scene = Scene::new(&course);
            let camera = camera(path.as_deref(), robot.as_deref())?;
            let (pose, domain) = scene.sample(seed);
            let (rgb, mask) = render_profile.render(&scene, camera, pose, domain, seed, seed)?;
            parent(&out)?;
            fs::create_dir(&out)?;
            rgb.save(out.join("rgb.png"))?;
            mask.save(out.join("mask.png"))?;
            overlay(&rgb, &mask).save(out.join("overlay.png"))?;
            scene.overview().save(out.join("course.png"))?;
            write(&out.join("camera.json"), &(camera, pose, domain, seed))?;
            if !render_profile.is_baseline() {
                write(&out.join("render-profile.json"), &render_profile)?;
            }
            Ok(())
        }
        Command::Dataset {
            track,
            out,
            camera: path,
            robot,
            samples,
            courses,
            val_courses,
            test_courses,
            workers,
            render_profile,
        } => {
            let options = Options {
                seed: track.seed,
                length: track.length,
                grid: track.grid,
                samples,
                courses,
                val_courses,
                test_courses,
                workers,
                render_profile,
            };
            dataset::export(
                &out,
                options,
                track.rules()?,
                camera(path.as_deref(), robot.as_deref())?,
            )
        }
        Command::Validate { dataset } => dataset::validate(&dataset),
    }
}
