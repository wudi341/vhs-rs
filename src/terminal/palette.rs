//! OSC palette commands. Resolve queries in order, even when the same
//! index is changed and read more than once in one OSC string.

use std::fmt::Write;

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::{Term, color::Colors};
use alacritty_terminal::vte::ansi::{Handler, Rgb};

use crate::theme::{Theme, hex};

pub(super) struct Palette(Vec<(usize, Operation)>);

enum Operation {
    Query,
    Set(Rgb),
    Ignore,
}

impl Palette {
    pub fn parse(params: &[&[u8]]) -> Option<Self> {
        let operations = match params {
            [b"4", pairs @ ..] => pairs
                .as_chunks::<2>()
                .0
                .iter()
                .filter_map(|pair| {
                    let index = std::str::from_utf8(pair[0]).ok()?.parse::<u8>().ok()?;
                    Some((usize::from(index), operation(pair[1])))
                })
                .collect(),
            [code @ (b"10" | b"11" | b"12"), value] => {
                vec![(256 + usize::from(code[1] - b'0'), operation(value))]
            }
            [b"10" | b"11" | b"12", ..] => {
                // VHS accepts only one dynamic color per OSC.
                (256..=258).map(|i| (i, Operation::Ignore)).collect()
            }
            _ => return None,
        };
        Some(Self(operations))
    }

    pub fn apply(
        self,
        mut previous: Colors,
        term: &mut Term<VoidListener>,
        theme: &Theme,
        out: &mut String,
    ) {
        for (index, op) in self.0 {
            match op {
                Operation::Query => {
                    let [r, g, b] =
                        previous[index].map_or_else(|| theme.indexed(index), |c| [c.r, c.g, c.b]);
                    let end = if index < 256 {
                        write!(out, "\x1b]4;{index}").unwrap();
                        "\x1b\\"
                    } else {
                        write!(out, "\x1b]{}", index - 256 + 10).unwrap();
                        "\x07"
                    };
                    write!(
                        out,
                        ";rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}{end}"
                    )
                    .unwrap();
                }
                Operation::Set(color) => {
                    previous[index] = Some(color);
                    term.set_color(index, color);
                }
                Operation::Ignore => match previous[index] {
                    Some(color) => term.set_color(index, color),
                    None => term.reset_color(index),
                },
            }
        }
    }
}

fn operation(raw: &[u8]) -> Operation {
    if raw == b"?" {
        return Operation::Query;
    }
    std::str::from_utf8(raw)
        .ok()
        .and_then(parse_color)
        .map_or(Operation::Ignore, Operation::Set)
}

fn parse_color(value: &str) -> Option<Rgb> {
    if value.starts_with('#') {
        // Unlike VTE, VHS expands #abc to #aabbcc.
        let [r, g, b] = hex(value).ok()?;
        return Some(Rgb { r, g, b });
    }
    let (kind, components) = value.split_once(':')?;
    let mut components = components.split('/');
    let mut channel = || {
        let n = u32::from_str_radix(components.next()?, 16).ok()?;
        Some(if n > 255 { (n >> 8) as u8 } else { n as u8 })
    };
    let color = Rgb {
        r: channel()?,
        g: channel()?,
        b: channel()?,
    };
    match kind {
        "rgb" => {}
        "rgba" => {
            channel()?;
        }
        _ => return None,
    }
    components.next().is_none().then_some(color)
}
