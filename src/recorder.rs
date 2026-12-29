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
const WAIT_TICK: Duration = Duration::from_millis(10);

/// Skip missed ticks without moving the origin of a periodic timer.
fn tick_after(next: Instant, interval: Duration, now: Instant) -> Instant {
    if now < next {
        return next;
    }
    let phase = (now - next).as_nanos() % interval.as_nanos();
    now + (interval - Duration::from_nanos(phase as u64))
}

/// The PTY sampler starts at the first visible command. A late wake-up
/// captures the screen once. The contents of missed samples are unknown.
struct SampleClock {
    interval: Duration,
    next: Option<Instant>,
    sampled: bool,
}

impl SampleClock {
    fn new(fps: u32) -> Self {
        Self {
            interval: Duration::from_secs(1) / fps,
            next: None,
            sampled: false,
        }
    }

    // An initial Hide precedes the clock. Later Hide commands skip samples
    // while keeping their phase, including for screenshots taken while hidden.
    fn next_tick(&self, now: Instant) -> Instant {
        let Some(next) = self.next else {
            return now + self.interval;
        };
        tick_after(next, self.interval, now)
    }

    fn resume(&mut self, now: Instant) {
        self.next = Some(self.next_tick(now));
    }

    fn sample_due(&mut self, now: Instant) -> bool {
        if self.next.is_none_or(|tick| tick > now) {
            return false;
        }
        self.next = Some(now + self.interval);
        self.sampled = true;
        true
    }
}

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
    // VHS starts the shell on an 80x24 terminal, then resizes it after
    // the prompt is ready. Banners and line editors observe both sizes.
    let initial = if s.shell == "osh" {
        // OSH can abort its first interactive read on SIGWINCH.
        layout
    } else {
        Layout {
            cols: 80,
            rows: 24,
            ..layout
        }
    };
    let mut r = Recorder {
        plan,
        session: Session::launch(s, initial, quiet)?,
        term: Terminal::new(initial, s.theme.clone(), s.blink),
        timeline: Timeline::default(),
        last: None,
        visible: true,
        capture: plan.outputs.has_frames(),
        clock: SampleClock::new(s.fps),
        typing: s.typing,
        clipboard: None,
        local_copy: None,
    };
    r.ready()?;
    if (initial.cols, initial.rows) != (layout.cols, layout.rows) {
        let reply = r.term.resize_after_startup(layout);
        if let Some(session) = &mut r.session {
            session.resize(layout)?;
            session.write(reply.as_bytes())?;
        }
    }
    if !matches!(
        plan.actions.first().map(|c| &c.op),
        Some(Op::Visible(false))
    ) {
        r.clock.resume(Instant::now());
    }
    let executed = plan.actions.iter().try_for_each(|command| -> Result<()> {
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
        Ok(())
    });
    // Give immediately submitted commands a chance to finish, without adding
    // a delay to the final recording or revealing hidden cleanup actions.
    r.visible = false;
    if executed.is_ok() && r.session.as_ref().is_some_and(|s| !s.eof) {
        r.delay(Duration::from_millis(100))?;
    }
    // The reference writes each completed visible action, even if a later
    // Wait times out. Commit those snapshots without saving a partial movie.
    plan.check()?;
    if let Some((path, mut file)) = transcript
        && file.stream_position()? != 0
    {
        file.rewind()?;
        let output = Staged::new(path)?;
        io::copy(&mut file, &mut output.file()?)?;
        output.commit()?;
    }
    executed?;
    // VHS reports a missing sample even for text-only tapes, after writing
    // the visible command snapshots. Do not invent a final video frame.
    ensure!(r.clock.sampled, "no frames");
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
    capture: bool,
    clock: SampleClock,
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
        if self.visible && self.clock.sample_due(now) && self.capture {
            let frame = self.snapshot(now)?;
            self.timeline.push(frame);
        }
        Ok(())
    }

    fn advance(&mut self, deadline: Instant) -> Result<()> {
        loop {
            self.plan.check()?;
            let now = Instant::now();
            self.sample(now)?;
            if now >= deadline {
                return Ok(());
            }
            let until = if self.visible && self.capture {
                deadline.min(self.clock.next.unwrap_or(deadline))
            } else {
                deadline
            };
            // A large repaint can spend part of this interval taking a
            // snapshot or writing to the spool. Don't wait for that time twice.
            self.pump(until.saturating_duration_since(Instant::now()).min(POLL))?;
        }
    }

    fn wait(&mut self, screen: bool, pattern: &Regex, timeout: Duration) -> Result<()> {
        // VHS checks once immediately, then on a 10 ms ticker. Read
        // boundaries are arbitrary and may split a redraw into many parts.
        let mut tick = Instant::now();
        let deadline = tick + timeout;
        loop {
            let value = if screen {
                self.term.screen()
            } else {
                self.term.current_line()
            };
            if pattern.is_match(&value) {
                return Ok(());
            }
            tick = tick_after(tick, WAIT_TICK, Instant::now());
            self.advance(tick.min(deadline))?;
            if Instant::now() >= deadline {
                bail!(
                    "timeout waiting for {} to match /{pattern}/; last value was: {value}",
                    if screen { "Screen" } else { "Line" }
                );
            }
        }
    }

    fn delay(&mut self, d: Duration) -> Result<()> {
        // Drain queued PTY bytes during bursts without sleeping per key.
        if d.is_zero() && self.session.as_ref().is_some_and(|s| !s.eof) {
            self.pump(Duration::ZERO)?;
        }
        self.advance(Instant::now() + d)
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
            if !bytes.is_empty() {
                self.send_text(&bytes)?;
            }
            return self.delay(Duration::ZERO);
        }
        for c in text.chars() {
            self.send(Key::typed(c), mods)?;
            self.delay(delay)?;
        }
        Ok(())
    }

    fn screenshot(&mut self, path: &Path) -> Result<()> {
        let snapshot = if self.visible && self.capture {
            // A visible screenshot is the next video sample itself. The PTY
            // may wake late, even in a different phase of the cursor blink.
            let due = self.clock.next.context("inactive recording clock")?;
            self.advance(due)?;
            self.timeline
                .runs
                .last()
                .context("missing screenshot frame")?
                .frame
        } else {
            // A hidden or standalone screenshot has no associated video
            // sample. Capture the state at wake-up, without adding a frame.
            self.advance(self.clock.next_tick(Instant::now()))?;
            self.snapshot(Instant::now())?
        };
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
            Op::NoKey => {}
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
                let timeout = timeout.unwrap_or(plan.settings.wait_timeout);
                let pattern = pattern.as_ref().unwrap_or(&plan.settings.wait_pattern);
                self.wait(*screen, pattern, timeout)?;
            }
            Op::Visible(visible) => {
                if *visible && !self.visible {
                    self.clock.resume(Instant::now());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_checks_stay_on_the_ticker_after_pty_activity_or_a_late_wakeup() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let tick = tick_after(start, WAIT_TICK, start);
        assert_eq!(tick, at(10));
        assert_eq!(tick_after(tick, WAIT_TICK, at(4)), at(10));
        assert_eq!(tick_after(tick, WAIT_TICK, at(10)), at(20));
        assert_eq!(tick_after(tick, WAIT_TICK, at(37)), at(40));
    }

    #[test]
    fn sampling_skips_missed_frames_after_a_stall() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut clock = SampleClock::new(50);
        assert!(!clock.sample_due(at(1000)));
        clock.resume(at(1000));
        assert!(!clock.sample_due(at(1019)));
        assert!(clock.sample_due(at(1020)));
        assert!(clock.sample_due(at(1443)));
        assert!(!clock.sample_due(at(1443)));
        assert!(!clock.sample_due(at(1462)));
        assert!(clock.sample_due(at(1463)));
        // A hidden interval maintains the 20 ms phase of the last tick.
        clock.resume(at(30_001));
        assert!(!clock.sample_due(at(30_002)));
        assert!(clock.sample_due(at(30_003)));
    }
}
