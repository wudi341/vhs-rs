//! VHS uses Go's regexp syntax. Keep the spelling from the Tape for
//! progress logs and timeouts, including escaped slash delimiters.
use std::fmt;

use anyhow::{Result, ensure};
use regex::Regex;
use regex_syntax::ast::{Ast, RepetitionKind, RepetitionRange, parse::Parser};

#[derive(Clone, Debug)]
pub struct Pattern {
    source: Box<str>,
    matcher: Regex,
}

impl Pattern {
    pub fn new(source: &str) -> Result<Self> {
        let expression = translate(source);
        if expression.contains(['{', '?', '*', '+']) {
            check_repetitions(&Parser::new().parse(&expression)?)?;
        }
        Ok(Self {
            source: source.into(),
            matcher: Regex::new(&expression)?,
        })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.matcher.is_match(text)
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.source)
    }
}

fn translate(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    let mut brackets = 0usize;
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            match ch {
                '[' => brackets += 1,
                ']' => brackets = brackets.saturating_sub(1),
                _ => {}
            }
            out.push(ch);
            continue;
        }
        // Consume escaped pairs together. A literal backslash before Q,
        // d or b must not turn the following letter into an escape.
        match chars.next() {
            Some('Q') if brackets == 0 => {
                let rest = chars.as_str();
                let (literal, tail) = rest.split_once(r"\E").unwrap_or((rest, ""));
                out.push_str(&regex::escape(literal));
                chars = tail.chars();
            }
            Some('/') => out.push('/'),
            // Go's Perl classes and word assertions are ASCII, even when
            // the rest of the expression uses Unicode properties.
            Some('d') => out.push_str("[0-9]"),
            Some('D') => out.push_str("[^0-9]"),
            Some('w') => out.push_str("[0-9A-Za-z_]"),
            Some('W') => out.push_str("[^0-9A-Za-z_]"),
            Some('s') => out.push_str(r"[\t\n\f\r ]"),
            Some('S') => out.push_str(r"[^\t\n\f\r ]"),
            Some('b') if brackets == 0 => out.push_str(r"(?-u:\b)"),
            Some('B') if brackets == 0 => out.push_str(r"(?-u:\B)"),
            Some(c) => {
                out.push('\\');
                out.push(c);
            }
            None => out.push('\\'), // Let the regex parser diagnose it.
        }
    }
    out
}

// Go limits counted repetitions, including products inside groups, to
// 1000. Inspect parsed nodes so literals and bracket expressions are safe.
fn check_repetitions(root: &Ast) -> Result<()> {
    let mut pending = vec![(root, 1000)];
    while let Some((node, limit)) = pending.pop() {
        match node {
            Ast::Repetition(rep) => {
                ensure!(
                    !matches!(*rep.ast, Ast::Repetition(_)),
                    "nested repeat operator"
                );
                let n = match rep.op.kind {
                    RepetitionKind::Range(
                        RepetitionRange::Exactly(n)
                        | RepetitionRange::AtLeast(n)
                        | RepetitionRange::Bounded(_, n),
                    ) => n,
                    _ => 1,
                };
                ensure!(n <= limit, "repeat count exceeds 1000");
                pending.push((&rep.ast, limit / n.max(1)));
            }
            Ast::Group(g) => pending.push((&g.ast, limit)),
            Ast::Concat(c) => pending.extend(c.asts.iter().map(|child| (child, limit))),
            Ast::Alternation(a) => pending.extend(a.asts.iter().map(|child| (child, limit))),
            _ => {}
        }
    }
    Ok(())
}
