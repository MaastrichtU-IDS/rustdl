//! String languages for rustdl's string datatypes (#722).
//!
//! This crate turns XSD `pattern` facets and length facets into exact finite-automaton
//! languages and decides what the reasoner needs about them: membership, emptiness,
//! intersection, difference, inclusion and the number of strings (finite, past `u64`, or
//! infinite). It makes **no reasoning decisions** and is not yet used by the reasoner.
//!
//! Soundness contract for callers: every operation either returns an exact answer or an
//! [`Error`]. An error means "no exact language"; it never means "empty" or "everything",
//! and a caller must keep its sound approximation when it sees one.
//!
//! - [`class`]: code-point interval sets and the alphabet Σ (XML 1.0 `Char`).
//! - [`regex`]: the XSD regex parser (XML Schema 1.1 Part 2, Appendix G), with strict
//!   escapes and explicit refusals.
//! - [`unicode`]: the sets behind `\p{…}`, `\i`, `\c`, `\w` and `\d`, from one checked-in
//!   Unicode 16.0.0 snapshot.
//! - [`dfa`]: complete, minimal, canonical DFAs over code-point intervals.
//! - [`lang`]: a language = a DFA plus a length interval in closed form, so a
//!   `maxLength 8000` facet costs nothing.

pub mod class;
pub mod dfa;
pub mod lang;
pub mod regex;
mod repeat;
pub mod unicode;
#[allow(clippy::unreadable_literal)]
mod unicode_tables;

use std::cell::Cell;

pub use dfa::Dfa;
pub use lang::{Count, Lang};
pub use regex::{Refusal, RegexError};

/// Why an operation has no exact answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The pattern is invalid or refused.
    #[error(transparent)]
    Regex(#[from] RegexError),
    /// A size or work bound in the [`Budget`] was reached.
    #[error("automaton budget reached")]
    Capped,
}

/// Size and work bounds. Every construction checks them; reaching one gives
/// [`Error::Capped`], which the caller reads as "no exact language".
#[derive(Debug)]
pub struct Budget {
    /// Most DFA states in any automaton built (dead state included).
    pub states: usize,
    /// Most transitions (interval edges) in any automaton built.
    pub transitions: usize,
    /// Most NFA states while compiling one pattern.
    pub nfa_states: usize,
    /// Most NFA-state entries stored across all subsets during one subset construction
    /// (each subset counts twice: its list and its index key). Bounds the memory of a
    /// blow-up such as `(a?){20000}`.
    pub subset_elems: usize,
    /// Most transitions in the automaton the subset construction builds before minimising
    /// it (#722 PR-U). A memory guard, set well above [`Budget::transitions`]: patterns
    /// such as `\w*\d\w{9}\w*` build ~3.5 million transitions and minimise to 12 states, and
    /// must still be decided. It stops a wide class under a repeat of thousands
    /// (`\p{L}{0,8000}` builds ~11 million), which would otherwise run until the work bound.
    pub built_transitions: usize,
    /// Most units of work (roughly, transitions and set entries visited) across all calls
    /// on this budget.
    pub work: u64,
    used: Cell<u64>,
}

impl Default for Budget {
    /// 16,384 states, 131,072 transitions, 100,000 NFA states, 2,000,000 stored subset
    /// entries, 50,000,000 work units. 16,384 states let a length interval up to ~16,000
    /// (`maxLength 8000` is typical) be folded exactly into an automaton.
    fn default() -> Self {
        Self::new(16_384, 131_072, 100_000, 50_000_000)
    }
}

impl Budget {
    /// A budget with explicit bounds (and 2,000,000 stored subset entries, 4,000,000
    /// transitions before minimisation).
    #[must_use]
    pub fn new(states: usize, transitions: usize, nfa_states: usize, work: u64) -> Self {
        Self {
            states,
            transitions,
            nfa_states,
            subset_elems: 2_000_000,
            built_transitions: 4_000_000,
            work,
            used: Cell::new(0),
        }
    }

    /// Spend `n` units of work.
    pub fn tick(&self, n: u64) -> Result<(), Error> {
        let u = self.used.get().saturating_add(n);
        self.used.set(u);
        if u > self.work {
            Err(Error::Capped)
        } else {
            Ok(())
        }
    }

    /// Units of work spent so far.
    #[must_use]
    pub fn used(&self) -> u64 {
        self.used.get()
    }
}
