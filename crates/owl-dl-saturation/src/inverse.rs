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

pub(crate) mod unions;
mod wanted;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use fixedbitset::FixedBitSet;
use hashbrown::{HashMap, HashSet};
use owl_dl_core::ir::{ConceptExpr, ConceptId, ConceptPool, Role};
use owl_dl_core::ontology::{Axiom, InternalOntology, SubRolePath};
use owl_dl_core::{ClassId, RoleId};

use unions::{Cases, Union, Unions};
use wanted::Wanted;

use crate::{
    AtomicSubsumption, ConjunctiveTrigger, ContextLimits, ElRules, ExistentialTrigger,
    InverseDeadline, TseitinAllocator, WorklistEngine, build_signed_role_hierarchy,
    has_polarity_axioms, self_or_conjuncts, self_restriction_roles_on_right,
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
/// - `C ⊑ ∀R.D`, `C` or `D` not atomic, also as `∃R⁻.C ⊑ D`;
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
    // `None`: no universal among the conjuncts. Else whether one has a filler that is not atomic.
    let universal = |c: ConceptId| {
        let ops = self_or_conjuncts(c, pool).into_iter();
        ops.filter_map(|op| match pool.get(op) {
            ConceptExpr::All(_, d) => Some(!atomic(*d)),
            _ => None,
        })
        .reduce(|a, b| a || b)
    };
    let rewritten = |ax: &Axiom| match ax {
        Axiom::DisjointClasses(members) => !members.iter().all(|&c| atomic(c)),
        Axiom::SubClassOf { sub, sup } => universal(*sup).is_some_and(|c| c || !atomic(*sub)),
        Axiom::EquivalentClasses(members) => {
            let complex = members.iter().filter(|&&c| !atomic(c)).count();
            members
                .iter()
                .any(|&c| universal(c).is_some_and(|c| c || complex > 1))
        }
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
    // `compile` tells of it.
    let pairs = !too_many_pairs(&axioms, &out.concepts);
    for ax in &axioms {
        match ax {
            Axiom::DisjointClasses(members) if pairs => {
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
            Axiom::EquivalentClasses(members) if pairs => {
                let universal = |c: ConceptId| {
                    let mut ops = self_or_conjuncts(c, &out.concepts).into_iter();
                    ops.any(|op| matches!(out.concepts.get(op), ConceptExpr::All(..)))
                };
                let sups: Vec<ConceptId> =
                    members.iter().copied().filter(|&c| universal(c)).collect();
                for &b in &sups {
                    for &a in members.iter().filter(|&&a| a != b) {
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

    /// `sub ⊑ ∀R.D` for each such conjunct of `sup`, unless `sub` and `D` are atomic: the
    /// lowering has a key for that.
    fn universals(
        &mut self,
        sub: ConceptId,
        sup: ConceptId,
        pool: &mut ConceptPool,
        out: &mut Vec<Axiom>,
    ) {
        let atomic =
            |c: ConceptId, pool: &ConceptPool| matches!(pool.get(c), ConceptExpr::Atomic(_));
        for op in self_or_conjuncts(sup, pool) {
            if let ConceptExpr::All(r, d) = *pool.get(op)
                && !(atomic(sub, pool) && atomic(d, pool))
            {
                let back = self.name(r.flip());
                let sub = pool.some(back, sub);
                out.push(Axiom::SubClassOf { sub, sup: d });
            }
        }
    }
}

/// The rules of [`round`] that are not already in [`ElRules`].
#[derive(Debug, Default, Clone)]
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
    /// For `RUSTDL_SAT_UNION`.
    unions: Vec<Union>,
    /// The ontology has unions, whether or not `unions` got them.
    pub(crate) for_unions: bool,
    /// A bound cut the compilation short, or the deadline.
    cut: bool,
    late: bool,
}

impl Inverse {
    pub(crate) fn has_unions(&self) -> bool {
        !self.unions.is_empty()
    }

    /// The number of rules.
    pub(crate) fn size(&self) -> usize {
        self.triggers.len()
    }
}

/// Classes the compilation may add. Full Uberon needs 141,440.
const MAX_STATES: usize = 500_000;
/// How often a role may come up again while its own chains are compiled. In a regular role box
/// it never does; in others this could go on without end.
const MAX_REPEATS: usize = 1;
/// Rules the compilation may add.
const MAX_RULES: usize = 5_000_000;
/// More roles than this are not looked at: their hierarchy is a table with a bit for each pair.
const MAX_ROLES: usize = 30_000;
/// Size of the axioms that [`rewrite`] may write for pairs of members of one axiom.
const MAX_PAIRS: usize = 1_000_000;

/// How much [`rewrite`] writes for pairs of members: of `DisjointClasses` that are not both
/// atomic, and of `EquivalentClasses` with a universal. Beyond [`MAX_PAIRS`] it leaves them out.
fn too_many_pairs(axioms: &[Axiom], pool: &ConceptPool) -> bool {
    let atomic = |c: &&ConceptId| matches!(pool.get(**c), ConceptExpr::Atomic(_));
    let mut all = 0usize;
    for ax in axioms {
        all = all.saturating_add(match ax {
            Axiom::DisjointClasses(members) => {
                let size = |&c: &ConceptId| self_or_conjuncts(c, pool).len();
                let named = members.iter().filter(atomic).count();
                if named == members.len() {
                    continue;
                }
                let sizes: usize = members.iter().map(size).sum();
                sizes.saturating_mul(members.len() - 1) - named * named.saturating_sub(1)
            }
            Axiom::EquivalentClasses(members) => {
                let universals = |&c: &ConceptId| {
                    let ops = self_or_conjuncts(c, pool).into_iter();
                    ops.filter(|&op| matches!(pool.get(op), ConceptExpr::All(..)))
                        .count()
                };
                let all: usize = members.iter().map(universals).sum();
                all.saturating_mul(members.len())
            }
            _ => 0,
        });
    }
    all > MAX_PAIRS
}

struct Compiler<'a> {
    rules: &'a mut ElRules,
    tseitin: &'a mut TseitinAllocator,
    supers: Vec<FixedBitSet>,
    /// See [`possible_roles`].
    possible: FixedBitSet,
    /// The least signed role equivalent to each one.
    canon: Vec<Signed>,
    /// Chains `(σ₁…σₙ, τ)` over canonical roles, by `τ`.
    chains: HashMap<Signed, Rc<[Vec<Signed>]>>,
    /// Roles with chains, ascending.
    tops: Vec<Signed>,
    /// The roles with one of `tops` below them, and which, when asked for.
    above_tops: FixedBitSet,
    tops_below: HashMap<Signed, Rc<[Signed]>>,
    /// By inverse role, the greatest names below it.
    names_below: HashMap<Signed, Rc<[Signed]>>,
    /// What is in `rules.role_domains`.
    domains: HashSet<(RoleId, ClassId)>,
    triggers: Vec<Trigger>,
    added: Vec<(u32, Signed, u32)>,
    /// `E ⊑ E'` where a path for `E` is one for `E'`.
    by_path: Vec<(u32, u32)>,
    /// `(σ, C) ↦ E`, the class `∃σ.C`.
    states: HashMap<(Signed, Option<u32>), u32>,
    /// The roles that `exists` is at work on.
    within: Vec<Signed>,
    clock: Clock,
    made: usize,
    cut: bool,
}

impl Compiler<'_> {
    /// Whether one more rule may be added.
    fn room(&mut self) -> bool {
        self.made += 1;
        self.cut |= self.made > MAX_RULES;
        !self.clock.tick() && self.made <= MAX_RULES
    }

    fn is_sub(&self, r: Signed, s: Signed) -> bool {
        self.supers[r as usize].contains(s as usize)
    }

    fn fresh(&mut self) -> u32 {
        let id = self.tseitin.next_id;
        self.tseitin.next_id = id.checked_add(1).expect("synthetic id overflow");
        id
    }

    fn sub(&mut self, sub: u32, sup: u32) {
        if sub != sup && self.room() {
            self.rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: ClassId::new(sub),
                sup: ClassId::new(sup),
            });
        }
    }

    /// Add `∃σ.G ⊑ H`.
    fn trigger(&mut self, role: Signed, guard: Option<u32>, head: u32) {
        if !self.room() {
            return;
        }
        self.triggers.push(Trigger { role, guard, head });
        if let Some(g) = guard {
            self.added.push((g, role, head));
        } else {
            self.engine_trigger(role, guard, head);
        }
    }

    fn engine_trigger(&mut self, role: Signed, guard: Option<u32>, head: u32) {
        let one = [role];
        let names = (role & 1 == 1).then(|| self.names_below(role));
        for &s in names.as_deref().unwrap_or(&one) {
            if !self.room() {
                return;
            }
            let (role, head) = (RoleId::new(s / 2), ClassId::new(head));
            if let Some(g) = guard {
                self.rules.existential_triggers.push(ExistentialTrigger {
                    role,
                    body: ClassId::new(g),
                    head,
                });
            } else if self.domains.insert((role, head)) {
                self.rules.role_domains.entry(role).or_default().push(head);
            }
        }
    }

    /// The engine goes up the named hierarchy itself: the greatest ones are enough.
    fn names_below(&mut self, role: Signed) -> Rc<[Signed]> {
        if let Some(names) = self.names_below.get(&role) {
            return names.clone();
        }
        let below = |s: Signed| s & 1 == 0 && self.is_sub(s, role);
        let mut names = Vec::new();
        for s in (0..size(self.supers.len())).filter(|&s| below(s)) {
            if self.clock.tick() {
                break;
            }
            let mut above = self.supers[s as usize].ones().map(size);
            if !above.any(|t| t != s && below(t) && (!self.is_sub(t, s) || t < s)) {
                names.push(s);
            }
        }
        let names: Rc<[Signed]> = names.into();
        self.names_below.insert(role, names.clone());
        names
    }

    /// Whether some chain ends in a role below `σ`.
    fn has_chains(&self, s: Signed) -> bool {
        self.above_tops.contains(s as usize)
    }

    /// The class `E = ∃σ.C`, with triggers that put into it every element with a path to `C`
    /// that the role axioms make a `σ`-edge. `None` when a bound is hit.
    fn exists(&mut self, s: Signed, body: Option<u32>) -> Option<u32> {
        let s = self.canon[s as usize];
        if let Some(&e) = self.states.get(&(s, body)) {
            return Some(e);
        }
        if self.clock.tick() {
            return None;
        }
        let repeats = self.within.iter().filter(|&&t| t == s).count();
        if repeats > MAX_REPEATS || self.states.len() >= MAX_STATES {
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
        self.within.push(s);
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
        let tops = if let Some(tops) = self.tops_below.get(&s) {
            tops.clone()
        } else {
            let below =
                |t: &Signed| *t != s && self.possible.contains(*t as usize) && self.is_sub(*t, s);
            let tops: Rc<[Signed]> = self.tops.iter().copied().filter(below).collect();
            self.tops_below.insert(s, tops.clone());
            tops
        };
        for &t in tops.iter() {
            if self.clock.tick() {
                break;
            }
            if let Some(below) = self.exists(t, body) {
                self.sub(below, e);
                self.by_path.push((below, e));
            }
        }
        let chains = self.chains.get(&s).cloned().unwrap_or_else(|| Rc::new([]));
        let transitive = |c: &[Signed]| c.len() == 2 && c[0] == s && c[1] == s;
        // `L = ∀σ⁻.E`: where a σ-edge can be followed by what the chains `σ∘… ⊑ σ` allow.
        // Without such chains `C` and, if transitive, `E` do; then a chain that does not end
        // in σ still needs one class for both.
        let left: Vec<&Vec<Signed>> = chains
            .iter()
            .filter(|c| c[0] == s && !transitive(c))
            .collect();
        let both = chains.iter().any(|c| transitive(c))
            && chains
                .iter()
                .any(|c| c[0] != s && c.last().is_some_and(|&last| last != s));
        let mut from = body;
        if let Some(b) = body
            && (both || !left.is_empty())
        {
            let l = self.fresh();
            self.sub(b, l);
            self.trigger(s, Some(l), e);
            for c in left {
                if self.clock.tick() {
                    break;
                }
                if let Some(x) = self.path(&c[1..], Some(l)) {
                    self.sub(x, l);
                }
            }
            from = Some(l);
        }
        for c in chains.iter() {
            if self.clock.tick() {
                break;
            }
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
                if let Some(x) = self.path(steps, to) {
                    self.sub(x, e);
                    self.by_path.push((x, e));
                }
            }
        }
        self.within.pop();
        Some(e)
    }

    /// The class `∃σ₁…∃σₙ.C`.
    fn path(&mut self, steps: &[Signed], to: Option<u32>) -> Option<u32> {
        let mut at = to;
        for &s in steps.iter().rev() {
            at = Some(self.exists(s, at)?);
        }
        at
    }
}

/// The signed triggers of the ontology, with chains, transitivity and reflexivity compiled into
/// them. New classes and triggers are added to `rules` too. `None` when nothing can be pushed
/// and there are no `unions`.
pub(crate) fn compile(
    internal: &InternalOntology,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    unions: &Unions,
) -> Option<Inverse> {
    let mut out = compile_rules(internal, rules, tseitin, unions)?;
    out.for_unions = !unions.list.is_empty() || unions.cut;
    Some(out)
}

fn compile_rules(
    internal: &InternalOntology,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    unions: &Unions,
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
        && unions.list.is_empty()
        && !unions.cut
    {
        return None;
    }
    if InverseDeadline::spent() {
        return Some(Inverse {
            late: true,
            ..Inverse::default()
        });
    }
    let stopped = |cut: bool, late: bool| {
        Some(Inverse {
            cut,
            late,
            ..Inverse::default()
        })
    };
    if internal.vocabulary.num_roles() > MAX_ROLES {
        return stopped(true, false);
    }
    let clock = Clock::until(InverseDeadline::limit());
    let hierarchy = build_signed_role_hierarchy(internal);
    let n = 2 * internal.vocabulary.num_roles();
    let ids = || 0..u32::try_from(n).expect("role count fits in u32");
    let mut supers = vec![FixedBitSet::with_capacity(n); n];
    for s in ids() {
        for r in hierarchy.signed_sub_roles(role(s)) {
            supers[signed(r) as usize].insert(s as usize);
        }
        if clock.tick() {
            return stopped(false, true);
        }
    }
    let least = |s: Signed| {
        let mut above = supers[s as usize].ones();
        let t = above.find(|&t| supers[t].contains(s as usize));
        t.map_or(s, size)
    };
    let mut canon: Vec<Signed> = Vec::with_capacity(n);
    for s in ids() {
        if clock.tick() {
            return stopped(false, true);
        }
        canon.push(least(s));
    }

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
    // `r` reflexive, `r ⊑ σ`: every element is its own σ-successor.
    let mut own = FixedBitSet::with_capacity(n);
    for &r in &reflexive {
        own.union_with(&supers[r as usize]);
    }

    let possible = possible_roles(internal, rules, &supers, &own, &mut by_top);
    let mut tops: Vec<Signed> = by_top.keys().copied().collect();
    tops.sort_unstable();
    let mut above_tops = FixedBitSet::with_capacity(n);
    for &t in &tops {
        above_tops.union_with(&supers[t as usize]);
    }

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
    let domains = rules.role_domains.iter();
    let domains = domains.flat_map(|(&r, heads)| heads.iter().map(move |&h| (r, h)));
    let domains = domains.collect();
    let mut compiler = Compiler {
        rules,
        tseitin,
        supers,
        possible,
        canon,
        chains: by_top.into_iter().map(|(t, c)| (t, c.into())).collect(),
        tops,
        above_tops,
        tops_below: HashMap::new(),
        names_below: HashMap::new(),
        domains,
        triggers: Vec::new(),
        added: Vec::new(),
        by_path: Vec::new(),
        states: HashMap::new(),
        within: Vec::new(),
        clock,
        made: 0,
        cut: too_many_pairs(&internal.axioms, &internal.concepts),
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
        if compiler.possible.contains(t.role as usize)
            && compiler.has_chains(t.role)
            && let Some(e) = compiler.exists(t.role, t.guard)
        {
            compiler.sub(e, t.head);
        }
    }
    compiler.triggers.sort_unstable();
    compiler.triggers.dedup();
    compiler.added.sort_unstable();
    compiler.added.dedup();
    for i in 0..compiler.triggers.len() {
        let t = compiler.triggers[i];
        if let Some(g) = t.guard
            && own.contains(t.role as usize)
        {
            compiler.sub(g, t.head);
        }
    }
    self_loops(&mut compiler, internal);
    let made = compiler.tseitin.next_id;
    let states = compiler.states.iter();
    let stands_for: HashMap<u32, (Signed, u32)> = states
        .filter_map(|(&(s, c), &e)| Some((e, (s, c?))))
        .chain(stands)
        .filter(|(m, _)| !asserted.contains(m))
        .collect();
    let mut ups: HashMap<u32, Vec<u32>> = HashMap::new();
    for &(e, up) in &compiler.by_path {
        ups.entry(e).or_default().push(up);
    }
    // Without the rest of a list some edge is kept that is not needed.
    let mut room = MAX_RULES;
    let exists_of = stands_for.keys().map(|&e| {
        let mut path = vec![e];
        let mut seen: HashSet<u32> = HashSet::from([e]);
        let mut at = 0;
        while let Some(x) = path.get(at)
            && room > 0
            && !compiler.clock.tick()
        {
            let ups = ups.get(x).into_iter().flatten();
            path.extend(ups.filter(|&&up| seen.insert(up)));
            at += 1;
            room -= 1;
        }
        let all = path.iter().filter_map(|x| stands_for.get(x).copied());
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
        auxiliary: unions
            .names_from
            .unwrap_or_else(|| internal.vocabulary.num_classes())..made as usize,
        unions: unions.list.clone(),
        for_unions: false,
        cut: compiler.cut || unions.cut,
        late: compiler.clock.late.get(),
    })
}

/// The roles that some element can have an edge of: those above an edge of the rules or of the
/// `ABox`, one from an element to itself, or a chain of such roles. A rule for any other role
/// cannot fire, so `chains` keeps only those of possible roles. Without this, large role boxes
/// with few edges (`ro`: 751 roles) got 200,000 classes for chains that never occur.
fn possible_roles(
    internal: &InternalOntology,
    rules: &ElRules,
    supers: &[FixedBitSet],
    own: &FixedBitSet,
    chains: &mut HashMap<Signed, Vec<Vec<Signed>>>,
) -> FixedBitSet {
    let mut roles: HashSet<u32> = HashSet::new();
    roles.extend(rules.existential_facts.iter().map(|f| f.role.index()));
    for ax in &internal.axioms {
        // The edges of nominals come after the compilation.
        if let Axiom::ObjectPropertyAssertion { role, .. } = ax {
            roles.insert(role.role_id().index());
        }
    }
    for e in internal.concepts.iter_exprs() {
        if let ConceptExpr::SelfRestriction(r) = e {
            roles.insert(r.role_id().index());
        }
    }
    let mut possible = own.clone();
    for r in roles {
        possible.union_with(&supers[2 * r as usize]);
        possible.union_with(&supers[2 * r as usize + 1]);
    }
    let mut left: Vec<(Signed, &Vec<Signed>)> = Vec::new();
    for (&top, parts) in &*chains {
        left.extend(parts.iter().map(|p| (top, p)));
    }
    loop {
        let before = left.len();
        left.retain(|(top, parts)| {
            let occurs = parts.iter().all(|&p| possible.contains(p as usize));
            if occurs {
                possible.union_with(&supers[*top as usize]);
            }
            !occurs
        });
        if left.len() == before {
            break;
        }
    }
    for parts in chains.values_mut() {
        parts.retain(|p| p.iter().all(|&s| possible.contains(s as usize)));
    }
    chains.retain(|_, parts| !parts.is_empty());
    possible
}

/// `C ⊑ ∃r.Self`, `r ⊑ σ`: a member of `C` is its own σ-successor. One class for each role
/// holds what has a loop, which is one of the inverse too: `C ⊑ Lᵣ ⊑ L_σ` and `L_σ ⊓ G ⊑ H`.
fn self_loops(compiler: &mut Compiler<'_>, internal: &InternalOntology) {
    let pool = &internal.concepts;
    let mut told: Vec<(ClassId, RoleId)> = Vec::new();
    let mut add = |subs: &[ConceptId], sups: &[ConceptId], room: &mut Compiler<'_>| {
        let mut roles: Vec<RoleId> = Vec::new();
        for &sup in sups {
            roles.extend(self_restriction_roles_on_right(sup, pool));
        }
        roles.sort_unstable_by_key(|r| r.index());
        roles.dedup();
        for &sub in subs.iter().filter(|_| !roles.is_empty()) {
            if let ConceptExpr::Atomic(c) = pool.get(sub) {
                for &r in &roles {
                    if room.room() {
                        told.push((*c, r));
                    }
                }
            }
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => add(&[*sub], &[*sup], compiler),
            Axiom::EquivalentClasses(members) => add(members, members, compiler),
            _ => {}
        }
    }
    if told.is_empty() {
        return;
    }
    told.sort_unstable_by_key(|(c, r)| (r.index(), c.index()));
    told.dedup();
    let read: HashSet<u32> = compiler.triggers.iter().map(|t| t.role / 2).collect();
    let mut loops: HashMap<u32, u32> = HashMap::new();
    for of_role in told.chunk_by(|a, b| a.1 == b.1) {
        let r = of_role[0].1.index();
        let on_r = *loops.entry(r).or_insert_with(|| compiler.fresh());
        for (class, _) in of_role {
            compiler.sub(class.index(), on_r);
        }
        let mut above: Vec<u32> = [2 * r, 2 * r + 1]
            .iter()
            .flat_map(|&s| compiler.supers[s as usize].ones())
            .map(|s| size(s / 2))
            .collect();
        above.sort_unstable();
        above.dedup();
        for s in above.into_iter().filter(|s| read.contains(s)) {
            let on_s = *loops.entry(s).or_insert_with(|| compiler.fresh());
            compiler.sub(on_r, on_s);
        }
    }
    for i in 0..compiler.triggers.len() {
        let t = compiler.triggers[i];
        let Some(&on) = loops.get(&(t.role / 2)) else {
            continue;
        };
        match t.guard {
            Some(g) if compiler.room() => {
                let bodies = vec![ClassId::new(on), ClassId::new(g)];
                let head = ClassId::new(t.head);
                let rules = &mut compiler.rules.conjunctive_triggers;
                rules.push(ConjunctiveTrigger { bodies, head });
            }
            Some(_) => return,
            None => compiler.sub(on, t.head),
        }
    }
}

/// An edge `⊑ ∃role.target` that a class has because it is below `source`.
#[derive(Clone, Copy, Debug)]
struct Edge {
    role: Signed,
    target: u32,
    source: u32,
}

/// Lists stored once, with a number each: most contexts share theirs with others.
struct Lists {
    ids: HashMap<Rc<[u32]>, u32>,
    all: Vec<Rc<[u32]>>,
    bytes: usize,
}

const EMPTY: u32 = 0;

impl Lists {
    fn new() -> Self {
        let empty: Rc<[u32]> = Rc::new([]);
        Self {
            ids: HashMap::from([(empty.clone(), EMPTY)]),
            all: vec![empty],
            bytes: 0,
        }
    }

    fn id(&mut self, list: &[u32]) -> u32 {
        if let Some(&id) = self.ids.get(list) {
            return id;
        }
        let list: Rc<[u32]> = list.into();
        let id = size(self.all.len());
        self.bytes += 80 + size_of_val(&*list);
        self.all.push(list.clone());
        self.ids.insert(list, id);
        id
    }

    fn get(&self, id: u32) -> &Rc<[u32]> {
        &self.all[id as usize]
    }
}

/// `a` and `b`, sorted and without repetitions.
fn union(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut all = [a, b].concat();
    all.sort_unstable();
    all.dedup();
    all
}

/// The `(role, child)` of a context.
#[derive(Default)]
struct Children {
    few: Vec<(Signed, u32)>,
    many: HashSet<(Signed, u32)>,
}

impl Children {
    /// Whether it is new.
    fn insert(&mut self, child: (Signed, u32)) -> bool {
        if !self.many.is_empty() {
            return self.many.insert(child);
        }
        if self.few.contains(&child) {
            return false;
        }
        self.few.push(child);
        if self.few.len() > 64 {
            self.many = std::mem::take(&mut self.few).into_iter().collect();
        }
        true
    }
}

/// The contexts with a `role`-edge to a context.
struct Parents {
    role: Signed,
    ids: Vec<u32>,
    /// What the context says about them, a sorted one of [`Lists`].
    gives: u32,
}

const INHERITED: u32 = 1 << 31;

fn size(n: usize) -> u32 {
    u32::try_from(n).expect("fits in u32")
}

/// How far `Round::edges` follows edges.
const MAX_WAITING: usize = 200;
/// Up to so many edges of a class are compared pair by pair.
const FEW_EDGES: usize = 64;

/// What a context says about its `role`-successors beyond what its class says.
#[derive(Default)]
struct Pushes {
    role: Signed,
    /// A sorted one of [`Lists`]. It is there for `delta` without the log from `seen` on.
    heads: u32,
    seen: u32,
    /// What the successors were last found with: `heads`, those of the class, and the number of
    /// edges.
    done: Option<[u32; 3]>,
}

/// Of the classes above one, those with told edges, and those that a rule reads and some context
/// wants.
struct Parts {
    sources: Vec<u32>,
    members: Box<[u32]>,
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
    /// What came since the last `settle`: members of `delta`, and ones of the context of the
    /// class `base`, marked [`INHERITED`]. The rules of the first `fired` have fired.
    log: Vec<u32>,
    fired: usize,
    pushes: Vec<Pushes>,
    /// Edges beyond those of `base`, and the classes they come from.
    edges: Vec<Edge>,
    sources: Vec<u32>,
    parents: Vec<Parents>,
    children: Children,
    /// For a class, the contexts `(base, P)`. They have all it has.
    heirs: Vec<u32>,
    empty: bool,
    queued: bool,
    /// For a class, whether it is linked to the targets of the edges of its row.
    linked: bool,
    /// The edges have to be looked at (again).
    expand: bool,
    /// The unions have to.
    recheck: bool,
}

/// What a round found: `(X, H)` for `X ⊑ H`, and the empty classes.
#[allow(clippy::struct_excessive_bools)]
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) subsumers: Vec<(u32, u32)>,
    pub(crate) empty: Vec<u32>,
    pub(crate) contexts: usize,
    /// About how much memory the contexts take.
    pub(crate) bytes: usize,
    /// A bound was hit.
    pub(crate) cut: bool,
    /// The deadline passed.
    pub(crate) late: bool,
    /// All that follows without splitting a union is there.
    pub(crate) base_done: bool,
    /// A union was left open that would have been split in a smaller input.
    pub(crate) unsplit: bool,
    /// Unions that a case decided, and how many cases there were.
    pub(crate) decided: usize,
    pub(crate) cases: usize,
}

/// Looks at the time only now and then.
struct Clock {
    deadline: Option<Instant>,
    ticks: Cell<u32>,
    late: Cell<bool>,
}

impl Clock {
    fn until(deadline: Option<Instant>) -> Self {
        Self {
            deadline,
            ticks: Cell::new(0),
            late: Cell::new(false),
        }
    }

    /// Whether the deadline has passed. For small steps.
    fn tick(&self) -> bool {
        self.ticks.set(self.ticks.get().wrapping_add(1));
        if self.ticks.get().is_multiple_of(64) {
            return self.late();
        }
        self.late.get()
    }

    /// For big ones.
    fn late(&self) -> bool {
        if self.deadline.is_some_and(|d| Instant::now() >= d) {
            self.late.set(true);
        }
        self.late.get()
    }
}

struct Round<'a> {
    clock: Clock,
    engine: &'a WorklistEngine,
    inverse: &'a Inverse,
    /// Triggers by guard, `(σ, H)`; and those with guard `⊤`.
    by_guard: Vec<Vec<(Signed, u32)>>,
    unguarded: Vec<(Signed, u32)>,
    /// Told edges by class.
    told: Vec<Vec<(Signed, u32)>>,
    /// Where the triggers with a guard begin in `inverse.added`.
    added_at: Vec<u32>,
    /// See `parts`.
    parts_of: HashMap<u32, Rc<Parts>>,
    /// Roles `σ` for which some edge role `R` has `R⁻ ⊑ σ`, and `R ⊑ σ`.
    pushes: FixedBitSet,
    returns: FixedBitSet,
    wanted: Wanted,
    wanted_by_class: Wanted,
    /// By base and class: whether a context of the base wants the class or one above it.
    useful: HashMap<u32, HashMap<u32, bool>>,
    useful_somewhere: HashMap<u32, bool>,
    edges_of: HashMap<u32, Rc<[Edge]>>,
    /// Classes whose `edges` are being worked out.
    edges_todo: Vec<u32>,
    heads_of: HashMap<(u32, Signed), Rc<[u32]>>,
    returned_of: HashMap<(u32, Signed), Rc<[u32]>>,
    markers_of: HashMap<(Signed, u32), Rc<[u32]>>,
    /// By role, the classes that say something about its successors.
    pushers: HashMap<Signed, Rc<FixedBitSet>>,
    contexts: Vec<Context>,
    /// The contexts of classes.
    class_of: Vec<Option<u32>>,
    lists: Lists,
    /// By base and one of `lists`.
    by_key: HashMap<(u32, u32), u32>,
    cases: Cases,
    todo: Vec<u32>,
    /// Whether contexts push. Before, the classes get what the added triggers say of them.
    pushing: bool,
    reported: HashSet<(u32, u32)>,
    found: Found,
    limits: ContextLimits,
}

impl<'a> Round<'a> {
    fn new(
        engine: &'a WorklistEngine,
        inverse: &'a Inverse,
        limits: ContextLimits,
        clock: Clock,
    ) -> Self {
        let n = engine.num_total_classes;
        let mut told: Vec<Vec<(Signed, u32)>> = vec![Vec::new(); n];
        for f in &engine.rules.existential_facts {
            told[f.sub.index() as usize].push((2 * f.role.index(), f.target.index()));
        }
        let mut added_at = vec![0; n + 1];
        for &(g, _, _) in &inverse.added {
            added_at[g as usize + 1] += 1;
        }
        for i in 0..n {
            added_at[i + 1] += added_at[i];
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
            clock,
            engine,
            inverse,
            by_guard,
            unguarded,
            told,
            added_at,
            parts_of: HashMap::new(),
            pushes,
            returns,
            wanted: Wanted::default(),
            wanted_by_class: Wanted::default(),
            useful: HashMap::new(),
            useful_somewhere: HashMap::new(),
            edges_of: HashMap::new(),
            edges_todo: Vec::new(),
            heads_of: HashMap::new(),
            returned_of: HashMap::new(),
            markers_of: HashMap::new(),
            pushers: HashMap::new(),
            contexts: Vec::new(),
            class_of: vec![None; n],
            lists: Lists::new(),
            by_key: HashMap::new(),
            cases: Cases::default(),
            todo: Vec::new(),
            pushing: false,
            reported: HashSet::new(),
            found: Found::default(),
            limits,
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
        self.cases.relevant.contains(i)
            || !self.by_guard[i].is_empty()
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

    /// The classes above `h` that can matter to a context.
    fn parts(&mut self, h: u32) -> Rc<Parts> {
        if let Some(p) = self.parts_of.get(&h) {
            return p.clone();
        }
        let mut row = self.row(h);
        let sources = row.iter().copied();
        let sources = sources.filter(|&g| !self.told[g as usize].is_empty());
        let sources = sources.collect();
        row.retain(|&g| {
            self.read(g) && (self.wanted.anywhere(g) || self.wanted_by_class.anywhere(g))
        });
        let parts = Rc::new(Parts {
            sources,
            members: row.into(),
        });
        self.parts_of.insert(h, parts.clone());
        parts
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
            let at = |i: usize| self.added_at[i] as usize;
            let of_g = at(g as usize)..at(g as usize + 1);
            for &(_, s, h) in &self.inverse.added[of_g] {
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
        self.edges_todo.push(x);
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
        let mut kept = self.greatest(all);
        // `x r t r u` puts `x` under the marker of `u`, whose own edge it does not need if `t`
        // has that one or another instead. This is known once `t` is done: if `t` waits for
        // `x`, each could rely on the other.
        let own = |e: &Edge| e.source == x || !markers.contains(&e.source);
        if !kept.iter().all(own) {
            let mut marked: HashSet<u32> = HashSet::new();
            let by_marker: HashSet<u32> =
                kept.iter().filter(|e| !own(e)).map(|e| e.source).collect();
            for &e in &kept {
                if self.clock.tick() {
                    break;
                }
                let of_e = self.markers_of(e.role, e.target);
                if (own(&e) || !marked.contains(&e.source))
                    && of_e.iter().any(|m| by_marker.contains(m))
                    && self.has_edges_worked_out(e.target)
                {
                    marked.extend(of_e.iter().filter(|&&m| m != e.source));
                }
            }
            kept.retain(|e| own(e) || !marked.contains(&e.source));
        }
        kept.sort_unstable_by_key(|e| (e.role, e.target));
        kept.dedup_by_key(|e| (e.role, e.target));
        let kept: Rc<[Edge]> = kept.into();
        self.edges_of.insert(x, kept.clone());
        self.edges_todo.pop();
        kept
    }

    /// `all` without the edges for which another one reaches a subclass over a sub-role. Of
    /// edges that say the same, the first stays.
    fn greatest(&self, mut all: Vec<Edge>) -> Vec<Edge> {
        let covers =
            |f: &Edge, e: &Edge| self.is_sub(f.role, e.role) && self.below(f.target, e.target);
        if all.len() <= FEW_EDGES {
            let mut kept: Vec<Edge> = Vec::new();
            for e in all {
                if kept.iter().any(|f| covers(f, &e)) {
                    continue;
                }
                kept.retain(|f| !covers(&e, f));
                kept.push(e);
            }
            return kept;
        }
        let mut seen: HashSet<(Signed, u32)> = HashSet::new();
        all.retain(|e| seen.insert((e.role, e.target)));
        let mut by_target: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, e) in all.iter().enumerate() {
            by_target.entry(e.target).or_default().push(i);
        }
        let mut covered = FixedBitSet::with_capacity(all.len());
        for (i, f) in all.iter().enumerate() {
            for t in self.row(f.target) {
                for &j in by_target.get(&t).into_iter().flatten() {
                    // What is late is left out as a whole.
                    if self.clock.tick() {
                        return Vec::new();
                    }
                    let e = &all[j];
                    if i != j && covers(f, e) && (i < j || !covers(e, f)) {
                        covered.insert(j);
                    }
                }
            }
        }
        let mut i = 0;
        all.retain(|_| {
            i += 1;
            !covered.contains(i - 1)
        });
        all
    }

    fn has_edges_worked_out(&mut self, x: u32) -> bool {
        let known = self.edges_of.contains_key(&x);
        if !known && self.edges_todo.len() < MAX_WAITING && !self.edges_todo.contains(&x) {
            self.edges(x);
            return true;
        }
        known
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
        if self.contexts.len() >= self.limits.contexts {
            self.found.cut = true;
            return None;
        }
        let id = u32::try_from(self.contexts.len()).ok()?;
        self.found.bytes += size_of::<Context>();
        self.contexts.push(Context {
            base,
            class,
            ..Context::default()
        });
        Some(id)
    }

    /// The context `(base, pushed)`, or `None` at the bound. `inner`: see [`Cases::inner`].
    fn context(&mut self, base: u32, pushed: &[u32], inner: bool) -> Option<u32> {
        let raw = (base, self.lists.id(pushed));
        if let Some(&c) = self.keys(inner).get(&raw) {
            return Some(c);
        }
        let pushed = self.reduced(pushed);
        let key = (base, self.lists.id(&pushed));
        if let Some(&c) = self.keys(inner).get(&key) {
            self.keys(inner).insert(raw, c);
            return Some(c);
        }
        let c = self.new_context(base, false)?;
        self.found.bytes += 64;
        self.keys(inner).insert(raw, c);
        self.keys(inner).insert(key, c);
        if self.cases.on() {
            self.cases.keys.resize(c as usize + 1, EMPTY);
            self.cases.keys[c as usize] = key.1;
            if inner {
                self.cases.inner.grow_and_insert(c as usize);
            }
            self.contexts[c as usize].recheck = true;
            self.queue(c);
        }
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

    fn keys(&mut self, inner: bool) -> &mut HashMap<(u32, u32), u32> {
        if inner {
            &mut self.cases.by_key
        } else {
            &mut self.by_key
        }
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
        let parts = self.parts(h);
        // The edges first: that `c` is below a marker now is no sign of an edge from before.
        for &g in &parts.sources {
            if self.below(base, g)
                || self.contexts[c as usize].sources.contains(&g)
                || self.heir_of(c).is_some_and(|k| k.sources.contains(&g))
            {
                continue;
            }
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
                self.found.bytes += 32;
                self.queue(c);
            }
        }
        let mut new: Vec<u32> = Vec::new();
        for &g in &*parts.members {
            let wanted = if class {
                &self.wanted_by_class
            } else {
                &self.wanted
            };
            if wanted.at(base, g) && !self.holds(c, g) {
                new.push(g);
            }
        }
        if new.is_empty() {
            return;
        }
        // Both are sorted.
        let ctx = &mut self.contexts[c as usize];
        ctx.log.extend(&new);
        self.found.bytes += 4 * new.len();
        if ctx.delta.is_empty() {
            ctx.delta = new;
        } else {
            let (mut i, mut j) = (ctx.delta.len(), new.len());
            ctx.delta.resize(i + j, 0);
            while j > 0 {
                let at = i + j - 1;
                if i > 0 && ctx.delta[i - 1] > new[j - 1] {
                    ctx.delta[at] = ctx.delta[i - 1];
                    i -= 1;
                } else {
                    ctx.delta[at] = new[j - 1];
                    j -= 1;
                }
            }
        }
        self.queue(c);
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
            ctx.expand = false;
            // Nothing more is asked of it.
            ctx.delta = Vec::new();
            ctx.log = Vec::new();
            ctx.fired = 0;
            ctx.pushes = Vec::new();
            stack.extend(ctx.parents.iter().flat_map(|p| &p.ids));
            stack.extend(&ctx.heirs);
            if ctx.class {
                self.found.empty.push(ctx.base);
            }
            if let Some(waiters) = self.cases.waiters.remove(&c) {
                self.cases.woken.extend(waiters);
            }
        }
    }

    /// Give the parents of `c` what its new members `new` say about them.
    fn give_back(&mut self, c: u32, new: &[u32]) {
        let mut heads: Vec<u32> = Vec::new();
        // The list can grow only by links made in `expand`.
        for i in 0..self.contexts[c as usize].parents.len() {
            heads.clear();
            let role = self.contexts[c as usize].parents[i].role;
            for &g in new {
                self.returned_by(g, role, &mut heads);
            }
            heads.sort_unstable();
            heads.dedup();
            let given = self.contexts[c as usize].parents[i].gives;
            heads.retain(|h| self.lists.get(given).binary_search(h).is_err());
            if heads.is_empty() {
                continue;
            }
            let given = union(self.lists.get(given), &heads);
            self.contexts[c as usize].parents[i].gives = self.lists.id(&given);
            for k in 0..self.contexts[c as usize].parents[i].ids.len() {
                let parent = self.contexts[c as usize].parents[i].ids[k];
                for &h in &heads {
                    self.add(parent, h, true);
                }
            }
        }
    }

    /// Fire the rules of what `c` gained.
    fn step(&mut self, c: u32) {
        self.contexts[c as usize].queued = false;
        let engine = self.engine;
        let mut to_parents: Vec<u32> = Vec::new();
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
            if self.cases.relevant.contains(gi) {
                self.contexts[c as usize].recheck = true;
            }
            let (mut up, mut down) = (false, false);
            for &(s, _) in &self.by_guard[gi] {
                up |= self.returns.contains(s as usize);
                down |= self.pushes.contains(s as usize);
            }
            // The parents get it from the class itself too.
            if up && !inherited {
                to_parents.push(g);
            }
            if down && self.pushing {
                self.contexts[c as usize].expand = true;
            }
            for k in 0..self.contexts[c as usize].heirs.len() {
                let heir = self.contexts[c as usize].heirs[k];
                self.contexts[heir as usize].log.push(g | INHERITED);
                self.found.bytes += 8;
                self.queue(heir);
            }
        }
        if !to_parents.is_empty() {
            self.give_back(c, &to_parents);
        }
        if std::mem::take(&mut self.contexts[c as usize].expand) {
            for k in 0..self.contexts[c as usize].heirs.len() {
                let heir = self.contexts[c as usize].heirs[k];
                self.contexts[heir as usize].expand = true;
                self.queue(heir);
            }
            self.expand(c);
        }
        if std::mem::take(&mut self.contexts[c as usize].recheck) {
            self.check_unions(c);
        }
        self.settle(c);
    }

    /// Note what the log says about successors, and drop it.
    fn settle(&mut self, c: u32) {
        let ctx = &self.contexts[c as usize];
        if ctx.empty || ctx.log.is_empty() || ctx.fired < ctx.log.len() {
            return;
        }
        for at in 0..ctx.pushes.len() {
            let role = self.contexts[c as usize].pushes[at].role;
            self.find_pushes(c, role);
        }
        let ctx = &mut self.contexts[c as usize];
        for p in &mut ctx.pushes {
            p.seen = 0;
        }
        ctx.log = Vec::new();
        ctx.fired = 0;
        if ctx.delta.capacity() > ctx.delta.len() + ctx.delta.len() / 8 {
            ctx.delta.shrink_to_fit();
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
            if self.clock.tick() {
                return;
            }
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
            let list = |(c, at): (u32, usize)| self.contexts[c as usize].pushes[at].heads;
            let (ours, theirs) = (list((c, at)), of_class.map_or(EMPTY, list));
            let with = [ours, theirs, size(same.len())];
            if self.contexts[c as usize].pushes[at].done == Some(with) {
                continue;
            }
            self.contexts[c as usize].pushes[at].done = Some(with);
            let more = union(self.lists.get(ours), self.lists.get(theirs));
            let more = union(&more, &self.heads(base, role));
            for e in same {
                if self.clock.tick() {
                    return;
                }
                let pushed = self.useful_at(e.target, &more);
                if pushed.is_empty() {
                    continue;
                }
                let inner = self.cases.is_inner(c);
                if let Some(child) = self.context(e.target, &pushed, inner) {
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
        let ctx = &self.contexts[c as usize];
        let old = ctx.pushes.iter().position(|p| p.role == role);
        let from = old.map_or(0, |at| ctx.pushes[at].seen as usize);
        let end = ctx.log.len();
        if let Some(at) = old
            && from == end
        {
            return at;
        }
        let pushers = self.pushers(role);
        let ctx = &self.contexts[c as usize];
        let mut more = Vec::new();
        if old.is_none() {
            for &g in ctx.delta.iter().filter(|&&g| pushers.contains(g as usize)) {
                self.pushed_by(g, role, &mut more);
            }
        } else {
            // What is inherited is in the list of the class.
            for &g in &ctx.log[from..] {
                if g & INHERITED == 0 && pushers.contains(g as usize) {
                    self.pushed_by(g, role, &mut more);
                }
            }
        }
        let at = old.unwrap_or_else(|| {
            self.found.bytes += size_of::<Pushes>() + 16;
            let pushes = &mut self.contexts[c as usize].pushes;
            pushes.push(Pushes {
                role,
                ..Pushes::default()
            });
            pushes.len() - 1
        });
        self.contexts[c as usize].pushes[at].seen = size(end);
        if !more.is_empty() {
            let more = self.finish_heads(more);
            let old = self.contexts[c as usize].pushes[at].heads;
            let all = union(self.lists.get(old), &more);
            self.contexts[c as usize].pushes[at].heads = self.lists.id(&all);
        }
        at
    }

    /// Without the classes that others in the list are below. Only makes keys agree more often.
    fn reduced(&self, pushed: &[u32]) -> Vec<u32> {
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
        if !self.contexts[c as usize].children.insert((r, child)) {
            return;
        }
        self.found.bytes += 32;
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
            let gives = self.lists.id(&union(&gives, &[]));
            self.found.bytes += size_of::<Parents>() + 32;
            let ctx = &mut self.contexts[child as usize];
            ctx.parents.push(Parents {
                role: r,
                ids: Vec::new(),
                gives,
            });
            ctx.parents.len() - 1
        };
        self.contexts[child as usize].parents[at].ids.push(c);
        let gives = self
            .lists
            .get(self.contexts[child as usize].parents[at].gives);
        for &h in gives.clone().iter() {
            self.add(c, h, true);
        }
    }

    /// Work off the queue. False if a limit was reached.
    fn drain(&mut self) -> bool {
        loop {
            self.wake();
            let Some(c) = self.todo.pop() else { break };
            self.step(c);
            if self.clock.tick() {
                return false;
            }
            if self.found.bytes + self.lists.bytes > self.limits.bytes {
                self.found.cut = true;
                return false;
            }
        }
        true
    }

    fn run(&mut self) -> bool {
        for x in 0..u32::try_from(self.engine.num_total_classes).expect("fits") {
            if self.clock.tick() {
                return false;
            }
            if !self.is_empty(x)
                && (!self.edges(x).is_empty() || !self.unions_of(x).is_empty())
                && let Some(c) = self.new_context(x, true)
            {
                self.class_of[x as usize] = Some(c);
                self.contexts[c as usize].expand = true;
                self.contexts[c as usize].recheck = self.cases.on();
                self.queue(c);
            }
        }
        if !self.drain() {
            return false;
        }
        self.pushing = true;
        for c in 0..u32::try_from(self.contexts.len()).expect("fits") {
            if !self.contexts[c as usize].empty {
                self.contexts[c as usize].expand = true;
                self.queue(c);
                if !self.drain() {
                    return false;
                }
            }
        }
        self.found.base_done = !self.found.cut;
        self.split()
    }
}

/// Build the contexts over the engine's finished closure and collect what they add to it.
pub(crate) fn round(
    engine: &WorklistEngine,
    inverse: &Inverse,
    limits: ContextLimits,
    deadline: Option<Instant>,
) -> Found {
    let clock = Clock::until(deadline);
    let nothing = inverse.supers.is_empty() && inverse.unions.is_empty();
    if clock.late() || inverse.late || nothing {
        return Found {
            late: clock.late() || inverse.late,
            cut: inverse.cut,
            ..Found::default()
        };
    }
    let mut r = Round::new(engine, inverse, limits, clock);
    r.unions(&inverse.unions);
    let _ = r.find_wanted().is_some() && r.run();
    r.found.late = r.clock.late.get();
    r.found.contexts = r.contexts.len();
    r.found.bytes += r.lists.bytes;
    r.found.cut |= inverse.cut;
    r.found.base_done &= !inverse.cut;
    r.found.decided = r.cases.decided;
    r.found.cases = r.cases.opened;
    r.found.subsumers.sort_unstable();
    r.found
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fmt::Write as _;

    use super::*;
    use crate::{
        INVERSE_DEADLINE, INVERSE_SPENT, Subsumers, build_role_super, collect_el_rules_with,
        freeze_role_super, tests::parse_internal,
    };
    use owl_dl_core::vocab::Vocabulary;

    /// Classes `A B C D E F K T U V`, roles `r s q t u`.
    pub(crate) fn ontology(body: &str) -> InternalOntology {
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
        engine_with(input, &Unions::default())
    }

    pub(crate) fn engine_with(input: &InternalOntology, unions: &Unions) -> WorklistEngine {
        let n = input.vocabulary.num_classes();
        let role_super_map = build_role_super(input);
        let (rules, tseitin, total) = collect_el_rules_with(input, &role_super_map, Some(unions));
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
            e.run_inverse();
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

    pub(crate) const INV: &str = "InverseObjectProperties(:r :s)\n";

    /// `A` tells its `r`-successor `D`, which makes it `E`, which tells `A` `F`.
    const ROUND_TRIP: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
         SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
         SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
         SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n";

    #[test]
    fn the_usual_limit_follows_the_size() {
        let usual = |size, aside| ContextLimits::usual(size, false, aside);
        let limit = |contexts, bytes| ContextLimits { contexts, bytes };
        assert_eq!(usual(30, false), limit(100_000, 400_000_000));
        assert_eq!(usual(3_000, false), limit(100_000, 400_000_000));
        assert_eq!(usual(8_000, false), limit(240_000, 960_000_000));
        assert_eq!(usual(8_000, true), limit(240_000, 250_000_000));
        // The most that any ontology gets, and what unions get.
        assert_eq!(usual(1_000_000, false), limit(4_000_000, 4_000_000_000));
        assert_eq!(usual(1_000_000, true), limit(250_000, 250_000_000));
        let unions = ContextLimits::usual(30, true, false);
        assert_eq!(unions, limit(4_000_000, 4_000_000_000));
    }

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

    /// `E ⊓ F ⊑ ∀r.H`: the lowering has a key for the universal of a class only.
    #[test]
    fn universals_of_a_conjunction() {
        let body = "SubClassOf(ObjectIntersectionOf(:E :F) ObjectAllValuesFrom(:s :D))\n\
             SubClassOf(:T :E) SubClassOf(:T :F) SubClassOf(:U :E)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(:C ObjectSomeValuesFrom(:s :T))\n";
        for body in [body, &body.replace(":s :D", "ObjectInverseOf(:r) :D")] {
            let c = Closure::of(&format!("{INV}{body}"));
            assert!(c.has("A", "D") && !c.has("B", "D") && !c.has("T", "D") && !c.has("E", "D"));
            assert!(!c.has("C", "D"), "the other direction");
        }
        // Without an inverse in the ontology, with a filler that only the edge has.
        let c = Closure::of(
            "SubClassOf(ObjectIntersectionOf(:E :F) ObjectAllValuesFrom(:r :D))\n\
             SubClassOf(:A :E) SubClassOf(:A :F) SubClassOf(:B :E)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:r :D) :K)",
        );
        assert!(c.has("A", "K") && !c.has("B", "K") && !c.has("T", "D"));
        // In an equivalence.
        let c = Closure::of(&format!(
            "{INV}EquivalentClasses(ObjectIntersectionOf(:E :F) \
             ObjectIntersectionOf(:K ObjectAllValuesFrom(:s :D)))\n\
             SubClassOf(:T :E) SubClassOf(:T :F) SubClassOf(:U :K)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :U))"
        ));
        assert!(c.has("A", "D") && !c.has("B", "D"));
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
        let found = round(&e, &inverse, ContextLimits::of(100), None);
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

    #[test]
    fn one_context_shared_over_two_roles() {
        // (T, D) is the r-successor of A and the q-successor of X.
        let c = Closure::of(
            "InverseObjectProperties(:r :s) InverseObjectProperties(:q :p)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:X ObjectSomeValuesFrom(:q :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D) SubClassOf(ObjectSomeValuesFrom(:p :X) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F) SubClassOf(ObjectSomeValuesFrom(:q :E) :K)",
        );
        assert!(c.has("A", "F") && c.has("X", "K"));
        assert!(!c.has("A", "K") && !c.has("X", "F") && !c.has("T", "E"));
    }

    #[test]
    fn a_marker_is_for_its_own_direction() {
        // `∃r.C` has a name. `∃s.C ⊑ D` is about the inverse.
        let c = Closure::of(&format!(
            "{INV}TransitiveObjectProperty(:r) SubClassOf(:A ObjectSomeValuesFrom(:r :C))\n\
             SubClassOf(ObjectIntersectionOf(:G ObjectSomeValuesFrom(:r :C)) :H)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :C) :D)\n\
             SubClassOf(:Y ObjectSomeValuesFrom(:r :Z)) SubClassOf(ObjectSomeValuesFrom(:s :Y) :C)\n\
             SubClassOf(:V ObjectSomeValuesFrom(:s :C))"
        ));
        assert!(!c.has("A", "D") && !c.has("Y", "D"));
        assert!(c.has("V", "D"));
    }

    #[test]
    fn a_universal_over_an_inverse_is_not_about_the_role() {
        // A's r-successors need not be in D, only those it is an r-successor of.
        let body = |all: &str| {
            format!(
                "SubClassOf(:A ObjectAllValuesFrom({all} :D))\n\
                 SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
                 SubClassOf(ObjectSomeValuesFrom(:r :E) :F)"
            )
        };
        assert!(!Closure::of(&body("ObjectInverseOf(:r)")).has("A", "F"));
        assert!(Closure::of(&body(":r")).has("A", "F"));
    }

    #[test]
    fn an_empty_context_says_nothing_about_its_class() {
        // T has a context of its own because of its edge.
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D) DisjointClasses(:T :D)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:q :U))"
        ));
        assert!(c.empty("A") && !c.empty("T") && !c.empty("U"));
    }

    #[test]
    fn a_chain_ends_in_all_that_a_transitive_role_leads_to() {
        // An r-edge followed by a q-edge (`p` is reflexive) and one more q-edge back.
        let body = "ReflexiveObjectProperty(:p)\n\
             TransitiveObjectProperty(:q) SymmetricObjectProperty(:q)\n\
             SubObjectPropertyOf(ObjectPropertyChain(:r :p) :q)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A :B)\n\
             SubClassOf(ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:r :D)) :F)\n\
             ObjectPropertyRange(:q :D)";
        assert!(in_one_round(body, "A", "F"));
        assert!(!Closure::of(body).has("T", "F"));
    }

    #[test]
    fn a_marker_can_be_given_without_its_edge() {
        // A r-⁻ y ∈ T: y is in D by the transitive r, so A is in `∃r.U` by the universal. Only
        // this gives A an r-successor.
        let body = format!(
            "{INV}TransitiveObjectProperty(:r) SubClassOf(:A ObjectSomeValuesFrom(:s :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:s :T)) :D)\n\
             SubClassOf(:D ObjectAllValuesFrom(:r ObjectSomeValuesFrom(:r :U)))"
        );
        assert!(Closure::of(&body).has("A", "D"));
    }

    #[test]
    fn an_edge_is_not_left_out_for_one_that_leads_back() {
        // A r A and A r (B ⊓ T): the first one alone would make A r⁺ T only if the second is
        // there. T is in D because of its parent.
        let body = format!(
            "{INV}TransitiveObjectProperty(:r) SubClassOf(:A ObjectSomeValuesFrom(:r :A))\n\
             SubClassOf(:A :B) SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n\
             EquivalentClasses(:M ObjectSomeValuesFrom(:r :T)) SubClassOf(:A :M)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D) SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)"
        );
        assert!(in_one_round(&body, "A", "F"));
    }

    /// Whether one round finds `sub ⊑ sup`.
    fn in_one_round(body: &str, sub: &str, sup: &str) -> bool {
        let input = ontology(body);
        let mut e = engine(&input);
        e.run();
        let inverse = e.rules.inverse.clone().expect("has an inverse");
        let id = |c: &str| {
            let c = format!("http://rustdl.test/{c}");
            input.vocabulary.class_id(&c).expect("declared").index()
        };
        let found = round(&e, &inverse, ContextLimits::of(100), None);
        found.subsumers.contains(&(id(sub), id(sup)))
    }

    #[test]
    fn a_context_pushes_again_what_its_class_learns_later() {
        // T gains B late, from below its w-edge. Only then does (T, D), the r-successor of A,
        // tell its own u-successor C2 as well as C1.
        let c = Closure::of(
            "InverseObjectProperties(:r :s) InverseObjectProperties(:q :p)\n\
             InverseObjectProperties(:u :v)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:w :U)) SubClassOf(:U ObjectSomeValuesFrom(:q :W))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :U) :K1)\n\
             SubClassOf(ObjectIntersectionOf(:W :K1) :K3)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :K3) :K2)\n\
             SubClassOf(ObjectSomeValuesFrom(:w :K2) :B)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:u :V)) SubClassOf(ObjectSomeValuesFrom(:v :D) :C1)\n\
             SubClassOf(ObjectSomeValuesFrom(:v :B) :C2)\n\
             SubClassOf(ObjectIntersectionOf(:V :C1 :C2) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:u :E) :G)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :G) :F)",
        );
        assert!(c.has("A", "F") && !c.has("T", "G"));
    }

    #[test]
    fn a_conjunction_only_a_class_wants() {
        // The successor has to be in D for the unnamed `∃r.D`, and only A is in N.
        let body = format!(
            "{INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:A :N)\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(ObjectIntersectionOf(:N ObjectSomeValuesFrom(:r :D)) :H)"
        );
        assert!(in_one_round(&body, "A", "H"));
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
            let found = round(&e, &inverse, ContextLimits::of(1000), None);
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
    fn a_count_that_grows_starts_another_round() {
        // C ⊑ F is found by contexts, U ⊑ G from it by the engine only.
        let c = Closure::of(&format!(
            "{INV}SubClassOf(:C ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :C) :D)\n\
             SubClassOf(ObjectIntersectionOf(:T :D) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
             SubClassOf(:U ObjectMinCardinality(2 :q :C))\n\
             SubClassOf(ObjectMinCardinality(2 :q :F) :G)\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r :U))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :B)\n\
             SubClassOf(ObjectIntersectionOf(:B :G) :V)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :V) :K)"
        ));
        assert!(c.has("C", "F") && c.has("U", "G") && c.has("A", "K"));
        assert!(!c.has("U", "V"));
    }

    #[test]
    fn two_edges_into_each_other_are_both_kept() {
        // Each edge would do for the other's marker, but not both can be left out.
        let c = Closure::of(
            "InverseObjectProperties(:r :s) SymmetricObjectProperty(:r)\n\
             SubClassOf(:A ObjectAllValuesFrom(:r ObjectSomeValuesFrom(:r :C)))\n\
             SubClassOf(:C :D) SubClassOf(:B :E) SubClassOf(ObjectSomeValuesFrom(:s :E) :C)\n\
             EquivalentClasses(:A ObjectIntersectionOf(:F ObjectSomeValuesFrom(:r :A)))\n\
             EquivalentClasses(:B ObjectIntersectionOf(:D ObjectSomeValuesFrom(:r :D)))",
        );
        assert!(c.has("A", "C") && c.has("A", "B") && !c.has("D", "C"));
    }

    #[test]
    fn a_class_answers_for_an_edge_only_its_contexts_have() {
        // As in `a_context_pushes_again_what_its_class_learns_later`, but T has no u-edge itself: (T, D) has. What T pushes over it must still
        // include the B that T gains late.
        let c = Closure::of(&format!(
            "InverseObjectProperties(:q :p) InverseObjectProperties(:u :v)\n\
             {INV}SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
             SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
             SubClassOf(:T ObjectSomeValuesFrom(:w :U)) SubClassOf(:U ObjectSomeValuesFrom(:q :W))\n\
             SubClassOf(ObjectSomeValuesFrom(:p :U) :K1)\n\
             SubClassOf(ObjectIntersectionOf(:W :K1) :K3)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :K3) :K2)\n\
             SubClassOf(ObjectSomeValuesFrom(:w :K2) :B)\n\
             SubClassOf(:D ObjectSomeValuesFrom(:u :V)) SubClassOf(ObjectSomeValuesFrom(:v :D) :C1)\n\
             SubClassOf(ObjectSomeValuesFrom(:v :B) :C2)\n\
             SubClassOf(ObjectIntersectionOf(:V :C1 :C2) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:u :E) :G)\n\
             SubClassOf(ObjectSomeValuesFrom(:r :G) :F)"
        ));
        assert!(c.has("A", "F") && !c.has("T", "G"));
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
        let all = round(&e, &inverse, ContextLimits::of(100), None);
        assert!(!all.cut && !all.late);
        let mut sizes = Vec::new();
        for max in 0..all.contexts {
            let some = round(&e, &inverse, ContextLimits::of(max), None);
            assert!(some.cut);
            assert!(some.subsumers.iter().all(|s| all.subsumers.contains(s)));
            sizes.push(some.subsumers.len());
        }
        assert!(sizes.iter().any(|&n| 0 < n && n < all.subsumers.len()));
        let over = InverseDeadline::enter(Some(Instant::now()));
        e.run_inverse();
        drop(over);
        assert!(e.subsumers.inverse_late(), "the deadline is over");
        assert!(!e.subsumers.inverse_cut());
        // After such a cut, the next ones in the same time do not even prepare for it.
        let prepared = || {
            !engine(&input)
                .rules
                .inverse
                .expect("has one")
                .triggers
                .is_empty()
        };
        let hour = std::time::Duration::from_secs(3600);
        let outer = InverseDeadline::enter(Some(Instant::now() + hour));
        assert!(prepared());
        let over = InverseDeadline::enter(Some(Instant::now()));
        assert!(!prepared());
        let mut e = engine(&input);
        e.run();
        e.run_inverse();
        assert!(e.subsumers.inverse_late());
        // That a short time inside a longer one is over says nothing about the longer one.
        drop(over);
        assert!(prepared());
        let mut e = engine(&input);
        e.run();
        e.run_inverse();
        assert!(!e.subsumers.inverse_late());
        // Not so if an inner call set the same deadline again, or the longer one was spent before.
        let same = InverseDeadline::enter(INVERSE_DEADLINE.get().map(|(d, _)| d));
        INVERSE_SPENT.set(true);
        drop(same);
        assert!(!prepared());
        drop(InverseDeadline::enter(Some(Instant::now())));
        assert!(!prepared());
        drop(outer);
        assert!(prepared());
        // Irregular chains nest without end.
        let input = ontology(&format!(
            "{INV}SubObjectPropertyOf(ObjectPropertyChain(:q :r :q) :r)\n{ROUND_TRIP}\
             SubClassOf(:B ObjectSomeValuesFrom(:q :T))"
        ));
        let mut e = engine(&input);
        e.run();
        e.run_inverse();
        assert!(e.subsumers.inverse_cut());
    }

    /// Chains get classes only if each of their roles can have an edge.
    #[test]
    fn chains_that_cannot_occur_are_left_out() {
        const CHAIN: &str = "SubObjectPropertyOf(ObjectPropertyChain(:q :t) :r)";
        let body = |chain: &str, edges: &str| {
            format!(
                "{INV}{chain} SubClassOf(:A ObjectSomeValuesFrom(:r :T))
                 SubClassOf(ObjectSomeValuesFrom(:r :E) :F) {edges}"
            )
        };
        let added = |edges: &str| {
            let classes = |chain| engine(&ontology(&body(chain, edges))).num_total_classes;
            classes(CHAIN) - classes("")
        };
        let q = "SubClassOf(:B ObjectSomeValuesFrom(:q :T))";
        assert_eq!((added(""), added(q)), (0, 0));
        // An edge can also come from a subrole, an inverse, the ABox, a loop or another chain.
        for t in [
            "SubClassOf(:T ObjectSomeValuesFrom(:t :E))",
            "SubObjectPropertyOf(:u :t) SubClassOf(:T ObjectSomeValuesFrom(:u :E))",
            "InverseObjectProperties(:t :u) SubClassOf(:T ObjectSomeValuesFrom(:u :E))",
            "ObjectPropertyAssertion(:t :a :b)",
            "SubClassOf(:T ObjectHasSelf(:t))",
            "ReflexiveObjectProperty(:t)",
            "SubObjectPropertyOf(ObjectPropertyChain(:u :u) :t)
             SubClassOf(:T ObjectSomeValuesFrom(:u :E))",
        ] {
            assert!(added(&format!("{q} {t}")) > 0, "{t}");
        }
        let two = "SubClassOf(:T ObjectSomeValuesFrom(:t :E))";
        assert!(Closure::of(&body(CHAIN, &format!("{q} {two}"))).has("B", "F"));
    }

    /// `r∘q∘r ⊑ r` is irregular, but a chain with `r` at both ends is not transitivity.
    /// (The conversion splits it into two chains of two.)
    #[test]
    fn a_chain_of_three_is_not_transitivity() {
        let body = |chain: &str| {
            format!(
                "{INV}{chain}\n\
                 SubClassOf(:A ObjectSomeValuesFrom(:r :T))\n\
                 SubClassOf(ObjectSomeValuesFrom(:s :A) :D)\n\
                 SubClassOf(ObjectIntersectionOf(:T :D) ObjectSomeValuesFrom(:r :U))\n\
                 SubClassOf(:B ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:q :T)))\n\
                 SubClassOf(:T ObjectSomeValuesFrom(:r :V))\n\
                 SubClassOf(:V :K) SubClassOf(:U :K)\n\
                 SubClassOf(ObjectSomeValuesFrom(:r :K) :F)"
            )
        };
        let c = Closure::of(&body("TransitiveObjectProperty(:r)"));
        assert!(c.has("A", "F") && c.has("T", "F"));
        let input = ontology(&body(
            "SubObjectPropertyOf(ObjectPropertyChain(:r :q :r) :r)",
        ));
        let mut e = engine(&input);
        e.run();
        e.run_inverse();
        let c = Closure(input.vocabulary, e.subsumers);
        assert!(c.has("B", "F") && !c.has("A", "F"));
    }

    /// `C ⊑ ∃r.Self` and `∃σ.G ⊑ H` with `r ⊑ σ` or `r ⊑ σ⁻`.
    #[test]
    fn a_self_loop_is_an_edge_of_the_roles_above_it() {
        let c = Closure::of(&format!(
            "{INV}SubObjectPropertyOf(:q :r)\n\
             SubClassOf(:A ObjectHasSelf(:q)) SubClassOf(:B ObjectHasSelf(:r))\n\
             EquivalentClasses(:C ObjectHasSelf(:t)) SubClassOf(:A :T) SubClassOf(:B :T)\n\
             SubClassOf(:C :T) SubClassOf(ObjectSomeValuesFrom(:s :T) :D)\n\
             SubClassOf(ObjectSomeValuesFrom(:q :T) :E)\n\
             SubClassOf(ObjectSomeValuesFrom(:r owl:Thing) :F)"
        ));
        assert!(!c.has("B", "E"), "a loop on r is none on q");
        assert!(!c.has("C", "D") && !c.has("C", "E") && !c.has("C", "F"));
        assert!(!c.has("T", "D") && !c.has("T", "F"));
        for (sub, sup) in [("A", "D"), ("A", "E"), ("A", "F"), ("B", "D"), ("B", "F")] {
            assert!(c.has(sub, sup), "{sub} {sup}");
        }
        // A context that is given such a class.
        let c = Closure::of(&format!(
            "{INV}{ROUND_TRIP}SubClassOf(:E ObjectHasSelf(:q))\n\
             SubClassOf(ObjectSomeValuesFrom(:q :T) :K) SubClassOf(ObjectSomeValuesFrom(:r :K) :V)"
        ));
        assert!(c.has("A", "V") && !c.has("T", "K"));
    }

    /// Many of each: the rules made must not be their product.
    #[test]
    fn self_loops_take_a_rule_for_each_class_and_each_trigger() {
        let rules = |n: usize| {
            let mut body = String::from(INV);
            for i in 0..n {
                writeln!(body, "SubClassOf(:X{i} ObjectHasSelf(:r))").expect("a string");
                writeln!(body, "SubClassOf(ObjectSomeValuesFrom(:r :Y{i}) :Z{i})").expect("fits");
            }
            let e = engine(&ontology(&body));
            let inverse = e.rules.inverse.as_ref().expect("has one");
            assert!(!inverse.cut && !inverse.late);
            e.rules.conjunctive_triggers.len() + e.rules.atomic_subsumptions.len()
        };
        let (one, two) = (rules(50), rules(100));
        assert!(two <= 2 * one + 10, "{one} {two}");
    }

    /// What is written for pairs of members has a bound, and it tells.
    #[test]
    fn pairs_of_members_are_bounded() {
        let ontology = |n: usize| {
            let mut members = String::new();
            for i in 0..n {
                write!(members, "ObjectIntersectionOf(:X{i} :Y{i}) ").expect("a string");
            }
            ontology(&format!("{INV}{ROUND_TRIP}DisjointClasses({members})"))
        };
        for (n, cut) in [(20, false), (1_000, true)] {
            let source = ontology(n);
            assert_eq!(too_many_pairs(&source.axioms, &source.concepts), cut);
            let inverse = engine(&source).rules.inverse.expect("has one");
            assert_eq!(inverse.cut, cut);
        }
    }

    /// Both ways to thin out the edges of a class keep the same ones.
    #[test]
    fn many_edges_are_thinned_out_like_few() {
        let mut body = format!("{INV}SubObjectPropertyOf(:q :r)\n");
        body.push_str("EquivalentObjectProperties(:t :u) EquivalentClasses(:X1 :X2)\n");
        for i in 3..40 {
            writeln!(body, "SubClassOf(:X{i} :X{})", i / 3).expect("a string");
        }
        for i in 1..40 {
            for (k, r) in "rqut".chars().enumerate() {
                if (i * 7 + k * 5) % 3 != 0 {
                    writeln!(body, "SubClassOf(:A ObjectSomeValuesFrom(:{r} :X{i}))")
                        .expect("a string");
                }
            }
        }
        let input = ontology(&body);
        let mut e = engine(&input);
        e.run();
        let inverse = e.rules.inverse.clone().expect("has one");
        let round = Round::new(&e, &inverse, ContextLimits::of(100), Clock::until(None));
        let a = input
            .vocabulary
            .class_id("http://rustdl.test/A")
            .expect("declared");
        let mut all: Vec<Edge> = Vec::new();
        for turn in 0..3 {
            let told = round.told[a.index() as usize].iter();
            all.extend(told.map(|&(role, target)| Edge {
                role,
                target,
                source: turn,
            }));
        }
        assert!(all.len() > 2 * FEW_EDGES);
        let mut kept: Vec<Edge> = Vec::new();
        for &e in &all {
            let covers = |f: &Edge, e: &Edge| {
                round.is_sub(f.role, e.role) && round.below(f.target, e.target)
            };
            if !kept.iter().any(|f| covers(f, &e)) {
                kept.retain(|f| !covers(&e, f));
                kept.push(e);
            }
        }
        let plain = |edges: &[Edge]| -> Vec<(u32, u32, u32)> {
            edges.iter().map(|e| (e.role, e.target, e.source)).collect()
        };
        assert!(1 < kept.len() && kept.len() < 60);
        assert_eq!(plain(&round.greatest(all)), plain(&kept));
    }

    /// The edges of one class are many small steps: they look at the time.
    #[test]
    fn the_edges_of_a_class_keep_to_the_deadline() {
        let mut body = String::from(INV);
        for i in 0..500 {
            writeln!(body, "SubClassOf(:A ObjectSomeValuesFrom(:r :X{i}))").expect("a string");
        }
        let input = ontology(&body);
        let mut e = engine(&input);
        e.run();
        let inverse = e.rules.inverse.clone().expect("has one");
        let a = input
            .vocabulary
            .class_id("http://rustdl.test/A")
            .expect("declared");
        let edges = |deadline| {
            let mut round =
                Round::new(&e, &inverse, ContextLimits::of(100), Clock::until(deadline));
            (round.edges(a.index()).len(), round.clock.late.get())
        };
        assert_eq!(edges(None), (500, false));
        assert_eq!(edges(Some(Instant::now())), (0, true));
    }

    #[test]
    fn nothing_to_do_without_inverses() {
        let input = ontology("SubClassOf(:A ObjectSomeValuesFrom(:r :T))");
        assert!(rewrite(&input).is_none());
        assert!(engine(&input).rules.inverse.is_none());
    }
}
