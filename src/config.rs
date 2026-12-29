use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;

use crate::tape::{Bar, Command, Op, Setting};
use crate::theme::Theme;

#[cfg(windows)]
pub const DEFAULT_SHELL: &str = "cmd";
#[cfg(not(windows))]
pub const DEFAULT_SHELL: &str = "bash";

#[derive(Default, Debug, Clone)]
pub struct Outputs {
    pub gif: Option<PathBuf>,
    pub mp4: Option<PathBuf>,
    pub webm: Option<PathBuf>,
    pub frames: Option<PathBuf>,
    pub text: Option<PathBuf>,
}

impl Outputs {
    pub fn has_frames(&self) -> bool {
        self.gif.is_some() || self.mp4.is_some() || self.webm.is_some() || self.frames.is_some()
    }

    pub fn needs_ffmpeg(&self) -> bool {
        self.mp4.is_some() || self.webm.is_some()
    }

    pub fn set(&mut self, path: &Path, cli: bool) -> Result<()> {
        let slot = match crate::tape::output_extension(path) {
            _ if !cli && path.to_string_lossy().ends_with('/') => &mut self.frames,
            Some("gif") => &mut self.gif,
            Some("mp4") => &mut self.mp4,
            Some("webm") => &mut self.webm,
            _ if cli => bail!("unsupported output {path:?}: -o takes .gif, .webm and .mp4 files"),
            Some("txt" | "ascii" | "test") => &mut self.text,
            Some("png") => &mut self.frames,
            _ => bail!("unsupported output {path:?}"),
        };
        *slot = Some(path.to_owned());
        Ok(())
    }
}

#[derive(Debug)]
pub struct Settings {
    pub shell: String,
    pub env: BTreeMap<String, String>,
    pub font_family: String,
    pub font_size: u32,
    pub letter_spacing: f64,
    pub line_height: f64,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub rows: Option<u32>,
    pub columns: Option<u32>,
    pub padding: u32,
    pub margin: u32,
    pub margin_fill: String,
    pub bar: Bar,
    pub bar_size: u32,
    pub radius: u32,
    pub theme: Theme,
    pub blink: bool,
    pub fps: u32,
    pub speed: f64,
    pub offset: f64,
    pub typing: Duration,
    pub wait_timeout: Duration,
    pub wait_pattern: Regex,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shell: DEFAULT_SHELL.to_owned(),
            env: BTreeMap::new(),
            font_family: "JetBrains Mono,DejaVu Sans Mono,Menlo,Bitstream Vera Sans Mono,Inconsolata,Roboto Mono,Hack,Consolas,monospace".into(),
            font_size: 22,
            letter_spacing: 1.0,
            line_height: 1.0,
            width: None, height: None, rows: None, columns: None,
            padding: 60,
            margin: 0,
            margin_fill: "#171717".into(),
            bar: Bar::None,
            bar_size: 30,
            radius: 0,
            theme: Theme::default(),
            blink: true,
            fps: 50,
            speed: 1.0,
            offset: 0.0,
            typing: Duration::from_millis(50),
            wait_timeout: Duration::from_secs(15),
            wait_pattern: Regex::new(">$").unwrap(),
        }
    }
}

impl Settings {
    fn apply(&mut self, setting: &Setting) -> Result<()> {
        use Setting::*;
        match setting {
            Shell(s) => self.shell.clone_from(s),
            FontFamily(s) => self.font_family.clone_from(s),
            FontSize(n) => self.font_size = *n,
            LetterSpacing(n) => self.letter_spacing = *n,
            LineHeight(n) => self.line_height = *n,
            Width(n) => self.width = Some(*n),
            Height(n) => self.height = Some(*n),
            Rows(n) => self.rows = Some(*n),
            Columns(n) => self.columns = Some(*n),
            Padding(n) => self.padding = *n,
            Margin(n) => self.margin = *n,
            MarginFill(s) => self.margin_fill.clone_from(s),
            WindowBar(style) => self.bar = *style,
            WindowBarSize(n) => self.bar_size = *n,
            BorderRadius(n) => self.radius = *n,
            Theme(s) => self.theme = crate::theme::Theme::parse(s)?,
            CursorBlink(b) => self.blink = *b,
            Framerate(n) => self.fps = *n,
            PlaybackSpeed(n) => self.speed = *n,
            LoopOffset(n) => self.offset = *n,
            TypingSpeed(t) => self.typing = *t,
            WaitTimeout(t) => self.wait_timeout = *t,
            WaitPattern(rx) => self.wait_pattern = rx.clone(),
        }
        ensure!(
            self.width.is_none() || self.columns.is_none(),
            "cannot set both Width and Columns"
        );
        ensure!(
            self.height.is_none() || self.rows.is_none(),
            "cannot set both Height and Rows"
        );
        Ok(())
    }

    pub fn margin(&self) -> u32 {
        if self.margin_fill.is_empty() {
            0
        } else {
            self.margin
        }
    }

    pub fn bar_height(&self) -> u32 {
        if self.bar == Bar::None {
            0
        } else {
            self.bar_size
        }
    }
}

#[derive(Clone, Default)]
pub struct Cancellation(Arc<AtomicBool>);

impl Cancellation {
    #[cfg(feature = "ssh")]
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn check(&self) -> Result<()> {
        ensure!(!self.0.load(Ordering::Relaxed), "recording cancelled");
        crate::check_cancelled()
    }
}

pub struct Plan {
    pub cancellation: Cancellation,
    pub settings: Settings,
    pub outputs: Outputs,
    pub actions: Vec<Command>,
}

impl Plan {
    pub fn check(&self) -> Result<()> {
        self.cancellation.check()
    }

    /// Do all fallible setup before starting the shell. Env is scoped to this
    /// recording, including when multiple SSH sessions run concurrently.
    pub fn build(commands: Vec<Command>, overrides: &[PathBuf], quiet: bool) -> Result<Self> {
        // Empty and comment-only tapes are syntactically valid, but have
        // nothing to execute. Do not launch a shell for them.
        ensure!(!commands.is_empty(), "no input provided");
        let mut settings = Settings::default();
        let mut outputs = Outputs::default();
        let mut actions = Vec::new();
        let mut requirements = Vec::new();
        for command in commands {
            let header = actions.is_empty();
            match &command.op {
                Op::Env(key, value) => {
                    settings.env.insert(key.clone(), value.clone());
                    actions.push(command);
                    continue;
                }
                Op::Output(path) => outputs
                    .set(path, false)
                    .with_context(|| command.at.to_string())?,
                Op::Set(setting) if header || matches!(setting, Setting::Shell(_)) => {
                    settings
                        .apply(setting)
                        .with_context(|| command.at.to_string())?;
                }
                Op::Require(program) if header => {
                    requirements.push((command.at.clone(), program.clone()))
                }
                Op::Set(Setting::TypingSpeed(_)) => {
                    actions.push(command);
                    continue;
                }
                Op::Set(_) | Op::Require(_) => {
                    if !quiet {
                        eprintln!(
                            "{}: WARN: '{}' ignored. Move the directive to the top of the file.",
                            command.at, command.text
                        );
                    }
                    continue;
                }
                _ => {
                    actions.push(command);
                    continue;
                }
            }
            if !quiet {
                crate::console::command(&command, false)?;
            }
        }
        if !overrides.is_empty() {
            outputs = Outputs {
                text: outputs.text.take(),
                ..Outputs::default()
            };
            for path in overrides {
                outputs.set(path, true)?;
            }
        }
        for (at, program) in requirements {
            if let Some(path) = settings.env.get("PATH") {
                which::which_in(&program, Some(path), std::env::current_dir()?)
            } else {
                which::which(&program)
            }
            .with_context(|| format!("{at}: required program {program:?} not found on PATH"))?;
        }
        if outputs.needs_ffmpeg() {
            which::which("ffmpeg").context("ffmpeg is required to encode MP4 or WebM")?;
        }
        Ok(Self {
            cancellation: Cancellation::default(),
            settings,
            outputs,
            actions,
        })
    }
}
