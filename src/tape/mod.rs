//! Parsing never launches a shell. Locations survive Source expansion so that
//! runtime failures point back to the command that failed.
mod display;
mod lexer;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use lexer::Lexer;
use regex::Regex;

use crate::keys::{Key, Modifiers};

#[derive(Debug)]
pub struct Command {
    pub at: Location,
    pub text: String,
    pub op: Op,
}

#[derive(Clone, Debug)]
pub struct Location {
    file: Arc<Path>,
    line: usize,
    column: usize,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file.display(), self.line, self.column)
    }
}

#[derive(Debug)]
pub enum Op {
    Output(PathBuf),
    Source(PathBuf),
    Require(String),
    Set(Setting),
    Env(String, String),
    Type(String, Option<Duration>),
    ModifiedText(String, Modifiers),
    Press(Key, Modifiers, Option<Duration>, u32),
    Scroll(i32, Option<Duration>, u32),
    Sleep(Duration),
    Wait {
        screen: bool,
        timeout: Option<Duration>,
        pattern: Option<Regex>,
    },
    Visible(bool),
    Screenshot(PathBuf),
    Copy(String),
    Paste,
}

#[derive(Debug)]
pub enum Setting {
    Shell(String),
    FontFamily(String),
    FontSize(u32),
    LetterSpacing(f64),
    LineHeight(f64),
    Width(u32),
    Height(u32),
    Rows(u32),
    Columns(u32),
    Padding(u32),
    Margin(u32),
    MarginFill(String),
    WindowBar(Bar),
    WindowBarSize(u32),
    BorderRadius(u32),
    Theme(String),
    CursorBlink(bool),
    Framerate(u32),
    PlaybackSpeed(f64),
    LoopOffset(f64),
    TypingSpeed(Duration),
    WaitTimeout(Duration),
    WaitPattern(Regex),
}

#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bar {
    #[default]
    None,
    Colorful,
    ColorfulRight,
    Rings,
    RingsRight,
}

pub fn parse(file: &Path, input: &str) -> Result<Vec<Command>> {
    let mut commands = Vec::new();
    let mut errors = Vec::new();
    parse_into(file, input, false, &mut commands, &mut errors);
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    ensure!(
        !commands.is_empty(),
        "{}: no input provided",
        file.display()
    );
    Ok(commands)
}

fn parse_into(
    file: &Path,
    input: &str,
    included: bool,
    commands: &mut Vec<Command>,
    errors: &mut Vec<String>,
) {
    let file: Arc<Path> = file.into();
    let input = input.trim_start_matches('\u{feff}');
    let mut lexer = Lexer::new(input);
    let (mut last, mut line) = (0, 1);
    while lexer.next_command() {
        let start = lexer.pos;
        line += input[last..start].bytes().filter(|c| *c == b'\n').count();
        last = start;
        let column = input[..start]
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .chars()
            .count()
            + 1;
        let at = Location {
            file: file.clone(),
            line,
            column,
        };
        match command(&mut lexer) {
            Ok(Op::Source(path)) => {
                if included {
                    errors.push(format!("{at}: nested Source detected"));
                    continue;
                }
                // VHS resolves paths from the invocation directory. Also accept
                // a sibling of the including tape when invoked from elsewhere.
                let sibling = file.parent().unwrap_or(Path::new("")).join(&path);
                let path = if !path.exists() && sibling.is_file() {
                    sibling
                } else {
                    path
                };
                match fs::read_to_string(&path) {
                    Ok(data) if data.is_empty() => {
                        errors.push(format!("{at}: source {} is empty", path.display()))
                    }
                    Ok(data) => parse_into(&path, &data, true, commands, errors),
                    Err(e) => errors.push(format!("{at}: cannot read {}: {e}", path.display())),
                }
            }
            Ok(Op::Output(_)) if included => {}
            Ok(op) => commands.push(Command {
                at,
                text: input[start..lexer.pos].trim_end().to_owned(),
                op,
            }),
            Err(err) => {
                let fragment = input[start..].lines().next().unwrap_or("");
                errors.push(format!("{at}: {err:#}\n  {fragment}"));
                lexer.skip_line();
            }
        }
    }
}

fn is_command(name: &str) -> bool {
    matches!(
        name,
        "Set"
            | "Output"
            | "Source"
            | "Require"
            | "Env"
            | "Type"
            | "Sleep"
            | "Wait"
            | "Hide"
            | "Show"
            | "Screenshot"
            | "Copy"
            | "Paste"
            | "Ctrl"
            | "Alt"
            | "Shift"
            | "ScrollUp"
            | "ScrollDown"
    ) || Key::named(name).is_some()
}

fn command(l: &mut Lexer<'_>) -> Result<Op> {
    let name = l.word();
    Ok(match name {
        "Set" => Op::Set(setting(l)?),
        "Output" | "Source" | "Screenshot" => {
            let path = l.string("file path")?;
            ensure!(
                !path.is_empty() && !is_command(path),
                "expected file path after {name}"
            );
            match name {
                "Source" => {
                    ensure!(
                        path.ends_with(".tape"),
                        "expected file with .tape extension"
                    );
                    Op::Source(path.into())
                }
                "Screenshot" => {
                    ensure!(path.ends_with(".png"), "expected file with .png extension");
                    Op::Screenshot(path.into())
                }
                _ => {
                    ensure!(
                        path.ends_with('/') || Path::new(path).extension().is_some(),
                        "expected output file extension or folder with trailing slash"
                    );
                    Op::Output(path.into())
                }
            }
        }
        "Require" => Op::Require(l.string("program")?.into()),
        "Env" => {
            let key = l.string("environment variable")?;
            ensure!(
                !key.is_empty() && !key.contains(['=', '\0']),
                "invalid environment variable name"
            );
            let value = l.string("value")?;
            ensure!(!value.contains('\0'), "NUL in environment variable");
            Op::Env(key.into(), value.into())
        }
        "Type" | "Copy" => {
            let delay = if name == "Type" { speed(l)? } else { None };
            let mut parts = Vec::new();
            while !matches!(l.peek(), None | Some('\r' | '\n' | '#')) {
                let quoted = matches!(l.peek(), Some('"' | '\'' | '`'));
                let mut next = *l;
                let word = next.string("string")?;
                if !quoted && is_command(word) {
                    break;
                }
                parts.push(word);
                *l = next;
            }
            ensure!(!parts.is_empty(), "{name} expects a string");
            let text = parts.join(" ");
            if name == "Type" {
                Op::Type(text, delay)
            } else {
                Op::Copy(text)
            }
        }
        "Paste" => Op::Paste,
        "Sleep" => Op::Sleep(duration(l)?),
        "Hide" | "Show" => Op::Visible(name == "Show"),
        "Wait" => {
            let screen = if l.eat('+') {
                match l.word() {
                    "Line" => false,
                    "Screen" => true,
                    _ => bail!("Wait+ expects Line or Screen"),
                }
            } else {
                false
            };
            let timeout = speed(l)?;
            ensure!(
                timeout != Some(Duration::ZERO),
                "Wait expects a positive timeout"
            );
            let pattern = (l.peek() == Some('/')).then(|| pattern(l)).transpose()?;
            Op::Wait {
                screen,
                timeout,
                pattern,
            }
        }
        "Ctrl" | "Alt" | "Shift" => modified(l, name)?,
        "ScrollUp" | "ScrollDown" => Op::Scroll(
            if name == "ScrollUp" { 1 } else { -1 },
            speed(l)?,
            count(l)?,
        ),
        _ => {
            let key = Key::named(name).with_context(|| format!("invalid command: {name}"))?;
            Op::Press(key, Modifiers::default(), speed(l)?, count(l)?)
        }
    })
}

fn modified(l: &mut Lexer<'_>, first: &str) -> Result<Op> {
    let mut mods = Modifiers::default();
    let mut token = first;
    loop {
        match token {
            "Ctrl" if !mods.ctrl => mods.ctrl = true,
            "Alt" if !mods.alt => mods.alt = true,
            "Shift" if !mods.shift => mods.shift = true,
            "Ctrl" | "Alt" | "Shift" => bail!("duplicate modifier {token}"),
            _ => break,
        }
        ensure!(l.eat('+'), "expected '+' and a key after {token}");
        token = if l.eat('@') { "@" } else { l.string("key")? };
    }
    ensure!(l.peek() != Some('+'), "modifiers must precede the key");
    let key = match Key::named(token) {
        Some(key) => key,
        // Alt and Shift apply to every character in a single operand.
        // Keep the action intact for transcripts, e.g. Shift+"hello!".
        None if !mods.ctrl && token.chars().count() != 1 => {
            return Ok(Op::ModifiedText(token.to_owned(), mods));
        }
        None => {
            ensure!(token.chars().count() == 1, "invalid key: {token}");
            Key::typed(token.chars().next().unwrap())
        }
    };
    Ok(Op::Press(key, mods, speed(l)?, count(l)?))
}

fn count(l: &mut Lexer<'_>) -> Result<u32> {
    if l.peek().is_some_and(|c| c.is_ascii_digit()) {
        l.number()?
            .parse()
            .context("expected an integer repeat count")
    } else {
        Ok(1)
    }
}

fn duration(l: &mut Lexer<'_>) -> Result<Duration> {
    let value = l.number()?.parse::<f64>().context("invalid duration")?;
    let seconds = value * l.time_unit()?;
    ensure!(seconds <= i64::MAX as f64 / 1e9, "duration too large");
    Duration::try_from_secs_f64(seconds).context("invalid duration")
}

fn speed(l: &mut Lexer<'_>) -> Result<Option<Duration>> {
    l.eat('@').then(|| duration(l)).transpose()
}

fn pattern(l: &mut Lexer<'_>) -> Result<Regex> {
    let raw = l.pattern()?;
    // Go permits escaping the Tape delimiter. Regex itself requires no
    // escaping for '/'.
    Regex::new(&raw.replace(r"\/", "/")).context("invalid regular expression")
}

fn setting(l: &mut Lexer<'_>) -> Result<Setting> {
    use Setting::*;
    let name = l.word();
    let integer = |l: &mut Lexer<'_>, min: u32, max: u32| -> Result<u32> {
        let n: u32 = l
            .number()?
            .parse()
            .with_context(|| format!("{name} expects an integer"))?;
        ensure!(
            (min..=max).contains(&n),
            "{name} must be between {min} and {max}"
        );
        Ok(n)
    };
    let real = |l: &mut Lexer<'_>| -> Result<f64> {
        let n: f64 = l.number()?.parse().context("invalid number")?;
        ensure!(n.is_finite(), "{name} must be finite");
        Ok(n)
    };
    Ok(match name {
        "Shell" => Shell(l.string("shell")?.into()),
        "FontFamily" => FontFamily(l.string("font family")?.into()),
        "FontSize" => FontSize(integer(l, 1, 1024)?),
        "Width" => Width(integer(l, 1, 65535)?),
        "Height" => Height(integer(l, 1, 65535)?),
        "Rows" => Rows(integer(l, 1, 65535)?),
        "Columns" => Columns(integer(l, 2, 65535)?),
        "LetterSpacing" => {
            let sign = if l.eat('-') { -1.0 } else { 1.0 };
            LetterSpacing(sign * real(l)?)
        }
        "LineHeight" | "PlaybackSpeed" => {
            let n = real(l)?;
            ensure!(n > 0.0, "{name} must be positive");
            if name == "LineHeight" {
                LineHeight(n)
            } else {
                PlaybackSpeed(n)
            }
        }
        "Framerate" => Framerate(integer(l, 1, 1000)?),
        "LoopOffset" => {
            let n = real(l)?;
            l.eat('%');
            LoopOffset(n)
        }
        "Padding" => Padding(integer(l, 0, 65535)?),
        "Margin" => Margin(integer(l, 0, 65535)?),
        "MarginFill" => {
            let fill = l.string("margin color or image")?;
            if let Some(hex) = fill.strip_prefix('#') {
                ensure!(
                    hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid margin color {fill:?}"
                );
            }
            MarginFill(fill.into())
        }
        "WindowBarSize" => WindowBarSize(integer(l, 0, 65535)?),
        "WindowBar" => WindowBar(match l.string("window bar style")? {
            "" => Bar::None,
            "Colorful" => Bar::Colorful,
            "ColorfulRight" => Bar::ColorfulRight,
            "Rings" => Bar::Rings,
            "RingsRight" => Bar::RingsRight,
            s => bail!("{s} is not a valid bar style"),
        }),
        "BorderRadius" => BorderRadius(integer(l, 0, 65535)?),
        "CursorBlink" => CursorBlink(l.word().parse().context("expected boolean value")?),
        "TypingSpeed" => TypingSpeed(duration(l)?),
        "WaitTimeout" => {
            let timeout = duration(l)?;
            ensure!(!timeout.is_zero(), "WaitTimeout must be positive");
            WaitTimeout(timeout)
        }
        "WaitPattern" => WaitPattern(pattern(l)?),
        "Theme" => Theme(l.theme()?.into()),
        _ => bail!("unknown setting: {name}"),
    })
}

#[cfg(test)]
mod tests;
