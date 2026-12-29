use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::{config::Settings, layout::Layout};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix::Stream;
#[cfg(not(unix))]
mod pipe;
#[cfg(not(unix))]
use pipe::Stream;

pub struct Session {
    pub master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    stream: Stream,
    pub eof: bool,
}

impl Session {
    pub fn launch(settings: &Settings, layout: Layout, quiet: bool) -> Result<Option<Self>> {
        let mut cmd = shell(&settings.shell)?;
        for variable in ["PS1", "PROMPT", "BASH_SILENCE_DEPRECATION_WARNING"] {
            if let Some(value) = std::env::var_os(variable) {
                cmd.env(variable, value);
            }
        }
        for (k, v) in &settings.env {
            cmd.env(k, v);
        }
        cmd.env("TERM", "xterm-256color");
        let program = &cmd.get_argv()[0];
        // VHS still draws an empty terminal for a recognized but unavailable
        // shell. Only a failed executable lookup takes that path. PTY errors,
        // an unknown shell, or a failed Require must continue to fail.
        if let Some(path) = cmd.get_env("PATH")
            && which::which_in(program, Some(path), std::env::current_dir()?).is_err()
        {
            if !quiet {
                eprintln!(
                    "could not find shell {}, recording an empty terminal",
                    program.to_string_lossy()
                );
            }
            return Ok(None);
        }
        Self::spawn(cmd, pty_size(layout))
            .map(Some)
            .with_context(|| format!("failed to start shell {:?}", settings.shell))
    }

    pub fn resize(&self, layout: Layout) -> Result<()> {
        self.master
            .resize(pty_size(layout))
            .context("failed to resize pseudo-terminal")
    }

    pub fn spawn(mut cmd: CommandBuilder, size: PtySize) -> Result<Self> {
        cmd.cwd(std::env::current_dir()?);
        let pair = native_pty_system()
            .openpty(size)
            .context("could not open pseudo-terminal")?;
        let stream = Stream::new(&*pair.master)?;
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        Ok(Self {
            master: pair.master,
            child,
            stream,
            eof: false,
        })
    }

    #[cfg(unix)]
    fn hangup_foreground(&self) {
        use nix::{
            sys::signal::{Signal, killpg},
            unistd::{Pid, getpgrp},
        };
        let Some(group) = self.master.process_group_leader() else {
            return;
        };
        if group <= 1
            || Some(group as u32) == self.child.process_id()
            || group == getpgrp().as_raw()
        {
            return;
        }
        // Let the shell reap its foreground job before hanging up the shell.
        for signal in [Signal::SIGHUP, Signal::SIGKILL] {
            if self.master.process_group_leader() != Some(group)
                || killpg(Pid::from_raw(group), signal).is_err()
            {
                return;
            }
            for _ in 0..10 {
                if self.master.process_group_leader() != Some(group) {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    pub fn read(&mut self, timeout: Duration) -> Result<Option<&[u8]>> {
        if self.eof {
            thread::sleep(timeout);
            return Ok(None);
        }
        match self
            .stream
            .read(timeout)
            .context("failed to read PTY output")?
        {
            Some([]) => {
                self.eof = true;
                Ok(None)
            }
            result => Ok(result),
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if !bytes.is_empty() && !self.eof {
            self.stream
                .write(bytes)
                .context("failed to send terminal input")?;
        }
        Ok(())
    }

    pub fn finish_input(&self) -> Result<()> {
        anyhow::ensure!(!self.stream.pending(), "terminal input was not consumed");
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            #[cfg(unix)]
            self.hangup_foreground();
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

fn pty_size(layout: Layout) -> PtySize {
    // VHS passes only rows and columns to the kernel. Pixel geometry is
    // reported separately through CSI 14 t and CSI 16 t by the emulator.
    PtySize {
        rows: layout.rows,
        cols: layout.cols,
        ..PtySize::default()
    }
}

fn shell(name: &str) -> Result<CommandBuilder> {
    let mut cmd = CommandBuilder::new(if name == "cmd" { "cmd.exe" } else { name });
    let prompt = r"\[\e[38;2;90;86;224m\]> \[\e[0m\]";
    match name {
        "bash" => {
            cmd.env("PS1", prompt);
            cmd.env("BASH_SILENCE_DEPRECATION_WARNING", "1");
            cmd.args(["--noprofile", "--norc", "--login", "+o", "history"]);
        }
        "zsh" => {
            cmd.env("PROMPT", "%F{#5B56E0}> %F{reset_color}");
            cmd.args(["--histnostore", "--no-rcs"]);
        }
        "fish" => cmd.args([
            "--login",
            "--no-config",
            "--private",
            "-C",
            "function fish_greeting; end",
            "-C",
            "function fish_prompt; set_color 5B56E0; echo -n '> '; set_color normal; end",
        ]),
        "osh" => {
            cmd.env("PS1", prompt);
            cmd.arg("--norc");
        }
        "nu" => cmd.args([
            "--no-config-file",
            "--no-history",
            "--execute",
            concat!(
                "$env.PROMPT_COMMAND = {'\x1b[;38;2;91;86;224m>\x1b[m '}; ",
                "$env.PROMPT_COMMAND_RIGHT = {''}",
            ),
        ]),
        "xonsh" => cmd.args([
            "--no-rc",
            "-D",
            "XONSH_HISTORY_BACKEND=dummy",
            "-D",
            "PROMPT=\x1b[;38;2;91;86;224m>\x1b[m ",
        ]),
        "cmd" | "cmd.exe" => cmd.args(["/k", "prompt=^> "]),
        "powershell" | "pwsh" => {
            if name == "pwsh" {
                cmd.arg("-Login");
            }
            cmd.args(["-NoLogo", "-NoProfile", "-NoExit", "-Command",
                "Set-PSReadLineOption -HistorySaveStyle SaveNothing; function prompt { Write-Host '>' -NoNewline -ForegroundColor Blue; return ' ' }"]);
        }
        "sh" | "ksh" | "dash" => {
            cmd.env("PS1", "> ");
            cmd.arg("-i");
        }
        _ => bail!("invalid shell {name:?}"),
    }
    Ok(cmd)
}

// Some container init processes do not reap orphaned shell jobs. This is
// deliberately limited to standalone CLI use, after all direct children exit.
#[cfg(target_os = "linux")]
pub struct Reaper(bool);

#[cfg(target_os = "linux")]
impl Reaper {
    pub fn new() -> Self {
        Self(nix::sys::prctl::set_child_subreaper(true).is_ok())
    }
}

#[cfg(target_os = "linux")]
impl Drop for Reaper {
    fn drop(&mut self) {
        use nix::sys::wait::{WaitPidFlag, WaitStatus, waitpid};
        if !self.0 {
            return;
        }
        let deadline = std::time::Instant::now() + Duration::from_millis(50);
        loop {
            match waitpid(None, Some(WaitPidFlag::WNOHANG)) {
                Ok(WaitStatus::StillAlive) if std::time::Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(2))
                }
                Ok(WaitStatus::StillAlive) | Err(_) => break,
                Ok(_) => {}
            }
        }
    }
}
