//! `RUSTDL_SAT_INVERSE`: what a successor learns from its parent through an inverse role, and
//! what it says back. Design and soundness argument:
//! `docs/superpowers/specs/2026-12-28-saturation-inverse-design.md`.
//!
//! The engine keeps one node per filler, so it cannot record what one parent says about its own
//! successor. Here a successor is a *context* `(B, P)`: the filler `B` and the classes `P` its
//! parent pushes onto it, standing for the class `B ⊓ ⨅P`. A context stores only the subsumers
//! it has beyond the engine's row of `B`. Everything derived is a class inclusion that holds in
//! every model, so what reaches a class of the engine is given back to it as a subsumption.
//!
//! [`compile`] turns role axioms into signed triggers before the saturation, [`round`] builds
//! the contexts over a finished one.

mod wanted;

use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use fixedbitset::FixedBitSet;
use hashbrown::{HashMap, HashSet};
use owl_dl_core::ir::{ConceptExpr, ConceptId, ConceptPool, Role};
use owl_dl_core::ontology::{Axiom, InternalOntology, SubRolePath};
use owl_dl_core::{ClassId, RoleId};

use wanted::Wanted;

use crate::{
    AtomicSubsumption, ConjunctiveTrigger, ElRules, ExistentialTrigger, Subsumers,
    TseitinAllocator, WorklistEngine, build_signed_role_hierarchy, has_polarity_axioms,
    row_minus_all, self_or_conjuncts, self_restriction_roles_on_right,
};

/// `2·i` for the named role `i`, `2·i + 1` for its inverse.
type Signed = u32;

fn signed(r: Role) -> Signed {
    2 * r.role_id().index() + u32::from(r.is_inverse())
}

fn flip(s: Signed) -> Signed {
    s ^ 1
}

fn role(s: Signed) -> Role {
    let r = RoleId::new(s / 2);
    if s & 1 == 1 {
        Role::inverse(r)
    } else {
        Role::named(r)
    }
}

/// `∃σ.G ⊑ H`; `guard` `None` is `⊤`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Trigger {
    role: Signed,
    guard: Option<u32>,
    head: u32,
}

/// The ontology with what the lowering has no rule for written in a form it has:
/// - an inverse in a class expression also by a name for it, a declared one if there is one;
/// - `C ⊑ ∀R.D`, `D` not atomic, also as `∃R⁻.C ⊑ D`;
/// - `DisjointClasses` with members that are not atomic also as `Cᵢ ⊓ Cⱼ ⊑ ⊥`.
///
/// Axioms are only added, and what is added follows from the input and the definitions of the
/// new names. `None` if there is nothing to add.
pub(crate) fn rewrite(internal: &InternalOntology) -> Option<InternalOntology> {
    let pool = &internal.concepts;
    let inverse_used = pool.iter_exprs().any(|e| match e {
        ConceptExpr::Some(r, _)
        | ConceptExpr::All(r, _)
        | ConceptExpr::Min(_, r, _)
        | ConceptExpr::Max(_, r, _)
        | ConceptExpr::SelfRestriction(r) => r.is_inverse(),
        _ => false,
    });
    let atomic = |c: ConceptId| matches!(pool.get(c), ConceptExpr::Atomic(_));
    let universal = |c: ConceptId| {
        self_or_conjuncts(c, pool)
            .into_iter()
            .any(|op| matches!(pool.get(op), ConceptExpr::All(_, d) if !atomic(*d)))
    };
    let rewritten = |ax: &Axiom| match ax {
        Axiom::DisjointClasses(members) => !members.iter().all(|&c| atomic(c)),
        Axiom::SubClassOf { sup, .. } => universal(*sup),
        Axiom::EquivalentClasses(members) => members.iter().any(|&c| universal(c)),
        _ => false,
    };
    if !inverse_used && !internal.axioms.iter().any(rewritten) {
        return None;
    }
    let mut out = internal.clone();
    let mut names = Names::new(&out);
    let mut memo = HashMap::new();
    let mut axioms = std::mem::take(&mut out.axioms);
    if inverse_used {
        // Beside the originals: some rules for nominals read `∃R⁻.C` as it is.
        let mut named = axioms.clone();
        for ax in &mut named {
            let concepts: Vec<&mut ConceptId> = match ax {
                Axiom::SubClassOf { sub, sup } => vec![sub, sup],
                Axiom::EquivalentClasses(m) | Axiom::DisjointClasses(m) => m.iter_mut().collect(),
                Axiom::DisjointUnion { members, .. } => members.iter_mut().collect(),
                Axiom::ObjectPropertyDomain { domain: c, .. }
                | Axiom::ObjectPropertyRange { range: c, .. }
                | Axiom::ClassAssertion { class: c, .. } => vec![c],
                _ => Vec::new(),
            };
            for c in concepts {
                *c = names.forward(*c, &mut out.concepts, &mut memo);
            }
        }
        let changed = named.into_iter().zip(&axioms).filter(|(a, b)| a != *b);
        let changed: Vec<Axiom> = changed.map(|(a, _)| a).collect();
        axioms.extend(changed);
    }
    let mut more = Vec::new();
    let bot = out.concepts.bot();
    for ax in &axioms {
        match ax {
            Axiom::DisjointClasses(members) => {
                let atomic = |c: ConceptId| matches!(out.concepts.get(c), ConceptExpr::Atomic(_));
                let mut pairs = Vec::new();
                for (i, &a) in members.iter().enumerate() {
                    for &b in &members[i + 1..] {
                        if a != b && !(atomic(a) && atomic(b)) {
                            let mut ops = self_or_conjuncts(a, &out.concepts);
                            ops.extend(self_or_conjuncts(b, &out.concepts));
                            pairs.push(ops);
                        }
                    }
                }
                for ops in pairs {
                    let sub = out.concepts.and(ops);
                    more.push(Axiom::SubClassOf { sub, sup: bot });
                }
            }
            Axiom::SubClassOf { sub, sup } => {
                names.universals(*sub, *sup, &mut out.concepts, &mut more);
            }
            Axiom::EquivalentClasses(members) => {
                for &a in members {
                    for &b in members.iter().filter(|&&b| b != a) {
                        names.universals(a, b, &mut out.concepts, &mut more);
                    }
                }
            }
            _ => {}
        }
    }
    axioms.append(&mut more);
    for (name, r) in names.new {
        let id = out.vocabulary.intern_role(&name);
        axioms.push(Axiom::InverseObjectProperties(
            Role::named(id),
            Role::named(r),
        ));
    }
    out.axioms = axioms;
    Some(out)
}

/// Names for the inverses of roles.
struct Names {
    of: HashMap<RoleId, RoleId>,
    /// Names to declare, with the role each is the inverse of; ids count up from the
    /// vocabulary's roles in this order.
    new: Vec<(String, RoleId)>,
    next: u32,
}

impl Names {
    fn new(internal: &InternalOntology) -> Self {
        let mut of = HashMap::new();
        for ax in &internal.axioms {
            if let Axiom::InverseObjectProperties(a, b) = ax
                && a.is_inverse() == b.is_inverse()
            {
                of.entry(a.role_id()).or_insert(b.role_id());
                of.entry(b.role_id()).or_insert(a.role_id());
            }
        }
        let next = u32::try_from(internal.vocabulary.num_roles()).expect("role count fits in u32");
        Self {
            of,
            new: Vec::new(),
            next,
        }
    }

    /// `r` itself if it is a name, or a name for it.
    fn name(&mut self, r: Role) -> Role {
        if !r.is_inverse() {
            return r;
        }
        let id = r.role_id();
        let name = *self.of.entry(id).or_insert_with(|| {
            // Not an IRI a source can hold.
            self.new
                .push((format!("urn:rustdl:inverse {}", id.index()), id));
            self.next += 1;
            RoleId::new(self.next - 1)
        });
        Role::named(name)
    }

    /// `c` with every inverse named.
    fn forward(
        &mut self,
        c: ConceptId,
        pool: &mut ConceptPool,
        memo: &mut HashMap<ConceptId, ConceptId>,
    ) -> ConceptId {
        if let Some(&d) = memo.get(&c) {
            return d;
        }
        let d = owl_dl_core::nesting::deep(|| {
            let mut each = |ops: &[ConceptId], pool: &mut ConceptPool| {
                ops.iter()
                    .map(|&op| self.forward(op, pool, memo))
                    .collect::<Vec<_>>()
            };
            match pool.get(c).clone() {
                ConceptExpr::Not(d) => {
                    let d = self.forward(d, pool, memo);
                    pool.not(d)
                }
                ConceptExpr::And(ops) => {
                    let ops = each(&ops, pool);
                    pool.and(ops)
                }
                ConceptExpr::Or(ops) => {
                    let ops = each(&ops, pool);
                    pool.or(ops)
                }
                ConceptExpr::Some(r, d) => {
                    let d = self.forward(d, pool, memo);
                    pool.some(self.name(r), d)
                }
                ConceptExpr::All(r, d) => {
                    let d = self.forward(d, pool, memo);
                    pool.all(self.name(r), d)
                }
                ConceptExpr::Min(n, r, d) => {
                    let d = self.forward(d, pool, memo);
                    pool.min(n, self.name(r), d)
                }
                ConceptExpr::Max(n, r, d) => {
                    let d = self.forward(d, pool, memo);
                    pool.max(n, self.name(r), d)
                }
                // `∃R⁻.Self` is `∃R.Self`.
                ConceptExpr::SelfRestriction(r) => pool.self_restriction(Role::named(r.role_id())),
                _ => c,
            }
        });
        memo.insert(c, d);
        d
    }

    /// `sub ⊑ ∀R.D` for each such conjunct of `sup` with a `D` that is not atomic.
    fn universals(
        &mut self,
        sub: ConceptId,
        sup: ConceptId,
        pool: &mut ConceptPool,
        out: &mut Vec<Axiom>,
    ) {
        for op in self_or_conjuncts(sup, pool) {
            if let ConceptExpr::All(r, d) = *pool.get(op)
                && !matches!(pool.get(d), ConceptExpr::Atomic(_))
            {
                let back = self.name(r.flip());
                let sub = pool.some(back, sub);
                out.push(Axiom::SubClassOf { sub, sup: d });
            }
        }
    }
}

/// The rules of [`round`] that are not already in [`ElRules`].
#[derive(Debug, Clone)]
pub(crate) struct Inverse {
    /// `supers[r]`: every signed `s` with `r ⊑ s`.
    supers: Vec<FixedBitSet>,
    triggers: Vec<Trigger>,
    /// Classes that stand for `∃R.C` and have that edge.
    markers: HashSet<u32>,
    /// `(R, C) ↦` the class that an `R`-edge into `C` puts its source in.
    marker_of: HashMap<(Signed, u32), u32>,
    /// By class that stands for some `∃R.C`: this, and all `∃R'.C'` that hold by the same
    /// element or one on the path to it.
    exists_of: HashMap<u32, Vec<(Signed, u32)>>,
    /// `(G, σ, H)`, sorted: the triggers the compilation adds. The engine does without them.
    added: Vec<(u32, Signed, u32)>,
    /// The classes made for them.
    internal: Range<u32>,
    /// The classes that the lowering made up.
    auxiliary: Range<usize>,
    /// A bound cut the compilation short.
    cut: bool,
}

/// Classes the compilation may add.
const MAX_STATES: usize = 1_000_000;
/// How deep chains may nest through each other. A regular role box stays far below.
const MAX_NESTING: usize = 12;

struct Compiler<'a> {
    rules: &'a mut ElRules,
    tseitin: &'a mut TseitinAllocator,
    supers: Vec<FixedBitSet>,
    /// The least signed role equivalent to each one.
    canon: Vec<Signed>,
    /// Chains `(σ₁…σₙ, τ)` over canonical roles, by `τ`.
    chains: HashMap<Signed, Vec<Vec<Signed>>>,
    /// Roles with chains, ascending.
    tops: Vec<Signed>,
    triggers: Vec<Trigger>,
    added: Vec<(u32, Signed, u32)>,
    /// `E ⊑ E'` where a path for `E` is one for `E'`.
    by_path: Vec<(u32, u32)>,
    /// `(σ, C) ↦ E`, the class `∃σ.C`.
    states: HashMap<(Signed, Option<u32>), u32>,
    cut: bool,
}

impl Compiler<'_> {
    fn is_sub(&self, r: Signed, s: Signed) -> bool {
        self.supers[r as usize].contains(s as usize)
    }

    fn fresh(&mut self) -> u32 {
        let id = self.tseitin.next_id;
        self.tseitin.next_id = id.checked_add(1).expect("synthetic id overflow");
        id
    }

    fn sub(&mut self, sub: u32, sup: u32) {
        if sub != sup {
            self.rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: ClassId::new(sub),
                sup: ClassId::new(sup),
            });
        }
    }

    /// Add `∃σ.G ⊑ H`.
    fn trigger(&mut self, role: Signed, guard: Option<u32>, head: u32) {
        self.triggers.push(Trigger { role, guard, head });
        if let Some(g) = guard {
            self.added.push((g, role, head));
        } else {
            self.engine_trigger(role, guard, head);
        }
    }

    fn engine_trigger(&mut self, role: Signed, guard: Option<u32>, head: u32) {
        let named: Vec<Signed> = if role & 1 == 0 {
            vec![role]
        } else {
            let below: Vec<Signed> = (0..u32::try_from(self.supers.len()).expect("fits"))
                .step_by(2)
                .filter(|&s| self.is_sub(s, role))
                .collect();
            // The engine goes up the named hierarchy itself: the greatest ones are enough.
            below
                .iter()
                .copied()
                .filter(|&s| {
                    !below
                        .iter()
                        .any(|&t| t != s && self.is_sub(s, t) && (!self.is_sub(t, s) || t < s))
                })
                .collect()
        };
        for s in named {
            let (role, head) = (RoleId::new(s / 2), ClassId::new(head));
            if let Some(g) = guard {
                self.rules.existential_triggers.push(ExistentialTrigger {
                    role,
                    body: ClassId::new(g),
                    head,
                });
                continue;
            }
            let heads = self.rules.role_domains.entry(role).or_default();
            if !heads.contains(&head) {
                heads.push(head);
            }
        }
    }

    /// Whether some chain ends in a role below `σ`.
    fn has_chains(&self, s: Signed) -> bool {
        self.tops.iter().any(|&t| self.is_sub(t, s))
    }

    /// The class `E = ∃σ.C`, with triggers that put into it every element with a path to `C`
    /// that the role axioms make a `σ`-edge. `None` when a bound is hit.
    fn exists(&mut self, s: Signed, body: Option<u32>, depth: usize) -> Option<u32> {
        let s = self.canon[s as usize];
        if let Some(&e) = self.states.get(&(s, body)) {
            return Some(e);
        }
        if depth > MAX_NESTING || self.states.len() >= MAX_STATES {
            self.cut = true;
            return None;
        }
        let known = body.filter(|_| s & 1 == 0).and_then(|b| {
            self.tseitin
                .by_existential
                .get(&(RoleId::new(s / 2), ClassId::new(b)))
                .copied()
        });
        let e = match known {
            Some(m) => m.index(),
            None => self.fresh(),
        };
        self.states.insert((s, body), e);
        if known.is_some() {
            self.triggers.push(Trigger {
                role: s,
                guard: body,
                head: e,
            });
        } else {
            self.trigger(s, body, e);
        }
        for t in self.tops.clone() {
            if t != s
                && self.is_sub(t, s)
                && let Some(below) = self.exists(t, body, depth + 1)
            {
                self.sub(below, e);
                self.by_path.push((below, e));
            }
        }
        let chains = self.chains.get(&s).cloned().unwrap_or_default();
        let transitive = |c: &[Signed]| c.len() == 2 && c[0] == s && c[1] == s;
        // `L = ∀σ⁻.E`: where a σ-edge can be followed by what the chains `σ∘… ⊑ σ` allow.
        // Without such chains `C` (and `E`, if transitive) do.
        let left: Vec<&Vec<Signed>> = chains
            .iter()
            .filter(|c| c[0] == s && !transitive(c))
            .collect();
        let mut from = body;
        if let Some(b) = body
            && !left.is_empty()
        {
            let l = self.fresh();
            self.sub(b, l);
            self.trigger(s, Some(l), e);
            for c in left {
                if let Some(x) = self.path(&c[1..], Some(l), depth) {
                    self.sub(x, l);
                }
            }
            from = Some(l);
        }
        for c in &chains {
            if transitive(c) {
                match (from, body) {
                    (Some(l), Some(b)) if l != b => self.sub(e, l),
                    _ => self.trigger(s, Some(e), e),
                }
            } else if c[0] != s {
                // A chain that ends in σ goes on from an element of `E`.
                let (steps, to) = match c.split_last() {
                    Some((&last, init)) if last == s => (init, Some(e)),
                    _ => (&c[..], from),
                };
                if let Some(x) = self.path(steps, to, depth) {
                    self.sub(x, e);
                    self.by_path.push((x, e));
                }
            }
        }
        Some(e)
    }

    /// The class `∃σ₁…∃σₙ.C`.
    fn path(&mut self, steps: &[Signed], to: Option<u32>, depth: usize) -> Option<u32> {
        let mut at = to;
        for &s in steps.iter().rev() {
            at = Some(self.exists(s, at, depth + 1)?);
        }
        at
    }
}

/// The signed triggers of the ontology, with chains, transitivity and reflexivity compiled into
/// them. New classes and triggers are added to `rules` too. `None` when nothing can be pushed.
pub(crate) fn compile(
    internal: &InternalOntology,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
) -> Option<Inverse> {
    let through_chain = internal.axioms.iter().any(|ax| match ax {
        Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(parts),
            sup,
        } => sup.is_inverse() || parts.iter().any(|r| r.is_inverse()),
        _ => false,
    });
    if !has_polarity_axioms(internal)
        && !through_chain
        && tseitin.forall_atomic_key_by_role.is_empty()
    {
        return None;
    }
    let hierarchy = build_signed_role_hierarchy(internal);
    let n = 2 * internal.vocabulary.num_roles();
    let ids = || 0..u32::try_from(n).expect("role count fits in u32");
    let mut supers = vec![FixedBitSet::with_capacity(n); n];
    for s in ids() {
        for r in hierarchy.signed_sub_roles(role(s)) {
            supers[signed(r) as usize].insert(s as usize);
        }
    }
    let canon: Vec<Signed> = ids()
        .map(|s| {
            ids()
                .find(|&t| {
                    supers[s as usize].contains(t as usize)
                        && supers[t as usize].contains(s as usize)
                })
                .unwrap_or(s)
        })
        .collect();

    let mut chains: BTreeSet<(Signed, Vec<Signed>)> = BTreeSet::new();
    let mut add_chain = |parts: Vec<Signed>, sup: Signed| {
        let back = parts.iter().rev().map(|&p| canon[flip(p) as usize]);
        chains.insert((canon[flip(sup) as usize], back.collect()));
        let parts = parts.iter().map(|&p| canon[p as usize]).collect();
        chains.insert((canon[sup as usize], parts));
    };
    let mut reflexive: Vec<Signed> = Vec::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } if parts.len() >= 2 => {
                add_chain(parts.iter().map(|&p| signed(p)).collect(), signed(*sup));
            }
            Axiom::TransitiveRole(r) => add_chain(vec![signed(*r); 2], signed(*r)),
            Axiom::ReflexiveRole(r) => reflexive.extend([signed(*r), flip(signed(*r))]),
            _ => {}
        }
    }
    let mut by_top: HashMap<Signed, Vec<Vec<Signed>>> = HashMap::new();
    for (top, parts) in chains {
        by_top.entry(top).or_default().push(parts);
    }
    let mut tops: Vec<Signed> = by_top.keys().copied().collect();
    tops.sort_unstable();

    // The rules as written. `true`: the engine has the trigger already.
    let mut told: Vec<(Trigger, bool)> = Vec::new();
    let named = |r: RoleId| 2 * r.index();
    for t in &rules.existential_triggers {
        let trigger = Trigger {
            role: named(t.role),
            guard: Some(t.body.index()),
            head: t.head.index(),
        };
        told.push((trigger, true));
    }
    let sides = [(&rules.role_domains, 0), (&rules.role_ranges, 1)];
    for (table, side) in sides {
        for (&r, heads) in table {
            for h in heads {
                let trigger = Trigger {
                    role: named(r) + side,
                    guard: None,
                    head: h.index(),
                };
                told.push((trigger, side == 0));
            }
        }
    }
    for (&(r, k), key) in &tseitin.forall_atomic_key_by_role {
        let trigger = Trigger {
            role: flip(named(r)),
            guard: Some(key.index()),
            head: k.index(),
        };
        told.push((trigger, false));
    }
    let mut poisoned: Vec<RoleId> = rules.poisoned_roles.iter().copied().collect();
    poisoned.sort_unstable_by_key(|r| r.index());
    if !poisoned.is_empty() {
        let head = tseitin.introduce_bot_key(rules).index();
        for r in poisoned {
            let trigger = Trigger {
                role: named(r),
                guard: None,
                head,
            };
            told.push((trigger, false));
        }
    }
    // Hash map order would make the new class ids nondeterministic.
    told.sort_unstable();
    told.dedup_by_key(|t| t.0);
    let markers = rules
        .existential_facts
        .iter()
        .filter(|f| tseitin.by_existential.get(&(f.role, f.target)) == Some(&f.sub))
        .map(|f| f.sub.index())
        .collect();

    let marker_of: HashMap<(Signed, u32), u32> = tseitin
        .by_existential
        .iter()
        .map(|(&(r, c), m)| ((named(r), c.index()), m.index()))
        .collect();
    let first = tseitin.next_id;
    let mut compiler = Compiler {
        rules,
        tseitin,
        supers,
        canon,
        chains: by_top,
        tops,
        triggers: Vec::new(),
        added: Vec::new(),
        by_path: Vec::new(),
        states: HashMap::new(),
        cut: false,
    };
    let mut asserted: HashSet<u32> = HashSet::new();
    let stands: HashMap<u32, (Signed, u32)> = marker_of.iter().map(|(&k, &m)| (m, k)).collect();
    for (t, in_engine) in told {
        if let Some(&(r, c)) = stands.get(&t.head)
            && !(t.guard == Some(c) && compiler.is_sub(t.role, r))
        {
            asserted.insert(t.head);
        }
        compiler.triggers.push(t);
        if !in_engine {
            compiler.engine_trigger(t.role, t.guard, t.head);
        }
        if compiler.has_chains(t.role)
            && let Some(e) = compiler.exists(t.role, t.guard, 0)
        {
            compiler.sub(e, t.head);
        }
    }
    compiler.triggers.sort_unstable();
    compiler.triggers.dedup();
    compiler.added.sort_unstable();
    compiler.added.dedup();
    // `r` reflexive, `r ⊑ σ`: every element is its own σ-successor.
    for i in 0..compiler.triggers.len() {
        let t = compiler.triggers[i];
        if let Some(g) = t.guard
            && reflexive.iter().any(|&r| compiler.is_sub(r, t.role))
        {
            compiler.sub(g, t.head);
        }
    }
    // `C ⊑ ∃r.Self`, `r ⊑ σ`: a member of `C` is its own σ-successor.
    let mut selves: Vec<(ClassId, RoleId)> = Vec::new();
    let mut told_self = |sub: ConceptId, sup: ConceptId| {
        if let ConceptExpr::Atomic(c) = internal.concepts.get(sub) {
            let roles = self_restriction_roles_on_right(sup, &internal.concepts);
            selves.extend(roles.into_iter().map(|r| (*c, r)));
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => told_self(*sub, *sup),
            Axiom::EquivalentClasses(members) => {
                for &a in members {
                    for &b in members.iter().filter(|&&b| b != a) {
                        told_self(a, b);
                    }
                }
            }
            _ => {}
        }
    }
    selves.sort_unstable_by_key(|(c, r)| (c.index(), r.index()));
    selves.dedup();
    for (class, self_role) in selves {
        let on = named(self_role);
        for i in 0..compiler.triggers.len() {
            let t = compiler.triggers[i];
            if !compiler.is_sub(on, t.role) && !compiler.is_sub(flip(on), t.role) {
                continue;
            }
            match t.guard {
                Some(g) => compiler
                    .rules
                    .conjunctive_triggers
                    .push(ConjunctiveTrigger {
                        bodies: vec![class, ClassId::new(g)],
                        head: ClassId::new(t.head),
                    }),
                None => compiler.sub(class.index(), t.head),
            }
        }
    }
    let made = compiler.tseitin.next_id;
    let states = compiler.states.iter();
    let stands_for: HashMap<u32, (Signed, u32)> = states
        .filter_map(|(&(s, c), &e)| Some((e, (s, c?))))
        .chain(stands.into_iter().filter(|(m, _)| !asserted.contains(m)))
        .collect();
    let mut ups: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(e, up) in &compiler.by_path {
        ups.entry(e).or_default().push(up);
    }
    let exists_of = stands_for.keys().map(|&e| {
        let mut seen = vec![e];
        let mut at = 0;
        while let Some(x) = seen.get(at) {
            for &up in ups.get(x).into_iter().flatten() {
                if !seen.contains(&up) {
                    seen.push(up);
                }
            }
            at += 1;
        }
        let all = seen.iter().filter_map(|x| stands_for.get(x).copied());
        (e, all.collect())
    });
    let exists_of = exists_of.collect();
    Some(Inverse {
        supers: compiler.supers,
        triggers: compiler.triggers,
        markers,
        exists_of,
        marker_of,
        added: compiler.added,
        internal: first..made,
        auxiliary: internal.vocabulary.num_classes()..made as usize,
        cut: compiler.cut,
    })
}

/// An edge `⊑ ∃role.target` that a class has because it is below `source`.
#[derive(Clone, Copy, Debug)]
struct Edge {
    role: Signed,
    target: u32,
    source: u32,
}

/// The contexts with a `role`-edge to a context.
struct Parents {
    role: Signed,
    ids: Vec<u32>,
    /// What the context says about them, in the order found.
    gives: Vec<u32>,
    given: HashSet<u32>,
}

const INHERITED: u32 = 1 << 31;

/// What a context says about its `role`-successors beyond what its class says.
#[derive(Default)]
struct Pushes {
    role: Signed,
    /// Sorted.
    heads: Vec<u32>,
    /// How much of the log is in `heads`.
    seen: usize,
    /// The sizes of what the successors were last found with: `heads`, those of the class, and
    /// the number of edges.
    done: Option<(usize, usize, usize)>,
}

/// The context `(base, P)`, or the class `base` itself, for which `P` is empty.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct Context {
    base: u32,
    class: bool,
    /// Wanted subsumers beyond the row of `base` and, for `(base, P)`, beyond the context of
    /// the class `base`; sorted.
    delta: Vec<u32>,
    /// The members of `delta` as they came, and later ones of the context of the class `base`,
    /// marked [`INHERITED`]. The rules of the first `fired` have fired.
    log: Vec<u32>,
    fired: usize,
    pushes: Vec<Pushes>,
    /// Edges beyond those of `base`, and the classes they come from.
    edges: Vec<Edge>,
    sources: Vec<u32>,
    parents: Vec<Parents>,
    /// `(role, child)`.
    children: Vec<(Signed, u32)>,
    /// For a class, the contexts `(base, P)`. They have all it has.
    heirs: Vec<u32>,
    empty: bool,
    queued: bool,
    /// For a class, whether it is linked to the targets of the edges of its row.
    linked: bool,
    /// The edges have to be looked at (again).
    expand: bool,
}

/// What a round found: `(X, H)` for `X ⊑ H`, and the empty classes.
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) subsumers: Vec<(u32, u32)>,
    pub(crate) empty: Vec<u32>,
    pub(crate) contexts: usize,
    /// The context bound was hit.
    pub(crate) cut: bool,
    /// The deadline passed.
    pub(crate) late: bool,
    /// What a context can have beyond the row of its base, and what a rule or an edge needs.
    can: FixedBitSet,
    matters: FixedBitSet,
}

impl Found {
    /// Whether another round can find nothing, given the closure before and after the engine
    /// took this one: every class has only gained what its context had.
    pub(crate) fn settled(&self, before: &Subsumers, after: &Subsumers) -> bool {
        let n = after.unsatisfiable.len();
        let gain = |x: u32| {
            row_minus_all(
                &after.subsumers,
                x as usize,
                &[(&before.subsumers, x as usize)],
            )
        };
        let gains: Vec<Vec<u32>> = (0u32..).take(n).map(gain).collect();
        let empties = (0..n)
            .filter(|&x| after.unsatisfiable.contains(x) && !before.unsatisfiable.contains(x));
        let known: HashSet<usize> = self.empty.iter().map(|&x| x as usize).collect();
        for x in empties {
            if !known.contains(&x) || self.can.contains(x) {
                return false;
            }
        }
        for (x, gained) in (0u32..).zip(&gains) {
            let at = self.subsumers.partition_point(|p| p.0 < x);
            let found = self.subsumers[at..].iter().take_while(|p| p.0 == x);
            let new = |d: &&u32| self.matters.contains(**d as usize);
            for d in gained.iter().filter(new) {
                // Contexts that have `x` would have to learn of `d`.
                if self.can.contains(x as usize)
                    || !found.clone().any(|&(_, h)| {
                        after.subsumers.contains(h as usize, *d)
                            && gains[h as usize].binary_search(d).is_err()
                    })
                {
                    return false;
                }
            }
        }
        true
    }
}

struct Round<'a> {
    engine: &'a WorklistEngine,
    inverse: &'a Inverse,
    /// Triggers by guard, `(σ, H)`; and those with guard `⊤`.
    by_guard: Vec<Vec<(Signed, u32)>>,
    unguarded: Vec<(Signed, u32)>,
    /// Told edges by class.
    told: Vec<Vec<(Signed, u32)>>,
    /// Roles `σ` for which some edge role `R` has `R⁻ ⊑ σ`, and `R ⊑ σ`.
    pushes: FixedBitSet,
    returns: FixedBitSet,
    wanted: Wanted,
    wanted_by_class: Wanted,
    /// By base and class: whether a context of the base wants the class or one above it.
    useful: HashMap<u32, HashMap<u32, bool>>,
    useful_somewhere: HashMap<u32, bool>,
    edges_of: HashMap<u32, Rc<[Edge]>>,
    heads_of: HashMap<(u32, Signed), Rc<[u32]>>,
    returned_of: HashMap<(u32, Signed), Rc<[u32]>>,
    markers_of: HashMap<(Signed, u32), Rc<[u32]>>,
    /// By role, the classes that say something about its successors.
    pushers: HashMap<Signed, Rc<FixedBitSet>>,
    contexts: Vec<Context>,
    /// The contexts of classes.
    class_of: Vec<Option<u32>>,
    by_key: HashMap<(u32, Box<[u32]>), u32>,
    todo: Vec<u32>,
    /// Whether contexts push. Before, the classes get what the added triggers say of them.
    pushing: bool,
    reported: HashSet<(u32, u32)>,
    found: Found,
    max_contexts: usize,
}

impl<'a> Round<'a> {
    fn new(engine: &'a WorklistEngine, inverse: &'a Inverse, max_contexts: usize) -> Self {
        let n = engine.num_total_classes;
        let mut told: Vec<Vec<(Signed, u32)>> = vec![Vec::new(); n];
        for f in &engine.rules.existential_facts {
            told[f.sub.index() as usize].push((2 * f.role.index(), f.target.index()));
        }
        let roles = inverse.supers.len();
        let mut pushes = FixedBitSet::with_capacity(roles);
        let mut returns = FixedBitSet::with_capacity(roles);
        for list in &mut told {
            list.sort_unstable();
            list.dedup();
            for &(r, _) in list.iter() {
                pushes.union_with(&inverse.supers[flip(r) as usize]);
                returns.union_with(&inverse.supers[r as usize]);
            }
        }
        // Triggers lowered after the compilation (nominal `∀` keys) are only here.
        let mut triggers = inverse.triggers.clone();
        triggers.extend(engine.rules.existential_triggers.iter().map(|t| Trigger {
            role: 2 * t.role.index(),
            guard: Some(t.body.index()),
            head: t.head.index(),
        }));
        triggers.sort_unstable();
        triggers.dedup();
        let mut by_guard: Vec<Vec<(Signed, u32)>> = vec![Vec::new(); n];
        let mut unguarded = Vec::new();
        for t in triggers {
            let used = pushes.contains(t.role as usize) || returns.contains(t.role as usize);
            match t.guard {
                _ if !used => {}
                Some(g) => by_guard[g as usize].push((t.role, t.head)),
                None => unguarded.push((t.role, t.head)),
            }
        }
        Self {
            engine,
            inverse,
            by_guard,
            unguarded,
            told,
            pushes,
            returns,
            wanted: Wanted::default(),
            wanted_by_class: Wanted::default(),
            useful: HashMap::new(),
            useful_somewhere: HashMap::new(),
            edges_of: HashMap::new(),
            heads_of: HashMap::new(),
            returned_of: HashMap::new(),
            markers_of: HashMap::new(),
            pushers: HashMap::new(),
            contexts: Vec::new(),
            class_of: vec![None; n],
            by_key: HashMap::new(),
            todo: Vec::new(),
            pushing: false,
            reported: HashSet::new(),
            found: Found::default(),
            max_contexts,
        }
    }

    /// `c ⊑ d` in the engine's closure.
    fn below(&self, c: u32, d: u32) -> bool {
        self.engine.subsumers.subsumers.contains(c as usize, d)
    }

    fn row(&self, c: u32) -> Vec<u32> {
        self.engine.subsumers.subsumers.row_ascending(c as usize)
    }

    fn is_empty(&self, c: u32) -> bool {
        self.engine.subsumers.unsatisfiable.contains(c as usize)
    }

    /// `r ⊑ s`.
    fn is_sub(&self, r: Signed, s: Signed) -> bool {
        self.inverse.supers[r as usize].contains(s as usize)
    }

    /// Whether some rule of a context reads the class `g` itself.
    fn read(&self, g: u32) -> bool {
        let i = g as usize;
        let e = self.engine;
        !self.by_guard[i].is_empty()
            || !e.disjoints_by_class[i].is_empty()
            || !e.conjunctive_by_body.by_body[i].is_empty()
            || !e.conjunctive_unsat_by_body.by_body[i].is_empty()
    }

    /// What of `heads` leads to anything on a `base` and is not known there.
    fn useful_at(&mut self, base: u32, heads: &[u32]) -> Vec<u32> {
        let mut useful = self.useful.remove(&base).unwrap_or_default();
        let mut out = Vec::new();
        for &h in heads {
            let u = *useful.entry(h).or_insert_with(|| {
                let new = |g: u32| self.wanted.at(base, g) && !self.below(base, g);
                self.is_empty(h) || self.row(h).into_iter().any(new)
            });
            if u && !self.class_holds(base, h) {
                out.push(h);
            }
        }
        self.useful.insert(base, useful);
        out
    }

    fn is_useful_somewhere(&mut self, h: u32) -> bool {
        if let Some(&u) = self.useful_somewhere.get(&h) {
            return u;
        }
        let u = self.is_empty(h)
            || self
                .row(h)
                .into_iter()
                .any(|g| self.wanted.anywhere(g) || self.wanted_by_class.anywhere(g));
        self.useful_somewhere.insert(h, u);
        u
    }

    fn finish_heads(&mut self, mut out: Vec<u32>) -> Rc<[u32]> {
        out.sort_unstable();
        out.dedup();
        out.retain(|&h| self.is_useful_somewhere(h));
        out.into()
    }

    /// What a member of `x` pushes onto its `r`-successor by the engine's row of `x`, sorted.
    fn heads(&mut self, x: u32, r: Signed) -> Rc<[u32]> {
        if let Some(h) = self.heads_of.get(&(x, r)) {
            return h.clone();
        }
        let mut out: Vec<u32> = Vec::new();
        for g in self.row(x) {
            self.pushed_by(g, r, &mut out);
        }
        for &(s, h) in &self.unguarded {
            if self.is_sub(flip(r), s) {
                out.push(h);
            }
        }
        let out = self.finish_heads(out);
        self.heads_of.insert((x, r), out.clone());
        out
    }

    /// What a member of `x` says about the source of an `r`-edge to it by the engine's row of
    /// `x`, as far as the engine does not see to it.
    fn returned(&mut self, x: u32, r: Signed) -> Rc<[u32]> {
        if let Some(h) = self.returned_of.get(&(x, r)) {
            return h.clone();
        }
        let mut out: Vec<u32> = Vec::new();
        for g in self.row(x) {
            let of_g = &self.inverse.added;
            let at = of_g.partition_point(|t| t.0 < g);
            for &(_, s, h) in of_g[at..].iter().take_while(|t| t.0 == g) {
                if self.is_sub(r, s) {
                    out.push(h);
                }
            }
        }
        let out = self.finish_heads(out);
        self.returned_of.insert((x, r), out.clone());
        out
    }

    fn pushers(&mut self, r: Signed) -> Rc<FixedBitSet> {
        if let Some(p) = self.pushers.get(&r) {
            return p.clone();
        }
        let says = |list: &Vec<(Signed, u32)>| list.iter().any(|&(s, _)| self.is_sub(flip(r), s));
        let by_guard = self.by_guard.iter().enumerate();
        let p = by_guard.filter(|(_, list)| says(list)).map(|(g, _)| g);
        let p: Rc<FixedBitSet> = Rc::new(p.collect());
        self.pushers.insert(r, p.clone());
        p
    }

    /// The heads of the triggers `∃σ.g ⊑ H` with `r⁻ ⊑ σ`.
    fn pushed_by(&self, g: u32, r: Signed, out: &mut Vec<u32>) {
        self.returned_by(g, flip(r), out);
    }

    /// The heads of the triggers `∃σ.g ⊑ H` with `r ⊑ σ`.
    fn returned_by(&self, g: u32, r: Signed, out: &mut Vec<u32>) {
        for &(s, h) in &self.by_guard[g as usize] {
            if self.is_sub(r, s) {
                out.push(h);
            }
        }
    }

    /// The edges of a class of the engine, without those another one makes superfluous.
    fn edges(&mut self, x: u32) -> Rc<[Edge]> {
        if let Some(e) = self.edges_of.get(&x) {
            return e.clone();
        }
        let mut all: Vec<Edge> = Vec::new();
        for source in self.row(x) {
            for &(role, target) in &self.told[source as usize] {
                all.push(Edge {
                    role,
                    target,
                    source,
                });
            }
        }
        // `x`'s own edges first, then those of classes that are not markers.
        let inverse = self.inverse;
        let markers = &inverse.markers;
        all.sort_by_key(|e| (e.source != x, markers.contains(&e.source)));
        let mut kept: Vec<Edge> = Vec::new();
        let mut marked: HashSet<u32> = HashSet::new();
        for e in all {
            // The class is below the marker because of another edge.
            if marked.contains(&e.source) && markers.contains(&e.source) {
                continue;
            }
            // Another edge reaches a subclass over a sub-role.
            if kept
                .iter()
                .any(|f| self.is_sub(f.role, e.role) && self.below(f.target, e.target))
            {
                continue;
            }
            kept.retain(|f| !(self.is_sub(e.role, f.role) && self.below(e.target, f.target)));
            marked.extend(self.markers_of(e.role, e.target).iter());
            kept.push(e);
        }
        kept.sort_unstable_by_key(|e| (e.role, e.target));
        kept.dedup_by_key(|e| (e.role, e.target));
        let kept: Rc<[Edge]> = kept.into();
        self.edges_of.insert(x, kept.clone());
        kept
    }

    /// The markers an `r`-edge into `t` puts its source under.
    fn markers_of(&mut self, r: Signed, t: u32) -> Rc<[u32]> {
        if let Some(m) = self.markers_of.get(&(r, t)) {
            return m.clone();
        }
        let mut out: Vec<u32> = Vec::new();
        for g in self.row(t) {
            for &(s, h) in &self.by_guard[g as usize] {
                if self.is_sub(r, s) && self.inverse.markers.contains(&h) {
                    out.push(h);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        let out: Rc<[u32]> = out.into();
        self.markers_of.insert((r, t), out.clone());
        out
    }

    /// The context of the class that `c` is the heir of.
    fn heir_of(&self, c: u32) -> Option<&Context> {
        let ctx = &self.contexts[c as usize];
        if ctx.class {
            return None;
        }
        let class = self.class_of[ctx.base as usize]?;
        Some(&self.contexts[class as usize])
    }

    fn holds(&self, c: u32, d: u32) -> bool {
        let ctx = &self.contexts[c as usize];
        self.below(ctx.base, d)
            || ctx.delta.binary_search(&d).is_ok()
            || self
                .heir_of(c)
                .is_some_and(|k| k.delta.binary_search(&d).is_ok())
    }

    /// Whether every `t` is known to be in `d`.
    fn class_holds(&self, t: u32, d: u32) -> bool {
        self.below(t, d)
            || self.class_of[t as usize]
                .is_some_and(|c| self.contexts[c as usize].delta.binary_search(&d).is_ok())
    }

    /// Whether the edges for which `h` holds lead to `role`-successors in `target`: then the
    /// edge of a class above `h` is one that is there already.
    fn is_successor(&self, h: u32, role: Signed, target: u32) -> bool {
        let of_h = self.inverse.exists_of.get(&h).into_iter().flatten();
        of_h.copied()
            .any(|(r, t)| self.is_sub(r, role) && self.below(t, target))
    }

    fn queue(&mut self, c: u32) {
        let ctx = &mut self.contexts[c as usize];
        if !ctx.queued && !ctx.empty {
            ctx.queued = true;
            self.todo.push(c);
        }
    }

    fn new_context(&mut self, base: u32, class: bool) -> Option<u32> {
        if self.contexts.len() >= self.max_contexts {
            self.found.cut = true;
            return None;
        }
        let id = u32::try_from(self.contexts.len()).ok()?;
        self.contexts.push(Context {
            base,
            class,
            ..Context::default()
        });
        Some(id)
    }

    /// The context `(base, pushed)`, or `None` at the bound.
    fn context(&mut self, base: u32, pushed: Vec<u32>) -> Option<u32> {
        let raw = (base, pushed.into_boxed_slice());
        if let Some(&c) = self.by_key.get(&raw) {
            return Some(c);
        }
        let key = (base, self.reduced(&raw.1));
        if let Some(&c) = self.by_key.get(&key) {
            self.by_key.insert(raw, c);
            return Some(c);
        }
        let c = self.new_context(base, false)?;
        let pushed = key.1.clone();
        self.by_key.insert(raw, c);
        self.by_key.insert(key, c);
        if let Some(class) = self.class_of[base as usize] {
            self.contexts[class as usize].heirs.push(c);
            if self.contexts[class as usize].empty {
                self.set_empty(c);
            }
        }
        for &h in &pushed {
            self.add(c, h, true);
        }
        Some(c)
    }

    /// `c ⊑ h`. `by_edge`: some edge of `c`, or of its parent, is the reason.
    fn add(&mut self, c: u32, h: u32, by_edge: bool) {
        let ctx = &self.contexts[c as usize];
        let (base, class) = (ctx.base, ctx.class);
        if ctx.empty || self.holds(c, h) {
            return;
        }
        if self.is_empty(h) {
            self.set_empty(c);
            return;
        }
        if class {
            self.report(base, h);
        }
        for g in self.row(h) {
            if self.below(base, g) {
                continue;
            }
            if !(self.told[g as usize].is_empty()
                || self.contexts[c as usize].sources.contains(&g)
                || self.heir_of(c).is_some_and(|k| k.sources.contains(&g)))
            {
                self.contexts[c as usize].sources.push(g);
                for i in 0..self.told[g as usize].len() {
                    let (role, target) = self.told[g as usize][i];
                    // `c` is below `∃R.C` already.
                    let marker = self.inverse.marker_of.get(&(role, target));
                    if by_edge && self.is_successor(h, role, target)
                        || marker.is_some_and(|&m| self.holds(c, m))
                    {
                        continue;
                    }
                    let ctx = &mut self.contexts[c as usize];
                    ctx.expand = true;
                    ctx.edges.push(Edge {
                        role,
                        target,
                        source: g,
                    });
                    self.queue(c);
                }
            }
            let wanted = if class {
                &self.wanted_by_class
            } else {
                &self.wanted
            };
            if !self.read(g) || !wanted.at(base, g) || self.holds(c, g) {
                continue;
            }
            let ctx = &mut self.contexts[c as usize];
            if let Err(at) = ctx.delta.binary_search(&g) {
                ctx.delta.insert(at, g);
                ctx.log.push(g);
                self.queue(c);
            }
        }
    }

    /// Note `x ⊑ h` for the engine, which does without the classes of [`Compiler::exists`].
    fn report(&mut self, x: u32, h: u32) {
        let internal = |g: u32| self.inverse.internal.contains(&g);
        if !internal(h) {
            if self.reported.insert((x, h)) {
                self.found.subsumers.push((x, h));
            }
            return;
        }
        for g in self.row(h) {
            if !self.inverse.internal.contains(&g)
                && !self.below(x, g)
                && self.reported.insert((x, g))
            {
                self.found.subsumers.push((x, g));
            }
        }
    }

    fn set_empty(&mut self, c: u32) {
        let mut stack = vec![c];
        while let Some(c) = stack.pop() {
            let ctx = &mut self.contexts[c as usize];
            if ctx.empty {
                continue;
            }
            ctx.empty = true;
            ctx.fired = ctx.log.len();
            ctx.expand = false;
            stack.extend(ctx.parents.iter().flat_map(|p| &p.ids));
            stack.extend(&ctx.heirs);
            if ctx.class {
                self.found.empty.push(ctx.base);
            }
        }
    }

    /// Give the parents of `c` what its new member `g` says about them.
    fn give_back(&mut self, c: u32, g: u32) {
        let mut heads: Vec<u32> = Vec::new();
        // The list can grow only by links made in `expand`.
        for i in 0..self.contexts[c as usize].parents.len() {
            heads.clear();
            self.returned_by(g, self.contexts[c as usize].parents[i].role, &mut heads);
            for &h in &heads {
                let to = &mut self.contexts[c as usize].parents[i];
                if to.given.insert(h) {
                    to.gives.push(h);
                    for k in 0..to.ids.len() {
                        let parent = self.contexts[c as usize].parents[i].ids[k];
                        self.add(parent, h, true);
                    }
                }
            }
        }
    }

    /// Fire the rules of what `c` gained.
    fn step(&mut self, c: u32) {
        self.contexts[c as usize].queued = false;
        let engine = self.engine;
        while let Some(&entry) = self.contexts[c as usize]
            .log
            .get(self.contexts[c as usize].fired)
        {
            self.contexts[c as usize].fired += 1;
            let (g, inherited) = (entry & !INHERITED, entry & INHERITED != 0);
            let gi = g as usize;
            let clash = engine.disjoints_by_class[gi]
                .iter()
                .any(|d| self.holds(c, d.index()))
                || engine.conjunctive_unsat_by_body.by_body[gi]
                    .iter()
                    .any(|&u| {
                        let bodies = &engine.rules.conjunctive_unsat[u].bodies;
                        bodies.iter().all(|b| self.holds(c, b.index()))
                    });
            if clash {
                self.set_empty(c);
                return;
            }
            for &t in &engine.conjunctive_by_body.by_body[gi] {
                let t = &engine.rules.conjunctive_triggers[t];
                if t.bodies.iter().all(|b| self.holds(c, b.index())) {
                    self.add(c, t.head.index(), false);
                }
            }
            let (mut up, mut down) = (false, false);
            for &(s, _) in &self.by_guard[gi] {
                up |= self.returns.contains(s as usize);
                down |= self.pushes.contains(s as usize);
            }
            // The parents get it from the class itself too.
            if up && !inherited {
                self.give_back(c, g);
            }
            if down && self.pushing {
                self.contexts[c as usize].expand = true;
            }
            for k in 0..self.contexts[c as usize].heirs.len() {
                let heir = self.contexts[c as usize].heirs[k];
                self.contexts[heir as usize].log.push(g | INHERITED);
                self.queue(heir);
            }
        }
        if std::mem::take(&mut self.contexts[c as usize].expand) {
            for k in 0..self.contexts[c as usize].heirs.len() {
                let heir = self.contexts[c as usize].heirs[k];
                self.contexts[heir as usize].expand = true;
                self.queue(heir);
            }
            self.expand(c);
        }
    }

    /// Link `c` to its successors: to the classes themselves, and if `c` can tell them
    /// anything, to the contexts that stand for its own ones.
    fn expand(&mut self, c: u32) {
        let ctx = &self.contexts[c as usize];
        let (base, class) = (ctx.base, ctx.class);
        let of_base = self.edges(base);
        let mut own = self.contexts[c as usize].edges.clone();
        if class && !self.contexts[c as usize].linked {
            self.contexts[c as usize].linked = true;
            own.extend(of_base.iter());
        }
        for e in &own {
            for &h in self.returned(e.target, e.role).iter() {
                self.add(c, h, true);
            }
            if let Some(child) = self.class_of[e.target as usize] {
                self.link(c, e.role, child);
            }
        }
        if !self.pushing || self.contexts[c as usize].empty {
            return;
        }
        let heir_of = if class {
            None
        } else {
            self.class_of[base as usize]
        };
        let more_edges = |c: u32| !self.contexts[c as usize].edges.is_empty();
        let edges = if more_edges(c) || heir_of.is_some_and(more_edges) {
            let mut edges = of_base.to_vec();
            edges.extend(&self.contexts[c as usize].edges);
            if let Some(k) = heir_of {
                edges.extend(&self.contexts[k as usize].edges);
            }
            edges.sort_unstable_by_key(|e| (e.role, e.target));
            edges.dedup_by_key(|e| (e.role, e.target));
            edges.into()
        } else {
            of_base
        };
        for same in edges.chunk_by(|a, b| a.role == b.role) {
            let role = same[0].role;
            let at = self.find_pushes(c, role);
            let of_class = heir_of.map(|k| (k, self.find_pushes(k, role)));
            let list = |(c, at): (u32, usize)| &self.contexts[c as usize].pushes[at].heads;
            let (ours, theirs) = (list((c, at)), of_class.map(list));
            let sizes = (ours.len(), theirs.map_or(0, Vec::len), same.len());
            if self.contexts[c as usize].pushes[at].done == Some(sizes) {
                continue;
            }
            let mut more: Vec<u32> = ours
                .iter()
                .chain(theirs.into_iter().flatten())
                .copied()
                .collect();
            self.contexts[c as usize].pushes[at].done = Some(sizes);
            more.extend(self.heads(base, role).iter());
            more.sort_unstable();
            more.dedup();
            for e in same {
                let pushed = self.useful_at(e.target, &more);
                if pushed.is_empty() {
                    continue;
                }
                if let Some(child) = self.context(e.target, pushed) {
                    self.link(c, role, child);
                }
                if self.contexts[c as usize].empty {
                    return;
                }
            }
        }
    }

    /// Bring the entry of `c` for `role` up to date. Returns its place.
    fn find_pushes(&mut self, c: u32, role: Signed) -> usize {
        let ctx = &mut self.contexts[c as usize];
        let at = if let Some(at) = ctx.pushes.iter().position(|p| p.role == role) {
            at
        } else {
            ctx.pushes.push(Pushes {
                role,
                ..Pushes::default()
            });
            ctx.pushes.len() - 1
        };
        let from = ctx.pushes[at].seen;
        if from == ctx.log.len() {
            return at;
        }
        ctx.pushes[at].seen = ctx.log.len();
        let pushers = self.pushers(role);
        let mut more = Vec::new();
        // What is inherited is in the list of the class.
        for &g in &self.contexts[c as usize].log[from..] {
            if g & INHERITED == 0 && pushers.contains(g as usize) {
                self.pushed_by(g, role, &mut more);
            }
        }
        if !more.is_empty() {
            let more = self.finish_heads(more);
            let heads = &mut self.contexts[c as usize].pushes[at].heads;
            heads.extend(more.iter());
            heads.sort_unstable();
            heads.dedup();
        }
        at
    }

    /// Without the classes that others in the list are below. Only makes keys agree more often.
    fn reduced(&self, pushed: &[u32]) -> Box<[u32]> {
        if pushed.len() > 64 {
            return pushed.into();
        }
        let implied = |h: u32| {
            pushed
                .iter()
                .any(|&g| g != h && self.below(g, h) && (g < h || !self.below(h, g)))
        };
        pushed.iter().copied().filter(|&h| !implied(h)).collect()
    }

    fn link(&mut self, c: u32, r: Signed, child: u32) {
        if self.contexts[c as usize].children.contains(&(r, child)) {
            return;
        }
        self.contexts[c as usize].children.push((r, child));
        if self.contexts[child as usize].empty {
            self.set_empty(c);
            return;
        }
        let ctx = &self.contexts[child as usize];
        let at = if let Some(at) = ctx.parents.iter().position(|p| p.role == r) {
            at
        } else {
            let mut gives = Vec::new();
            for &g in &ctx.delta {
                self.returned_by(g, r, &mut gives);
            }
            gives.sort_unstable();
            gives.dedup();
            let ctx = &mut self.contexts[child as usize];
            ctx.parents.push(Parents {
                role: r,
                ids: Vec::new(),
                given: gives.iter().copied().collect(),
                gives,
            });
            ctx.parents.len() - 1
        };
        self.contexts[child as usize].parents[at].ids.push(c);
        for k in 0..self.contexts[child as usize].parents[at].gives.len() {
            let h = self.contexts[child as usize].parents[at].gives[k];
            self.add(c, h, true);
        }
    }

    /// Work off the queue. False if the deadline passed.
    fn drain(&mut self, deadline: Option<Instant>) -> bool {
        let mut ticks = 0u32;
        while let Some(c) = self.todo.pop() {
            self.step(c);
            ticks += 1;
            if ticks.is_multiple_of(256) && deadline.is_some_and(|d| Instant::now() >= d) {
                return false;
            }
        }
        true
    }

    fn run(&mut self, deadline: Option<Instant>) -> bool {
        for x in 0..u32::try_from(self.engine.num_total_classes).expect("fits") {
            if !self.is_empty(x)
                && !self.edges(x).is_empty()
                && let Some(c) = self.new_context(x, true)
            {
                self.class_of[x as usize] = Some(c);
                self.contexts[c as usize].expand = true;
                self.queue(c);
            }
        }
        if !self.drain(deadline) {
            return false;
        }
        self.pushing = true;
        for c in 0..u32::try_from(self.contexts.len()).expect("fits") {
            if !self.contexts[c as usize].empty {
                self.contexts[c as usize].expand = true;
                self.queue(c);
                if !self.drain(deadline) || deadline.is_some_and(|d| Instant::now() >= d) {
                    return false;
                }
            }
        }
        true
    }
}

/// Build the contexts over the engine's finished closure and collect what they add to it.
pub(crate) fn round(
    engine: &WorklistEngine,
    inverse: &Inverse,
    max_contexts: usize,
    deadline: Option<Instant>,
) -> Found {
    let mut r = Round::new(engine, inverse, max_contexts);
    r.found.late = r.find_wanted(deadline).is_none() || !r.run(deadline);
    r.found.contexts = r.contexts.len();
    r.found.cut |= inverse.cut;
    r.found.subsumers.sort_unstable();
    r.found
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::{
        Subsumers, build_role_super, collect_el_rules_with, freeze_role_super,
        tests::parse_internal,
    };
    use owl_dl_core::vocab::Vocabulary;

    /// Classes `A B C D E F K T U V`, roles `r s q t u`.
    fn ontology(body: &str) -> InternalOntology {
        let mut src = String::from("Prefix(:=<http://rustdl.test/>)\n");
        src.push_str("Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n");
        src.push_str("Ontology(<http://rustdl.test/inverse>\n");
        for c in "ABCDEFKTUV".chars() {
            writeln!(src, "Declaration(Class(:{c}))").expect("a string");
        }
        for r in "rsqtu".chars() {
            writeln!(src, "Declaration(ObjectProperty(:{r}))").expect("a string");
        }
        parse_internal(&format!("{src}{body}\n)\n"))
    }

    fn engine(input: &InternalOntology) -> WorklistEngine {
        let n = input.vocabulary.num_classes();
        let role_super_map = build_role_super(input);
        let (rules, tseitin, total) = collect_el_rules_with(input, &role_super_map, true);
        let role_super = freeze_role_super(&role_super_map);
        let mut e = WorklistEngine::new(n, total, rules, tseitin, role_super, false, None);
        e.seed(input);
        e
    }

    struct Closure(Vocabulary, Subsumers);

    impl Closure {
        fn of(body: &str) -> Self {
            let source = ontology(body);
            let input = rewrite(&source).unwrap_or(source);
            let mut e = engine(&input);
            e.run();
            assert!(!e.run_inverse(None));
            assert!(!e.subsumers.inverse_cut());
            Self(input.vocabulary, e.subsumers)
        }

        fn id(&self, c: &str) -> ClassId {
            self.0
                .class_id(&format!("http://rustdl.test/{c}"))
                .expect("declared")
        }

        fn has(&self, sub: &str, sup: &str) -> bool {
            self.1.contains(self.id(sub), self.id(sup))
        }

        fn empty(&self, c: &str) -> bool {
            self.1.is_unsatisfiable(self.id(c))
        }
    }

    const INV: &str = "InverseObjectProperties(:r :s)\n";

    /// `A` tells its `r`-successor `D`, which makes it `E`, which tells `A` `F`.
    const ROUND_TRIP: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
         SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
         SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
         SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n";

    #[test]
    fn a_push_does_not_reach_another_parents_successor() {
        let c = Closure::of(&format!(
            "{INV}{ROUND_TRIP}SubClassOf(:B ObjectSomeValuesFrom(:r :T))"
        ));
        assert!(!c.has("B", "F"), "B's successor is not A's");
        for wrong in ["D", "E", "F"] {
            assert!(!c.has("T", wrong), "a T with no A-parent");
        }
        assert!(c.has("A", "F"));
    }

    #[test]
    fn pushes_of_two_parents_are_not_joined() {
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :B) :E)\n\
             SubClassOf(:C :A) SubClassOf(:C :B)\n\
             SubClassOf(ObjectIntersectionOf(:D :E) :U)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :U) :F)"
        ));
        assert!(!c.has("A", "F") && !c.has("B", "F"));
        assert!(c.has("C", "F"), "C pushes both onto one successor");
        for clash in [
            "DisjointClasses(:D :E)",
            "SubClassOf(ObjectIntersectionOf(:D :E :T) owl:Nothing)",
        ] {
            let c = Closure::of(&format!(
                "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :B) :E)\n\
                 SubClassOf(:C :A) SubClassOf(:C :B)\n{clash}"
            ));
            assert!(!c.empty("A") && !c.empty("B") && !c.empty("T"), "{clash}");
            assert!(c.empty("C"), "{clash}");
        }
    }

    #[test]
    fn a_push_stays_on_its_edge() {
        // The q-successor is no s-parent's business.
        let c = Closure::of(&format!(
            "{INV}{ROUND_TRIP}SubClassOf(:B :A) SubClassOf(:B ObjectSomeValuesFrom(:q :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:q :E) :K)"
        ));
        assert!(!c.has("B", "K"));
        assert!(c.has("B", "F"));
        // Two r-successors do not exchange what they are.
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T ObjectIntersectionOf(:U :D)) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)"
        ));
        assert!(!c.has("A", "F"));
    }

    #[test]
    fn roles_are_followed_in_the_right_direction() {
        // q ⊑ r: an r-edge is no q-edge, for the push and for the way back.
        let wrong_push = "InverseObjectProperties(:q :t) SubObjectPropertyOf(:q :r)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:t :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)";
        assert!(!Closure::of(wrong_push).has("A", "F"));
        let wrong_return = format!(
            "{INV}SubObjectPropertyOf(:q :r)\n{}",
            ROUND_TRIP.replace("(:r :E)", "(:q :E)")
        );
        assert!(!Closure::of(&wrong_return).has("A", "F"));
        // A forward trigger is not a push.
        let c = Closure::of(&ROUND_TRIP.replace(":s", ":r").replace("(:r :A)", "(:r :T)"));
        assert!(c.has("A", "D") && !c.has("A", "F"));
        // The sub-role's edge is also an r-edge, both ways.
        let right = format!(
            "{INV}SubObjectPropertyOf(:q :r)\n{}",
            ROUND_TRIP.replace("(:r :T)", "(:q :T)")
        );
        assert!(Closure::of(&right).has("A", "F"));
        let inverse_sub = format!("SubObjectPropertyOf(ObjectInverseOf(:r) :s)\n{ROUND_TRIP}");
        assert!(Closure::of(&inverse_sub).has("A", "F"));
        let symmetric = format!(
            "SymmetricObjectProperty(:r)\n{}",
            ROUND_TRIP.replace(":s", ":r")
        );
        assert!(Closure::of(&symmetric).has("A", "F"));
        assert!(!Closure::of(&ROUND_TRIP.replace(":s", ":r")).has("A", "F"));
    }

    #[test]
    fn an_empty_successor_empties_its_parent_only() {
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:C ObjectSomeValuesFrom(:q :A))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D) DisjointClasses(:T :D)"
        ));
        assert!(!c.empty("T") && !c.empty("B") && !c.empty("D"));
        assert!(c.empty("A") && c.empty("C"));
        // By a conjunction, and by a class that is empty itself.
        for clash in [
            "SubClassOf(ObjectIntersectionOf(ObjectIntersectionOf(:T :D) :U) owl:Nothing)\n\
             SubClassOf(:T :U)",
            "SubClassOf(ObjectIntersectionOf(:T :D) :E) SubClassOf(:E owl:Nothing)",
        ] {
            let c = Closure::of(&format!(
                "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n{clash}"
            ));
            assert!(c.empty("A") && !c.empty("T"), "{clash}");
        }
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(ObjectIntersectionOf(:T :D) :U) owl:Nothing)"
        ));
        assert!(!c.empty("A"), "nothing says the successor is a U");
    }

    #[test]
    fn contexts_nest() {
        // A's successor pushes on to its own, and the answer comes back over both.
        let nested = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :D) :E)\n\
             SubClassOf(ObjectIntersectionOf(:U :E) :K)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :K) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :F)";
        let c = Closure::of(&format!("{INV}{nested}"));
        assert!(c.has("A", "F"));
        assert!(!c.has("T", "C") && !c.has("B", "C") && !c.has("T", "F"));
        // An edge that only the pushed class has.
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(:D ObjectSomeValuesFrom(:q :U))\n\
             SubClassOf(:T ObjectAllValuesFrom(:q :K))\n\
             SubClassOf(ObjectIntersectionOf(:U :K) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :E) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :F)"
        ));
        assert!(c.has("A", "F"));
        assert!(!c.has("T", "C") && !c.has("D", "C"));
        // The same with nothing named between: `D` itself has no use for `E` at `U`.
        let c = Closure::of(&format!(
            "{INV}InverseObjectProperties(:q :p) SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(:D ObjectSomeValuesFrom(:q :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :T) :K)\n\
             SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:q ObjectIntersectionOf(:U :K))) :F)"
        ));
        assert!(c.has("A", "F") && !c.has("U", "K"));
    }

    #[test]
    fn a_parent_that_learns_more_pushes_more() {
        let c = Closure::of(&format!(
            "{INV}{ROUND_TRIP}SubClassOf(ObjectSomeValuesFrom(:s :F) :B)\n\
             SubClassOf(ObjectIntersectionOf(:E :B) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :K)"
        ));
        assert!(c.has("A", "K"));
    }

    #[test]
    fn universals_reach_the_successor() {
        let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:A ObjectAllValuesFrom(:r :D))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n";
        let c = Closure::of(body);
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("T", "D"));
        // ∀q says nothing about an r-successor, ∀ of the super-role does.
        assert!(!Closure::of(&body.replace("AllValuesFrom(:r", "AllValuesFrom(:q")).has("A", "F"));
        assert!(
            Closure::of(&format!(
                "SubObjectPropertyOf(:r :q)\n{}",
                body.replace("AllValuesFrom(:r", "AllValuesFrom(:q")
            ))
            .has("A", "F")
        );
        // A filler that is no class.
        let deep = body.replace(
            "ObjectAllValuesFrom(:r :D)",
            "ObjectAllValuesFrom(:r ObjectIntersectionOf(:D ObjectSomeValuesFrom(:q :U)))",
        );
        let c = Closure::of(&deep);
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("T", "D"));
        // A universal of the child about its parent.
        let c = Closure::of(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:T ObjectAllValuesFrom(ObjectInverseOf(:r) ObjectIntersectionOf(:D :E)))",
        );
        assert!(c.has("A", "D") && !c.has("T", "D"));
    }

    #[test]
    fn inverses_without_a_name() {
        let c = Closure::of(
            &ROUND_TRIP
                .replace(":s", "ObjectInverseOf(:r)")
                .replace("(:r :T)", "(:r ObjectIntersectionOf(:T :K))"),
        );
        assert!(c.has("A", "F") && !c.has("T", "D"));
        // An edge on one.
        let c = Closure::of(
            "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:q :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:q) :E) :F)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :E) :K)",
        );
        assert!(c.has("A", "F") && !c.has("A", "K") && !c.has("T", "D"));
    }

    /// `A ⊑ ∃r.(T ⊓ ∃r.U)`: what `U` gets from `A`, and `A` from `U`, needs the chain.
    #[test]
    fn transitive_roles_carry_through_the_middle() {
        let body = format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(:U :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n"
        );
        assert!(!Closure::of(&body).has("A", "F"));
        for transitive in [":r", ":s"] {
            let c = Closure::of(&format!("TransitiveObjectProperty({transitive})\n{body}"));
            assert!(c.has("A", "F"), "{transitive}");
            assert!(!c.has("T", "F") && !c.has("U", "D"), "{transitive}");
        }
        // The sibling: `A` is part of `B`, so `A`'s part is.
        let sibling = format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:s :T))\n\
             DisjointClasses(:T ObjectSomeValuesFrom(:r :B))\n"
        );
        assert!(!Closure::of(&sibling).empty("A"));
        let c = Closure::of(&format!("TransitiveObjectProperty(:r)\n{sibling}"));
        assert!(c.empty("A") && !c.empty("T"));
    }

    /// `A –t→ X –q→ Y –t→ T`, where only the T at the end of that path is in `K`.
    #[test]
    fn a_path_of_the_contexts_only() {
        let path = "SubClassOf(:A ObjectSomeValuesFrom(:t :X))\n\
             SubClassOf(:X ObjectSomeValuesFrom(:q :Y)) SubClassOf(:Y ObjectSomeValuesFrom(:t :T))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:q :X))\n\
             InverseObjectProperties(:t :u) InverseObjectProperties(:q :p)\n\
             SubClassOf(ObjectSomeValuesFrom(:u :A) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:p ObjectIntersectionOf(:X :C)) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:u ObjectIntersectionOf(:Y :D)) :E)\n\
             SubClassOf(ObjectIntersectionOf(:T :E) :K)\n";
        let chain = "SubObjectPropertyOf(ObjectPropertyChain(:t :q) :t)\n";
        let reader = "SubClassOf(ObjectSomeValuesFrom(:t :K) :F)\n";
        assert!(!Closure::of(&format!("{path}{chain}{reader}")).has("A", "F"));
        let transitive = "TransitiveObjectProperty(:t)\n";
        let c = Closure::of(&format!("{path}{chain}{transitive}{reader}"));
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("X", "F"));
        // The same path, read over a role above.
        let above = "SubObjectPropertyOf(:t :r) SubClassOf(ObjectSomeValuesFrom(:r :K) :F)\n";
        assert!(!Closure::of(&format!("{path}{chain}{above}")).has("A", "F"));
        let c = Closure::of(&format!("{path}{chain}{transitive}{above}"));
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("X", "F"));
    }

    #[test]
    fn the_inverse_of_a_chain_is_read_backwards() {
        let c = Closure::of(&format!(
            "{INV}SubObjectPropertyOf(ObjectPropertyChain(:q :t) :r)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:q :B)) SubClassOf(:B ObjectSomeValuesFrom(:t :T))\n\
             SubClassOf(:C ObjectSomeValuesFrom(:t :U)) SubClassOf(:U ObjectSomeValuesFrom(:q :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s owl:Thing) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:t :E)) :F)\n\
             SubClassOf(ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:q :E)) :F)"
        ));
        assert!(c.has("A", "F") && !c.has("C", "F") && !c.has("T", "D"));
    }

    /// Chains ending in, starting with, and without the role above them, of two and three
    /// roles, all needed at the middle of the path `A –r→ T`, where they are not told edges.
    #[test]
    fn chains_through_an_inverse() {
        // t: from T back to A, then on.
        let onward = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:q :U))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:U ObjectSomeValuesFrom(:u :V))\n\
             SubClassOf(ObjectIntersectionOf(:T ObjectSomeValuesFrom(:t :K)) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n";
        let cases = [
            ("ObjectPropertyChain(:s :q) :t", "SubClassOf(:U :K)", true),
            ("ObjectPropertyChain(:q :s) :t", "SubClassOf(:U :K)", false),
            ("ObjectPropertyChain(:r :q) :t", "SubClassOf(:U :K)", false),
            ("ObjectPropertyChain(:s :q) :t", "SubClassOf(:V :K)", false),
            (
                "ObjectPropertyChain(:s :q :u) :t",
                "SubClassOf(:V :K)",
                true,
            ),
            (
                "ObjectPropertyChain(:s :u :q) :t",
                "SubClassOf(:V :K)",
                false,
            ),
            (
                "ObjectPropertyChain(ObjectInverseOf(:r) :q) :t",
                "SubClassOf(:U :K)",
                true,
            ),
            // Right-recursive: q ⊑ t, s∘t ⊑ t.
            (
                "ObjectPropertyChain(:s :t) :t) SubObjectPropertyOf(:q :t",
                "SubClassOf(:U :K)",
                true,
            ),
            // Left-recursive: s∘q ⊑ t, t∘u ⊑ t.
            (
                "ObjectPropertyChain(:s :q) :t) \
                 SubObjectPropertyOf(ObjectPropertyChain(:t :u) :t",
                "SubClassOf(:V :K)",
                true,
            ),
            (
                "ObjectPropertyChain(:s :q) :t) \
                 SubObjectPropertyOf(ObjectPropertyChain(:u :t) :t",
                "SubClassOf(:V :K)",
                false,
            ),
        ];
        for (chain, end, holds) in cases {
            let c = Closure::of(&format!("{INV}SubObjectPropertyOf({chain})\n{onward}{end}"));
            assert_eq!(c.has("A", "F"), holds, "{chain}");
            assert!(!c.has("B", "F") && !c.has("T", "E"), "{chain}");
        }
    }

    /// A left-recursive step between two uses of a transitive role.
    #[test]
    fn a_transitive_role_with_a_left_recursive_chain() {
        let body = format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:q \
               ObjectSomeValuesFrom(:t ObjectIntersectionOf(:T ObjectSomeValuesFrom(:r :U))))))\n\
             SubObjectPropertyOf(ObjectPropertyChain(:t :q) :t)\n\
             SubClassOf(ObjectSomeValuesFrom(:t :K) :F)\n\
             SubClassOf(:T :K)\n"
        );
        assert!(!Closure::of(&body).has("A", "F"));
        let c = Closure::of(&format!("TransitiveObjectProperty(:t)\n{body}"));
        assert!(c.has("A", "F"));
    }

    #[test]
    fn domains_and_ranges_through_an_inverse() {
        let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:q :T))\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :E) :F)\n";
        let c = Closure::of(&format!("{INV}{body}ObjectPropertyDomain(:s :D)"));
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("T", "D"));
        let c = Closure::of(&format!("{INV}{body}ObjectPropertyRange(:s :D)"));
        assert!(c.has("A", "D") && !c.has("A", "F") && !c.has("B", "D"));
        // A role that can have no edge.
        let c = Closure::of(&format!("{INV}{body}ObjectPropertyDomain(:s owl:Nothing)"));
        assert!(c.empty("A") && !c.empty("B") && !c.empty("T"));
        // The range of a role that a chain gives.
        let c = Closure::of(
            "SubObjectPropertyOf(ObjectPropertyChain(ObjectInverseOf(:r) :q) :t)\n\
             ObjectPropertyDomain(:t :D)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:q :U))\n\
             SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:r :D) :F)",
        );
        assert!(c.has("A", "F") && !c.has("B", "F") && !c.has("T", "D"));
    }

    #[test]
    fn an_edge_told_through_an_inverse() {
        // The successor of A gets the edge itself, also where a rule reads `∃q.U`.
        let body = "InverseObjectProperties(:q :p)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) ObjectSomeValuesFrom(:q :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :T) :D)\n\
             SubClassOf(ObjectIntersectionOf(:U :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :E) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :C) :F)\n";
        for reader in ["", "SubClassOf(ObjectSomeValuesFrom(:q :U) :K)"] {
            let c = Closure::of(&format!("{INV}{body}{reader}"));
            assert!(c.has("A", "F"), "{reader}");
            assert!(!c.has("B", "F") && !c.has("T", "C") && !c.has("U", "D"));
        }
    }

    /// The successor is in `D` by an `s`-edge back to `A`; the `q`-edge of `D` is another one.
    #[test]
    fn an_edge_of_a_class_reached_over_a_path() {
        let c = Closure::of(&format!(
            "{INV}TransitiveObjectProperty(:r) InverseObjectProperties(:q :p)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:T ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D) SubClassOf(:D ObjectSomeValuesFrom(:q :B))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :U) :C)\n\
             SubClassOf(ObjectSomeValuesFrom(:q ObjectIntersectionOf(:B :C)) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)"
        ));
        assert!(c.has("A", "F") && !c.has("T", "F") && !c.has("D", "E"));
    }

    #[test]
    fn the_edge_that_says_more_is_kept() {
        for edges in [
            "SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A ObjectSomeValuesFrom(:r :U))",
            "SubClassOf(:A ObjectSomeValuesFrom(:r :U)) SubClassOf(:A ObjectSomeValuesFrom(:r :T))",
        ] {
            let c = Closure::of(&format!(
                "{INV}{edges} SubClassOf(:U :T)\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
                 SubClassOf(ObjectIntersectionOf(:U :D) :E)\n\
                 SubClassOf(ObjectSomeValuesFrom(:r :E) :F)"
            ));
            assert!(c.has("A", "F") && !c.has("U", "E"));
        }
        // The same class over a role and its super-role.
        let c = Closure::of(&format!(
            "{INV}InverseObjectProperties(:q :p) SubObjectPropertyOf(:q :r)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A ObjectSomeValuesFrom(:q :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :A) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :D) :F)"
        ));
        assert!(c.has("A", "F") && !c.has("T", "D"));
    }

    #[test]
    fn a_class_and_its_contexts_learn_from_each_other() {
        // T learns G from its own successor, and only (T, D) is also in D.
        let input = ontology(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :T) :K)\n\
             SubClassOf(ObjectIntersectionOf(:U :K) :V)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :V) :G)\n\
             SubClassOf(ObjectIntersectionOf(:D :G) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :D) :H) SubClassOf(ObjectSomeValuesFrom(:s :G) :I)\n\
             SubClassOf(ObjectIntersectionOf(:U :H :I) :J)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :J) :L) SubClassOf(ObjectSomeValuesFrom(:r :L) :M)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:q :B)) InverseObjectProperties(:q :p)\n\
             SubClassOf(ObjectSomeValuesFrom(:p :A) :N)\n\
             SubClassOf(ObjectIntersectionOf(:B :N) :O) SubClassOf(ObjectSomeValuesFrom(:q :O) :P)\n\
             SubClassOf(ObjectIntersectionOf(:F :P) :Q)\n\
             SubClassOf(ObjectSomeValuesFrom(:p :Q) :R)\n\
             SubClassOf(ObjectIntersectionOf(:B :R) :S) SubClassOf(ObjectSomeValuesFrom(:q :S) :W)\n\
             SubClassOf(:Z :A) SubClassOf(:Z :X)\n\
             SubClassOf(ObjectIntersectionOf(:X ObjectSomeValuesFrom(:r ObjectIntersectionOf(:T :E)) \
               ObjectSomeValuesFrom(:q ObjectIntersectionOf(:B :O))) owl:Nothing)"
        ));
        let mut e = engine(&input);
        e.run();
        let inverse = e.rules.inverse.clone().expect("has an inverse");
        let found = round(&e, &inverse, 100, None);
        let id = |c: &str| {
            let c = input
                .vocabulary
                .class_id(&format!("http://rustdl.test/{c}"));
            c.expect("declared").index()
        };
        let has = |a, b| found.subsumers.contains(&(id(a), id(b)));
        for (sub, sup) in [("T", "G"), ("A", "F"), ("A", "M"), ("A", "W")] {
            assert!(has(sub, sup), "{sub} {sup} in one round");
        }
        assert!(!has("T", "E") && !has("T", "D") && !has("T", "L"));
        assert_eq!(found.empty, [id("Z")]);
    }

    /// As above, with either of the two learned late, over a longer way.
    #[test]
    fn a_context_and_its_class_in_either_order() {
        let way = |from: &str, end: &str, n: usize| {
            let mut out = String::new();
            for i in 0..n {
                let at = |i| {
                    if i == 0 {
                        from.into()
                    } else {
                        format!("{end}{i}")
                    }
                };
                let (x, y) = (at(i), at(i + 1));
                writeln!(
                    out,
                    "SubClassOf(:{x} ObjectSomeValuesFrom(:q :{y}))\n\
                     SubClassOf(ObjectSomeValuesFrom(:p :{x}) :{end}k{i})"
                )
                .expect("a string");
                let last =
                    format!("SubClassOf(ObjectIntersectionOf(:{y} :{end}k{i}) :{end}b{i})\n");
                let back = format!(
                    "SubClassOf(ObjectIntersectionOf(:{y} :{end}k{i} :{end}c{i}) :{end}b{i})\n\
                     SubClassOf(ObjectSomeValuesFrom(:q :{end}b{}) :{end}c{i})\n",
                    i + 1
                );
                out.push_str(if i + 1 == n { &last } else { &back });
            }
            format!("{out}SubClassOf(ObjectSomeValuesFrom(:q :{end}b0) :{end})\n")
        };
        for (g, d) in [(1, 6), (6, 1), (3, 3)] {
            let input = ontology(&format!(
                "{INV}InverseObjectProperties(:q :p) {}{}\n\
                 SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(ObjectSomeValuesFrom(:s ObjectIntersectionOf(:A :H)) :D)\n\
                 SubClassOf(ObjectIntersectionOf(:D :G) :E)\n\
                 SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
                 SubClassOf(:T ObjectSomeValuesFrom(:r :U))\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :D) :I) SubClassOf(ObjectSomeValuesFrom(:s :G) :J)\n\
                 SubClassOf(ObjectIntersectionOf(:U :I :J) :K)\n\
                 SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :K)) :L)",
                way("T", "G", g),
                way("A", "H", d)
            ));
            let mut e = engine(&input);
            e.run();
            let inverse = e.rules.inverse.clone().expect("has an inverse");
            let found = round(&e, &inverse, 1000, None);
            let id = |c: &str| {
                let c = input
                    .vocabulary
                    .class_id(&format!("http://rustdl.test/{c}"));
                c.expect("declared").index()
            };
            assert!(found.subsumers.contains(&(id("A"), id("F"))), "{g} {d}");
            assert!(found.subsumers.contains(&(id("A"), id("L"))), "{g} {d}");
            assert!(!found.subsumers.contains(&(id("T"), id("E"))), "{g} {d}");
        }
    }

    #[test]
    fn what_the_engine_adds_starts_another_round() {
        // Merging the successors of a functional role is the engine's.
        let c = Closure::of(&format!(
            "{INV}{ROUND_TRIP}FunctionalObjectProperty(:q)\n\
             SubClassOf(:F ObjectSomeValuesFrom(:q :B)) SubClassOf(:A ObjectSomeValuesFrom(:q :C))\n\
             SubClassOf(ObjectIntersectionOf(:B :C) :G)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :G) :K)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :K) :U)\n\
             SubClassOf(ObjectIntersectionOf(:T :U) :V)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :V) :W)"
        ));
        assert!(c.has("A", "K") && c.has("A", "W"));
        assert!(!c.has("F", "K") && !c.has("T", "U"));
    }

    #[test]
    fn reflexivity_and_self_are_for_their_role_only() {
        let body = "SubClassOf(ObjectSomeValuesFrom(:r :A) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :B) :E)\n";
        let c = Closure::of(&format!("{INV}{body}ReflexiveObjectProperty(:q)"));
        assert!(!c.has("A", "D") && !c.has("B", "E"));
        let c = Closure::of(&format!(
            "{INV}{body}SubClassOf(:A ObjectHasSelf(:q)) SubClassOf(:B ObjectHasSelf(:q))"
        ));
        assert!(!c.has("A", "D") && !c.has("B", "E"));
    }

    #[test]
    fn reflexive_roles_and_self() {
        let body = "SubClassOf(ObjectSomeValuesFrom(:r :A) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :B) :E)\n";
        let c = Closure::of(&format!("{INV}{body}"));
        assert!(!c.has("A", "D") && !c.has("B", "E"));
        let c = Closure::of(&format!("{INV}{body}ReflexiveObjectProperty(:r)"));
        assert!(c.has("A", "D") && c.has("B", "E") && !c.has("A", "E"));
        let c = Closure::of(&format!(
            "{INV}{body}SubClassOf(:C ObjectHasSelf(:r)) SubClassOf(:U :C) SubClassOf(:U :A)\n\
             SubClassOf(:V :C) SubClassOf(:V :B)"
        ));
        assert!(c.has("U", "D") && c.has("V", "E"));
        assert!(!c.has("A", "D") && !c.has("C", "D") && !c.has("V", "D"));
    }

    #[test]
    fn disjointness_of_expressions() {
        let body = "DisjointClasses(ObjectSomeValuesFrom(:r :T) ObjectSomeValuesFrom(:r :U) :K)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(:C :A) SubClassOf(:C :B) SubClassOf(:D :A) SubClassOf(:D :K)";
        let c = Closure::of(body);
        assert!(!c.empty("A") && !c.empty("B") && !c.empty("K"));
        assert!(c.empty("C") && c.empty("D"));
    }

    #[test]
    fn bounds_stop_with_a_signal_and_keep_what_is_found() {
        let input = ontology(&format!(
            "{INV}{ROUND_TRIP}SubClassOf(:B ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :B) :C)\n\
             SubClassOf(ObjectIntersectionOf(:U :C) :V)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :V) :K)"
        ));
        let mut e = engine(&input);
        e.run();
        let inverse = e.rules.inverse.clone().expect("has an inverse");
        let all = round(&e, &inverse, 100, None);
        assert!(!all.cut && !all.late);
        let mut sizes = Vec::new();
        for max in 0..all.contexts {
            let some = round(&e, &inverse, max, None);
            assert!(some.cut);
            assert!(some.subsumers.iter().all(|s| all.subsumers.contains(s)));
            sizes.push(some.subsumers.len());
        }
        assert!(sizes.iter().any(|&n| 0 < n && n < all.subsumers.len()));
        assert!(e.run_inverse(Some(Instant::now())), "the deadline is over");
        assert!(e.subsumers.inverse_cut());
        // Irregular chains nest without end.
        let input = ontology(&format!(
            "{INV}SubObjectPropertyOf(ObjectPropertyChain(:q :r :q) :r)\n{ROUND_TRIP}"
        ));
        let mut e = engine(&input);
        e.run();
        e.run_inverse(None);
        assert!(e.subsumers.inverse_cut());
    }

    #[test]
    fn nothing_to_do_without_inverses() {
        let input = ontology("SubClassOf(:A ObjectSomeValuesFrom(:r :T))");
        assert!(rewrite(&input).is_none());
        assert!(engine(&input).rules.inverse.is_none());
    }
}
