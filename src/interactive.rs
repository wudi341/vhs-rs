//! Interactive `vhs record` mode. Only the resulting tape goes to stdout.
use std::env;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, size};
use portable_pty::{CommandBuilder, PtySize};
use regex::Regex;

use crate::{check_cancelled, config::DEFAULT_SHELL, pty::Session};

struct RawMode;

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
    }
}

pub fn record(shell: Option<String>) -> Result<()> {
    ensure!(
        io::stdin().is_terminal(),
        "vhs record needs an interactive terminal on stdin"
    );
    let shell = shell
        .or_else(|| env::var("SHELL").ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_SHELL.into());
    let name = Path::new(&shell)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&shell);
    let mut cmd = CommandBuilder::new(&shell);
    cmd.env("VHS_RECORD", "true");
    let (cols, rows) = size().unwrap_or((80, 24));
    let mut dims = PtySize {
        cols: cols.max(2),
        rows: rows.max(1),
        ..PtySize::default()
    };
    let mut session = Session::spawn(cmd, dims).with_context(|| format!("cannot start {shell}"))?;
    enable_raw_mode()?;
    let raw = RawMode;
    let (tx, rx) = mpsc::sync_channel(32);
    thread::spawn(move || {
        let mut stdin = io::stdin().lock();
        let mut bytes = [0; 4096];
        loop {
            match stdin.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send((Instant::now(), bytes[..n].to_vec())).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });

    let mut input = Vec::new();
    let mut actions = Vec::new();
    let mut last = Instant::now();
    let mut resized = last;
    let mut stderr = io::stderr().lock();
    while !session.eof {
        check_cancelled()?;
        if resized.elapsed() >= Duration::from_millis(200) {
            resized = Instant::now();
            if let Ok((cols, rows)) = size()
                && cols >= 2
                && rows > 0
                && (cols, rows) != (dims.cols, dims.rows)
            {
                dims.cols = cols;
                dims.rows = rows;
                session.master.resize(dims)?;
            }
        }
        match rx.try_recv() {
            Ok((when, bytes)) => {
                let half_seconds = when.saturating_duration_since(last).as_millis() / 500;
                if half_seconds > 0 {
                    translate(&input, &mut actions);
                    input.clear();
                    let duration = if half_seconds == 1 {
                        "500ms".into()
                    } else {
                        format!("{}s", half_seconds as f64 / 2.)
                    };
                    actions.push(format!("Sleep {duration}"));
                }
                last = when;
                session.write(&bytes)?;
                input.extend(bytes);
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
            Err(mpsc::TryRecvError::Empty) => {}
        }
        if let Some(bytes) = session.read(Duration::from_millis(8))? {
            stderr.write_all(bytes)?;
            stderr.flush()?;
        }
    }
    drop(stderr);
    drop(raw);
    translate(&input, &mut actions);
    let mut out = io::stdout().lock();
    if name != DEFAULT_SHELL {
        writeln!(out, "Set Shell {name}")?;
    }
    out.write_all(finish(actions).as_bytes())?;
    Ok(())
}

const KEYS: &[(&str, &str)] = &[
    ("\x1b[A", "Up"),
    ("\x1b[B", "Down"),
    ("\x1b[C", "Right"),
    ("\x1b[D", "Left"),
    ("\x1bOA", "Up"),
    ("\x1bOB", "Down"),
    ("\x1bOC", "Right"),
    ("\x1bOD", "Left"),
    ("\x1b[Z", "Shift+Tab"),
    ("\x1b[H", "Home"),
    ("\x1b[F", "End"),
    ("\x1bOH", "Home"),
    ("\x1bOF", "End"),
    ("\x1b[1~", "Home"),
    ("\x1b[2~", "Insert"),
    ("\x1b[3~", "Delete"),
    ("\x1b[4~", "End"),
    ("\x1b[5~", "PageUp"),
    ("\x1b[6~", "PageDown"),
    ("\x1b[1;5A", "Ctrl+Up"),
    ("\x1b[1;5B", "Ctrl+Down"),
    ("\x1b[1;5C", "Ctrl+Right"),
    ("\x1b[1;5D", "Ctrl+Left"),
    ("\x1b[200~", ""),
    ("\x1b[201~", ""),
];

static REPORTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[\d+;\d+R|\]\d+;rgb:[0-9a-fA-F/]+(?:\x07|\x1b\\))").unwrap()
});

fn translate(bytes: &[u8], actions: &mut Vec<String>) {
    let source = String::from_utf8_lossy(bytes);
    let clean = REPORTS.replace_all(&source, "");
    let mut input = clean.as_ref();
    while !input.is_empty() {
        if let Some(&(sequence, command)) = KEYS.iter().find(|(seq, _)| input.starts_with(seq)) {
            if !command.is_empty() {
                actions.push(command.into());
            }
            input = &input[sequence.len()..];
            continue;
        }
        let n = input
            .find(|c: char| c.is_ascii_control())
            .unwrap_or(input.len());
        if n > 0 {
            quote_text(&input[..n], actions);
            input = &input[n..];
            continue;
        }
        let b = input.as_bytes()[0];
        input = &input[1..];
        let command = match b {
            0 => "Ctrl+Space".into(),
            8 | 127 => "Backspace".into(),
            9 => "Tab".into(),
            10 | 13 => "Enter".into(),
            27 => {
                if let Some(ch) = input
                    .chars()
                    .next()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '.')
                {
                    input = &input[1..];
                    match ch {
                        '0'..='9' => format!("Alt+\"{ch}\""),
                        // The upstream lexer reserves these as time units.
                        // A quoted Alt operand with that value is a no-op.
                        's' | 'm' => {
                            actions.push("Escape".into());
                            format!("Type \"{ch}\"")
                        }
                        _ => format!("Alt+{ch}"),
                    }
                } else {
                    "Escape".into()
                }
            }
            31 => "Ctrl+-".into(),
            _ => format!("Ctrl+{}", (b + b'@') as char),
        };
        actions.push(command);
    }
}

fn quote_text(mut text: &str, actions: &mut Vec<String>) {
    // All three delimiters can appear in the same paste. In that case
    // split the input into separate Type commands without inserting spaces.
    while !text.is_empty() {
        let (end, quote) = ['"', '\'', '`']
            .into_iter()
            .map(|q| (text.find(q).unwrap_or(text.len()), q))
            .max_by_key(|(n, q)| (*n, *q == '"', *q == '\''))
            .unwrap();
        actions.push(format!("Type {quote}{}{quote}", &text[..end]));
        text = &text[end..];
    }
}

fn finish(mut actions: Vec<String>) -> String {
    let end = actions.len();
    if end >= 2 && actions[end - 2] == "Type \"exit\"" && actions[end - 1] == "Enter" {
        actions.truncate(end - 2);
    } else if actions.last().is_some_and(|s| s == "Ctrl+D") {
        actions.pop();
    }
    let mut result = String::new();
    let mut i = 0;
    while i < actions.len() {
        let command = &actions[i];
        let mut count = 1;
        if crate::keys::Key::named(command).is_some() {
            while actions.get(i + count) == Some(command) {
                count += 1;
            }
        }
        result.push_str(command);
        // A bare Home after Type would be another string operand.
        if count > 1 || command == "Home" {
            result.push_str(&format!(" {count}"));
        }
        result.push('\n');
        i += count;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_home_is_a_key_even_after_text() {
        let mut actions = Vec::new();
        translate(b"back\x1b[Hxx", &mut actions);
        let tape = finish(actions);
        assert_eq!(tape, "Type \"back\"\nHome 1\nType \"xx\"\n");
        let commands = crate::tape::parse(Path::new("home.tape"), &tape).unwrap();
        assert_eq!(commands.len(), 3);
        assert!(matches!(
            commands[1].op,
            crate::tape::Op::Press(crate::keys::Key::Home, ..)
        ));
    }

    #[test]
    fn recorded_alt_operands_are_portable_tape_tokens() {
        let mut actions = Vec::new();
        translate(b"\x1b1\x1b.\x1bs\x1bm", &mut actions);
        let script = finish(actions);
        assert_eq!(
            script,
            "Alt+\"1\"\nAlt+.\nEscape\nType \"s\"\nEscape\nType \"m\"\n"
        );
        crate::tape::parse(std::path::Path::new("keys.tape"), &script).unwrap();
    }
    fn tape(input: &str) -> String {
        let mut actions = Vec::new();
        translate(input.as_bytes(), &mut actions);
        finish(actions)
    }

    #[test]
    fn records_keys_and_suppresses_terminal_reports() {
        let result = tape(
            "echo \"你好\"\r\x1b[1;23R\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[D\x1b[D\x1b[6~\x03\x03exit\r",
        );
        assert_eq!(
            result,
            "Type 'echo \"你好\"'\nEnter\nLeft 2\nPageDown\nCtrl+C\nCtrl+C\n"
        );
    }
    #[test]
    fn all_quotes_round_trip() {
        let s = "abc'\"`123`\"'hello";
        let output = tape(s);
        let cmds = crate::tape::parse(Path::new("record.tape"), &output).unwrap();
        let text: String = cmds
            .into_iter()
            .map(|c| match c.op {
                crate::tape::Op::Type(t, _) => t,
                _ => panic!(),
            })
            .collect();
        assert_eq!(text, s);
    }
}
