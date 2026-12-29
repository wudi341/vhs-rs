use std::io::{self, Seek, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use arboard::Clipboard;
use regex::Regex;

use crate::config::Plan;
use crate::keys::{Key, Modifiers};
use crate::layout::Layout;
use crate::output::file::Staged;
use crate::pty::Session;
use crate::tape::{Op, Setting};
use crate::terminal::{Snapshot, Terminal};
use crate::timeline::Timeline;

const POLL: Duration = Duration::from_millis(25);
const READY_QUIET: Duration = Duration::from_millis(100);

pub fn record(plan: &Plan, layout: Layout, quiet: bool) -> Result<Timeline> {
    let s = &plan.settings;
    // A NamedTempFile in the output directory appears in shell completions
    // (e.g. "cd ." followed by Tab) and can even end up in its own transcript.
    // Keep small traces in memory and spill large ones to an anonymous file.
    let mut transcript = plan
        .outputs
        .text
        .as_deref()
        .map(|path| (path, tempfile::spooled_tempfile(256 * 1024)));
    let mut r = Recorder {
        plan,
        session: Session::launch(s, layout, quiet)?,
        term: Terminal::new(layout, s.theme.clone(), s.blink),
        timeline: Timeline::default(),
        last: None,
        visible: true,
        prelude: matches!(
            plan.actions.first().map(|c| &c.op),
            Some(Op::Visible(false))
        ),
        capture: plan.outputs.has_frames(),
        interval: Duration::from_secs_f64(1.0 / f64::from(s.fps)),
        next: Instant::now(),
        typing: s.typing,
        clipboard: None,
        local_copy: None,
    };
    r.ready()?;
    r.next = Instant::now() + r.interval;
    for command in &plan.actions {
        plan.check()?;
        if !quiet {
            println!("{command}");
        }
        r.execute(&command.op)
            .with_context(|| format!("{}: {}", command.at, command.text))?;
        if let Some((_, file)) = &mut transcript
            && r.visible
        {
            writeln!(file, "{}\n{}", r.term.screen(), "─".repeat(80))?;
        }
    }
    if r.capture && r.timeline.runs.is_empty() && r.visible {
        r.delay(r.interval)?;
    }
    // Give immediately submitted commands a chance to finish, without adding
    // a delay to the final recording or revealing hidden cleanup actions.
    r.visible = false;
    if r.session.as_ref().is_some_and(|s| !s.eof) {
        r.delay(Duration::from_millis(100))?;
    }
    ensure!(
        !r.capture || !r.timeline.runs.is_empty(),
        "no visible frames to record"
    );
    if let Some((path, mut file)) = transcript {
        file.rewind()?;
        let output = Staged::new(path)?;
        io::copy(&mut file, &mut output.file()?)?;
        output.commit()?;
    }
    r.timeline.rotate(s.offset);
    Ok(r.timeline)
}

struct Recorder<'a> {
    plan: &'a Plan,
    session: Option<Session>,
    term: Terminal,
    timeline: Timeline,
    last: Option<(usize, Arc<Snapshot>)>,
    visible: bool,
    prelude: bool,
    capture: bool,
    interval: Duration,
    next: Instant,
    typing: Duration,
    clipboard: Option<Clipboard>,
    local_copy: Option<String>,
}

impl Recorder<'_> {
    fn ready(&mut self) -> Result<()> {
        if self.session.is_none() {
            return Ok(());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        while Instant::now() < deadline {
            if self.pump(POLL)? {
                last = Some(Instant::now());
            }
            ensure!(!self.eof(), "shell exited before showing a prompt");
            // PowerShell emits control sequences before PSReadLine starts.
            // Waiting for the prompt avoids the PTY echoing the first keys.
            let expects_prompt = matches!(self.plan.settings.shell.as_str(), "pwsh" | "powershell");
            if last.is_some_and(|t| t.elapsed() >= READY_QUIET)
                && (!expects_prompt || self.term.current_line().ends_with('>'))
            {
                break;
            }
        }
        Ok(())
    }

    fn eof(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.eof)
    }

    fn pump(&mut self, timeout: Duration) -> Result<bool> {
        self.plan.check()?;
        let Some(session) = self.session.as_mut() else {
            std::thread::sleep(timeout);
            return Ok(false);
        };
        let bytes = session.read(timeout)?;
        let reply = self.term.feed(bytes.as_deref().unwrap_or_default());
        session.write(reply.as_bytes())?;
        Ok(bytes.is_some())
    }

    fn snapshot(&mut self, now: Instant) -> Result<usize> {
        let previous = self.last.as_ref().map(|(_, frame)| frame.as_ref());
        if let Some(frame) = self.term.snapshot(previous, now) {
            let frame = Arc::new(frame);
            let id = self.timeline.store(&frame, previous)?;
            self.last = Some((id, frame));
        }
        Ok(self.last.as_ref().unwrap().0)
    }

    fn sample(&mut self, now: Instant) -> Result<()> {
        if self.capture && self.visible {
            while self.next <= now {
                let frame = self.snapshot(self.next)?;
                self.timeline.push(frame);
                self.next += self.interval;
            }
        }
        Ok(())
    }

    fn advance(&mut self, deadline: Instant, condition: Option<(bool, &Regex)>) -> Result<()> {
        loop {
            self.plan.check()?;
            let now = Instant::now();
            self.sample(now)?;
            if let Some((screen, pattern)) = condition {
                let value = if screen {
                    self.term.screen()
                } else {
                    self.term.current_line()
                };
                if pattern.is_match(&value) {
                    return Ok(());
                }
                if now >= deadline || self.eof() {
                    bail!(
                        "timeout waiting for {} to match /{pattern}/; last value was: {value}",
                        if screen { "Screen" } else { "Line" }
                    );
                }
            }
            if now >= deadline {
                return Ok(());
            }
            let until = if self.visible && self.capture {
                deadline.min(self.next)
            } else {
                deadline
            };
            self.pump(until.saturating_duration_since(now).min(POLL))?;
        }
    }

    fn delay(&mut self, d: Duration) -> Result<()> {
        self.advance(Instant::now() + d, None)
    }

    fn send(&mut self, key: Key, modifiers: Modifiers) -> Result<()> {
        self.send_text(&key.encode(modifiers, self.term.mode()))
    }

    fn send_text(&mut self, text: &str) -> Result<()> {
        self.term.input();
        if let Some(session) = self.session.as_mut() {
            session.write(text.as_bytes())?;
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str, mods: Modifiers, delay: Duration) -> Result<()> {
        if delay.is_zero() {
            // Batch input to reduce write calls, but keep draining program
            // output for large pastes.
            let mut bytes = String::new();
            for c in text.chars() {
                bytes.push_str(&Key::typed(c).encode(mods, self.term.mode()));
                if bytes.len() >= 1024 {
                    self.send_text(&bytes)?;
                    bytes.clear();
                    self.pump(Duration::ZERO)?;
                }
            }
            self.send_text(&bytes)?;
            if mods.alt || mods.shift {
                return Ok(());
            }
            return self.delay(Duration::from_millis(3));
        }
        for c in text.chars() {
            self.send(Key::typed(c), mods)?;
            self.delay(delay)?;
        }
        Ok(())
    }

    // An initial Hide precedes the start of the recorder. Later Hide
    // commands skip samples but keep the same clock, including screenshots.
    // Jump directly over any number of hidden ticks without accumulating drift.
    fn next_tick(&self, now: Instant) -> Instant {
        if self.prelude {
            return now + self.interval;
        }
        if now < self.next {
            return self.next;
        }
        let phase = (now - self.next).as_nanos() % self.interval.as_nanos();
        now + (self.interval - Duration::from_nanos(phase as u64))
    }

    fn screenshot(&mut self, path: &Path) -> Result<()> {
        let when = self.next_tick(Instant::now());
        self.advance(when, None)?;
        let snapshot = self.snapshot(when)?;
        self.timeline.shots.push((path.to_owned(), snapshot));
        Ok(())
    }

    fn execute(&mut self, op: &Op) -> Result<()> {
        let plan = self.plan;
        match op {
            Op::Env(..) => {} // Already passed to the child before startup.
            Op::Set(Setting::TypingSpeed(t)) => self.typing = *t,
            Op::Type(text, speed) => {
                self.type_text(text, Modifiers::default(), speed.unwrap_or(self.typing))?
            }
            Op::ModifiedText(text, mods) => self.type_text(text, *mods, Duration::ZERO)?,
            Op::Press(key, mods, speed, count) => {
                let default = if mods.ctrl || (!mods.alt && !mods.shift) {
                    self.typing
                } else {
                    Duration::ZERO
                };
                let delay = speed.unwrap_or(default);
                for _ in 0..*count {
                    self.send(*key, *mods)?;
                    self.delay(delay)?;
                }
                // Plain Alt/Shift send input immediately. Waiting for a PTY
                // repaint here changes the snapshots in fixtures/all.tape.
                if delay.is_zero() && (mods.ctrl || (!mods.alt && !mods.shift)) {
                    self.delay(Duration::from_millis(3))?;
                }
            }
            Op::Scroll(delta, speed, count) => {
                for _ in 0..*count {
                    self.term.scroll(*delta);
                    self.delay(speed.unwrap_or(self.typing))?;
                }
            }
            Op::Sleep(duration) => self.delay(*duration)?,
            Op::Wait {
                screen,
                timeout,
                pattern,
            } => {
                let deadline = Instant::now() + timeout.unwrap_or(plan.settings.wait_timeout);
                let pattern = pattern.as_ref().unwrap_or(&plan.settings.wait_pattern);
                self.advance(deadline, Some((*screen, pattern)))?;
            }
            Op::Visible(visible) => {
                if *visible && !self.visible {
                    self.next = self.next_tick(Instant::now());
                    self.prelude = false;
                }
                self.visible = *visible;
            }
            Op::Screenshot(path) => self.screenshot(path)?,
            Op::Copy(text) => {
                if self.clipboard.is_none() {
                    self.clipboard = Clipboard::new().ok();
                }
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(text.clone());
                }
                self.local_copy = Some(text.clone());
            }
            Op::Paste => {
                let text = match &self.local_copy {
                    Some(value) => value.clone(),
                    None => Clipboard::new()?
                        .get_text()
                        .context("failed to read clipboard")?,
                };
                self.type_text(&text, Modifiers::default(), Duration::ZERO)?;
            }
            _ => unreachable!("only recording actions remain after planning"),
        }
        Ok(())
    }
}
