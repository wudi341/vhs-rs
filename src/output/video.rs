//! One raw RGBA stream feeds both video codecs. FFmpeg receives literal
//! arguments and private output paths, never a shell command.
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, bail, ensure};

use super::file::Staged;
use crate::check_cancelled;
use crate::config::Plan;
use crate::layout::Layout;
use crate::render::canvas::Canvas;
use crate::theme::hex;

pub struct Video {
    process: Child,
    errors: File,
    files: Vec<Staged>,
    speed: f64,
    ticks: u64,
    written: u64,
}

impl Video {
    pub fn start(plan: &Plan, layout: Layout, quiet: bool) -> Result<Option<Self>> {
        if !plan.outputs.needs_ffmpeg() {
            return Ok(None);
        }
        let s = &plan.settings;
        let mut command = Command::new("ffmpeg");
        let errors = tempfile::tempfile()?;
        command
            .stdin(Stdio::piped())
            .stderr(errors.try_clone()?)
            .stdout(Stdio::null())
            .args([
                "-hide_banner",
                "-nostdin",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-s:v",
                &format!("{}x{}", layout.width, layout.height),
                "-framerate",
                &s.fps.to_string(),
                "-i",
                "pipe:0",
            ]);
        let edge = if s.margin() > 0 {
            hex(&s.margin_fill).unwrap_or(s.theme.background())
        } else {
            s.theme.background()
        };
        let [red, green, blue] = edge;
        let pad =
            format!("pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0:color=0x{red:02x}{green:02x}{blue:02x}");
        let mut files = Vec::new();
        for (path, format) in [(&plan.outputs.mp4, "mp4"), (&plan.outputs.webm, "webm")] {
            let Some(path) = path else {
                continue;
            };
            if !quiet {
                eprintln!("Creating {}...", path.display());
            }
            let dest = Staged::new(path)?;
            command.args(["-map", "0:v", "-an", "-pix_fmt", "yuv420p"]);
            if layout.width % 2 != 0 || layout.height % 2 != 0 {
                command.args(["-vf", &pad]);
            }
            match format {
                "mp4" => command.args([
                    "-c:v",
                    "libx264",
                    "-crf",
                    "20",
                    "-preset",
                    "fast",
                    "-movflags",
                    "+faststart",
                ]),
                _ => command.args([
                    "-c:v",
                    "libvpx-vp9",
                    "-crf",
                    "30",
                    "-b:v",
                    "0",
                    "-row-mt",
                    "1",
                    "-cpu-used",
                    "4",
                ]),
            };
            command.args(["-f", format]).arg(dest.temp_path());
            files.push(dest);
        }
        let process = command.spawn().context("cannot start ffmpeg")?;
        Ok(Some(Self {
            process,
            errors,
            files,
            speed: s.speed,
            ticks: 0,
            written: 0,
        }))
    }

    pub fn push(&mut self, image: &Canvas, ticks: u64) -> Result<()> {
        self.ticks += ticks;
        let end = (self.ticks as f64 / self.speed).round().max(1.) as u64;
        ensure!(end < u32::MAX as u64, "video duration is too large");
        while self.written < end {
            check_cancelled()?;
            let stdin = self
                .process
                .stdin
                .as_mut()
                .context("ffmpeg has no input stream")?;
            if let Err(e) = stdin.write_all(image.pixels.as_flattened()) {
                self.wait()?;
                return Err(e).context("could not stream frame to ffmpeg");
            }
            self.written += 1;
        }
        Ok(())
    }

    fn wait(&mut self) -> Result<()> {
        self.process.stdin.take();
        let status = self.process.wait()?;
        if !status.success() {
            self.errors.rewind()?;
            let mut message = String::new();
            Read::by_ref(&mut self.errors)
                .take(8192)
                .read_to_string(&mut message)?;
            bail!("ffmpeg failed ({status}): {}", message.trim());
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.wait()?;
        for file in self.files.drain(..) {
            file.commit()?;
        }
        Ok(())
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}
