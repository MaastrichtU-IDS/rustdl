//! Told definition matching (#139): `A ⊑ X₁ ⊓ … ⊓ Xₙ`, `D ≡ X₁ ⊓ … ⊓ Xₙ`
//! ⟹ `A ⊑ D`, by interned identity of the conjuncts.
//!
//! The motivating case is two axioms in the PMD core ontology:
//! `SubClassOf(PMD_0010100, =1 RO_0002351.PMD_0020140)` and
//! `EquivalentClasses(PMD_0020210, =1 RO_0002351.PMD_0020140)`. The entailment
//! needs no reasoning beyond matching the two expressions, but `=1` is outside the
//! EL saturator's fragment, so it was left to a per-pair tableau probe — which
//! inside the full ontology does not finish in 120 s, and `classify` missed it plus
//! the two superclasses it implies. Emitting the atomic `A ⊑ D` closes all three.
//!
//! **Rule.** For a definition `D ≡ Y` with `Y` non-atomic and conjuncts `c(Y)`
//! (`Y` itself unless it is an `And`), derive `A ⊑ D` when every conjunct is
//! satisfied for `A`:
//! - let `known(A)` be the classes reached upward from `A` (including `A`) by
//!   told superclass edges and by atomic conjuncts asserted on a reached class
//!   (`SubClassOf(B, K ⊓ …)` or the `D ⊑ Y` direction of a definition),
//!   transitively (#180, `RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS`, default ON; `=0`
//!   restores the single hop: told superclasses of `A`, plus told superclasses of
//!   atomic conjuncts asserted on those);
//! - an atomic conjunct `K` is satisfied when `K ∈ known(A)`;
//! - a complex conjunct `k` is satisfied when some class in `known(A)` asserts
//!   `k`: `SubClassOf(B, k)`, `EquivalentClasses(B, k)`, or `k` is a conjunct of
//!   such an asserted `And` (with `=0`, only told superclasses of `A` are asked).
//!
//! Every edge followed is a NECESSARY direction, so `known(A)` holds only
//! entailed superclasses of `A`.
//!
//! **Sound by construction**: every step is a told subsumption or interned
//! syntactic identity, so each emitted axiom is entailed. It only adds atomic
//! `SubClassOf` axioms. Only definitions with at least one conjunct OUTSIDE EL
//! (anything but `⊤`, atomic, `⊓` and forward `∃` over such) are matched: when
//! every conjunct is EL, the EL saturator already derives the edge from the EL
//! part of the ontology. Without that filter the pass cost tens of seconds on
//! large EL ontologies (the PRO-derived ORE members, each with ~30,000 EL
//! definitions) and found nothing the saturator does not. With no qualifying
//! definition the told tables are never built: the pass is one walk over the
//! axioms.
//!
//! Candidates visited per round are capped at [`MAX_CHECKS`]; like the round cap,
//! stopping early only loses derivations.
//!
//! Runs to a fixpoint (each new edge can enable another match), capped at
//! [`MAX_ROUNDS`]; stopping early only loses derivations.
//!
//! `RUSTDL_TOLD_DEFINITION_MATCH` — **default ON**, `=0` disables.

use crate::ir::{ClassId, ConceptExpr, ConceptId, ConceptPool};
use crate::ontology::{Axiom, InternalOntology};
use crate::told::build_told_tables;
use std::collections::{HashMap, HashSet};

/// Rounds of the fixpoint before giving up (sound either way).
pub const MAX_ROUNDS: usize = 8;

/// Candidates visited per round before giving up on the round (sound either way).
pub const MAX_CHECKS: usize = 2_000_000;

/// See the module doc. Default ON; `RUSTDL_TOLD_DEFINITION_MATCH=0` disables.
#[must_use]
pub fn told_definition_match_enabled() -> bool {
    std::env::var_os("RUSTDL_TOLD_DEFINITION_MATCH").is_none_or(|v| v != "0")
}

fn atomic(cid: ConceptId, pool: &ConceptPool) -> Option<ClassId> {
    match pool.get(cid) {
        ConceptExpr::Atomic(c) => Some(*c),
        _ => None,
    }
}

/// `⊤`, atomic, `⊓` and forward `∃` over such: what the EL saturator handles.
fn is_el(cid: ConceptId, pool: &ConceptPool) -> bool {
    crate::nesting::deep(|| match pool.get(cid) {
        ConceptExpr::Top | ConceptExpr::Atomic(_) => true,
        ConceptExpr::And(ops) => ops.iter().all(|&op| is_el(op, pool)),
        ConceptExpr::Some(role, body) => !role.is_inverse() && is_el(*body, pool),
        _ => false,
    })
}

/// #603: the atomic members of the union `u`, or `None` if `u` is not a union or a
/// member is not atomic (`disjunction_existential` requires them all atomic).
fn atomic_members(u: ConceptId, pool: &ConceptPool) -> Option<Vec<ClassId>> {
    let ConceptExpr::Or(members) = pool.get(u) else {
        return None;
    };
    members.iter().map(|&m| atomic(m, pool)).collect()
}

/// The conjuncts of `cid`: its operands if it is an `And`, else itself.
fn conjuncts(cid: ConceptId, pool: &ConceptPool) -> Vec<ConceptId> {
    match pool.get(cid) {
        ConceptExpr::And(cs) => cs.to_vec(),
        _ => vec![cid],
    }
}

/// #180: close a candidate's known superclasses over asserted atomic conjuncts,
/// not just one hop. Default ON; `RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS=0` restores
/// the single hop.
#[must_use]
pub fn told_match_conjunct_supers_enabled() -> bool {
    std::env::var_os("RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS").is_none_or(|v| v != "0")
}

/// A definition `D ≡ Y` split into its atomic and complex conjuncts.
struct Definition {
    class: ClassId,
    atoms: Vec<ClassId>,
    complex: Vec<ConceptId>,
}

/// Appends every derivable `A ⊑ D` as an atomic `SubClassOf`. Returns how many
/// axioms were added.
pub fn derive_told_definition_matches(onto: &mut InternalOntology) -> usize {
    if !told_definition_match_enabled() {
        return 0;
    }
    let n = onto.vocabulary.num_classes();
    let mut added = 0;
    for _ in 0..MAX_ROUNDS {
        let pool = &onto.concepts;

        // What each class asserts directly: complex conjuncts, atomic conjuncts.
        let mut asserted: Vec<HashSet<ConceptId>> = vec![HashSet::new(); n];
        let mut asserted_atoms: Vec<Vec<ClassId>> = vec![Vec::new(); n];
        let mut defs: Vec<Definition> = Vec::new();
        let mut assert_on = |a: ClassId, sup: ConceptId| {
            for k in conjuncts(sup, pool) {
                match pool.get(k) {
                    ConceptExpr::Atomic(c) => asserted_atoms[a.index() as usize].push(*c),
                    ConceptExpr::Top => {}
                    _ => {
                        asserted[a.index() as usize].insert(k);
                    }
                }
            }
        };
        for ax in &onto.axioms {
            match ax {
                Axiom::SubClassOf { sub, sup } => {
                    if let Some(a) = atomic(*sub, pool)
                        && atomic(*sup, pool).is_none()
                    {
                        assert_on(a, *sup);
                    }
                }
                Axiom::EquivalentClasses(ids) => {
                    for &d in ids {
                        let Some(dc) = atomic(d, pool) else { continue };
                        for &y in ids {
                            if atomic(y, pool).is_some() {
                                continue;
                            }
                            assert_on(dc, y);
                            let (mut atoms, mut complex) = (Vec::new(), Vec::new());
                            for k in conjuncts(y, pool) {
                                match pool.get(k) {
                                    ConceptExpr::Atomic(c) => atoms.push(*c),
                                    ConceptExpr::Top => {}
                                    _ => complex.push(k),
                                }
                            }
                            if complex.iter().any(|&k| !is_el(k, pool))
                                && !matches!(pool.get(y), ConceptExpr::Bot)
                            {
                                defs.push(Definition {
                                    class: dc,
                                    atoms,
                                    complex,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        if defs.is_empty() {
            break;
        }
        let told = build_told_tables(onto);

        // Index: complex conjunct -> classes asserting it directly.
        let mut by_conjunct: HashMap<ConceptId, Vec<ClassId>> = HashMap::new();
        for (i, set) in asserted.iter().enumerate() {
            for &k in set {
                by_conjunct
                    .entry(k)
                    .or_default()
                    .push(ClassId::new(u32::try_from(i).unwrap_or(u32::MAX)));
            }
        }

        // The superclasses `A` is known to have: its told closure, plus (with
        // `RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS`) every atomic conjunct asserted on
        // any class reached, closed again. Each step is a told subsumption or an
        // asserted `B ⊑ … ⊓ C ⊓ …`, so every member is entailed. Without the
        // closure only ONE asserted-conjunct hop is followed, and
        // `YeastCell ≡ Fungus ⊓ …`, `Fungus ≡ ∃… ⊓ Eukaryote`, `Eukaryote ⊑ Organism`
        // never reaches `Organism` (#180, the BakersYeastCell family). Candidates
        // are still enumerated through TOLD subclasses only, so a class linked to a
        // seed by an asserted conjunct is not visited.
        let close_conjuncts = told_match_conjunct_supers_enabled();
        let mut memo: HashMap<ClassId, (Vec<ClassId>, Vec<ClassId>)> = HashMap::new();
        // Returns (classes whose asserted complex conjuncts count for `a`,
        // atomic superclasses `a` is known to have). Both sorted.
        let mut known = |a: ClassId| -> (Vec<ClassId>, Vec<ClassId>) {
            if let Some(v) = memo.get(&a) {
                return v.clone();
            }
            let told_a = told.super_classes(a);
            let mut reached: HashSet<ClassId> = told_a.iter().copied().collect();
            if close_conjuncts {
                let mut queue: Vec<ClassId> = told_a.to_vec();
                while let Some(b) = queue.pop() {
                    for &c in &asserted_atoms[b.index() as usize] {
                        for &y in told.super_classes(c) {
                            if reached.insert(y) {
                                queue.push(y);
                            }
                        }
                    }
                }
            } else {
                for &b in told_a {
                    for &c in &asserted_atoms[b.index() as usize] {
                        reached.extend(told.super_classes(c).iter().copied());
                    }
                }
            }
            let mut atoms: Vec<ClassId> = reached.into_iter().collect();
            atoms.sort_unstable();
            let scope = if close_conjuncts {
                atoms.clone()
            } else {
                told_a.to_vec()
            };
            memo.insert(a, (scope.clone(), atoms.clone()));
            (scope, atoms)
        };

        let mut new_edges: Vec<(ClassId, ClassId)> = Vec::new();
        let mut seen: HashSet<(ClassId, ClassId)> = HashSet::new();
        let mut checks = 0usize;
        'defs: for def in &defs {
            // Seed candidates from the rarest complex conjunct.
            let Some(seeds) = def
                .complex
                .iter()
                .filter_map(|k| by_conjunct.get(k))
                .min_by_key(|v| v.len())
            else {
                continue;
            };
            if def.complex.iter().any(|k| !by_conjunct.contains_key(k)) {
                continue;
            }
            for &a0 in seeds {
                for &a in told.sub_classes(a0) {
                    checks += 1;
                    if checks > MAX_CHECKS {
                        break 'defs;
                    }
                    if a == def.class
                        || told.super_classes(a).binary_search(&def.class).is_ok()
                        || !seen.insert((a, def.class))
                    {
                        continue;
                    }
                    let (scope, atoms) = known(a);
                    if def.complex.iter().all(|&k| {
                        scope
                            .iter()
                            .any(|b| asserted[b.index() as usize].contains(&k))
                    }) && def.atoms.iter().all(|k| atoms.binary_search(k).is_ok())
                    {
                        new_edges.push((a, def.class));
                    }
                }
            }
        }
        if new_edges.is_empty() {
            break;
        }
        new_edges.sort_unstable();
        added += new_edges.len();
        for (a, d) in new_edges {
            let sub = onto.concepts.atomic(a);
            let sup = onto.concepts.atomic(d);
            onto.axioms.push(Axiom::SubClassOf { sub, sup });
        }
    }
    added
}

/// #603: the told-definition match for ONE pair, with the axioms it used, so a surface
/// that cites source axioms (`prove --json`) can cite the premises of an `A ⊑ D` this
/// pass emitted instead of the derived edge itself.
///
/// It replays the pass's rule over an edge index built once from the FINAL axiom list,
/// each edge carrying the index of the axiom behind it:
/// - told edges `a → b`: `SubClassOf(a, b)`, `EquivalentClasses` among atomic operands,
///   `DisjointUnion` member → class (as [`build_told_tables`]), and an atomic member of a
///   union a class is defined as (`EquivalentClasses(b, a ⊔ …)`: `a ⊑ a ⊔ … ⊑ b`);
/// - asserted-conjunct edges `b → k` for an atomic conjunct `k` of `b`'s non-atomic
///   super (`SubClassOf(b, …)`, or the `b ⊑ y` direction of `EquivalentClasses(b, y)`),
///   followed only under [`told_match_conjunct_supers_enabled`] (default on). With it off
///   the pass still follows one such hop and this replay none, so those edges stay
///   derived: a miss, never a wrong citation;
/// - for a complex conjunct `k`, the classes asserting it and the axiom that does;
/// - (#603) for each class, the unions it asserts (a `D₁ ⊔ … ⊔ Dₙ` conjunct of its super
///   or of a definition): `disjunction_existential`'s common subsumer `b ⊑ e` holds when
///   every `Dᵢ` reaches `e`, by cases.
///
/// Every edge is a necessary direction, so ANY premise set it returns entails `a ⊑ d`,
/// whichever path the pass itself took. The caller decides which axioms may be used
/// (`eligible`): the edge being explained must not be, or it explains itself.
pub struct MatchIndex {
    told: HashMap<ClassId, Vec<(ClassId, usize)>>,
    conj: HashMap<ClassId, Vec<(ClassId, usize)>>,
    asserted_by: HashMap<ConceptId, Vec<(ClassId, usize)>>,
    defs: HashMap<ClassId, Vec<(usize, ConceptId)>>,
    /// #603: `b` asserts the union `u` (an `Or` conjunct) in axiom `i`.
    unions: HashMap<ClassId, Vec<(ConceptId, usize)>>,
    close_conjuncts: bool,
}

impl MatchIndex {
    /// One pass over `onto.axioms`.
    #[must_use]
    pub fn build(onto: &InternalOntology) -> Self {
        let pool = &onto.concepts;
        let mut ix = Self {
            told: HashMap::new(),
            conj: HashMap::new(),
            asserted_by: HashMap::new(),
            defs: HashMap::new(),
            unions: HashMap::new(),
            close_conjuncts: told_match_conjunct_supers_enabled(),
        };
        let assert_on = |ix: &mut Self, b: ClassId, sup: ConceptId, i: usize| {
            for k in conjuncts(sup, pool) {
                match pool.get(k) {
                    ConceptExpr::Atomic(c) => ix.conj.entry(b).or_default().push((*c, i)),
                    ConceptExpr::Top => {}
                    ConceptExpr::Or(_) => {
                        ix.unions.entry(b).or_default().push((k, i));
                        ix.asserted_by.entry(k).or_default().push((b, i));
                    }
                    _ => ix.asserted_by.entry(k).or_default().push((b, i)),
                }
            }
        };
        for (i, ax) in onto.axioms.iter().enumerate() {
            match ax {
                Axiom::SubClassOf { sub, sup } => {
                    let Some(a) = atomic(*sub, pool) else {
                        continue;
                    };
                    match atomic(*sup, pool) {
                        Some(b) => ix.told.entry(a).or_default().push((b, i)),
                        None => assert_on(&mut ix, a, *sup, i),
                    }
                }
                Axiom::EquivalentClasses(ids) => {
                    let atoms: Vec<ClassId> = ids.iter().filter_map(|&c| atomic(c, pool)).collect();
                    for &x in &atoms {
                        for &y in &atoms {
                            if x != y {
                                ix.told.entry(x).or_default().push((y, i));
                            }
                        }
                    }
                    for &d in &atoms {
                        for &y in ids {
                            if atomic(y, pool).is_some() {
                                continue;
                            }
                            if let ConceptExpr::Or(members) = pool.get(y) {
                                for &m in members {
                                    if let Some(m) = atomic(m, pool) {
                                        ix.told.entry(m).or_default().push((d, i));
                                    }
                                }
                            }
                            assert_on(&mut ix, d, y, i);
                            if conjuncts(y, pool).iter().any(|&k| !is_el(k, pool))
                                && !matches!(pool.get(y), ConceptExpr::Bot)
                            {
                                ix.defs.entry(d).or_default().push((i, y));
                            }
                        }
                    }
                }
                Axiom::DisjointUnion { class, members } => {
                    for &m in members {
                        if let Some(m) = atomic(m, pool) {
                            ix.told.entry(m).or_default().push((*class, i));
                        }
                    }
                }
                _ => {}
            }
        }
        ix
    }

    /// Indices of axioms that together give `a ⊑ d` by the pass's rule, using only
    /// axioms `eligible` admits; `None` when no such set is found.
    #[must_use]
    pub fn premises(
        &self,
        onto: &InternalOntology,
        a: ClassId,
        d: ClassId,
        eligible: &dyn Fn(usize) -> bool,
    ) -> Option<Vec<usize>> {
        let pool = &onto.concepts;
        let parent = self.reach(a, eligible);
        let path = |mut c: ClassId, out: &mut Vec<usize>| {
            while let Some(Some((p, i))) = parent.get(&c) {
                out.push(*i);
                c = *p;
            }
        };
        // A told path already gives `a ⊑ d` (e.g. an edge another pass derived from a
        // union definition): cite the path.
        if d != a && parent.contains_key(&d) {
            let mut out = Vec::new();
            path(d, &mut out);
            out.sort_unstable();
            out.dedup();
            return Some(out);
        }
        'defs: for &(di, y) in self.defs.get(&d).into_iter().flatten() {
            if !eligible(di) {
                continue;
            }
            let mut out = vec![di];
            for k in conjuncts(y, pool) {
                match pool.get(k) {
                    ConceptExpr::Top => {}
                    ConceptExpr::Atomic(c) => {
                        if !parent.contains_key(c) {
                            continue 'defs;
                        }
                        path(*c, &mut out);
                    }
                    _ => {
                        let Some(&(b, i)) = self
                            .asserted_by
                            .get(&k)
                            .into_iter()
                            .flatten()
                            .find(|&&(b, i)| eligible(i) && parent.contains_key(&b))
                        else {
                            continue 'defs;
                        };
                        out.push(i);
                        path(b, &mut out);
                    }
                }
            }
            out.sort_unstable();
            out.dedup();
            return Some(out);
        }
        self.union_premises(pool, &parent, d, eligible)
    }

    /// BFS from `a` (reflexive) over the told and (when enabled) asserted-conjunct edges
    /// `eligible` admits: the parent edge `(class, axiom)` of each reached class.
    fn reach(
        &self,
        a: ClassId,
        eligible: &dyn Fn(usize) -> bool,
    ) -> HashMap<ClassId, Option<(ClassId, usize)>> {
        let mut parent: HashMap<ClassId, Option<(ClassId, usize)>> = HashMap::new();
        parent.insert(a, None);
        let mut queue = std::collections::VecDeque::from([a]);
        while let Some(b) = queue.pop_front() {
            let told = self.told.get(&b).into_iter().flatten();
            let conj = self
                .conj
                .get(&b)
                .into_iter()
                .flatten()
                .filter(|_| self.close_conjuncts);
            for &(c, i) in told.chain(conj) {
                if eligible(i) && !parent.contains_key(&c) {
                    parent.insert(c, Some((b, i)));
                    queue.push_back(c);
                }
            }
        }
        parent
    }

    /// #603: `disjunction_existential`'s common subsumer, replayed. Some class `b` that
    /// `a` reaches asserts a union `D₁ ⊔ … ⊔ Dₙ` of atomic members, and every `Dᵢ`
    /// reaches `d`: then `a ⊑ b ⊑ ⊔Dᵢ ⊑ d` by cases. The premises are the path to `b`,
    /// the axiom asserting the union, and each member's path to `d`, all through edges
    /// `eligible` admits. `None` when no such union is found.
    fn union_premises(
        &self,
        pool: &ConceptPool,
        parent: &HashMap<ClassId, Option<(ClassId, usize)>>,
        d: ClassId,
        eligible: &dyn Fn(usize) -> bool,
    ) -> Option<Vec<usize>> {
        let path = |parent: &HashMap<ClassId, Option<(ClassId, usize)>>,
                    mut c: ClassId,
                    out: &mut Vec<usize>| {
            while let Some(Some((p, i))) = parent.get(&c) {
                out.push(*i);
                c = *p;
            }
        };
        // Deterministic order: the reached classes sorted.
        let mut reached: Vec<ClassId> = parent.keys().copied().collect();
        reached.sort_unstable();
        for b in reached {
            'unions: for &(u, i) in self.unions.get(&b).into_iter().flatten() {
                if !eligible(i) {
                    continue;
                }
                let Some(members) = atomic_members(u, pool) else {
                    continue;
                };
                let mut out = vec![i];
                path(parent, b, &mut out);
                for m in members {
                    let from_m = self.reach(m, eligible);
                    if !from_m.contains_key(&d) {
                        continue 'unions;
                    }
                    path(&from_m, d, &mut out);
                }
                out.sort_unstable();
                out.dedup();
                return Some(out);
            }
        }
        None
    }
}
