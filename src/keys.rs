//! Encode input using the modes negotiated by the foreground application.
use alacritty_terminal::term::TermMode;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Modifiers {
    fn parameter(self) -> u8 {
        1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.ctrl)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Backspace,
    Delete,
    Insert,
    Enter,
    Escape,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

impl Key {
    pub fn named(name: &str) -> Option<Self> {
        use Key::*;
        Some(match name {
            "Backspace" => Backspace,
            "Delete" => Delete,
            "Insert" => Insert,
            "Enter" => Enter,
            "Escape" => Escape,
            "Space" => Char(' '),
            "Tab" => Tab,
            "Up" => Up,
            "Down" => Down,
            "Left" => Left,
            "Right" => Right,
            "Home" => Home,
            "End" => End,
            "PageUp" => PageUp,
            "PageDown" => PageDown,
            _ => return None,
        })
    }

    pub fn typed(ch: char) -> Self {
        use Key::*;
        match ch {
            '\x08' => Backspace,
            '\n' | '\r' => Enter,
            '\t' => Tab,
            '\x1b' => Escape,
            '←' => Left,
            '↑' => Up,
            '→' => Right,
            '↓' => Down,
            c => Char(c),
        }
    }

    pub fn encode(self, mods: Modifiers, mode: TermMode) -> String {
        use Key::*;
        let m = mods.parameter();
        let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
        let disambiguate = mode.contains(TermMode::DISAMBIGUATE_ESC_CODES);
        let c = match self {
            Up | Down | Left | Right | Home | End => {
                let suffix = match self {
                    Up => 'A',
                    Down => 'B',
                    Right => 'C',
                    Left => 'D',
                    Home => 'H',
                    _ => 'F',
                };
                return if m > 1 {
                    format!("\x1b[1;{m}{suffix}")
                } else if mode.contains(TermMode::APP_CURSOR) && !disambiguate {
                    format!("\x1bO{suffix}")
                } else {
                    format!("\x1b[{suffix}")
                };
            }
            Insert | Delete | PageUp | PageDown => {
                let code = match self {
                    Insert => 2,
                    Delete => 3,
                    PageUp => 5,
                    _ => 6,
                };
                return if m > 1 {
                    format!("\x1b[{code};{m}~")
                } else {
                    format!("\x1b[{code}~")
                };
            }
            Char(ch) => ch,
            Enter => '\r',
            Escape => '\x1b',
            Backspace => '\x7f',
            Tab => '\t',
        };
        if report_all
            || (disambiguate
                && (mods.ctrl
                    || mods.alt
                    || self == Escape
                    || (mods.shift && !matches!(self, Char(_)))))
        {
            let code = c.to_ascii_lowercase() as u32;
            return if m == 1 {
                format!("\x1b[{code}u")
            } else {
                format!("\x1b[{code};{m}u")
            };
        }
        if self == Tab && mods.shift {
            return "\x1b[Z".into();
        }
        if self == Backspace && mods.ctrl {
            return "\x08".into();
        }
        let mut result = String::with_capacity(5);
        if mods.alt {
            result.push('\x1b');
        }
        if mods.ctrl {
            result.push(match c {
                ' ' | '@' => '\0',
                '-' => '\x1f',
                '\r' => '\r',
                'A'..='_' | 'a'..='z' => (c as u8 & 0x1f) as char,
                _ => return result,
            });
        } else if mods.shift {
            let from = "1234567890-=[]\\;',./`";
            let to = "!@#$%^&*()_+{}|:\"<>?~";
            if let Some(index) = from.find(c) {
                result.push(to.as_bytes()[index] as char);
            } else {
                result.extend(c.to_uppercase());
            }
        } else {
            result.push(c);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_modes_and_modifiers() {
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, ..none };
        let shift = Modifiers {
            shift: true,
            ..none
        };
        assert_eq!(Key::Left.encode(none, TermMode::APP_CURSOR), "\x1bOD");
        assert_eq!(Key::Left.encode(ctrl, TermMode::APP_CURSOR), "\x1b[1;5D");
        assert_eq!(Key::Char('C').encode(ctrl, TermMode::NONE), "\x03");
        assert_eq!(
            Key::Char('c').encode(ctrl, TermMode::DISAMBIGUATE_ESC_CODES),
            "\x1b[99;5u"
        );
        assert_eq!(Key::Char('-').encode(ctrl, TermMode::NONE), "\x1f");
        assert_eq!(Key::Char('2').encode(ctrl, TermMode::NONE), "");
        assert_eq!(Key::Char('?').encode(ctrl, TermMode::NONE), "");
        assert_eq!(
            Key::Backspace.encode(Modifiers { alt: true, ..ctrl }, TermMode::NONE),
            "\x08"
        );
        assert_eq!(Key::Char('[').encode(shift, TermMode::NONE), "{");
        assert_eq!(Key::Tab.encode(shift, TermMode::NONE), "\x1b[Z");
        assert_eq!(
            Key::Char('x').encode(Modifiers { alt: true, ..ctrl }, TermMode::NONE),
            "\x1b\x18"
        );
        assert_eq!(Key::Char(' ').encode(ctrl, TermMode::NONE), "\0");
        assert_eq!(Key::typed('↑'), Key::Up);
    }
}
