//! Which classes are worth keeping in the contexts of a base.
//!
//! Most of what a parent pushes only wanders: `∃partOf.C` goes on to every further part, and
//! nothing there reads it but the rule that hands it on. A class is wanted at a base if it can
//! take part in a clash, give a new edge or end up as a new subsumer of a class. This is
//! computed backwards from those uses over the told edges, taking every rule to fire whose
//! other premises are not excluded, so what is left out could not have added anything.

use fixedbitset::FixedBitSet;
use hashbrown::HashSet;
use owl_dl_core::ClassId;

use super::{Round, Signed, flip};

/// A class wanted at more bases than this is taken to be wanted at all: to follow each of them
/// costs more than it saves.
const MAX_BASES: u32 = 16;

#[derive(Default)]
pub(super) struct Wanted {
    /// At every base.
    all: FixedBitSet,
    /// `(base, class)`.
    at: HashSet<(u32, u32)>,
    /// At some base.
    somewhere: FixedBitSet,
}

impl Wanted {
    pub(super) fn at(&self, base: u32, g: u32) -> bool {
        self.all.contains(g as usize)
            || self.somewhere.contains(g as usize) && self.at.contains(&(base, g))
    }

    pub(super) fn anywhere(&self, g: u32) -> bool {
        self.all.contains(g as usize) || self.somewhere.contains(g as usize)
    }
}

struct Analysis {
    /// Classes that a context can have beyond the row of its base.
    can: FixedBitSet,
    /// By class `D`: `(σ, G)` of the triggers, and the conjunctions, with a head below `D`.
    triggers: Vec<Vec<(Signed, u32)>>,
    conjunctions: Vec<Vec<usize>>,
    /// `(role, source)` of the edges into a class.
    into: Vec<Vec<(Signed, u32)>>,
    /// `(target, role)` of the edges that any context may get with a class it is given.
    extra: Vec<(u32, Signed)>,
    /// Classes `d` for which `extra` has been searched, see `hand_back`.
    extra_done: FixedBitSet,
    /// What the contexts of a base want, and what the class itself does.
    pushed: Wanted,
    class: Wanted,
    /// By class, the number of bases in `pushed.at`.
    bases: Vec<u32>,
    /// `(base, class, whether the context is the class itself)`.
    todo: Vec<(u32, u32, bool)>,
    new_all: Vec<u32>,
    /// Sources of unions of which at most one member cannot be ruled out: what is left is
    /// of use to a class.
    sources: Vec<u32>,
}

impl Analysis {
    fn want(&mut self, base: u32, g: u32, class: bool) {
        if !self.can.contains(g as usize) || self.pushed.all.contains(g as usize) {
            return;
        }
        let set = if class {
            if self.class.all.contains(g as usize) {
                return;
            }
            &mut self.class
        } else {
            &mut self.pushed
        };
        if set.at.insert((base, g)) {
            if !class {
                self.bases[g as usize] += 1;
                if self.bases[g as usize] > MAX_BASES {
                    self.want_everywhere(g);
                    return;
                }
            }
            set.somewhere.insert(g as usize);
            self.todo.push((base, g, class));
            // The contexts of a base use what its class has.
            if !class {
                self.want(base, g, true);
            }
        }
    }

    fn want_everywhere(&mut self, g: u32) {
        if self.can.contains(g as usize) && !self.pushed.all.contains(g as usize) {
            self.pushed.all.insert(g as usize);
            self.new_all.push(g);
        }
    }
}

#[derive(Clone)]
struct LocalRule<'a> {
    bodies: &'a [ClassId],
    head: Option<ClassId>,
    /// Whether contexts want the head, not only classes.
    pushed: bool,
}

impl Round<'_> {
    /// Fill `self.wanted`. `None` if the deadline passed.
    pub(super) fn find_wanted(&mut self) -> Option<()> {
        let n = self.engine.num_total_classes;
        let classes = 0..u32::try_from(n).expect("fits");
        let (can, extra, told) = self.reachable()?;
        let set = || FixedBitSet::with_capacity(n);
        let wanted = || Wanted {
            all: set(),
            at: HashSet::new(),
            somewhere: set(),
        };
        let mut a = Analysis {
            can,
            triggers: vec![Vec::new(); n],
            conjunctions: vec![Vec::new(); n],
            into: vec![Vec::new(); n],
            extra,
            extra_done: set(),
            pushed: wanted(),
            class: wanted(),
            bases: vec![0; n],
            todo: Vec::new(),
            new_all: Vec::new(),
            sources: Vec::new(),
        };
        let can_have: Vec<u32> = classes
            .clone()
            .filter(|&g| a.can.contains(g as usize))
            .collect();
        for x in classes.clone() {
            for e in self.edges(x).iter() {
                a.into[e.target as usize].push((e.role, x));
            }
            if self.clock.tick() {
                return None;
            }
        }
        for g in can_have.iter().copied() {
            if self.clock.tick() {
                return None;
            }
            for &(s, h) in &self.by_guard[g as usize] {
                for d in self.row(h) {
                    a.triggers[d as usize].push((s, g));
                }
                if self.is_empty(h) {
                    a.want_everywhere(g);
                }
            }
        }
        for (i, t) in self.engine.rules.conjunctive_triggers.iter().enumerate() {
            for d in self.row(t.head.index()) {
                a.conjunctions[d as usize].push(i);
            }
            if self.is_empty(t.head.index()) {
                for b in &t.bodies {
                    a.want_everywhere(b.index());
                }
            }
        }
        for g in told {
            a.want_everywhere(g);
        }
        for u in &self.engine.rules.conjunctive_unsat {
            if u.bodies.iter().all(|b| a.can.contains(b.index() as usize)) {
                u.bodies.iter().for_each(|b| a.want_everywhere(b.index()));
            }
        }
        for g in can_have.iter().copied() {
            let clash = &self.engine.disjoints_by_class[g as usize];
            if clash.iter().any(|d| a.can.contains(d.index() as usize)) {
                a.want_everywhere(g);
            }
        }
        loop {
            if self.clock.late() {
                return None;
            }
            self.close_all(&mut a);
            let rules = self.local_rules(&a);
            for x in classes.clone() {
                self.local_uses(&mut a, x, &rules);
                if self.clock.tick() {
                    return None;
                }
            }
            self.results(&mut a)?;
            while let Some((base, d, class)) = a.todo.pop() {
                self.hand_back(&mut a, base, d, class);
                if self.clock.tick() {
                    return None;
                }
            }
            // A union is of use where its members can be ruled out: all, and it can empty a
            // context, or all but one.
            let (decidable, everywhere) = self.decidable(|g| a.pushed.anywhere(g));
            let mut sources: Vec<u32> = Vec::new();
            for i in decidable.ones() {
                sources.push(self.cases.all[i].source);
            }
            sources.sort_unstable();
            sources.dedup();
            let grew = sources != a.sources;
            a.sources = sources;
            for g in everywhere {
                a.want_everywhere(g);
            }
            if a.new_all.is_empty() && !grew {
                self.unions_wanted(&decidable);
                break;
            }
        }
        // What is wanted everywhere is wanted by the classes.
        a.class.all.union_with(&a.pushed.all);
        self.wanted = a.pushed;
        self.wanted_by_class = a.class;
        Some(())
    }

    /// The classes a context can have beyond the row of its base, and `(target, role)` of the
    /// edges that can come with them.
    #[allow(clippy::type_complexity)]
    fn reachable(&self) -> Option<(FixedBitSet, Vec<(u32, Signed)>, Vec<u32>)> {
        let engine = self.engine;
        let mut can = FixedBitSet::with_capacity(engine.num_total_classes);
        let mut edges: HashSet<(u32, Signed)> = HashSet::new();
        let mut told: HashSet<u32> = HashSet::new();
        let mut fired = FixedBitSet::with_capacity(engine.rules.conjunctive_triggers.len());
        let mut heads: Vec<u32> = self
            .by_guard
            .iter()
            .flatten()
            .chain(&self.unguarded)
            .map(|&(_, h)| h)
            .collect();
        heads.extend(self.cases.all.iter().flat_map(|u| u.members.iter()));
        heads.sort_unstable();
        heads.dedup();
        let mut todo: Vec<u32> = Vec::new();
        for h in heads {
            if self.clock.tick() {
                return None;
            }
            for g in self.row(h) {
                // As in `add`: an edge is the reason for `h`.
                for &(r, target) in &self.told[g as usize] {
                    if !self.is_successor(h, r, target) {
                        told.insert(g);
                        edges.insert((target, r));
                    }
                }
                if !can.put(g as usize) {
                    todo.push(g);
                }
            }
        }
        while let Some(g) = todo.pop() {
            if self.clock.tick() {
                return None;
            }
            for &t in &engine.conjunctive_by_body.by_body[g as usize] {
                if fired.put(t) {
                    continue;
                }
                // What is above a body is there, or got there, with the body.
                let t = &engine.rules.conjunctive_triggers[t];
                let had = |g: u32| t.bodies.iter().any(|b| self.below(b.index(), g));
                for g in self.row(t.head.index()) {
                    if had(g) {
                        continue;
                    }
                    for &(r, target) in &self.told[g as usize] {
                        let marker = self.inverse.marker_of.get(&(r, target));
                        if !marker.is_some_and(|&m| had(m)) {
                            told.insert(g);
                            edges.insert((target, r));
                        }
                    }
                    if !can.put(g as usize) {
                        todo.push(g);
                    }
                }
            }
        }
        let mut edges: Vec<(u32, Signed)> = edges.into_iter().collect();
        edges.sort_unstable();
        Some((can, edges, told.into_iter().collect()))
    }

    fn all_can(&self, a: &Analysis, t: usize) -> bool {
        let bodies = &self.engine.rules.conjunctive_triggers[t].bodies;
        bodies.iter().all(|b| a.can.contains(b.index() as usize))
    }

    /// Close `pushed.all` under the rules, and set `class.all`: what every class wants, the
    /// classes of the source among it.
    fn close_all(&self, a: &mut Analysis) {
        while let Some(d) = a.new_all.pop() {
            for (_, g) in a.triggers[d as usize].clone() {
                a.want_everywhere(g);
            }
            for t in a.conjunctions[d as usize].clone() {
                if self.all_can(a, t) {
                    for b in &self.engine.rules.conjunctive_triggers[t].bodies {
                        a.want_everywhere(b.index());
                    }
                }
            }
        }
        let is_result = |g: &usize| !self.inverse.auxiliary.contains(g);
        let mut todo: Vec<usize> = (0..self.engine.num_total_classes)
            .filter(|g| is_result(g) || a.pushed.all.contains(*g))
            .collect();
        todo.extend(a.sources.iter().map(|&g| g as usize));
        a.class.all.extend(todo.iter().copied());
        while let Some(d) = todo.pop() {
            for &t in &a.conjunctions[d] {
                if self.all_can(a, t) {
                    for b in &self.engine.rules.conjunctive_triggers[t].bodies {
                        if !a.class.all.put(b.index() as usize) {
                            todo.push(b.index() as usize);
                        }
                    }
                }
            }
        }
    }

    /// The clashes and conjunctions that a context can complete only at bases with a certain
    /// class, by one such class: the bodies, and whether a context or only a class wants it.
    /// The others are settled by `close_all` and the start of `find_wanted`.
    fn local_rules(&self, a: &Analysis) -> Vec<Vec<LocalRule<'_>>> {
        let e = self.engine;
        let can = |c: &ClassId| a.can.contains(c.index() as usize);
        let hot = |set: &FixedBitSet, h: u32| self.row(h).iter().any(|&g| set.contains(g as usize));
        let mut by_class = vec![Vec::new(); e.num_total_classes];
        let clashes = e.rules.conjunctive_unsat.iter().map(|u| (&u.bodies, None));
        let conjunctions = e.rules.conjunctive_triggers.iter();
        for (bodies, head) in clashes.chain(conjunctions.map(|t| (&t.bodies, Some(t.head)))) {
            let Some(at) = bodies.iter().find(|b| !can(b)) else {
                continue;
            };
            if !bodies.iter().any(can) {
                continue;
            }
            let pushed = head.is_none_or(|h| hot(&a.pushed.all, h.index()));
            if pushed || head.is_some_and(|h| hot(&a.class.all, h.index())) {
                by_class[at.index() as usize].push(LocalRule {
                    bodies,
                    head,
                    pushed,
                });
            }
        }
        by_class
    }

    /// Clashes and wanted conjunctions of which `x` has a part itself.
    fn local_uses(&self, a: &mut Analysis, x: u32, rules: &[Vec<LocalRule<'_>>]) {
        for d in self.row(x) {
            for g in &self.engine.disjoints_by_class[d as usize] {
                if a.can.contains(g.index() as usize) && !self.below(x, g.index()) {
                    a.want(x, g.index(), false);
                    a.want(x, g.index(), true);
                }
            }
            for rule in &rules[d as usize] {
                if rule.head.is_some_and(|h| self.below(x, h.index())) {
                    continue;
                }
                self.want_bodies(a, x, rule.bodies, true);
                if rule.pushed {
                    self.want_bodies(a, x, rule.bodies, false);
                }
            }
        }
    }

    /// Want what `x` lacks of `bodies`, if it can get it all.
    fn want_bodies(&self, a: &mut Analysis, x: u32, bodies: &[ClassId], class: bool) {
        let has = |b: u32| self.below(x, b);
        if bodies
            .iter()
            .all(|b| has(b.index()) || a.can.contains(b.index() as usize))
        {
            for b in bodies.iter().filter(|b| !has(b.index())) {
                a.want(x, b.index(), class);
            }
        }
    }

    /// What a successor says about a class, if that is something every class wants.
    fn results(&self, a: &mut Analysis) -> Option<()> {
        let roles = self.inverse.supers.len();
        let mut by_role: Vec<Vec<(u32, u32)>> = vec![Vec::new(); roles];
        for (g, list) in (0u32..).zip(&self.by_guard) {
            if !a.can.contains(g as usize) || a.pushed.all.contains(g as usize) {
                continue;
            }
            for &(s, h) in list {
                if self.clock.tick() {
                    return None;
                }
                if self
                    .row(h)
                    .iter()
                    .any(|&d| a.class.all.contains(d as usize))
                {
                    for (r, out) in (0u32..).zip(&mut by_role) {
                        if self.is_sub(r, s) {
                            out.push((g, h));
                        }
                    }
                }
            }
        }
        for t in 0..a.into.len() {
            if self.clock.tick() {
                return None;
            }
            let target = u32::try_from(t).expect("fits");
            let mut into = std::mem::take(&mut a.into[t]);
            into.sort_unstable();
            for same in into.chunk_by(|x, y| x.0 == y.0) {
                for &(g, h) in &by_role[same[0].0 as usize] {
                    if self.clock.tick() {
                        return None;
                    }
                    if !self.below(target, g) && same.iter().any(|&(_, x)| !self.below(x, h)) {
                        a.want(target, g, false);
                    }
                }
            }
            a.into[t] = into;
        }
        for (target, r) in a.extra.clone() {
            if self.clock.tick() {
                return None;
            }
            for &(g, _) in &by_role[r as usize] {
                if self.clock.tick() {
                    return None;
                }
                if !self.below(target, g) {
                    a.want(target, g, false);
                }
            }
        }
        Some(())
    }

    /// `d` is wanted at `base`: so are the premises of the rules that give it.
    #[allow(clippy::many_single_char_names)]
    fn hand_back(&mut self, a: &mut Analysis, base: u32, d: u32, class: bool) {
        let edges = self.edges(base);
        // The source of an extra edge can be any class, so where `d` is wanted does not matter.
        let extra = !a.extra_done.put(d as usize);
        for i in 0..a.triggers[d as usize].len() {
            let (s, g) = a.triggers[d as usize][i];
            if a.pushed.all.contains(g as usize) {
                continue;
            }
            if self.clock.tick() {
                return;
            }
            // Pushed by a parent. A class has none.
            if !class {
                for k in 0..a.into[base as usize].len() {
                    let (r, x) = a.into[base as usize][k];
                    if self.is_sub(flip(r), s) && !self.below(x, g) {
                        a.want(x, g, true);
                        a.want(x, g, false);
                    }
                }
                let at = a.extra.partition_point(|&(t, _)| t < base);
                if a.extra[at..]
                    .iter()
                    .take_while(|&&(t, _)| t == base)
                    .any(|&(_, r)| self.is_sub(flip(r), s))
                {
                    a.want_everywhere(g);
                }
            }
            // Said by a successor.
            for e in edges.iter() {
                if self.is_sub(e.role, s) && !self.below(e.target, g) {
                    a.want(e.target, g, false);
                }
            }
            let extras = if extra { a.extra.len() } else { 0 };
            for k in 0..extras {
                let (t, r) = a.extra[k];
                if self.is_sub(r, s) && !self.below(t, g) {
                    a.want(t, g, false);
                }
            }
        }
        for i in 0..a.conjunctions[d as usize].len() {
            let t = &self.engine.rules.conjunctive_triggers[a.conjunctions[d as usize][i]];
            self.want_bodies(a, base, &t.bodies, class);
        }
    }
}
