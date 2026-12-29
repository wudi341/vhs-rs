//! One raw RGBA stream feeds both video codecs. FFmpeg receives literal
//! arguments and private output paths, never a shell command.
use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, ensure};

use super::file::Staged;
use crate::config::{Cancellation, Plan};
use crate::ffmpeg::Ffmpeg;
use crate::layout::Layout;
use crate::render::canvas::Canvas;
use crate::theme::hex;

pub struct Video {
    process: Ffmpeg,
    cancellation: Cancellation,
    files: Vec<Staged>,
}

impl Video {
    pub fn start(plan: &Plan, layout: Layout, quiet: bool) -> Result<Option<Self>> {
        if !plan.outputs.needs_ffmpeg() {
            return Ok(None);
        }
        let s = &plan.settings;
        let mut command = Command::new("ffmpeg");
        command.stdin(Stdio::piped()).stdout(Stdio::null()).args([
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
            &super::OUTPUT_FPS.to_string(),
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
                crate::console::status(format_args!("Creating {}...", path.display()));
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
        let process = Ffmpeg::spawn(&mut command, &plan.cancellation)?;
        Ok(Some(Self {
            process,
            cancellation: plan.cancellation.clone(),
            files,
        }))
    }

    pub fn push(&mut self, image: &Canvas, frames: u64) -> Result<()> {
        for _ in 0..frames {
            self.cancellation.check()?;
            let stdin = self
                .process
                .stdin
                .as_mut()
                .context("ffmpeg has no input stream")?;
            if let Err(e) = stdin.write_all(image.pixels.as_flattened()) {
                self.process.wait()?;
                return Err(e).context("could not stream frame to ffmpeg");
            }
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        self.process.wait()?;
        // Check every destination before replacing the first existing file.
        for file in &self.files {
            ensure!(
                file.file()?.metadata()?.len() > 0,
                "ffmpeg produced no video"
            );
        }
        for file in self.files {
            self.cancellation.check()?;
            file.commit()?;
        }
        Ok(())
    }
}
