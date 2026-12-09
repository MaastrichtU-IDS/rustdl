//! #671 PR 2: tests for the rewrite.
//!
//! - **Finite models (the false-positive guard).** For a random regular `RBox`, one random
//!   axiom and random finite interpretations closed under the `RBox`: the interpretation
//!   satisfies the original exactly when its extension by the fresh names' intended meanings
//!   satisfies the encoding. So every model of the original extends to a model of the
//!   encoding, and the encoding entails nothing new about the original vocabulary.
//! - **Structure and contract (the miss guard).** Every fresh name has exactly its side
//!   axioms (one per transition and final state; `Y`'s back run; `Z`'s two halves), and no
//!   `∀` over a non-simple role is left in a positive position outside a state transition.
//! - **Canaries** for each position, domain and range, the id contract and the probes.
// Test indices are small, and the model checker reads best with single-letter names.
#![allow(
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    clippy::needless_range_loop,
    clippy::unwrap_used
)]

use std::collections::HashMap;

use proptest::prelude::*;

use super::*;
use crate::nonsimple::tests::{RAx, analyse, build_rbox, rax};
use crate::ontology::SubRolePath;

fn enc(body: &str) -> (InternalOntology, Encoded<'static>) {
    let (o, a) = analyse(body);
    let e = encode_with(o.clone(), a);
    (o, e)
}

fn class(o: &InternalOntology, name: &str) -> ClassId {
    o.vocabulary
        .class_id(&format!("http://ex/#{name}"))
        .expect("class interned")
}

fn role_id(o: &InternalOntology, name: &str) -> RoleId {
    o.vocabulary
        .role_id(&format!("http://ex/#{name}"))
        .expect("role interned")
}

/// The id of an interned expression, without interning it.
fn lookup(pool: &ConceptPool, x: &ConceptExpr) -> Option<ConceptId> {
    pool.iter_with_ids()
        .find_map(|(c, y)| (y == x).then_some(c))
}

fn fresh_of(e: &Encoded<'_>, c: ConceptId) -> Option<Fresh> {
    match e.ontology().concepts.get(c) {
        ConceptExpr::Atomic(k) => e.fresh(*k),
        _ => None,
    }
}

/// The encoded axioms that are not declarations, in order.
fn body<'e>(e: &'e Encoded<'_>) -> Vec<&'e Axiom> {
    e.ontology()
        .axioms
        .iter()
        .filter(|a| {
            !matches!(
                a,
                Axiom::DeclareClass(_)
                    | Axiom::DeclareObjectProperty(_)
                    | Axiom::DeclareNamedIndividual(_)
            )
        })
        .collect()
}

fn ns(e: &Encoded<'_>, r: Role) -> bool {
    let a = e.analysis().expect("analysis");
    a.non_simple[a.components.of(r) as usize]
}

// ---------------------------------------------------------------------------------------
// Structure and contract.

/// Every fresh name has exactly the side axioms its meaning needs.
#[allow(clippy::too_many_lines)]
fn check_structure(e: &Encoded<'_>) -> Result<(), String> {
    let o = e.ontology();
    let a = e.analysis().expect("analysis");
    let mut by_sub: HashMap<ConceptId, Vec<ConceptId>> = HashMap::new();
    for ax in &o.axioms {
        if let Axiom::SubClassOf { sub, sup } = ax {
            by_sub.entry(*sub).or_default().push(*sup);
        }
    }
    let state = |comp: Comp, filler: ConceptId, st: u32| -> Option<ClassId> {
        (e.num_user_classes()..o.vocabulary.num_classes())
            .map(|k| ClassId::new(k as u32))
            .find(|&k| {
                e.fresh(k)
                    == Some(Fresh::State {
                        comp,
                        filler,
                        state: st,
                    })
            })
    };
    let atomic_of = |k: ClassId| lookup(&o.concepts, &ConceptExpr::Atomic(k));
    // `d ⊑ ∀comp⁻.target`: a back run from `d`, or (F3) from `d = ⊤` the letter rule, `⊤ ⊑
    // target` or a domain on every first letter.
    let back = |comp: Comp, d: ConceptId, target: ConceptId| -> bool {
        let ic = a.components.inverse(comp);
        let run = state(ic, target, a.automata[&ic].initial)
            .and_then(atomic_of)
            .is_some_and(|x0| by_sub.get(&d).is_some_and(|v| v.contains(&x0)));
        if run || *o.concepts.get(d) != ConceptExpr::Top {
            return run;
        }
        let nfa = &a.automata[&comp];
        if nfa.finals[nfa.initial as usize] {
            return by_sub.get(&d).is_some_and(|v| v.contains(&target));
        }
        let firsts: Vec<Comp> = letters(nfa, |p, _| p == nfa.initial);
        !firsts.is_empty()
            && firsts.iter().all(|&l| {
                o.axioms.iter().any(|ax| match ax {
                    Axiom::ObjectPropertyDomain { role, domain } => {
                        *domain == target && a.components.of(*role) == l
                    }
                    Axiom::ObjectPropertyRange { role, range } => {
                        *range == target && a.components.of(role.flip()) == l
                    }
                    _ => false,
                })
            })
    };
    for k in e.num_user_classes()..o.vocabulary.num_classes() {
        let k = ClassId::new(k as u32);
        let meaning = e
            .fresh(k)
            .ok_or("a class past the boundary has no meaning")?;
        let kc = atomic_of(k);
        let sups: Vec<ConceptId> = kc.and_then(|c| by_sub.get(&c).cloned()).unwrap_or_default();
        match meaning {
            Fresh::State {
                comp,
                filler,
                state: p,
            } => {
                let nfa = &a.automata[&comp];
                let mut want = 0;
                for &(p2, l, q) in &nfa.transitions {
                    if p2 != p {
                        continue;
                    }
                    want += 1;
                    let xq = state(comp, filler, q).ok_or("missing target state")?;
                    let ok = sups.iter().any(|&s| match o.concepts.get(s) {
                        ConceptExpr::All(r, d) => {
                            a.components.of(*r) == l
                                && *o.concepts.get(*d) == ConceptExpr::Atomic(xq)
                        }
                        _ => false,
                    });
                    if !ok {
                        return Err(format!("state {p} of {comp}: no transition on {l} to {q}"));
                    }
                }
                if nfa.finals[p as usize] {
                    want += 1;
                    if !sups.contains(&filler) {
                        return Err(format!("final state {p} of {comp}: no filler axiom"));
                    }
                }
                if sups.len() != want {
                    return Err(format!(
                        "state {p} of {comp}: {} axioms, want {want}",
                        sups.len()
                    ));
                }
            }
            Fresh::Exists { comp, filler } => {
                let y = kc.ok_or("Y never used")?;
                if !back(comp, filler, y) {
                    return Err(format!("Y over {comp}: no `filler ⊑ ∀R⁻.Y`"));
                }
            }
            Fresh::Exact { expr } => {
                let z = kc.ok_or("Z never used")?;
                match o.concepts.get(expr) {
                    ConceptExpr::Some(r, _) | ConceptExpr::Min(1, r, _) => {
                        let r = *r;
                        let fwd = sups.iter().any(|&s| match o.concepts.get(s) {
                            ConceptExpr::Some(r2, _) | ConceptExpr::Min(1, r2, _) => *r2 == r,
                            _ => false,
                        });
                        let ic = a.components.inverse(a.components.of(r));
                        let run = by_sub.values().any(|v| {
                            v.iter().any(|&s| {
                                matches!(fresh_of(e, s), Some(Fresh::State { comp, filler, state })
                                    if comp == ic && filler == z
                                        && state == a.automata[&ic].initial)
                            })
                        });
                        let top = lookup(&o.concepts, &ConceptExpr::Top);
                        let back = run || top.is_some_and(|t| back(a.components.of(r), t, z));
                        if !(fwd && back) {
                            return Err(format!("Z of ∃: forward {fwd}, back {back}"));
                        }
                    }
                    ConceptExpr::All(r, _) => {
                        let comp = a.components.of(*r);
                        let fwd = sups.iter().any(|&s| {
                            matches!(fresh_of(e, s), Some(Fresh::State { comp: c, state, .. })
                                if c == comp && state == a.automata[&comp].initial)
                        });
                        let back = lookup(&o.concepts, &ConceptExpr::Top)
                            .and_then(|t| by_sub.get(&t))
                            .is_some_and(|v| {
                                v.iter().any(|&s| match o.concepts.get(s) {
                                    ConceptExpr::Or(xs) => xs.contains(&z),
                                    _ => false,
                                })
                            });
                        if !(fwd && back) {
                            return Err(format!("Z of ∀: forward {fwd}, back {back}"));
                        }
                    }
                    other => return Err(format!("Z over {other:?}")),
                }
            }
            Fresh::ProbeMarker { .. } => {
                if !sups.is_empty() {
                    return Err("a probe marker has axioms".into());
                }
            }
        }
    }
    Ok(())
}

/// Whether `c` mentions a class the encoding added.
fn mentions_fresh(e: &Encoded<'_>, c: ConceptId) -> bool {
    match e.ontology().concepts.get(c).clone() {
        ConceptExpr::Atomic(k) => e.fresh(k).is_some(),
        ConceptExpr::Not(d)
        | ConceptExpr::Some(_, d)
        | ConceptExpr::All(_, d)
        | ConceptExpr::Min(_, _, d)
        | ConceptExpr::Max(_, _, d) => mentions_fresh(e, d),
        ConceptExpr::And(xs) | ConceptExpr::Or(xs) => xs.iter().any(|&x| mentions_fresh(e, x)),
        _ => false,
    }
}

/// The contract: in NNF, `∀` over a non-simple role only as a state transition, and no
/// negative `∃` / `≥1` over one. And the fresh names' polarity (the miss guard): a state
/// occurs only positively, except as the left side of its own family's axioms, and a `Y`
/// only negatively, except as a final state's filler. Their side axioms bound them in that
/// direction only, so a name used the other way would weaken the axiom.
fn check_contract(e: &Encoded<'_>) -> Result<(), String> {
    fn walk(e: &Encoded<'_>, c: ConceptId, pol: Pol) -> Result<(), String> {
        let pool = &e.ontology().concepts;
        match pool.get(c).clone() {
            ConceptExpr::Atomic(k) => match e.fresh(k) {
                Some(Fresh::State { .. }) if pol != Pol::Pos => Err(format!("a state at {pol:?}")),
                Some(Fresh::Exists { .. }) if pol != Pol::Neg => Err(format!("a Y at {pol:?}")),
                Some(Fresh::ProbeMarker { .. }) => Err("a probe marker outside its family".into()),
                _ => Ok(()),
            },
            ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Nominal(_)
            | ConceptExpr::SelfRestriction(_) => Ok(()),
            ConceptExpr::Not(d) => walk(e, d, pol.flip()),
            ConceptExpr::And(xs) | ConceptExpr::Or(xs) => {
                xs.iter().try_for_each(|&x| walk(e, x, pol))
            }
            ConceptExpr::All(r, d) => {
                if ns(e, r) && pol != Pol::Neg {
                    return Err(format!("∀ over a non-simple role at {pol:?}"));
                }
                walk(e, d, pol)
            }
            ConceptExpr::Some(r, d) | ConceptExpr::Min(_, r, d) => {
                if ns(e, r) && pol != Pol::Pos {
                    return Err(format!("∃ over a non-simple role at {pol:?}"));
                }
                // A negative `≥ n` with `n ≥ 2` is `≤ n-1` in NNF: the qualifier is read
                // both ways (Fable's review of #679, F1).
                match e.ontology().concepts.get(c) {
                    ConceptExpr::Min(n, ..) if *n >= 2 && pol == Pol::Neg => walk(e, d, Pol::Both),
                    _ => walk(e, d, pol),
                }
            }
            ConceptExpr::Max(_, _, d) => walk(e, d, Pol::Both),
        }
    }
    let pool = &e.ontology().concepts;
    // F3: the back run of a `Y` over `∃R.⊤` can be written on letters (`Domain(s, Y)`, or
    // `⊤ ⊑ Y` when `ε ∈ L(R)`): its one positive use. `check_structure` checks the letters.
    let top_y = |c: ConceptId| {
        matches!(fresh_of(e, c), Some(Fresh::Exists { filler, .. })
            if *pool.get(filler) == ConceptExpr::Top)
    };
    for ax in &e.ontology().axioms {
        match ax {
            Axiom::SubClassOf { sub, sup }
                if *pool.get(*sub) == ConceptExpr::Top && top_y(*sup) => {}
            Axiom::ObjectPropertyDomain { domain: c, .. }
            | Axiom::ObjectPropertyRange { range: c, .. }
                if top_y(*c) => {}
            Axiom::SubClassOf { sub, sup } => {
                if let Some(Fresh::State { comp, filler, .. }) = fresh_of(e, *sub) {
                    // A family axiom: a transition within the family, or the filler.
                    let own = |d: ConceptId| {
                        matches!(fresh_of(e, d), Some(Fresh::State { comp: c, filler: f, .. })
                            if c == comp && f == filler)
                    };
                    let ok = *sup == filler
                        || matches!(pool.get(*sup), ConceptExpr::All(_, d) if own(*d));
                    if !ok {
                        return Err("a state on a left side outside its family".into());
                    }
                    continue;
                }
                walk(e, *sub, Pol::Neg)?;
                walk(e, *sup, Pol::Pos)?;
            }
            Axiom::EquivalentClasses(cs) | Axiom::DisjointUnion { members: cs, .. } => {
                // #671 PR 5: a member that would need a name read both ways is split out, so
                // what stays an equivalence mentions no fresh name at all.
                if let Some(&c) = cs.iter().find(|&&c| mentions_fresh(e, c)) {
                    return Err(format!("an equivalence member with a fresh name: {c:?}"));
                }
                cs.iter().try_for_each(|&c| walk(e, c, Pol::Both))?;
            }
            Axiom::DisjointClasses(cs) => cs.iter().try_for_each(|&c| walk(e, c, Pol::Neg))?,
            Axiom::ObjectPropertyDomain { domain: c, .. }
            | Axiom::ObjectPropertyRange { range: c, .. }
            | Axiom::ClassAssertion { class: c, .. } => walk(e, *c, Pol::Pos)?,
            _ => {}
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------
// Finite models.

type Rel = Vec<Vec<bool>>;

struct Model {
    n: usize,
    atoms: HashMap<ClassId, Vec<bool>>,
    noms: Vec<usize>,
    roles: Vec<Rel>,
}

impl Model {
    fn rel(&self, r: Role) -> Rel {
        match r {
            Role::Named(id) => self.roles[id.index() as usize].clone(),
            Role::Inverse(id) => transpose(&self.roles[id.index() as usize]),
        }
    }

    /// Adds `rel` to `r`; whether anything changed.
    fn add(&mut self, r: Role, rel: &Rel) -> bool {
        let (id, inv) = (r.role_id().index() as usize, r.is_inverse());
        let mut changed = false;
        for x in 0..self.n {
            for y in 0..self.n {
                if rel[x][y] {
                    let (a, b) = if inv { (y, x) } else { (x, y) };
                    if !self.roles[id][a][b] {
                        self.roles[id][a][b] = true;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// The least extension closed under `o`'s `RBox`.
    fn close(&mut self, o: &InternalOntology) {
        let n = self.n;
        loop {
            let mut changed = false;
            for ax in &o.axioms {
                match ax {
                    Axiom::SubObjectPropertyOf {
                        sub: SubRolePath::Role(s),
                        sup,
                    } => changed |= self.add(*sup, &self.rel(*s)),
                    Axiom::SubObjectPropertyOf {
                        sub: SubRolePath::Chain(parts),
                        sup,
                    } => {
                        let mut acc = self.rel(parts[0]);
                        for p in &parts[1..] {
                            acc = compose(&acc, &self.rel(*p));
                        }
                        changed |= self.add(*sup, &acc);
                    }
                    Axiom::EquivalentObjectProperties(rs) => {
                        for &x in rs {
                            for &y in rs {
                                changed |= self.add(x, &self.rel(y));
                            }
                        }
                    }
                    Axiom::InverseObjectProperties(x, y) => {
                        changed |= self.add(*x, &self.rel(y.flip()));
                        changed |= self.add(*y, &self.rel(x.flip()));
                    }
                    Axiom::SymmetricRole(r) => changed |= self.add(*r, &self.rel(r.flip())),
                    Axiom::TransitiveRole(r) => {
                        let rr = self.rel(*r);
                        changed |= self.add(*r, &compose(&rr, &rr));
                    }
                    Axiom::ReflexiveRole(r) => {
                        let id: Rel = (0..n).map(|x| (0..n).map(|y| x == y).collect()).collect();
                        changed |= self.add(*r, &id);
                    }
                    _ => {}
                }
            }
            if !changed {
                break;
            }
        }
    }
}

fn transpose(r: &Rel) -> Rel {
    (0..r.len())
        .map(|x| (0..r.len()).map(|y| r[y][x]).collect())
        .collect()
}

fn compose(a: &Rel, b: &Rel) -> Rel {
    let n = a.len();
    (0..n)
        .map(|x| (0..n).map(|z| (0..n).any(|y| a[x][y] && b[y][z])).collect())
        .collect()
}

/// Concept extensions in a model; fresh names (when `e` is given) by their intended meaning.
struct Eval<'a> {
    o: &'a InternalOntology,
    e: Option<&'a Encoded<'a>>,
    m: &'a Model,
    memo: HashMap<ConceptId, Vec<bool>>,
}

impl<'a> Eval<'a> {
    fn new(o: &'a InternalOntology, e: Option<&'a Encoded<'a>>, m: &'a Model) -> Self {
        Self {
            o,
            e,
            m,
            memo: HashMap::new(),
        }
    }

    fn ext(&mut self, c: ConceptId) -> Vec<bool> {
        if let Some(v) = self.memo.get(&c) {
            return v.clone();
        }
        let n = self.m.n;
        let count = |rel: &Rel, d: &[bool], x: usize| (0..n).filter(|&y| rel[x][y] && d[y]).count();
        let v: Vec<bool> = match self.o.concepts.get(c).clone() {
            ConceptExpr::Top => vec![true; n],
            ConceptExpr::Bot => vec![false; n],
            ConceptExpr::Atomic(k) => match self.e.and_then(|e| e.fresh(k)) {
                Some(f) => self.fresh_ext(f),
                None => self.m.atoms.get(&k).cloned().unwrap_or(vec![false; n]),
            },
            ConceptExpr::Nominal(i) => {
                let at = self.m.noms[i.index() as usize];
                (0..n).map(|x| x == at).collect()
            }
            ConceptExpr::SelfRestriction(r) => {
                let rel = self.m.rel(r);
                (0..n).map(|x| rel[x][x]).collect()
            }
            ConceptExpr::Not(d) => self.ext(d).iter().map(|b| !b).collect(),
            ConceptExpr::And(xs) => {
                let mut acc = vec![true; n];
                for &x in &*xs {
                    let v = self.ext(x);
                    acc.iter_mut().zip(v).for_each(|(a, b)| *a &= b);
                }
                acc
            }
            ConceptExpr::Or(xs) => {
                let mut acc = vec![false; n];
                for &x in &*xs {
                    let v = self.ext(x);
                    acc.iter_mut().zip(v).for_each(|(a, b)| *a |= b);
                }
                acc
            }
            ConceptExpr::Some(r, d) => {
                let (rel, d) = (self.m.rel(r), self.ext(d));
                (0..n).map(|x| count(&rel, &d, x) >= 1).collect()
            }
            ConceptExpr::All(r, d) => {
                let (rel, d) = (self.m.rel(r), self.ext(d));
                (0..n).map(|x| (0..n).all(|y| !rel[x][y] || d[y])).collect()
            }
            ConceptExpr::Min(k, r, d) => {
                let (rel, d) = (self.m.rel(r), self.ext(d));
                (0..n).map(|x| count(&rel, &d, x) >= k as usize).collect()
            }
            ConceptExpr::Max(k, r, d) => {
                let (rel, d) = (self.m.rel(r), self.ext(d));
                (0..n).map(|x| count(&rel, &d, x) <= k as usize).collect()
            }
        };
        self.memo.insert(c, v.clone());
        v
    }

    /// The pairs a letter reads: every role whose component is below it.
    fn letter(&self, l: Comp) -> Rel {
        let a = self
            .e
            .expect("fresh names need the encoding")
            .analysis()
            .expect("analysis");
        let n = self.m.n;
        let mut out = vec![vec![false; n]; n];
        for i in 0..self.o.vocabulary.num_roles() {
            let rid = RoleId::new(i as u32);
            for r in [Role::Named(rid), Role::Inverse(rid)] {
                if a.sub_comp(a.components.of(r), l) {
                    let rel = self.m.rel(r);
                    for x in 0..n {
                        for y in 0..n {
                            out[x][y] |= rel[x][y];
                        }
                    }
                }
            }
        }
        out
    }

    fn fresh_ext(&mut self, f: Fresh) -> Vec<bool> {
        let n = self.m.n;
        match f {
            Fresh::State {
                comp,
                filler,
                state,
            } => {
                let nfa = self
                    .e
                    .expect("encoding")
                    .analysis()
                    .expect("analysis")
                    .automata[&comp]
                    .clone();
                let fill = self.ext(filler);
                let rels: HashMap<Comp, Rel> = nfa
                    .transitions
                    .iter()
                    .map(|&(_, l, _)| (l, self.letter(l)))
                    .collect();
                (0..n)
                    .map(|x| {
                        let mut seen = vec![vec![false; nfa.num_states as usize]; n];
                        let mut stack = vec![(x, state)];
                        seen[x][state as usize] = true;
                        while let Some((y, p)) = stack.pop() {
                            if nfa.finals[p as usize] && !fill[y] {
                                return false;
                            }
                            for &(p2, l, q) in &nfa.transitions {
                                if p2 != p {
                                    continue;
                                }
                                for z in 0..n {
                                    if rels[&l][y][z] && !seen[z][q as usize] {
                                        seen[z][q as usize] = true;
                                        stack.push((z, q));
                                    }
                                }
                            }
                        }
                        true
                    })
                    .collect()
            }
            Fresh::Exists { comp, filler } => {
                let (rel, d) = (self.letter(comp), self.ext(filler));
                (0..n).map(|x| (0..n).any(|y| rel[x][y] && d[y])).collect()
            }
            Fresh::Exact { expr } => self.ext(expr),
            Fresh::ProbeMarker { .. } => vec![false; n],
        }
    }

    fn holds(&mut self, ax: &Axiom) -> bool {
        let m = self.m;
        let n = m.n;
        let disjoint = |vs: &[Vec<bool>]| {
            (0..vs.len())
                .all(|i| (i + 1..vs.len()).all(|j| (0..n).all(|x| !(vs[i][x] && vs[j][x]))))
        };
        let at = |i: IndividualId| m.noms[i.index() as usize];
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                let (a, b) = (self.ext(*sub), self.ext(*sup));
                a.iter().zip(&b).all(|(x, y)| !x || *y)
            }
            Axiom::EquivalentClasses(cs) => {
                let vs: Vec<Vec<bool>> = cs.iter().map(|&c| self.ext(c)).collect();
                vs.windows(2).all(|w| w[0] == w[1])
            }
            Axiom::DisjointClasses(cs) => {
                let vs: Vec<Vec<bool>> = cs.iter().map(|&c| self.ext(c)).collect();
                disjoint(&vs)
            }
            Axiom::DisjointUnion { class, members } => {
                let kv = m.atoms.get(class).cloned().unwrap_or(vec![false; n]);
                let vs: Vec<Vec<bool>> = members.iter().map(|&c| self.ext(c)).collect();
                let union: Vec<bool> = (0..n).map(|x| vs.iter().any(|v| v[x])).collect();
                union == kv && disjoint(&vs)
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                let (rel, d) = (m.rel(*role), self.ext(*domain));
                (0..n).all(|x| (0..n).all(|y| !rel[x][y] || d[x]))
            }
            Axiom::ObjectPropertyRange { role, range } => {
                let (rel, d) = (m.rel(*role), self.ext(*range));
                (0..n).all(|x| (0..n).all(|y| !rel[x][y] || d[y]))
            }
            Axiom::ClassAssertion { class, individual } => self.ext(*class)[at(*individual)],
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => m.rel(*role)[at(*subject)][at(*object)],
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => !m.rel(*role)[at(*subject)][at(*object)],
            Axiom::SameIndividual(is) => is.windows(2).all(|w| at(w[0]) == at(w[1])),
            Axiom::DifferentIndividuals(is) => {
                (0..is.len()).all(|i| (i + 1..is.len()).all(|j| at(is[i]) != at(is[j])))
            }
            // The model is closed under the `RBox`, and the generator states no other role
            // axiom.
            _ => true,
        }
    }
}

#[derive(Clone, Debug)]
enum Cx {
    Top,
    Atom(u8),
    Nom(u8),
    Not(Box<Cx>),
    And(Box<Cx>, Box<Cx>),
    Or(Box<Cx>, Box<Cx>),
    Some(u8, bool, Box<Cx>),
    All(u8, bool, Box<Cx>),
    Min1(u8, bool, Box<Cx>),
    /// `≥ 2`: negative, its qualifier is a `≤` qualifier in NNF (Fable's review of #679, F1).
    Min2(u8, bool, Box<Cx>),
    Max(u32, u8, bool, Box<Cx>),
}

fn cx() -> impl Strategy<Value = Cx> {
    let leaf = prop_oneof![
        1 => Just(Cx::Top),
        3 => (0u8..3).prop_map(Cx::Atom),
        1 => (0u8..2).prop_map(Cx::Nom),
    ];
    leaf.prop_recursive(3, 12, 2, |inner| {
        prop_oneof![
            1 => inner.clone().prop_map(|c| Cx::Not(Box::new(c))),
            1 => (inner.clone(), inner.clone())
                .prop_map(|(a, b)| Cx::And(Box::new(a), Box::new(b))),
            1 => (inner.clone(), inner.clone())
                .prop_map(|(a, b)| Cx::Or(Box::new(a), Box::new(b))),
            3 => (0u8..4, any::<bool>(), inner.clone())
                .prop_map(|(r, i, c)| Cx::Some(r, i, Box::new(c))),
            3 => (0u8..4, any::<bool>(), inner.clone())
                .prop_map(|(r, i, c)| Cx::All(r, i, Box::new(c))),
            1 => (0u8..4, any::<bool>(), inner.clone())
                .prop_map(|(r, i, c)| Cx::Min1(r, i, Box::new(c))),
            1 => (0u8..4, any::<bool>(), inner.clone())
                .prop_map(|(r, i, c)| Cx::Min2(r, i, Box::new(c))),
            1 => (1u32..=2, 0u8..4, any::<bool>(), inner)
                .prop_map(|(k, r, i, c)| Cx::Max(k, r, i, Box::new(c))),
        ]
    })
}

#[derive(Clone, Debug)]
enum Tx {
    Sub(Cx, Cx),
    Equiv(Cx, Cx),
    /// n-ary (#671 PR 5): a split member is tied to a kept one, or all three form a cycle.
    Equiv3(Cx, Cx, Cx),
    Disj(Cx, Cx),
    Union(Cx, Cx),
    Dom(u8, bool, Cx),
    Rng(u8, bool, Cx),
    Assert(Cx, u8),
    Npa(u8, bool, u8, u8),
}

fn tx() -> impl Strategy<Value = Tx> {
    prop_oneof![
        4 => (cx(), cx()).prop_map(|(a, b)| Tx::Sub(a, b)),
        2 => (cx(), cx()).prop_map(|(a, b)| Tx::Equiv(a, b)),
        1 => (cx(), cx(), cx()).prop_map(|(a, b, c)| Tx::Equiv3(a, b, c)),
        1 => (cx(), cx()).prop_map(|(a, b)| Tx::Disj(a, b)),
        1 => (cx(), cx()).prop_map(|(a, b)| Tx::Union(a, b)),
        4 => (0u8..4, any::<bool>(), cx()).prop_map(|(r, i, c)| Tx::Dom(r, i, c)),
        4 => (0u8..4, any::<bool>(), cx()).prop_map(|(r, i, c)| Tx::Rng(r, i, c)),
        1 => (cx(), 0u8..2).prop_map(|(c, i)| Tx::Assert(c, i)),
        1 => (0u8..4, any::<bool>(), 0u8..2, 0u8..2)
            .prop_map(|(r, i, a, b)| Tx::Npa(r, i, a, b)),
    ]
}

struct Builder {
    o: InternalOntology,
    n: u8,
    atoms: Vec<ClassId>,
    inds: Vec<IndividualId>,
}

impl Builder {
    fn role(&self, r: u8, inv: bool) -> Role {
        let id = self
            .o
            .vocabulary
            .role_id(&format!("http://ex/#r{}", r % self.n))
            .expect("role");
        if inv {
            Role::Inverse(id)
        } else {
            Role::Named(id)
        }
    }

    fn concept(&mut self, c: &Cx) -> ConceptId {
        match c {
            Cx::Top => self.o.concepts.top(),
            Cx::Atom(k) => self.o.concepts.atomic(self.atoms[*k as usize]),
            Cx::Nom(i) => self.o.concepts.nominal(self.inds[*i as usize]),
            Cx::Not(d) => {
                let d = self.concept(d);
                self.o.concepts.not(d)
            }
            Cx::And(a, b) => {
                let (a, b) = (self.concept(a), self.concept(b));
                self.o.concepts.and([a, b])
            }
            Cx::Or(a, b) => {
                let (a, b) = (self.concept(a), self.concept(b));
                self.o.concepts.or([a, b])
            }
            Cx::Some(r, i, d) => {
                let (role, d) = (self.role(*r, *i), self.concept(d));
                self.o.concepts.some(role, d)
            }
            Cx::All(r, i, d) => {
                let (role, d) = (self.role(*r, *i), self.concept(d));
                self.o.concepts.all(role, d)
            }
            Cx::Min1(r, i, d) => {
                let (role, d) = (self.role(*r, *i), self.concept(d));
                self.o.concepts.min(1, role, d)
            }
            Cx::Min2(r, i, d) => {
                let (role, d) = (self.role(*r, *i), self.concept(d));
                self.o.concepts.min(2, role, d)
            }
            Cx::Max(k, r, i, d) => {
                let (role, d) = (self.role(*r, *i), self.concept(d));
                self.o.concepts.max(*k, role, d)
            }
        }
    }

    fn axiom(&mut self, t: &Tx) -> Axiom {
        match t {
            Tx::Sub(a, b) => Axiom::SubClassOf {
                sub: self.concept(a),
                sup: self.concept(b),
            },
            Tx::Equiv(a, b) => Axiom::EquivalentClasses(vec![self.concept(a), self.concept(b)]),
            Tx::Equiv3(a, b, c) => {
                Axiom::EquivalentClasses(vec![self.concept(a), self.concept(b), self.concept(c)])
            }
            Tx::Disj(a, b) => Axiom::DisjointClasses(vec![self.concept(a), self.concept(b)]),
            Tx::Union(a, b) => Axiom::DisjointUnion {
                class: self.atoms[3],
                members: vec![self.concept(a), self.concept(b)],
            },
            Tx::Dom(r, i, c) => Axiom::ObjectPropertyDomain {
                role: self.role(*r, *i),
                domain: self.concept(c),
            },
            Tx::Rng(r, i, c) => Axiom::ObjectPropertyRange {
                role: self.role(*r, *i),
                range: self.concept(c),
            },
            Tx::Assert(c, i) => Axiom::ClassAssertion {
                class: self.concept(c),
                individual: self.inds[*i as usize],
            },
            Tx::Npa(r, i, a, b) => Axiom::NegativeObjectPropertyAssertion {
                role: self.role(*r, *i),
                subject: self.inds[*a as usize],
                object: self.inds[*b as usize],
            },
        }
    }
}

fn keep_in(n: u8, axs: Vec<RAx>) -> Vec<RAx> {
    axs.into_iter()
        .filter(|a| match a {
            RAx::Sub(x, _, y, _) | RAx::Inv(x, y) | RAx::Equiv(x, y) => *x < n && *y < n,
            RAx::Sym(x) | RAx::Trans(x) | RAx::Refl(x) => *x < n,
            RAx::Chain(p, s) => *s < n && p.iter().all(|&(x, _)| x < n),
        })
        .collect()
}

type Opa = (u8, bool, u8, u8);

/// One generated case: the `RBox`, one axiom and up to two property assertions.
fn build_case(n: u8, rbox: &[RAx], t: &Tx, opas: &[Opa]) -> InternalOntology {
    let (o, _) = build_rbox(n, rbox);
    let mut b = Builder {
        o,
        n,
        atoms: Vec::new(),
        inds: Vec::new(),
    };
    b.atoms = (0..4)
        .map(|k| b.o.vocabulary.intern_class(&format!("http://ex/#A{k}")))
        .collect();
    b.inds = (0..2)
        .map(|k| {
            b.o.vocabulary
                .intern_individual(&format!("http://ex/#i{k}"))
        })
        .collect();
    let ax = b.axiom(t);
    b.o.axioms.push(ax);
    for &(r, i, s, ob) in opas {
        let ax = Axiom::ObjectPropertyAssertion {
            role: b.role(r, i),
            subject: b.inds[s as usize],
            object: b.inds[ob as usize],
        };
        b.o.axioms.push(ax);
    }
    b.o
}

type Bits = (Vec<bool>, Vec<usize>, Vec<bool>);

/// A model of domain size 3 from raw bits, closed under the `RBox`, with the property
/// assertions' edges in its base (so they hold).
fn model(o: &InternalOntology, bits: &Bits) -> Model {
    let n = 3;
    let (atom_bits, noms, role_bits) = bits;
    let atoms = (0..4)
        .map(|k| {
            let id = o
                .vocabulary
                .class_id(&format!("http://ex/#A{k}"))
                .expect("A");
            (id, atom_bits[k * n..(k + 1) * n].to_vec())
        })
        .collect();
    let roles = (0..o.vocabulary.num_roles())
        .map(|r| {
            (0..n)
                .map(|x| (0..n).map(|y| role_bits[(r * n + x) * n + y]).collect())
                .collect()
        })
        .collect();
    let mut m = Model {
        n,
        atoms,
        noms: noms.clone(),
        roles,
    };
    for ax in &o.axioms {
        if let Axiom::ObjectPropertyAssertion {
            role,
            subject,
            object,
        } = ax
        {
            let mut rel = vec![vec![false; n]; n];
            rel[noms[subject.index() as usize]][noms[object.index() as usize]] = true;
            m.add(*role, &rel);
        }
    }
    m.close(o);
    m
}

fn bits() -> impl Strategy<Value = Bits> {
    (
        prop::collection::vec(any::<bool>(), 12),
        prop::collection::vec(0usize..3, 2),
        prop::collection::vec(prop::bool::weighted(0.3), 36),
    )
}

proptest! {
    // About 30% of draws encode; the rest are rejected.
    #![proptest_config(ProptestConfig {
        cases: 1000,
        max_global_rejects: 20_000,
        ..ProptestConfig::default()
    })]

    /// The false-positive guard: a finite model of the `RBox` satisfies the original axiom
    /// exactly when its extension by the intended meanings satisfies the encoding. Also runs
    /// the structure and contract checks on every encoded case.
    #[test]
    fn intended_meanings_make_the_encoding_exact(
        n in 2u8..=4,
        rbox in prop::collection::vec(rax(4), 1..=5),
        t in tx(),
        opas in prop::collection::vec((0u8..4, any::<bool>(), 0u8..2, 0u8..2), 0..=2),
        models in prop::collection::vec(bits(), 6),
    ) {
        let rbox = keep_in(n, rbox);
        let o = build_case(n, &rbox, &t, &opas);
        let e = encode(o.clone());
        prop_assume!(e.marker() == Marker::Applied);
        if let Err(msg) = check_structure(&e) {
            prop_assert!(false, "structure: {}; {:?} {:?}", msg, rbox, t);
        }
        if let Err(msg) = check_contract(&e) {
            prop_assert!(false, "contract: {}; {:?} {:?}", msg, rbox, t);
        }
        for bits in &models {
            let m = model(&o, bits);
            let mut orig = Eval::new(&o, None, &m);
            let want = o.axioms.iter().all(|ax| orig.holds(ax));
            let mut ev = Eval::new(e.ontology(), Some(&e), &m);
            let failing: Vec<&Axiom> =
                e.ontology().axioms.iter().filter(|ax| !ev.holds(ax)).collect();
            prop_assert_eq!(
                want,
                failing.is_empty(),
                "original holds {}, encoded fails {:?}; rbox {:?}; axiom {:?}; opas {:?}",
                want, failing, rbox, t, opas
            );
        }
    }
}

/// The property test means something only if its cases reach every kind of fresh name and
/// both domain/range paths. Counted over 6,000 draws of the same generators.
///
/// The runner seeds from the OS (`Config::default()` is `RngSeed::Random`), so each run
/// counts a fresh sample. Since E2 (#671 PR 5) splits most both-polarity names away, `exact`
/// comes only from `≤` qualifiers (`Max`, negative `Min2`) and is the rarest counter. At the
/// old 2,000 draws it fell below 10 on 10 of 59 fixed seeds (min 3, median 13; a Windows CI
/// run hit 9). At 6,000 draws its minimum over the same 59 seeds is 28 (mean about 40), and
/// every other counter is at least 70; the floors are unchanged.
#[test]
fn the_encode_generator_reaches_every_path() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::{Config, TestRunner};
    let mut runner = TestRunner::new(Config::default());
    let strat = (
        2u8..=4,
        prop::collection::vec(rax(4), 1..=5),
        tx(),
        prop::collection::vec((0u8..4, any::<bool>(), 0u8..2, 0u8..2), 0..=2),
    );
    let mut applied = 0;
    let mut tot = EncodeStats::default();
    for _ in 0..6000 {
        let (n, rbox, t, opas) = strat.new_tree(&mut runner).expect("tree").current();
        let o = build_case(n, &keep_in(n, rbox), &t, &opas);
        let e = encode(o);
        if e.marker() == Marker::Applied {
            applied += 1;
            let s = e.stats();
            tot.families += s.families;
            tot.exists_names += s.exists_names;
            tot.exact_names += s.exact_names;
            tot.split_axioms += s.split_axioms;
            tot.domains_on_letters += s.domains_on_letters;
            tot.ranges_on_letters += s.ranges_on_letters;
            tot.universal_states += s.universal_states;
            tot.probe_families += s.probe_families;
        }
    }
    assert!(applied >= 500, "applied {applied} of 6000");
    for (what, k) in [
        ("families", tot.families),
        ("exists", tot.exists_names),
        ("exact", tot.exact_names),
        ("split equivalences", tot.split_axioms),
        ("domains on letters", tot.domains_on_letters),
        ("ranges on letters", tot.ranges_on_letters),
        ("universal states", tot.universal_states),
        ("probe families", tot.probe_families),
    ] {
        assert!(k >= 10, "{what}: {k} over {applied} encoded cases");
    }
}

// ---------------------------------------------------------------------------------------
// Canaries.

const TRANS: &str = "TransitiveObjectProperty(:t) ";

/// The first non-declaration, non-`RBox` axiom of the encoding (the fixture's one axiom,
/// rewritten).
fn first(e: &Encoded<'_>) -> Axiom {
    body(e)
        .into_iter()
        .find(|a| {
            !matches!(
                a,
                Axiom::TransitiveRole(_) | Axiom::SubObjectPropertyOf { .. }
            )
        })
        .expect("an axiom")
        .clone()
}

fn kind(e: &Encoded<'_>, c: ConceptId) -> &'static str {
    match fresh_of(e, c) {
        Some(Fresh::State { .. }) => "state",
        Some(Fresh::Exists { .. }) => "exists",
        Some(Fresh::Exact { .. }) => "exact",
        Some(Fresh::ProbeMarker { .. }) => "marker",
        None => "input",
    }
}

fn checked(body: &str) -> Encoded<'static> {
    let (_, e) = enc(&format!("{TRANS}{body}"));
    assert_eq!(e.marker(), Marker::Applied, "{body}");
    check_structure(&e).unwrap();
    check_contract(&e).unwrap();
    e
}

/// Fable's review of #679, F1: a negative `≥ 2` is `≤ 1` in NNF, so its qualifier is read both
/// ways and a `∀` over a non-simple role in it gets an exact name, not a raw `∀` (`min2neg`).
#[test]
fn a_negative_min_two_qualifier_is_read_both_ways() {
    let (e, sub, _) =
        sub_sup("SubClassOf(ObjectMinCardinality(2 :s ObjectAllValuesFrom(:t :B)) :D)");
    let ConceptExpr::Min(2, _, q) = e.ontology().concepts.get(sub).clone() else {
        panic!("the sub stays a ≥ 2");
    };
    assert_eq!(kind(&e, q), "exact");
    // A positive `≥ 2` keeps the positive reading: a state run.
    let (e, _, sup) =
        sub_sup("SubClassOf(:D ObjectMinCardinality(2 :s ObjectAllValuesFrom(:t :B)))");
    let ConceptExpr::Min(2, _, q) = e.ontology().concepts.get(sup).clone() else {
        panic!("the sup stays a ≥ 2");
    };
    assert_eq!(kind(&e, q), "state");
}

/// The rewritten `(sub, sup)` of a one-`SubClassOf` fixture.
fn sub_sup(body: &str) -> (Encoded<'static>, ConceptId, ConceptId) {
    let e = checked(body);
    match first(&e) {
        Axiom::SubClassOf { sub, sup } => (e, sub, sup),
        other => panic!("{body}: {other:?}"),
    }
}

/// The rewritten concepts of a one-axiom fixture of another kind.
fn operands(body: &str) -> (Encoded<'static>, Vec<ConceptId>) {
    let e = checked(body);
    let cs = match first(&e) {
        Axiom::EquivalentClasses(cs) | Axiom::DisjointClasses(cs) => cs,
        Axiom::DisjointUnion { members, .. } => members,
        Axiom::ClassAssertion { class, .. } => vec![class],
        other => panic!("{body}: {other:?}"),
    };
    (e, cs)
}

/// §3: each position gets the name its polarity needs.
#[test]
fn each_position_gets_the_name_its_polarity_needs() {
    // Positive ∀: a state run.
    let (e, sub, sup) = sub_sup("SubClassOf(:A ObjectAllValuesFrom(:t :C))");
    assert_eq!((kind(&e, sub), kind(&e, sup)), ("input", "state"));
    // Negative ∃ (also `hasValue`): Y.
    let (e, sub, _) = sub_sup("SubClassOf(ObjectSomeValuesFrom(:t :B) :A)");
    assert_eq!(kind(&e, sub), "exists");
    let (e, sub, _) = sub_sup("SubClassOf(ObjectHasValue(:t :a) :A)");
    assert_eq!(kind(&e, sub), "exists");
    // Negative ∀ (an ∃ in NNF) and a positive ∃ under a negation: left alone, no fresh
    // name. (Conversion writes `A ⊑ ¬X` as `A ⊓ X ⊑ ⊥`.)
    for body in [
        "SubClassOf(:A ObjectComplementOf(ObjectAllValuesFrom(:t :B)))",
        "SubClassOf(ObjectComplementOf(ObjectSomeValuesFrom(:t :B)) :A)",
    ] {
        let e = checked(body);
        assert_eq!(e.stats(), EncodeStats::default(), "{body}");
        assert_eq!(
            e.ontology().axioms,
            analyse(&format!("{TRANS}{body}")).0.axioms
        );
    }
    // A ∀ over a simple role around a non-simple one: the inner one is a state run.
    let (e, _, sup) = sub_sup("SubClassOf(:A ObjectAllValuesFrom(:s ObjectAllValuesFrom(:t :C)))");
    let ConceptExpr::All(_, inner) = e.ontology().concepts.get(sup).clone() else {
        panic!("∀s kept")
    };
    assert_eq!(kind(&e, inner), "state");
    // A `≤` qualifier is read both ways: Z.
    let (e, _, sup) =
        sub_sup("SubClassOf(:A ObjectMaxCardinality(1 :r ObjectSomeValuesFrom(:t :B)))");
    let ConceptExpr::Max(_, _, q) = e.ontology().concepts.get(sup).clone() else {
        panic!("≤ kept")
    };
    assert_eq!(kind(&e, q), "exact");

    // A negative axiom and the `ABox`. (Equivalences: `an_equivalence_splits_…`.)
    for (body, want) in [
        ("DisjointClasses(:A ObjectSomeValuesFrom(:t :B))", "exists"),
        ("ClassAssertion(ObjectAllValuesFrom(:t :C) :a)", "state"),
    ] {
        let (e, cs) = operands(body);
        assert!(
            cs.iter().any(|&c| kind(&e, c) == want),
            "{body}: want {want}"
        );
    }
}

/// The `SubClassOf` axioms of an encoding, as `(sub, sup)`.
fn subs(e: &Encoded<'_>) -> Vec<(ConceptId, ConceptId)> {
    body(e)
        .into_iter()
        .filter_map(|ax| match ax {
            Axiom::SubClassOf { sub, sup } => Some((*sub, *sup)),
            _ => None,
        })
        .collect()
}

/// #671 PR 5 (flips m2, which kept every `EquivalentClasses` one axiom): a member that would
/// need a name read both ways (`Z`) is split into `A ⊑ M⁺` and `M⁻ ⊑ A`, with the rules a
/// `SubClassOf` uses: a state for a positive `∀`, a `Y` for a negative `∃`. A `∀` `Z` cost a
/// disjunction at every node (`ore_ont_12433`), an `∃` one a fresh witness at every node of a
/// back run (`regen32`). An equivalence whose members need no name stays one axiom.
#[test]
fn an_equivalence_splits_only_when_a_member_would_need_a_both_ways_name() {
    let no_eq = |e: &Encoded<'_>| {
        !body(e).iter().any(|ax| {
            matches!(
                ax,
                Axiom::EquivalentClasses(_) | Axiom::DisjointUnion { .. }
            )
        })
    };
    // ∃ over a non-simple role: `A ⊑ G ⊓ ∃t.B` as is, and `G ⊓ Y ⊑ A`.
    let (o, e) = enc(&format!(
        "{TRANS}EquivalentClasses(:A ObjectIntersectionOf(:G ObjectSomeValuesFrom(:t :B)))"
    ));
    let a = lookup(&o.concepts, &ConceptExpr::Atomic(class(&o, "A"))).expect("A");
    check_contract(&e).unwrap();
    assert!(no_eq(&e));
    assert_eq!((e.stats().exact_names, e.stats().split_axioms), (0, 1));
    let ss = subs(&e);
    let pool = &e.ontology().concepts;
    assert!(ss.iter().any(|&(sub, sup)| sub == a
        && matches!(pool.get(sup), ConceptExpr::And(xs) if xs.iter().all(|&x| kind(&e, x) == "input"))));
    assert!(ss.iter().any(|&(sub, sup)| sup == a
        && matches!(pool.get(sub), ConceptExpr::And(xs) if xs.iter().any(|&x| kind(&e, x) == "exists"))));
    // ∀ over a non-simple role: `A ⊑ X⁰` and `∀t.B ⊑ A` (an `∃` in NNF, left alone).
    let (o, e) = enc(&format!(
        "{TRANS}EquivalentClasses(:A ObjectAllValuesFrom(:t :B))"
    ));
    let a = lookup(&o.concepts, &ConceptExpr::Atomic(class(&o, "A"))).expect("A");
    check_contract(&e).unwrap();
    assert!(no_eq(&e));
    let ss = subs(&e);
    let pool = &e.ontology().concepts;
    assert!(
        ss.iter()
            .any(|&(sub, sup)| sub == a && kind(&e, sup) == "state")
    );
    assert!(
        ss.iter()
            .any(|&(sub, sup)| sup == a && matches!(pool.get(sub), ConceptExpr::All(..)))
    );
    // n-ary: the members that need no name stay one equivalence, the other is tied to it.
    let (o, e) = enc(&format!(
        "{TRANS}EquivalentClasses(:A :B ObjectIntersectionOf(:G ObjectSomeValuesFrom(:t :C)))"
    ));
    check_contract(&e).unwrap();
    let a = lookup(&o.concepts, &ConceptExpr::Atomic(class(&o, "A"))).expect("A");
    let eqs: Vec<&Axiom> = body(&e)
        .into_iter()
        .filter(|ax| matches!(ax, Axiom::EquivalentClasses(cs) if cs.len() == 2 && cs.contains(&a)))
        .collect();
    assert_eq!(eqs.len(), 1);
    let ss = subs(&e);
    assert!(ss.iter().any(|&(sub, _)| sub == a), "pivot ⊑ M⁺");
    assert!(ss.iter().any(|&(_, sup)| sup == a), "M⁻ ⊑ pivot");
    // No member without a name: a cycle `M₁⁻ ⊑ M₂⁺`, `M₂⁻ ⊑ M₁⁺`.
    let e = checked("EquivalentClasses(ObjectSomeValuesFrom(:t :B) ObjectAllValuesFrom(:t :C))");
    assert!(no_eq(&e));
    assert_eq!(e.stats().split_axioms, 1);
    // `DisjointUnion`: `U ⊑ A ⊔ X⁰`, `A ⊑ U`, `∀t.C ⊑ U`, and the members disjoint.
    let e = checked("DisjointUnion(:U :A ObjectAllValuesFrom(:t :C))");
    assert!(no_eq(&e));
    assert!(
        body(&e)
            .iter()
            .any(|ax| matches!(ax, Axiom::DisjointClasses(cs) if cs.len() == 2))
    );
    let pool = &e.ontology().concepts;
    assert!(subs(&e).iter().any(|&(_, sup)| matches!(pool.get(sup),
        ConceptExpr::Or(xs) if xs.iter().any(|&x| kind(&e, x) == "state"))));
    // No member needs a name (the role is simple): one axiom, as the input wrote it.
    let (o, e) = enc(&format!(
        "{TRANS}EquivalentClasses(:A ObjectIntersectionOf(:G ObjectSomeValuesFrom(:s :B)))"
    ));
    let a = lookup(&o.concepts, &ConceptExpr::Atomic(class(&o, "A"))).expect("A");
    let eqs: Vec<&Axiom> = body(&e)
        .into_iter()
        .filter(|ax| matches!(ax, Axiom::EquivalentClasses(_)))
        .collect();
    assert_eq!(eqs.len(), 1);
    let Axiom::EquivalentClasses(cs) = eqs[0] else {
        unreachable!()
    };
    assert_eq!(cs.len(), 2);
    assert!(cs.contains(&a));
    assert_eq!(e.stats().split_axioms, 0);
}

/// m3: a transitive-only role's domain and range move to its letter; a chain head that is
/// not itself in the language takes the general path; `ε ∈ L(R)` gives `⊤ ⊑ D`; an
/// inverse letter is written on the named role.
#[test]
fn domain_and_range_use_letters_only_when_sound() {
    // Transitive only: Domain(t, D) and Range(t, C) stay, with no state.
    let (o, e) = enc(&format!(
        "{TRANS}ObjectPropertyDomain(:t :D) ObjectPropertyRange(:t :C)"
    ));
    let t = Role::Named(role_id(&o, "t"));
    let s = e.stats();
    assert_eq!((s.domains_on_letters, s.ranges_on_letters), (1, 1));
    assert_eq!((s.universal_states, s.families), (0, 0));
    let b = body(&e);
    assert!(
        b.iter()
            .any(|a| matches!(a, Axiom::ObjectPropertyDomain { role, .. } if *role == t))
    );
    assert!(
        b.iter()
            .any(|a| matches!(a, Axiom::ObjectPropertyRange { role, .. } if *role == t))
    );

    // r∘s ⊑ t: the first letter r and the last letter s are not in L(t).
    let (_, e) = enc("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         ObjectPropertyDomain(:t :D) ObjectPropertyRange(:t :C)");
    let s = e.stats();
    assert_eq!((s.domains_on_letters, s.ranges_on_letters), (0, 0));
    assert_eq!(s.universal_states, 2);
    check_structure(&e).unwrap();

    // t∘s ⊑ t: the first letter is t alone (in L(t)); the last letters are t and s, and s
    // is not in L(t).
    let (_, e) = enc("SubObjectPropertyOf(ObjectPropertyChain(:t :s) :t) \
         ObjectPropertyDomain(:t :D) ObjectPropertyRange(:t :C)");
    let s = e.stats();
    assert_eq!((s.domains_on_letters, s.ranges_on_letters), (1, 0));
    assert_eq!(s.universal_states, 1);

    // Reflexive and transitive: every element is a t-source and a t-target.
    let (o, e) = enc(&format!(
        "{TRANS}ReflexiveObjectProperty(:t) ObjectPropertyDomain(:t :D) \
         ObjectPropertyRange(:t :C)"
    ));
    let pool = &e.ontology().concepts;
    let top = lookup(pool, &ConceptExpr::Top).expect("⊤");
    let b = body(&e);
    for name in ["D", "C"] {
        let want = lookup(pool, &ConceptExpr::Atomic(class(&o, name))).expect(name);
        assert!(
            b.iter().any(|a| matches!(a, Axiom::SubClassOf { sub, sup }
                if *sub == top && *sup == want)),
            "⊤ ⊑ {name}"
        );
    }

    // An inverse letter: Domain(t⁻, D) is Range(t, D).
    let (o, e) = enc(&format!(
        "{TRANS}ObjectPropertyDomain(ObjectInverseOf(:t) :D)"
    ));
    let t = Role::Named(role_id(&o, "t"));
    let d = lookup(&o.concepts, &ConceptExpr::Atomic(class(&o, "D"))).expect("D");
    assert!(body(&e).iter().any(
        |a| matches!(a, Axiom::ObjectPropertyRange { role, range } if *role == t && *range == d)
    ));
}

/// m6 / B1: fresh classes come after every input class, and roles and individuals are
/// untouched, so the clausifier's nominal base is the encoding's class count.
#[test]
fn fresh_classes_come_after_the_input_and_nothing_else_moves() {
    let (o, e) = enc(&format!(
        "{TRANS}SubClassOf(:A ObjectAllValuesFrom(:t :C)) \
         SubClassOf(ObjectSomeValuesFrom(:t :B) :A) \
         ObjectPropertyAssertion(:t :a :b) ObjectPropertyAssertion(:t :b :c) \
         DifferentIndividuals(:a :b :c :d :e :f :g :h)"
    ));
    let eo = e.ontology();
    assert_eq!(e.num_user_classes(), o.vocabulary.num_classes());
    assert!(eo.vocabulary.num_classes() > o.vocabulary.num_classes());
    assert_eq!(eo.vocabulary.num_roles(), o.vocabulary.num_roles());
    assert_eq!(
        eo.vocabulary.num_individuals(),
        o.vocabulary.num_individuals()
    );
    for (k, iri) in o.vocabulary.classes() {
        assert_eq!(eo.vocabulary.class_iri(k), iri);
        assert!(e.is_user_class(k) && e.fresh(k).is_none());
    }
    for (k, iri) in eo.vocabulary.classes() {
        if !e.is_user_class(k) {
            assert!(iri.starts_with(FRESH_PREFIX), "{iri}");
            assert!(e.fresh(k).is_some());
        }
    }
    for (k, iri) in o.vocabulary.individuals() {
        assert_eq!(eo.vocabulary.individual_iri(k), iri);
    }
    // At least as many individuals as fresh classes, so a nominal base shifted by the
    // fresh classes would alias individuals with them (`alias1`).
    let fresh = eo.vocabulary.num_classes() - e.num_user_classes();
    assert!(o.vocabulary.num_individuals() >= fresh, "{fresh} fresh");
}

/// An input that already uses the prefix does not shift the boundary.
#[test]
fn an_input_iri_with_the_prefix_is_not_reused() {
    let taken = format!("{FRESH_PREFIX}x0_0_0");
    let (o, e) = enc(&format!(
        "{TRANS}SubClassOf(:A ObjectAllValuesFrom(:t :C)) SubClassOf(<{taken}> :A)"
    ));
    assert!(o.vocabulary.class_id(&taken).is_some());
    for (k, _) in e.ontology().vocabulary.classes() {
        assert_eq!(e.is_user_class(k), e.fresh(k).is_none());
    }
    check_structure(&e).unwrap();
}

/// Nothing to do, or a fallback: the ontology comes back unchanged.
#[test]
fn not_needed_and_fallback_leave_the_ontology_alone() {
    for (body, want) in [
        (
            "SubObjectPropertyOf(:r :s) SubClassOf(:A ObjectAllValuesFrom(:s :B))",
            Marker::NotNeeded,
        ),
        (
            "TransitiveObjectProperty(:t) FunctionalObjectProperty(:t) \
             SubClassOf(:A ObjectAllValuesFrom(:t :B))",
            Marker::Fallback(Fallback::OutOfProfile),
        ),
        (
            "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
             SubObjectPropertyOf(ObjectPropertyChain(:t :u) :s) \
             SubClassOf(:A ObjectAllValuesFrom(:t :B))",
            Marker::Fallback(Fallback::NonRegular),
        ),
    ] {
        let (o, e) = enc(body);
        assert_eq!(e.marker(), want, "{body}");
        assert_eq!(e.ontology().axioms, o.axioms, "{body}");
        assert_eq!(
            e.ontology().vocabulary.num_classes(),
            o.vocabulary.num_classes()
        );
        assert_eq!(e.stats(), EncodeStats::default());
    }
}

/// The encoding is a function of its input: the same axioms and IRIs.
#[test]
fn encoding_is_deterministic() {
    let body = "TransitiveObjectProperty(:t) SubObjectPropertyOf(ObjectPropertyChain(:r :t) :t) \
                SubClassOf(:A ObjectAllValuesFrom(:t :C)) \
                EquivalentClasses(:E ObjectSomeValuesFrom(:t :B)) \
                SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:t) :B) :A)";
    let (_, e1) = enc(body);
    let (_, e2) = enc(body);
    assert_eq!(e1.ontology().axioms, e2.ontology().axioms);
    let iris = |e: &Encoded<'_>| -> Vec<String> {
        e.ontology()
            .vocabulary
            .classes()
            .map(|(_, s)| s.to_string())
            .collect()
    };
    assert_eq!(iris(&e1), iris(&e2));
}

/// M5: a non-simple role in a property assertion gets a probe family; a negative assertion
/// over one is lowered here, encoded, and kept for the pre-check.
#[test]
fn assertions_get_probe_families_and_encoded_negatives() {
    let (o, e) = enc(&format!(
        "{TRANS}ObjectPropertyAssertion(:t :a :b) NegativeObjectPropertyAssertion(:t :a :c) \
         ObjectPropertyAssertion(:s :a :b)"
    ));
    let t = role_id(&o, "t");
    let p = e.probe(t).expect("probe family for t");
    assert!(matches!(e.fresh(p.marker), Some(Fresh::ProbeMarker { role }) if role == t));
    let Some(Fresh::State {
        comp,
        filler,
        state,
    }) = e.fresh(p.initial)
    else {
        panic!("initial is a state")
    };
    assert_eq!(state, e.analysis().unwrap().automata[&comp].initial);
    let pool = &e.ontology().concepts;
    let marker = lookup(pool, &ConceptExpr::Atomic(p.marker)).expect("N used");
    assert_eq!(*pool.get(filler), ConceptExpr::Not(marker));
    assert!(e.probe(role_id(&o, "s")).is_none(), "s is simple");
    let b = body(&e);
    assert!(
        b.iter()
            .any(|a| matches!(a, Axiom::NegativeObjectPropertyAssertion { .. }))
    );
    let a = o.vocabulary.individual_id("http://ex/#a").expect("a");
    let a_nom = lookup(pool, &ConceptExpr::Nominal(a)).expect("{a}");
    assert!(
        b.iter()
            .any(|ax| matches!(ax, Axiom::SubClassOf { sub, sup }
        if *sub == a_nom && kind(&e, *sup) == "state"))
    );
    check_structure(&e).unwrap();
    check_contract(&e).unwrap();
}

/// The shared lowering interns `{b}`, `¬{b}` and the `∀`, in that order, as its two
/// reasoner callers did before.
#[test]
fn the_negative_assertion_filler_interns_in_the_callers_order() {
    let (mut o, _) = analyse("ObjectPropertyAssertion(:r :a :b)");
    let r = Role::Named(role_id(&o, "r"));
    let b = o.vocabulary.individual_id("http://ex/#b").expect("b");
    let before = o.concepts.len();
    let f = negative_assertion_filler(&mut o.concepts, r, b);
    let added: Vec<ConceptExpr> = (before..o.concepts.len())
        .map(|k| o.concepts.get(ConceptId::new(k as u32)).clone())
        .collect();
    let nb = lookup(&o.concepts, &ConceptExpr::Nominal(b)).expect("{b}");
    let not_nb = lookup(&o.concepts, &ConceptExpr::Not(nb)).expect("¬{b}");
    assert_eq!(*o.concepts.get(f), ConceptExpr::All(r, not_nb));
    // Whatever was new is a suffix of `{b}`, `¬{b}`, `∀r.¬{b}`, in that order.
    let order = [
        ConceptExpr::Nominal(b),
        ConceptExpr::Not(nb),
        ConceptExpr::All(r, not_nb),
    ];
    assert!(order.ends_with(&added), "{added:?}");
}

/// Fable's `ch2_trans`: an inverse `∀` over a transitive role, the shape that motivated the
/// encoding.
#[test]
fn ch2_trans_encodes_cleanly() {
    let (_, e) = enc("TransitiveObjectProperty(:t) \
         SubClassOf(:G2 ObjectSomeValuesFrom(:t :P)) \
         SubClassOf(:P ObjectSomeValuesFrom(:t :Q)) \
         SubClassOf(:Q ObjectAllValuesFrom(ObjectInverseOf(:t) :X)) \
         SubClassOf(:G2 ObjectComplementOf(:X))");
    assert_eq!(e.marker(), Marker::Applied);
    check_structure(&e).unwrap();
    check_contract(&e).unwrap();
    assert_eq!(e.stats().families, 1);
    assert_eq!(e.stats().aux_letters, 0);
}

// ---------------------------------------------------------------------------------------
// #671 PR 3.

/// Fable's review of #679, F3: a negative `∃R.⊤` is a domain, so its back run takes the
/// first-letter rule when that is sound, not a universal state on every node (`dom_sub`).
/// The same holds for `≥ 1` and for an `∃`-`Z`. Where a first letter is not in `L(R)` the
/// universal state stays.
#[test]
fn a_negative_exists_top_takes_the_first_letter_rule() {
    let t = |e: &Encoded<'_>| role_id(e.ontology(), "t");
    for body in [
        "SubClassOf(ObjectSomeValuesFrom(:t owl:Thing) :D)",
        "SubClassOf(ObjectMinCardinality(1 :t owl:Thing) :D)",
        "SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:t owl:Thing)) :D)",
        "EquivalentClasses(:D ObjectSomeValuesFrom(:t owl:Thing))",
    ] {
        let e = checked(body);
        let s = e.stats();
        assert_eq!(
            (s.state_classes, s.universal_states),
            (0, 0),
            "{body}: {s:?}"
        );
        let on_t = e.ontology().axioms.iter().any(|ax| {
            matches!(ax, Axiom::ObjectPropertyDomain { role: Role::Named(r), domain }
                if *r == t(&e) && kind(&e, *domain) != "input")
        });
        assert!(on_t, "{body}: no domain on the letter t");
    }
    // `r∘s ⊑ t` without transitivity: the first letter `r` is not in `L(t)`, so the back run
    // from `⊤` keeps its universal state.
    let (_, e) = enc("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         SubClassOf(ObjectSomeValuesFrom(:t owl:Thing) :D)");
    assert_eq!(e.marker(), Marker::Applied);
    check_structure(&e).unwrap();
    check_contract(&e).unwrap();
    assert_eq!(e.stats().universal_states, 1, "{:?}", e.stats());
    assert!(e.stats().state_classes > 0);
}

/// Fable's review of #679, F2: past the output cap the ontology falls back untouched, and the
/// count is the axioms added.
#[test]
fn an_output_past_the_cap_falls_back_untouched() {
    let (o, _) = analyse(&format!(
        "{TRANS}SubClassOf(:A ObjectAllValuesFrom(:t :B)) \
         SubClassOf(:C ObjectAllValuesFrom(:t :D)) \
         SubClassOf(ObjectSomeValuesFrom(:t :B) :E)"
    ));
    let full = encode_ref(&o, usize::MAX);
    assert_eq!(full.marker(), Marker::Applied);
    let added = full.stats().added_axioms;
    assert_eq!(added, full.ontology().axioms.len() - o.axioms.len());
    assert!(added > 3, "{added}");
    let at = encode_ref(&o, added);
    assert_eq!(at.marker(), Marker::Applied, "the cap is inclusive");
    let over = encode_ref(&o, added - 1);
    assert_eq!(over.marker(), Marker::Fallback(Fallback::OutputCap));
    assert!(
        std::ptr::eq(over.ontology(), &raw const o),
        "the input, borrowed"
    );
    assert_eq!(over.stats(), EncodeStats::default());
    assert_eq!(Fallback::OutputCap.as_str(), "output_cap");
    // The owned entry point falls back the same way.
    let a = RBoxAnalysis::build(&o);
    let (marker, parts) = encode_parts(&o, &a, added - 1);
    assert_eq!(marker, Marker::Fallback(Fallback::OutputCap));
    assert!(parts.is_none());
}

/// `Encoded::disabled` is the input, borrowed, with no analysis; `drop_chains` does nothing
/// on it.
#[test]
fn disabled_is_the_input_with_no_analysis() {
    let (o, _) = analyse(&format!("{TRANS}SubClassOf(:A ObjectAllValuesFrom(:t :B))"));
    let mut e = Encoded::disabled(&o);
    assert_eq!(e.marker(), Marker::Disabled);
    assert!(e.analysis().is_none());
    assert!(!e.is_non_simple(Role::Named(role_id(&o, "t"))));
    assert_eq!(e.drop_chains(), 0);
    assert!(std::ptr::eq(e.ontology(), &raw const o));
}

/// `drop_chains` removes transitivity and chains of length ≥ 2 when the encoding applied, and
/// keeps sub-roles; otherwise it removes nothing.
#[test]
fn drop_chains_removes_chains_only_when_applied() {
    let (o, _) = analyse(
        "TransitiveObjectProperty(:t) SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         SubObjectPropertyOf(:u :t) SubClassOf(:A ObjectAllValuesFrom(:t :B))",
    );
    let mut e = encode_ref(&o, usize::MAX);
    assert_eq!(e.marker(), Marker::Applied);
    assert!(e.is_non_simple(Role::Named(role_id(&o, "t"))));
    assert!(!e.is_non_simple(Role::Named(role_id(&o, "u"))));
    assert_eq!(e.drop_chains(), 2);
    let left: Vec<&Axiom> = e
        .ontology()
        .axioms
        .iter()
        .filter(|a| {
            matches!(
                a,
                Axiom::TransitiveRole(_) | Axiom::SubObjectPropertyOf { .. }
            )
        })
        .collect();
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(matches!(
        left[0],
        Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Role(_),
            ..
        }
    ));
    // The input is untouched.
    assert!(
        o.axioms
            .iter()
            .any(|a| matches!(a, Axiom::TransitiveRole(_)))
    );
    // Not applied: nothing removed.
    let (o2, _) = analyse("SubClassOf(:A ObjectAllValuesFrom(:t :B))");
    let mut e2 = encode_ref(&o2, usize::MAX);
    assert_eq!(e2.marker(), Marker::NotNeeded);
    assert_eq!(e2.drop_chains(), 0);
}
