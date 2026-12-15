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

/// The largest `states × atoms` table [`Dfa::minimise`] builds for Hopcroft's algorithm
/// (about 8 bytes per entry, ×2); past it, Moore's metered refinement is used.
const HOPCROFT_TABLE: usize = 4_000_000;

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
    /// `(class id, target)`: a class is stored once in `classes` however many times a
    /// counted repeat unrolls it (#724 review: a 17,000-range class unrolled 9,990 times
    /// must not be copied 9,990 times).
    trans: Vec<Vec<(u32, usize)>>,
    classes: Vec<IntervalSet>,
    /// Class id by the address of its `Ast::Class` node, which is stable during `build`.
    class_of: HashMap<usize, u32>,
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
                    let key = std::ptr::from_ref(set) as usize;
                    let id = if let Some(&id) = self.class_of.get(&key) {
                        id
                    } else {
                        budget.tick(set.ranges().len() as u64)?;
                        let id = u32::try_from(self.classes.len()).map_err(|_| Error::Capped)?;
                        self.classes.push(set.clone());
                        self.class_of.insert(key, id);
                        id
                    };
                    self.trans[s].push((id, e));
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

    /// Extend `set` to its ε-closure (sorted, deduplicated), metered by its size.
    fn closure(
        &self,
        set: &mut Vec<usize>,
        stamp: &mut [u32],
        gen_: &mut u32,
        budget: &Budget,
    ) -> Result<(), Error> {
        *gen_ = gen_.wrapping_add(1);
        if *gen_ == 0 {
            stamp.fill(0);
            *gen_ = 1;
        }
        let g = *gen_;
        for &s in set.iter() {
            stamp[s] = g;
        }
        let mut stack = set.clone();
        while let Some(s) = stack.pop() {
            for &t in &self.eps[s] {
                if stamp[t] != g {
                    stamp[t] = g;
                    set.push(t);
                    stack.push(t);
                }
            }
        }
        budget.tick(set.len() as u64)?;
        set.sort_unstable();
        set.dedup();
        Ok(())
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
    /// partition, then minimisation.
    ///
    /// Metered (#724 review F2): each DFA state costs its label events, the size of every
    /// target set and every closure, and the summed size of all stored subsets is bounded
    /// by [`Budget::subset_elems`], so a blow-up returns [`Error::Capped`] early and in
    /// bounded memory. The automaton built before minimisation is bounded by
    /// [`Budget::built_transitions`], a memory guard (#722 PR-U: a Unicode class has
    /// hundreds of ranges, so `\p{L}{0,8000}` built ~11 million transitions, 266 MB, before
    /// the work bound stopped it). The guard sits far above [`Budget::transitions`], because
    /// an automaton can be much larger before minimisation than after.
    pub fn from_ast(ast: &Ast, budget: &Budget) -> Result<Self, Error> {
        let mut nfa = Nfa::default();
        let (start, end) = nfa.build(ast, budget)?;
        let mut stamp = vec![0u32; nfa.eps.len()];
        let mut gen_ = 0u32;
        let mut first = vec![start];
        nfa.closure(&mut first, &mut stamp, &mut gen_, budget)?;
        let mut index: HashMap<Vec<usize>, StateId> = HashMap::new();
        let mut sets: Vec<Vec<usize>> = Vec::new();
        let mut stored: usize = 0;
        let mut states: Vec<State> = Vec::new();
        let mut built: usize = 0;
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
            // The set is stored twice (the list and the index key).
            stored = stored.saturating_add(2 * set.len().max(1));
            if stored > budget.subset_elems {
                return Err(Error::Capped);
            }
            let id = StateId::try_from(sets.len()).map_err(|_| Error::Capped)?;
            index.insert(set.clone(), id);
            sets.push(set);
            queue.push_back(id);
            Ok(id)
        };
        intern(first, &mut sets, &mut queue)?;
        let mut sigma_points: Vec<u32> = Vec::new();
        for &(lo, hi) in SIGMA {
            sigma_points.push(lo);
            sigma_points.push(hi + 1);
        }
        while let Some(id) = queue.pop_front() {
            // Group the subset's labels by class: each class is swept once, with the
            // targets of every NFA state that carries it. Everything is ticked before it
            // is allocated (#724 review: a wide class unrolled many times).
            let mut groups: HashMap<u32, Vec<usize>> = HashMap::new();
            for &s in &sets[id as usize] {
                budget.tick(nfa.trans[s].len() as u64 + 1)?;
                for &(c, t) in &nfa.trans[s] {
                    groups.entry(c).or_default().push(t);
                }
            }
            let mut events: Vec<(u32, bool, u32)> = Vec::new();
            for &c in groups.keys() {
                let ranges = nfa.classes[c as usize].ranges();
                budget.tick(2 * ranges.len() as u64)?;
                for &(lo, hi) in ranges {
                    events.push((lo, true, c));
                    events.push((hi + 1, false, c));
                }
            }
            let mut points: Vec<u32> = events.iter().map(|e| e.0).collect();
            points.extend_from_slice(&sigma_points);
            points.sort_unstable();
            points.dedup();
            events.sort_unstable();
            // A class's ranges are disjoint, so a class is active or not.
            let mut active: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
            let mut active_targets: usize = 0;
            let mut by_active: HashMap<Vec<u32>, StateId> = HashMap::new();
            let mut e = 0;
            let mut trans = Vec::new();
            for w in points.windows(2) {
                while e < events.len() && events[e].0 == w[0] {
                    let (_, add, c) = events[e];
                    let n = groups[&c].len();
                    if add {
                        active.insert(c);
                        active_targets += n;
                    } else if active.remove(&c) {
                        active_targets -= n;
                    }
                    e += 1;
                }
                let (lo, hi) = (w[0], w[1] - 1);
                if !crate::class::in_sigma(lo) {
                    continue; // segments never straddle Σ's edges: Σ's bounds are points
                }
                // Segments with the same active classes have the same target: compute
                // it once per distinct class set (a wide class alternates between two).
                budget.tick(active.len() as u64 + 1)?;
                let key: Vec<u32> = active.iter().copied().collect();
                let t = if let Some(&t) = by_active.get(&key) {
                    t
                } else {
                    budget.tick(active_targets as u64 + 1)?;
                    let mut target: Vec<usize> = active
                        .iter()
                        .flat_map(|c| groups[c].iter().copied())
                        .collect();
                    target.sort_unstable();
                    target.dedup();
                    budget.tick(target.len() as u64 + 1)?;
                    nfa.closure(&mut target, &mut stamp, &mut gen_, budget)?;
                    let t = intern(target, &mut sets, &mut queue)?;
                    by_active.insert(key, t);
                    t
                };
                trans.push((lo, hi, t));
            }
            let trans = merge(trans);
            built = built.saturating_add(trans.len());
            if built > budget.built_transitions {
                return Err(Error::Capped);
            }
            states.push(State {
                accept: sets[id as usize].binary_search(&end).is_ok(),
                trans,
            });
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

    /// The product automaton, accepting where `f(accept_a, accept_b)`. Like the subset
    /// construction, it refuses once the automaton it builds before minimising passes
    /// [`Budget::built_transitions`]: the complement of a folded `\p{L}{1,8000}` (#722)
    /// otherwise built ~11 million transitions (217 MB) before the work bound stopped it.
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
        let mut built: usize = 0;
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
            let trans = merge(trans);
            built = built.saturating_add(trans.len());
            if built > budget.built_transitions {
                return Err(Error::Capped);
            }
            states.push(State {
                accept: f(
                    self.states[a as usize].accept,
                    other.states[b as usize].accept,
                ),
                trans,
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
        let (block, count) = match self.hopcroft(budget)? {
            Some(r) => r,
            None => self.moore(budget)?,
        };
        // Debug builds cross-check Hopcroft against Moore on small automata (every
        // property-test case goes through here).
        #[cfg(debug_assertions)]
        if self.states.len() <= 256 {
            let unmetered = Budget::default();
            let (_, moore_count) = self.moore(&unmetered)?;
            assert_eq!(count, moore_count, "Hopcroft and Moore disagree");
        }
        self.quotient(&block, count)
    }

    /// The quotient by `block` (a congruence with `count` blocks), in canonical form:
    /// BFS numbering from the start's block, visiting targets in code-point order.
    fn quotient(&self, block: &[u32], count: usize) -> Result<Self, Error> {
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

    /// Hopcroft's partition refinement over the atoms of the interval partition (the
    /// coarsest partition of Σ that every state's transitions respect): O(k · n log n) for
    /// `k` atoms. `Ok(None)` when the `n · k` transition table would pass
    /// [`HOPCROFT_TABLE`]; the caller then falls back to [`Self::moore`].
    // State and block indices fit `u32`: `StateId` is `u32` and every automaton is built
    // through `StateId::try_from`; the table bound keeps `n · k` far below `u32::MAX`.
    #[allow(clippy::many_single_char_names, clippy::cast_possible_truncation)]
    fn hopcroft(&self, budget: &Budget) -> Result<Option<(Vec<u32>, usize)>, Error> {
        let n = self.states.len();
        let mut points: Vec<u32> = Vec::new();
        for s in &self.states {
            for &(lo, hi, _) in &s.trans {
                points.push(lo);
                points.push(hi + 1);
            }
        }
        budget.tick(points.len() as u64)?;
        points.sort_unstable();
        points.dedup();
        let atoms: Vec<u32> = points
            .iter()
            .copied()
            .filter(|&p| crate::class::in_sigma(p))
            .collect();
        let k = atoms.len();
        if n.saturating_mul(k) > HOPCROFT_TABLE {
            return Ok(None);
        }
        budget.tick((n * k) as u64)?;
        // delta[s * k + a]
        let mut delta = vec![0u32; n * k];
        for (s, st) in self.states.iter().enumerate() {
            let mut a = 0;
            for &(_, hi, t) in &st.trans {
                while a < k && atoms[a] <= hi {
                    delta[s * k + a] = t;
                    a += 1;
                }
            }
        }
        // Inverse, CSR per atom: preds of t on a are inv[off[a*(n+1)+t]..off[a*(n+1)+t+1]].
        let mut off = vec![0u32; k * (n + 1)];
        for s in 0..n {
            for a in 0..k {
                off[a * (n + 1) + delta[s * k + a] as usize + 1] += 1;
            }
        }
        for a in 0..k {
            for t in 0..n {
                off[a * (n + 1) + t + 1] += off[a * (n + 1) + t];
            }
        }
        let mut fill: Vec<u32> = (0..k)
            .flat_map(|a| off[a * (n + 1)..a * (n + 1) + n].to_vec())
            .collect();
        let mut inv = vec![0u32; n * k];
        for s in 0..n {
            for a in 0..k {
                let t = delta[s * k + a] as usize;
                let slot = &mut fill[a * n + t];
                inv[a * n + *slot as usize] = u32::try_from(s).map_err(|_| Error::Capped)?;
                *slot += 1;
            }
        }
        drop(delta);
        drop(fill);
        // Refinable partition: elems grouped by block, block b = elems[start[b]..end[b]].
        let mut elems: Vec<u32> = Vec::with_capacity(n);
        for want in [true, false] {
            elems.extend(
                (0..n)
                    .filter(|&s| self.states[s].accept == want)
                    .map(|s| s as u32),
            );
        }
        let n_acc = self.states.iter().filter(|s| s.accept).count();
        let mut pos = vec![0usize; n];
        for (i, &s) in elems.iter().enumerate() {
            pos[s as usize] = i;
        }
        let (mut start, mut end): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        let mut blk = vec![0u32; n];
        for (lo, hi) in [(0, n_acc), (n_acc, n)] {
            if lo < hi {
                let b = start.len() as u32;
                start.push(lo);
                end.push(hi);
                for &s in &elems[lo..hi] {
                    blk[s as usize] = b;
                }
            }
        }
        let mut marked = vec![0usize; start.len()];
        let mut in_w = vec![false; start.len()];
        let mut work: Vec<u32> = Vec::new();
        if start.len() == 2 {
            let small = u32::from(end[1] - start[1] < end[0] - start[0]);
            work.push(small);
            in_w[small as usize] = true;
        }
        let mut touched: Vec<u32> = Vec::new();
        while let Some(splitter) = work.pop() {
            in_w[splitter as usize] = false;
            let members: Vec<u32> =
                elems[start[splitter as usize]..end[splitter as usize]].to_vec();
            for a in 0..k {
                let base = a * (n + 1);
                let mut marks = 0u64;
                for &t in &members {
                    let t = t as usize;
                    let (lo, hi) = (off[base + t] as usize, off[base + t + 1] as usize);
                    for &p in &inv[a * n + lo..a * n + hi] {
                        let p = p as usize;
                        let b = blk[p] as usize;
                        let boundary = start[b] + marked[b];
                        if pos[p] >= boundary {
                            let q = elems[boundary] as usize;
                            elems.swap(pos[p], boundary);
                            pos[q] = pos[p];
                            pos[p] = boundary;
                            if marked[b] == 0 {
                                touched.push(b as u32);
                            }
                            marked[b] += 1;
                        }
                        marks += 1;
                    }
                }
                budget.tick(marks + members.len() as u64)?;
                for b in touched.drain(..) {
                    let b = b as usize;
                    let m = marked[b];
                    marked[b] = 0;
                    if m == end[b] - start[b] {
                        continue;
                    }
                    let nb = u32::try_from(start.len()).map_err(|_| Error::Capped)?;
                    start.push(start[b]);
                    end.push(start[b] + m);
                    marked.push(0);
                    in_w.push(false);
                    start[b] += m;
                    for &s in &elems[start[nb as usize]..end[nb as usize]] {
                        blk[s as usize] = nb;
                    }
                    if in_w[b] {
                        work.push(nb);
                        in_w[nb as usize] = true;
                    } else {
                        let small = if end[nb as usize] - start[nb as usize] <= end[b] - start[b] {
                            nb
                        } else {
                            b as u32
                        };
                        work.push(small);
                        in_w[small as usize] = true;
                    }
                }
            }
        }
        Ok(Some((blk, start.len())))
    }

    /// Moore's refinement: one round per distinguishing length, so quadratic on long
    /// chains. Metered by the transitions it reads; used only when the Hopcroft table
    /// would be too large.
    fn moore(&self, budget: &Budget) -> Result<(Vec<u32>, usize), Error> {
        let edges: u64 = self.states.iter().map(|s| s.trans.len() as u64).sum();
        let mut block: Vec<u32> = self.states.iter().map(|s| u32::from(s.accept)).collect();
        let mut count = usize::MAX;
        loop {
            budget.tick(edges + 1)?;
            let mut sig_index: HashMap<Signature, u32> = HashMap::new();
            let mut next = Vec::with_capacity(block.len());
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
                return Ok((block, count));
            }
            count = new_count;
        }
    }

    /// The DFA accepting exactly `words` (`Ok(None)` if a word has a character outside Σ).
    ///
    /// Built directly, not by unioning one automaton per word (#724 re-review: that, and
    /// Hopcroft's `states × atoms` table, made a few hundred words over a wide alphabet
    /// reach the budget). A trie is minimised bottom-up by a register of state
    /// signatures, which is exact for acyclic automata, then completed with one dead
    /// state and put in canonical form. Cost: linear in the total length of the words.
    pub fn from_words<'w>(
        words: impl IntoIterator<Item = &'w str>,
        budget: &Budget,
    ) -> Result<Option<Self>, Error> {
        // Trie: node 0 is the root.
        let mut accept: Vec<bool> = vec![false];
        let mut children: Vec<std::collections::BTreeMap<u32, usize>> =
            vec![std::collections::BTreeMap::new()];
        for w in words {
            if !crate::class::str_in_sigma(w) {
                return Ok(None);
            }
            budget.tick(w.len() as u64 + 1)?;
            let mut node = 0;
            for c in w.chars() {
                let next = children.len();
                node = *children[node].entry(c as u32).or_insert(next);
                if node == next {
                    accept.push(false);
                    children.push(std::collections::BTreeMap::new());
                    if children.len() > budget.nfa_states {
                        return Err(Error::Capped);
                    }
                }
            }
            accept[node] = true;
        }
        // Bottom-up register: children have larger indices than their parent, so a
        // reverse sweep sees every child first. Id 0 is reserved for the dead state.
        let n = children.len();
        let mut canon: Vec<StateId> = vec![0; n];
        let mut register: HashMap<(bool, Vec<(u32, StateId)>), StateId> = HashMap::new();
        let mut reps: Vec<usize> = vec![usize::MAX]; // canonical id -> a trie node
        for node in (0..n).rev() {
            let sig = (
                accept[node],
                children[node]
                    .iter()
                    .map(|(&c, &t)| (c, canon[t]))
                    .collect::<Vec<_>>(),
            );
            let next = StateId::try_from(reps.len()).map_err(|_| Error::Capped)?;
            let id = *register.entry(sig).or_insert(next);
            if id == next {
                reps.push(node);
            }
            canon[node] = id;
        }
        if reps.len() > budget.states {
            return Err(Error::Capped);
        }
        // Complete over Σ: gaps go to the dead state (id 0).
        let complete = |edges: Vec<(u32, StateId)>| -> Vec<(u32, u32, StateId)> {
            let mut out = Vec::new();
            for &(lo, hi) in SIGMA {
                let mut cur = lo;
                for &(c, t) in edges.iter().filter(|&&(c, _)| lo <= c && c <= hi) {
                    if c > cur {
                        out.push((cur, c - 1, 0));
                    }
                    out.push((c, c, t));
                    cur = c + 1;
                }
                if cur <= hi {
                    out.push((cur, hi, 0));
                }
            }
            out
        };
        let mut states: Vec<State> = Vec::with_capacity(reps.len());
        states.push(State {
            accept: false,
            trans: complete(Vec::new()),
        });
        for &node in &reps[1..] {
            let edges: Vec<(u32, StateId)> = children[node]
                .iter()
                .map(|(&c, &t)| (c, canon[t]))
                .collect();
            budget.tick(edges.len() as u64 + 1)?;
            states.push(State {
                accept: accept[node],
                trans: complete(edges),
            });
        }
        // Start at the root's state; every state is distinct (the register is exact and
        // the dead state is the only non-accepting state with no way to accept), so the
        // identity partition is the minimal one.
        let root = canon[0] as usize;
        let mut dfa = Self::from_states(states);
        dfa.states.swap(0, root);
        let fix = |t: StateId| -> StateId {
            if t as usize == root {
                0
            } else if t == 0 {
                StateId::try_from(root).unwrap_or(0)
            } else {
                t
            }
        };
        for st in &mut dfa.states {
            for tr in &mut st.trans {
                tr.2 = fix(tr.2);
            }
        }
        let identity: Vec<u32> = (0..dfa.states.len())
            .map(|i| u32::try_from(i).map_err(|_| Error::Capped))
            .collect::<Result<_, _>>()?;
        let count = identity.len();
        Ok(Some(dfa.quotient(&identity, count)?))
    }

    /// The words of a finite language, if there are at most `limit` (`None` otherwise, or
    /// when the language is infinite). Lengths are not restricted here; see
    /// [`crate::Lang::words`].
    pub(crate) fn words_upto(
        &self,
        min_len: u64,
        max_len: Option<u64>,
        limit: usize,
        budget: &Budget,
    ) -> Result<Option<Vec<String>>, Error> {
        let live = self.live();
        if !live[0] {
            return Ok(Some(Vec::new()));
        }
        let mut out: Vec<String> = Vec::new();
        // #728 review F3: the fewest steps from each state to an accepting one, so a
        // transition whose every accepting continuation is past `max_len` is not followed
        // (a wide class that is dead under the interval no longer refuses enumeration).
        let to_accept = self.steps_to_accept();
        // DFS over live states; a word longer than the state count means a cycle, and
        // with no upper bound that is an infinite language.
        let cap_len = max_len.unwrap_or(self.states.len() as u64);
        let mut stack: Vec<(StateId, String, u64)> = vec![(0, String::new(), 0)];
        while let Some((q, w, len)) = stack.pop() {
            budget.tick(1)?;
            let st = &self.states[q as usize];
            if st.accept && len >= min_len {
                out.push(w.clone());
                if out.len() > limit {
                    return Ok(None);
                }
            }
            if len == cap_len {
                if max_len.is_none() && st.trans.iter().any(|t| live[t.2 as usize]) {
                    return Ok(None); // a live successor past every acyclic length
                }
                continue;
            }
            for &(lo, hi, t) in st.trans.iter().rev() {
                if !live[t as usize] {
                    continue;
                }
                if max_len.is_some_and(|m| (len + 1).saturating_add(to_accept[t as usize]) > m) {
                    continue;
                }
                if u64::from(hi - lo) > limit as u64 {
                    return Ok(None);
                }
                for c in (lo..=hi).rev() {
                    let Some(ch) = char::from_u32(c) else {
                        continue;
                    };
                    let mut w2 = w.clone();
                    w2.push(ch);
                    stack.push((t, w2, len + 1));
                }
            }
            if stack.len() > limit.saturating_mul(64).max(4096) {
                return Ok(None);
            }
        }
        Ok(Some(out))
    }

    /// For each state, the fewest transitions to an accepting state (`u64::MAX` if none).
    fn steps_to_accept(&self) -> Vec<u64> {
        let n = self.states.len();
        let mut rev: Vec<Vec<usize>> = vec![Vec::new(); n];
        for (i, s) in self.states.iter().enumerate() {
            for &(_, _, t) in &s.trans {
                rev[t as usize].push(i);
            }
        }
        let mut dist = vec![u64::MAX; n];
        let mut queue = std::collections::VecDeque::new();
        for (i, s) in self.states.iter().enumerate() {
            if s.accept {
                dist[i] = 0;
                queue.push_back(i);
            }
        }
        while let Some(t) = queue.pop_front() {
            for &s in &rev[t] {
                if dist[s] == u64::MAX {
                    dist[s] = dist[t] + 1;
                    queue.push_back(s);
                }
            }
        }
        dist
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
