//! Deterministic automata over code-point intervals.
//!
//! A [`Dfa`] is **complete** over Σ (every state has a transition for every character of
//! Σ, an explicit dead state included), **minimal**, and in **canonical form**, so two
//! automata for the same language are equal as values. The four conditions that make that
//! true (#722 design review):
//! 1. one fixed alphabet Σ ([`crate::class::SIGMA`]) for every automaton;
//! 2. an explicit dead state;
//! 3. a state's transitions are sorted and adjacent intervals with the same target are
//!    merged iff they are contiguous in code points (`hi + 1 == lo`), so the gaps in Σ
//!    always split a run and the split is the same for every automaton;
//! 4. states are numbered by a breadth-first walk from the start that visits each state's
//!    targets in code-point order.
//!
//! Inequality of two automata is still never read as inequality of their languages by any
//! caller: only a computed product decides that.

use std::collections::{HashMap, VecDeque};

use crate::class::{IntervalSet, SIGMA};
use crate::regex::Ast;
use crate::{Budget, Error};

/// A state's block and its transitions into blocks, during minimisation.
type Signature = (u32, Vec<(u32, u32, u32)>);

/// A state index.
pub type StateId = u32;

/// One state: whether it accepts, and its transitions `(lo, hi, target)`, sorted,
/// disjoint, covering Σ exactly.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct State {
    pub(crate) accept: bool,
    pub(crate) trans: Vec<(u32, u32, StateId)>,
}

/// A complete, minimal, canonical DFA over Σ. State 0 is the start.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Dfa {
    pub(crate) states: Vec<State>,
}

// ── Thompson NFA ─────────────────────────────────────────────────────────────

#[derive(Default)]
struct Nfa {
    eps: Vec<Vec<usize>>,
    trans: Vec<Vec<(IntervalSet, usize)>>,
}

impl Nfa {
    fn add(&mut self) -> usize {
        self.eps.push(Vec::new());
        self.trans.push(Vec::new());
        self.eps.len() - 1
    }

    /// A fragment `(start, end)` for `ast`. Counted repeats are unrolled; the parser has
    /// already bounded the unrolled size.
    fn build(&mut self, ast: &Ast, budget: &Budget) -> Result<(usize, usize), Error> {
        if self.eps.len() > budget.nfa_states {
            return Err(Error::Capped);
        }
        Ok(match ast {
            Ast::Empty => {
                let (s, e) = (self.add(), self.add());
                self.eps[s].push(e);
                (s, e)
            }
            Ast::Class(set) => {
                let (s, e) = (self.add(), self.add());
                if !set.is_empty() {
                    self.trans[s].push((set.clone(), e));
                }
                (s, e)
            }
            Ast::Concat(v) => {
                let (s, mut e) = self.build(&v[0], budget)?;
                for a in &v[1..] {
                    let (s2, e2) = self.build(a, budget)?;
                    self.eps[e].push(s2);
                    e = e2;
                }
                (s, e)
            }
            Ast::Alt(v) => {
                let (s, e) = (self.add(), self.add());
                for a in v {
                    let (s2, e2) = self.build(a, budget)?;
                    self.eps[s].push(s2);
                    self.eps[e2].push(e);
                }
                (s, e)
            }
            Ast::Repeat { inner, min, max } => {
                let (s, mut e) = {
                    let n = self.add();
                    (n, n)
                };
                for _ in 0..*min {
                    let (s2, e2) = self.build(inner, budget)?;
                    self.eps[e].push(s2);
                    e = e2;
                }
                match max {
                    None => {
                        // e → (inner)* → end
                        let end = self.add();
                        let (s2, e2) = self.build(inner, budget)?;
                        self.eps[e].push(s2);
                        self.eps[e].push(end);
                        self.eps[e2].push(s2);
                        self.eps[e2].push(end);
                        e = end;
                    }
                    Some(m) => {
                        let end = self.add();
                        for _ in *min..*m {
                            let (s2, e2) = self.build(inner, budget)?;
                            self.eps[e].push(s2);
                            self.eps[e].push(end);
                            e = e2;
                        }
                        self.eps[e].push(end);
                        e = end;
                    }
                }
                (s, e)
            }
        })
    }

    fn closure(&self, set: &mut Vec<usize>) {
        let mut stack = set.clone();
        let mut seen: std::collections::HashSet<usize> = set.iter().copied().collect();
        while let Some(s) = stack.pop() {
            for &t in &self.eps[s] {
                if seen.insert(t) {
                    set.push(t);
                    stack.push(t);
                }
            }
        }
        set.sort_unstable();
        set.dedup();
    }
}

/// Merge contiguous same-target intervals of a sorted transition list.
fn merge(trans: Vec<(u32, u32, StateId)>) -> Vec<(u32, u32, StateId)> {
    let mut out: Vec<(u32, u32, StateId)> = Vec::with_capacity(trans.len());
    for (lo, hi, t) in trans {
        if let Some(last) = out.last_mut()
            && last.2 == t
            && last.1.checked_add(1) == Some(lo)
        {
            last.1 = hi;
            continue;
        }
        out.push((lo, hi, t));
    }
    out
}

impl Dfa {
    /// The DFA for a parsed pattern: Thompson NFA, subset construction over the interval
    /// partition, then [`Self::minimise`].
    pub fn from_ast(ast: &Ast, budget: &Budget) -> Result<Self, Error> {
        let mut nfa = Nfa::default();
        let (start, end) = nfa.build(ast, budget)?;
        let mut first = vec![start];
        nfa.closure(&mut first);
        let mut index: HashMap<Vec<usize>, StateId> = HashMap::new();
        let mut sets: Vec<Vec<usize>> = Vec::new();
        let mut states: Vec<State> = Vec::new();
        let mut queue = VecDeque::new();
        let mut intern = |set: Vec<usize>,
                          sets: &mut Vec<Vec<usize>>,
                          queue: &mut VecDeque<StateId>|
         -> Result<StateId, Error> {
            if let Some(&id) = index.get(&set) {
                return Ok(id);
            }
            if sets.len() >= budget.states {
                return Err(Error::Capped);
            }
            let id = StateId::try_from(sets.len()).map_err(|_| Error::Capped)?;
            index.insert(set.clone(), id);
            sets.push(set);
            queue.push_back(id);
            Ok(id)
        };
        intern(first, &mut sets, &mut queue)?;
        while let Some(id) = queue.pop_front() {
            let set = sets[id as usize].clone();
            let labels: Vec<&(IntervalSet, usize)> =
                set.iter().flat_map(|&s| nfa.trans[s].iter()).collect();
            // Boundaries of every label and of Σ.
            let mut cuts: Vec<u32> = Vec::new();
            for &(lo, hi) in SIGMA {
                cuts.push(lo);
                cuts.push(hi + 1);
            }
            for (l, _) in &labels {
                for &(lo, hi) in l.ranges() {
                    cuts.push(lo);
                    cuts.push(hi + 1);
                }
            }
            cuts.sort_unstable();
            cuts.dedup();
            let mut trans = Vec::new();
            for w in cuts.windows(2) {
                let (lo, hi) = (w[0], w[1] - 1);
                if !crate::class::in_sigma(lo) {
                    continue; // segments never straddle Σ's edges: Σ's bounds are cuts
                }
                let mut target: Vec<usize> = labels
                    .iter()
                    .filter(|(l, _)| l.contains(lo))
                    .map(|&&(_, t)| t)
                    .collect();
                nfa.closure(&mut target);
                let t = intern(target, &mut sets, &mut queue)?;
                trans.push((lo, hi, t));
            }
            states.push(State {
                accept: set.contains(&end),
                trans: merge(trans),
            });
            if budget.tick(1).is_err() {
                return Err(Error::Capped);
            }
        }
        Self { states }.minimise(budget)
    }

    /// An automaton from raw states (transitions are merged here). Not yet minimal.
    pub(crate) fn from_states(states: Vec<State>) -> Self {
        Self {
            states: states
                .into_iter()
                .map(|s| State {
                    accept: s.accept,
                    trans: merge(s.trans),
                })
                .collect(),
        }
    }

    /// Σ*.
    #[must_use]
    pub fn sigma_star() -> Self {
        Self {
            states: vec![State {
                accept: true,
                trans: merge(SIGMA.iter().map(|&(lo, hi)| (lo, hi, 0)).collect()),
            }],
        }
    }

    /// ∅.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            states: vec![State {
                accept: false,
                trans: merge(SIGMA.iter().map(|&(lo, hi)| (lo, hi, 0)).collect()),
            }],
        }
    }

    /// Number of states (dead state included).
    #[must_use]
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// Never true: a DFA has a start state. (Here for clippy's `len_without_is_empty`;
    /// see [`Self::is_empty_language`].)
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// Whether the language is empty. Canonical form keeps only reachable states, so this
    /// is "no state accepts".
    #[must_use]
    pub fn is_empty_language(&self) -> bool {
        !self.states.iter().any(|s| s.accept)
    }

    /// The successor of `state` on `c`, or `None` if `c` is outside Σ.
    #[must_use]
    pub fn step(&self, state: StateId, c: u32) -> Option<StateId> {
        let tr = &self.states[state as usize].trans;
        let i = tr.partition_point(|&(lo, _, _)| lo <= c);
        (i > 0 && tr[i - 1].1 >= c).then(|| tr[i - 1].2)
    }

    /// Whether `s` is in the language. A character outside Σ is in no language.
    #[must_use]
    pub fn accepts(&self, s: &str) -> bool {
        let mut q: StateId = 0;
        for c in s.chars() {
            match self.step(q, c as u32) {
                Some(t) => q = t,
                None => return false,
            }
        }
        self.states[q as usize].accept
    }

    /// The complement within Σ*.
    #[must_use]
    pub fn complement(&self) -> Self {
        // Complete and minimal stays minimal; numbering is unchanged.
        Self {
            states: self
                .states
                .iter()
                .map(|s| State {
                    accept: !s.accept,
                    trans: s.trans.clone(),
                })
                .collect(),
        }
    }

    /// The product automaton, accepting where `f(accept_a, accept_b)`.
    #[allow(clippy::many_single_char_names)]
    pub fn product(
        &self,
        other: &Self,
        f: impl Fn(bool, bool) -> bool,
        budget: &Budget,
    ) -> Result<Self, Error> {
        let mut index: HashMap<(StateId, StateId), StateId> = HashMap::new();
        let mut pairs: Vec<(StateId, StateId)> = Vec::new();
        let mut queue = VecDeque::new();
        let mut states = Vec::new();
        let mut intern = |p: (StateId, StateId),
                          pairs: &mut Vec<(StateId, StateId)>,
                          queue: &mut VecDeque<StateId>|
         -> Result<StateId, Error> {
            if let Some(&id) = index.get(&p) {
                return Ok(id);
            }
            if pairs.len() >= budget.states {
                return Err(Error::Capped);
            }
            let id = StateId::try_from(pairs.len()).map_err(|_| Error::Capped)?;
            index.insert(p, id);
            pairs.push(p);
            queue.push_back(id);
            Ok(id)
        };
        intern((0, 0), &mut pairs, &mut queue)?;
        while let Some(id) = queue.pop_front() {
            let (a, b) = pairs[id as usize];
            let (ta, tb) = (
                &self.states[a as usize].trans,
                &other.states[b as usize].trans,
            );
            budget.tick((ta.len() + tb.len()) as u64)?;
            let (mut i, mut j) = (0, 0);
            let mut trans = Vec::with_capacity(ta.len().max(tb.len()));
            // Both lists cover exactly Σ, so they advance in step.
            while i < ta.len() && j < tb.len() {
                let lo = ta[i].0.max(tb[j].0);
                let hi = ta[i].1.min(tb[j].1);
                let t = intern((ta[i].2, tb[j].2), &mut pairs, &mut queue)?;
                trans.push((lo, hi, t));
                match ta[i].1.cmp(&tb[j].1) {
                    std::cmp::Ordering::Less => i += 1,
                    std::cmp::Ordering::Greater => j += 1,
                    std::cmp::Ordering::Equal => {
                        i += 1;
                        j += 1;
                    }
                }
            }
            states.push(State {
                accept: f(
                    self.states[a as usize].accept,
                    other.states[b as usize].accept,
                ),
                trans: merge(trans),
            });
        }
        Self { states }.minimise(budget)
    }

    /// `L(self) ∩ L(other)`.
    pub fn intersect(&self, other: &Self, budget: &Budget) -> Result<Self, Error> {
        self.product(other, |a, b| a && b, budget)
    }

    /// `L(self) ∪ L(other)`.
    pub fn union(&self, other: &Self, budget: &Budget) -> Result<Self, Error> {
        self.product(other, |a, b| a || b, budget)
    }

    /// `L(self) ∖ L(other)`.
    pub fn difference(&self, other: &Self, budget: &Budget) -> Result<Self, Error> {
        self.product(other, |a, b| a && !b, budget)
    }

    /// `L(self) ⊆ L(other)`.
    pub fn is_subset(&self, other: &Self, budget: &Budget) -> Result<bool, Error> {
        Ok(self.difference(other, budget)?.is_empty_language())
    }

    /// Minimise (Moore partition refinement over interval-labelled transitions) and put in
    /// canonical form.
    pub(crate) fn minimise(self, budget: &Budget) -> Result<Self, Error> {
        let n = self.states.len();
        let mut block: Vec<u32> = self.states.iter().map(|s| u32::from(s.accept)).collect();
        let mut count = {
            let mut v = block.clone();
            v.sort_unstable();
            v.dedup();
            v.len()
        };
        loop {
            budget.tick(n as u64)?;
            let mut sig_index: HashMap<Signature, u32> = HashMap::new();
            let mut next = Vec::with_capacity(n);
            for s in &self.states {
                let sig_trans = merge(
                    s.trans
                        .iter()
                        .map(|&(lo, hi, t)| (lo, hi, block[t as usize]))
                        .collect(),
                );
                let key = (block[next.len()], sig_trans);
                let fresh = u32::try_from(sig_index.len()).map_err(|_| Error::Capped)?;
                let b = *sig_index.entry(key).or_insert(fresh);
                next.push(b);
            }
            let new_count = sig_index.len();
            block = next;
            if new_count == count {
                break;
            }
            count = new_count;
        }
        // Quotient, then canonical BFS numbering from the start's block.
        let mut rep: Vec<Option<usize>> = vec![None; count];
        for (i, &b) in block.iter().enumerate() {
            rep[b as usize].get_or_insert(i);
        }
        let mut order: Vec<u32> = Vec::new();
        let mut number: HashMap<u32, StateId> = HashMap::new();
        let mut queue = VecDeque::new();
        number.insert(block[0], 0);
        order.push(block[0]);
        queue.push_back(block[0]);
        while let Some(b) = queue.pop_front() {
            let s = &self.states[rep[b as usize].unwrap_or(0)];
            for &(_, _, t) in &s.trans {
                let tb = block[t as usize];
                if let std::collections::hash_map::Entry::Vacant(e) = number.entry(tb) {
                    e.insert(StateId::try_from(order.len()).map_err(|_| Error::Capped)?);
                    order.push(tb);
                    queue.push_back(tb);
                }
            }
        }
        let states = order
            .iter()
            .map(|&b| {
                let s = &self.states[rep[b as usize].unwrap_or(0)];
                State {
                    accept: s.accept,
                    trans: merge(
                        s.trans
                            .iter()
                            .map(|&(lo, hi, t)| (lo, hi, number[&block[t as usize]]))
                            .collect(),
                    ),
                }
            })
            .collect();
        Ok(Self { states })
    }

    /// The DFA accepting exactly `words` (each must be in Σ*; else `None`).
    pub fn from_words<'w>(
        words: impl IntoIterator<Item = &'w str>,
        budget: &Budget,
    ) -> Result<Option<Self>, Error> {
        let mut out = Self::empty();
        for w in words {
            if !crate::class::str_in_sigma(w) {
                return Ok(None);
            }
            let ast = Ast::Concat(
                w.chars()
                    .map(|c| Ast::Class(IntervalSet::single(c as u32)))
                    .chain(std::iter::once(Ast::Empty))
                    .collect(),
            );
            out = out.union(&Self::from_ast(&ast, budget)?, budget)?;
        }
        Ok(Some(out))
    }

    /// The states that can reach an accepting state.
    pub(crate) fn live(&self) -> Vec<bool> {
        let n = self.states.len();
        let mut rev: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, s) in self.states.iter().enumerate() {
            for &(_, _, t) in &s.trans {
                rev[t as usize].push(i);
            }
        }
        let mut live: Vec<bool> = self.states.iter().map(|s| s.accept).collect();
        let mut stack: Vec<usize> = (0..n).filter(|&i| live[i]).collect();
        while let Some(t) = stack.pop() {
            for &s in &rev[t] {
                if !live[s] {
                    live[s] = true;
                    stack.push(s);
                }
            }
        }
        live
    }

    /// Whether the live part of the automaton has a cycle (the language is infinite iff so).
    pub(crate) fn live_cycle(&self, live: &[bool]) -> bool {
        // Iterative DFS with colours over live states (all states are reachable).
        let n = self.states.len();
        let mut colour = vec![0u8; n]; // 0 new, 1 on stack, 2 done
        for root in 0..n {
            if !live[root] || colour[root] != 0 {
                continue;
            }
            let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
            colour[root] = 1;
            while let Some(&mut (s, ref mut k)) = stack.last_mut() {
                let tr = &self.states[s].trans;
                if *k < tr.len() {
                    let t = tr[*k].2 as usize;
                    *k += 1;
                    if !live[t] {
                        continue;
                    }
                    match colour[t] {
                        1 => return true,
                        0 => {
                            colour[t] = 1;
                            stack.push((t, 0));
                        }
                        _ => {}
                    }
                } else {
                    colour[s] = 2;
                    stack.pop();
                }
            }
        }
        false
    }
}
