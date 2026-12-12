// SPDX-License-Identifier: AGPL-3.0-only
use anyhow::{Context, Result, anyhow, ensure};
use image::{GrayImage, RgbImage};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::{
    ffi::OsString,
    io::{BufReader, BufWriter, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
#[cfg(unix)]
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
#[cfg(unix)]
static ACTIVE_PROCESS_GROUP: AtomicI32 = AtomicI32::new(0);
#[cfg(unix)]
static IN_FLIGHT_SIGINT: AtomicUsize = AtomicUsize::new(0);

#[cfg(unix)]
struct InterruptGuard {
    previous: libc::sigaction,
    disarmed: bool,
}

#[cfg(unix)]
impl InterruptGuard {
    fn install() -> Result<Self> {
        INTERRUPTED.store(false, Ordering::SeqCst);
        ACTIVE_PROCESS_GROUP.store(0, Ordering::SeqCst);

        // SAFETY: a zeroed sigaction is initialized below before it is installed.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = forward_sigint as *const () as libc::sighandler_t;
        action.sa_flags = 0;
        // SAFETY: action.sa_mask points to a valid sigset_t.
        unsafe { libc::sigemptyset(&mut action.sa_mask) };

        // SAFETY: both pointers are valid for the duration of the call.
        let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
        if unsafe { libc::sigaction(libc::SIGINT, &action, &mut previous) } == -1 {
            return Err(std::io::Error::last_os_error()).context("installing SIGINT handler");
        }
        Ok(Self {
            previous,
            disarmed: false,
        })
    }

    fn set_process_group(&self, process_group: u32) {
        ACTIVE_PROCESS_GROUP.store(process_group as libc::pid_t, Ordering::SeqCst);
        // A Ctrl-C can arrive while spawn() is running, before the child PID is known.
        // Forward that already-observed interrupt as soon as its process group exists.
        if INTERRUPTED.load(Ordering::SeqCst) {
            // SAFETY: the child owns a process group whose ID is its positive PID.
            unsafe { libc::kill(-(process_group as libc::pid_t), libc::SIGINT) };
        }
    }

    fn disarm(&mut self) {
        if self.disarmed {
            return;
        }
        ACTIVE_PROCESS_GROUP.store(0, Ordering::SeqCst);
        while IN_FLIGHT_SIGINT.load(Ordering::SeqCst) != 0 {
            thread::yield_now();
        }
        // SAFETY: previous was returned by sigaction when this guard installed its handler.
        unsafe { libc::sigaction(libc::SIGINT, &self.previous, std::ptr::null_mut()) };
        self.disarmed = true;
    }
}

#[cfg(unix)]
impl Drop for InterruptGuard {
    fn drop(&mut self) {
        self.disarm();
    }
}

#[cfg(unix)]
extern "C" fn forward_sigint(_: libc::c_int) {
    // Record interruption before touching the in-flight counter. A final caller
    // check after disarm must still observe a handler that starts during drain.
    INTERRUPTED.store(true, Ordering::SeqCst);
    IN_FLIGHT_SIGINT.fetch_add(1, Ordering::SeqCst);
    let process_group = ACTIVE_PROCESS_GROUP.load(Ordering::SeqCst);
    if process_group > 0 {
        // SAFETY: kill() is async-signal-safe and the negated child PID targets its process group.
        unsafe { libc::kill(-process_group, libc::SIGINT) };
    }
    IN_FLIGHT_SIGINT.fetch_sub(1, Ordering::SeqCst);
}

#[cfg(unix)]
fn was_interrupted() -> bool {
    INTERRUPTED.load(Ordering::SeqCst)
}

#[cfg(not(unix))]
fn was_interrupted() -> bool {
    false
}

pub(super) fn check_interrupted() -> Result<()> {
    ensure!(!was_interrupted(), "interrupted by SIGINT");
    Ok(())
}

pub(super) struct MaskProcess {
    child: Option<Child>,
    requests: Option<Sender<RgbImage>>,
    masks: Receiver<Result<GrayImage>>,
    worker: Option<JoinHandle<()>>,
    #[cfg(unix)]
    _interrupt: InterruptGuard,
}

impl MaskProcess {
    pub(super) fn spawn(program: &Path, args: &[OsString]) -> Result<Self> {
        #[cfg(unix)]
        let interrupt = InterruptGuard::install()?;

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
        #[cfg(unix)]
        interrupt.set_process_group(child.id());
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
        let process = Self {
            child: Some(child),
            requests: Some(requests),
            masks,
            worker: Some(worker),
            #[cfg(unix)]
            _interrupt: interrupt,
        };
        ensure!(
            !was_interrupted(),
            "interrupted while starting perception process"
        );
        Ok(process)
    }

    pub(super) fn mask(&mut self, frame: &RgbImage) -> Result<GrayImage> {
        self.requests
            .as_ref()
            .context("perception process is closed")?
            .send(frame.clone())
            .context("perception process exited before receiving a frame")?;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            ensure!(
                !was_interrupted(),
                "interrupted while waiting for the perception process"
            );
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(anyhow!(
                    "waiting up to 15 seconds for the perception process"
                ));
            }
            match self
                .masks
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(result) => {
                    ensure!(
                        !was_interrupted(),
                        "interrupted while waiting for the perception process"
                    );
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(anyhow!("perception process exited before returning a mask"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    pub(super) fn check_interrupted(&self) -> Result<()> {
        check_interrupted()
    }
}

impl Drop for MaskProcess {
    fn drop(&mut self) {
        self.requests.take();
        if let Some(child) = self.child.as_mut() {
            #[cfg(unix)]
            // SAFETY: the child was assigned its own process group at spawn;
            // its OS process ID is a valid positive pid_t for that group.
            unsafe {
                let process_group = -(child.id() as libc::pid_t);
                let _ = libc::kill(process_group, libc::SIGKILL);
            }
            let _ = child.kill();
        }
        // Wait for any handler already using the group ID before the asynchronous
        // reaper can release the child PID for reuse.
        #[cfg(unix)]
        self._interrupt.disarm();
        if let Some(mut child) = self.child.take() {
            let _ = thread::Builder::new()
                .name("mask-process-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
        }
        // Join only if it already stopped; a broken external process cannot
        // make this destructor wait indefinitely.
        if let Some(worker) = self.worker.take().filter(|worker| worker.is_finished()) {
            let _ = worker.join();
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
