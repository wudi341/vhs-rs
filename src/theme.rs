use std::sync::LazyLock;

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

pub type Rgb8 = [u8; 3];
static THEMES: LazyLock<Vec<Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/themes.json"))
        .expect("bundled themes must be valid JSON")
});

const ANSI_NAMES: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "white",
    "brightBlack",
    "brightRed",
    "brightGreen",
    "brightYellow",
    "brightBlue",
    "brightMagenta",
    "brightCyan",
    "brightWhite",
];
const DEFAULT: [u32; 16] = [
    0x282a2e, 0xd74e6f, 0x31bb71, 0xd3e561, 0x8056ff, 0xed61d7, 0x04d7d7, 0xbfbfbf, 0x4d4d4d,
    0xfe5f86, 0x00d787, 0xebff71, 0x9b79ff, 0xff7aea, 0x00fefe, 0xe6e6e6,
];
const XTERM: [u32; 16] = [
    0x2e3436, 0xcc0000, 0x4e9a06, 0xc4a000, 0x3465a4, 0x75507b, 0x06989a, 0xd3d7cf, 0x555753,
    0xef2929, 0x8ae234, 0xfce94f, 0x729fcf, 0xad7fa8, 0x34e2e2, 0xeeeeec,
];

fn rgb(n: u32) -> Rgb8 {
    let [_, r, g, b] = n.to_be_bytes();
    [r, g, b]
}

pub fn hex(s: &str) -> Result<Rgb8> {
    let value = s.trim().strip_prefix('#').context("expected #RRGGBB")?;
    ensure!(
        matches!(value.len(), 3 | 6) && value.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid color {s:?}"
    );
    let n = u32::from_str_radix(value, 16)?;
    Ok(if value.len() == 3 {
        [
            (n >> 8) as u8 * 17,
            (n >> 4 & 15) as u8 * 17,
            (n & 15) as u8 * 17,
        ]
    } else {
        rgb(n)
    })
}

pub fn names() -> Vec<&'static str> {
    let mut names: Vec<_> = THEMES.iter().filter_map(|t| t["name"].as_str()).collect();
    names.sort_by_cached_key(|s| s.to_lowercase());
    names
}

fn suggestions(name: &str) -> String {
    let needle = name.to_lowercase();
    let length = needle.chars().count();
    let suggestions: Vec<_> = names()
        .into_iter()
        .filter(|candidate| {
            let candidate = candidate.to_lowercase();
            needle.starts_with(&candidate)
                || (length.abs_diff(candidate.chars().count()) <= 2
                    && strsim::levenshtein(&needle, &candidate) <= 2)
        })
        .collect();
    if suggestions.is_empty() {
        "theme does not exist".into()
    } else {
        format!("did you mean {:?}?", suggestions.join(", "))
    }
}

/// Includes indices 256..258 for the current foreground, background and cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    colors: [Rgb8; 259],
    pub accent: Rgb8,
}

impl Default for Theme {
    fn default() -> Self {
        let colors = std::array::from_fn(|i| match i {
            0..16 => rgb(DEFAULT[i]),
            16..232 => {
                let n = i - 16;
                [n / 36, n / 6 % 6, n % 6].map(|index| [0, 95, 135, 175, 215, 255][index])
            }
            232..256 => [8 + 10 * (i - 232) as u8; 3],
            256 | 258 => [0xdd; 3],
            257 => [0x17; 3],
            _ => unreachable!(),
        });
        Self {
            colors,
            accent: [0x17; 3],
        }
    }
}

impl Theme {
    /// The initial emulator palette, before VHS has applied any Tape settings.
    /// Shells such as Fish query these colors before printing the first prompt.
    pub fn startup() -> Self {
        let mut theme = Self::default();
        let ansi = [
            0x000000, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0,
            0x808080, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff, 0xffffff,
        ];
        theme.colors[..16].copy_from_slice(&ansi.map(rgb));
        theme.colors[256..].copy_from_slice(&[[255; 3], [0; 3], [255; 3]]);
        theme
    }

    pub fn parse(name: &str) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(Self::default());
        }
        let json: Value;
        let map = if name.starts_with('{') {
            json = serde_json::from_str(name).context("invalid theme JSON")?;
            &json
        } else if let Some(theme) = THEMES.iter().find(|t| t["name"] == name) {
            theme
        } else {
            bail!("invalid Set Theme {name:?}: {}", suggestions(name))
        };
        let get = |key: &str, default: Rgb8| -> Result<Rgb8> {
            let alias = match key {
                "magenta" => "purple",
                "brightMagenta" => "brightPurple",
                "cursor" => "cursorColor",
                _ => key,
            };
            let Some(value) = map.get(key).or_else(|| map.get(alias)) else {
                return Ok(default);
            };
            if value.is_null() || value == "" {
                return Ok(default);
            }
            hex(value.as_str().context("expected color string")?)
                .with_context(|| format!("invalid theme color {key}"))
        };
        let mut theme = Self::default();
        for (i, key) in ANSI_NAMES.iter().enumerate() {
            theme.colors[i] = get(key, rgb(XTERM[i]))?;
        }
        theme.colors[256] = get("foreground", [255; 3])?;
        theme.colors[257] = get("background", [0; 3])?;
        theme.colors[258] = get("cursor", [255; 3])?;
        theme.accent = get("cursorAccent", [0; 3])?;
        Ok(theme)
    }

    pub fn overrides(&self, changes: &Colors) -> Self {
        let mut theme = self.clone();
        for (i, entry) in theme.colors.iter_mut().enumerate() {
            if let Some(Rgb { r, g, b }) = changes[i] {
                *entry = [r, g, b];
            }
        }
        theme
    }

    pub fn background(&self) -> Rgb8 {
        self.colors[257]
    }
    pub fn cursor(&self) -> Rgb8 {
        self.colors[258]
    }

    pub fn indexed(&self, n: usize) -> Rgb8 {
        self.colors.get(n).copied().unwrap_or(self.colors[256])
    }

    pub fn resolve(&self, c: Color, bold: bool) -> Rgb8 {
        let index = match c {
            Color::Spec(Rgb { r, g, b }) => return [r, g, b],
            Color::Indexed(i) => i as usize,
            Color::Named(NamedColor::BrightForeground | NamedColor::DimForeground) => 256,
            Color::Named(n) => n as usize,
        };
        self.indexed(if bold && index < 8 { index + 8 } else { index })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_suggestions_keep_prefixes_and_count_unicode_scalars() {
        let suffix = "界".repeat(30_000);
        assert!(suggestions(&format!("Dracula{suffix}")).contains("Dracula"));
        assert!(suggestions("D🌙acula").contains("Dracula"));
        assert_eq!(suggestions(&suffix), "theme does not exist");
    }

    #[test]
    fn catalog_and_color_cube() {
        assert_eq!(names().len(), 348);
        for name in names() {
            Theme::parse(name).unwrap();
        }
        let t = Theme::parse(r##"{"background":"#abc","purple":"#ff00ff"}"##).unwrap();
        assert_eq!(t.background(), [170, 187, 204]);
        assert_eq!(t.indexed(5), [255, 0, 255]);
        assert_eq!(t.indexed(231), [255; 3]);
        assert_eq!(t.indexed(232), [8; 3]);
        assert_eq!(t.indexed(255), [238; 3]);
        assert!(
            Theme::parse("cattppuccin latt")
                .unwrap_err()
                .to_string()
                .contains("Catppuccin Latte")
        );
    }
}
