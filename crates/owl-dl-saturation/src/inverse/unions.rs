//! PROTOTYPE, only to count what splitting unions in the contexts would cost. Not for merging.
//!
//! `UNION=plain`: split every open union of a context of depth 0; `lazy`: only where every
//! member says something new that is wanted, and all but one could lead to a clash; `rule1`:
//! never split, only leave out members that clash. `TWINS=0`: what is reached from a case
//! never uses a context of depth 0.

use fixedbitset::FixedBitSet;
use hashbrown::{HashMap, HashSet};
use owl_dl_core::ClassId;
use owl_dl_core::{
    ConceptExpr, ConceptId,
    ontology::{Axiom, InternalOntology},
};
use std::rc::Rc;

use super::{Round, WorklistEngine};

fn mode() -> Option<String> {
    std::env::var("UNION").ok().filter(|m| m != "off")
}

pub(super) fn enabled() -> bool {
    mode().is_some()
}

pub(super) struct Union {
    pub(super) source: u32,
    pub(super) members: Vec<u32>,
}

pub(super) struct Unions {
    pub(super) on: bool,
    pub(super) lazy: bool,
    split: bool,
    /// Split only the contexts of classes.
    classes: bool,
    /// Open one member at a time, and none after two that are not empty.
    seq: bool,
    pub(super) twins: bool,
    pub(super) all: Vec<Union>,
    by_source: HashMap<u32, Vec<u32>>,
    sources: FixedBitSet,
    /// Sources, members and what clashes with something above a member.
    pub(super) relevant: FixedBitSet,
    pub(super) woken: Vec<u32>,
    pending: Vec<u32>,
    /// By context and member.
    case_of: HashMap<(u32, u32), u32>,
    of_base: HashMap<u32, Rc<[u32]>>,
    clashers: HashMap<u32, Rc<[u32]>>,
    /// Counts.
    forced: HashSet<(u32, u32)>,
    forced_by_clash: usize,
    emptied: usize,
    opened: HashSet<(u32, u32)>,
    skipped: HashSet<(u32, u32)>,
    before: usize,
}

impl Unions {
    pub(super) fn new(engine: &WorklistEngine) -> Self {
        let m = mode();
        let n = engine.num_total_classes;
        let mut u = Self {
            on: m.is_some(),
            lazy: m.as_deref() == Some("lazy"),
            split: m.as_deref() != Some("rule1"),
            classes: std::env::var("CLASSES").is_ok_and(|v| v == "1"),
            seq: std::env::var("SEQ").is_ok_and(|v| v == "1"),
            twins: std::env::var("TWINS").map_or(true, |v| v != "0"),
            all: Vec::new(),
            by_source: HashMap::new(),
            sources: FixedBitSet::with_capacity(n),
            relevant: FixedBitSet::with_capacity(n),
            woken: Vec::new(),
            pending: Vec::new(),
            case_of: HashMap::new(),
            of_base: HashMap::new(),
            clashers: HashMap::new(),
            forced: HashSet::new(),
            forced_by_clash: 0,
            emptied: 0,
            opened: HashSet::new(),
            skipped: HashSet::new(),
            before: 0,
        };
        if !u.on {
            return u;
        }
        let mut list: Vec<(u32, Vec<u32>)> = Vec::new();
        for (c, all) in &engine.rules.disjunctions_by_class {
            for d in all {
                let mut m: Vec<u32> = d.iter().map(|d| d.index()).collect();
                m.sort_unstable();
                m.dedup();
                // A member above the source settles it.
                let up = |&d: &u32| engine.subsumers.subsumers.contains(c.index() as usize, d);
                if !m.iter().any(up) {
                    list.push((c.index(), m));
                }
            }
        }
        list.sort();
        list.dedup();
        let row = |c: u32| engine.subsumers.subsumers.row_ascending(c as usize);
        for (source, members) in list {
            u.relevant.insert(source as usize);
            u.sources.insert(source as usize);
            for &d in &members {
                u.relevant.insert(d as usize);
                for g in row(d) {
                    for x in &engine.disjoints_by_class[g as usize] {
                        u.relevant.insert(x.index() as usize);
                    }
                    for &k in &engine.conjunctive_unsat_by_body.by_body[g as usize] {
                        for b in &engine.rules.conjunctive_unsat[k].bodies {
                            u.relevant.insert(b.index() as usize);
                        }
                    }
                }
            }
            u.by_source
                .entry(source)
                .or_default()
                .push(super::size(u.all.len()));
            u.all.push(Union { source, members });
        }
        u
    }
}

impl Round<'_> {
    pub(super) fn unions_of_base(&mut self, x: u32) -> Rc<[u32]> {
        if let Some(l) = self.un.of_base.get(&x) {
            return l.clone();
        }
        let mut out: Vec<u32> = Vec::new();
        for g in self.row(x) {
            if self.un.sources.contains(g as usize) {
                out.extend(&self.un.by_source[&g]);
            }
        }
        out.sort_unstable();
        let out: Rc<[u32]> = out.into();
        self.un.of_base.insert(x, out.clone());
        out
    }

    fn unions_at(&mut self, c: u32) -> Vec<u32> {
        let ctx = &self.contexts[c as usize];
        let base = ctx.base;
        let class = if ctx.class {
            None
        } else {
            self.class_of[base as usize]
        };
        let mut out = self.unions_of_base(base).to_vec();
        for k in [Some(c), class].into_iter().flatten() {
            for g in &self.contexts[k as usize].delta {
                if self.un.sources.contains(*g as usize) {
                    out.extend(&self.un.by_source[g]);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    fn clashes(&mut self, c: u32, d: u32) -> bool {
        if self.is_empty(d) {
            return true;
        }
        let e = self.engine;
        let list = if let Some(l) = self.un.clashers.get(&d) {
            l.clone()
        } else {
            let mut l = self.row(d);
            l.retain(|&g| {
                !e.disjoints_by_class[g as usize].is_empty()
                    || !e.conjunctive_unsat_by_body.by_body[g as usize].is_empty()
            });
            let l: Rc<[u32]> = l.into();
            self.un.clashers.insert(d, l.clone());
            l
        };
        list.iter().any(|&g| {
            e.disjoints_by_class[g as usize]
                .iter()
                .any(|x| self.holds(c, x.index()))
                || e.conjunctive_unsat_by_body.by_body[g as usize]
                    .iter()
                    .any(|&k| {
                        e.rules.conjunctive_unsat[k]
                            .bodies
                            .iter()
                            .all(|b| self.below(d, b.index()) || self.holds(c, b.index()))
                    })
        })
    }

    fn case_empty(&self, c: u32, d: u32) -> bool {
        let empty = |c: u32| {
            let case = self.un.case_of.get(&(c, d));
            case.is_some_and(|&k| self.contexts[k as usize].empty)
        };
        empty(c) || self.class_of[self.contexts[c as usize].base as usize].is_some_and(empty)
    }

    fn open_members(&mut self, c: u32, u: u32) -> Option<Vec<u32>> {
        let members = self.un.all[u as usize].members.clone();
        if members.iter().any(|&d| self.holds(c, d)) {
            return None;
        }
        let mut left = Vec::new();
        for d in members {
            if !self.case_empty(c, d) && !self.clashes(c, d) {
                left.push(d);
            }
        }
        Some(left)
    }

    pub(super) fn check_unions(&mut self, c: u32) {
        if !self.un.on {
            return;
        }
        for u in self.unions_at(c) {
            if self.contexts[c as usize].empty {
                return;
            }
            let Some(left) = self.open_members(c, u) else {
                continue;
            };
            match left[..] {
                [] => {
                    self.un.emptied += 1;
                    self.set_empty(c);
                }
                [d] => {
                    self.un.forced.insert((c, u));
                    let members = &self.un.all[u as usize].members;
                    if !members.iter().any(|&m| self.case_empty(c, m)) {
                        self.un.forced_by_clash += 1;
                    }
                    self.add(c, d, false);
                }
                _ => {
                    let ctx = &mut self.contexts[c as usize];
                    if self.un.split
                        && ctx.depth == 0
                        && !ctx.pending
                        && (ctx.class || !self.un.classes)
                    {
                        ctx.pending = true;
                        self.un.pending.push(c);
                    }
                }
            }
        }
    }

    /// Whether all of `left` say something wanted, and all but one could lead to a clash.
    fn worth_it(&mut self, c: u32, left: &[u32]) -> bool {
        let ctx = &self.contexts[c as usize];
        let (base, class) = (ctx.base, ctx.class);
        let (mut useful, mut may_clash) = (0, 0);
        for &d in left {
            let row = self.row(d);
            let new = |g: &u32| !self.holds(c, *g);
            may_clash += usize::from(row.iter().any(|g| self.wanted.at(base, *g) && new(g)));
            let w = if class {
                &self.wanted_by_class
            } else {
                &self.wanted
            };
            useful += usize::from(row.iter().any(|g| w.at(base, *g) && new(g)));
        }
        useful == left.len() && may_clash + 1 >= left.len()
    }

    pub(super) fn split_all(&mut self) -> bool {
        self.un.before = self.contexts.len();
        if self.un.on {
            eprintln!(
                "before splits: contexts {} bytes {}",
                self.contexts.len(),
                self.found.bytes
            );
        }
        let mut turn = 0usize;
        while !self.un.pending.is_empty() {
            let mut now = std::mem::take(&mut self.un.pending);
            now.sort_unstable();
            eprintln!(
                "turn {turn}: {} to split, contexts {}",
                now.len(),
                self.contexts.len()
            );
            turn += 1;
            for c in now {
                self.contexts[c as usize].pending = false;
                if self.contexts[c as usize].empty {
                    continue;
                }
                for u in self.unions_at(c) {
                    let Some(left) = self.open_members(c, u) else {
                        continue;
                    };
                    if left.len() < 2 {
                        self.contexts[c as usize].recheck = true;
                        self.queue(c);
                        continue;
                    }
                    if self.un.lazy && !self.worth_it(c, &left) {
                        self.un.skipped.insert((c, u));
                        continue;
                    }
                    self.un.opened.insert((c, u));
                    let (base, key) = (
                        self.contexts[c as usize].base,
                        self.contexts[c as usize].key,
                    );
                    let mut left = left;
                    if self.un.seq {
                        let (old, mut new): (Vec<u32>, Vec<u32>) = left
                            .iter()
                            .partition(|&&d| self.un.case_of.contains_key(&(c, d)));
                        new.truncate(usize::from(old.len() < 2));
                        left = new;
                        if !left.is_empty() && !self.contexts[c as usize].pending {
                            self.contexts[c as usize].pending = true;
                            self.un.pending.push(c);
                        }
                    }
                    for d in left {
                        if self.un.case_of.contains_key(&(c, d)) {
                            continue;
                        }
                        let with = super::union(self.lists.get(key), &[d]);
                        let Some(case) = self.context(base, &with, 1) else {
                            return false;
                        };
                        self.un.case_of.insert((c, d), case);
                        self.contexts[case as usize].waiters.push(c);
                        if self.contexts[case as usize].empty {
                            self.un.woken.push(c);
                        } else if case != c {
                            self.contexts[c as usize].cases.push(case);
                            for g in self.contexts[c as usize].delta.clone() {
                                self.add(case, g, true);
                            }
                        }
                        self.contexts[case as usize].expand |= !self.contexts[case as usize].empty;
                        self.queue(case);
                        self.found.bytes += 48;
                    }
                }
                if !self.drain() {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn union_report(&mut self) {
        if !self.un.on {
            return;
        }
        let n = self.contexts.len();
        let depth1 = self.contexts.iter().filter(|c| c.depth == 1).count();
        let cases: HashSet<u32> = self.un.case_of.values().copied().collect();
        let own = cases
            .iter()
            .filter(|&&c| self.contexts[c as usize].depth == 1)
            .count();
        let empty_cases = cases
            .iter()
            .filter(|&&c| self.contexts[c as usize].empty)
            .count();
        let twins = self
            .by_key
            .iter()
            .filter(|&(&(b, k, d), &c)| {
                d == 1 && self.contexts[c as usize].key == k && self.by_key.contains_key(&(b, k, 0))
            })
            .count();
        eprintln!(
            "UNIONS {} contexts {n} before {} depth0 {} depth1 {depth1} cases {} (own {own}, empty \
             {empty_cases}) reached {} twins {twins} case links {} bytes {}",
            self.un.all.len(),
            self.un.before,
            n - depth1,
            cases.len(),
            depth1 - own,
            self.un.case_of.len(),
            self.found.bytes + self.lists.bytes
        );
        eprintln!(
            "forced {} (by clash alone {}) emptied {} opened {} skipped {}",
            self.un.forced.len(),
            self.un.forced_by_clash,
            self.un.emptied,
            self.un.opened.len(),
            self.un.skipped.len()
        );
        // By depth 0 class, depth 0 pushed, depth 1.
        let mut held = [0usize; 3];
        let mut settled = [0usize; 3];
        let mut open_ctx = [0usize; 3];
        let mut empty = [0usize; 3];
        let mut total = [0usize; 3];
        let mut per: [HashMap<usize, usize>; 3] = Default::default();
        let mut size: [HashMap<usize, usize>; 3] = Default::default();
        let mut by_union: HashMap<u32, [usize; 3]> = HashMap::new();
        let mut open: HashMap<u32, Vec<(u32, Vec<u32>)>> = HashMap::new();
        for c in 0..super::size(n) {
            let ctx = &self.contexts[c as usize];
            let k = if ctx.depth == 1 {
                2
            } else {
                usize::from(!ctx.class)
            };
            total[k] += 1;
            if ctx.empty {
                empty[k] += 1;
                continue;
            }
            let mut here = Vec::new();
            for u in self.unions_at(c) {
                held[k] += 1;
                if let Some(left) = self.open_members(c, u) {
                    *size[k].entry(left.len()).or_default() += 1;
                    by_union.entry(u).or_default()[k] += 1;
                    here.push((u, left));
                } else {
                    settled[k] += 1;
                }
            }
            if !here.is_empty() {
                open_ctx[k] += 1;
                *per[k].entry(here.len()).or_default() += 1;
                open.insert(c, here);
            }
        }
        for k in 0..3 {
            let mut p: Vec<_> = per[k].iter().collect();
            p.sort();
            let mut z: Vec<_> = size[k].iter().collect();
            z.sort();
            eprintln!(
                "{}: contexts {} empty {} with open unions {}; unions held {} settled {}; open per context {p:?}; members left {z:?}",
                ["classes", "pushed", "depth 1"][k],
                total[k],
                empty[k],
                open_ctx[k],
                held[k],
                settled[k]
            );
        }
        let mut b: Vec<_> = by_union.into_iter().collect();
        b.sort_by_key(|(_, n)| std::cmp::Reverse(n[0] + n[1] + n[2]));
        for (u, n) in b.iter().take(25) {
            eprintln!(
                "  union {} {:?} open at {n:?}",
                self.un.all[*u as usize].source, self.un.all[*u as usize].members
            );
        }
        self.parent_shape(&open);
    }

    /// Members that a parent excludes: what they would tell it empties it.
    fn parent_shape(&mut self, open: &HashMap<u32, Vec<(u32, Vec<u32>)>>) {
        let e = self.engine;
        let (mut edges, mut hits, mut last) = ([0usize; 2], [0usize; 2], [0usize; 2]);
        let mut parents_hit: HashSet<u32> = HashSet::new();
        let mut keys: HashSet<(u32, u32, u32)> = HashSet::new();
        let mut which: HashMap<(u32, u32), usize> = HashMap::new();
        let mut memo: HashMap<(u32, u32, u32), Vec<u32>> = HashMap::new();
        for (&d, unions) in open {
            for pi in 0..self.contexts[d as usize].parents.len() {
                let role = self.contexts[d as usize].parents[pi].role;
                for (u, left) in unions {
                    let mut says: Vec<Vec<u32>> = Vec::new();
                    for &m in left {
                        let case = self.un.case_of.get(&(d, m)).copied();
                        let id = case.map_or((u32::MAX, m, role), |c| (c, m, role));
                        if !memo.contains_key(&id) {
                            let mut g = self.row(m);
                            if let Some(c) = case {
                                g.extend(&self.contexts[c as usize].delta);
                            }
                            let mut h = Vec::new();
                            for g in g {
                                self.returned_by(g, role, &mut h);
                            }
                            h.sort_unstable();
                            h.dedup();
                            memo.insert(id, h);
                        }
                        says.push(memo[&id].clone());
                    }
                    if says.iter().all(Vec::is_empty) {
                        continue;
                    }
                    for k in 0..self.contexts[d as usize].parents[pi].ids.len() {
                        let p = self.contexts[d as usize].parents[pi].ids[k];
                        if self.contexts[p as usize].empty {
                            continue;
                        }
                        let at = usize::from(self.contexts[p as usize].depth == 1);
                        edges[at] += 1;
                        let mut out = 0;
                        for (i, hs) in says.iter().enumerate() {
                            let mut new: Vec<u32> = Vec::new();
                            for &h in hs {
                                if !self.holds(p, h) {
                                    new.extend(self.row(h));
                                }
                            }
                            new.sort_unstable();
                            new.dedup();
                            let has = |g: u32| self.holds(p, g) || new.binary_search(&g).is_ok();
                            let clash = new.iter().any(|&g| {
                                self.is_empty(g)
                                    || e.disjoints_by_class[g as usize]
                                        .iter()
                                        .any(|x| has(x.index()))
                                    || e.conjunctive_unsat_by_body.by_body[g as usize].iter().any(
                                        |&k| {
                                            e.rules.conjunctive_unsat[k]
                                                .bodies
                                                .iter()
                                                .all(|b| has(b.index()))
                                        },
                                    )
                            });
                            if clash {
                                out += 1;
                                hits[at] += 1;
                                keys.insert((d, left[i], role));
                                *which.entry((*u, left[i])).or_default() += 1;
                                parents_hit.insert(p);
                            }
                        }
                        if out > 0 && out + 1 >= left.len() {
                            last[at] += 1;
                        }
                    }
                }
            }
        }
        eprintln!(
            "PARENT edges into open unions {edges:?} (depth 0, 1), members excluded {hits:?}, \
             leaving at most one {last:?}, parents {}, (child, member, role) {}",
            parents_hit.len(),
            keys.len()
        );
        let mut w: Vec<_> = which.into_iter().collect();
        w.sort_by_key(|x| std::cmp::Reverse(x.1));
        for ((u, m), n) in w.iter().take(12) {
            eprintln!(
                "  parent excludes {m} of union {} x{n}",
                self.un.all[*u as usize].source
            );
        }
    }
}

/// Every union on a right side, at any place below `⊓`, `∃` and `∀`, as `S ⊑ M₁ ⊔ … ⊔ Mₙ` over
/// classes. New classes have the prefix `urn:u#`.
pub fn name_unions(internal: &InternalOntology) -> InternalOntology {
    let mut n = Namer {
        out: internal.clone(),
        atoms: HashMap::new(),
        next: 0,
        more: Vec::new(),
    };
    for ax in internal.axioms.clone() {
        match ax {
            Axiom::SubClassOf { sub, sup } => n.emit(sub, sup),
            Axiom::EquivalentClasses(m) => {
                for &b in &m {
                    if n.has_union(b) {
                        for &a in m.iter().filter(|&&a| a != b) {
                            n.emit(a, b);
                        }
                    }
                }
            }
            Axiom::ObjectPropertyDomain { role, domain } if n.has_union(domain) => {
                let s = n.fresh();
                n.more.push(Axiom::ObjectPropertyDomain { role, domain: s });
                n.emit_new(s, domain);
            }
            Axiom::ObjectPropertyRange { role, range } if n.has_union(range) => {
                let s = n.fresh();
                n.more.push(Axiom::ObjectPropertyRange { role, range: s });
                n.emit_new(s, range);
            }
            Axiom::DisjointUnion { class, members } => {
                let sub = n.out.concepts.atomic(class);
                let sup = n.out.concepts.or(members);
                n.emit_new(sub, sup);
            }
            _ => {}
        }
    }
    eprintln!(
        "name_unions: {} new classes, {} axioms",
        n.next,
        n.more.len()
    );
    n.out.axioms.append(&mut n.more);
    n.out
}

struct Namer {
    out: InternalOntology,
    atoms: HashMap<ConceptId, ConceptId>,
    next: u32,
    more: Vec<Axiom>,
}

impl Namer {
    fn has_union(&self, c: ConceptId) -> bool {
        match self.out.concepts.get(c) {
            ConceptExpr::Or(_) => true,
            ConceptExpr::And(ops) => ops.iter().any(|&o| self.has_union(o)),
            ConceptExpr::Some(_, f) | ConceptExpr::All(_, f) => self.has_union(*f),
            _ => false,
        }
    }
    fn fresh(&mut self) -> ConceptId {
        self.next += 1;
        let id: ClassId = self
            .out
            .vocabulary
            .intern_class(&format!("urn:u#{}", self.next));
        self.out.concepts.atomic(id)
    }
    fn is_atomic(&self, c: ConceptId) -> bool {
        matches!(self.out.concepts.get(c), ConceptExpr::Atomic(_))
    }
    /// A class with the same members.
    fn atom(&mut self, c: ConceptId) -> ConceptId {
        if self.is_atomic(c) {
            return c;
        }
        if let Some(&a) = self.atoms.get(&c) {
            return a;
        }
        let a = self.fresh();
        self.atoms.insert(c, a);
        self.more.push(Axiom::SubClassOf { sub: a, sup: c });
        self.more.push(Axiom::SubClassOf { sub: c, sup: a });
        if self.has_union(c) {
            self.emit(a, c);
        }
        a
    }
    /// The same for an axiom that is not in the input.
    fn emit_new(&mut self, sub: ConceptId, sup: ConceptId) {
        self.more.push(Axiom::SubClassOf { sub, sup });
        self.emit(sub, sup);
    }
    fn emit(&mut self, sub: ConceptId, sup: ConceptId) {
        if !self.has_union(sup) {
            return;
        }
        match self.out.concepts.get(sup).clone() {
            ConceptExpr::And(ops) => {
                for o in ops {
                    self.emit(sub, o);
                }
            }
            ConceptExpr::Or(ds) => {
                let done = self.is_atomic(sub) && ds.iter().all(|&d| self.is_atomic(d));
                let s = if self.is_atomic(sub) {
                    sub
                } else {
                    self.atom(sub)
                };
                let ds: Vec<ConceptId> = ds.iter().map(|&d| self.atom(d)).collect();
                if !done {
                    let sup = self.out.concepts.or(ds);
                    self.more.push(Axiom::SubClassOf { sub: s, sup });
                }
            }
            ConceptExpr::Some(r, f) => {
                let k = self.fresh();
                let sup = self.out.concepts.some(r, k);
                self.more.push(Axiom::SubClassOf { sub, sup });
                self.emit_new(k, f);
            }
            ConceptExpr::All(r, f) => {
                let k = self.fresh();
                let sup = self.out.concepts.all(r, k);
                self.more.push(Axiom::SubClassOf { sub, sup });
                self.emit_new(k, f);
            }
            _ => {}
        }
    }
}
