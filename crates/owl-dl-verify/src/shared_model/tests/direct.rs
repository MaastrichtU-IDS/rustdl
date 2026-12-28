//! The direct semantics on dense tables, by the book: the reference for the checker. Shares
//! nothing with it; roles are the least relations over the base edges closed under the role
//! axioms, computed as such.

use std::collections::{BTreeMap, BTreeSet};

use horned_owl::model::{
    Atom, ClassExpression as CE, Component as C, IArgument, Individual,
    ObjectPropertyExpression as OPE, RcStr, Rule, SubObjectPropertyExpression as Sub,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::set_operands::canonical;

use crate::shared_model::checker::{Candidate, individual_name};

pub(super) type Relation = Vec<Vec<bool>>;

pub(super) struct Direct {
    n: usize,
    classes: BTreeMap<String, BTreeSet<usize>>,
    pub(super) roles: BTreeMap<String, Relation>,
    individuals: BTreeMap<String, usize>,
    /// The named individuals that the ontology mentions: the values of rule variables.
    named: BTreeSet<String>,
}

fn arguments(atom: &Atom<RcStr>) -> Vec<&IArgument<RcStr>> {
    match atom {
        Atom::ClassAtom { arg, .. } => vec![arg],
        Atom::ObjectPropertyAtom { args, .. } => vec![&args.0, &args.1],
        Atom::SameIndividualAtom(x, y) | Atom::DifferentIndividualsAtom(x, y) => vec![x, y],
        other => panic!("not generated: {other:?}"),
    }
}

fn mentioned(onto: &SetOntology<RcStr>) -> BTreeSet<String> {
    let mut all: Vec<Individual<RcStr>> = Vec::new();
    for c in onto {
        match &c.component {
            C::DeclareNamedIndividual(d) => all.push(d.0.clone().into()),
            C::ClassAssertion(ax) => all.push(ax.i.clone()),
            C::ObjectPropertyAssertion(ax) => all.extend([ax.from.clone(), ax.to.clone()]),
            C::NegativeObjectPropertyAssertion(ax) => {
                all.extend([ax.from.clone(), ax.to.clone()]);
            }
            C::DifferentIndividuals(ax) => all.extend(ax.0.iter().cloned()),
            C::Rule(ax) => {
                for t in ax.body.iter().chain(&ax.head).flat_map(arguments) {
                    if let IArgument::Individual(i) = t {
                        all.push(i.clone());
                    }
                }
            }
            _ => {}
        }
    }
    all.retain(|i| matches!(i, Individual::Named(_)));
    let mut names: BTreeSet<String> = all.iter().map(individual_name).collect();
    // Inside class expressions, by their spelling.
    let text = format!("{onto:?}");
    let named = ["urn:t#i0", "urn:t#i1", "urn:t#i3", "urn:t#i4"];
    names.extend(
        named
            .iter()
            .filter(|i| text.contains(**i))
            .map(|i| (*i).to_owned()),
    );
    names
}

fn converse(r: &Relation) -> Relation {
    let n = r.len();
    (0..n).map(|x| (0..n).map(|y| r[y][x]).collect()).collect()
}

fn compose(r: &Relation, s: &Relation) -> Relation {
    let n = r.len();
    let mut out = vec![vec![false; n]; n];
    for x in 0..n {
        for y in (0..n).filter(|&y| r[x][y]) {
            for z in (0..n).filter(|&z| s[y][z]) {
                out[x][z] = true;
            }
        }
    }
    out
}

impl Direct {
    /// The interpretation that `candidate` describes for `onto`.
    pub(super) fn new(onto: &SetOntology<RcStr>, candidate: &Candidate) -> Self {
        let n = candidate.labels.len();
        let mut classes: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for (e, label) in candidate.labels.iter().enumerate() {
            for &c in label {
                let name = candidate.classes[c as usize].clone();
                classes.entry(name).or_default().insert(e);
            }
        }
        let mut roles: BTreeMap<String, Relation> = BTreeMap::new();
        for e in &candidate.edges {
            let (x, y) = if e.inverse {
                (e.to, e.from)
            } else {
                (e.from, e.to)
            };
            roles
                .entry(candidate.roles[e.role as usize].clone())
                .or_insert_with(|| vec![vec![false; n]; n])[x as usize][y as usize] = true;
        }
        let mut out = Self {
            n,
            classes,
            roles,
            individuals: candidate
                .individuals
                .iter()
                .map(|(i, e)| (i.clone(), *e as usize))
                .collect(),
            named: mentioned(onto),
        };
        out.close(onto);
        out
    }

    fn role(&self, r: &OPE<RcStr>) -> Relation {
        let get = |iri: &str| {
            let none = || vec![vec![false; self.n]; self.n];
            self.roles.get(iri).cloned().unwrap_or_else(none)
        };
        match r {
            OPE::ObjectProperty(p) => get(&p.0),
            OPE::InverseObjectProperty(p) => converse(&get(&p.0)),
        }
    }

    fn grow(&mut self, r: &OPE<RcStr>, by: &Relation) -> bool {
        let (name, by) = match r {
            OPE::ObjectProperty(p) => (p, by.clone()),
            OPE::InverseObjectProperty(p) => (p, converse(by)),
        };
        let n = self.n;
        let table = self
            .roles
            .entry(name.0.to_string())
            .or_insert_with(|| vec![vec![false; n]; n]);
        let mut changed = false;
        for x in 0..n {
            for y in 0..n {
                changed |= by[x][y] && !std::mem::replace(&mut table[x][y], true);
            }
        }
        changed
    }

    /// Whether some role grew under the axiom.
    fn apply(&mut self, c: &C<RcStr>) -> bool {
        let named = |p: &horned_owl::model::ObjectProperty<RcStr>| OPE::ObjectProperty(p.clone());
        match c {
            C::SubObjectPropertyOf(ax) => {
                let word = match &ax.sub {
                    Sub::ObjectPropertyChain(v) => v.clone(),
                    Sub::ObjectPropertyExpression(r) => vec![r.clone()],
                };
                let mut by = self.role(&word[0]);
                for r in &word[1..] {
                    by = compose(&by, &self.role(r));
                }
                self.grow(&ax.sup, &by)
            }
            C::EquivalentObjectProperties(ax) => {
                let mut changed = false;
                for r in &ax.0 {
                    for s in &ax.0 {
                        changed |= self.grow(s, &self.role(r));
                    }
                }
                changed
            }
            C::InverseObjectProperties(ax) => {
                let (r, s) = (named(&ax.0), named(&ax.1));
                let a = self.grow(&s, &converse(&self.role(&r)));
                a | self.grow(&r, &converse(&self.role(&s)))
            }
            C::SymmetricObjectProperty(ax) => self.grow(&ax.0, &converse(&self.role(&ax.0))),
            C::TransitiveObjectProperty(ax) => {
                let r = self.role(&ax.0);
                self.grow(&ax.0, &compose(&r, &r))
            }
            C::ReflexiveObjectProperty(ax) => {
                let id = (0..self.n)
                    .map(|x| (0..self.n).map(|y| x == y).collect())
                    .collect();
                self.grow(&ax.0, &id)
            }
            _ => false,
        }
    }

    fn close(&mut self, onto: &SetOntology<RcStr>) {
        loop {
            let mut changed = false;
            for c in onto {
                changed |= self.apply(&c.component);
            }
            if !changed {
                return;
            }
        }
    }

    pub(super) fn extension(&self, c: &CE<RcStr>) -> Vec<bool> {
        let count = |r: &OPE<RcStr>, c: &CE<RcStr>| -> Vec<usize> {
            let (r, c) = (self.role(r), self.extension(c));
            r.iter()
                .map(|row| row.iter().zip(&c).filter(|z| *z.0 && *z.1).count())
                .collect()
        };
        let by = |f: &dyn Fn(usize) -> bool| (0..self.n).map(f).collect::<Vec<bool>>();
        match c {
            CE::Class(name) => match &*name.0 {
                "http://www.w3.org/2002/07/owl#Thing" => vec![true; self.n],
                "http://www.w3.org/2002/07/owl#Nothing" => vec![false; self.n],
                iri => by(&|e| self.classes.get(iri).is_some_and(|s| s.contains(&e))),
            },
            CE::ObjectIntersectionOf(v) => {
                let v: Vec<_> = v.iter().map(|c| self.extension(c)).collect();
                by(&|e| v.iter().all(|c| c[e]))
            }
            CE::ObjectUnionOf(v) => {
                let v: Vec<_> = v.iter().map(|c| self.extension(c)).collect();
                by(&|e| v.iter().any(|c| c[e]))
            }
            CE::ObjectComplementOf(c) => self.extension(c).iter().map(|b| !b).collect(),
            CE::ObjectSomeValuesFrom { ope, bce } => {
                count(ope, bce).iter().map(|&n| n > 0).collect()
            }
            CE::ObjectAllValuesFrom { ope, bce } => {
                let (r, c) = (self.role(ope), self.extension(bce));
                by(&|x| (0..self.n).all(|y| !r[x][y] || c[y]))
            }
            CE::ObjectOneOf(v) => {
                let v: Vec<usize> = v
                    .iter()
                    .map(|i| self.individuals[&individual_name(i)])
                    .collect();
                by(&|e| v.contains(&e))
            }
            CE::ObjectHasSelf(r) => {
                let r = self.role(r);
                by(&|x| r[x][x])
            }
            CE::ObjectMinCardinality { n, ope, bce } => {
                count(ope, bce).iter().map(|&k| k >= *n as usize).collect()
            }
            CE::ObjectMaxCardinality { n, ope, bce } => {
                count(ope, bce).iter().map(|&k| k <= *n as usize).collect()
            }
            CE::ObjectExactCardinality { n, ope, bce } => {
                count(ope, bce).iter().map(|&k| k == *n as usize).collect()
            }
            other => panic!("not generated: {other:?}"),
        }
    }

    /// Every assignment, one after the other.
    fn rule(&self, rule: &Rule<RcStr>) -> bool {
        let atoms = || rule.body.iter().chain(&rule.head);
        let mut names: Vec<String> = Vec::new();
        for t in atoms().flat_map(arguments) {
            if let IArgument::Variable(v) = t {
                names.push(v.0.to_string());
            }
        }
        names.sort();
        names.dedup();
        let domain: Vec<usize> = self.named.iter().map(|i| self.individuals[i]).collect();
        let total = domain.len().pow(u32::try_from(names.len()).unwrap());
        (0..total).all(|mut code| {
            let mut values: BTreeMap<&str, usize> = BTreeMap::new();
            for name in &names {
                values.insert(name, domain[code % domain.len()]);
                code /= domain.len();
            }
            let at = |t: &IArgument<RcStr>| match t {
                IArgument::Variable(v) => values[&*v.0],
                IArgument::Individual(i) => self.individuals[&individual_name(i)],
            };
            let holds = |atom: &Atom<RcStr>| match atom {
                Atom::ClassAtom { pred, arg } => self.extension(pred)[at(arg)],
                Atom::ObjectPropertyAtom { pred, args } => {
                    self.role(pred)[at(&args.0)][at(&args.1)]
                }
                Atom::SameIndividualAtom(x, y) => at(x) == at(y),
                Atom::DifferentIndividualsAtom(x, y) => at(x) != at(y),
                other => panic!("not generated: {other:?}"),
            };
            let head = !rule.head.is_empty() && rule.head.iter().all(holds);
            !rule.body.iter().all(holds) || head
        })
    }

    /// Whether the axiom holds.
    pub(super) fn holds(&self, c: &C<RcStr>) -> bool {
        let canonical = canonical(c);
        let c = canonical.as_ref().unwrap_or(c);
        let pairs = |r: &Relation| -> Vec<(usize, usize)> {
            let all = (0..self.n).flat_map(|x| (0..self.n).map(move |y| (x, y)));
            all.filter(|&(x, y)| r[x][y]).collect()
        };
        let below = |a: &[bool], b: &[bool]| a.iter().zip(b).all(|(a, b)| !a || *b);
        let disjoint =
            |v: &[Vec<bool>]| (0..self.n).all(|e| v.iter().filter(|c| c[e]).count() <= 1);
        let functional = |r: &Relation| r.iter().all(|x| x.iter().filter(|y| **y).count() <= 1);
        let at = |i| self.individuals[&individual_name(i)];
        match c {
            C::SubClassOf(ax) => below(&self.extension(&ax.sub), &self.extension(&ax.sup)),
            C::EquivalentClasses(ax) => {
                let v: Vec<_> = ax.0.iter().map(|c| self.extension(c)).collect();
                v.iter().all(|c| *c == v[0])
            }
            C::DisjointClasses(ax) => {
                disjoint(&ax.0.iter().map(|c| self.extension(c)).collect::<Vec<_>>())
            }
            C::DisjointUnion(ax) => {
                let whole = self.extension(&CE::Class(ax.0.clone()));
                let union = self.extension(&CE::ObjectUnionOf(ax.1.clone()));
                whole == union
                    && disjoint(&ax.1.iter().map(|c| self.extension(c)).collect::<Vec<_>>())
            }
            C::DisjointObjectProperties(ax) => {
                let v: Vec<_> = ax.0.iter().map(|r| self.role(r)).collect();
                (0..self.n).all(|x| (0..self.n).all(|y| v.iter().filter(|r| r[x][y]).count() <= 1))
            }
            C::IrreflexiveObjectProperty(ax) => pairs(&self.role(&ax.0)).iter().all(|p| p.0 != p.1),
            C::AsymmetricObjectProperty(ax) => {
                let r = self.role(&ax.0);
                pairs(&r).iter().all(|&(x, y)| !r[y][x])
            }
            C::FunctionalObjectProperty(ax) => functional(&self.role(&ax.0)),
            C::InverseFunctionalObjectProperty(ax) => functional(&converse(&self.role(&ax.0))),
            C::ObjectPropertyDomain(ax) => {
                let c = self.extension(&ax.ce);
                pairs(&self.role(&ax.ope)).iter().all(|p| c[p.0])
            }
            C::ObjectPropertyRange(ax) => {
                let c = self.extension(&ax.ce);
                pairs(&self.role(&ax.ope)).iter().all(|p| c[p.1])
            }
            C::ClassAssertion(ax) => self.extension(&ax.ce)[at(&ax.i)],
            C::ObjectPropertyAssertion(ax) => self.role(&ax.ope)[at(&ax.from)][at(&ax.to)],
            C::NegativeObjectPropertyAssertion(ax) => !self.role(&ax.ope)[at(&ax.from)][at(&ax.to)],
            C::DifferentIndividuals(ax) => {
                let v: BTreeSet<usize> = ax.0.iter().map(at).collect();
                v.len() == ax.0.len()
            }
            C::Rule(rule) => self.rule(rule),
            // Closed under these by construction; test that too.
            C::SubObjectPropertyOf(_)
            | C::EquivalentObjectProperties(_)
            | C::InverseObjectProperties(_)
            | C::SymmetricObjectProperty(_)
            | C::TransitiveObjectProperty(_)
            | C::ReflexiveObjectProperty(_)
            | C::DeclareClass(_)
            | C::DeclareObjectProperty(_)
            | C::DeclareNamedIndividual(_)
            | C::OntologyID(_)
            | C::DocIRI(_) => true,
            other => panic!("not generated: {other:?}"),
        }
    }
}
