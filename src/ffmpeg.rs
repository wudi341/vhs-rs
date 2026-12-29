//! Run the optional encoder/decoder with a cancellable lifetime. A pipe can
//! block in either direction, so checking only between frames is insufficient.
use std::fs::File;
use std::io::{Read, Seek};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitStatus};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::config::Cancellation;

pub struct Ffmpeg {
    pub stdin: Option<ChildStdin>,
    pub stdout: Option<ChildStdout>,
    errors: File,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<Result<ExitStatus>>>,
}

struct Reap(Child);

impl Drop for Reap {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Ffmpeg {
    pub fn spawn(command: &mut Command, cancel: &Cancellation) -> Result<Self> {
        cancel.check()?;
        let errors = tempfile::tempfile()?;
        let mut child = Reap(
            command
                .stderr(errors.try_clone()?)
                .spawn()
                .context("cannot start ffmpeg")?,
        );
        let stdin = child.0.stdin.take();
        let stdout = child.0.stdout.take();
        let cancel = cancel.clone();
        let (stop, rx) = mpsc::channel();
        // Killing the child closes its end of the pipe and wakes the caller.
        // Reap also runs if starting the thread fails or the owner is dropped.
        let worker = thread::Builder::new()
            .name("vhs-ffmpeg".into())
            .spawn(move || {
                loop {
                    cancel.check()?;
                    if let Some(status) = child.0.try_wait()? {
                        return Ok(status);
                    }
                    if !matches!(
                        rx.recv_timeout(Duration::from_millis(25)),
                        Err(RecvTimeoutError::Timeout)
                    ) {
                        bail!("ffmpeg stopped");
                    }
                }
            })?;
        Ok(Self {
            stdin,
            stdout,
            errors,
            stop,
            worker: Some(worker),
        })
    }

    pub fn wait(&mut self) -> Result<()> {
        self.stdin.take();
        self.stdout.take();
        let worker = self.worker.take().context("ffmpeg already finished")?;
        let status = worker
            .join()
            .map_err(|_| anyhow::anyhow!("ffmpeg monitor failed"))??;
        if !status.success() {
            self.errors.rewind()?;
            let mut message = Vec::new();
            Read::by_ref(&mut self.errors)
                .take(8192)
                .read_to_end(&mut message)?;
            bail!(
                "ffmpeg failed ({status}): {}",
                String::from_utf8_lossy(&message).trim()
            );
        }
        Ok(())
    }
}

impl Drop for Ffmpeg {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            let _ = self.stop.send(());
            let _ = worker.join();
        }
    }
}

#[cfg(all(test, unix, feature = "ssh"))]
mod tests {
    use super::*;

    #[test]
    fn cancelling_a_session_stops_only_its_process() {
        let first = Cancellation::default();
        let second = Cancellation::default();
        let mut waiting = Ffmpeg::spawn(Command::new("sleep").arg("10"), &first).unwrap();
        let mut other = Ffmpeg::spawn(Command::new("sleep").arg("0"), &second).unwrap();
        first.cancel();
        let error = waiting.wait().unwrap_err();
        assert_eq!(error.to_string(), "recording cancelled");
        other.wait().unwrap();
        second.check().unwrap();
    }
}
