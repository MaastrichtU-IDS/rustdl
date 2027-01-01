//! `RUSTDL_SAT_UNION`: what follows from `S ⊑ D₁ ⊔ … ⊔ Dₙ` when all `Dᵢ` but one are ruled out.
//! Design and soundness argument: "Step 2" of
//! `docs/superpowers/specs/2026-12-28-saturation-inverse-design.md`.
//!
//! A context `c = (B, P)` in `S` is in one of the `Dᵢ`. `Dᵢ` is out if it clashes with a member of
//! `c`, or if the case `(B, P ∪ {Dᵢ})`, a context like any other, turned out empty. With one
//! member left, `c` is in it; with none left, `c` is empty. "Not empty" is never used: a case
//! that is not finished, or cut, leaves its member in.
//!
//! [`name`] collects the unions of the ontology over classes, before the saturation. The rest
//! works on the contexts of a [`Round`].

use std::rc::Rc;

use fixedbitset::FixedBitSet;
use hashbrown::{HashMap, HashSet};
use owl_dl_core::ClassId;
use owl_dl_core::ir::{ConceptExpr, ConceptId};
use owl_dl_core::nesting::deep;
use owl_dl_core::normalize::{NnfMemo, is_nnf};
use owl_dl_core::ontology::{Axiom, InternalOntology};

use super::{EMPTY, Round, size, union};
use crate::self_or_conjuncts;

/// `source ⊑ ⊔ members`, all of its members.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Union {
    pub(crate) source: u32,
    pub(crate) members: Box<[u32]>,
}

/// The unions of an ontology.
#[derive(Clone, Debug, Default)]
pub(crate) struct Unions {
    pub(crate) list: Vec<Union>,
    /// Classes from this one on are names that [`name`] made up.
    pub(crate) names_from: Option<usize>,
    /// [`MAX_SIZE`] was hit.
    pub(crate) cut: bool,
}

/// Members of unions, and axioms for them, that [`name`] may write.
const MAX_SIZE: usize = 1_000_000;

/// If the contexts without cases are at most this many (`RUSTDL_SAT_UNION_EVERYWHERE`), those of
/// successors are split too. This depends on nothing but the ontology, so the result can be
/// reproduced.
const EVERYWHERE: usize = 100_000;

fn everywhere() -> usize {
    #[cfg(test)]
    if let Some(n) = tests::EVERYWHERE.get() {
        return n;
    }
    std::env::var("RUSTDL_SAT_UNION_EVERYWHERE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(EVERYWHERE)
}

/// The ontology with names for all that is a member of a union on a right side (at any place
/// below `⊓`, `∃`, `≥` and `∀`), and these unions. Axioms are only added, and each says no more
/// than what one of the input says and the definitions of the new names. `None` without unions.
pub(crate) fn name(internal: &InternalOntology) -> Option<(InternalOntology, Unions)> {
    name_within(internal, MAX_SIZE)
}

fn name_within(internal: &InternalOntology, max: usize) -> Option<(InternalOntology, Unions)> {
    let pool = &internal.concepts;
    let may = |c: ConceptId| {
        pool.any_subconcept(c, |e| matches!(e, ConceptExpr::Or(_) | ConceptExpr::Not(_)))
    };
    let some = internal.axioms.iter().any(|ax| match ax {
        Axiom::SubClassOf { sub, sup } => may(*sup) || !negated(*sub, internal).is_empty(),
        Axiom::ObjectPropertyDomain { domain: c, .. }
        | Axiom::ObjectPropertyRange { range: c, .. } => may(*c),
        Axiom::EquivalentClasses(members) => members.iter().any(|&c| may(c)),
        Axiom::DisjointUnion { .. } => true,
        _ => false,
    });
    if !some {
        return None;
    }
    let from = internal.vocabulary.num_classes();
    let mut n = Namer {
        out: internal.clone(),
        nnf: NnfMemo::default(),
        has_union: HashMap::new(),
        equal: HashMap::new(),
        above: HashMap::new(),
        below: HashMap::new(),
        more: Vec::new(),
        unions: Unions {
            names_from: Some(from),
            ..Unions::default()
        },
        size: 0,
        max,
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => n.told(*sub, *sup),
            Axiom::EquivalentClasses(members) => {
                for &b in members {
                    if n.normal(b).is_some() {
                        for &a in members.iter().filter(|&&a| a != b) {
                            n.told(a, b);
                        }
                    }
                }
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                if let Some(c) = n.normal(*domain) {
                    let (role, domain) = (*role, n.below(c));
                    n.more.push(Axiom::ObjectPropertyDomain { role, domain });
                }
            }
            Axiom::ObjectPropertyRange { role, range } => {
                if let Some(c) = n.normal(*range) {
                    let (role, range) = (*role, n.below(c));
                    n.more.push(Axiom::ObjectPropertyRange { role, range });
                }
            }
            Axiom::DisjointUnion { class, members } => {
                let sub = n.out.concepts.atomic(*class);
                let sup = n.out.concepts.or(members.iter().copied());
                n.told(sub, sup);
            }
            _ => {}
        }
    }
    if n.unions.list.is_empty() && !n.unions.cut {
        return None;
    }
    n.out.axioms.append(&mut n.more);
    n.unions.list.sort_unstable();
    n.unions.list.dedup();
    Some((n.out, n.unions))
}

/// The `X` of the conjuncts `¬X` of `c`.
fn negated(c: ConceptId, internal: &InternalOntology) -> Vec<ConceptId> {
    let pool = &internal.concepts;
    let not = |&op: &ConceptId| match pool.get(op) {
        ConceptExpr::Not(x) => Some(*x),
        _ => None,
    };
    let ops = self_or_conjuncts(c, pool);
    ops.iter().filter_map(not).collect()
}

struct Namer {
    out: InternalOntology,
    nnf: NnfMemo,
    has_union: HashMap<ConceptId, bool>,
    /// Names equivalent to an expression, above it, and below it.
    equal: HashMap<ConceptId, ConceptId>,
    above: HashMap<ConceptId, ConceptId>,
    below: HashMap<ConceptId, ConceptId>,
    more: Vec<Axiom>,
    unions: Unions,
    size: usize,
    max: usize,
}

impl Namer {
    /// Whether there is a union that `told` finds in `c`.
    fn has_union(&mut self, c: ConceptId) -> bool {
        if let Some(&known) = self.has_union.get(&c) {
            return known;
        }
        let has = deep(|| match self.out.concepts.get(c).clone() {
            ConceptExpr::Or(_) => true,
            ConceptExpr::And(ops) => ops.iter().any(|&op| self.has_union(op)),
            ConceptExpr::Some(_, d) | ConceptExpr::All(_, d) | ConceptExpr::Min(_, _, d) => {
                self.has_union(d)
            }
            _ => false,
        });
        self.has_union.insert(c, has);
        has
    }

    /// `c` in negation normal form, if that has a union.
    fn normal(&mut self, c: ConceptId) -> Option<ConceptId> {
        let c = if is_nnf(c, &self.out.concepts) {
            c
        } else {
            self.nnf.nnf(c, &mut self.out.concepts)
        };
        self.has_union(c).then_some(c)
    }

    /// Whether `n` more members may be written.
    fn room(&mut self, n: usize) -> bool {
        self.size += n;
        self.unions.cut |= self.size > self.max;
        !self.unions.cut
    }

    fn fresh(&mut self) -> ConceptId {
        let next = self.out.vocabulary.num_classes();
        for at in next.. {
            // Not an IRI a source can hold; but if one does, its class is not taken.
            let name = format!("urn:rustdl:union {at}");
            let id = self.out.vocabulary.intern_class(&name);
            if id.index() as usize == next {
                return self.out.concepts.atomic(id);
            }
        }
        unreachable!("only finitely many names are in use")
    }

    fn atomic(&self, c: ConceptId) -> Option<ClassId> {
        match self.out.concepts.get(c) {
            ConceptExpr::Atomic(id) => Some(*id),
            _ => None,
        }
    }

    /// A class with the members of `c`.
    fn equal(&mut self, c: ConceptId) -> ConceptId {
        if self.atomic(c).is_some() {
            return c;
        }
        if let Some(&name) = self.equal.get(&c) {
            return name;
        }
        let name = self.fresh();
        self.equal.insert(c, name);
        self.more.push(Axiom::SubClassOf { sub: name, sup: c });
        self.more.push(Axiom::SubClassOf { sub: c, sup: name });
        self.say(name, c);
        name
    }

    /// A class with the members of `c` of which only `c ⊑ name` is said.
    fn above(&mut self, c: ConceptId) -> ConceptId {
        if self.atomic(c).is_some() {
            return c;
        }
        if let Some(name) = self.equal.get(&c).or_else(|| self.above.get(&c)) {
            return *name;
        }
        let name = self.fresh();
        self.above.insert(c, name);
        self.more.push(Axiom::SubClassOf { sub: c, sup: name });
        name
    }

    /// A class with the members of `c` of which only `name ⊑ c` is said.
    fn below(&mut self, c: ConceptId) -> ConceptId {
        if self.atomic(c).is_some() {
            return c;
        }
        if let Some(name) = self.equal.get(&c).or_else(|| self.below.get(&c)) {
            return *name;
        }
        let name = self.fresh();
        self.below.insert(c, name);
        self.more.push(Axiom::SubClassOf { sub: name, sup: c });
        self.say(name, c);
        name
    }

    /// `sub ⊑ sup` is an axiom.
    fn told(&mut self, sub: ConceptId, sup: ConceptId) {
        // `C ⊓ ¬X ⊑ D` is `C ⊑ D ⊔ X`. The conversion writes `C ⊑ X ⊔ Y` like this at times.
        let mut or = negated(sub, &self.out);
        if !or.is_empty() {
            or.push(sup);
            let sup = self.out.concepts.or(or);
            let mut rest = self_or_conjuncts(sub, &self.out.concepts);
            rest.retain(|&op| !matches!(self.out.concepts.get(op), ConceptExpr::Not(_)));
            let sub = self.out.concepts.and(rest);
            if let Some(sup) = self.normal(sup) {
                self.say(sub, sup);
            }
            return;
        }
        if let Some(sup) = self.normal(sup) {
            self.say(sub, sup);
        }
    }

    /// Write the unions of `sup`, which is above `sub` and in normal form.
    fn say(&mut self, sub: ConceptId, sup: ConceptId) {
        if !self.has_union(sup) || !self.room(1) {
            return;
        }
        deep(|| match self.out.concepts.get(sup).clone() {
            ConceptExpr::And(ops) => {
                for op in ops {
                    self.say(sub, op);
                }
            }
            ConceptExpr::Or(ops) => {
                if !self.room(ops.len()) {
                    return;
                }
                let source = self.above(sub);
                let mut members: Vec<u32> = Vec::with_capacity(ops.len());
                for op in ops {
                    let name = self.equal(op);
                    members.push(self.atomic(name).expect("a name").index());
                }
                members.sort_unstable();
                members.dedup();
                self.unions.list.push(Union {
                    source: self.atomic(source).expect("a name").index(),
                    members: members.into(),
                });
            }
            ConceptExpr::Some(r, d) => {
                let d = self.below(d);
                let sup = self.out.concepts.some(r, d);
                self.more.push(Axiom::SubClassOf { sub, sup });
            }
            ConceptExpr::Min(n, r, d) => {
                let d = self.below(d);
                let sup = self.out.concepts.min(n, r, d);
                self.more.push(Axiom::SubClassOf { sub, sup });
            }
            ConceptExpr::All(r, d) => {
                let d = self.below(d);
                let sup = self.out.concepts.all(r, d);
                self.more.push(Axiom::SubClassOf { sub, sup });
            }
            _ => {}
        });
    }
}

/// What a round knows of unions.
#[derive(Default)]
pub(super) struct Cases {
    /// Those that may be decided, see [`Round::unions_wanted`].
    pub(super) all: Vec<Union>,
    by_source: HashMap<u32, Vec<u32>>,
    sources: FixedBitSet,
    /// Sources, members, and what clashes with something above a member: what a union is looked
    /// at again for.
    pub(super) relevant: FixedBitSet,
    /// Contexts with a case that got empty.
    pub(super) woken: Vec<u32>,
    /// Contexts with a union that is open.
    pending: Vec<u32>,
    /// By context and member.
    case_of: HashMap<(u32, u32), u32>,
    /// By case, the contexts it is one of.
    pub(super) waiters: HashMap<u32, Vec<u32>>,
    of_base: HashMap<u32, Rc<[u32]>>,
    clashers: HashMap<u32, Rc<[u32]>>,
    /// Whether contexts of successors are split too. Not known before the first case.
    everywhere: Option<bool>,
    /// The `P` of each context, one of the `Lists`.
    pub(super) keys: Vec<u32>,
    /// The cases and what is reached from them, if `everywhere`. Their unions are not split, so
    /// they do not share contexts with the others: which one is there first must not matter.
    /// Without `everywhere` no context of a successor is split, and the two would be the same.
    pub(super) inner: FixedBitSet,
    pub(super) by_key: HashMap<(u32, u32), u32>,
    /// How many unions the cases decided, and how many were opened.
    pub(super) decided: usize,
    pub(super) opened: usize,
    /// All that follows without cases is known.
    pub(super) splitting: bool,
}

impl Cases {
    pub(super) fn on(&self) -> bool {
        !self.all.is_empty()
    }

    pub(super) fn is_inner(&self, c: u32) -> bool {
        self.inner.contains(c as usize)
    }
}

impl Round<'_> {
    /// Start with `unions`, those for which it is not known that a member holds.
    pub(super) fn unions(&mut self, unions: &[Union]) {
        let open = |u: &&Union| {
            !self.is_empty(u.source) && !u.members.iter().any(|&d| self.below(u.source, d))
        };
        self.cases.all = unions.iter().filter(open).cloned().collect();
    }

    /// Keep the unions for which `decidable`, and note what they need.
    pub(super) fn unions_wanted(&mut self, decidable: &FixedBitSet) {
        let mut i = 0;
        self.cases.all.retain(|_| {
            i += 1;
            decidable.contains(i - 1)
        });
        if !self.cases.on() {
            return;
        }
        let engine = self.engine;
        let n = engine.num_total_classes;
        let mut relevant = FixedBitSet::with_capacity(n);
        let mut sources = FixedBitSet::with_capacity(n);
        for (i, u) in self.cases.all.iter().enumerate() {
            relevant.insert(u.source as usize);
            sources.insert(u.source as usize);
            let of_source = self.cases.by_source.entry(u.source).or_default();
            of_source.push(size(i));
            for &d in &u.members {
                relevant.insert(d as usize);
                for g in engine.subsumers.subsumers.row_ascending(d as usize) {
                    for x in &engine.disjoints_by_class[g as usize] {
                        relevant.insert(x.index() as usize);
                    }
                    for &k in &engine.conjunctive_unsat_by_body.by_body[g as usize] {
                        for b in &engine.rules.conjunctive_unsat[k].bodies {
                            relevant.insert(b.index() as usize);
                        }
                    }
                }
            }
        }
        self.cases.relevant = relevant;
        self.cases.sources = sources;
    }

    /// The unions that hold for a class by its row.
    pub(super) fn unions_of(&mut self, x: u32) -> Rc<[u32]> {
        if let Some(list) = self.cases.of_base.get(&x) {
            return list.clone();
        }
        let mut out: Vec<u32> = Vec::new();
        for g in self.row(x) {
            if self.cases.sources.contains(g as usize) {
                out.extend(&self.cases.by_source[&g]);
            }
        }
        out.sort_unstable();
        self.found.bytes += 4 * out.len();
        let out: Rc<[u32]> = out.into();
        self.cases.of_base.insert(x, out.clone());
        out
    }

    /// The unions that hold for a context.
    fn unions_at(&mut self, c: u32) -> Vec<u32> {
        let mut out = self.unions_of(self.contexts[c as usize].base).to_vec();
        let deltas = [Some(&self.contexts[c as usize]), self.heir_of(c)];
        for ctx in deltas.into_iter().flatten() {
            for g in &ctx.delta {
                if self.cases.sources.contains(*g as usize) {
                    out.extend(&self.cases.by_source[g]);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Whether `c ⊓ d` is empty by a rule for clashes.
    fn clashes(&mut self, c: u32, d: u32) -> bool {
        if self.is_empty(d) {
            return true;
        }
        let e = self.engine;
        let list = if let Some(list) = self.cases.clashers.get(&d) {
            list.clone()
        } else {
            let mut list = self.row(d);
            list.retain(|&g| {
                !e.disjoints_by_class[g as usize].is_empty()
                    || !e.conjunctive_unsat_by_body.by_body[g as usize].is_empty()
            });
            let list: Rc<[u32]> = list.into();
            self.cases.clashers.insert(d, list.clone());
            list
        };
        list.iter().any(|&g| {
            let disjoint = &e.disjoints_by_class[g as usize];
            let rules = &e.conjunctive_unsat_by_body.by_body[g as usize];
            disjoint.iter().any(|x| self.holds(c, x.index()))
                || rules.iter().any(|&k| {
                    let mut bodies = e.rules.conjunctive_unsat[k].bodies.iter();
                    bodies.all(|b| self.below(d, b.index()) || self.holds(c, b.index()))
                })
        })
    }

    /// Whether the case `d` of `c`, or of the class that `c` is the heir of, is empty.
    fn case_is_empty(&self, c: u32, d: u32) -> bool {
        let empty = |c: u32| {
            let case = self.cases.case_of.get(&(c, d));
            case.is_some_and(|&case| self.contexts[case as usize].empty)
        };
        let base = self.contexts[c as usize].base as usize;
        empty(c) || self.class_of[base].is_some_and(empty)
    }

    /// The members of a union of `c` that are not out, but no more than `most` of them. `None`
    /// if one is known to hold.
    fn members_left(&mut self, c: u32, u: u32, most: usize) -> Option<Vec<u32>> {
        let members = self.cases.all[u as usize].members.clone();
        if members.iter().any(|&d| self.holds(c, d)) {
            return None;
        }
        let mut left = Vec::new();
        for &d in &members {
            if left.len() == most {
                break;
            }
            if !self.case_is_empty(c, d) && !self.clashes(c, d) {
                left.push(d);
            }
        }
        Some(left)
    }

    /// Conclude what follows from the unions of `c`, and note if one is open.
    pub(super) fn check_unions(&mut self, c: u32) {
        let mut open = false;
        for u in self.unions_at(c) {
            if self.contexts[c as usize].empty {
                return;
            }
            let Some(left) = self.members_left(c, u, 2) else {
                continue;
            };
            if left.len() > 1 {
                open = true;
                continue;
            }
            let members = self.cases.all[u as usize].members.clone();
            if members.iter().any(|&d| self.case_is_empty(c, d)) {
                self.cases.decided += 1;
            }
            match left.first() {
                Some(&d) => self.add(c, d, false),
                None => self.set_empty(c),
            }
        }
        let class = self.contexts[c as usize].class;
        let split = match self.cases.everywhere {
            // Not known yet: `split` looks at it.
            None => true,
            Some(everywhere) => class || everywhere && !self.cases.is_inner(c),
        };
        self.found.unsplit |= open && !split && !self.cases.is_inner(c);
        if open && split {
            self.cases.pending.push(c);
        }
    }

    /// Look again at what waits for a case that got empty.
    pub(super) fn wake(&mut self) {
        while let Some(c) = self.cases.woken.pop() {
            // An heir takes the cases of its class for its own.
            for k in 0..self.contexts[c as usize].heirs.len() {
                let heir = self.contexts[c as usize].heirs[k];
                self.contexts[heir as usize].recheck = true;
                self.queue(heir);
            }
            self.contexts[c as usize].recheck = true;
            self.queue(c);
        }
    }

    /// Open cases until each union is decided or has two that are not empty. False if a limit
    /// was reached.
    pub(super) fn split(&mut self) -> bool {
        self.cases.splitting = true;
        if !self.cases.on() {
            return true;
        }
        let everywhere = *self
            .cases
            .everywhere
            .get_or_insert_with(|| self.contexts.len() <= everywhere());
        while !self.cases.pending.is_empty() {
            let mut now = std::mem::take(&mut self.cases.pending);
            now.sort_unstable();
            now.dedup();
            for c in now {
                if !everywhere && !self.contexts[c as usize].class {
                    self.found.unsplit |= !self.contexts[c as usize].empty;
                    continue;
                }
                if !self.split_context(c) {
                    return false;
                }
            }
        }
        true
    }

    fn split_context(&mut self, c: u32) -> bool {
        loop {
            let mut opened = false;
            for u in self.unions_at(c) {
                if self.contexts[c as usize].empty {
                    return true;
                }
                let Some(left) = self.members_left(c, u, usize::MAX) else {
                    continue;
                };
                if self.clock.late() {
                    return false;
                }
                // Then `check_unions` has it, or gets it.
                if left.len() < 2 {
                    continue;
                }
                let is_open = |d: &&u32| self.cases.case_of.contains_key(&(c, **d));
                if left.iter().filter(is_open).count() >= 2 {
                    continue;
                }
                let next = left.iter().find(|d| !is_open(d));
                let Some(&d) = next else { continue };
                if !self.open(c, d) || !self.drain() {
                    return false;
                }
                opened = true;
            }
            if !opened {
                return true;
            }
        }
    }

    /// Make the case `d` of `c`. False at the bound.
    fn open(&mut self, c: u32, d: u32) -> bool {
        let ctx = &self.contexts[c as usize];
        let (base, class) = (ctx.base, ctx.class);
        let key = if class {
            EMPTY
        } else {
            self.cases.keys[c as usize]
        };
        let with = union(self.lists.get(key), &[d]);
        let inner = self.cases.everywhere == Some(true);
        let Some(case) = self.context(base, &with, inner) else {
            return false;
        };
        self.cases.opened += 1;
        self.cases.case_of.insert((c, d), case);
        self.cases.waiters.entry(case).or_default().push(c);
        self.found.bytes += 96;
        if self.contexts[case as usize].empty {
            self.cases.woken.push(c);
        } else {
            self.contexts[case as usize].expand = true;
            self.queue(case);
        }
        true
    }

    /// The contexts that a class or a member of a union can be in only if the union is decided.
    /// See `find_wanted`: the unions that can be decided if the classes for which `hot` can lead
    /// to a clash, and of these the ones that every context may use.
    pub(super) fn decidable(&self, hot: impl Fn(u32) -> bool) -> (FixedBitSet, HashSet<u32>) {
        let mut some = FixedBitSet::with_capacity(self.cases.all.len());
        let mut all = HashSet::new();
        for (i, u) in self.cases.all.iter().enumerate() {
            let out = |&&d: &&u32| self.is_empty(d) || self.row(d).into_iter().any(&hot);
            let n = u.members.iter().filter(out).count();
            if n + 1 >= u.members.len() {
                some.insert(i);
            }
            if n == u.members.len() {
                all.insert(u.source);
            }
        }
        (some, all)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::time::Instant;

    use super::super::tests::{INV, engine_with, ontology};
    use super::super::{Found, rewrite, round};
    use super::*;
    use crate::{ContextLimits, WorklistEngine};

    thread_local! {
        pub(super) static EVERYWHERE: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// The closure over the classes of the input: `X H`, and `X` alone if it is empty.
    #[derive(PartialEq, Eq, Debug, Clone)]
    struct Closure(BTreeSet<String>);

    impl Closure {
        fn has(&self, sub: &str, sup: &str) -> bool {
            self.0.contains(&format!("{sub} {sup}"))
        }

        fn empty(&self, c: &str) -> bool {
            self.0.contains(c)
        }
    }

    fn start(body: &str) -> (InternalOntology, WorklistEngine) {
        let source = ontology(body);
        let (named, unions) = name(&source).expect("a union");
        let input = rewrite(&named).unwrap_or(named);
        let mut e = engine_with(&input, &unions);
        e.run();
        (source, e)
    }

    fn read(source: &InternalOntology, e: &WorklistEngine) -> Closure {
        let classes = 0..size(source.vocabulary.num_classes());
        let name = |c: u32| {
            let iri = source.vocabulary.class_iri(ClassId::new(c));
            iri.trim_start_matches("http://rustdl.test/").to_owned()
        };
        let mut out = BTreeSet::new();
        for x in classes.clone() {
            if e.subsumers.is_unsatisfiable(ClassId::new(x)) {
                out.insert(name(x));
                continue;
            }
            for h in classes.clone().filter(|&h| h != x) {
                if e.subsumers.contains(ClassId::new(x), ClassId::new(h)) {
                    out.insert(format!("{} {}", name(x), name(h)));
                }
            }
        }
        Closure(out)
    }

    /// `everywhere`: split the contexts of successors too.
    fn of(body: &str, everywhere: bool) -> Closure {
        EVERYWHERE.set(Some(if everywhere { usize::MAX } else { 0 }));
        let (source, mut e) = start(body);
        e.run_inverse();
        EVERYWHERE.set(None);
        assert!(!e.subsumers.inverse_cut());
        read(&source, &e)
    }

    fn both(body: &str) -> [Closure; 2] {
        [of(body, true), of(body, false)]
    }

    /// `B` is out in `A`: its `r`-successor is in `E` and `K`.
    const CASE: &str = "SubClassOf(:A ObjectUnionOf(:B :C))\n\
         SubClassOf(:B ObjectSomeValuesFrom(:r :E))\n\
         SubClassOf(:A ObjectAllValuesFrom(:r :K)) DisjointClasses(:E :K)\n";

    #[test]
    fn a_member_is_out_by_a_clash_or_by_its_case() {
        for c in both("SubClassOf(:A ObjectUnionOf(:B :C)) DisjointClasses(:A :B)") {
            assert!(c.has("A", "C") && !c.has("A", "B"));
        }
        for c in both(CASE) {
            assert!(c.has("A", "C") && !c.has("A", "B") && !c.empty("A"));
            assert!(!c.empty("B") && !c.has("B", "C"), "only below A");
        }
        for c in both(&format!("{CASE}DisjointClasses(:A :C)")) {
            assert!(c.empty("A") && !c.empty("B") && !c.empty("C"));
        }
    }

    #[test]
    fn a_member_that_is_not_out_stays() {
        // Nothing is out.
        for c in both("SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B :F) SubClassOf(:C :K)") {
            for wrong in ["B", "C", "F", "K"] {
                assert!(!c.has("A", wrong), "{wrong}");
            }
        }
        // One of three is out, by a clash or by its case.
        for c in both(&CASE.replace("(:B :C)", "(:B :C :D)")) {
            assert!(!c.has("A", "C") && !c.has("A", "D") && !c.empty("A"));
        }
        for c in both("SubClassOf(:A ObjectUnionOf(:B :C :D)) DisjointClasses(:A :D)") {
            assert!(!c.has("A", "B") && !c.has("A", "C") && !c.empty("A"));
        }
        // What clashes with `B` is only partly there.
        let clash = "SubClassOf(ObjectIntersectionOf(:A :B :K :F) owl:Nothing)";
        for c in both(&format!(
            "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:V :A) SubClassOf(:V :K) {clash} \
             SubClassOf(:U :V) SubClassOf(:U :F)"
        )) {
            assert!(c.has("U", "C") && !c.has("A", "C") && !c.has("V", "C"));
        }
        // Two of three, one each way.
        let two = CASE.replace("(:B :C)", "(:B :C :D)");
        for c in both(&format!("{two}DisjointClasses(:A :D)")) {
            assert!(c.has("A", "C") && !c.empty("A"));
        }
        // All of three.
        for c in both(&format!(
            "{two}DisjointClasses(:A :D) DisjointClasses(:A :C)"
        )) {
            assert!(c.empty("A"));
        }
    }

    #[test]
    fn what_a_case_says_stays_in_it() {
        // Of the class that is split, its subclasses, the member and the shared successor.
        let body = "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:B ObjectAllValuesFrom(:r :E)) SubClassOf(:B :F)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :K)\n\
             SubClassOf(:U ObjectSomeValuesFrom(:r :T)) SubClassOf(:V :A)\n\
             SubClassOf(:C ObjectAllValuesFrom(:r :D)) DisjointClasses(:E :D)";
        for c in both(body) {
            for x in ["A", "V", "U", "C"] {
                for wrong in ["B", "F", "K"] {
                    assert!(!c.has(x, wrong), "{x} {wrong}");
                }
            }
            assert!(!c.has("T", "E") && !c.has("T", "D") && !c.empty("T"));
        }
    }

    #[test]
    fn a_member_is_out_only_where_it_is() {
        // Only below `V`.
        let body = "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:V :A) SubClassOf(:U :A)\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :E))\n\
             SubClassOf(:V ObjectAllValuesFrom(:r :K)) DisjointClasses(:E :K)";
        for c in both(body) {
            assert!(c.has("V", "C") && !c.has("A", "C") && !c.has("U", "C"));
        }
        // Only in the `r`-successors of `A`, by what `A` says about them.
        let body = "SubClassOf(:T ObjectUnionOf(:B :C)) DisjointClasses(:B :K)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A ObjectAllValuesFrom(:r :K))\n\
             SubClassOf(:U ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :F)";
        for c in both(body) {
            assert!(c.has("A", "F") && !c.has("U", "F") && !c.has("T", "C"));
        }
        // The same with a case for `B` in the successor.
        let body = body.replace(
            "DisjointClasses(:B :K)",
            "SubClassOf(:B ObjectSomeValuesFrom(:q :E)) SubClassOf(:K ObjectAllValuesFrom(:q :D)) \
             DisjointClasses(:D :E)",
        );
        let c = of(&body, true);
        assert!(c.has("A", "F") && !c.has("U", "F") && !c.has("T", "C"));
        // The known gap of a large input. If this fails, the documentation has to change.
        let c = of(&body, false);
        assert!(!c.has("A", "F"));
    }

    #[test]
    fn a_case_reaches_successors_and_comes_back() {
        // Over an inverse role: B's successor says something about its parent.
        let body = format!(
            "{INV}SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B ObjectSomeValuesFrom(:r :E))\n\
             SubClassOf(:E ObjectAllValuesFrom(:s :D)) DisjointClasses(:A :D)"
        );
        for c in both(&body) {
            assert!(c.has("A", "C") && !c.has("A", "D") && !c.empty("B"));
        }
        // Two steps, and what the case says is used on the way.
        let body = "SubClassOf(:A ObjectUnionOf(:B :C))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :T)))\n\
             SubClassOf(:B ObjectAllValuesFrom(:r :D)) SubClassOf(:D ObjectAllValuesFrom(:r :E))\n\
             DisjointClasses(:T :E)";
        for c in both(body) {
            assert!(c.has("A", "C") && !c.has("A", "B") && !c.empty("T"));
        }
    }

    #[test]
    fn a_decided_union_decides_the_next() {
        let body = format!(
            "{CASE}SubClassOf(:C ObjectUnionOf(:D :F)) SubClassOf(:D ObjectSomeValuesFrom(:r :E))"
        );
        for c in both(&body) {
            assert!(c.has("A", "F") && !c.has("C", "F") && !c.has("A", "D"));
        }
        // And one that a case has does not count outside it.
        let body = "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B ObjectUnionOf(:D :F))\n\
             DisjointClasses(:A :D)";
        for c in both(body) {
            assert!(!c.has("A", "F") && !c.has("B", "F") && !c.has("A", "B"));
        }
    }

    /// The name of a union that a neighbour gives is no answer, but the class has to ask for it.
    #[test]
    fn a_union_that_a_neighbour_gives() {
        let body = format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T)) DisjointClasses(:A :B)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :K)\n\
             SubClassOf(ObjectIntersectionOf(:T :K) :Q) SubClassOf(:Q ObjectAllValuesFrom(:s ObjectUnionOf(:B :C)))\n\
             SubClassOf(:V ObjectSomeValuesFrom(:r :T))"
        );
        for c in both(&body) {
            assert!(c.has("A", "C") && !c.has("V", "C") && !c.has("V", "B") && !c.has("T", "C"));
        }
    }

    /// The limit on the depth. If this fails, the documentation has to change.
    #[test]
    fn a_case_is_not_split_itself() {
        // `B` is out in `A`, as `D` and `F` are, but that takes cases in the case of `B`.
        // (The engine has cases of its own for a union right above a named class.)
        let deep = "SubClassOf(ObjectIntersectionOf(:A :X) ObjectUnionOf(:B :C)) SubClassOf(:A :X)\n\
             SubClassOf(ObjectIntersectionOf(:B :X) ObjectUnionOf(:D :F)) SubClassOf(:B :X)\n\
             SubClassOf(:D ObjectSomeValuesFrom(:r :E)) SubClassOf(:F ObjectSomeValuesFrom(:q :E))\n\
             SubClassOf(:A ObjectAllValuesFrom(:r :K)) SubClassOf(:A ObjectAllValuesFrom(:q :K))\n\
             DisjointClasses(:E :K)";
        for c in both(deep) {
            assert!(!c.has("A", "C") && !c.empty("A"));
        }
        // The same context can be a case and what a parent pushes. Only the second is split,
        // and which one comes up first does not matter.
        for a in ["A", "V"] {
            let push = format!(
                "{} SubClassOf(:{a} ObjectSomeValuesFrom(:s :T)) SubClassOf(:T :G)\n\
                 SubClassOf(ObjectIntersectionOf(:T :G) ObjectUnionOf(:B :C)) SubClassOf(:{a} ObjectAllValuesFrom(:s :B))\n\
                 SubClassOf(:T ObjectAllValuesFrom(:r :K)) SubClassOf(:T ObjectAllValuesFrom(:q :K))",
                deep.replace(
                    "SubClassOf(ObjectIntersectionOf(:A :X) ObjectUnionOf(:B :C))",
                    ""
                )
            );
            let c = of(&push, true);
            assert!(c.empty(a) && !c.empty("T") && !c.has("T", "C"), "{a}");
        }
    }

    /// Where a union can stand. In each, `X` is what `A` or the successor is in.
    #[test]
    fn unions_are_found_below_other_constructs() {
        let out = "SubClassOf(:B ObjectSomeValuesFrom(:q :E))\n\
             SubClassOf(:T ObjectAllValuesFrom(:q :K)) DisjointClasses(:E :K)\n";
        for (says, sub, sup) in [
            ("EquivalentClasses(:T ObjectUnionOf(:B :C))", "T", "C"),
            (
                "EquivalentClasses(:T ObjectIntersectionOf(:D ObjectUnionOf(:B :C)))",
                "T",
                "C",
            ),
            ("DisjointUnion(:T :B :C)", "T", "C"),
            (
                "ObjectPropertyDomain(:r ObjectUnionOf(:B :C)) SubClassOf(:T ObjectSomeValuesFrom(:r :D))",
                "T",
                "C",
            ),
            (
                "SubClassOf(:T ObjectComplementOf(ObjectIntersectionOf(ObjectComplementOf(:B) ObjectComplementOf(:C))))",
                "T",
                "C",
            ),
            (
                "SubClassOf(:T ObjectUnionOf(:B ObjectIntersectionOf(:C :D)))",
                "T",
                "D",
            ),
            ("SubClassOf(owl:Thing ObjectUnionOf(:B :C))", "T", "C"),
            (
                "SubClassOf(ObjectSomeValuesFrom(:r :D) ObjectUnionOf(:B :C)) SubClassOf(:T ObjectSomeValuesFrom(:r :D))",
                "T",
                "C",
            ),
        ] {
            for c in both(&format!("{out}{says}")) {
                assert!(c.has(sub, sup), "{says}");
                assert!(!c.has("T", "B") && !c.empty("T") && !c.empty("C"), "{says}");
            }
        }
        // In a successor: `K` is said of it by `A`.
        let out = "DisjointClasses(:B :K) SubClassOf(:A ObjectAllValuesFrom(:r :K))\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :F)\n";
        for says in [
            "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectUnionOf(:B :C)))",
            "SubClassOf(:A ObjectMinCardinality(2 :r ObjectUnionOf(:B :C)))",
            "SubClassOf(:A ObjectAllValuesFrom(:r ObjectUnionOf(:B :C))) \
             SubClassOf(:A ObjectSomeValuesFrom(:r :T))",
            "ObjectPropertyRange(:r ObjectUnionOf(:B :C)) SubClassOf(:A ObjectSomeValuesFrom(:r :T))",
        ] {
            for c in both(&format!(
                "{out}SubClassOf(:U ObjectSomeValuesFrom(:r :T))\n{says}"
            )) {
                assert!(c.has("A", "F"), "{says}");
                assert!(
                    !c.has("U", "F") && !c.has("T", "C") && !c.empty("A"),
                    "{says}"
                );
            }
        }
    }

    /// Members that the engine has no rule for, or only a weaker one, still count.
    #[test]
    fn a_member_that_the_engine_does_not_know_stays() {
        for member in [
            "ObjectMaxCardinality(1 :r)",
            "ObjectMaxCardinality(1 :r :T)",
            "ObjectComplementOf(ObjectSomeValuesFrom(:r :T))",
            "ObjectHasSelf(:r)",
            "ObjectOneOf(:i)",
            "ObjectHasValue(:r :i)",
            "ObjectComplementOf(:D)",
            "ObjectIntersectionOf(:D ObjectMaxCardinality(1 :r))",
            "ObjectExactCardinality(2 :r :T)",
            "ObjectAllValuesFrom(:r ObjectUnionOf(:D :E))",
        ] {
            for c in both(&format!(
                "SubClassOf(:A ObjectUnionOf(:B :C {member}))\n\
                 DisjointClasses(:A :B) DisjointClasses(:A :C)"
            )) {
                assert!(!c.empty("A"), "{member}");
            }
            for c in both(&format!(
                "SubClassOf(:A ObjectUnionOf(:B :C {member})) DisjointClasses(:A :B)"
            )) {
                assert!(!c.empty("A") && !c.has("A", "C"), "{member}");
            }
        }
    }

    #[test]
    fn a_union_is_named_with_all_its_members() {
        let body = "SubClassOf(:A ObjectUnionOf(:B ObjectSomeValuesFrom(:r :C) \
             ObjectMaxCardinality(1 :r) ObjectOneOf(:i :j) ObjectIntersectionOf(:D ObjectUnionOf(:E :F))))";
        let source = ontology(body);
        let (named, unions) = name(&source).expect("a union");
        let from = size(source.vocabulary.num_classes());
        assert_eq!(unions.names_from, Some(from as usize));
        let mut sizes: Vec<usize> = unions.list.iter().map(|u| u.members.len()).collect();
        sizes.sort_unstable();
        // `{i} ⊔ {j}` joins the others.
        assert_eq!(sizes, [2, 6]);
        assert!(!unions.cut);
        for u in &unions.list {
            for &d in u.members.iter().filter(|&&d| d >= from) {
                let defined = |sub: bool| {
                    named.axioms.iter().any(|ax| match ax {
                        Axiom::SubClassOf { sub: a, sup: b } => {
                            let c = if sub { a } else { b };
                            named.concepts.get(*c) == &ConceptExpr::Atomic(ClassId::new(d))
                        }
                        _ => false,
                    })
                };
                assert!(defined(true) && defined(false), "{d}");
            }
        }
        // `⊤` as a member says nothing.
        assert!(name(&ontology("SubClassOf(:A ObjectUnionOf(:B owl:Thing))")).is_none());
        // A name that is in use is not taken.
        let mut taken = ontology("SubClassOf(:A ObjectUnionOf(:B ObjectSomeValuesFrom(:r :C)))");
        let next = taken.vocabulary.num_classes() + 1;
        let used = taken
            .vocabulary
            .intern_class(&format!("urn:rustdl:union {next}"));
        let (_, unions) = name(&taken).expect("a union");
        assert!(unions.list[0].members.iter().all(|&d| d != used.index()));
    }

    #[test]
    fn a_union_that_does_not_fit_is_left_out_whole() {
        let source = ontology(
            "SubClassOf(:A ObjectUnionOf(:B :C ObjectSomeValuesFrom(:r :D))) \
             SubClassOf(:E ObjectSomeValuesFrom(:r ObjectUnionOf(:B :C :D))) \
             SubClassOf(:F ObjectUnionOf(:B ObjectIntersectionOf(:C ObjectUnionOf(:D :E))))",
        );
        let (_, whole) = name(&source).expect("unions");
        assert!(whole.list.len() == 4 && !whole.cut);
        let mut seen = HashSet::new();
        for max in 0..30 {
            let (_, some) = name_within(&source, max).expect("unions, or a cut");
            assert_eq!(some.cut, some.list.len() < whole.list.len(), "{max}");
            assert!(some.list.iter().all(|u| whole.list.contains(u)), "{max}");
            seen.insert(some.list.len());
        }
        assert_eq!(seen.len(), 5);
    }

    /// What is on the left side of a union has to hold as a whole.
    #[test]
    fn a_union_needs_all_of_its_left_side() {
        let out = "DisjointClasses(:A :B) DisjointClasses(:D :B) DisjointClasses(:T :B)\n";
        for (left, has) in [
            (
                "ObjectIntersectionOf(:A :D)",
                "SubClassOf(:V :A) SubClassOf(:V :D)",
            ),
            (
                "ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :D))",
                "SubClassOf(:V :A) SubClassOf(:V ObjectSomeValuesFrom(:r :D)) \
                 SubClassOf(:T ObjectSomeValuesFrom(:r :D))",
            ),
            (
                "ObjectSomeValuesFrom(:r ObjectIntersectionOf(:D :E))",
                "SubClassOf(:V :T) SubClassOf(:V ObjectSomeValuesFrom(:r :K)) SubClassOf(:K :D) \
                 SubClassOf(:K :E) SubClassOf(:T ObjectSomeValuesFrom(:r :D)) \
                 SubClassOf(:T ObjectSomeValuesFrom(:r :E))",
            ),
        ] {
            for c in both(&format!(
                "{out}{has} SubClassOf({left} ObjectUnionOf(:B :C))"
            )) {
                assert!(c.has("V", "C"), "{left}");
                assert!(
                    !c.has("A", "C") && !c.has("D", "C") && !c.has("T", "C"),
                    "{left}"
                );
            }
        }
        // `A ⊓ ¬B ⊑ C` says nothing of what is not in `A`, and nothing against `B`.
        let not = "SubClassOf(ObjectIntersectionOf(:A ObjectComplementOf(:B)) :C)";
        for c in both(&format!(
            "{not} DisjointClasses(:B :E) SubClassOf(:V :A) SubClassOf(:V :E)"
        )) {
            assert!(c.has("V", "C") && !c.has("A", "C") && !c.has("E", "C"));
            assert!(!c.has("B", "C") && !c.empty("A"));
        }
    }

    /// A class takes part in a case of its own, and an heir has the cases of its class.
    #[test]
    fn a_case_of_a_class_counts_for_its_contexts() {
        // `B` is out for all of `T`, by a case, and `C` for the successor of `A`, by a clash.
        let body = "SubClassOf(:T ObjectUnionOf(:B :C :D)) SubClassOf(:B ObjectSomeValuesFrom(:q :E))\n\
             SubClassOf(:T ObjectAllValuesFrom(:q :K)) DisjointClasses(:E :K)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A ObjectAllValuesFrom(:r :F))\n\
             DisjointClasses(:F :C) SubClassOf(ObjectSomeValuesFrom(:r :D) :V)\n\
             SubClassOf(:U ObjectSomeValuesFrom(:r :T))";
        for c in both(body) {
            assert!(c.has("A", "V") && !c.has("U", "V") && !c.has("T", "D"));
        }
        // `C` is out for the successor of `A` by a case. After that `T` looks at its unions again,
        // as its successor `W` has a case of its own. `A` and `U` come up before and after `T`.
        let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A ObjectAllValuesFrom(:r :K))\n\
             SubClassOf(:T ObjectUnionOf(:B :C :D)) SubClassOf(:B ObjectSomeValuesFrom(:q :E))\n\
             SubClassOf(:T ObjectAllValuesFrom(:q :H)) DisjointClasses(:E :H)\n\
             SubClassOf(:C ObjectSomeValuesFrom(:p :E)) SubClassOf(:K ObjectAllValuesFrom(:p :H))\n\
             SubClassOf(ObjectSomeValuesFrom(:r :D) :V)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :W)) SubClassOf(:T ObjectAllValuesFrom(:s :L))\n\
             SubClassOf(ObjectIntersectionOf(:W :W2) ObjectUnionOf(:M :N)) SubClassOf(:W :W2) SubClassOf(:M ObjectSomeValuesFrom(:p :E))\n\
             SubClassOf(:L ObjectAllValuesFrom(:p :H)) SubClassOf(ObjectSomeValuesFrom(:s :N) :G)\n\
             SubClassOf(:G ObjectUnionOf(:X :Y)) DisjointClasses(:J :X)";
        for a in ["A", "U"] {
            let c = of(&body.replace(":A ", &format!(":{a} ")), true);
            assert!(c.has(a, "V") && c.has("T", "G"));
            assert!(!c.has("T", "D") && !c.empty("T"));
        }
    }

    const LARGE: &str = "InverseObjectProperties(:r :s)\n\
         SubClassOf(:A ObjectUnionOf(:B :C :D)) SubClassOf(:B ObjectSomeValuesFrom(:r :E))\n\
         SubClassOf(:A ObjectAllValuesFrom(:r :K)) DisjointClasses(:E :K)\n\
         SubClassOf(:D ObjectSomeValuesFrom(:r :T)) SubClassOf(:T ObjectAllValuesFrom(:s :U))\n\
         DisjointClasses(:A :U) SubClassOf(:C ObjectUnionOf(:F :V))\n\
         SubClassOf(:F ObjectSomeValuesFrom(:r :E)) SubClassOf(:V ObjectSomeValuesFrom(:q :T))\n\
         SubClassOf(ObjectSomeValuesFrom(:q :T) :T)";

    #[test]
    fn a_stop_at_any_bound_leaves_a_part_of_the_answer() {
        for all in [true, false] {
            EVERYWHERE.set(Some(if all { usize::MAX } else { 0 }));
            let (source, e) = start(LARGE);
            let inverse = e.rules.inverse.clone().expect("unions");
            let whole = of(LARGE, all);
            assert!(whole.has("A", "C") && whole.has("A", "V") && whole.has("A", "T"));
            EVERYWHERE.set(Some(if all { usize::MAX } else { 0 }));
            let answer = |found: &Found| {
                let mut e = e.clone();
                for &(x, h) in &found.subsumers {
                    e.enqueue_subsumer(ClassId::new(x), ClassId::new(h));
                }
                for &x in &found.empty {
                    e.enqueue_unsat(ClassId::new(x));
                }
                e.run();
                read(&source, &e)
            };
            let full = round(&e, &inverse, ContextLimits::of(usize::MAX), None);
            assert!(!full.cut && full.base_done && full.cases > 0 && full.decided > 0);
            let (mut before, mut after) = (0, 0);
            for most in 0..full.contexts {
                let found = round(&e, &inverse, ContextLimits::of(most), None);
                assert!(found.cut, "{most}");
                assert!(answer(&found).0.is_subset(&whole.0), "{most}");
                *(if found.base_done {
                    &mut after
                } else {
                    &mut before
                }) += 1;
            }
            assert!(before > 0 && after > 0);
            let late = round(
                &e,
                &inverse,
                ContextLimits::of(usize::MAX),
                Some(Instant::now()),
            );
            assert!(late.late && late.subsumers.is_empty() && late.empty.is_empty());
        }
        EVERYWHERE.set(None);
    }

    #[test]
    fn the_order_of_the_axioms_does_not_matter() {
        let axioms: Vec<&str> = LARGE.lines().map(str::trim).collect();
        for all in [true, false] {
            let whole = of(LARGE, all);
            for k in 1..axioms.len() {
                let mut turned = axioms.clone();
                turned.rotate_left(k);
                assert_eq!(of(&turned.join("\n"), all), whole);
                turned.reverse();
                assert_eq!(of(&turned.join("\n"), all), whole);
            }
        }
    }
}
