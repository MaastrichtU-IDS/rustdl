//! Which individuals a rule's variables can take, where that can be bounded.
//!
//! Without nominals, keys, `Self` and the universal role, a satisfiable ontology has a model
//! in which named individuals are joined only by edges that some assertion or rule head
//! accounts for: any other edge of a model can be moved to a fresh copy of its target. A rule
//! instance whose body needs an edge outside this set holds in that model, so leaving it out
//! changes no answer. The construction, with the part that number restrictions play (they can
//! force two names to denote one individual, or an edge to carry a second role), is in
//! `docs/superpowers/specs/2026-12-27-swrl-rules-design.md`, "Instances no model needs".
//!
//! A nominal in an axiom `C ≡ {a, …}` that says no more than `C(a), …` is no obstacle
//! ([`super::listings`]).
//!
//! The argument covers every question that adds no equality between individuals. For one that
//! does (`different_individuals`), see [`keep_all_instances`].

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use horned_owl::model::{
    ClassExpression as CE, Component as C, ForIRI, ObjectPropertyExpression as OPE,
    SubObjectPropertyExpression as Sub,
};
use horned_owl::ontology::set::SetOntology;
use horned_owl::visitor::immutable::{Visit, Walk};

use super::{Clause, Facts, Head, Term};

/// Steps after which the bound is given up and every instance is written.
const WORK: usize = 20_000_000;

thread_local! {
    static KEEP_ALL: Cell<bool> = const { Cell::new(false) };
}

/// See [`keep_all_instances`].
#[must_use = "the instances are kept while this lives"]
pub struct KeepAllInstances(bool);

impl Drop for KeepAllInstances {
    fn drop(&mut self) {
        KEEP_ALL.set(self.0);
    }
}

/// While the result lives, conversions on this thread write every instance of a rule, also
/// those that no answer about the ontology as it stands depends on. For callers that go on to
/// ADD an equality between individuals to the converted ontology.
pub fn keep_all_instances() -> KeepAllInstances {
    KeepAllInstances(KEEP_ALL.replace(true))
}

/// A role and whether it is read backwards.
type Dir = (usize, bool);

/// What the role axioms and class expressions say about counting and hierarchy.
struct Scan<A: ForIRI> {
    /// A construct outside the argument.
    refused: bool,
    counted: Vec<OPE<A>>,
}

impl<A: ForIRI> Visit<A> for Scan<A> {
    fn visit_class_expression(&mut self, ce: &CE<A>) {
        match ce {
            CE::ObjectHasSelf(_) | CE::ObjectOneOf(_) | CE::ObjectHasValue { .. } => {
                self.refused = true;
            }
            CE::ObjectMinCardinality { ope, .. }
            | CE::ObjectMaxCardinality { ope, .. }
            | CE::ObjectExactCardinality { ope, .. } => self.counted.push(ope.clone()),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Roles {
    index: HashMap<String, usize>,
    /// `up[2 r + inverse]`: the directed roles above that directed role, itself included.
    up: Vec<BTreeSet<Dir>>,
    /// Above a chain or a transitive role: its edges may be paths.
    composed: Vec<bool>,
    /// Counted, or below a counted role.
    counted: Vec<bool>,
    /// Above a role in `counted`.
    above_counted: Vec<bool>,
}

fn slot((r, inverse): Dir) -> usize {
    2 * r + usize::from(inverse)
}

impl Roles {
    fn id(&mut self, iri: &str) -> usize {
        let n = self.index.len();
        *self.index.entry(iri.to_owned()).or_insert(n)
    }

    fn dir<A: ForIRI>(&mut self, ope: &OPE<A>) -> Dir {
        match ope {
            OPE::ObjectProperty(p) => (self.id(p.0.as_ref()), false),
            OPE::InverseObjectProperty(p) => (self.id(p.0.as_ref()), true),
        }
    }
}

/// The instances a rule may need, over classes of possibly equal individuals.
pub(super) struct Reach {
    /// The representative of each individual.
    rep: Vec<usize>,
    /// The named individuals of each representative.
    named: BTreeMap<usize, Vec<usize>>,
    roles: Roles,
    /// Per role: the edges by subject and by object.
    out: Vec<HashMap<usize, BTreeSet<usize>>>,
    into: Vec<HashMap<usize, BTreeSet<usize>>>,
    /// The connected part of each representative, for composed roles.
    part: HashMap<usize, usize>,
    parts: HashMap<usize, BTreeSet<usize>>,
}

pub(super) struct Union(pub(super) Vec<usize>);

impl Union {
    pub(super) fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut y = x;
        while self.0[y] != r {
            y = std::mem::replace(&mut self.0[y], r);
        }
        r
    }

    pub(super) fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
        a != b
    }
}

/// The bound for `clauses`, or `None` where the argument does not apply or costs too much.
pub(super) fn reach<A: ForIRI>(
    src: &SetOntology<A>,
    clauses: &[Clause<A>],
    facts: &Facts<A>,
) -> Option<Reach> {
    if KEEP_ALL.get() || facts.universal_role || clauses.iter().any(|c| !c.differ.is_empty()) {
        return None;
    }
    let mut roles = Roles::default();
    let mut walk = Walk::new(Scan {
        refused: false,
        counted: Vec::new(),
    });
    let mut below: Vec<(Dir, Dir)> = Vec::new();
    let mut composed: Vec<Dir> = Vec::new();
    // Role edges and equalities that a model must have.
    let mut edges: BTreeSet<(usize, usize, usize)> = BTreeSet::new();
    let mut same = Union((0..facts.individuals.len()).collect());
    for ac in src {
        if facts.listings.contains(&ac.component) {
            continue;
        }
        walk.component(&ac.component);
        match &ac.component {
            C::HasKey(_) | C::ReflexiveObjectProperty(_) => return None,
            C::SubObjectPropertyOf(a) => {
                let sup = roles.dir(&a.sup);
                match &a.sub {
                    Sub::ObjectPropertyExpression(p) => below.push((roles.dir(p), sup)),
                    Sub::ObjectPropertyChain(_) => composed.push(sup),
                }
            }
            C::EquivalentObjectProperties(a) => {
                let ds: Vec<Dir> = a.0.iter().map(|p| roles.dir(p)).collect();
                for (i, &p) in ds.iter().enumerate() {
                    let q = ds[(i + 1) % ds.len()];
                    below.push((p, q));
                }
            }
            C::InverseObjectProperties(a) => {
                let (p, q) = (roles.id(a.0.0.as_ref()), roles.id(a.1.0.as_ref()));
                below.extend([((p, false), (q, true)), ((q, true), (p, false))]);
            }
            C::SymmetricObjectProperty(a) => {
                let (r, i) = roles.dir(&a.0);
                below.push(((r, i), (r, !i)));
            }
            C::TransitiveObjectProperty(a) => composed.push(roles.dir(&a.0)),
            C::FunctionalObjectProperty(a) => walk.as_mut_visit().counted.push(a.0.clone()),
            C::InverseFunctionalObjectProperty(a) => {
                walk.as_mut_visit().counted.push(a.0.clone());
            }
            C::ObjectPropertyAssertion(a) => {
                let (r, inverse) = roles.dir(&a.ope);
                let (s, o) = (facts.index[&a.from], facts.index[&a.to]);
                edges.insert(if inverse { (r, o, s) } else { (r, s, o) });
            }
            C::SameIndividual(a) => {
                for i in &a.0 {
                    same.join(facts.index[&a.0[0]], facts.index[i]);
                }
            }
            _ => {}
        }
    }
    for c in clauses {
        for (ce, _) in &c.classes {
            walk.class_expression(ce);
        }
        if let Head::Class(ce, _) = &c.head {
            walk.class_expression(ce);
        }
        for (p, _, _) in &c.roles {
            roles.id(p.0.as_ref());
        }
        if let Head::Role(p, _, _) = &c.head {
            roles.id(p.0.as_ref());
        }
    }
    let seen = walk.into_visit();
    if seen.refused {
        return None;
    }
    let counted: Vec<Dir> = seen.counted.iter().map(|p| roles.dir(p)).collect();
    roles.close(&below, &composed, &counted);
    // OWL 2 DL does not count over a composed role.
    if (0..roles.index.len()).any(|r| roles.composed[r] && roles.counted[r]) {
        return None;
    }

    let mut this = Reach {
        rep: Vec::new(),
        named: BTreeMap::new(),
        roles,
        out: Vec::new(),
        into: Vec::new(),
        part: HashMap::new(),
        parts: HashMap::new(),
    };
    let mut work = WORK;
    // Heads add edges and equalities until nothing is new.
    loop {
        this.build(&edges, &mut same, facts, &mut work)?;
        let mut grown = false;
        for c in clauses {
            let (want, role) = match &c.head {
                Head::Role(p, s, o) => ([*s, *o], Some(this.roles.id(p.0.as_ref()))),
                Head::Same(s, o) => ([*s, *o], None),
                Head::Class(..) | Head::Never => continue,
            };
            for pair in this.project(c, &want, &mut work)? {
                grown |= match role {
                    Some(r) => edges.insert((r, pair[0], pair[1])),
                    None => same.join(pair[0], pair[1]),
                };
            }
        }
        if !grown {
            return Some(this);
        }
    }
}

impl Roles {
    fn close(&mut self, below: &[(Dir, Dir)], composed: &[Dir], counted: &[Dir]) {
        let n = self.index.len();
        let mut next: Vec<Vec<Dir>> = vec![Vec::new(); 2 * n];
        for &((r, i), (s, j)) in below {
            next[slot((r, i))].push((s, j));
            next[slot((r, !i))].push((s, !j));
        }
        self.up = (0..2 * n)
            .map(|k| {
                let start = (k / 2, k % 2 == 1);
                let mut seen = BTreeSet::from([start]);
                let mut todo = vec![start];
                while let Some(d) = todo.pop() {
                    for &e in &next[slot(d)] {
                        if seen.insert(e) {
                            todo.push(e);
                        }
                    }
                }
                seen
            })
            .collect();
        self.composed = vec![false; n];
        for &d in composed {
            for &(s, _) in &self.up[slot(d)] {
                self.composed[s] = true;
            }
        }
        let limits: HashSet<usize> = counted.iter().map(|&(r, _)| r).collect();
        self.counted = (0..n)
            .map(|r| self.up[2 * r].iter().any(|(s, _)| limits.contains(s)))
            .collect();
        self.above_counted = vec![false; n];
        for r in (0..n).filter(|&r| self.counted[r]) {
            for &(s, _) in &self.up[2 * r] {
                self.above_counted[s] = true;
            }
        }
    }
}

impl Reach {
    /// The edges a model may be asked for, given those it must have.
    #[allow(clippy::many_single_char_names)] // an edge and its ends
    fn build<A: ForIRI>(
        &mut self,
        edges: &BTreeSet<(usize, usize, usize)>,
        same: &mut Union,
        facts: &Facts<A>,
        work: &mut usize,
    ) -> Option<()> {
        let n = self.roles.index.len();
        // Two neighbours over counted roles may be one individual.
        loop {
            let mut near: HashMap<usize, usize> = HashMap::new();
            let mut merged = false;
            for &(r, a, b) in edges {
                if self.roles.up[2 * r]
                    .iter()
                    .any(|&(s, _)| self.roles.counted[s])
                {
                    for (x, y) in [(a, b), (b, a)] {
                        let x = same.find(x);
                        let first = *near.entry(x).or_insert(y);
                        merged |= same.join(first, y);
                    }
                }
            }
            *work = work.checked_sub(edges.len() + 1)?;
            if !merged {
                break;
            }
        }
        self.rep = (0..facts.individuals.len()).map(|i| same.find(i)).collect();
        self.named.clear();
        for i in 0..facts.named {
            self.named.entry(self.rep[i]).or_default().push(i);
        }
        self.out = vec![HashMap::new(); n];
        self.into = vec![HashMap::new(); n];
        let mut joined = Union((0..self.rep.len()).collect());
        for &(r, a, b) in edges {
            let (a, b) = (self.rep[a], self.rep[b]);
            joined.join(a, b);
            let up = &self.roles.up[2 * r];
            let mut dirs: BTreeSet<Dir> = up.clone();
            if up.iter().any(|&(s, _)| self.roles.counted[s]) {
                // The edge may carry any counted role, and what is above one.
                for s in (0..n).filter(|&s| self.roles.above_counted[s]) {
                    dirs.extend([(s, false), (s, true)]);
                }
            }
            *work = work.checked_sub(dirs.len())?;
            for (s, inverse) in dirs {
                let (x, y) = if inverse { (b, a) } else { (a, b) };
                self.out[s].entry(x).or_default().insert(y);
                self.into[s].entry(y).or_default().insert(x);
            }
        }
        self.part.clear();
        self.parts.clear();
        for i in 0..self.rep.len() {
            let r = self.rep[i];
            let p = joined.find(r);
            self.part.insert(r, p);
            self.parts.entry(p).or_default().insert(r);
        }
        Some(())
    }

    /// The values that `want` can take together when the body of `c` holds, as
    /// representatives.
    fn project<A: ForIRI>(
        &self,
        c: &Clause<A>,
        want: &[Term],
        work: &mut usize,
    ) -> Option<BTreeSet<Vec<usize>>> {
        let mut found = BTreeSet::new();
        let roles: Vec<(usize, Term, Term)> = c
            .roles
            .iter()
            .map(|(p, s, o)| (self.roles.index[p.0.as_ref()], *s, *o))
            .collect();
        let mut search = Search {
            reach: self,
            want,
            value: HashMap::new(),
            found: &mut found,
            work,
        };
        search.go(&roles)?;
        Some(found)
    }

    /// The assignments of named individuals to `variables` for which the body of `c` can hold.
    pub(super) fn bindings<A: ForIRI>(
        &self,
        c: &Clause<A>,
        variables: &[usize],
    ) -> Option<BTreeSet<Vec<usize>>> {
        let want: Vec<Term> = variables.iter().map(|&v| Term::Var(v)).collect();
        let mut work = WORK;
        let mut out = BTreeSet::new();
        for tuple in self.project(c, &want, &mut work)? {
            let mut partial: Vec<Vec<usize>> = vec![Vec::new()];
            for r in tuple {
                let names = self.named.get(&r)?;
                work = work.checked_sub(partial.len().checked_mul(names.len())?)?;
                partial = partial
                    .into_iter()
                    .flat_map(|p| {
                        names.iter().map(move |&i| {
                            let mut q = p.clone();
                            q.push(i);
                            q
                        })
                    })
                    .collect();
            }
            out.extend(partial);
        }
        Some(out)
    }

    /// Whether no role joins an individual of `set` to anything, none is possibly equal to
    /// another, and none takes part in an instance of one of `clauses`.
    pub(super) fn apart<'c, A: ForIRI + 'c>(
        &self,
        set: &BTreeSet<usize>,
        mut clauses: impl Iterator<Item = &'c Clause<A>>,
    ) -> bool {
        let reps: BTreeSet<usize> = set.iter().map(|&i| self.rep[i]).collect();
        let alone = self.rep.iter().filter(|r| reps.contains(r)).count() == set.len()
            && reps.len() == set.len()
            && reps.iter().all(|r| self.parts[&self.part[r]].len() == 1)
            && self
                .out
                .iter()
                .all(|by| by.keys().all(|x| !reps.contains(x)));
        alone
            && clauses.all(|c| {
                let terms = c
                    .classes
                    .iter()
                    .map(|(_, t)| *t)
                    .chain(c.roles.iter().flat_map(|(_, s, o)| [*s, *o]))
                    .chain(match &c.head {
                        Head::Class(_, t) => vec![*t],
                        Head::Role(_, s, o) | Head::Same(s, o) => vec![*s, *o],
                        Head::Never => Vec::new(),
                    });
                let terms: BTreeSet<Term> = terms.collect();
                terms.into_iter().all(|t| {
                    let mut work = WORK;
                    self.project(c, &[t], &mut work)
                        .is_some_and(|found| found.iter().all(|v| !reps.contains(&v[0])))
                })
            })
    }
}

struct Search<'a> {
    reach: &'a Reach,
    want: &'a [Term],
    value: HashMap<usize, usize>,
    found: &'a mut BTreeSet<Vec<usize>>,
    work: &'a mut usize,
}

impl Search<'_> {
    fn get(&self, t: Term) -> Option<usize> {
        match t {
            Term::Var(v) => self.value.get(&v).copied(),
            Term::Ind(i) => Some(self.reach.rep[i]),
        }
    }

    /// Bind `t` to `x` for the rest of the search. A variable takes a named individual.
    fn with(&mut self, t: Term, x: usize, rest: &[(usize, Term, Term)]) -> Option<()> {
        *self.work = self.work.checked_sub(1)?;
        match (t, self.get(t)) {
            (_, Some(y)) => {
                if x == y {
                    self.go(rest)?;
                }
            }
            (Term::Var(v), None) => {
                if self.reach.named.contains_key(&x) {
                    self.value.insert(v, x);
                    self.go(rest)?;
                    self.value.remove(&v);
                }
            }
            (Term::Ind(_), None) => unreachable!("an individual has a value"),
        }
        Some(())
    }

    fn go(&mut self, atoms: &[(usize, Term, Term)]) -> Option<()> {
        // An atom with a value at an end first.
        let next = atoms
            .iter()
            .position(|&(_, s, o)| self.get(s).is_some() || self.get(o).is_some())
            .or_else(|| (!atoms.is_empty()).then_some(0));
        let Some(i) = next else {
            return self.finish(0);
        };
        let (r, s, o) = atoms[i];
        let mut rest = atoms.to_vec();
        rest.remove(i);
        let reach = self.reach;
        let empty = BTreeSet::new();
        let near = |edges: &'_ [HashMap<usize, BTreeSet<usize>>], x: usize| {
            if reach.roles.composed[r] {
                reach.parts[&reach.part[&x]].clone()
            } else {
                edges[r].get(&x).unwrap_or(&empty).clone()
            }
        };
        if let Some(x) = self.get(s) {
            for y in near(&reach.out, x) {
                self.with(o, y, &rest)?;
            }
        } else if let Some(y) = self.get(o) {
            for x in near(&reach.into, y) {
                self.with(s, x, &rest)?;
            }
        } else {
            let subjects: Vec<usize> = if reach.roles.composed[r] {
                reach.named.keys().copied().collect()
            } else {
                reach.out[r].keys().copied().collect()
            };
            // `s` gets a value, and the atom is met again with it.
            for x in subjects {
                self.with(s, x, atoms)?;
            }
        }
        Some(())
    }

    /// Give the wanted variables that no role atom binds every value.
    fn finish(&mut self, from: usize) -> Option<()> {
        *self.work = self.work.checked_sub(1)?;
        for k in from..self.want.len() {
            if let (Term::Var(v), None) = (self.want[k], self.get(self.want[k])) {
                for &x in self.reach.named.keys() {
                    self.value.insert(v, x);
                    self.finish(k + 1)?;
                }
                self.value.remove(&v);
                return Some(());
            }
        }
        let tuple = self.want.iter().filter_map(|&t| self.get(t)).collect();
        self.found.insert(tuple);
        Some(())
    }
}
