// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Context, Result, ensure};
use image::{GrayImage, RgbImage};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::{
    ffi::OsString,
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::Duration,
};

pub(super) struct MaskProcess {
    child: Option<Child>,
    requests: Option<Sender<RgbImage>>,
    masks: Receiver<Result<GrayImage>>,
    worker: Option<JoinHandle<()>>,
}

impl MaskProcess {
    pub(super) fn spawn(program: &Path, args: &[OsString]) -> Result<Self> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command
            .spawn()
            .with_context(|| format!("starting perception program {}", program.display()))?;
        let mut input = BufWriter::new(child.stdin.take().expect("piped stdin"));
        let mut output = BufReader::new(child.stdout.take().expect("piped stdout"));
        let (requests, frames) = mpsc::channel::<RgbImage>();
        let (results, masks) = mpsc::channel();
        let worker = thread::spawn(move || {
            for frame in frames {
                let result = exchange(&frame, &mut input, &mut output);
                let failed = result.is_err();
                if results.send(result).is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self {
            child: Some(child),
            requests: Some(requests),
            masks,
            worker: Some(worker),
        })
    }

    pub(super) fn mask(&mut self, frame: &RgbImage) -> Result<GrayImage> {
        self.requests
            .as_ref()
            .context("perception process is closed")?
            .send(frame.clone())
            .context("perception process exited before receiving a frame")?;
        self.masks
            .recv_timeout(Duration::from_secs(15))
            .context("waiting up to 15 seconds for the perception process")?
    }
}

impl Drop for MaskProcess {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(mut child) = self.child.take() {
            #[cfg(unix)]
            // SAFETY: the child was assigned its own process group at spawn;
            // its OS process ID is a valid positive pid_t for that group.
            unsafe {
                let process_group = -(child.id() as libc::pid_t);
                let _ = libc::kill(process_group, libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = thread::Builder::new()
                .name("mask-process-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        // Join only if it already stopped; a broken external process cannot
        // make this destructor wait indefinitely.
        if let Some(worker) = self.worker.take() {
            if worker.is_finished() {
                let _ = worker.join();
            }
        }
    }
}

fn exchange(rgb: &RgbImage, input: &mut impl Write, output: &mut impl Read) -> Result<GrayImage> {
    let (width, height) = rgb.dimensions();
    input
        .write_all(&width.to_le_bytes())
        .context("sending width")?;
    input
        .write_all(&height.to_le_bytes())
        .context("sending height")?;
    input.write_all(rgb.as_raw()).context("sending RGB frame")?;
    input.flush().context("flushing RGB frame")?;
    let mut ids = vec![0; rgb.as_raw().len() / 3];
    output.read_exact(&mut ids).context("reading binary mask")?;
    ensure!(
        ids.iter().all(|&id| id <= 1),
        "perception process returned a mask class outside 0/1"
    );
    GrayImage::from_raw(width, height, ids).context("invalid mask dimensions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_preserves_rgb_and_rejects_bad_masks() {
        let frame = RgbImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6]).unwrap();
        let mut wire = Vec::new();
        let mask = exchange(&frame, &mut wire, &mut [0, 1].as_slice()).unwrap();
        assert_eq!(wire, [2, 0, 0, 0, 1, 0, 0, 0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(mask.into_raw(), [0, 1]);
        assert!(exchange(&frame, &mut Vec::new(), &mut [0, 255].as_slice()).is_err());
        assert!(exchange(&frame, &mut Vec::new(), &mut [0].as_slice()).is_err());
    }
}
