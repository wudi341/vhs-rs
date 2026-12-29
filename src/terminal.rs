//! The terminal has a single owner. PTY bytes, key presses and frame sampling
//! are ordered by the recorder, so a screenshot never races the next action.
mod extensions;
mod margins;
mod palette;
pub use extensions::OVERLINE;

use std::sync::Arc;
use std::time::Instant;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{self, CursorShape, CursorStyle, Handler, Timeout};

use crate::{layout::Layout, theme::Theme};

// CVT remembers DEC mode 2026 for mode reports, but continues to process
// the bytes between begin/end markers. In particular, a cursor query or
// Wait in the middle of a redraw must see the current grid.
#[derive(Default)]
struct ImmediateUpdates;

impl Timeout for ImmediateUpdates {
    fn set_timeout(&mut self, _: std::time::Duration) {}
    fn clear_timeout(&mut self) {}
    fn pending_timeout(&self) -> bool {
        false
    }
}

type Processor = ansi::Processor<ImmediateUpdates>;

fn terminal_config(columns: u16) -> Config {
    // Alacritty 0.26 grows the history in blocks of at least 1,000 rows,
    // even for a one-line scroll with a much smaller configured limit.
    // When one block exceeds the entire budget, keep only the live grid.
    let lines = 2_000_000 / usize::from(columns);
    Config {
        default_cursor_style: CursorStyle {
            shape: CursorShape::Block,
            blinking: true,
        },
        // Keep traditional key encodings even when the program requests Kitty.
        kitty_keyboard: false,
        osc52: Osc52::Disabled,
        scrolling_history: if lines < 1000 { 0 } else { lines.min(10000) },
        ..Config::default()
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
    term: Term<VoidListener>,
    parser: Processor,
    extensions: extensions::Extensions,
    layout: Layout,
    theme: Theme,
    blink: bool,
    last_input: Instant,
    changed: bool,
}

impl Terminal {
    pub fn startup(layout: Layout, blink: bool) -> Self {
        let mut terminal = Self::new(layout, Theme::startup(), blink);
        terminal.extensions.starting = true;
        terminal
    }

    pub fn new(layout: Layout, theme: Theme, blink: bool) -> Self {
        let term = Term::new(terminal_config(layout.cols), &layout, VoidListener);
        Self {
            term,
            parser: Processor::default(),
            extensions: extensions::Extensions::default(),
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

    pub fn finish_startup(&mut self, layout: Layout, theme: Theme) -> String {
        // VHS installs the sixteen ANSI colors at setup. An OSC override
        // of a default color or an extended palette entry survives setup.
        self.theme = theme;
        for index in 0..16 {
            self.term.reset_color(index);
        }
        // The VHS startup resize preserves the upper left of the banner.
        // Clip it before resizing so the grid does not wrap discarded
        // columns or push the first lines into scrollback.
        let grid = self.term.grid_mut();
        let cols = usize::from(layout.cols);
        let rows = i32::from(layout.rows);
        if grid.cursor.input_needs_wrap {
            grid.cursor.point.column += 1;
            grid.cursor.input_needs_wrap = false;
        }
        grid.cursor.point.line = grid.cursor.point.line.min(Line(rows - 1));
        grid.cursor.point.column = grid.cursor.point.column.min(Column(cols - 1));
        if layout.cols != self.layout.cols {
            for line in 0..rows.min(i32::from(self.layout.rows)) {
                let row = &mut grid[Line(line)];
                if layout.cols < self.layout.cols {
                    row[Column(cols)..].fill(Cell::default());
                } else {
                    row[Column(usize::from(self.layout.cols) - 1)]
                        .flags
                        .remove(Flags::WRAPLINE);
                }
            }
        }
        // Limit the primary history before widening the stored lines, even
        // if a startup program has already switched to the alternate screen.
        if layout.cols != self.layout.cols {
            self.term.set_options(terminal_config(layout.cols));
        }
        self.layout = layout;
        self.term.resize(layout);
        self.changed = true;
        self.extensions.resized(&mut self.term, layout)
    }

    pub fn feed(&mut self, bytes: &[u8]) -> String {
        if bytes.is_empty() {
            return String::new();
        }
        self.changed = true;
        self.extensions.feed(
            bytes,
            &mut self.parser,
            &mut self.term,
            &self.theme,
            self.layout,
        )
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
        grid(3, 10)
    }

    fn grid(rows: u32, columns: u32) -> Terminal {
        // Recorded sizes are the *actual* PTY dimensions. Converting them
        // through Set Rows/Columns would apply encoder rounding a second time.
        let s = Settings {
            height: Some(rows * 24 + 10),
            width: Some(columns * 12 + 25),
            padding: 0,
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

    /// Compare screen contents and cursor reports at the original byte offsets
    /// and check the complete sequence of replies to the application.
    /// No input is ever sent to a shell. Chunk boundaries simulate PTY reads.
    fn check_replay(name: &str, input: &[u8], proof: &serde_json::Value) -> anyhow::Result<()> {
        let rows = proof["rows"].as_u64().unwrap().try_into()?;
        let cols = proof["columns"].as_u64().unwrap().try_into()?;
        let steps = proof["steps"].as_array().unwrap();
        let expected_replies = proof["terminal_replies"].as_str().unwrap();
        assert!(!steps.is_empty(), "{name}");
        for size in [1, 7, 4096] {
            let mut t = grid(rows, cols);
            t.feed(b"\x1bc");
            let mut replies = String::new();
            let mut start = 0;
            for step in steps {
                let end: usize = step["n"].as_u64().unwrap().try_into()?;
                assert!(end > start && end <= input.len(), "{name} at byte {end}");
                for chunk in input[start..end].chunks(size) {
                    replies.push_str(&t.feed(chunk));
                }
                // Text output terminates the last row, screen() only
                // separates rows. Keep every empty row in the comparison.
                let expected = step["screen"].as_str().unwrap().strip_suffix('\n').unwrap();
                assert_eq!(t.screen(), expected, "{name}, byte {end}, chunk {size}");
                let pos = t.term.grid().cursor.point;
                let row = step["row"].as_u64().unwrap();
                let col = step["col"].as_u64().unwrap();
                assert_eq!(
                    (pos.line.0 as u64 + 1, pos.column.0 as u64 + 1),
                    (row, col),
                    "{name}, byte {end}, chunk {size}"
                );
                start = end;
            }
            assert_eq!(start, input.len(), "{name}");
            assert_eq!(replies, expected_replies, "{name}, chunk {size}");
        }
        Ok(())
    }

    fn check_fixture(data: &str) -> anyhow::Result<()> {
        let proof: serde_json::Value = serde_json::from_str(data)?;
        let name = proof["script"].as_str().unwrap();
        let bytes = proof["terminal"].as_str().unwrap().as_bytes();
        check_replay(name, bytes, &proof)
    }

    #[test]
    fn bubble_tea_realtime_repaints_match_recorded_screens() -> anyhow::Result<()> {
        check_fixture(include_str!("../tests/fixtures/realtime.json"))
    }

    #[test]
    fn tab_echo_during_startup_moves_the_cursor_without_inserting_text() -> anyhow::Result<()> {
        // Byte 106 is the first Tab echoed while the app is still building.
        // The following clear would hide a stray tab in the final snapshot.
        check_fixture(include_str!("../tests/fixtures/composable-views.json"))
    }

    /// Replay the same application bytes regardless of the local CPU load.
    /// The reference screens and cursor positions come from VHS v2.0.1.
    #[test]
    #[ignore = "set VHS_REPLAY_ROOT to the verification bundle's probes/streams directory"]
    fn captured_tui_redraws_are_independent_of_read_sizes() -> anyhow::Result<()> {
        use std::{env, fs, path::PathBuf};

        let root = PathBuf::from(env::var_os("VHS_REPLAY_ROOT").expect("set VHS_REPLAY_ROOT"));
        let cases: Vec<String> = serde_json::from_slice(&fs::read(root.join("index.json"))?)?;
        assert!(!cases.is_empty());
        for name in cases {
            let path = root.join(&name);
            let input = fs::read(path.join("terminal.bin"))?;
            let proof: serde_json::Value =
                serde_json::from_slice(&fs::read(path.join("proof.json"))?)?;
            check_replay(&name, &input, &proof)?;
        }
        Ok(())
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
    fn wide_resize_bounds_the_primary_history_on_both_screens() {
        use alacritty_terminal::grid::Dimensions;
        assert_eq!(terminal_config(2000).scrolling_history, 1000);
        assert_eq!(terminal_config(2001).scrolling_history, 0);
        for alternate in [false, true] {
            let mut t = term();
            t.feed(b"past\r\none\r\ntwo\r\nthree");
            assert_eq!(t.term.grid().history_size(), 1);
            if alternate {
                t.feed(b"\x1b[?1049h");
            }
            let layout = Layout {
                cols: 2001,
                ..t.layout
            };
            t.finish_startup(layout, Theme::default());
            if alternate {
                t.feed(b"\x1b[?1049l");
            }
            assert_eq!(t.term.grid().history_size(), 0);
            assert_eq!(t.screen(), "one\ntwo\nthree");
            t.feed(b"\r\nfour");
            t.scroll(1);
            assert_eq!(t.term.grid().history_size(), 0);
            assert_eq!(t.screen(), "two\nthree\nfour");
        }
    }

    #[test]
    fn redraws_are_independent_of_pty_packet_boundaries() {
        // Small versions of the operations used by JQP, Glow and IRB.
        // Cases include cuts between the last digit and the CSI final byte.
        let cases = [
            ("ab\tC\r\nx\t", "ab      C\nx\n", "\x1b[2;9R"),
            ("\x1b[3g\x1b[?5Wab\tC", "ab      C\n\n", "\x1b[1;10R"),
            ("\x1b[3gabc\t\x1b[Z!", "!bc\n\n", "\x1b[1;2R"),
            ("中\x1b[D\x1b[X", "\n\n", "\x1b[1;2R"),
            (
                "1234567890\x1b7\x1b[3;3H\x1b8!",
                "123456789!\n\n",
                "\x1b[1;10R",
            ),
            ("abc\x1b[sdef\x1b[u!", "abcdef!\n\n", "\x1b[1;8R"),
            ("abc\x1b[sdef\x1b8!", "abc!ef\n\n", "\x1b[1;5R"),
            ("a\r\nb\r\nc\x1b[2;4H\x1b[0L!", "a\nb  !\nc", "\x1b[2;5R"),
            ("a\r\nb\r\nc\x1b[2;4H\x1b[L!", "a\n!\nb", "\x1b[2;2R"),
            (
                "a\r\nb\r\nc\x1b[2;3r\x1b[2;4H\x1b[M!",
                "a\nc\n!",
                "\x1b[3;2R",
            ),
            (
                "a\r\nb\r\nc\x1b[2;3r\x1b[3;2H\x1b[33A!",
                "a\nb!\nc",
                "\x1b[2;3R",
            ),
            (
                "a\x1b[2;3r\x1b[2;4H\x1b[?6h\x1b[3G!",
                "a\n  !\n",
                "\x1b[2;4R",
            ),
        ];
        for (input, screen, pos) in cases {
            let input = format!("{input}\x1b[6n");
            for n in [1, 2, 3, 7, input.len()] {
                let mut t = term();
                let replies: String = input.as_bytes().chunks(n).map(|b| t.feed(b)).collect();
                assert_eq!(replies, pos, "{input:?}, chunk {n}");
                assert_eq!(t.screen(), screen, "{input:?}, chunk {n}");
            }
        }
    }

    #[test]
    fn tiny_grids_and_extreme_edits_survive_fragmentation() {
        // Repeat a deterministic mix of edits and reports at the smallest
        // supported dimensions. Large parameters must stay within the grid.
        let ops = [
            "a",
            "中",
            "👩‍🔧",
            "\u{301}",
            "\r",
            "\n",
            "\t",
            "\x1b[65535X",
            "\x1b[65535;65535H",
            "\x1b[65535P",
            "\x1b[65535@",
            "\x1b[65535M",
            "\x1b[65535T",
            "\x1b[65535S",
            "\x1b[65535L",
            "\x1b[?69h",
            "\x1b[2;9s",
            "\x1b[1;2r",
            "\x1b[;H",
            "\x1b[?6h",
            "\x1b[?6l",
            "\x1b[?7l",
            "\x1b[?7h",
            "\x1b[?1049h",
            "\x1b[?1049l",
            "\x1b[6n",
            "\x1b7",
            "\x1b8",
            "\x1bc",
        ];
        let mut state = 7_u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            ops[(state >> 8) as usize % ops.len()]
        };
        for (rows, cols) in [(1, 2), (2, 3), (4, 9)] {
            let (mut whole, mut split) = (grid(rows, cols), grid(rows, cols));
            for _ in 0..100 {
                let body: String = (0..32).map(|_| next()).collect();
                let replies = whole.feed(body.as_bytes());
                let fragmented: String = body.as_bytes().chunks(1).map(|b| split.feed(b)).collect();
                assert_eq!(replies, fragmented, "{body:?}");
                assert_eq!(whole.screen(), split.screen(), "{body:?}");
                let point = whole.term.grid().cursor.point;
                assert!((0..rows as i32).contains(&point.line.0));
                assert!(point.column.0 < cols as usize);
                assert_eq!(point, split.term.grid().cursor.point);
            }
        }
    }

    #[test]
    fn scrolling_margins_are_local_to_each_screen() {
        let mut t = term();
        t.feed(b"a\r\nb\r\nc\x1b[2;3r\x1b[?1049hA\r\nB\r\nC\x1b[S");
        assert_eq!(t.screen(), "B\nC\n");
        t.feed(b"\x1b[1;2r\x1b[?1049l\x1b[S");
        assert_eq!(t.screen(), "a\nc\n");
        assert_eq!(t.feed(b"\x1bP$qr\x1b\\"), "\x1bP1$r2;3r\x1b\\");
        // Position C below the alternate scroll region without a line feed
        // that would itself scroll the region.
        t.feed(b"\x1b[?1049hA\r\nB\x1b[3;1HC\x1b[S");
        assert_eq!(t.screen(), "B\n\nC");
    }

    #[test]
    fn rectangular_scroll_preserves_side_columns_and_clamps_edits() {
        let mut t = term();
        t.feed(b"1-aaa-x\r\n2-bbb-y\r\n3-ccc-z\x1b[?69h\x1b[3;5s\x1b[?6h");
        assert_eq!(t.feed(b"\x1b[6n\x1b[H\x1b[6n"), "\x1b[1;1R\x1b[1;3R");
        t.feed(b"\x1b[S");
        assert_eq!(t.screen(), "1-bbb-x\n2-ccc-y\n3-   -z");
        t.feed(b"\x1b[T\x1b[2;2H\x1b[99P\x1b[3;1H\x1b[@");
        assert_eq!(t.screen(), "1-   -x\n2-b  -y\n3- cc-z");
        assert_eq!(
            t.feed(b"\x1b[999C\x1b[6n\x1b[999D\x1b[6n"),
            "\x1b[3;5R\x1b[3;3R"
        );
    }

    #[test]
    fn cursor_appearance_survives_screen_switches_and_restores() {
        for (save, restore) in [
            ("\x1b7", "\x1b8"),
            ("\x1b[?1047h", "\x1b[?1047l"),
            ("\x1b[?1048h", "\x1b[?1048l"),
            ("\x1b[?1049h", "\x1b[?1049l"),
        ] {
            let mut t = term();
            t.feed(b"abc\x1b[6 q");
            t.feed(format!("{save}\x1b[?25l\x1b[3 qx").as_bytes());
            assert!(t.cursor(Instant::now()).is_none());
            t.feed(restore.as_bytes());
            assert_eq!(
                t.feed(b"\x1bP$q q\x1b\\\x1b[6n"),
                "\x1bP1$r6 q\x1b\\\x1b[1;4R"
            );
            assert_eq!(t.cursor(Instant::now()).unwrap().shape, CursorShape::Beam);
        }
        let mut t = term();
        t.feed(b"abc\x1b7def\x1b[?1047h\x1b[?1047l\x1b8!");
        assert_eq!(t.screen(), "abc!ef\n\n");
    }

    #[test]
    fn cursor_queries_and_text_observe_in_progress_synchronized_updates() {
        let mut t = term();
        assert_eq!(t.feed(b"\x1b[?2026h\x1b[?2026$p"), "\x1b[?2026;1$y");
        assert_eq!(t.feed(b"abc\x1b[6n"), "\x1b[1;4R");
        assert_eq!(t.screen(), "abc\n\n");
        // A combined reset must not leave later output buffered.
        let bytes = "\x1b[?2026h\x1b[2;3H👩‍💻\x1b[6n\x1b[?2026;25l\x1b[?2026$p!";
        let replies: String = bytes.as_bytes().chunks(2).map(|b| t.feed(b)).collect();
        assert_eq!(replies, "\x1b[2;5R\x1b[?2026;2$y");
        assert_eq!(t.current_line(), "  👩‍💻!");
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
    fn device_and_cursor_queries_reply_at_the_point_of_the_request() {
        let mut t = term();
        assert_eq!(
            t.feed(b"\x1b[c\x1b[0c\x1b[>c\x1b[1c\x1b[=c\x1bZ"),
            "\x1b[?62;1;6;22c\x1b[?62;1;6;22c\x1b[>1;10;0c"
        );
        assert_eq!(
            t.feed(b"\x1b[2;3H\x1b[?6nxy\x1b[6n\x1b[14;2t\x1b[14;0t"),
            "\x1b[?2;3R\x1b[2;5R\x1b[4;72;120t"
        );
        // A single-byte ST can also appear at a read boundary.
        assert_eq!(t.feed(b"\x1bP$qm\x9c"), "\x1bP1$r0m\x1b\\");
        assert_eq!(t.feed(b"a\x1b[6n"), "\x1b[2;6R");
    }

    #[test]
    fn mode_queries_track_defaults_changes_and_reset() {
        let mut t = term();
        assert_eq!(
            t.feed(b"\x1b[?25$p\x1b[?1047$p\x1b[?2026$p\x1b[4$p\x1b[20$p"),
            "\x1b[?25;1$y\x1b[?1047;2$y\x1b[?2026;0$y\x1b[4;0$y\x1b[20;2$y"
        );
        assert_eq!(
            t.feed(b"\x1b[?25l\x1b[?25$p\x1b[?2048h\x1b[?2048$p\x1b[?2048l\x1b[?2048$p"),
            "\x1b[?25;2$y\x1b[48;3;10;0;0t\x1b[?2048;1$y\x1b[?2048;2$y"
        );
        assert_eq!(
            t.feed(b"\x1b[4 q\x1b[?12h\x1bP$q q\x1b\\\x1b[?12$p"),
            "\x1bP1$r4 q\x1b\\\x1b[?12;1$y"
        );
        assert_eq!(
            t.feed(b"\x1bc\x1b[?2048$p\x1b[?25$p"),
            "\x1b[?2048;0$y\x1b[?25;1$y"
        );
    }

    #[test]
    fn startup_queries_precede_the_tape_theme_even_without_a_resize() {
        let layout = term().layout;
        let mut t = Terminal::startup(layout, false);
        let query = b"\x1b]11;?\x1b\\\x1b]4;1;?\x07\x1b[14t\x1b[16t\x1b[18t";
        assert_eq!(
            t.feed(query),
            "\x1b]11;rgb:0000/0000/0000\x07\x1b]4;1;rgb:8080/0000/0000\x1b\\\x1b[8;3;10t"
        );
        t.feed(b"\x1b]4;1;#123;42;#abc\x07\x1b]10;#456\x07\x1b[3g");
        assert_eq!(t.feed(b"\x1b[?2048h"), "\x1b[48;3;10;0;0t");
        assert_eq!(
            t.finish_startup(layout, Theme::default()),
            "\x1b[48;3;10;0;0t"
        );
        assert_eq!(
            t.feed(query),
            "\x1b]11;rgb:1717/1717/1717\x07\x1b]4;1;rgb:d7d7/4e4e/6f6f\x1b\\\x1b[4;72;120t\x1b[6;24;12t\x1b[8;3;10t"
        );
        assert_eq!(
            t.feed(b"\x1b]4;42;?\x07\x1b]10;?\x07\t\x1b[6n"),
            "\x1b]4;42;rgb:aaaa/bbbb/cccc\x1b\\\x1b]10;rgb:4444/5555/6666\x07\x1b[1;9R"
        );
    }

    #[test]
    fn startup_resize_clips_the_banner_and_resets_the_scroll_region() {
        let mut t = term();
        t.feed(b"top-line\r\nmiddle\r\nbottom\x1b[2;3r\x1b[3;7H");
        assert_eq!(t.feed(b"\x1b[?2048h"), "\x1b[48;3;10;0;0t");
        let resized = t.finish_startup(
            Layout {
                rows: 2,
                cols: 5,
                ..t.layout
            },
            Theme::default(),
        );
        assert_eq!(resized, "\x1b[48;2;5;0;0t");
        assert_eq!(t.screen(), "top-l\nmiddl");
        assert_eq!(
            t.feed(b"\x1b[6n\x1bP$qr\x1b\\"),
            "\x1b[2;5R\x1bP1$r1;2r\x1b\\"
        );
        t.scroll(1);
        assert_eq!(t.screen(), "top-l\nmiddl");
    }

    #[test]
    fn alternate_screen_and_saved_cursor_follow_dec_modes() {
        let mut t = term();
        assert_eq!(t.feed(b"abc\x1b[?1048hdef\x1b[?1048l\x1b[6n"), "\x1b[1;4R");
        for mode in [1047, 1049] {
            let enter = format!("\x1b[?{mode}h\x1b[6nalt");
            assert_eq!(t.feed(enter.as_bytes()), "\x1b[1;1R");
            assert_eq!(t.screen(), "alt\n\n");
            let exit = format!("\x1b[?{mode}l\x1b[6n");
            assert_eq!(t.feed(exit.as_bytes()), "\x1b[1;4R");
            assert_eq!(t.screen(), "abcdef\n\n");
        }
    }

    #[test]
    fn osc_colors_preserve_order_and_use_the_vhs_terminators() {
        let bytes = b"\x1b]4;1;?;1;#abc;1;?\x07\x1b]104;1\x1b\\\x1b]4;1;?\x1b\\\
                      \x1b]10;#abc\x07\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]10;?;?\x07";
        let expected = concat!(
            "\x1b]4;1;rgb:d7d7/4e4e/6f6f\x1b\\",
            "\x1b]4;1;rgb:aaaa/bbbb/cccc\x1b\\",
            "\x1b]4;1;rgb:d7d7/4e4e/6f6f\x1b\\",
            "\x1b]10;rgb:aaaa/bbbb/cccc\x07",
            "\x1b]11;rgb:1717/1717/1717\x07"
        );
        for n in [1, 3, 17, bytes.len()] {
            let mut t = term();
            let replies: String = bytes.chunks(n).map(|buf| t.feed(buf)).collect();
            assert_eq!(replies, expected, "chunk size {n}");
            assert_eq!(
                t.snapshot(None, Instant::now())
                    .unwrap()
                    .colors
                    .indexed(256),
                [170, 187, 204]
            );
            assert_eq!(
                t.feed(b"\x1b]4;13;rgb:abcd/0102/23;13;?\x07"),
                "\x1b]4;13;rgb:abab/0101/2323\x1b\\"
            );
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
