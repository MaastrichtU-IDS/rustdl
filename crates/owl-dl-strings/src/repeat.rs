//! Closed forms for one character class under a counted repeat (#722).
//!
//! `[\p{L}\p{N} ]{1,255}` (a `varchar(255)` column in a schema-derived ontology) has a
//! minimal automaton of 257 states with ~1,500 transitions each, over the default budget,
//! and the general construction unrolls 255 copies of the class before it finds that out.
//! Two closed forms avoid the unrolling.
//!
//! - **Fold** into [`Lang`](crate::Lang)'s length interval. If a pattern is a sequence
//!   `P₁·C{m,n}·P₂` in which `C` is one class and every word of `P₁` has one length `ℓ₁`
//!   and every word of `P₂` one length `ℓ₂`, then a word's length fixes how many
//!   characters the repeat matched, so
//!   `L = L(P₁·C*·P₂) ∩ { w : ℓ₁+m+ℓ₂ ≤ |w| ≤ ℓ₁+n+ℓ₂ }` exactly: the small automaton of
//!   `P₁·C*·P₂` and a length interval. The fold is used **only** when a lower bound on the
//!   explicit minimal automaton is already over the budget ([`Shape::explicit_lower_bound`]),
//!   so the general path could never decide that pattern, and every value it decides is
//!   unchanged. (A folded value carries a length interval, so like every such value it is
//!   not canonical across representations: see `Lang::new`.)
//! - **Chain**: a pattern that is `C{m,n}` or `C{m,}` alone, within the budget, gets its
//!   minimal automaton built directly (the counting states and a dead one) and numbered by
//!   the same minimisation as the general path, so the two are structurally equal.

use crate::class::IntervalSet;
use crate::dfa::{Dfa, State, StateId};
use crate::regex::Ast;
use crate::{Budget, Error};

/// The language of `ast` as `L(dfa) ∩ { w : min ≤ |w| ≤ max }`, when a closed form applies;
/// `Ok(None)` sends the caller to the general construction.
pub(crate) fn closed_form(
    ast: &Ast,
    budget: &Budget,
) -> Result<Option<(Dfa, u64, Option<u64>)>, Error> {
    let parts = flatten(ast);
    let Some(shape) = Shape::of(&parts) else {
        return Ok(None);
    };
    let (states, transitions) = shape.explicit_lower_bound();
    if states > budget.states as u64 || transitions > budget.transitions as u64 {
        let mut folded: Vec<Ast> = parts.iter().map(|&p| p.clone()).collect();
        folded[shape.at] = Ast::Repeat {
            inner: Box::new(Ast::Class(shape.class.clone())),
            min: 0,
            max: None,
        };
        let dfa = Dfa::from_ast(&Ast::Concat(folded), budget)?;
        let min = shape.fixed + u64::from(shape.min);
        let max = shape.max.map(|n| shape.fixed + u64::from(n));
        return Ok(Some((dfa, min, max)));
    }
    if parts.len() == 1 {
        return Ok(Some((
            chain(&shape.class, shape.min, shape.max, budget)?,
            0,
            None,
        )));
    }
    Ok(None)
}

/// A sequence with one class repeat `C{min,max}` at `at`, every other part of one length
/// (`fixed` in total) and every part non-empty.
struct Shape {
    at: usize,
    class: IntervalSet,
    min: u32,
    max: Option<u32>,
    fixed: u64,
}

impl Shape {
    fn of(parts: &[&Ast]) -> Option<Self> {
        if !parts.iter().all(|p| non_empty(p)) {
            return None;
        }
        let mut best: Option<Self> = None;
        for (at, part) in parts.iter().enumerate() {
            let Ast::Repeat { inner, min, max } = part else {
                continue;
            };
            let Some(class) = as_class(inner) else {
                continue;
            };
            // The lower bound's proof needs a word through the repeat (#727 review F1):
            // `[a-[a]]{0,100}` is `ε`, two states, not 102.
            if class.is_empty() {
                continue;
            }
            let mut fixed: u64 = 0;
            let mut ok = true;
            for (j, other) in parts.iter().enumerate() {
                if j != at {
                    match fixed_len(other) {
                        Some(l) => fixed = fixed.saturating_add(l),
                        None => ok = false,
                    }
                }
            }
            let size = |s: &Shape| s.max.map_or(s.min, |n| n);
            let cand = Shape {
                at,
                class,
                min: *min,
                max: *max,
                fixed,
            };
            if ok && best.as_ref().is_none_or(|b| size(&cand) > size(b)) {
                best = Some(cand);
            }
        }
        best
    }

    /// A lower bound `(states, transitions)` on the minimal automaton of the pattern (the
    /// general path's result, which [`Lang`](crate::Lang) checks against the budget).
    ///
    /// Let `x` be a word of `P₁` and `c ∈ C`. Because `P₁` and `P₂` have fixed lengths, a
    /// word `u` is in `L` iff `j = |u| − ℓ₁ − ℓ₂` is in `[m, n]`, `u`'s first `ℓ₁`
    /// characters are in `P₁`, the next `j` are in `C` and the rest is in `P₂`. Let `qᵢ` be
    /// the state after `x·cⁱ`.
    ///
    /// - **States**, bounded: the prefixes of a longest word (length `H = ℓ₁+n+ℓ₂`) reach
    ///   `H + 1` distinct states (the residual after `k` characters has longest word
    ///   `H − k`), and a finite language also has a dead state: `H + 2`. Unbounded: the
    ///   prefixes of a shortest word (length `h = ℓ₁+m+ℓ₂`) reach `h + 1` distinct states
    ///   (shortest residual word `h − k`).
    /// - **Transitions**: for `i < n` (bounded) or `i < m` (unbounded), every `c' ∈ C`
    ///   takes `qᵢ` to `qᵢ₊₁` (same residual), and no character outside `C` does: after
    ///   `x·cⁱ·d` with `d ∉ C`, `d` must open `P₂`, so the residual holds only words of
    ///   length `ℓ₂ − 1` (or none, `i < m`), while `qᵢ₊₁`'s holds a longer one. So each
    ///   maximal range of `C` and each maximal range of `Σ ∖ C` is at least one entry of
    ///   `qᵢ`'s transition list (ranges are separated by a character with another target,
    ///   or by a non-character, and `merge` joins only adjacent ranges): at least
    ///   `r = |ranges(C)| + |ranges(Σ ∖ C)|` entries, in `n` (or `m`) distinct states.
    fn explicit_lower_bound(&self) -> (u64, u64) {
        let r = (self.class.ranges().len() + self.class.complement().ranges().len()) as u64;
        match self.max {
            Some(n) => (
                self.fixed.saturating_add(u64::from(n)).saturating_add(2),
                u64::from(n).saturating_mul(r),
            ),
            None => (
                self.fixed
                    .saturating_add(u64::from(self.min))
                    .saturating_add(1),
                u64::from(self.min).saturating_mul(r),
            ),
        }
    }
}

/// The minimal automaton of `class{min,max}`: counting states `0..=max` (or `0..=min`, the
/// last looping, when unbounded), accepting from `min`, and a dead state.
fn chain(class: &IntervalSet, min: u32, max: Option<u32>, budget: &Budget) -> Result<Dfa, Error> {
    let top = max.unwrap_or(min) as usize;
    let rest = class.complement();
    // The counting states, and a dead state unless `C = Σ` loops forever (#727 review F4).
    let reachable = top + 1 + usize::from(max.is_some() || !rest.is_empty());
    if reachable > budget.states {
        return Err(Error::Capped);
    }
    let dead = StateId::try_from(top + 1).map_err(|_| Error::Capped)?;
    let edges = |on_class: StateId| -> Vec<(u32, u32, StateId)> {
        let mut v: Vec<(u32, u32, StateId)> = class
            .ranges()
            .iter()
            .map(|&(lo, hi)| (lo, hi, on_class))
            .chain(rest.ranges().iter().map(|&(lo, hi)| (lo, hi, dead)))
            .collect();
        v.sort_unstable();
        v
    };
    let mut states: Vec<State> = Vec::with_capacity(top + 2);
    for i in 0..=top {
        let next = match max {
            Some(_) if i == top => dead,
            Some(_) => StateId::try_from(i + 1).map_err(|_| Error::Capped)?,
            None => StateId::try_from((i + 1).min(top)).map_err(|_| Error::Capped)?,
        };
        budget.tick((class.ranges().len() + rest.ranges().len()) as u64)?;
        states.push(State {
            accept: i >= min as usize,
            trans: edges(next),
        });
    }
    states.push(State {
        accept: false,
        trans: edges(dead)
            .into_iter()
            .map(|(lo, hi, _)| (lo, hi, dead))
            .collect(),
    });
    Dfa::from_states(states).minimise(budget)
}

/// The parts of a sequence, nested sequences flattened.
fn flatten(ast: &Ast) -> Vec<&Ast> {
    match ast {
        Ast::Concat(v) => v.iter().flat_map(flatten).collect(),
        other => vec![other],
    }
}

/// The class `ast` matches, if it matches exactly the one-character words of a class: a
/// class, a one-item group, or an alternation of such (`(a|[x-z])` is `[ax-z]`).
fn as_class(ast: &Ast) -> Option<IntervalSet> {
    match ast {
        Ast::Class(c) => Some(c.clone()),
        Ast::Concat(v) if v.len() == 1 => as_class(&v[0]),
        Ast::Alt(v) if !v.is_empty() => v.iter().try_fold(IntervalSet::empty(), |acc, x| {
            Some(acc.union(&as_class(x)?))
        }),
        _ => None,
    }
}

/// The length of every word of `ast`, if they all have one.
fn fixed_len(ast: &Ast) -> Option<u64> {
    match ast {
        Ast::Empty => Some(0),
        Ast::Class(_) => Some(1),
        Ast::Concat(v) => v
            .iter()
            .try_fold(0u64, |a, x| Some(a.saturating_add(fixed_len(x)?))),
        Ast::Alt(v) => {
            let first = fixed_len(v.first()?)?;
            v.iter()
                .all(|x| fixed_len(x) == Some(first))
                .then_some(first)
        }
        Ast::Repeat { inner, min, max } => {
            let l = fixed_len(inner)?;
            if l == 0 {
                Some(0)
            } else if *max == Some(*min) {
                Some(l.saturating_mul(u64::from(*min)))
            } else {
                None
            }
        }
    }
}

/// Whether `ast` matches some word.
fn non_empty(ast: &Ast) -> bool {
    match ast {
        Ast::Empty => true,
        Ast::Class(c) => !c.is_empty(),
        Ast::Concat(v) => v.iter().all(non_empty),
        Ast::Alt(v) => v.iter().any(non_empty),
        Ast::Repeat { inner, min, .. } => *min == 0 || non_empty(inner),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regex::parse;

    fn general(p: &str, budget: &Budget) -> Result<Dfa, Error> {
        Dfa::from_ast(&parse(p).expect("parse"), budget)
    }

    /// The chain is the general path's automaton, state for state, for every class shape
    /// and small bound (the canonicity differential).
    #[test]
    fn chain_equals_the_general_construction() {
        let classes = [
            "a",
            "[a-c]",
            "[^a]",
            ".",
            "[a-cx-z]",
            "\\p{Lu}",
            "[\\p{L}\\p{N} ]",
            "\\d",
            "\\i",
            "[^\\p{L}]",
            "[\\w-[\\p{L}]]",
        ];
        let big = Budget::new(1 << 20, 1 << 26, 1 << 20, u64::MAX);
        let mut checked = 0;
        for c in classes {
            let Ok(Ast::Class(set)) = parse(c) else {
                continue;
            };
            for (min, max) in [
                (0, Some(0)),
                (0, Some(1)),
                (1, Some(1)),
                (0, Some(5)),
                (2, Some(5)),
                (5, Some(5)),
                (3, Some(12)),
                (0, None),
                (1, None),
                (4, None),
            ] {
                let p = match max {
                    Some(n) => format!("{c}{{{min},{n}}}"),
                    None => format!("{c}{{{min},}}"),
                };
                let want = general(&p, &big).expect("general");
                let got = chain(&set, min, max, &big).expect("chain");
                assert_eq!(got, want, "{p}");
                checked += 1;
            }
        }
        assert!(checked >= 100, "{checked}");
        // An alternation of classes is their union.
        for (p, c) in [
            ("(a|[x-z]){2,5}", "[ax-z]"),
            ("(\\p{Lu}|\\d|_){0,4}", "[\\p{Lu}\\d_]"),
        ] {
            let Ok(Ast::Class(set)) = parse(c) else {
                panic!("{c}");
            };
            let (min, max) = if p.ends_with("{2,5}") {
                (2, Some(5))
            } else {
                (0, Some(4))
            };
            assert_eq!(
                chain(&set, min, max, &big).expect("chain"),
                general(p, &big).expect("general"),
                "{p}"
            );
        }
    }

    /// `[\\s\\S]{3,}` (every character) has no dead state: four states, and a budget of four
    /// states is enough (#727 review F4).
    #[test]
    fn chain_counts_the_dead_state_only_when_reachable() {
        let Ok(Ast::Class(all)) = parse("[\\s\\S]") else {
            panic!("class");
        };
        assert_eq!(all.ranges(), crate::class::IntervalSet::sigma().ranges());
        let four = Budget::new(4, 1 << 20, 1 << 20, u64::MAX);
        let d = chain(&all, 3, None, &four).expect("fits");
        assert_eq!(d.len(), 4);
        assert_eq!(chain(&all, 4, None, &four), Err(Error::Capped));
        let Ok(Ast::Class(a)) = parse("a") else {
            panic!("class");
        };
        assert_eq!(chain(&a, 2, None, &four).map(|d| d.len()), Ok(4));
        assert_eq!(chain(&a, 3, None, &four), Err(Error::Capped));
    }

    #[test]
    fn shapes() {
        let shape = |p: &str| {
            let ast = parse(p).expect("parse");
            let parts = flatten(&ast);
            Shape::of(&parts).map(|s| (s.at, s.min, s.max, s.fixed))
        };
        assert_eq!(shape("a{2,7}"), Some((0, 2, Some(7), 0)));
        assert_eq!(shape("x[ab]{3}y{0,4}z"), Some((2, 0, Some(4), 5)));
        assert_eq!(shape("(ab|cd)\\p{L}{1,}"), Some((1, 1, None, 2)));
        // Another part of variable length, an empty part, or no class repeat: no shape.
        assert_eq!(shape("a?b{2,7}"), None);
        assert_eq!(shape("(a|bc)b{2,7}"), None);
        assert_eq!(shape("[a-[a]]b{2,7}"), None);
        assert_eq!(shape("(ab){2,7}"), None);
        // Two counted repeats: only one may vary.
        assert_eq!(shape("a{1,3}b{1,3}"), None);
        assert_eq!(shape("a{3}b{1,3}"), Some((1, 1, Some(3), 3)));
        assert_eq!(shape("x(a|[bc]){0,9}"), Some((1, 0, Some(9), 1)));
        assert_eq!(shape("(a|bc){0,9}"), None);
        // An empty class matches no character: no shape, so no fold (#727 review F1).
        assert_eq!(shape("[a-[a]]{0,100}"), None);
        assert_eq!(shape("x[a-[a]]{0,50}y"), None);
    }
}
