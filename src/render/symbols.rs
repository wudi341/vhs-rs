//! Box edges and fractional blocks are terminal geometry. Drawing them in
//! cell coordinates avoids hairline gaps at non-default tracking or line heights.
use super::canvas::Canvas;
use crate::theme::Rgb8;

// Four nibbles, clockwise from the top: absent, light, heavy, double.
#[rustfmt::skip]
const EDGES: [u16; 128] = [
    0x0101, 0x0202, 0x1010, 0x2020, 0x0101, 0x0202, 0x1010, 0x2020, // ─━│┃┄┅┆┇
    0x0101, 0x0202, 0x1010, 0x2020, 0x0110, 0x0210, 0x0120, 0x0220, // ┈┉┊┋┌┍┎┏
    0x0011, 0x0012, 0x0021, 0x0022, 0x1100, 0x1200, 0x2100, 0x2200, // ┐┑┒┓└┕┖┗
    0x1001, 0x1002, 0x2001, 0x2002, 0x1110, 0x1210, 0x2110, 0x1120, // ┘┙┚┛├┝┞┟
    0x2120, 0x2210, 0x1220, 0x2220, 0x1011, 0x1012, 0x2011, 0x1021, // ┠┡┢┣┤┥┦┧
    0x2021, 0x2012, 0x1022, 0x2022, 0x0111, 0x0112, 0x0211, 0x0212, // ┨┩┪┫┬┭┮┯
    0x0121, 0x0122, 0x0221, 0x0222, 0x1101, 0x1102, 0x1201, 0x1202, // ┰┱┲┳┴┵┶┷
    0x2101, 0x2102, 0x2201, 0x2202, 0x1111, 0x1112, 0x1211, 0x1212, // ┸┹┺┻┼┽┾┿
    0x2111, 0x1121, 0x2121, 0x2112, 0x2211, 0x1122, 0x1221, 0x2212, // ╀╁╂╃╄╅╆╇
    0x1222, 0x2122, 0x2221, 0x2222, 0x0101, 0x0202, 0x1010, 0x2020, // ╈╉╊╋╌╍╎╏
    0x0303, 0x3030, 0x0310, 0x0130, 0x0330, 0x0013, 0x0031, 0x0033, // ═║╒╓╔╕╖╗
    0x1300, 0x3100, 0x3300, 0x1003, 0x3001, 0x3003, 0x1310, 0x3130, // ╘╙╚╛╜╝╞╟
    0x3330, 0x1013, 0x3031, 0x3033, 0x0313, 0x0131, 0x0333, 0x1303, // ╠╡╢╣╤╥╦╧
    0x3101, 0x3303, 0x1313, 0x3131, 0x3333, 0x0110, 0x0011, 0x1001, // ╨╩╪╫╬╭╮╯
    0x1100, 0, 0, 0, 0x0001, 0x1000, 0x0100, 0x0010,              // ╰╱╲╳╴╵╶╷
    0x0002, 0x2000, 0x0200, 0x0020, 0x0201, 0x1020, 0x0102, 0x2010, // ╸╹╺╻╼╽╾╿
];

// Stroke width is measured in device pixels, independent of font size. The
// centers sit on half pixels, so even-sized cells use the right/lower middle
// pixel. In a double line the two rails are 30% of the cell width apart.
fn box_lines(dst: &mut Canvas, x: i32, y: i32, w: u32, h: u32, edges: u16, color: Rgb8) {
    let (w, h) = (w as i32, h as i32);
    let arms = [
        edges >> 12,
        (edges >> 8) & 15,
        (edges >> 4) & 15,
        edges & 15,
    ];
    let rails = |size: i32| {
        let offset = w * 3;
        [
            (size * 10 - offset).max(0) / 20,
            size / 2,
            ((size * 10 + offset) / 20).min(size - 1),
        ]
    };
    let xs = rails(w);
    let ys = rails(h);
    for (dir, &weight) in arms.iter().enumerate() {
        if weight == 0 {
            continue;
        }
        let horizontal = dir % 2 == 1;
        let positive = matches!(dir, 1 | 2);
        let (along, across, length, breadth, sides) = if horizontal {
            (xs, ys, w, h, [arms[0], arms[2]])
        } else {
            (ys, xs, h, w, [arms[3], arms[1]])
        };
        let half = i32::from(weight == 2);
        let opposite = arms[(dir + 2) % 4];
        let terminal = opposite == 0 && sides == [0, 0];
        // Only equally heavy arms need a square overlap at a corner.
        let overlap = if sides.contains(&2) { half } else { 0 };
        let near = usize::from(positive) * 2;
        let lanes: &[usize] = if weight == 3 { &[0, 2] } else { &[1] };
        for &lane in lanes {
            // At a double corner, join outside to outside and inside to
            // inside. A single branch stops at the nearest continuous rail.
            let stop = if sides.contains(&3) {
                if (weight == 3 && sides[lane / 2] == 0)
                    || (weight != 3 && opposite == 0 && sides.contains(&0))
                {
                    along[2 - near]
                } else if weight != 3 && opposite != 0 {
                    along[1]
                } else {
                    along[near]
                }
            } else {
                along[1]
            };
            let (a, b) = if positive {
                ((stop - overlap + i32::from(terminal)).max(0), length)
            } else {
                (0, (stop + overlap + i32::from(!terminal)).min(length))
            };
            let c = (across[lane] - half).max(0);
            let end = (across[lane] + half + 1).min(breadth);
            if horizontal {
                dst.rect(x + a, y + c, (b - a) as u32, (end - c) as u32, color);
            } else {
                dst.rect(x + c, y + a, (end - c) as u32, (b - a) as u32, color);
            }
            if terminal {
                for i in c..end {
                    let (dx, dy) = if horizontal { (stop, i) } else { (i, stop) };
                    dst.blend(x + dx, y + dy, color, 128);
                }
            }
        }
    }
}

pub fn symbol(
    dst: &mut Canvas,
    ch: char,
    origin: (i32, i32),
    size: (u32, u32),
    color: Rgb8,
) -> bool {
    let (x, y) = origin;
    let (w, h) = size;
    let code = ch as u32;
    // Round endpoints, not widths. Complementary blocks must tile a cell
    // exactly, including when its width or height is odd.
    let mut block = |left: u32, top: u32, right: u32, bottom: u32| {
        let eighth = |n, size| (n * size + 4u32) / 8u32;
        let (l, t) = (eighth(left, w), eighth(top, h));
        dst.rect(
            x + l as i32,
            y + t as i32,
            eighth(right, w) - l,
            eighth(bottom, h) - t,
            color,
        );
    };
    match ch {
        '┄'..='┋' | '╌'..='╏' | '╭'..='╳' => return false, // cached vector masks
        '─'..='╿' => box_lines(dst, x, y, w, h, EDGES[(code - 0x2500) as usize], color),
        '▀' => block(0, 0, 8, 4),
        '▁'..='█' => block(0, 0x2588 - code, 8, 8),
        '▉'..='▏' => block(0, 0, 0x2590 - code, 8),
        '▐' => block(4, 0, 8, 8),
        '░'..='▓' => {
            // xterm uses a repeating stipple with fully opaque pixels.
            // A cell can be much larger than a clipped viewport. Keep the
            // original pattern origin while visiting only visible pixels.
            let visible = |at: i32, size: u32, limit: u32| {
                at.saturating_neg().max(0) as u32
                    ..size.min((limit as i32).saturating_sub(at).max(0) as u32)
            };
            let cols = visible(x, w, dst.width);
            if cols.is_empty() {
                return true;
            }
            for row in visible(y, h, dst.height) {
                for col in cols.clone() {
                    let medium = row % 2 == 0 && (row / 2) % 2 == col % 2;
                    let filled = match ch {
                        '░' => row % 2 == 0 && row % 4 == col % 4,
                        '▒' => medium,
                        _ => !medium,
                    };
                    if filled {
                        dst.blend(x + col as i32, y + row as i32, color, 255);
                    }
                }
            }
        }
        '▔' => block(0, 0, 8, 1),
        '▕' => block(7, 0, 8, 8),
        '▖'..='▟' => {
            let quadrants = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(code - 0x2596) as usize];
            for i in 0..4 {
                if quadrants & (1 << i) != 0 {
                    let (l, t) = (i % 2 * 4, i / 2 * 4);
                    block(l, t, l + 4, t + 4);
                }
            }
        }
        '\u{1fb70}'..='\u{1fb75}' => {
            let col = code - 0x1fb70 + 1;
            block(col, 0, col + 1, 8);
        }
        '\u{1fb76}'..='\u{1fb7b}' => {
            let row = code - 0x1fb76 + 1;
            block(0, row, 8, row + 1);
        }
        '\u{1fb7c}'..='\u{1fb7f}' => {
            let col = (code & 2) / 2 * 7;
            let row = if matches!(code, 0x1fb7c | 0x1fb7f) {
                7
            } else {
                0
            };
            block(col, 0, col + 1, 8);
            block(0, row, 8, row + 1);
        }
        '\u{1fb80}' | '\u{1fb81}' => {
            block(0, 0, 8, 1);
            block(0, 7, 8, 8);
            if code == 0x1fb81 {
                block(0, 2, 8, 3);
                block(0, 4, 8, 5);
            }
        }
        '\u{1fb82}'..='\u{1fb8b}' => {
            let n = [2, 3, 5, 6, 7][((code - 0x1fb82) % 5) as usize];
            if code < 0x1fb87 {
                block(0, 0, 8, n);
            } else {
                block(8 - n, 0, 8, 8);
            }
        }
        '\u{1fb95}' | '\u{1fb96}' => {
            for row in 0..4 {
                for col in 0..4 {
                    if (row + col) % 2 == code - 0x1fb95 {
                        block(col * 2, row * 2, col * 2 + 2, row * 2 + 2);
                    }
                }
            }
        }
        '\u{1fb97}' => {
            block(0, 2, 8, 4);
            block(0, 6, 8, 8);
        }
        _ => return false,
    }
    true
}

/// Curved, diagonal and dashed separators share the normal glyph cache.
/// Conventions for xterm.js-compatible glyphs are credited in THIRD_PARTY.md.
pub(super) fn vector_glyph(
    ch: char,
    width: u32,
    height: u32,
    font_size: f32,
) -> Option<swash::scale::image::Image> {
    use swash::zeno::{Command, Mask, PathBuilder, Stroke};
    let (w, h) = (width as f32, height as f32);
    let (cx, cy) = ((width / 2) as f32 + 0.5, (height / 2) as f32 + 0.5);
    let mut path = Vec::<Command>::new();
    let mut stroke = Some(1.);
    match ch {
        '╭'..='╰' => {
            let end_x = if matches!(ch, '╭' | '╰') { w } else { 0. };
            let end_y = if matches!(ch, '╭' | '╮') { h } else { 0. };
            let radius = w * 0.5;
            let bend = ((h * 0.5 + radius.copysign(end_y - cy)).floor() + 0.5).clamp(0., h);
            path.move_to((cx, end_y)).line_to((cx, bend)).curve_to(
                (cx, bend),
                (cx, cy),
                (end_x, cy),
            );
        }
        '╱'..='╳' => {
            if ch != '╲' {
                path.move_to((w, 0.)).line_to((0., h));
            }
            if ch != '╱' {
                path.move_to((0., 0.)).line_to((w, h));
            }
        }
        '┄'..='┋' | '╌'..='╏' => {
            let count = match ch {
                '┄'..='┇' => 3,
                '┈'..='┋' => 4,
                _ => 2,
            };
            let vertical = (ch as u32 & 2) != 0;
            let span = if vertical { h } else { w };
            let point = |n: f32| {
                let v = (span * n / count as f32).floor() + 0.5;
                if vertical { (cx, v) } else { (v, cy) }
            };
            if vertical && count == 4 {
                // The vertical xterm glyph joins its two interior dashes.
                for (a, b) in [(0.2, 0.8), (1.2, 2.2), (2.8, 3.8)] {
                    path.move_to(point(a)).line_to(point(b));
                }
            } else {
                for i in 0..count {
                    path.move_to(point(i as f32 + 0.2))
                        .line_to(point(i as f32 + 0.8));
                }
            }
            if ch as u32 & 1 != 0 {
                stroke = Some(3.);
            }
        }
        '\u{e0b0}'..='\u{e0bf}' => {
            // Each family has a solid glyph, an outline, and their mirrors.
            let index = ch as u32 - 0xe0b0;
            let outline = index & 1 != 0;
            let mirrored = index & 2 != 0;
            let unit = (font_size / 12.).min(w * 0.5);
            stroke = outline.then_some(unit);
            let point = |u: f32, v: f32| {
                (
                    if mirrored { w - u } else { u },
                    if index >= 12 { h - v } else { v },
                )
            };
            let mid = h * 0.5;
            match index / 4 {
                0 => {
                    let (left, right) = if outline {
                        (unit / 2., w - unit / 2.)
                    } else {
                        (0., w - unit)
                    };
                    path.move_to(point(left, 0.))
                        .line_to(point(right, mid))
                        .line_to(point(left, h));
                }
                1 => {
                    // Two cubic arcs form the semicircular separators.
                    let radius = w - unit / 2.;
                    let left = if outline { radius * 0.2 } else { 0. };
                    let right = if outline { radius * 0.78 } else { radius };
                    let dx = (right - left) * 0.552285;
                    let dy = mid * 0.552285;
                    path.move_to(point(left, 0.))
                        .curve_to(
                            point(left + dx, 0.),
                            point(right, mid - dy),
                            point(right, mid),
                        )
                        .curve_to(point(right, mid + dy), point(left + dx, h), point(left, h));
                }
                _ => {
                    let inset = if outline { unit / 2. } else { 0. };
                    let slope = w - 2. * inset;
                    path.move_to(point(inset - slope / 2., -mid))
                        .line_to(point(w - inset + slope / 2., h + mid));
                    if !outline {
                        path.line_to(point(-w / 2., h + mid));
                    }
                }
            }
        }
        _ => return None,
    }
    if u64::from(width) * u64::from(height) > 16 * 1024 * 1024 {
        return None;
    }
    let mut mask = Mask::new(&path);
    mask.size(width, height);
    if let Some(s) = stroke {
        mask.style(Stroke::new(s));
    }
    let (data, placement) = mask.render();
    Some(swash::scale::image::Image {
        data,
        placement,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(ch: char, w: u32, h: u32) -> Vec<u8> {
        let mut canvas = Canvas::new(w, h, [0; 4]);
        assert!(symbol(&mut canvas, ch, (0, 0), (w, h), [255; 3]));
        canvas.pixels.iter().map(|p| p[3]).collect()
    }

    #[test]
    fn thin_and_heavy_edges_keep_their_pixel_weights() {
        for (w, h) in [(11, 19), (14, 26), (32, 52)] {
            for (ch, expected) in [
                ('─', w),
                ('━', 3 * w),
                ('│', h),
                ('┃', 3 * h),
                ('═', 2 * w),
                ('║', 2 * h),
            ] {
                assert_eq!(
                    pixels(ch, w, h).iter().filter(|a| **a == 255).count(),
                    expected as usize
                );
            }
            for ch in ['╒', '╓', '╔'] {
                let p = pixels(ch, w, h);
                assert!((0..h).any(|y| p[((y + 1) * w - 1) as usize] == 255));
                assert!(p[((h - 1) * w) as usize..].contains(&255));
            }
        }
    }

    #[test]
    fn odd_cells_tile_without_blending_or_overlap() {
        for (a, b) in [('▀', '▄'), ('▌', '▐'), ('▚', '▞'), ('▒', '▓'), ('🮕', '🮖')]
        {
            let x = pixels(a, 17, 33);
            let y = pixels(b, 17, 33);
            assert!(
                x.iter()
                    .zip(y)
                    .all(|(&a, b)| matches!((a, b), (0, 255) | (255, 0)))
            );
        }
        for (ch, ink) in [('░', 8), ('▒', 16), ('▓', 48)] {
            assert_eq!(pixels(ch, 8, 8).iter().filter(|a| **a == 255).count(), ink);
        }
    }

    #[test]
    fn clipped_stipples_keep_their_phase_in_oversized_cells() {
        for ch in ['░', '▒', '▓'] {
            let full = pixels(ch, 20, 16);
            let mut crop = Canvas::new(9, 7, [0; 4]);
            assert!(symbol(&mut crop, ch, (-3, -5), (65535, 65535), [255; 3]));
            for y in 0..7 {
                for x in 0..9 {
                    assert_eq!(crop.pixels[y * 9 + x][3], full[(y + 5) * 20 + x + 3]);
                }
            }
            let empty = crop.pixels.clone();
            assert!(symbol(&mut crop, ch, (11, 0), (65535, 65535), [255; 3]));
            assert_eq!(crop.pixels, empty);
        }
    }

    #[test]
    fn all_powerline_separators_have_nonempty_native_masks() {
        for ch in '\u{e0b0}'..='\u{e0bf}' {
            let mask = vector_glyph(ch, 17, 33, 28.).unwrap();
            assert_eq!(mask.data.len(), 17 * 33);
            assert!(mask.data.contains(&0) && mask.data.contains(&255), "{ch:?}");
        }
    }
}
