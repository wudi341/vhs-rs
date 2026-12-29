//! VHS prints parsed arguments, including implicit counts and time units.
use std::fmt;

use super::{Command, Op, Setting, lexer::Lexer};

fn time(raw: &str) -> String {
    let mut input = Lexer::new(raw);
    let value = input.setting_number().unwrap_or_default();
    let unit = match input.word() {
        "ms" => "ms",
        "m" => "m",
        _ => "s",
    };
    format!("{value}{unit}")
}

fn key_arguments(f: &mut fmt::Formatter<'_>, tail: &str) -> fmt::Result {
    let mut lexer = Lexer::new(tail);
    lexer.eat('+');
    loop {
        let (key, _) = lexer.key().map_err(|_| fmt::Error)?;
        f.write_str(key)?;
        if !lexer.eat('+') {
            return Ok(());
        }
        f.write_str(" ")?;
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = self.text.splitn(2, |c: char| {
            c.is_whitespace() || matches!(c, '+' | '@' | '`' | '"' | '\'')
        });
        let name = parts.next().unwrap_or_default();
        let tail = parts.next().unwrap_or_default().trim_start();
        let delay = |enabled| {
            if enabled {
                let raw = self.text.split_once('@').map_or("", |(_, rest)| rest);
                format!("{} ", time(raw))
            } else {
                String::new()
            }
        };
        write!(f, "{name} ")?;
        match &self.op {
            Op::Set(value) => {
                let (key, raw) = tail.split_once(char::is_whitespace).unwrap_or((tail, ""));
                write!(f, "{key} ")?;
                let raw = raw.trim();
                match value {
                    Setting::TypingSpeed(_) | Setting::WaitTimeout(_) => f.write_str(&time(raw)),
                    Setting::WaitPattern(p) => f.write_str(p.as_str()),
                    Setting::LoopOffset(_) => {
                        let value = raw
                            .trim_end_matches('%')
                            .trim_end()
                            .trim_matches(['"', '\'', '`']);
                        write!(f, "{value}%")
                    }
                    Setting::Shell(s)
                    | Setting::FontFamily(s)
                    | Setting::Theme(s)
                    | Setting::MarginFill(s) => f.write_str(s),
                    _ => f.write_str(raw.trim_matches(['"', '\'', '`'])),
                }
            }
            Op::Output(path) => write!(
                f,
                ".{} {}",
                super::output_extension(path).unwrap_or("png"),
                path.display()
            ),
            Op::Require(program) => f.write_str(program),
            Op::Source(path) | Op::Screenshot(path) => path.display().fmt(f),
            Op::Env(k, v) => write!(f, "{k}={v}"),
            Op::Type(text, d) => write!(f, "{}{text}", delay(d.is_some())),
            Op::ModifiedText(text, _) => f.write_str(text),
            Op::Copy(text) => f.write_str(text),
            Op::NoKey => key_arguments(f, tail),
            Op::Press(_, m, ..) if m.ctrl || m.shift || m.alt => key_arguments(f, tail),
            Op::Press(_, _, d, n) | Op::Scroll(_, d, n) => write!(f, "{}{n}", delay(d.is_some())),
            Op::Wait {
                screen,
                timeout,
                pattern,
            } => {
                write!(
                    f,
                    "{}{}",
                    delay(timeout.is_some()),
                    if *screen { "Screen" } else { "Line" }
                )?;
                if let Some(p) = pattern {
                    write!(f, " {p}")?;
                }
                Ok(())
            }
            Op::Sleep(_) => f.write_str(&time(tail)),
            Op::Visible(_) | Op::Paste => Ok(()),
        }
    }
}
