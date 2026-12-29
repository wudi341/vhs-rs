use std::path::Path;

use anyhow::Result;

use super::canvas::{Canvas, Pixel, opaque};
use crate::config::{Cancellation, Settings};
use crate::layout::Layout;
use crate::tape::Bar;
use crate::theme;

/// Fully masked pixels stay untouched during the layer copy. Only partially
/// covered pixels need blending with the original margin image on each frame.
pub struct Clip {
    pub skip: Vec<usize>,
    edge: Vec<(usize, Pixel, u8)>,
}

impl Clip {
    pub fn smooth(&self, output: &mut Canvas) {
        for &(index, original, opacity) in &self.edge {
            let current = &mut output.pixels[index];
            for c in 0..3 {
                current[c] = ((u16::from(current[c]) * u16::from(opacity)
                    + u16::from(original[c]) * u16::from(255 - opacity)
                    + 127)
                    / 255) as u8;
            }
        }
    }
}

pub fn background(s: &Settings, layout: Layout, cancel: &Cancellation) -> Result<(Canvas, Clip)> {
    let mut clip = Clip {
        skip: vec![0; layout.content_height() as usize],
        edge: Vec::new(),
    };
    let (width, height) = (layout.width, layout.height);
    let margin = s.margin();
    let mut base = match s.margin_fill.as_str() {
        "" => Canvas::new(width, height, opaque(s.theme.background())),
        fill if fill.starts_with('#') => Canvas::new(width, height, opaque(theme::hex(fill)?)),
        image => Canvas::background(Path::new(image), width, height, cancel)?,
    };
    let (w, h) = (width - 2 * margin, height - 2 * margin);
    let m = margin as i32;
    let radius = s.radius.min(w / 2).min(h / 2);
    base.rect(
        m,
        m + radius as i32,
        w,
        h - 2 * radius,
        s.theme.background(),
    );
    for dy in 0..radius {
        for y in [dy, h - 1 - dy] {
            base.rect(
                m + radius as i32,
                m + y as i32,
                w - 2 * radius,
                1,
                s.theme.background(),
            );
            for dx in 0..radius {
                let dist = ((radius - dx) as f32 - 0.5).hypot((radius - dy) as f32 - 0.5);
                let alpha = ((radius as f32 + 0.5 - dist).clamp(0., 1.) * 255.) as u8;
                for x in [dx, w - 1 - dx] {
                    let top = s.padding + layout.bar;
                    if y >= top && y < h - s.padding && dx >= s.padding {
                        let line = (y - top) as usize;
                        if alpha == 0 {
                            clip.skip[line] = (dx + 1 - s.padding) as usize;
                        } else if alpha < 255 {
                            let index = ((margin + y) * width + margin + x) as usize;
                            clip.edge.push((index, base.pixels[index], alpha));
                        }
                    }
                    base.blend(m + x as i32, m + y as i32, s.theme.background(), alpha);
                }
            }
        }
    }
    if layout.bar > 0 {
        let right = matches!(s.bar, Bar::ColorfulRight | Bar::RingsRight);
        let rings = matches!(s.bar, Bar::Rings | Bar::RingsRight);
        let r = (layout.bar / if rings { 5 } else { 6 }) as i32;
        let cy = (layout.bar / 2) as i32;
        let colors = if rings {
            [[0x33; 3]; 3]
        } else {
            [[0xff, 0x4f, 0x4d], [0xfe, 0xbb, 0], [0, 0xcc, 0x1d]]
        };
        for (i, color) in colors.into_iter().enumerate() {
            let offset = cy + i as i32 * (r * 2 + (layout.bar / 6) as i32);
            let cx = if right { w as i32 - offset } else { offset };
            // A large title bar can put whole buttons outside a narrow
            // window. Clip before rasterizing, even for a partially visible rim.
            let start = (-r).max(-cx);
            let end = r.min(w as i32 - cx);
            if start >= end {
                continue;
            }
            for dy in -r..r {
                for dx in start..end {
                    let dist = (dx as f32 + 0.5).hypot(dy as f32 + 0.5);
                    let mut alpha = (r as f32 - dist).clamp(0., 1.);
                    if rings {
                        alpha *= (dist - (r * 4 / 5) as f32 + 1.).clamp(0., 1.);
                    }
                    base.blend(m + cx + dx, m + cy + dy, color, (alpha * 255.) as u8);
                }
            }
        }
    }
    Ok((base, clip))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_bar_matches_the_visible_part_of_a_wide_bar() {
        let mut s = Settings {
            padding: 0,
            height: Some(80),
            bar_size: 60,
            ..Settings::default()
        };
        let (_, cell) = crate::render::fonts::Fonts::new(&s).unwrap();
        let draw = |s: &Settings| {
            background(s, Layout::new(s, cell).unwrap(), &Cancellation::default())
                .unwrap()
                .0
        };
        for bar in [Bar::Rings, Bar::ColorfulRight] {
            s.bar = bar;
            s.width = Some(160);
            let mut full = draw(&s);
            s.width = Some(28);
            let mut narrow = draw(&s);
            let left = if bar == Bar::Rings { 0 } else { 160 - 28 };
            for y in 0..80 {
                assert_eq!(narrow.row_mut(y), &full.row_mut(y)[left..left + 28]);
            }
        }

        s.bar_size = 65000;
        s.height = Some(65008);
        s.width = Some(4);
        assert!(
            draw(&s)
                .pixels
                .iter()
                .all(|&p| p == opaque(s.theme.background()))
        );
    }
}
