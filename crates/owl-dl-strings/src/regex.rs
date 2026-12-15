//! XSD regular expressions (XML Schema 1.1 Part 2, Appendix G), parsed into an [`Ast`].
//!
//! Semantics that differ from Perl / Rust regex, all implemented here:
//! - a pattern is **implicitly anchored**: the whole string must match;
//! - `^` and `$` are ordinary characters (outside a character class, `^` is never an
//!   anchor; inside, a leading `^` negates the group);
//! - `.` is every character of Σ except `\n` and `\r`;
//! - `\s` is exactly `[#x20#x9#xD#xA]`, not Unicode white space;
//! - there are no lazy quantifiers, backreferences, lookaround, inline flags, `\b`, `\A`
//!   or non-capturing-group syntax: each is a syntax error here.
//!
//! **Escapes are strict** (the #722 design decision): only the grammar's `SingleCharEsc`
//! (`\n \r \t \\ \| \. \? \* \+ \( \) \{ \} \- \[ \] \^`) and `MultiCharEsc` are escapes.
//! Xerces also accepts `\~`, `\!`, `\#` and `\a`; this parser does not.
//!
//! **Unicode.** `\p{…}` / `\P{…}` (categories and blocks), `\i \I \c \C`, `\w \W` and
//! `\d \D` take their sets from [`crate::unicode`], pinned to Unicode
//! [`UNICODE_VERSION`](crate::unicode::UNICODE_VERSION). A category name outside the grammar
//! (`\p{Cs}`, `\p{Lx}`) is invalid. A block name the tables do not know is **refused**
//! ([`Refusal::UnknownBlock`]): XSD 1.1 §G.4.2.4 lets it mean every character, or (at user
//! option) none, or an error, and refusing is sound under each reading.
//!
//! **Subtraction** (`[a-z-[aeiou]]`) nests: the subtracted part is itself a character class
//! expression. A negated group is negated before the subtraction (`[^a-[b]]` is every
//! character but `a` and `b`).
//!
//! **Refusals.** Also refused: a pattern containing a character outside Σ, a repeat whose
//! bound does not fit, and a pattern whose unrolled size passes [`MAX_UNROLLED`], or whose
//! groups or subtractions nest too deeply. A caller treats every error the same way, as "no
//! exact language": the reasoner keeps its sound drop-or-weaken behaviour.

use crate::class::{IntervalSet, in_sigma};
use crate::unicode;

/// The largest total size of a pattern after its counted repeats are unrolled, in
/// character-class positions. `(a{1000}){1000}` is 10⁶ and is refused; the bound is on the
/// whole pattern, not on each repeat.
pub const MAX_UNROLLED: u64 = 20_000;

/// A parsed pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ast {
    /// The empty string.
    Empty,
    /// One character from the set.
    Class(IntervalSet),
    /// A sequence.
    Concat(Vec<Ast>),
    /// An alternation.
    Alt(Vec<Ast>),
    /// `inner{min,max}`; `max = None` is unbounded.
    Repeat {
        /// The repeated expression.
        inner: Box<Ast>,
        /// The least number of repetitions.
        min: u32,
        /// The greatest, or `None` for no bound.
        max: Option<u32>,
    },
}

/// A construct this crate does not support. Refusing is sound: the caller keeps its
/// approximation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `\p{IsX}` / `\P{IsX}` with a block name the Unicode tables do not know.
    UnknownBlock,
    /// A character outside Σ (XML `Char`) in the pattern.
    NonChar,
    /// A repeat bound that does not fit, an unrolled size past [`MAX_UNROLLED`], or nesting
    /// deeper than the parser allows.
    TooLarge,
}

/// Why a pattern has no language here.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RegexError {
    /// Not a valid XSD regular expression.
    #[error("invalid XSD regex at {at}: {msg}")]
    Invalid {
        /// Character offset.
        at: usize,
        /// What is wrong.
        msg: &'static str,
    },
    /// Valid, or possibly valid, but outside what this crate supports.
    #[error("refused: {0:?}")]
    Refused(Refusal),
}

/// Parse an XSD pattern.
pub fn parse(pattern: &str) -> Result<Ast, RegexError> {
    let chars: Vec<char> = pattern.chars().collect();
    if chars.iter().any(|&c| !in_sigma(c as u32)) {
        return Err(RegexError::Refused(Refusal::NonChar));
    }
    let mut p = Parser { s: &chars, i: 0 };
    let ast = p.reg_exp(0)?;
    if p.i != chars.len() {
        // The only way out of `reg_exp` before the end is an unmatched `)`.
        return Err(p.invalid("unmatched ')'"));
    }
    if unrolled_size(&ast) > MAX_UNROLLED {
        return Err(RegexError::Refused(Refusal::TooLarge));
    }
    Ok(ast)
}

/// The size of `ast` with every counted repeat unrolled (saturating).
fn unrolled_size(ast: &Ast) -> u64 {
    match ast {
        Ast::Empty => 0,
        Ast::Class(_) => 1,
        Ast::Concat(v) | Ast::Alt(v) => v.iter().map(unrolled_size).fold(0, u64::saturating_add),
        Ast::Repeat { inner, min, max } => {
            let copies = u64::from(max.unwrap_or(*min).max(*min)).max(1);
            unrolled_size(inner).saturating_mul(copies)
        }
    }
}

/// Nesting deeper than this is refused (recursion bound for the parser and every pass).
const MAX_DEPTH: usize = 200;

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn invalid(&self, msg: &'static str) -> RegexError {
        RegexError::Invalid { at: self.i, msg }
    }

    /// `regExp ::= branch ( '|' branch )*`
    fn reg_exp(&mut self, depth: usize) -> Result<Ast, RegexError> {
        if depth > MAX_DEPTH {
            return Err(RegexError::Refused(Refusal::TooLarge));
        }
        let mut branches = vec![self.branch(depth)?];
        while self.peek() == Some('|') {
            self.i += 1;
            branches.push(self.branch(depth)?);
        }
        Ok(if branches.len() == 1 {
            branches.pop().unwrap_or(Ast::Empty)
        } else {
            Ast::Alt(branches)
        })
    }

    /// `branch ::= piece*`
    fn branch(&mut self, depth: usize) -> Result<Ast, RegexError> {
        let mut pieces = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            pieces.push(self.piece(depth)?);
        }
        Ok(match pieces.len() {
            0 => Ast::Empty,
            1 => pieces.pop().unwrap_or(Ast::Empty),
            _ => Ast::Concat(pieces),
        })
    }

    /// `piece ::= atom quantifier?`
    fn piece(&mut self, depth: usize) -> Result<Ast, RegexError> {
        let atom = self.atom(depth)?;
        let (min, max) = match self.peek() {
            Some('?') => (0, Some(1)),
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('{') => {
                self.i += 1;
                let q = self.quantity()?;
                if self.peek() != Some('}') {
                    return Err(self.invalid("expected '}'"));
                }
                self.i += 1;
                return Ok(Ast::Repeat {
                    inner: Box::new(atom),
                    min: q.0,
                    max: q.1,
                });
            }
            _ => return Ok(atom),
        };
        self.i += 1;
        Ok(Ast::Repeat {
            inner: Box::new(atom),
            min,
            max,
        })
    }

    /// `quantity ::= quantRange | quantMin | QuantExact`
    fn quantity(&mut self) -> Result<(u32, Option<u32>), RegexError> {
        let n = self.number()?;
        if self.peek() != Some(',') {
            return Ok((n, Some(n)));
        }
        self.i += 1;
        if self.peek() == Some('}') {
            return Ok((n, None));
        }
        let m = self.number()?;
        if n > m {
            return Err(self.invalid("quantifier {n,m} with n > m"));
        }
        Ok((n, Some(m)))
    }

    /// `QuantExact ::= [0-9]+`
    fn number(&mut self) -> Result<u32, RegexError> {
        let start = self.i;
        let mut v: u32 = 0;
        while let Some(c) = self.peek() {
            let Some(d) = c.to_digit(10) else { break };
            v = v
                .checked_mul(10)
                .and_then(|x| x.checked_add(d))
                .ok_or(RegexError::Refused(Refusal::TooLarge))?;
            self.i += 1;
        }
        if self.i == start {
            return Err(self.invalid("expected a number"));
        }
        Ok(v)
    }

    /// `atom ::= NormalChar | charClass | '(' regExp ')'`
    fn atom(&mut self, depth: usize) -> Result<Ast, RegexError> {
        let Some(c) = self.peek() else {
            return Err(self.invalid("expected an atom"));
        };
        match c {
            '(' => {
                self.i += 1;
                let inner = self.reg_exp(depth + 1)?;
                if self.peek() != Some(')') {
                    return Err(self.invalid("expected ')'"));
                }
                self.i += 1;
                Ok(inner)
            }
            '[' => Ok(Ast::Class(self.char_class_expr(0)?)),
            '.' => {
                self.i += 1;
                // WildcardEsc: every character except \n and \r.
                Ok(Ast::Class(IntervalSet::sigma().difference(
                    &IntervalSet::single(0xA).union(&IntervalSet::single(0xD)),
                )))
            }
            '\\' => Ok(Ast::Class(self.escape()?)),
            // Not a NormalChar: `? * + { } ) | ]` cannot start an atom.
            '?' | '*' | '+' | '{' | '}' | ')' | '|' | ']' => {
                Err(self.invalid("unexpected metacharacter"))
            }
            _ => {
                self.i += 1;
                Ok(Ast::Class(IntervalSet::single(c as u32)))
            }
        }
    }

    /// An escape after `\`, outside or inside a character class (the same escapes in both).
    /// Returns the set it denotes. Strict: anything outside the grammar's escapes is
    /// invalid.
    fn escape(&mut self) -> Result<IntervalSet, RegexError> {
        debug_assert_eq!(self.peek(), Some('\\'));
        self.i += 1;
        let Some(c) = self.peek() else {
            return Err(self.invalid("trailing backslash"));
        };
        self.i += 1;
        let single = |cp: u32| Ok(IntervalSet::single(cp));
        match c {
            'n' => single(0xA),
            'r' => single(0xD),
            't' => single(0x9),
            '\\' | '|' | '.' | '?' | '*' | '+' | '(' | ')' | '{' | '}' | '-' | '[' | ']' | '^' => {
                single(c as u32)
            }
            's' => Ok(space()),
            'S' => Ok(space().complement()),
            'i' => Ok(unicode::name_start_char()),
            'I' => Ok(unicode::name_start_char().complement()),
            'c' => Ok(unicode::name_char()),
            'C' => Ok(unicode::name_char().complement()),
            'w' => Ok(unicode::word_char()),
            'W' => Ok(unicode::word_char().complement()),
            'd' => Ok(unicode::digit()),
            'D' => Ok(unicode::digit().complement()),
            'p' => self.char_prop(),
            'P' => Ok(self.char_prop()?.complement()),
            _ => {
                self.i -= 1;
                Err(self.invalid("escape outside the XSD grammar"))
            }
        }
    }

    /// After `\p` or `\P`: `'{' charProp '}'`, with `charProp ::= IsCategory | IsBlock`
    /// (`[85]`–`[96]`). Returns the set `\p{…}` denotes.
    fn char_prop(&mut self) -> Result<IntervalSet, RegexError> {
        if self.peek() != Some('{') {
            return Err(self.invalid("expected '{' after \\p or \\P"));
        }
        let start = self.i + 1;
        let Some(len) = self.s[start..].iter().position(|&c| c == '}') else {
            return Err(self.invalid("unterminated \\p{"));
        };
        let name: String = self.s[start..start + len].iter().collect();
        self.i = start + len + 1;
        if let Some(block) = name.strip_prefix("Is") {
            // `IsBlock ::= 'Is' [a-zA-Z0-9#x2D]+`
            if block.is_empty() || !block.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(self.invalid("malformed block name"));
            }
            return unicode::block(block).ok_or(RegexError::Refused(Refusal::UnknownBlock));
        }
        unicode::category(&name).ok_or_else(|| self.invalid("unknown category"))
    }

    /// `charClassExpr ::= '[' charGroup ']'`, with
    /// `charGroup ::= (posCharGroup | negCharGroup) ('-' charClassExpr)?`.
    ///
    /// A `-` is a literal only as the first character of the group (after any `^`) or as
    /// the last one before `]`; between two single characters it makes a range; before
    /// `[` it is subtraction, which ends the group. Any other `-` is refused as invalid:
    /// XSD 1.0 and 1.1 differ on some placements, so the strict reading is the one that
    /// can never accept what a validator rejects.
    fn char_class_expr(&mut self, depth: usize) -> Result<IntervalSet, RegexError> {
        debug_assert_eq!(self.peek(), Some('['));
        if depth > MAX_DEPTH {
            return Err(RegexError::Refused(Refusal::TooLarge));
        }
        self.i += 1;
        let negated = if self.peek() == Some('^') {
            self.i += 1;
            true
        } else {
            false
        };
        let mut items: Vec<(u32, u32)> = Vec::new();
        let mut parts = 0usize;
        loop {
            let Some(c) = self.peek() else {
                return Err(self.invalid("unterminated character class"));
            };
            match c {
                ']' => {
                    if parts == 0 {
                        return Err(self.invalid("empty character class"));
                    }
                    self.i += 1;
                    break;
                }
                '[' => return Err(self.invalid("unescaped '[' in a character class")),
                '-' => {
                    let next = self.s.get(self.i + 1).copied();
                    if next == Some('[') {
                        if parts == 0 {
                            return Err(self.invalid("subtraction from an empty group"));
                        }
                        // `'-' charClassExpr`, then the group's own `]`.
                        self.i += 1;
                        let subtracted = self.char_class_expr(depth + 1)?;
                        if self.peek() != Some(']') {
                            return Err(self.invalid("expected ']' after a subtraction"));
                        }
                        self.i += 1;
                        return Ok(group(items, negated).difference(&subtracted));
                    }
                    if parts == 0 || next == Some(']') {
                        // A literal hyphen at the start or the end of the group.
                        self.i += 1;
                        items.push((u32::from(b'-'), u32::from(b'-')));
                        parts += 1;
                        continue;
                    }
                    return Err(self.invalid("'-' inside a character class"));
                }
                '\\' => {
                    // A multi-character escape cannot be a range endpoint.
                    let multi = matches!(
                        self.s.get(self.i + 1),
                        Some('s' | 'S' | 'i' | 'I' | 'c' | 'C' | 'd' | 'D' | 'w' | 'W' | 'p' | 'P')
                    );
                    let esc = self.escape()?;
                    if multi {
                        if self.peek() == Some('-')
                            && !matches!(self.s.get(self.i + 1), Some(']' | '['))
                        {
                            return Err(self.invalid("a range cannot start at a class escape"));
                        }
                        items.extend_from_slice(esc.ranges());
                    } else {
                        let lo = esc.ranges()[0].0;
                        items.extend_from_slice(self.maybe_range(lo)?.ranges());
                    }
                    parts += 1;
                }
                _ => {
                    self.i += 1;
                    items.extend_from_slice(self.maybe_range(c as u32)?.ranges());
                    parts += 1;
                }
            }
        }
        Ok(group(items, negated))
    }

    /// After a single character `lo`: a range `lo-hi` if a `-` and a single character
    /// follow, else just `lo`.
    fn maybe_range(&mut self, lo: u32) -> Result<IntervalSet, RegexError> {
        if self.peek() != Some('-') {
            return Ok(IntervalSet::single(lo));
        }
        match self.s.get(self.i + 1).copied() {
            // `[a-]`: the hyphen is a literal at the end; `[a-[...]]` is subtraction. Both
            // are handled by the caller's loop.
            Some(']' | '[') | None => Ok(IntervalSet::single(lo)),
            Some('-') => Err(self.invalid("unescaped '-' as a range end")),
            Some('\\') => {
                self.i += 1; // the '-'
                let is_multi = matches!(
                    self.s.get(self.i + 1),
                    Some('s' | 'S' | 'i' | 'I' | 'c' | 'C' | 'd' | 'D' | 'w' | 'W' | 'p' | 'P')
                );
                if is_multi {
                    return Err(self.invalid("a range cannot end at a class escape"));
                }
                let hi = self.escape()?.ranges()[0].0;
                self.range_set(lo, hi)
            }
            Some(h) => {
                self.i += 2;
                self.range_set(lo, h as u32)
            }
        }
    }

    fn range_set(&self, lo: u32, hi: u32) -> Result<IntervalSet, RegexError> {
        if lo > hi {
            return Err(self.invalid("character range with lo > hi"));
        }
        Ok(IntervalSet::range(lo, hi))
    }
}

/// A `posCharGroup` / `negCharGroup` from its items. Normalised once: unioning item by item
/// is quadratic in the class size.
fn group(items: Vec<(u32, u32)>, negated: bool) -> IntervalSet {
    let set = IntervalSet::from_ranges(items);
    if negated { set.complement() } else { set }
}

/// `\s`: `[#x20#x9#xD#xA]`.
fn space() -> IntervalSet {
    IntervalSet::single(0x20)
        .union(&IntervalSet::single(0x9))
        .union(&IntervalSet::single(0xA))
        .union(&IntervalSet::single(0xD))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(p: &str) -> Ast {
        parse(p).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    #[test]
    fn accepts_the_grammar() {
        for p in [
            "",
            "a",
            "a|",
            "|",
            "()",
            "(a|b)*c+",
            "a{3}",
            "a{2,}",
            "a{0,5}",
            "[a-z]",
            "[^a-z]",
            "[-a]",
            "[a-]",
            "[\\-a]",
            "^a$",
            "a.b",
            "\\s\\S",
            "[\\s]",
            "[0-9]{4}-[0-9]{2}",
            "\\.\\\\\\|\\^\\[\\]\\{\\}\\(\\)\\?\\*\\+\\-",
            "[\\]\\[]",
            "a-b",
            "$",
        ] {
            ok(p);
        }
    }

    #[test]
    fn rejects_non_xsd_syntax() {
        for p in [
            "(?i)a", "a*?", "a+?", "(a)\\1", "a\\b", "\\~", "\\!", "\\#", "\\a", "\\z", "a\\", "[",
            "]", "a]", "{", "a{", "a{1", "a{,2}", "a{3,2}", "a**", "a{2}{3}", "(", ")", "(a", "a)",
            "[]", "[^]", "[a-c-e]", "[z-a]", "[--a]", "*", "+a", "?", "[a[]",
        ] {
            assert!(
                matches!(parse(p), Err(RegexError::Invalid { .. })),
                "{p:?} must be invalid, got {:?}",
                parse(p)
            );
        }
    }

    #[test]
    fn refuses_unknown_blocks_and_oversized_patterns() {
        for (p, r) in [
            ("\\p{IsFoo}", Refusal::UnknownBlock),
            ("\\P{IsNoBlock}", Refusal::UnknownBlock),
            // §G.4.2.3: the name is matched as written; no case folding.
            ("\\p{Isbasiclatin}", Refusal::UnknownBlock),
            ("\\p{IsBasiclatin}", Refusal::UnknownBlock),
            ("[\\p{IsGreekAndCoptic}a]", Refusal::UnknownBlock),
            ("(a{1000}){1000}", Refusal::TooLarge),
            ("a{99999999999}", Refusal::TooLarge),
            ("\u{1}", Refusal::NonChar),
        ] {
            assert_eq!(parse(p), Err(RegexError::Refused(r)), "{p:?}");
        }
    }

    #[test]
    fn unicode_escapes_parse_and_malformed_ones_are_invalid() {
        for p in [
            "\\p{L}",
            "\\p{Lu}",
            "\\P{Cn}",
            "\\p{C}",
            "\\p{IsBasicLatin}",
            "\\p{IsLatin-1Supplement}",
            "\\p{IsGreek}",
            "\\i\\c*",
            "[\\I\\C]",
            "\\w+\\W",
            "\\d{4}\\D",
            "[a-z-[aeiou]]",
            "[^a-[b]]",
            "[a-z-[b-y-[c]]]",
            "[\\p{L}-[\\p{Lu}]]",
            "[\\w-[\\d]]",
            "[a-c-[b]]",
        ] {
            ok(p);
        }
        for p in [
            "\\p{Cs}",
            "\\p{Lx}",
            "\\p{}",
            "\\p{Is}",
            "\\p{IsBasic Latin}",
            "\\p{IsBasic_Latin}",
            "\\pL",
            "\\p{L",
            "\\p",
            "[a-[b]-[c]]",
            "[a-[b]c]",
            "[-[a]]",
            "[a-[]]",
            "[a-[b]",
            "[a-\\d]",
            "[\\w-a]",
        ] {
            assert!(
                matches!(parse(p), Err(RegexError::Invalid { .. })),
                "{p:?} must be invalid, got {:?}",
                parse(p)
            );
        }
    }

    /// A multi-character escape is the same set bare and inside a class (XSD 1.1 §G.4.1).
    #[test]
    fn bare_and_bracketed_escapes_are_one_set() {
        for e in [
            "\\w", "\\W", "\\s", "\\S", "\\d", "\\D", "\\i", "\\I", "\\c", "\\C", "\\p{L}",
        ] {
            assert_eq!(ok(e), ok(&format!("[{e}]")), "{e}");
        }
    }

    #[test]
    fn subtraction_nests_and_negation_comes_first() {
        let set = |p: &str| match ok(p) {
            Ast::Class(c) => c,
            other => panic!("{p}: {other:?}"),
        };
        let chars =
            |c: &IntervalSet| -> String { ('a'..='z').filter(|&x| c.contains(x as u32)).collect() };
        assert_eq!(chars(&set("[a-z-[aeiou]]")), "bcdfghjklmnpqrstvwxyz");
        assert_eq!(chars(&set("[a-z-[b-y-[c]]]")), "acz");
        // {d} out of c-x, that out of b-y (leaving b, d, y), that out of a-z.
        assert_eq!(
            chars(&set("[a-z-[b-y-[c-x-[d]]]]")),
            "acefghijklmnopqrstuvwxz"
        );
        let neg = set("[^a-[b]]");
        assert!(!neg.contains('a' as u32) && !neg.contains('b' as u32) && neg.contains('c' as u32));
        assert!(
            set("[a-[a]]").is_empty(),
            "an empty difference is a valid empty class"
        );
        let deep = format!(
            "[a{}]",
            "-[a".repeat(MAX_DEPTH + 5) + &"]".repeat(MAX_DEPTH + 5)
        );
        assert_eq!(parse(&deep), Err(RegexError::Refused(Refusal::TooLarge)));
    }

    #[test]
    fn dot_and_space_follow_xsd() {
        let Ast::Class(dot) = ok(".") else { panic!() };
        assert!(!dot.contains(0xA) && !dot.contains(0xD) && dot.contains(0x9));
        assert!(dot.contains(0x1_F600));
        let Ast::Class(s) = ok("\\s") else { panic!() };
        assert_eq!(s.len(), 4);
        assert!(!s.contains(0xA0), "NBSP is not \\s");
        let Ast::Class(neg) = ok("[^a]") else {
            panic!()
        };
        assert!(!neg.contains('a' as u32) && neg.contains('b' as u32) && !neg.contains(0x0));
    }
}
