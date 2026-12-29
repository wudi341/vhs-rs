//! CLI diagnostics use the host terminal, independently of the recorded theme.
use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::sync::LazyLock;

use crate::tape::{Command, Op};

#[derive(Clone, Copy, PartialEq)]
enum Palette {
    Plain,
    Ansi,
    Dark,
    Light,
}

static PALETTE: LazyLock<Palette> = LazyLock::new(Palette::detect);

impl Palette {
    fn detect() -> Self {
        let var = |key| std::env::var(key).unwrap_or_default();
        let force = !matches!(var("CLICOLOR_FORCE").as_str(), "" | "0");
        if !var("NO_COLOR").is_empty() || (!force && var("CLICOLOR") == "0") {
            return Self::Plain;
        }
        // VHS uses stdout's profile for both commands and status messages.
        let term = var("TERM");
        let color = var("COLORTERM").to_ascii_lowercase();
        if io::stdout().is_terminal() && term != "dumb" {
            if term.contains("256color")
                || matches!(term.as_str(), "xterm-kitty" | "wezterm" | "xterm-ghostty")
                || matches!(color.as_str(), "truecolor" | "24bit" | "true" | "yes")
            {
                let light = background_is_light().unwrap_or_else(|| {
                    matches!(var("COLORFGBG").rsplit(';').next(), Some("7" | "15"))
                });
                return if light { Self::Light } else { Self::Dark };
            }
            if !term.is_empty() || cfg!(windows) {
                return Self::Ansi;
            }
        }
        if force { Self::Ansi } else { Self::Plain }
    }

    fn faint(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Ansi => "90",
            Self::Dark => "38;5;238",
            Self::Light => "38;5;242",
        }
    }
}

pub fn status(message: fmt::Arguments<'_>) {
    if *PALETTE == Palette::Plain {
        let _ = writeln!(io::stderr(), "{message}");
    } else {
        let _ = writeln!(io::stderr(), "\x1b[90m{message}\x1b[0m");
    }
}

pub fn hint() {
    const HINT: &str = "Host your GIF on vhs.charm.sh: vhs publish <file>.gif";
    let _ = writeln!(io::stderr(), "{}", paint(PALETTE.faint(), HINT));
}

fn paint(code: &str, text: &str) -> String {
    if code.is_empty() {
        return text.to_owned();
    }
    format!("\x1b[{code}m{text}\x1b[0m")
}

pub fn command(cmd: &Command, hidden: bool) -> io::Result<()> {
    // Avoid building the whole line when the log goes to a pipe.
    let special = (hidden && matches!(cmd.op, Op::Env(..))) || cmd.text.contains('\t');
    if *PALETTE == Palette::Plain && !special {
        writeln!(io::stdout(), "{cmd}")
    } else {
        writeln!(io::stdout(), "{}", highlight(cmd, hidden, *PALETTE))
    }
}

fn highlight(cmd: &Command, hidden: bool, palette: Palette) -> String {
    let mut line = match &cmd.op {
        Op::Env(key, value) if hidden => format!("Env {key} {value}"),
        _ => cmd.to_string(),
    };
    // Lip Gloss expands tabs in diagnostics, never in the actual keystrokes.
    if line.contains('\t') {
        line = line.replace('\t', "    ");
    }
    if palette == Palette::Plain {
        return line;
    }
    if hidden || matches!(cmd.op, Op::Visible(_)) {
        return paint(palette.faint(), &line);
    }
    // Display already resolves literal time units, implicit counts, key
    // combinations and quoted arguments. Style only the fields present.
    let (name, tail) = line.split_once(' ').unwrap_or((&line, ""));
    let mut output = paint("94", name);
    output.push(' ');
    let mut args = tail;
    let option = match cmd.op {
        Op::Env(..) => Some(('=', "")),
        Op::Set(_) | Op::Output(_) => Some((' ', "")),
        Op::Type(_, Some(_))
        | Op::Press(_, _, Some(_), _)
        | Op::Scroll(_, Some(_), _)
        | Op::Wait {
            timeout: Some(_), ..
        } => Some((' ', "93")),
        _ => None,
    };
    if let Some((sep, code)) = option
        && let Some((opt, rest)) = tail.split_once(sep)
    {
        output.push_str(&paint(code, opt));
        output.push(sep);
        args = rest;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let time = args.strip_suffix("ms").or_else(|| args.strip_suffix('s'));
    let style = match cmd.op {
        Op::Set(_) if digits(args) => "33",
        Op::Set(_) if time.is_some_and(digits) => "93",
        Op::Set(_) | Op::Output(_) | Op::Type(..) | Op::Env(..) => "92",
        Op::Sleep(_) => "93",
        _ if name == "Ctrl" => "94",
        _ => "33",
    };
    output.push_str(&paint(style, args));
    output
}

#[cfg(not(unix))]
fn background_is_light() -> Option<bool> {
    None
}

/// OSC 11 followed by a cursor report, as used by VHS. Only query the
/// foreground terminal when both descriptors refer to it. Never read a
/// redirected Tape or wait indefinitely for a terminal that cannot reply.
#[cfg(unix)]
fn background_is_light() -> Option<bool> {
    use nix::errno::Errno;
    use nix::poll::{PollFd, PollFlags, PollTimeout, poll};
    use nix::sys::termios::{self, SetArg, Termios, tcgetattr, tcsetattr};
    use nix::unistd::{getpgrp, read, tcgetpgrp, ttyname};
    use std::os::fd::AsFd;
    use std::time::{Duration, Instant};

    let stdin = io::stdin();
    if !stdin.is_terminal()
        || tcgetpgrp(&stdin).ok()? != getpgrp()
        || ttyname(&stdin).ok()? != ttyname(io::stdout()).ok()?
    {
        return None;
    }
    struct Restore(Termios);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = tcsetattr(io::stdin(), SetArg::TCSANOW, &self.0);
        }
    }
    let original = tcgetattr(&stdin).ok()?;
    let mut raw = original.clone();
    termios::cfmakeraw(&mut raw);
    tcsetattr(&stdin, SetArg::TCSANOW, &raw).ok()?;
    let _restore = Restore(original);
    let mut fds = [PollFd::new(stdin.as_fd(), PollFlags::POLLIN)];
    if poll(&mut fds, 0u8).ok()? != 0 {
        return None;
    }
    let mut out = io::stdout().lock();
    out.write_all(b"\x1b]11;?\x1b\\\x1b[6n").ok()?;
    out.flush().ok()?;
    // Match the reference's five-second OSC timeout. A busy outer VHS can
    // deliver the color and cursor reports separately. Restoring canonical
    // mode too early would echo the remaining bytes at the shell prompt.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut reply = [0; 96];
    let mut used = 0;
    while used < reply.len() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout = PollTimeout::try_from(remaining).ok()?;
        match poll(&mut fds, timeout) {
            Err(Errno::EINTR) => continue,
            Err(_) | Ok(0) => break,
            Ok(_) => {}
        }
        // Stop at the cursor report, leaving any later keystrokes queued.
        match read(&stdin, &mut reply[used..=used]) {
            Err(Errno::EINTR) => continue,
            Err(_) | Ok(0) => break,
            Ok(_) => used += 1,
        }
        if reply[0] != b'\x1b' || reply[used - 1] == b'R' {
            break;
        }
    }
    light_rgb(&reply[..used])
}

#[cfg(unix)]
fn light_rgb(reply: &[u8]) -> Option<bool> {
    let value = std::str::from_utf8(reply)
        .ok()?
        .strip_prefix("\x1b]11;rgb:")?;
    let (rgb, _) = value.split_once(['\x07', '\x1b'])?;
    let mut channels = rgb.split('/');
    let mut next = || {
        let value = channels.next()?;
        if !(1..=4).contains(&value.len()) || !value.bytes().all(|v| v.is_ascii_hexdigit()) {
            return None;
        }
        let n = u32::from_str_radix(value, 16).ok()?;
        Some(n * 255 / ((1 << (4 * value.len())) - 1))
    };
    let [r, g, b] = [next()?, next()?, next()?];
    channels
        .next()
        .is_none()
        .then_some(r.min(g).min(b) + r.max(g).max(b) >= 255)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn syntax_colors_preserve_arguments_and_hidden_commands() {
        let commands = crate::tape::parse(
            Path::new("session.tape"),
            "Output demo.gif Set Width 620 Set TypingSpeed 20ms Env K value \
             Type@5ms \"one\ttwo\" Wait+Line@2s /ready$/ Ctrl+C Hide",
        )
        .unwrap();
        let show = |i: usize| highlight(&commands[i], false, Palette::Dark);
        assert_eq!(
            show(0),
            "\x1b[94mOutput\x1b[0m .gif \x1b[92mdemo.gif\x1b[0m"
        );
        assert_eq!(show(1), "\x1b[94mSet\x1b[0m Width \x1b[33m620\x1b[0m");
        assert_eq!(
            show(2),
            "\x1b[94mSet\x1b[0m TypingSpeed \x1b[93m20ms\x1b[0m"
        );
        assert_eq!(show(3), "\x1b[94mEnv\x1b[0m K=\x1b[92mvalue\x1b[0m");
        assert_eq!(
            show(4),
            "\x1b[94mType\x1b[0m \x1b[93m5ms\x1b[0m \x1b[92mone    two\x1b[0m"
        );
        assert!(matches!(&commands[4].op, Op::Type(s, _) if s == "one\ttwo"));
        assert_eq!(
            show(5),
            "\x1b[94mWait\x1b[0m \x1b[93m2s\x1b[0m \x1b[33mLine ready$\x1b[0m"
        );
        assert_eq!(show(6), "\x1b[94mCtrl\x1b[0m \x1b[94mC\x1b[0m");
        assert_eq!(show(7), "\x1b[38;5;238mHide \x1b[0m");
        assert_eq!(highlight(&commands[3], true, Palette::Plain), "Env K value");
        assert_eq!(
            highlight(&commands[6], true, Palette::Light),
            "\x1b[38;5;242mCtrl C\x1b[0m"
        );
    }

    #[cfg(unix)]
    #[test]
    fn background_reply_uses_both_osc_terminators() {
        assert_eq!(
            light_rgb(b"\x1b]11;rgb:1717/1717/1717\x07\x1b[2;1R"),
            Some(false)
        );
        assert_eq!(
            light_rgb(b"\x1b]11;rgb:ff/ff/ff\x1b\\\x1b[1;1R"),
            Some(true)
        );
        assert_eq!(light_rgb(b"\x1b]11;rgb:ffff/bad"), None);
        assert_eq!(light_rgb(b"\x1b[1;1R"), None);
    }
}
