//! A string language: a canonical [`Dfa`] restricted to a length interval.
//!
//! Length facets are kept in closed form, never unrolled into states: `maxLength 8000`
//! (typical of schema-derived ontologies) is two integers, not 8,001 states. Length counts
//! **code points** (OWL 2 Structural Specification §2.3), not UTF-16 units.

use std::collections::HashMap;

use crate::class::{SIGMA, str_in_sigma};
use crate::dfa::{Dfa, State, StateId};
use crate::regex::parse;
use crate::{Budget, Error};

/// `{ w ∈ L(dfa) : min_len ≤ |w| ≤ max_len }`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Lang {
    dfa: Dfa,
    min_len: u64,
    /// `None` is unbounded.
    max_len: Option<u64>,
}

/// The number of strings in a language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// Exactly this many.
    Finite(u64),
    /// Finitely many, but more than `u64::MAX`.
    Overflow,
    /// Infinitely many.
    Infinite,
}

impl Count {
    /// Whether the language has at least `n` strings.
    #[must_use]
    pub fn at_least(self, n: u64) -> bool {
        match self {
            Self::Finite(c) => c >= n,
            Self::Overflow | Self::Infinite => true,
        }
    }
}

/// Which lengths a DFA accepts: lengths `0..prefix.len()` directly, then (unless the
/// sequence ended in the empty state set) a cycle starting at `cycle_start` of period
/// `cycle.len()`.
struct Lengths {
    acc: Vec<bool>,
    /// `Some(j)`: the reachable-state set at length `acc.len()` equals the one at `j`.
    /// `None`: no state is reachable at length `acc.len()` (no longer words).
    repeat_at: Option<usize>,
}

impl Lengths {
    fn accepts(&self, len: u64) -> bool {
        let n = self.acc.len() as u64;
        if len < n {
            return self.acc[usize::try_from(len).unwrap_or(usize::MAX)];
        }
        let Some(j) = self.repeat_at else {
            return false;
        };
        let j = j as u64;
        let p = n - j;
        let idx = j + (len - j) % p;
        self.acc[usize::try_from(idx).unwrap_or(usize::MAX)]
    }

    /// The least accepted length in `[lo, hi]`, if any.
    fn first_in(&self, lo: u64, hi: Option<u64>) -> Option<u64> {
        // Past `acc.len()` the pattern repeats with period ≤ acc.len(), so scanning
        // `acc.len()` lengths beyond `lo` covers every residue.
        let span = self.acc.len() as u64 + 1;
        let end = hi.map_or(lo.saturating_add(span), |h| h.min(lo.saturating_add(span)));
        (lo..=end).find(|&l| self.accepts(l))
    }

    /// The greatest accepted length in `[lo, hi]`, if the language is bounded there.
    fn last_in(&self, lo: u64, hi: u64) -> Option<u64> {
        let span = self.acc.len() as u64 + 1;
        let start = hi.saturating_sub(span).max(lo);
        (start..=hi).rev().find(|&l| self.accepts(l))
    }
}

impl Lang {
    /// Every string (Σ*).
    #[must_use]
    pub fn universal() -> Self {
        Self {
            dfa: Dfa::sigma_star(),
            min_len: 0,
            max_len: None,
        }
    }

    /// No string.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            dfa: Dfa::empty(),
            min_len: 0,
            max_len: None,
        }
    }

    /// The language of one XSD pattern. A single class under a counted repeat takes a
    /// closed form (`crate::repeat`): built directly when alone, or folded into the length
    /// interval where its explicit automaton is provably over the budget.
    pub fn from_pattern(pattern: &str, budget: &Budget) -> Result<Self, Error> {
        let ast = parse(pattern)?;
        if let Some((dfa, min, max)) = crate::repeat::closed_form(&ast, budget)? {
            check_size(&dfa, budget)?;
            return Self::new(dfa, min, max, budget);
        }
        Self::general(&ast, budget)
    }

    /// [`Self::from_pattern`] without the closed forms: the subset construction only. For
    /// differential tests (`tests/class_repeat.rs`).
    #[doc(hidden)]
    pub fn from_pattern_general(pattern: &str, budget: &Budget) -> Result<Self, Error> {
        Self::general(&parse(pattern)?, budget)
    }

    fn general(ast: &crate::regex::Ast, budget: &Budget) -> Result<Self, Error> {
        let dfa = Dfa::from_ast(ast, budget)?;
        check_size(&dfa, budget)?;
        Self::new(dfa, 0, None, budget)
    }

    /// The language of several patterns on one restriction: their **conjunction** (OWL 2
    /// Direct Semantics §2.2 Table 3; Structural Specification §7.5).
    pub fn from_patterns<'p>(
        patterns: impl IntoIterator<Item = &'p str>,
        budget: &Budget,
    ) -> Result<Self, Error> {
        let mut out = Self::universal();
        for p in patterns {
            out = out.intersect(&Self::from_pattern(p, budget)?, budget)?;
        }
        Ok(out)
    }

    /// Exactly these strings (a `DataOneOf` of string literals). `Ok(None)` if a word has a
    /// character outside Σ (it is in no string value space).
    pub fn from_words<'w>(
        words: impl IntoIterator<Item = &'w str>,
        budget: &Budget,
    ) -> Result<Option<Self>, Error> {
        let words: Vec<&str> = words.into_iter().collect();
        if !words.iter().all(|w| str_in_sigma(w)) {
            return Ok(None);
        }
        let Some(dfa) = Dfa::from_words(words, budget)? else {
            return Ok(None);
        };
        check_size(&dfa, budget)?;
        Ok(Some(Self::new(dfa, 0, None, budget)?))
    }

    /// Restrict to `min ≤ length ≤ max` (the `length`, `minLength` and `maxLength` facets).
    pub fn with_length(&self, min: u64, max: Option<u64>, budget: &Budget) -> Result<Self, Error> {
        let lo = self.min_len.max(min);
        let hi = match (self.max_len, max) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Self::new(self.dfa.clone(), lo, hi, budget)
    }

    /// Normalise: tighten the length interval to accepted lengths; the empty language is
    /// always [`Self::empty`]. Equal values mean equal languages; the converse is not
    /// promised, so callers decide equality with [`Self::is_subset`] both ways.
    ///
    /// Canonical **without** a length interval (two interval-free values are equal iff
    /// their languages are), but not with one: `(a*, [0,3])` and `a{0,3}` are the same
    /// language and different values. `from_pattern` values are interval-free except where
    /// a class repeat is folded (`crate::repeat`), which happens only when the explicit
    /// automaton is over the budget, so no interval-free value exists for that pattern under
    /// that budget. So a registry keyed by [`Self::content_hash`] will
    /// not deduplicate them, and an inequality of values or ids must never be read as an
    /// inequality of languages.
    fn new(dfa: Dfa, min_len: u64, max_len: Option<u64>, budget: &Budget) -> Result<Self, Error> {
        if max_len.is_some_and(|m| m < min_len) {
            return Ok(Self::empty());
        }
        let lengths = lengths(&dfa, budget)?;
        let Some(lo) = lengths.first_in(min_len, max_len) else {
            return Ok(Self::empty());
        };
        // An upper bound past every accepted length is no bound.
        let longest = longest(&dfa);
        let hi = match (max_len, longest) {
            (Some(m), Some(l)) if m >= l => None,
            (Some(m), _) => lengths.last_in(lo, m),
            (None, _) => None,
        };
        let lo = if lo == 0 || lengths.first_in(0, Some(lo - 1)).is_none() {
            0
        } else {
            lo
        };
        Ok(Self {
            dfa,
            min_len: lo,
            max_len: hi,
        })
    }

    /// Whether `s` is in the language. A string with a character outside Σ is in none.
    #[must_use]
    pub fn contains(&self, s: &str) -> bool {
        let n = s.chars().count() as u64;
        n >= self.min_len && self.max_len.is_none_or(|m| n <= m) && self.dfa.accepts(s)
    }

    /// Whether the language is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        // `new` maps every empty language to `Self::empty()`.
        self.dfa.is_empty_language()
    }

    /// Whether the language is Σ*.
    #[must_use]
    pub fn is_universal(&self) -> bool {
        *self == Self::universal()
    }

    /// The underlying automaton (without the length interval).
    #[must_use]
    pub fn dfa(&self) -> &Dfa {
        &self.dfa
    }

    /// The length interval.
    #[must_use]
    pub fn length_bounds(&self) -> (u64, Option<u64>) {
        (self.min_len, self.max_len)
    }

    /// `L(self) ∩ L(other)`.
    pub fn intersect(&self, other: &Self, budget: &Budget) -> Result<Self, Error> {
        let dfa = self.dfa.intersect(&other.dfa, budget)?;
        check_size(&dfa, budget)?;
        let lo = self.min_len.max(other.min_len);
        let hi = match (self.max_len, other.max_len) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        Self::new(dfa, lo, hi, budget)
    }

    /// `L(self) ∖ L(other)`. Exact; `other`'s length interval is folded into its automaton
    /// unless it already covers `self`'s, which may reach the budget.
    pub fn difference(&self, other: &Self, budget: &Budget) -> Result<Self, Error> {
        let covers = other.min_len <= self.min_len
            && match (other.max_len, self.max_len) {
                (None, _) => true,
                (Some(o), Some(s)) => o >= s,
                (Some(_), None) => false,
            };
        let other_dfa = if covers {
            other.dfa.clone()
        } else {
            other
                .dfa
                .intersect(&length_dfa(other.min_len, other.max_len, budget)?, budget)?
        };
        let dfa = self.dfa.difference(&other_dfa, budget)?;
        check_size(&dfa, budget)?;
        Self::new(dfa, self.min_len, self.max_len, budget)
    }

    /// The complement in Σ*.
    pub fn complement(&self, budget: &Budget) -> Result<Self, Error> {
        Self::universal().difference(self, budget)
    }

    /// `L(self) ⊆ L(other)`, without folding either length interval into an automaton:
    /// `self ⊆ D ∩ Len` iff `self ⊆ D` and every length `self` accepts is in `Len`.
    pub fn is_subset(&self, other: &Self, budget: &Budget) -> Result<bool, Error> {
        if self.is_empty() {
            return Ok(true);
        }
        let d = self.dfa.difference(&other.dfa, budget)?;
        if !Self::new(d, self.min_len, self.max_len, budget)?.is_empty() {
            return Ok(false);
        }
        let (shortest, longest) = self.length_extent(budget)?;
        Ok(shortest >= other.min_len
            && match (other.max_len, longest) {
                (None, _) => true,
                (Some(m), Some(l)) => l <= m,
                (Some(_), None) => false,
            })
    }

    /// The shortest and longest accepted lengths (`None`: unbounded) of a non-empty
    /// language.
    fn length_extent(&self, budget: &Budget) -> Result<(u64, Option<u64>), Error> {
        let lengths = lengths(&self.dfa, budget)?;
        let shortest = lengths
            .first_in(self.min_len, self.max_len)
            .ok_or(Error::Capped)?;
        // `new` keeps `max_len` only when it is itself an accepted length.
        let longest = match self.max_len {
            Some(m) => Some(m),
            None => longest(&self.dfa),
        };
        Ok((shortest, longest))
    }

    /// Whether the two languages share no string.
    pub fn is_disjoint(&self, other: &Self, budget: &Budget) -> Result<bool, Error> {
        Ok(self.intersect(other, budget)?.is_empty())
    }

    /// Every string of the language, if it is finite with at most `limit` strings
    /// (`Ok(None)` otherwise). Counts first, so the enumeration is bounded.
    pub fn words(&self, limit: usize, budget: &Budget) -> Result<Option<Vec<String>>, Error> {
        match self.count(budget)? {
            Count::Finite(n) if n <= limit as u64 => {}
            _ => return Ok(None),
        }
        let words = self
            .dfa
            .words_upto(self.min_len, self.max_len, limit, budget)?;
        // The count bounds the enumeration; a disagreement would be a bug, so refuse.
        Ok(words.filter(|w| w.iter().all(|w| self.contains(w))))
    }

    /// The number of strings.
    pub fn count(&self, budget: &Budget) -> Result<Count, Error> {
        let live = self.dfa.live();
        let max = if let Some(m) = self.max_len {
            m
        } else {
            if self.dfa.live_cycle(&live) {
                // A live cycle pumps accepted words past any length.
                return Ok(Count::Infinite);
            }
            // Acyclic: no accepted word is longer than the number of states.
            self.dfa.len() as u64
        };
        // Path-count DP by length, saturating; only live states matter.
        let n = self.dfa.len();
        let mut cur = vec![0u128; n];
        cur[0] = 1;
        let mut total: u128 = 0;
        let edges: u64 = self.dfa.states.iter().map(|s| s.trans.len() as u64).sum();
        for k in 0..=max {
            if k >= self.min_len {
                for (i, s) in self.dfa.states.iter().enumerate() {
                    if s.accept {
                        total = total.saturating_add(cur[i]);
                    }
                }
                if total > u128::from(u64::MAX) {
                    return Ok(Count::Overflow);
                }
            }
            if k == max || cur.iter().enumerate().all(|(i, &c)| c == 0 || !live[i]) {
                break;
            }
            budget.tick(edges)?;
            let mut next = vec![0u128; n];
            for (i, s) in self.dfa.states.iter().enumerate() {
                if cur[i] == 0 || !live[i] {
                    continue;
                }
                for &(lo, hi, t) in &s.trans {
                    if live[t as usize] {
                        let w = u128::from(hi - lo) + 1;
                        next[t as usize] =
                            next[t as usize].saturating_add(cur[i].saturating_mul(w));
                    }
                }
            }
            cur = next;
        }
        Ok(Count::Finite(u64::try_from(total).unwrap_or(u64::MAX)))
    }

    /// A stable byte serialisation of the representation, for content-derived ids. Equal
    /// bytes ⇔ equal values ⇒ equal languages. Unequal bytes do **not** imply unequal
    /// languages.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.min_len.to_le_bytes());
        out.extend_from_slice(&self.max_len.map_or(u64::MAX, |m| m).to_le_bytes());
        out.push(u8::from(self.max_len.is_some()));
        for s in &self.dfa.states {
            out.push(u8::from(s.accept));
            out.extend_from_slice(&(s.trans.len() as u64).to_le_bytes());
            for &(lo, hi, t) in &s.trans {
                out.extend_from_slice(&lo.to_le_bytes());
                out.extend_from_slice(&hi.to_le_bytes());
                out.extend_from_slice(&t.to_le_bytes());
            }
        }
        out
    }

    /// A stable 64-bit FNV-1a hash of [`Self::canonical_bytes`]. A registry keyed by it must
    /// compare the bytes on a hit: a collision is a refusal, never an alias.
    #[must_use]
    pub fn content_hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in self.canonical_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    }
}

fn check_size(dfa: &Dfa, budget: &Budget) -> Result<(), Error> {
    let t: usize = dfa.states.iter().map(|s| s.trans.len()).sum();
    if dfa.len() > budget.states || t > budget.transitions {
        Err(Error::Capped)
    } else {
        Ok(())
    }
}

/// The accepted-length structure of `dfa`: the sequence of reachable-state sets by length
/// is deterministic, so it ends in ∅ or repeats.
fn lengths(dfa: &Dfa, budget: &Budget) -> Result<Lengths, Error> {
    let live = dfa.live();
    let mut seen: HashMap<Vec<StateId>, usize> = HashMap::new();
    let mut acc = Vec::new();
    let mut cur: Vec<StateId> = if live[0] { vec![0] } else { Vec::new() };
    loop {
        if cur.is_empty() {
            return Ok(Lengths {
                acc,
                repeat_at: None,
            });
        }
        if let Some(&j) = seen.get(&cur) {
            return Ok(Lengths {
                acc,
                repeat_at: Some(j),
            });
        }
        if acc.len() > budget.states.saturating_mul(4) {
            return Err(Error::Capped);
        }
        seen.insert(cur.clone(), acc.len());
        acc.push(cur.iter().any(|&s| dfa.states[s as usize].accept));
        let mut next: Vec<StateId> = Vec::new();
        for &s in &cur {
            let tr = &dfa.states[s as usize].trans;
            budget.tick(tr.len() as u64)?;
            next.extend(tr.iter().map(|t| t.2).filter(|&t| live[t as usize]));
        }
        next.sort_unstable();
        next.dedup();
        cur = next;
    }
}

/// The longest accepted word's length, or `None` if unbounded (a live cycle) or empty.
fn longest(dfa: &Dfa) -> Option<u64> {
    let live = dfa.live();
    if !live[0] || dfa.live_cycle(&live) {
        return None;
    }
    // Longest path in the live DAG from the start to an accepting state: relax in
    // topological order (Kahn), iteratively.
    let n = dfa.len();
    let mut indeg = vec![0usize; n];
    for (s, st) in dfa.states.iter().enumerate() {
        if live[s] {
            for &(_, _, t) in &st.trans {
                if live[t as usize] {
                    indeg[t as usize] += 1;
                }
            }
        }
    }
    let mut dist: Vec<Option<u64>> = vec![None; n];
    dist[0] = Some(0);
    let mut ready: Vec<usize> = (0..n).filter(|&s| live[s] && indeg[s] == 0).collect();
    let mut best = None;
    while let Some(s) = ready.pop() {
        if let Some(d) = dist[s]
            && dfa.states[s].accept
        {
            best = Some(best.map_or(d, |b: u64| b.max(d)));
        }
        for &(_, _, t) in &dfa.states[s].trans {
            let t = t as usize;
            if !live[t] {
                continue;
            }
            if let Some(d) = dist[s] {
                dist[t] = Some(dist[t].map_or(d + 1, |x| x.max(d + 1)));
            }
            indeg[t] -= 1;
            if indeg[t] == 0 {
                ready.push(t);
            }
        }
    }
    best
}

/// The DFA of all strings with `min ≤ length ≤ max`, built directly (never via the regex
/// unroller). Costs `max(min, max) + 2` states.
fn length_dfa(min: u64, max: Option<u64>, budget: &Budget) -> Result<Dfa, Error> {
    let top = max.unwrap_or(min);
    let n = usize::try_from(top)
        .map_err(|_| Error::Capped)?
        .saturating_add(2);
    if n > budget.states {
        return Err(Error::Capped);
    }
    let all = |t: usize| -> Vec<(u32, u32, StateId)> {
        let t = StateId::try_from(t).unwrap_or(0);
        SIGMA.iter().map(|&(lo, hi)| (lo, hi, t)).collect()
    };
    let states: Vec<State> = (0..n)
        .map(|i| {
            let iu = i as u64;
            match max {
                Some(m) => State {
                    // States 0..=m count; m + 1 is dead.
                    accept: iu >= min && iu <= m,
                    trans: all((i + 1).min(n - 1)),
                },
                None => State {
                    accept: iu >= min,
                    trans: all((i + 1).min(usize::try_from(min).unwrap_or(0))),
                },
            }
        })
        .collect();
    Dfa::from_states(states).minimise(budget)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lang(p: &str) -> Lang {
        Lang::from_pattern(p, &Budget::default()).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    #[test]
    fn non_char_code_points_are_in_no_language() {
        // U+000B, U+000C, U+0000, U+FFFE, U+FFFF are not XML `Char`s: no pattern, negated
        // class or complement may accept them.
        for p in [".", "[^a]", "\\S", ".*", "[^\\s]"] {
            let l = lang(p);
            for bad in ["\u{B}", "\u{C}", "\u{0}", "\u{FFFE}", "\u{FFFF}", "\u{1F}"] {
                assert!(!l.contains(bad), "{p:?} accepts {bad:?}");
            }
        }
        let c = lang("a")
            .complement(&Budget::default())
            .expect("complement");
        assert!(!c.contains("\u{B}") && c.contains("b"));
        assert!(!Lang::universal().contains("x\u{FFFF}"));
    }

    #[test]
    fn counts() {
        let b = Budget::default();
        let n = |p: &str| lang(p).count(&b).expect("count");
        assert_eq!(n("[ab]{0,3}"), Count::Finite(15));
        assert_eq!(n("a|b|ab"), Count::Finite(3));
        assert_eq!(n(""), Count::Finite(1));
        assert_eq!(n("a*"), Count::Infinite);
        assert_eq!(n("[a-z]"), Count::Finite(26));
        assert_eq!(n(".{5}"), Count::Overflow);
        // Closed-form length: maxLength 8000 over a unary language is 8,001 strings, and
        // costs no states.
        let a = lang("a*").with_length(0, Some(8000), &b).expect("len");
        assert_eq!(a.count(&b).expect("count"), Count::Finite(8001));
        assert_eq!(a.dfa().len(), 2);
        // Σ* with maxLength 8000 overflows at once.
        let s = Lang::universal()
            .with_length(0, Some(8000), &b)
            .expect("len");
        assert_eq!(s.count(&b).expect("count"), Count::Overflow);
        // length 3 over [ab]: 8.
        let l3 = lang("[ab]*").with_length(3, Some(3), &b).expect("len");
        assert_eq!(l3.count(&b).expect("count"), Count::Finite(8));
    }

    #[test]
    fn lengths_normalise_and_empty_is_canonical() {
        let b = Budget::default();
        // Bounds past the language are dropped; impossible bounds give the empty language.
        assert_eq!(
            lang("abc").with_length(0, Some(10), &b).expect("len"),
            lang("abc")
        );
        assert_eq!(
            lang("abc").with_length(1, None, &b).expect("len"),
            lang("abc")
        );
        assert_eq!(
            lang("abc").with_length(4, None, &b).expect("len"),
            Lang::empty()
        );
        assert_eq!(
            lang("(aa)*").with_length(3, Some(3), &b).expect("len"),
            Lang::empty()
        );
        assert_eq!(
            lang("a*").with_length(5, Some(2), &b).expect("len"),
            Lang::empty()
        );
        assert!(
            lang("[ab]")
                .intersect(&lang("[cd]"), &b)
                .expect("x")
                .is_empty()
        );
        // Repeated patterns are a conjunction.
        let both = Lang::from_patterns(["[a-c]*", "a*b?"], &b).expect("and");
        assert!(both.contains("aab") && !both.contains("c") && !both.contains("ba"));
    }

    #[test]
    fn words_enumerates_small_finite_languages() {
        let b = Budget::default();
        let mut w = lang("a[bc]d?")
            .words(10, &b)
            .expect("words")
            .expect("finite");
        w.sort();
        assert_eq!(w, ["ab", "abd", "ac", "acd"]);
        assert_eq!(lang("a[bc]d?").words(3, &b), Ok(None), "over the limit");
        assert_eq!(lang("a*").words(1000, &b), Ok(None), "infinite");
        let l = lang("a*").with_length(2, Some(4), &b).expect("len");
        let mut w = l.words(10, &b).expect("words").expect("finite");
        w.sort();
        assert_eq!(w, ["aa", "aaa", "aaaa"]);
        assert_eq!(Lang::empty().words(10, &b), Ok(Some(Vec::new())));
        assert_eq!(lang("").words(10, &b), Ok(Some(vec![String::new()])));
        assert_eq!(lang(".").words(1000, &b), Ok(None), "wide class");
        // #728 review F3: a wide class that is dead under the interval does not refuse.
        let l = lang("a|[^b]{5}").with_length(0, Some(1), &b).expect("len");
        assert_eq!(l.words(10, &b), Ok(Some(vec!["a".to_string()])));
        let l = lang("ab|[^b]{2}c")
            .with_length(0, Some(2), &b)
            .expect("len");
        assert_eq!(l.words(10, &b), Ok(Some(vec!["ab".to_string()])));
    }

    #[test]
    fn from_words_is_canonical_and_cheap_on_wide_alphabets() {
        let b = Budget::default();
        // Same language as a pattern: equal values.
        let ws = Lang::from_words(["ab", "abd", "ac", "acd"], &b)
            .expect("w")
            .expect("Σ");
        assert_eq!(ws, lang("a[bc]d?"));
        assert_eq!(
            Lang::from_words(["", "a"], &b).expect("w").expect("Σ"),
            lang("a?")
        );
        assert_eq!(
            Lang::from_words([], &b).expect("w").expect("Σ"),
            Lang::empty()
        );
        assert_eq!(Lang::from_words(["x\u{FFFF}"], &b), Ok(None));
        // #724 re-review: 500 random 4-character CJK words.
        let mut seed: u32 = 722;
        let words: Vec<String> = (0..500)
            .map(|_| {
                (0..4)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                        char::from_u32(0x4E00 + (seed >> 8) % 20_000).expect("cjk")
                    })
                    .collect()
            })
            .collect();
        let start = std::time::Instant::now();
        let cjk = Lang::from_words(words.iter().map(String::as_str), &b)
            .expect("w")
            .expect("Σ");
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "{:?}",
            start.elapsed()
        );
        let distinct: std::collections::BTreeSet<&String> = words.iter().collect();
        assert_eq!(
            cjk.count(&b).expect("count"),
            Count::Finite(distinct.len() as u64)
        );
        assert!(words.iter().all(|w| cjk.contains(w)) && !cjk.contains("abcd"));
    }

    #[test]
    fn intersect_takes_the_tighter_bounds() {
        // #724 review F4: both operands carry a max length.
        let b = Budget::default();
        let x = lang("a*").with_length(1, Some(5), &b).expect("len");
        let y = lang("a*").with_length(3, Some(7), &b).expect("len");
        for z in [
            x.intersect(&y, &b).expect("∩"),
            y.intersect(&x, &b).expect("∩"),
        ] {
            let got: Vec<usize> = (0..10).filter(|&n| z.contains(&"a".repeat(n))).collect();
            assert_eq!(got, vec![3, 4, 5]);
            assert_eq!(z.count(&b).expect("count"), Count::Finite(3));
        }
    }

    #[test]
    fn count_overflow_boundary() {
        // #724 review F4: 2^0 + … + 2^63 = u64::MAX fits; 2^64 does not.
        let b = Budget::default();
        assert_eq!(
            lang("[ab]{0,63}").count(&b).expect("count"),
            Count::Finite(u64::MAX)
        );
        assert_eq!(lang("[ab]{64}").count(&b).expect("count"), Count::Overflow);
        assert_eq!(
            lang("[ab]{63}").count(&b).expect("count"),
            Count::Finite(1 << 63)
        );
    }

    #[test]
    fn difference_folds_the_subtrahend_length() {
        let b = Budget::default();
        let x = lang("a*").with_length(1, Some(5), &b).expect("len");
        let y = lang("a*").with_length(2, Some(3), &b).expect("len");
        let d = x.difference(&y, &b).expect("diff");
        let got: Vec<usize> = (0..8).filter(|&n| d.contains(&"a".repeat(n))).collect();
        assert_eq!(got, vec![1, 4, 5]);
        assert!(y.is_subset(&x, &b).expect("sub") && !x.is_subset(&y, &b).expect("sub"));
    }

    #[test]
    fn canonical_form_is_representation_independent() {
        for (p, q) in [
            ("[ab]", "a|b"),
            ("a*", "(a*)*"),
            ("(ab|a)*", "(a|ab)*"),
            ("a?a?", "a{0,2}"),
            ("[a-c][d-f]", "(a|b|c)(d|e|f)"),
            (
                "[^a]",
                "[\\t-`b-\\x{10FFFF}]"
                    .replace("\\x{10FFFF}", "\u{10FFFF}")
                    .as_str(),
            ),
        ] {
            let (l, m) = (lang(p), lang(q));
            assert_eq!(l, m, "{p:?} / {q:?}");
            assert_eq!(l.content_hash(), m.content_hash());
        }
        assert_ne!(lang("a").content_hash(), lang("b").content_hash());
    }

    #[test]
    fn budget_refuses_instead_of_guessing() {
        let tiny = Budget::new(8, 64, 100, 1_000_000);
        assert_eq!(
            Lang::from_pattern("([ab]c?){10}", &tiny),
            Err(Error::Capped)
        );
        // A class under a counted repeat is folded into the length interval instead (#722):
        // exact within the same budget, so not a guess.
        let ab10 = Lang::from_pattern("[ab]{10}", &tiny).expect("folded");
        assert_eq!(ab10.length_bounds(), (10, Some(10)));
        assert!(ab10.contains("abababbbba"));
        assert!(!ab10.contains("ababababa") && !ab10.contains("abababababa"));
        assert!(!ab10.contains("abababcbba"));
        let tiny_work = Budget::new(4_096, 65_536, 100_000, 10);
        assert_eq!(
            Lang::from_pattern("(a|b)*c(a|b){5}", &tiny_work),
            Err(Error::Capped)
        );
    }
}
