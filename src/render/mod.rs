pub mod canvas;
pub mod fonts;
mod symbols;
mod window;

use std::sync::Arc;

use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::vte::ansi::CursorShape;
use anyhow::Result;

use crate::config::Settings;
use crate::layout::{CellSize, Layout};
use crate::terminal::Snapshot;
use crate::theme::{Rgb8, Theme};
use canvas::{Canvas, opaque};
use fonts::Fonts;

/// Text and cursor have the original VHS frame dimensions. The composed
/// canvas additionally contains the padding, title bar and outer margin.
pub struct Renderer {
    pub text: Canvas,
    pub cursor: Canvas,
    pub composed: Canvas,
    layout: Layout,
    clip: window::Clip,
    fonts: Fonts,
    previous: Option<Arc<Snapshot>>,
}

impl Renderer {
    pub fn new(settings: &Settings, layout: Layout, fonts: Fonts) -> Result<Self> {
        let (w, h) = (layout.content_width(), layout.content_height());
        let (composed, clip) = window::background(settings, layout)?;
        Ok(Self {
            composed,
            clip,
            text: Canvas::new(w, h, [0; 4]),
            cursor: Canvas::new(w, h, [0; 4]),
            layout,
            fonts,
            previous: None,
        })
    }

    pub fn draw(&mut self, frame: &Arc<Snapshot>) {
        let layout = self.layout;
        let (x0, y0) = layout.origin();
        let cell = layout.cell;
        let (w, h) = (cell.w, cell.h);
        let colors = &frame.colors;
        let previous = self.previous.as_deref();
        if previous.is_some_and(|p| std::ptr::eq(p, frame.as_ref())) {
            return;
        }
        let same_text = previous.is_some_and(|p| {
            Arc::ptr_eq(&p.colors, colors)
                && p.rows
                    .iter()
                    .zip(&frame.rows)
                    .all(|(a, b)| Arc::ptr_eq(a, b))
        });
        if !same_text {
            self.text.pixels.fill(opaque(colors.background()));
            for (row, cells) in frame.rows.iter().enumerate() {
                let y = y0 + row as i32 * h as i32;
                let mut x = x0;
                // Common case: one continuous background for the whole line.
                for run in cells.chunk_by(|a, b| {
                    a.bg == b.bg
                        && !(a.flags | b.flags)
                            .intersects(Flags::INVERSE | Flags::WIDE_CHAR | Flags::WIDE_CHAR_SPACER)
                }) {
                    let c = &run[0];
                    let span = run.len() as u32 * w;
                    if !c.flags.contains(Flags::WIDE_CHAR_SPACER) {
                        let (_, bg) = colors_for(c, colors);
                        if bg != colors.background() {
                            self.text.rect(x, y, cell_width(c, span), h, bg);
                        }
                    }
                    x += span as i32;
                }
            }
            // Complete backgrounds first so italic glyphs can overhang.
            for (row, cells) in frame.rows.iter().enumerate() {
                let y = y0 + row as i32 * h as i32;
                for (col, c) in cells.iter().enumerate() {
                    if c.flags.contains(Flags::WIDE_CHAR_SPACER)
                        || (c.c == ' '
                            && c.extra.is_none()
                            && !c.flags.intersects(
                                Flags::ALL_UNDERLINES
                                    | Flags::STRIKEOUT
                                    | crate::terminal::OVERLINE,
                            ))
                    {
                        continue;
                    }
                    let x = x0 + col as i32 * w as i32;
                    let (fg, _) = colors_for(c, colors);
                    draw_glyph(&mut self.text, &mut self.fonts, c, cell, x, y, fg);
                    decorations(&mut self.text, c, cell, x, y, fg, colors);
                }
            }
        }
        self.cursor.pixels.fill([0; 4]);
        if let Some(cur) = frame.cursor
            && let Some(c) = frame.rows.get(cur.y).and_then(|row| row.get(cur.x))
        {
            let x = x0 + cur.x as i32 * w as i32;
            let y = y0 + cur.y as i32 * h as i32;
            let fg = colors.cursor();
            let width = cell_width(c, w);
            let stroke = cell.stroke.min(h).min(width);
            match cur.shape {
                CursorShape::Beam => self.cursor.rect(x, y, stroke, h, fg),
                CursorShape::Underline => {
                    self.cursor
                        .rect(x, y + (h - stroke) as i32, width, stroke, fg)
                }
                CursorShape::Block | CursorShape::HollowBlock => {
                    self.cursor.rect(x, y, width, h, fg);
                    draw_glyph(
                        &mut self.cursor,
                        &mut self.fonts,
                        c,
                        cell,
                        x,
                        y,
                        colors.accent,
                    );
                }
                CursorShape::Hidden => {}
            }
        }
        let offset = layout.inset as usize;
        let cursor_y = frame.cursor.map(|cur| y0 as u32 + cur.y as u32 * h);
        for y in 0..self.text.height {
            let row = self.composed.row_mut(y + layout.inset + layout.bar);
            let start = self.clip.skip[y as usize];
            let end = self.text.width as usize - start;
            if start >= end {
                continue;
            }
            let dest = &mut row[offset + start..offset + end];
            dest.copy_from_slice(&self.text.row_mut(y)[start..end]);
            if cursor_y.is_some_and(|top| (top..top + h).contains(&y)) {
                for (target, &overlay) in dest.iter_mut().zip(&self.cursor.row_mut(y)[start..end]) {
                    if overlay[3] != 0 {
                        *target = overlay;
                    }
                }
            }
        }
        self.clip.smooth(&mut self.composed);
        self.previous = Some(frame.clone());
    }
}

fn colors_for(c: &Cell, colors: &Theme) -> (Rgb8, Rgb8) {
    let mut fg = colors.resolve(c.fg, c.flags.contains(Flags::BOLD));
    let mut bg = colors.resolve(c.bg, false);
    if c.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    if c.flags.contains(Flags::DIM) {
        fg = std::array::from_fn(|i| ((u16::from(fg[i]) + u16::from(bg[i])) / 2) as u8);
    }
    (fg, bg)
}

fn cell_width(c: &Cell, width: u32) -> u32 {
    if c.flags.contains(Flags::WIDE_CHAR) {
        width * 2
    } else {
        width
    }
}

fn draw_glyph(
    dst: &mut Canvas,
    fonts: &mut Fonts,
    c: &Cell,
    cell: CellSize,
    x: i32,
    y: i32,
    fg: Rgb8,
) {
    if c.flags.contains(Flags::HIDDEN) || c.c == ' ' && c.zerowidth().is_none() {
        return;
    }
    if symbols::symbol(dst, c.c, (x, y), (cell_width(c, cell.w), cell.h), fg) {
        return;
    }
    let glyphs = fonts.glyphs(
        c.c,
        c.zerowidth().unwrap_or_default(),
        c.flags.contains(Flags::BOLD),
        c.flags.contains(Flags::ITALIC),
        c.flags.contains(Flags::WIDE_CHAR),
        cell,
    );
    if glyphs.is_empty() && c.c != ' ' && c.c != '\u{feff}' {
        // Missing glyph, keep its advance visible even on a minimal system.
        let (w, h) = (cell.w.saturating_sub(4), cell.h.saturating_sub(6));
        dst.rect(x + 2, y + 3, w, 1, fg);
        dst.rect(x + 2, y + 3, 1, h, fg);
        dst.rect(x + 2, y + 2 + h as i32, w, 1, fg);
        dst.rect(x + 1 + w as i32, y + 3, 1, h, fg);
    }
    for glyph in glyphs {
        dst.glyph(x + glyph.x, y + glyph.y, &glyph.image, fg);
    }
}

fn decorations(
    dst: &mut Canvas,
    c: &Cell,
    cell: CellSize,
    x: i32,
    y: i32,
    fg: Rgb8,
    colors: &Theme,
) {
    let width = cell_width(c, cell.w);
    let stroke = cell.stroke.min(cell.h);
    if c.flags.contains(crate::terminal::OVERLINE) {
        dst.rect(x, y + cell.top, width, stroke, fg);
    }
    if c.flags.contains(Flags::STRIKEOUT) {
        dst.rect(
            x,
            y + cell.top + (cell.baseline - cell.top) * 2 / 3,
            width,
            stroke,
            fg,
        );
    }
    let link = c.hyperlink().is_some();
    if !link && !c.flags.intersects(Flags::ALL_UNDERLINES) {
        return;
    }
    let ul = c
        .underline_color()
        .map_or(fg, |color| colors.resolve(color, false));
    let bottom = y + (cell.h - stroke) as i32;
    let uy = bottom.min(y + cell.baseline + stroke as i32);
    if link || c.flags.contains(Flags::DASHED_UNDERLINE) {
        dst.rect(x, uy, width * 6 / 10, stroke, ul);
        dst.rect(
            x + (width * 9 / 10) as i32,
            uy,
            width - width * 9 / 10,
            stroke,
            ul,
        );
    } else if c.flags.contains(Flags::DOTTED_UNDERLINE) {
        for dx in (0..width).step_by(2 * stroke as usize) {
            dst.rect(x + dx as i32, uy, stroke.min(width - dx), stroke, ul);
        }
    } else if c.flags.contains(Flags::UNDERCURL) {
        for dx in 0..width {
            let dy = (std::f32::consts::TAU * dx as f32 / cell.w as f32).sin() * stroke as f32;
            dst.rect(
                x + dx as i32,
                (uy + dy.round() as i32).min(bottom),
                1,
                stroke,
                ul,
            );
        }
    } else {
        dst.rect(x, uy, width, stroke, ul);
        if c.flags.contains(Flags::DOUBLE_UNDERLINE) {
            dst.rect(x, (uy + (2 * stroke) as i32).min(bottom), width, stroke, ul);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::terminal::Terminal;
    use std::time::Instant;

    #[test]
    fn image_margin_and_corners_clip_both_layers_without_padding() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("margin.png");
        let mut image = Canvas::new(2, 2, opaque([8, 9, 10]));
        image.pixels[3] = opaque([120, 30, 20]);
        image.png(std::fs::File::create(&path).unwrap()).unwrap();
        let s = Settings {
            width: Some(310),
            height: Some(160),
            margin: 10,
            margin_fill: path.to_string_lossy().into(),
            radius: 22,
            padding: 0,
            ..Settings::default()
        };
        let (fonts, cell) = Fonts::new(&s).unwrap();
        let layout = Layout::new(&s, cell).unwrap();
        let mut r = Renderer::new(&s, layout, fonts).unwrap();
        let mut term = Terminal::new(layout, s.theme.clone(), false);
        for bytes in [b"".as_slice(), b"\x1b[44m\x1b[2J", b"\x1b[2;5Htest"] {
            term.feed(bytes);
            r.draw(&Arc::new(term.snapshot(None, Instant::now()).unwrap()));
            assert_eq!(r.composed.pixels[0], [8, 9, 10, 255]);
            assert_eq!(r.composed.pixels[10 * 310 + 10], [8, 9, 10, 255]);
            assert_eq!(r.composed.pixels[149 * 310 + 299], [120, 30, 20, 255]);
            assert_eq!(
                r.composed.pixels[10 * 310 + 170],
                opaque(s.theme.background())
            );
        }
    }

    #[test]
    fn ansi_colors_blocks_underline_and_cursor() {
        let s = Settings {
            columns: Some(12),
            rows: Some(3),
            font_size: 20,
            padding: 4,
            ..Settings::default()
        };
        let (fonts, cell) = Fonts::new(&s).unwrap();
        let layout = Layout::new(&s, cell).unwrap();
        let mut term = Terminal::new(layout, s.theme.clone(), false);
        let mut r = Renderer::new(&s, layout, fonts).unwrap();
        term.feed(
            "\x1b[1;31m█\x1b[0;38;5;46m█\x1b[38;2;33;44;55m█\x1b[0;7m \x1b[0;4m \x1b[m".as_bytes(),
        );
        r.draw(&Arc::new(term.snapshot(None, Instant::now()).unwrap()));
        let (x, y) = layout.origin();
        let sample = |n: u32, dy: u32| {
            ((y as u32 + dy) * r.text.width + x as u32 + cell.w * n + cell.w / 2) as usize
        };
        for (i, color) in [
            s.theme.indexed(9),
            [0, 255, 0],
            [33, 44, 55],
            s.theme.indexed(256),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(r.text.pixels[sample(i as u32, cell.h / 2)], opaque(color));
        }
        assert!((0..cell.h).any(|dy| r.text.pixels[sample(4, dy)] == opaque(s.theme.indexed(256))));
        assert_eq!(
            r.cursor.pixels[sample(5, cell.h / 2)],
            opaque(s.theme.cursor())
        );
        assert_eq!(r.cursor.pixels[sample(3, cell.h / 2)], [0; 4]);
        term.feed(b"\x1b[?25l");
        r.draw(&Arc::new(term.snapshot(None, Instant::now()).unwrap()));
        assert!(r.cursor.pixels.iter().all(|p| p[3] == 0));
    }
}
