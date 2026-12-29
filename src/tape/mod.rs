//! Parsing never launches a shell. Locations survive Source expansion so that
//! runtime failures point back to the command that failed.
mod display;
mod lexer;
mod pattern;

pub use pattern::Pattern;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use lexer::Lexer;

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
    NoKey,
    Press(Key, Modifiers, Option<Duration>, u32),
    Scroll(i32, Option<Duration>, u32),
    Sleep(Duration),
    Wait {
        screen: bool,
        timeout: Option<Duration>,
        pattern: Option<Pattern>,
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
    WaitPattern(Pattern),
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
    Ok(commands)
}

// Go's filepath.Ext includes the leading dot of a file named e.g. ".gif".
pub fn output_extension(path: &Path) -> Option<&str> {
    if path.as_os_str().as_encoded_bytes().ends_with(b"/") {
        return None;
    }
    path.extension()
        .and_then(|s| s.to_str())
        .or_else(|| path.file_name()?.to_str()?.strip_prefix('.'))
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
    let (mut last, mut line, mut column) = (0, 1, 1);
    while lexer.next_command() {
        let start = lexer.pos;
        // A line can hold many commands. Count each Unicode scalar once,
        // including the parts a previous command consumed on later lines.
        for c in input[last..start].chars() {
            if c == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        last = start;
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
                        path.ends_with('/') || output_extension(Path::new(path)).is_some(),
                        "expected output file extension or folder with trailing slash"
                    );
                    Op::Output(path.into())
                }
            }
        }
        "Require" => Op::Require(l.string_token("program")?.into()),
        "Env" => {
            let key = l.string("environment variable")?;
            ensure!(
                !key.is_empty() && !key.contains(['=', '\0']),
                "invalid environment variable name"
            );
            let value = l.string_token("environment variable value")?;
            ensure!(!value.contains('\0'), "NUL in environment variable");
            Op::Env(key.into(), value.into())
        }
        "Type" | "Copy" => {
            let delay = if name == "Type" { speed(l)? } else { None };
            let mut parts = Vec::new();
            loop {
                // Newlines separate tokens just like spaces in VHS. A
                // comment or a command ends a string list.
                let mut next = *l;
                next.skip_whitespace();
                if matches!(next.peek(), None | Some('#')) {
                    break;
                }
                let quoted = matches!(next.peek(), Some('"' | '\'' | '`'));
                let word = next.string("string")?;
                // Home is a bare word in VHS v2.0.1. The local Home key
                // extension remains unambiguous with a count or delay.
                let home_key = word == "Home" && matches!(next.peek(), Some('@' | '0'..='9'));
                if !quoted && (!bare_string(word) || home_key) {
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
    let mut mods = Modifiers {
        ctrl: first == "Ctrl",
        alt: first == "Alt",
        shift: first == "Shift",
    };
    ensure!(l.eat('+'), "expected '+' and a key after {first}");
    if !mods.ctrl {
        let (arg, quoted) = l.key()?;
        ensure!(
            quoted || matches!(arg, "Enter" | "Tab" | "[" | "]") || bare_string(arg),
            "invalid {first} argument: {arg}"
        );
        return Ok(match arg {
            "Enter" => Op::Press(Key::Enter, mods, None, 1),
            "Tab" => Op::Press(Key::Tab, mods, None, 1),
            // Quoting a keyword makes it a valid operand, but the upstream
            // Alt/Shift handlers only send Enter and Tab for named keys.
            _ if reserved(arg) => Op::NoKey,
            _ => Op::ModifiedText(arg.to_owned(), mods),
        });
    }

    // Ctrl accepts a chain of modifiers followed by one or more keys.
    // The last key in the chain is the one sent to the terminal.
    let mut key = None;
    loop {
        let (arg, quoted) = l.key()?;
        if matches!(arg, "Alt" | "Shift") {
            ensure!(key.is_none(), "modifiers must precede the key");
            mods.alt |= arg == "Alt";
            mods.shift |= arg == "Shift";
        } else if !quoted
            && matches!(
                arg,
                "Enter" | "Space" | "Backspace" | "Left" | "Right" | "Up" | "Down"
            )
        {
            key = Key::named(arg);
        } else {
            ensure!(
                arg.len() == 1
                    && (quoted
                        || bare_string(arg)
                        || matches!(arg, "-" | "@" | "[" | "]" | "^" | "\\")),
                "invalid Ctrl argument: {arg}"
            );
            if !arg.trim().is_empty() {
                key = Some(Key::Char(arg.as_bytes()[0] as char));
            }
        }
        if !l.eat('+') {
            break;
        }
    }
    Ok(key.map_or(Op::NoKey, |key| Op::Press(key, mods, None, 1)))
}

// Only bare identifiers have string token type without delimiters.
// For example, 2 is a number, and lowercase s and m are time units.
pub fn bare_string(value: &str) -> bool {
    let mut bytes = value.bytes();
    (matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z'))
        || (value.starts_with('.') && !value.as_bytes().get(1).is_some_and(u8::is_ascii_digit)))
        && bytes.all(|b| b.is_ascii_alphanumeric() || b".-_/%".contains(&b))
        && !reserved(value)
}

fn reserved(value: &str) -> bool {
    (value != "Home" && is_command(value))
        || matches!(
            value,
            "s" | "m"
                | "ms"
                | "em"
                | "px"
                | "true"
                | "false"
                | "Shell"
                | "FontFamily"
                | "FontSize"
                | "Width"
                | "Height"
                | "Rows"
                | "Columns"
                | "LetterSpacing"
                | "LineHeight"
                | "PlaybackSpeed"
                | "Framerate"
                | "LoopOffset"
                | "Padding"
                | "Margin"
                | "MarginFill"
                | "WindowBar"
                | "WindowBarSize"
                | "BorderRadius"
                | "CursorBlink"
                | "TypingSpeed"
                | "WaitTimeout"
                | "WaitPattern"
                | "Theme"
        )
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
    parse_duration(l.number()?, l.time_unit(true)?)
}

fn parse_duration(raw: &str, unit: f64) -> Result<Duration> {
    let seconds = raw.parse::<f64>().context("invalid duration")? * unit;
    ensure!(seconds <= i64::MAX as f64 / 1e9, "duration too large");
    Duration::try_from_secs_f64(seconds).context("invalid duration")
}

fn speed(l: &mut Lexer<'_>) -> Result<Option<Duration>> {
    l.eat('@').then(|| duration(l)).transpose()
}

fn pattern(l: &mut Lexer<'_>) -> Result<Pattern> {
    Pattern::new(l.pattern()?).context("invalid regular expression")
}

fn setting(l: &mut Lexer<'_>) -> Result<Setting> {
    use Setting::*;
    let name = l.word();
    let integer = |l: &mut Lexer<'_>, min: u32, max: u32| -> Result<u32> {
        let n: u32 = l
            .setting_number()?
            .parse()
            .with_context(|| format!("{name} expects an integer"))?;
        ensure!(
            (min..=max).contains(&n),
            "{name} must be between {min} and {max}"
        );
        Ok(n)
    };
    let real = |l: &mut Lexer<'_>| -> Result<f64> {
        let value = l.setting_number()?;
        let value = if name == "LoopOffset" {
            value.strip_suffix('%').unwrap_or(value)
        } else {
            value
        };
        let n: f64 = value.parse().context("invalid number")?;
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
        "LineHeight" => {
            let n = real(l)?;
            ensure!(n >= 0.0, "LineHeight must be nonnegative");
            LineHeight(n)
        }
        "PlaybackSpeed" => {
            let n = real(l)?;
            ensure!(n > 0.0, "{name} must be positive");
            PlaybackSpeed(n)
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
        // VHS parses this setting separately from Sleep, Wait and @time.
        // A truncated "40ms" must not turn into a 40-minute delay per key.
        "TypingSpeed" => TypingSpeed(parse_duration(l.setting_number()?, l.time_unit(false)?)?),
        "WaitTimeout" => WaitTimeout(duration(l)?),
        "WaitPattern" => WaitPattern(pattern(l)?),
        "Theme" => Theme(l.theme()?.into()),
        _ => bail!("unknown setting: {name}"),
    })
}

#[cfg(test)]
mod tests;
