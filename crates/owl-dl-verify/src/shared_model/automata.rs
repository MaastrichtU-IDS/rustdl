//! Finite automata for role languages, built from role inclusion axioms.
//!
//! Nothing here is trusted. [`super::checker`] tests every role axiom on the finished
//! automata ([`RoleAutomata::contains`], [`RoleAutomata::mirrored`]) before it uses them, so
//! a mistake in [`RoleAutomata::build`] can only make the checker refuse. The construction
//! uses the checker's automata, renumbered.
//!
//! A *signed role* is `2·i` for the named role `i` and `2·i + 1` for its inverse. Signed
//! roles that include each other form one *letter*. The automaton of a letter is a
//! deterministic automaton over letters whose language is meant to be the least one closed
//! under the axioms (Horrocks, Kutz and Sattler, SROIQ, 2006): each letter's axioms become an
//! automaton in which the automata of the letters below are embedded as copies, which is then
//! determinised and minimised.

use std::collections::{BTreeMap, BTreeSet};

use hashbrown::{HashMap, HashSet};

/// `2·i`: the named role `i`; `2·i + 1`: its inverse.
pub(crate) type Signed = u32;

/// A role inclusion `r₁ ∘ … ∘ rₙ ⊑ s`; the empty chain is reflexivity.
pub(crate) type Inclusion = (Vec<Signed>, Signed);

/// Why no automata were built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildError {
    /// The role hierarchy is not regular: a letter's axioms go round through a chain.
    Irregular,
    /// More roles or states than allowed.
    TooLarge,
}

/// Steps to build and verify the automata of one ontology, a second or two.
const MAX_WORK: usize = 20_000_000;
/// The largest single automaton, before minimisation.
const MAX_ROLE_STATES: usize = 4_096;
/// All minimised automata together.
const MAX_TOTAL_STATES: usize = 40_000;

/// Steps left.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Work(pub(crate) usize);

impl Work {
    pub(crate) fn full() -> Self {
        Self(MAX_WORK)
    }

    fn spend(&mut self, n: usize) -> Result<(), BuildError> {
        self.0 = self.0.checked_sub(n).ok_or(BuildError::TooLarge)?;
        Ok(())
    }
}

/// One deterministic automaton per letter, over one numbering of states.
#[derive(Clone, Debug, Default)]
pub(crate) struct RoleAutomata {
    /// The letter of each signed role.
    pub(crate) letter: Vec<u32>,
    /// The letter of the inverse, per letter.
    pub(crate) inverse: Vec<u32>,
    /// The initial state, per letter.
    pub(crate) start: Vec<u32>,
    /// The states of letter `a` are `first[a]..first[a + 1]`.
    pub(crate) first: Vec<u32>,
    /// Whether a state accepts.
    pub(crate) accepts: Vec<bool>,
    /// Outgoing transitions `(letter, state)`, sorted, at most one per letter.
    pub(crate) next: Vec<Vec<(u32, u32)>>,
    /// Incoming transitions `(letter, state)`, sorted.
    pub(crate) prev: Vec<Vec<(u32, u32)>>,
}

/// The entries of a list sorted by letter that carry letter `a`.
pub(crate) fn at(list: &[(u32, u32)], a: u32) -> &[(u32, u32)] {
    let i = list.partition_point(|z| z.0 < a);
    let n = list[i..].partition_point(|z| z.0 == a);
    &list[i..i + n]
}

fn small(n: usize) -> u32 {
    u32::try_from(n).expect("bounded far below u32::MAX")
}

/// The incoming transitions, given the outgoing ones.
fn backwards(next: &[Vec<(u32, u32)>]) -> Vec<Vec<(u32, u32)>> {
    let mut prev = vec![Vec::new(); next.len()];
    for (p, moves) in (0u32..).zip(next) {
        for &(l, q) in moves {
            prev[q as usize].push((l, p));
        }
    }
    for list in &mut prev {
        list.sort_unstable();
    }
    prev
}

#[derive(Clone, Default)]
struct Nfa {
    states: u32,
    silent: Vec<(u32, u32)>,
    moves: Vec<(u32, u32, u32)>,
    start: u32,
    accepting: Vec<u32>,
}

impl RoleAutomata {
    /// Build the automata of `named` roles from their inclusions.
    pub(crate) fn build(named: usize, inclusions: &[Inclusion]) -> Result<Self, BuildError> {
        let n = 2 * named;
        let mut work = Work(MAX_WORK);
        work.spend(n)?;
        // Every axiom also holds read backwards with all signs flipped.
        let mut all: Vec<Inclusion> = Vec::with_capacity(2 * inclusions.len());
        for (word, sup) in inclusions {
            all.push((word.clone(), *sup));
            all.push((word.iter().rev().map(|r| r ^ 1).collect(), sup ^ 1));
        }
        let mut above: Vec<Vec<u32>> = vec![Vec::new(); n];
        for (word, sup) in &all {
            if let [r] = word[..] {
                above[r as usize].push(*sup);
            }
        }
        let (letter, first_role) = classes(&above);
        let letters = first_role.len();
        let inverse = first_role
            .iter()
            .map(|&r| letter[(r ^ 1) as usize])
            .collect();
        let mut words: Vec<BTreeSet<Vec<u32>>> = vec![BTreeSet::new(); letters];
        for (word, sup) in &all {
            let word: Vec<u32> = word.iter().map(|&r| letter[r as usize]).collect();
            let sup = letter[*sup as usize];
            if word != [sup] {
                words[sup as usize].insert(word);
            }
        }
        let mut builder = Builder {
            words,
            done: vec![None; letters],
            open: vec![false; letters],
            work,
        };
        let mut out = Self {
            letter,
            inverse,
            first: vec![0],
            ..Self::default()
        };
        for a in 0..letters {
            builder.letter(a)?;
            let m = builder.done[a].as_ref().expect("just built");
            builder
                .work
                .spend(m.states as usize * m.accepting.len() + m.moves.len())?;
            let base = small(out.next.len());
            out.start.push(base + m.start);
            for q in 0..m.states {
                out.accepts.push(m.accepting.contains(&q));
                out.next.push(Vec::new());
            }
            for &(p, l, q) in &m.moves {
                out.next[(base + p) as usize].push((l, base + q));
            }
            out.first.push(small(out.next.len()));
            if out.next.len() > MAX_TOTAL_STATES {
                return Err(BuildError::TooLarge);
            }
        }
        for moves in &mut out.next {
            moves.sort_unstable();
        }
        out.prev = backwards(&out.next);
        Ok(out)
    }

    /// The same automata for another list of roles, given by their numbers here. `None`: a
    /// role without axioms, which gets letters of its own.
    pub(crate) fn renumbered(&self, roles: impl Iterator<Item = Option<u32>>) -> Self {
        let mut out = self.clone();
        out.letter.clear();
        for role in roles {
            if let Some(r) = role {
                out.letter.extend([self.of(2 * r), self.of(2 * r + 1)]);
                continue;
            }
            let a = small(out.start.len());
            for (l, back) in [(a, a + 1), (a + 1, a)] {
                let q = small(out.next.len());
                out.letter.push(l);
                out.inverse.push(back);
                out.start.push(q);
                out.accepts.extend([false, true]);
                out.next.extend([vec![(l, q + 1)], Vec::new()]);
                out.prev.extend([Vec::new(), vec![(l, q)]]);
                out.first.push(q + 2);
            }
        }
        out
    }

    /// The same languages with one state for all states, of any letter, from which the same
    /// words are accepted. Letters then share states: [`Self::first`] and [`Self::states`]
    /// mean nothing any more.
    pub(crate) fn shared(mut self) -> Self {
        let n = self.next.len();
        let mut class: Vec<u32> = self.accepts.iter().map(|&a| u32::from(a)).collect();
        let mut count = 0;
        let mut firsts = Vec::new();
        loop {
            // Split by the classes that the moves lead to.
            let mut index: HashMap<(u32, Vec<(u32, u32)>), u32> = HashMap::new();
            firsts.clear();
            let refined: Vec<u32> = (0..n)
                .map(|q| {
                    let moves = self.next[q].iter().map(|&(l, p)| (l, class[p as usize]));
                    let fresh = small(index.len());
                    let c = *index.entry((class[q], moves.collect())).or_insert(fresh);
                    if c == fresh {
                        firsts.push(q);
                    }
                    c
                })
                .collect();
            class = refined;
            if firsts.len() == count {
                break;
            }
            count = firsts.len();
        }
        for q in &mut self.start {
            *q = class[*q as usize];
        }
        self.accepts = firsts.iter().map(|&q| self.accepts[q]).collect();
        let moves = |&q: &usize| self.next[q].iter().map(|&(l, p)| (l, class[p as usize]));
        self.next = firsts.iter().map(|q| moves(q).collect()).collect();
        self.prev = backwards(&self.next);
        self.first.clear();
        self
    }

    pub(crate) fn letters(&self) -> usize {
        self.start.len()
    }

    pub(crate) fn of(&self, r: Signed) -> u32 {
        self.letter[r as usize]
    }

    pub(crate) fn states(&self, a: u32) -> std::ops::Range<u32> {
        self.first[a as usize]..self.first[a as usize + 1]
    }

    fn step(&self, state: Option<u32>, letter: u32) -> Option<u32> {
        at(&self.next[state? as usize], letter).first().map(|z| z.1)
    }

    /// If every word of letter `a` has at most one letter: whether the empty word belongs to
    /// it, and the letters that are words. `None` otherwise.
    pub(crate) fn short_words(&self, a: u32) -> Option<(bool, Vec<u32>)> {
        let start = self.start[a as usize];
        let mut singles = Vec::new();
        for &(l, q) in &self.next[start as usize] {
            if !self.next[q as usize].is_empty() {
                return None;
            }
            if self.accepts[q as usize] {
                singles.push(l);
            }
        }
        Some((self.accepts[start as usize], singles))
    }

    /// Whether every concatenation of words of `word`'s letters is a word of `sup`: a search
    /// of the pairs (position in the concatenated automata, state of `sup`), for one that
    /// accepts on the left and not on the right.
    pub(crate) fn contains(
        &self,
        word: &[u32],
        sup: u32,
        work: &mut Work,
    ) -> Result<bool, BuildError> {
        let good = |p: Option<u32>| p.is_some_and(|p| self.accepts[p as usize]);
        let sup_start = Some(self.start[sup as usize]);
        if word.is_empty() {
            return Ok(good(sup_start));
        }
        let mut seen: HashSet<(usize, u32, Option<u32>)> = HashSet::new();
        let mut stack = vec![(0, self.start[word[0] as usize], sup_start)];
        while let Some((i, q, p)) = stack.pop() {
            if !seen.insert((i, q, p)) {
                continue;
            }
            if self.accepts[q as usize] {
                match word.get(i + 1) {
                    Some(&b) => stack.push((i + 1, self.start[b as usize], p)),
                    None if !good(p) => return Ok(false),
                    None => {}
                }
            }
            work.spend(1 + self.next[q as usize].len())?;
            for &(l, q2) in &self.next[q as usize] {
                stack.push((i, q2, self.step(p, l)));
            }
        }
        Ok(true)
    }

    /// Whether every word of `a`, read backwards with inverted letters, is a word of the
    /// inverse of `a`.
    pub(crate) fn mirrored(&self, a: u32, work: &mut Work) -> Result<bool, BuildError> {
        let target = Some(self.start[self.inverse[a as usize] as usize]);
        let mut seen: HashSet<(u32, Option<u32>)> = HashSet::new();
        let mut stack: Vec<(u32, Option<u32>)> = self
            .states(a)
            .filter(|&q| self.accepts[q as usize])
            .map(|q| (q, target))
            .collect();
        while let Some((q, p)) = stack.pop() {
            if !seen.insert((q, p)) {
                continue;
            }
            if q == self.start[a as usize] && !p.is_some_and(|p| self.accepts[p as usize]) {
                return Ok(false);
            }
            work.spend(1 + self.prev[q as usize].len())?;
            for &(l, q2) in &self.prev[q as usize] {
                stack.push((q2, self.step(p, self.inverse[l as usize])));
            }
        }
        Ok(true)
    }
}

/// The strongly connected components of a graph: the component of each node, numbered by
/// their least nodes, and those nodes (Kosaraju's algorithm with explicit stacks).
fn classes(next: &[Vec<u32>]) -> (Vec<u32>, Vec<u32>) {
    let n = next.len();
    let mut prev: Vec<Vec<u32>> = vec![Vec::new(); n];
    for (x, list) in (0u32..).zip(next) {
        for &y in list {
            prev[y as usize].push(x);
        }
    }
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    for root in 0..small(n) {
        if std::mem::replace(&mut seen[root as usize], true) {
            continue;
        }
        let mut stack = vec![(root, 0)];
        while let Some((x, i)) = stack.last_mut() {
            let Some(&y) = next[*x as usize].get(*i) else {
                order.push(*x);
                stack.pop();
                continue;
            };
            *i += 1;
            if !std::mem::replace(&mut seen[y as usize], true) {
                stack.push((y, 0));
            }
        }
    }
    // The least node of each component, then numbers.
    let mut least = vec![u32::MAX; n];
    for &root in order.iter().rev() {
        if least[root as usize] != u32::MAX {
            continue;
        }
        let mut members = vec![root];
        least[root as usize] = root;
        let mut i = 0;
        while let Some(&x) = members.get(i) {
            i += 1;
            for &y in &prev[x as usize] {
                if least[y as usize] == u32::MAX {
                    least[y as usize] = root;
                    members.push(y);
                }
            }
        }
        let min = members.iter().copied().min().expect("the root");
        for x in members {
            least[x as usize] = min;
        }
    }
    let mut class = vec![0; n];
    let mut firsts = Vec::new();
    for x in 0..small(n) {
        let min = least[x as usize];
        if min == x {
            class[x as usize] = small(firsts.len());
            firsts.push(x);
        } else {
            class[x as usize] = class[min as usize];
        }
    }
    (class, firsts)
}

struct Builder {
    /// The words directly below each letter.
    words: Vec<BTreeSet<Vec<u32>>>,
    done: Vec<Option<Nfa>>,
    /// Letters whose automaton is under construction: meeting one again is a cycle.
    open: Vec<bool>,
    work: Work,
}

/// How a word below letter `own` joins the two states of `own`'s automaton: from, to, and
/// the letters in between. `None`: by a silent step.
fn joining(word: &[u32], own: u32) -> Option<(u32, u32, &[u32])> {
    match word {
        [] => None,
        [a, b] if *a == own && *b == own => None,
        [a, rest @ ..] if *a == own => Some((1, 1, rest)),
        [rest @ .., a] if *a == own => Some((0, 0, rest)),
        word => Some((0, 1, word)),
    }
}

impl Builder {
    /// The letters whose automata `a`'s contains.
    fn parts(&self, a: usize) -> Vec<u32> {
        let own = small(a);
        let inner = self.words[a].iter().filter_map(|word| joining(word, own));
        let mut parts: Vec<u32> = inner.flat_map(|z| z.2.iter().copied()).collect();
        parts.sort_unstable();
        parts.dedup();
        parts
    }

    /// Build the automaton of `a` after those it contains. A stack of its own, because the
    /// role hierarchy can be deep.
    fn letter(&mut self, a: usize) -> Result<(), BuildError> {
        if self.done[a].is_some() {
            return Ok(());
        }
        self.open[a] = true;
        let mut stack = vec![(a, self.parts(a))];
        while let Some((a, parts)) = stack.last_mut() {
            let a = *a;
            match parts.pop().map(|b| b as usize) {
                Some(b) if self.open[b] => return Err(BuildError::Irregular),
                Some(b) if self.done[b].is_some() => {}
                Some(b) => {
                    self.open[b] = true;
                    stack.push((b, self.parts(b)));
                }
                None => {
                    self.done[a] = Some(self.assemble(a)?);
                    self.open[a] = false;
                    stack.pop();
                }
            }
        }
        Ok(())
    }

    fn assemble(&mut self, a: usize) -> Result<Nfa, BuildError> {
        let own = small(a);
        let mut m = Nfa {
            states: 2,
            silent: Vec::new(),
            moves: vec![(0, own, 1)],
            start: 0,
            accepting: vec![1],
        };
        for word in &self.words[a] {
            let Some((mut from, to, inner)) = joining(word, own) else {
                // The empty word, or transitivity.
                m.silent.push(if word.is_empty() { (0, 1) } else { (1, 0) });
                continue;
            };
            for (i, &b) in inner.iter().enumerate() {
                let sub = self.done[b as usize]
                    .as_ref()
                    .expect("a part is built first");
                self.work.spend(sub.moves.len() + sub.accepting.len() + 1)?;
                let base = m.states;
                m.states += sub.states;
                if m.states as usize > 64 * MAX_ROLE_STATES {
                    return Err(BuildError::TooLarge);
                }
                m.silent.push((from, base + sub.start));
                m.moves
                    .extend(sub.moves.iter().map(|&(p, l, q)| (base + p, l, base + q)));
                let end = if i + 1 == inner.len() {
                    to
                } else {
                    m.states += 1;
                    m.states - 1
                };
                m.silent
                    .extend(sub.accepting.iter().map(|&q| (base + q, end)));
                from = end;
            }
        }
        minimise(&m, &mut self.work)
    }
}

/// The minimal deterministic automaton of `m` (subset construction, then refinement).
fn minimise(m: &Nfa, work: &mut Work) -> Result<Nfa, BuildError> {
    let n = m.states as usize;
    let mut silent = vec![Vec::new(); n];
    for &(p, q) in &m.silent {
        silent[p as usize].push(q);
    }
    let mut moves = vec![Vec::new(); n];
    for &(p, l, q) in &m.moves {
        moves[p as usize].push((l, q));
    }
    let close = |set: Vec<u32>, work: &mut Work| -> Result<Vec<u32>, BuildError> {
        let mut seen: BTreeSet<u32> = set.iter().copied().collect();
        let mut stack = set;
        while let Some(p) = stack.pop() {
            work.spend(1 + silent[p as usize].len())?;
            stack.extend(
                silent[p as usize]
                    .iter()
                    .copied()
                    .filter(|&q| seen.insert(q)),
            );
        }
        Ok(seen.into_iter().collect())
    };
    let start = close(vec![m.start], work)?;
    let mut index: HashMap<Vec<u32>, u32> = HashMap::from([(start.clone(), 0)]);
    let mut sets = vec![start];
    let mut rows: Vec<Vec<(u32, u32)>> = Vec::new();
    while rows.len() < sets.len() {
        let mut targets: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for &p in &sets[rows.len()] {
            work.spend(moves[p as usize].len())?;
            for &(l, q) in &moves[p as usize] {
                targets.entry(l).or_default().push(q);
            }
        }
        let mut row = Vec::with_capacity(targets.len());
        for (l, set) in targets {
            let set = close(set, work)?;
            let fresh = small(sets.len());
            let id = *index.entry(set.clone()).or_insert(fresh);
            if id == fresh {
                sets.push(set);
            }
            row.push((l, id));
        }
        rows.push(row);
        if sets.len() > MAX_ROLE_STATES {
            return Err(BuildError::TooLarge);
        }
    }
    let accepting: HashSet<u32> = m.accepting.iter().copied().collect();
    let mut class: Vec<u32> = sets
        .iter()
        .map(|set| u32::from(set.iter().any(|q| accepting.contains(q))))
        .collect();
    let accepts = class.clone();
    let mut count = 0;
    let size = rows.iter().map(|row| 1 + row.len()).sum();
    loop {
        work.spend(size)?;
        let mut ids: HashMap<(u32, Vec<(u32, u32)>), u32> = HashMap::new();
        let next: Vec<u32> = (0..sets.len())
            .map(|q| {
                let row = rows[q]
                    .iter()
                    .map(|&(l, p)| (l, class[p as usize]))
                    .collect();
                let fresh = small(ids.len());
                *ids.entry((class[q], row)).or_insert(fresh)
            })
            .collect();
        class = next;
        if ids.len() == count {
            break;
        }
        count = ids.len();
    }
    let mut moves: Vec<(u32, u32, u32)> = Vec::new();
    for (q, row) in rows.iter().enumerate() {
        moves.extend(row.iter().map(|&(l, p)| (class[q], l, class[p as usize])));
    }
    moves.sort_unstable();
    moves.dedup();
    let mut accepting: Vec<u32> = (0..sets.len())
        .filter(|&q| accepts[q] == 1)
        .map(|q| class[q])
        .collect();
    accepting.sort_unstable();
    accepting.dedup();
    Ok(Nfa {
        states: small(count),
        silent: Vec::new(),
        moves,
        start: class[0],
        accepting,
    })
}
