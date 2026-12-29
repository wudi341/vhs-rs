//! CVT's cursor and edit rules within DEC scrolling margins. Each screen
//! has its own rectangle. Coordinates here are zero-based and inclusive.
use alacritty_terminal::event::VoidListener;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{Handler, TabulationClearMode};

use crate::layout::Layout;

type Screen = Term<VoidListener>;

#[derive(Clone, Copy)]
pub(super) struct Margins {
    top: usize,
    bottom: usize,
    left: usize,
    right: usize,
}

impl Margins {
    pub fn full(layout: Layout) -> Self {
        Self {
            top: 0,
            bottom: usize::from(layout.rows) - 1,
            left: 0,
            right: usize::from(layout.cols) - 1,
        }
    }

    pub fn rows(self) -> (usize, usize) {
        (self.top + 1, self.bottom + 1)
    }

    pub fn reset_tabs(term: &mut Screen, layout: Layout) {
        let pos = term.grid().cursor.point.column;
        term.clear_tabs(TabulationClearMode::All);
        for col in (0..usize::from(layout.cols)).step_by(8) {
            term.grid_mut().cursor.point.column = Column(col);
            term.set_horizontal_tabstop();
        }
        term.grid_mut().cursor.point.column = pos;
    }

    /// Alacritty shares vertical margins between the grids. Changing them
    /// also homes its cursor, so restore the newly active grid's position.
    pub fn restore(self, term: &mut Screen) {
        let (top, bottom) = self.rows();
        let cursor = &term.grid().cursor;
        let (point, wrap) = (cursor.point, cursor.input_needs_wrap);
        term.set_scrolling_region(top, Some(bottom));
        let cursor = &mut term.grid_mut().cursor;
        cursor.point = point;
        cursor.input_needs_wrap = wrap;
    }

    fn contains(self, x: usize, y: usize) -> bool {
        (self.top..=self.bottom).contains(&y) && (self.left..=self.right).contains(&x)
    }

    fn place(self, term: &mut Screen, x: usize, y: usize) {
        let x = (self.left + x).min(self.right);
        let y = (self.top + y).min(self.bottom);
        let cursor = &mut term.grid_mut().cursor;
        cursor.point = Point::new(Line(y as i32), Column(x));
        cursor.input_needs_wrap = false;
    }

    fn carriage_return(self, term: &mut Screen, x: usize, y: usize) {
        let origin = term.mode().contains(TermMode::ORIGIN);
        let left = if origin || self.contains(x, y) {
            self.left
        } else {
            0
        };
        let y = if origin {
            (y + self.top).min(self.bottom)
        } else {
            y
        };
        let cursor = &mut term.grid_mut().cursor;
        cursor.point = Point::new(Line(y as i32), Column(left));
        cursor.input_needs_wrap = false;
    }

    /// Handle the controls where CVT and the backend have different cursor
    /// or scrolling semantics. Ordinary text and rendering stay in Alacritty.
    pub fn apply(&mut self, term: &mut Screen, layout: Layout, op: char, n: usize, m: usize) {
        let full = Self::full(layout);
        let origin = term.mode().contains(TermMode::ORIGIN);
        let relative = if origin { *self } else { full };
        let pos = term.grid().cursor.point;
        let (x, y) = (pos.column.0, pos.line.0 as usize);
        match op {
            'r' | 's' => {
                let max = if op == 'r' { full.bottom } else { full.right };
                let start = n.saturating_sub(1);
                let end = m.checked_sub(1).unwrap_or(max).min(max);
                if start >= end {
                    return;
                }
                if op == 'r' {
                    self.top = start;
                    self.bottom = end;
                    term.set_scrolling_region(start + 1, Some(end + 1));
                } else {
                    self.left = start;
                    self.right = end;
                }
                (if origin { *self } else { full }).place(term, 0, 0);
            }
            'A'..='F' => {
                // A relative move started outside the region may cross into it.
                let mut bounds = if (self.top..=self.bottom).contains(&y) {
                    *self
                } else {
                    full
                };
                if x < bounds.left {
                    bounds.left = 0;
                }
                if x > bounds.right {
                    bounds.right = full.right;
                }
                let (x, y) = match op {
                    'A' | 'F' => (x, y.saturating_sub(n).max(bounds.top)),
                    'B' | 'E' => (x, (y + n).min(bounds.bottom)),
                    'C' => ((x + n).min(bounds.right), y),
                    _ => (x.saturating_sub(n).max(bounds.left), y),
                };
                if matches!(op, 'E' | 'F') {
                    self.carriage_return(term, x, y);
                } else {
                    full.place(term, x, y);
                }
            }
            '\r' => self.carriage_return(term, x, y),
            'G' => full.place(term, n.saturating_sub(1), y),
            'f' => full.place(term, m.saturating_sub(1), n.saturating_sub(1)),
            'H' => relative.place(term, m.saturating_sub(1), n.saturating_sub(1)),
            '`' => relative.place(term, n.saturating_sub(1), y),
            'a' => relative.place(term, x + n, y),
            'd' => relative.place(term, x, n.saturating_sub(1)),
            'e' => relative.place(term, x, y + n),
            // CVT saves with CSI s, but only DECRC (ESC 8) or mode 1048
            // restores the cursor. CSI u is reserved for the keyboard protocol.
            'u' => (),
            'W' => Self::reset_tabs(term, layout),
            '\t' | 'I' => {
                // HT only moves the cursor. Writing a tab into a blank cell
                // would also put it into text snapshots and Wait patterns.
                term.move_forward_tabs(n as u16);
                let col = &mut term.grid_mut().cursor.point.column;
                col.0 = col.0.min(self.right);
            }
            'Z' => {
                for _ in 0..n {
                    let before = term.grid().cursor.point.column;
                    term.move_backward_tabs(1);
                    let col = &mut term.grid_mut().cursor.point.column;
                    if *col == before || col.0 <= relative.left {
                        *col = Column(relative.left);
                        break;
                    }
                }
            }
            'L' | 'M' | 'S' | 'T' if n > 0 => {
                let edit = matches!(op, 'L' | 'M');
                if edit && !self.contains(x, y) {
                    return;
                }
                let top = if edit { y } else { self.top };
                let count = n.min(self.bottom - top + 1);
                if self.left != 0 || self.right != full.right {
                    self.shift_rows(term, top, count, matches!(op, 'L' | 'T'));
                } else {
                    match op {
                        'L' => term.insert_blank_lines(count),
                        'M' => term.delete_lines(count),
                        'S' => term.scroll_up(count),
                        _ => term.scroll_down(count),
                    }
                }
                if edit {
                    // IL/DL use the margin-relative left edge in CVT.
                    self.place(term, 0, y);
                }
            }
            '@' | 'P' if self.contains(x, y) && n != 0 => {
                let blank = Cell::from(term.grid().cursor.template.bg);
                let cells = &mut term.grid_mut()[pos.line][..][x..=self.right];
                let len = cells.len();
                let count = n.min(len);
                if op == '@' {
                    cells.rotate_right(count);
                    cells[..count].fill(blank);
                } else {
                    cells.rotate_left(count);
                    cells[len - count..].fill(blank);
                }
            }
            'X' => {
                let blank = Cell::from(term.grid().cursor.template.bg);
                let row = &mut term.grid_mut()[pos.line][..];
                let mut end = (x + n.max(1)).min(row.len());
                let mut start = x;
                if start > 0 && row[start].flags.contains(Flags::WIDE_CHAR_SPACER) {
                    start -= 1;
                }
                if end < row.len() && row[end].flags.contains(Flags::WIDE_CHAR_SPACER) {
                    end += 1;
                }
                row[start..end].fill(blank);
                term.grid_mut().cursor.input_needs_wrap = false;
            }
            _ => (),
        }
    }

    // A rectangular scroll must leave the columns on either side intact.
    fn shift_rows(self, term: &mut Screen, top: usize, count: usize, down: bool) {
        let grid = term.grid_mut();
        let blank = Cell::from(grid.cursor.template.bg);
        for i in 0..=self.bottom - top {
            let y = if down { self.bottom - i } else { top + i };
            let src = if down {
                y.checked_sub(count)
            } else {
                Some(y + count)
            };
            let dst = Line(y as i32);
            if let Some(src) = src.filter(|y| (top..=self.bottom).contains(y)) {
                for x in self.left..=self.right {
                    let value = grid[Line(src as i32)][Column(x)].clone();
                    grid[dst][Column(x)] = value;
                }
            } else {
                grid[dst][..][self.left..=self.right].fill(blank.clone());
            }
        }
    }
}
