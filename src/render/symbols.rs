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
    match ch {
        '─'..='╿' => {
            let edges = EDGES[(code - 0x2500) as usize];
            let stroke = (w as f32 / 9.).round().max(1.);
            let (cx, cy) = (
                (w / 2) as f32 + (stroke % 2.) / 2.,
                (h / 2) as f32 + (stroke % 2.) / 2.,
            );
            let segments = match ch {
                '┄'..='┇' => 3,
                '┈'..='┋' => 4,
                '╌'..='╏' => 2,
                _ => 0,
            };
            for dy in 0..h {
                let fy = dy as f32 + 0.5 - cy;
                for dx in 0..w {
                    let fx = dx as f32 + 0.5 - cx;
                    let coverage = if matches!(ch, '╱' | '╲' | '╳') {
                        let a = fx * h as f32;
                        let b = fy * w as f32;
                        let d = match ch {
                            '╱' => (a + b).abs(),
                            '╲' => (a - b).abs(),
                            _ => (a + b).abs().min((a - b).abs()),
                        };
                        stroke / 2. + 0.5 - d / (w as f32).hypot(h as f32)
                    } else if matches!(ch, '╭' | '╮' | '╯' | '╰') {
                        let r = (cx.min(cy) - stroke).max(1.);
                        let u = if edges & 0x0f00 != 0 { fx } else { -fx };
                        let v = if edges & 0x00f0 != 0 { fy } else { -fy };
                        stroke / 2. + 0.5 - ((r - u).max(0.).hypot((r - v).max(0.)) - r).abs()
                    } else {
                        if segments != 0 {
                            let (i, n) = if edges & 0x0f00 != 0 {
                                (dx, w)
                            } else {
                                (dy, h)
                            };
                            if (i * segments) % n >= (n * 3).div_ceil(4) {
                                continue;
                            }
                        }
                        let mut intensity = 0.0f32;
                        for (shift, along, across) in
                            [(12, -fy, fx), (8, fx, fy), (4, fy, fx), (0, -fx, fy)]
                        {
                            let edge = (edges >> shift) & 0xf;
                            if edge == 0 || along < -stroke / 2. {
                                continue;
                            }
                            let d = if edge == 3 {
                                (across.abs() - stroke).abs()
                            } else {
                                across.abs()
                            };
                            let half = if edge == 2 { stroke } else { stroke / 2. };
                            intensity = intensity.max(half + 0.5 - d);
                        }
                        intensity
                    };
                    dst.blend(
                        x + dx as i32,
                        y + dy as i32,
                        color,
                        (coverage.clamp(0., 1.) * 255.) as u8,
                    );
                }
            }
        }
        '▀' => dst.rect(x, y, w, h.div_ceil(2), color),
        '▁'..='█' => {
            let n = (h * (code - 0x2580) + 4) / 8;
            dst.rect(x, y + (h - n) as i32, w, n, color);
        }
        '▉'..='▏' => dst.rect(x, y, (w * (0x2590 - code) + 4) / 8, h, color),
        '▐' => dst.rect(x + (w / 2) as i32, y, w.div_ceil(2), h, color),
        '░'..='▓' => {
            let alpha = ((code - 0x2590) * 64) as u8;
            for row in 0..h {
                for col in 0..w {
                    dst.blend(x + col as i32, y + row as i32, color, alpha);
                }
            }
        }
        '▔' => dst.rect(x, y, w, h.div_ceil(8), color),
        '▕' => dst.rect(x + (w - w.div_ceil(8)) as i32, y, w.div_ceil(8), h, color),
        '▖'..='▟' => {
            let quadrants = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14][(code - 0x2596) as usize];
            for i in 0..4 {
                if quadrants & (1 << i) == 0 {
                    continue;
                }
                let dx = i % 2 * (w / 2);
                let dy = i / 2 * (h / 2);
                dst.rect(
                    x + dx as i32,
                    y + dy as i32,
                    if i % 2 == 0 { w / 2 } else { w - dx },
                    if i < 2 { h / 2 } else { h - dy },
                    color,
                );
            }
        }
        '\u{e0b0}' | '\u{e0b2}' => {
            for i in 0..h {
                let width = (w as f32 * (1. - ((i as f32 + 0.5) * 2. / h as f32 - 1.).abs()))
                    .round() as u32;
                dst.rect(
                    if ch == '\u{e0b0}' {
                        x
                    } else {
                        x + (w - width) as i32
                    },
                    y + i as i32,
                    width,
                    1,
                    color,
                );
            }
        }
        _ => return false,
    }
    true
}
