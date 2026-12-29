use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::{config::Settings, layout::Layout};

pub struct Session {
    pub master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    writer: Box<dyn Write + Send>,
    output: Receiver<io::Result<Vec<u8>>>,
    pub eof: bool,
}

impl Session {
    pub fn launch(settings: &Settings, layout: Layout) -> Result<Self> {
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
        let size = PtySize {
            rows: layout.rows,
            cols: layout.cols,
            pixel_width: (layout.cell.w as u16).saturating_mul(layout.cols),
            pixel_height: (layout.cell.h as u16).saturating_mul(layout.rows),
        };
        Self::spawn(cmd, size)
            .with_context(|| format!("failed to start shell {:?}", settings.shell))
    }

    pub fn spawn(mut cmd: CommandBuilder, size: PtySize) -> Result<Self> {
        cmd.cwd(std::env::current_dir()?);
        let pair = native_pty_system()
            .openpty(size)
            .context("could not open pseudo-terminal")?;
        let mut reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave);
        // Backpressure keeps a fast producer from exhausting memory. Only the
        // recorder interacts with the emulator, including its automatic replies.
        let (tx, output) = mpsc::sync_channel(32);
        thread::spawn(move || {
            let mut buffer = [0; 32768];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(Ok(buffer[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        break;
                    }
                }
            }
        });
        Ok(Self {
            master: pair.master,
            child,
            writer,
            output,
            eof: false,
        })
    }

    pub fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        if self.eof {
            thread::sleep(timeout);
            return Ok(None);
        }
        match self.output.recv_timeout(timeout) {
            Ok(result) => result.map(Some).context("failed to read PTY output"),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                self.eof = true;
                Ok(None)
            }
        }
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if !bytes.is_empty() && !self.eof {
            self.writer
                .write_all(bytes)
                .context("failed to send terminal input")?;
            self.writer.flush()?;
        }
        Ok(())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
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
        "fish" => cmd.args(["--login","--no-config","--private",
            "-C","function fish_greeting; end",
            "-C","function fish_prompt; set_color 5B56E0; echo -n '> '; set_color normal; end"]),
        "osh" => { cmd.env("PS1", prompt); cmd.arg("--norc"); }
        "nu" => cmd.args(["--execute", "$env.PROMPT_COMMAND = {'\x1b[;38;2;91;86;224m>\x1b[m '}; $env.PROMPT_COMMAND_RIGHT = {''}"]),
        "xonsh" => cmd.args(["--no-rc", "-D", "PROMPT=\x1b[;38;2;91;86;224m>\x1b[m "]),
        "cmd" | "cmd.exe" => cmd.args(["/k","prompt=^> "]),
        "powershell" | "pwsh" => {
            if name == "pwsh" { cmd.arg("-Login"); }
            cmd.args(["-NoLogo", "-NoProfile", "-NoExit", "-Command",
                "Set-PSReadLineOption -HistorySaveStyle SaveNothing; function prompt { Write-Host '>' -NoNewline -ForegroundColor Blue; return ' ' }"]);
        }
        "sh" | "ksh" | "dash" => { cmd.env("PS1", "> "); cmd.arg("-i"); }
        _ => bail!("invalid shell {name:?}"),
    }
    Ok(cmd)
}
