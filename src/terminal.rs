//! The terminal has a single owner. PTY bytes, key presses and frame sampling
//! are ordered by the recorder, so a screenshot never races the next action.
mod extensions;
pub use extensions::OVERLINE;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::Line;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor, Rgb};

use crate::{layout::Layout, theme::Theme};

#[derive(Default, Clone)]
struct Replies(Rc<RefCell<Vec<Event>>>);

impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_)
        ) {
            self.0.borrow_mut().push(event);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub x: usize,
    pub y: usize,
    pub shape: CursorShape,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub rows: Vec<Arc<[Cell]>>,
    pub colors: Arc<Theme>,
    pub cursor: Option<Cursor>,
}

pub struct Terminal {
    term: Term<Replies>,
    parser: Processor,
    extensions: extensions::Extensions,
    replies: Replies,
    layout: Layout,
    theme: Theme,
    blink: bool,
    last_input: Instant,
    changed: bool,
}

impl Terminal {
    pub fn new(layout: Layout, theme: Theme, blink: bool) -> Self {
        let replies = Replies::default();
        let config = Config {
            default_cursor_style: CursorStyle {
                shape: CursorShape::Block,
                blinking: true,
            },
            // VHS v2 keeps traditional key encodings when an application
            // attempts to push the Kitty keyboard protocol.
            kitty_keyboard: false,
            osc52: Osc52::Disabled,
            scrolling_history: 10000.min(2_000_000 / usize::from(layout.cols)),
            ..Config::default()
        };
        let term = Term::new(config, &layout, replies.clone());
        Self {
            term,
            parser: Processor::default(),
            extensions: extensions::Extensions::default(),
            replies,
            layout,
            theme,
            blink,
            last_input: Instant::now(),
            changed: true,
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn feed(&mut self, bytes: &[u8]) -> String {
        if !bytes.is_empty() {
            self.extensions.feed(
                bytes,
                &mut self.parser,
                &mut self.term,
                &self.replies,
                self.layout,
            );
            self.changed = true;
        }
        if self
            .parser
            .sync_timeout()
            .sync_timeout()
            .is_some_and(|t| Instant::now() >= t)
        {
            self.parser.stop_sync(&mut self.term);
            self.changed = true;
        }
        let mut reply = String::new();
        for event in self.replies.0.borrow_mut().drain(..) {
            match event {
                Event::PtyWrite(s) => reply.push_str(&s),
                Event::ColorRequest(index, format) => {
                    let [r, g, b] = self.theme.overrides(self.term.colors()).indexed(index);
                    let mut response = format(Rgb { r, g, b });
                    if index < 256 && response.ends_with('\x07') {
                        response.pop();
                        response.push_str("\x1b\\");
                    }
                    reply.push_str(&response);
                }
                Event::TextAreaSizeRequest(format) => {
                    let layout = self.layout;
                    reply.push_str(&format(WindowSize {
                        num_lines: layout.rows,
                        num_cols: layout.cols,
                        cell_width: (layout.cell.w as u16).min(u16::MAX / layout.cols),
                        cell_height: (layout.cell.h as u16).min(u16::MAX / layout.rows),
                    }));
                }
                _ => {}
            }
        }
        reply
    }

    pub fn input(&mut self) {
        self.last_input = Instant::now();
        if self.term.grid().display_offset() > 0 {
            self.term.scroll_display(Scroll::Bottom);
            self.changed = true;
        }
    }

    pub fn scroll(&mut self, delta: i32) {
        if !self.mode().contains(TermMode::ALT_SCREEN) {
            self.term.scroll_display(Scroll::Delta(delta));
            self.changed = true;
        }
    }

    fn row(&self, row: usize) -> &[Cell] {
        let grid = self.term.grid();
        &grid[Line(row as i32 - grid.display_offset() as i32)][..]
    }

    pub fn screen(&self) -> String {
        let mut out = String::new();
        for i in 0..self.layout.rows {
            if i != 0 {
                out.push('\n');
            }
            append_text(&mut out, self.row(i.into()));
        }
        out
    }

    pub fn current_line(&self) -> String {
        let grid = self.term.grid();
        let mut out = String::new();
        append_text(&mut out, &grid[grid.cursor.point.line][..]);
        out
    }

    fn cursor(&self, now: Instant) -> Option<Cursor> {
        let grid = self.term.grid();
        let style = self.term.cursor_style();
        let hidden_phase = self.blink
            && style.blinking
            && (now.saturating_duration_since(self.last_input).as_millis() / 600) % 2 == 1;
        if !self.mode().contains(TermMode::SHOW_CURSOR)
            || grid.display_offset() > 0
            || style.shape == CursorShape::Hidden
            || hidden_phase
        {
            return None;
        }
        let pos = grid.cursor.point;
        Some(Cursor {
            x: pos.column.0,
            y: pos.line.0 as usize,
            shape: style.shape,
        })
    }

    /// Reuse rows and the palette across adjacent frames. Cursor-only changes
    /// require no terminal grid copies.
    pub fn snapshot(&mut self, previous: Option<&Snapshot>, now: Instant) -> Option<Snapshot> {
        let cursor = self.cursor(now);
        let dirty = std::mem::take(&mut self.changed);
        if let Some(prev) = previous.filter(|_| !dirty) {
            if prev.cursor == cursor {
                return None;
            }
            return Some(Snapshot {
                cursor,
                ..prev.clone()
            });
        }
        let colors = self.theme.overrides(self.term.colors());
        let mut same = previous.is_some_and(|p| p.cursor == cursor && *p.colors == colors);
        let mut rows: Vec<Arc<[Cell]>> = Vec::with_capacity(self.layout.rows.into());
        for i in 0..usize::from(self.layout.rows) {
            let cells = self.row(i);
            if let Some(row) = previous.map(|p| &p.rows[i]).filter(|r| r.as_ref() == cells) {
                rows.push(row.clone());
                continue;
            }
            same = false;
            // Reuse blank/fill rows and the previous row below us when a
            // command scrolls output up one line.
            let shared = rows.last().filter(|r| r.as_ref() == cells).or_else(|| {
                previous
                    .and_then(|p| p.rows.get(i + 1))
                    .filter(|r| r.as_ref() == cells)
            });
            rows.push(shared.cloned().unwrap_or_else(|| Arc::from(cells)));
        }
        if same {
            return None;
        }
        let colors = match previous {
            Some(prev) if *prev.colors == colors => prev.colors.clone(),
            _ => Arc::new(colors),
        };
        Some(Snapshot {
            rows,
            colors,
            cursor,
        })
    }
}

fn append_text(out: &mut String, row: &[Cell]) {
    for c in row {
        if c.flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }
        out.push(c.c);
        if let Some(marks) = c.zerowidth() {
            out.extend(marks);
        }
    }
    out.truncate(out.trim_end_matches(' ').len());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Settings, layout::CellSize};
    use std::time::Duration;
    fn term() -> Terminal {
        let s = Settings {
            rows: Some(3),
            columns: Some(10),
            ..Settings::default()
        };
        let l = Layout::new(
            &s,
            CellSize {
                w: 12,
                h: 24,
                baseline: 19,
                strike_y: 12,
                top: 0,
                left: 0,
                stroke: 1,
            },
        )
        .unwrap();
        Terminal::new(l, s.theme, true)
    }

    #[test]
    fn replies_and_split_utf8() {
        let mut t = term();
        for b in "中a\u{301} ".as_bytes() {
            t.feed(&[*b]);
        }
        assert_eq!(t.current_line(), "中a\u{301}");
        assert_eq!(
            t.feed(b"\x1b[6n\x1b[5n\x1b[18t\x1b[14t"),
            "\x1b[1;5R\x1b[0n\x1b[8;3;10t\x1b[4;72;120t"
        );
        assert!(t.feed(b"\x1b]11;?\x07").contains("rgb:1717/1717/1717"));
    }
    #[test]
    fn viewport_alt_screen_and_cursor() {
        let mut t = term();
        t.feed(b"line1\r\nline2\r\nline3\r\nline4");
        assert_eq!(t.screen(), "line2\nline3\nline4");
        t.scroll(1);
        assert_eq!(t.screen(), "line1\nline2\nline3");
        assert_eq!(t.current_line(), "line4");
        assert!(t.cursor(Instant::now()).is_none());
        t.input();
        t.feed(b"\x1b[?1049h\x1b[Halt");
        t.scroll(1);
        assert_eq!(t.screen(), "alt\n\n");
        t.feed(b"\x1b[?1049l");
        assert_eq!(t.screen(), "line2\nline3\nline4");
        let now = Instant::now();
        let frame = t.snapshot(None, now).unwrap();
        assert!(t.snapshot(Some(&frame), now).is_none());
        let blink = t
            .snapshot(Some(&frame), now + Duration::from_millis(650))
            .unwrap();
        assert!(blink.cursor.is_none());
        assert!(Arc::ptr_eq(&frame.rows[0], &blink.rows[0]));
    }

    #[test]
    fn joined_emoji_take_two_cells_even_across_reads() {
        for cluster in ["👨‍👩‍👧‍👦", "👋🏽", "🇨🇳", "☀️", "🦀"] {
            let mut t = term();
            for &byte in cluster.as_bytes() {
                t.feed(&[byte]);
            }
            assert_eq!(t.current_line(), cluster);
            assert_eq!(t.feed(b"\x1b[6n"), "\x1b[1;3R", "{cluster}");
            t.feed(b"x");
            assert_eq!(t.current_line(), format!("{cluster}x"));
        }
    }

    #[test]
    fn supplemental_queries_survive_fragmentation() {
        let mut t = term();
        let cases = [
            ("\x1b[16t", "\x1b[6;24;12t"),
            ("\x1bP$qm\x1b\\", "\x1bP1$r0m\x1b\\"),
            ("\x1bP$qr\x1b\\", "\x1bP1$r1;3r\x1b\\"),
            ("\x1b[2;3r\x1bP$qr\x1b\\", "\x1bP1$r2;3r\x1b\\"),
            ("\x1b[4 q\x1bP$q q\x1b\\", "\x1bP1$r4 q\x1b\\"),
            ("\x1bP$qx\x1b\\", "\x1bP0$r\x1b\\"),
            (
                "\x1b]4;1;#010203\x1b\\\x1b]4;1;?\x07",
                "\x1b]4;1;rgb:0101/0202/0303\x1b\\",
            ),
            (
                "\x1b]104;1\x1b\\\x1b]4;1;?\x07",
                "\x1b]4;1;rgb:d7d7/4e4e/6f6f\x1b\\",
            ),
        ];
        for (input, want) in cases {
            let got: String = input.as_bytes().iter().map(|&b| t.feed(&[b])).collect();
            assert_eq!(got, want, "{input:?}");
        }
    }

    #[test]
    fn overline_is_independent_of_truecolor() {
        let mut t = term();
        t.feed(b"\x1b[53mA\x1b[38;2;0;0;55mB\x1b[55mC\x1b[38;5;53mD\x1b[53;0mE");
        let flags: Vec<_> = t
            .row(0)
            .iter()
            .take(5)
            .map(|c| c.flags.contains(OVERLINE))
            .collect();
        assert_eq!(flags, [true, true, false, false, false]);
    }
}
