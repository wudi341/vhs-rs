//! Small extensions to the Alacritty grid. Observe completed VT sequences
//! with vte so a split escape or an OSC payload cannot be mistaken for text.
use std::collections::BTreeMap;
use std::fmt::Write;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::{Term, TermMode, cell::Flags};
use alacritty_terminal::vte::{
    Params, Parser, Perform,
    ansi::{CursorShape, Handler},
};
use swash::text::Codepoint;

use super::Processor;
use super::palette::Palette;
use crate::{layout::Layout, theme::Theme};

// Alacritty 0.26 leaves bit 15 of the rendition flags unused. Keeping the
// attribute in the cell preserves it through erase, scroll and screen swaps.
pub const OVERLINE: Flags = Flags::from_bits_retain(1 << 15);

#[derive(Default)]
pub(super) struct Extensions {
    parser: Parser,
    listener: Listener,
    region: [Option<(u16, u16)>; 2],
    partial: Vec<u8>,
}

#[derive(Default)]
struct Listener {
    request: Option<Request>,
    dcs: Option<Vec<u8>>,
    printed: Option<char>,
    // VHS remembers the state of explicitly set modes, even when the
    // terminal backend has no built-in behavior for that mode.
    modes: BTreeMap<(bool, u16), bool>,
}

enum Request {
    Reply(&'static str),
    Position(bool),
    Geometry(u16),
    Palette(Palette),
    ModeReport(bool, u16),
    PrivateModes(Vec<u16>, bool),
    Status(Vec<u8>),
    Region(u16, u16),
    Reset,
    Overline(bool),
}

impl Perform for Listener {
    fn print(&mut self, c: char) {
        if !c.is_ascii() {
            self.printed = Some(c);
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], ignore: bool, byte: u8) {
        if !ignore && intermediates.is_empty() && byte == b'c' {
            self.modes.clear();
            self.request = Some(Request::Reset);
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
        self.request = Palette::parse(params).map(Request::Palette);
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }
        let mut items = params.iter();
        let first = params.iter().next().map_or(0, |p| p[0]);
        match (action, intermediates) {
            ('c', []) if first == 0 => self.request = Some(Request::Reply("\x1b[?62;1;6;22c")),
            ('c', b">") if first == 0 => self.request = Some(Request::Reply("\x1b[>1;10;0c")),
            ('n', []) if first == 5 => self.request = Some(Request::Reply("\x1b[0n")),
            ('n', [] | b"?") if first == 6 => {
                self.request = Some(Request::Position(!intermediates.is_empty()));
            }
            ('t', []) if matches!(first, 14 | 16 | 18) => {
                if first != 14 || items.nth(1) != Some(&[2][..]) {
                    self.request = Some(Request::Geometry(first));
                }
            }
            ('p', b"$" | b"?$") if first != 0 => {
                self.request = Some(Request::ModeReport(intermediates == b"?$", first));
            }
            ('h' | 'l', [] | b"?") => {
                let private = intermediates == b"?";
                let enable = action == 'h';
                let mut extra = Vec::new();
                for param in items {
                    let n = param[0];
                    self.modes.insert((private, n), enable);
                    if private && matches!(n, 12 | 1047..=1049 | 2048) {
                        extra.push(n);
                    }
                }
                if !extra.is_empty() {
                    self.request = Some(Request::PrivateModes(extra, enable));
                }
            }
            ('r', []) => {
                let top = items.next().map_or(1, |p| p[0].max(1));
                let bottom = items.next().map_or(0, |p| p[0]);
                self.request = Some(Request::Region(top, bottom));
            }
            ('m', []) => {
                while let Some(param) = items.next() {
                    match param {
                        [53] => self.request = Some(Request::Overline(true)),
                        [55] => self.request = Some(Request::Overline(false)),
                        [0] => self.request = None,
                        // Color values are not attributes.
                        [38 | 48 | 58] => match items.next() {
                            Some([5]) => {
                                items.next();
                            }
                            Some([2]) => {
                                items.nth(2);
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn hook(&mut self, _: &Params, intermediates: &[u8], ignore: bool, action: char) {
        self.dcs = (!ignore && intermediates == b"$" && action == 'q').then(Vec::new);
    }

    fn put(&mut self, b: u8) {
        if let Some(data) = &mut self.dcs
            && data.len() < 8
        {
            data.push(b);
        }
    }

    fn unhook(&mut self) {
        if let Some(data) = self.dcs.take() {
            self.request = Some(Request::Status(data));
        }
    }

    fn terminated(&self) -> bool {
        self.request.is_some()
    }
}

impl Extensions {
    pub(super) fn resized(&mut self, layout: Layout) -> String {
        self.region = [None; 2];
        if self.listener.modes.get(&(true, 2048)) == Some(&true) {
            resize_report(layout)
        } else {
            String::new()
        }
    }

    pub fn feed(
        &mut self,
        input: &[u8],
        processor: &mut Processor,
        term: &mut Term<VoidListener>,
        theme: &Theme,
        layout: Layout,
    ) -> String {
        let mut replies = String::new();
        // Only the last (possibly incomplete) scalar is carried between reads.
        let mut input = input;
        let mut joined;
        if !self.partial.is_empty() {
            joined = std::mem::take(&mut self.partial);
            joined.extend_from_slice(input);
            input = &joined;
        }
        while !input.is_empty() {
            if input[0].is_ascii() {
                let stop = input
                    .iter()
                    .position(|b| !b.is_ascii())
                    .unwrap_or(input.len());
                // Split at control sequences without rescanning the remaining
                // ASCII run for every cursor movement in a TUI redraw.
                let (mut ascii, rest) = input.split_at(stop);
                while !ascii.is_empty() {
                    let len = self
                        .parser
                        .advance_until_terminated(&mut self.listener, ascii);
                    self.dispatch(&ascii[..len], processor, term, theme, layout, &mut replies);
                    ascii = &ascii[len..];
                }
                input = rest;
                continue;
            }
            let width = match input[0] {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => 1,
            };
            let len = 1 + input[1..]
                .iter()
                .take(width - 1)
                .take_while(|&&b| b & 0xc0 == 0x80)
                .count();
            if len < width && len == input.len() {
                self.partial.extend_from_slice(input);
                break;
            }
            let bytes = &input[..len];
            self.parser.advance(&mut self.listener, bytes);
            let merged = self
                .listener
                .printed
                .take()
                .is_some_and(|c| extend_emoji(term, c));
            if !merged {
                // A raw C1 ST (0x9c) can also complete a DCS response.
                self.dispatch(bytes, processor, term, theme, layout, &mut replies);
            }
            input = &input[len..];
        }
        replies
    }

    // Resolve queries at the sequence boundary, before another command
    // from the same PTY read can change the state being queried.
    fn dispatch(
        &mut self,
        bytes: &[u8],
        processor: &mut Processor,
        term: &mut Term<VoidListener>,
        theme: &Theme,
        layout: Layout,
        replies: &mut String,
    ) {
        let Some(request) = self.listener.request.take() else {
            processor.advance(term, bytes);
            return;
        };
        // For these two commands we also need the state immediately before
        // the final byte triggers the terminal backend's own handler.
        let split = matches!(request, Request::Palette(_) | Request::PrivateModes(..));
        let (first, last) = bytes.split_at(bytes.len() - usize::from(split));
        processor.advance(term, first);
        let alt = term.mode().contains(TermMode::ALT_SCREEN);
        let index = usize::from(alt);
        match request {
            Request::Reply(s) => replies.push_str(s),
            Request::Position(private) => {
                let pos = term.grid().cursor.point;
                let prefix = if private { "?" } else { "" };
                write!(
                    replies,
                    "\x1b[{prefix}{};{}R",
                    pos.line.0 + 1,
                    pos.column.0 + 1
                )
                .unwrap();
            }
            Request::Geometry(n) => {
                let (h, w) = (layout.cell.h, layout.cell.w);
                let (rows, cols) = (u32::from(layout.rows), u32::from(layout.cols));
                match n {
                    14 => write!(replies, "\x1b[4;{};{}t", rows * h, cols * w),
                    16 => write!(replies, "\x1b[6;{h};{w}t"),
                    _ => write!(replies, "\x1b[8;{rows};{cols}t"),
                }
                .unwrap();
            }
            Request::ModeReport(private, n) => {
                let prefix = if private { "?" } else { "" };
                let state = match self.listener.modes.get(&(private, n)) {
                    Some(true) => 1,
                    Some(false) => 2,
                    None => match (private, n) {
                        (true, 7 | 25) => 1,
                        (true, 1 | 6 | 9 | 66 | 69 | 1000..=1004 | 1006 | 1047..=1049 | 2004)
                        | (false, 20) => 2,
                        _ => 0,
                    },
                };
                write!(replies, "\x1b[{prefix}{n};{state}$y").unwrap();
            }
            Request::Palette(ops) => {
                let previous = *term.colors();
                processor.advance(term, last);
                ops.apply(previous, term, theme, replies);
            }
            Request::PrivateModes(modes, enable) => {
                let style = term.cursor_style();
                processor.advance(term, last);
                for n in modes {
                    match n {
                        // DEC mode 12 is tracked independently from DECSCUSR.
                        12 => term.set_cursor_style(Some(style)),
                        1047 if enable != term.mode().contains(TermMode::ALT_SCREEN) => {
                            term.swap_alt();
                            if enable {
                                term.goto(0, 0);
                            }
                        }
                        1048 if enable => term.save_cursor_position(),
                        1048 => term.restore_cursor_position(),
                        1049 if enable && !alt => term.goto(0, 0),
                        2048 if enable => replies.push_str(&resize_report(layout)),
                        _ => {}
                    }
                }
            }
            Request::Overline(on) => term.grid_mut().cursor.template.flags.set(OVERLINE, on),
            Request::Reset => self.region = [None; 2],
            Request::Region(top, bottom) => {
                let bottom = if bottom == 0 || bottom > layout.rows {
                    layout.rows
                } else {
                    bottom
                };
                if top < bottom {
                    self.region[index] = Some((top, bottom));
                }
            }
            Request::Status(data) => {
                let value = match data.as_slice() {
                    b"r" => {
                        let (top, bottom) = self.region[index].unwrap_or((1, layout.rows));
                        format!("1$r{top};{bottom}r")
                    }
                    b"m" => "1$r0m".into(),
                    b"\"q" => "1$r0\"q".into(),
                    b"\"p" => "1$r61;1\"p".into(),
                    b" q" => {
                        let style = term.cursor_style();
                        let n = match style.shape {
                            CursorShape::Underline => 4,
                            CursorShape::Beam => 6,
                            _ => 2,
                        };
                        format!("1$r{} q", n - u8::from(style.blinking))
                    }
                    _ => "0$r".into(),
                };
                write!(replies, "\x1bP{value}\x1b\\").unwrap();
            }
        }
    }
}

fn resize_report(layout: Layout) -> String {
    format!("\x1b[48;{};{};0;0t", layout.rows, layout.cols)
}

// A ZWJ sequence, a variation selector or a skin tone belongs to the
// preceding glyph. The grid normally advances for each nonzero-width scalar.
fn extend_emoji(term: &mut Term<VoidListener>, c: char) -> bool {
    if !c.is_emoji() && c != '\u{fe0f}' {
        return false;
    }
    let grid = term.grid_mut();
    let point = grid.cursor.point;
    let mut col = point.column;
    if !grid.cursor.input_needs_wrap {
        if col.0 == 0 {
            return false;
        }
        col.0 -= 1;
    }
    if grid[point.line][col]
        .flags
        .contains(Flags::WIDE_CHAR_SPACER)
    {
        col.0 = col.saturating_sub(1);
    }
    let preceding = &mut grid[point.line][col];
    if !preceding.c.is_emoji() {
        return false;
    }
    let marks = preceding.zerowidth().unwrap_or_default();
    let regional = |ch| ('🇦'..='🇿').contains(&ch);
    let pair = regional(c) && regional(preceding.c) && marks.is_empty();
    if c != '\u{fe0f}' && !pair && !matches!(c, '🏻'..='🏿') && !marks.ends_with(&['\u{200d}'])
    {
        return false;
    }
    let widen = !preceding.flags.contains(Flags::WIDE_CHAR) && col.0 + 1 == point.column.0;
    preceding.push_zerowidth(c);
    if widen {
        term.input(' ');
        let row = &mut term.grid_mut()[point.line];
        row[col].flags.insert(Flags::WIDE_CHAR);
        row[Column(col.0 + 1)].flags.insert(Flags::WIDE_CHAR_SPACER);
    }
    true
}
