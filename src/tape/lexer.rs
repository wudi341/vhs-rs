//! Tape strings are literal. Only regex delimiters and JSON have escape rules.
use anyhow::{Result, bail, ensure};

#[derive(Clone, Copy)]
pub(super) struct Lexer<'a> {
    pub input: &'a str,
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(input: &'a str) -> Self {
        Self { input, pos: 0 }
    }

    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    pub fn skip_space(&mut self) {
        self.pos = self.input.len() - self.rest().trim_start_matches([' ', '\t']).len();
    }

    pub fn skip_whitespace(&mut self) {
        self.pos = self.input.len() - self.rest().trim_start().len();
    }

    pub fn skip_line(&mut self) {
        self.pos += self.rest().find('\n').map_or(self.rest().len(), |i| i + 1);
    }

    pub fn next_command(&mut self) -> bool {
        loop {
            self.skip_whitespace();
            if !self.rest().starts_with('#') {
                return self.pos < self.input.len();
            }
            self.skip_line();
        }
    }

    pub fn peek(&self) -> Option<char> {
        self.rest().trim_start_matches([' ', '\t']).chars().next()
    }

    pub fn eat(&mut self, ch: char) -> bool {
        if self.peek() == Some(ch) {
            self.skip_space();
            self.pos += ch.len_utf8();
            true
        } else {
            false
        }
    }

    pub fn word(&mut self) -> &'a str {
        self.skip_space();
        let start = self.pos;
        let end = self.rest().find(|c: char| {
            c.is_whitespace() || matches!(c, '#' | '+' | '@' | '"' | '\'' | '`' | '{')
        });
        self.pos += end.unwrap_or(self.rest().len());
        &self.input[start..self.pos]
    }

    pub fn string(&mut self, expected: &str) -> Result<&'a str> {
        self.skip_space();
        match self.peek() {
            Some(quote @ ('"' | '\'' | '`')) => self.delimited(quote),
            Some('#' | '\r' | '\n') | None => bail!("expected {expected}"),
            _ => {
                let value = self.word();
                ensure!(!value.is_empty(), "expected {expected}");
                Ok(value)
            }
        }
    }

    pub fn string_token(&mut self, expected: &str) -> Result<&'a str> {
        let quoted = matches!(self.peek(), Some('"' | '\'' | '`'));
        let value = self.string(expected)?;
        ensure!(
            quoted || super::bare_string(value),
            "expected a string for {expected}, try quoting {value:?}"
        );
        Ok(value)
    }

    pub fn key(&mut self) -> Result<(&'a str, bool)> {
        let quoted = matches!(self.peek(), Some('"' | '\'' | '`'));
        let value = if self.eat('@') {
            "@"
        } else {
            self.string("key")?
        };
        Ok((value, quoted))
    }

    fn delimited(&mut self, delimiter: char) -> Result<&'a str> {
        self.skip_space();
        self.pos += 1;
        let start = self.pos;
        let mut escaped = false;
        for (i, c) in self.rest().char_indices() {
            if matches!(c, '\r' | '\n') {
                break;
            }
            if c == delimiter && !escaped {
                self.pos += i + 1;
                return Ok(&self.input[start..self.pos - 1]);
            }
            escaped = delimiter == '/' && !escaped && c == '\\';
        }
        bail!("missing closing {delimiter}")
    }

    pub fn pattern(&mut self) -> Result<&'a str> {
        if self.peek() == Some('/') {
            self.delimited('/')
        } else {
            self.string("regular expression")
        }
    }

    pub fn theme(&mut self) -> Result<&'a str> {
        if self.peek() != Some('{') {
            return self.string("theme name or JSON object");
        }
        self.skip_space();
        let start = self.pos;
        let mut depth = 0;
        let (mut quoted, mut escaped) = (false, false);
        for (i, ch) in self.rest().char_indices() {
            match ch {
                '"' if !escaped => quoted = !quoted,
                '{' if !quoted => depth += 1,
                '}' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos += i + 1;
                        return Ok(&self.input[start..self.pos]);
                    }
                }
                _ => {}
            }
            escaped = quoted && !escaped && ch == '\\';
        }
        bail!("unterminated JSON object")
    }

    pub fn number(&mut self) -> Result<&'a str> {
        self.skip_space();
        let start = self.pos;
        let len = self
            .rest()
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        ensure!(len > 0, "expected a number");
        self.pos += len;
        Ok(&self.input[start..self.pos])
    }

    // Set reads the value of a token, including a number inside quotes.
    // Repeat counts and ordinary durations require a numeric token.
    pub fn setting_number(&mut self) -> Result<&'a str> {
        match self.peek() {
            Some('"' | '\'' | '`') => self.string("number"),
            _ => self.number(),
        }
    }

    pub fn time_unit(&mut self, allow_minutes: bool) -> Result<f64> {
        let mut look = *self;
        let unit = look.word();
        let scale = match unit {
            "ms" => 0.001,
            "s" => 1.0,
            "m" if allow_minutes => 60.0,
            _ if unit == "m" || self.rest().starts_with(|c: char| c.is_ascii_lowercase()) => {
                let expected = if allow_minutes {
                    "ms, s or m"
                } else {
                    "ms or s"
                };
                bail!("invalid duration unit {unit:?} (expected {expected})")
            }
            _ => return Ok(1.0),
        };
        *self = look;
        Ok(scale)
    }
}
