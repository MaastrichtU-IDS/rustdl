//! Direct semantics on a concrete interpretation. Class extensions and
//! property rows are bit sets, read from the model once per check. Unknown
//! syntax or missing names fail closed.
use super::{ALL, BOTTOM, C, CE, EMPTY, Model, OP, Ontology, Person, SP, TOP, kind};
use std::collections::HashMap;

const MAX: usize = 16;
/// Entry `i` is the set of successors of element `i`. Unused entries are empty.
type Rows = [u32; MAX];

/// The model by name. A name without an entry has an empty extension.
struct Index<'a> {
    size: usize,
    classes: HashMap<&'a str, u32>,
    /// Successors, then predecessors.
    properties: HashMap<&'a str, [Rows; 2]>,
    individuals: HashMap<&'a str, usize>,
}

impl<'a> Index<'a> {
    /// The size and every element must be in range.
    fn new(model: &'a Model) -> Self {
        let classes = model.classes.iter().map(|(name, members)| {
            let set = members.iter().fold(0, |set, i| set | (1 << i));
            (name.as_str(), set)
        });
        let properties = model.properties.iter().map(|(name, edges)| {
            let mut rows = [[0; MAX]; 2];
            for &(i, j) in edges {
                rows[0][i] |= 1 << j;
                rows[1][j] |= 1 << i;
            }
            (name.as_str(), rows)
        });
        let individuals = model.individuals.iter();
        Self {
            size: model.size,
            classes: classes.collect(),
            properties: properties.collect(),
            individuals: individuals.map(|(name, &i)| (name.as_str(), i)).collect(),
        }
    }
    fn all(&self) -> u32 {
        (1 << self.size) - 1
    }
    fn class(&self, s: &str) -> u32 {
        match s {
            TOP => self.all(),
            BOTTOM => 0,
            _ => self.classes.get(s).copied().unwrap_or(0),
        }
    }
    fn person(&self, a: &Person) -> Option<usize> {
        let Person::Named(x) = a else { return None };
        self.individuals.get(x.0.as_ref()).copied()
    }
    fn rows(&self, p: &OP) -> Rows {
        let (r, inverse) = match p {
            OP::ObjectProperty(x) => (x, false),
            OP::InverseObjectProperty(x) => (x, true),
        };
        let mut rows = [0; MAX];
        match r.0.as_ref() {
            ALL => rows[..self.size].fill(self.all()),
            EMPTY => (),
            name => {
                if let Some(both) = self.properties.get(name) {
                    rows = both[usize::from(inverse)];
                }
            }
        }
        rows
    }
    fn image(rows: &Rows, mut set: u32) -> u32 {
        let mut out = 0;
        while set != 0 {
            out |= rows[set.trailing_zeros() as usize];
            set &= set - 1;
        }
        out
    }
    fn select(&self, pred: impl Fn(usize) -> bool) -> u32 {
        (0..self.size)
            .filter(|&i| pred(i))
            .fold(0, |v, i| v | (1 << i))
    }
    fn ext(&self, c: &CE) -> Option<u32> {
        Some(match c {
            CE::Class(x) => self.class(x.0.as_ref()),
            CE::ObjectIntersectionOf(xs) => xs
                .iter()
                .try_fold(self.all(), |v, x| Some(v & self.ext(x)?))?,
            CE::ObjectUnionOf(xs) => xs.iter().try_fold(0, |v, x| Some(v | self.ext(x)?))?,
            CE::ObjectComplementOf(x) => self.all() ^ self.ext(x)?,
            CE::ObjectOneOf(xs) => xs
                .iter()
                .try_fold(0, |v, x| Some(v | (1 << self.person(x)?)))?,
            CE::ObjectHasSelf(p) => {
                let rows = self.rows(p);
                self.select(|i| rows[i] & (1 << i) != 0)
            }
            CE::ObjectHasValue { ope, i } => {
                let bit = 1 << self.person(i)?;
                let rows = self.rows(ope);
                self.select(|x| rows[x] & bit != 0)
            }
            CE::ObjectSomeValuesFrom { ope, bce } => {
                let (f, rows) = (self.ext(bce)?, self.rows(ope));
                self.select(|i| rows[i] & f != 0)
            }
            CE::ObjectAllValuesFrom { ope, bce } => {
                let (f, rows) = (self.ext(bce)?, self.rows(ope));
                self.select(|i| rows[i] & !f == 0)
            }
            CE::ObjectMinCardinality { n, ope, bce }
            | CE::ObjectMaxCardinality { n, ope, bce }
            | CE::ObjectExactCardinality { n, ope, bce } => {
                let (f, rows) = (self.ext(bce)?, self.rows(ope));
                self.select(|i| {
                    let count = (rows[i] & f).count_ones();
                    match c {
                        CE::ObjectMinCardinality { .. } => count >= *n,
                        CE::ObjectMaxCardinality { .. } => count <= *n,
                        _ => count == *n,
                    }
                })
            }
            _ => return None,
        })
    }
    fn holds(&self, c: &C) -> Option<bool> {
        let mut d = 0..self.size;
        Some(match c {
            C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::DeclareAnnotationProperty(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_)
            | C::DeclareClass(_)
            | C::DeclareObjectProperty(_) => true,
            C::DeclareNamedIndividual(x) => self.individuals.contains_key(x.0.0.as_ref()),
            C::SubClassOf(x) => self.ext(&x.sub)? & !self.ext(&x.sup)? == 0,
            C::EquivalentClasses(x) => {
                let v = self.ext(x.0.first()?)?;
                x.0.iter().all(|e| self.ext(e) == Some(v))
            }
            C::DisjointClasses(x) => {
                let mut seen = 0;
                for e in &x.0 {
                    let v = self.ext(e)?;
                    if seen & v != 0 {
                        return Some(false);
                    }
                    seen |= v;
                }
                true
            }
            C::SameIndividual(x) => {
                let i = self.person(x.0.first()?)?;
                x.0.iter().all(|a| self.person(a) == Some(i))
            }
            C::DifferentIndividuals(x) => {
                let mut seen = 0;
                for a in &x.0 {
                    seen |= 1u32 << self.person(a)?;
                }
                seen.count_ones() as usize == x.0.len()
            }
            C::ClassAssertion(x) => self.ext(&x.ce)? & (1 << self.person(&x.i)?) != 0,
            C::ObjectPropertyAssertion(x) => {
                self.rows(&x.ope)[self.person(&x.from)?] & (1 << self.person(&x.to)?) != 0
            }
            C::NegativeObjectPropertyAssertion(x) => {
                self.rows(&x.ope)[self.person(&x.from)?] & (1 << self.person(&x.to)?) == 0
            }
            C::ObjectPropertyDomain(x) => {
                let (v, rows) = (self.ext(&x.ce)?, self.rows(&x.ope));
                d.all(|i| rows[i] == 0 || v & (1 << i) != 0)
            }
            C::ObjectPropertyRange(x) => {
                Self::image(&self.rows(&x.ope), self.all()) & !self.ext(&x.ce)? == 0
            }
            C::SubObjectPropertyOf(x) => {
                let sup = self.rows(&x.sup);
                let parts: Vec<Rows> = match &x.sub {
                    SP::ObjectPropertyExpression(p) => vec![self.rows(p)],
                    SP::ObjectPropertyChain(ps) => ps.iter().map(|p| self.rows(p)).collect(),
                };
                d.all(|i| {
                    let targets = parts.iter().fold(1 << i, |set, p| Self::image(p, set));
                    targets & !sup[i] == 0
                })
            }
            C::EquivalentObjectProperties(x) => {
                x.0.windows(2).all(|p| self.rows(&p[0]) == self.rows(&p[1]))
            }
            C::InverseObjectProperties(x) => {
                self.rows(&OP::ObjectProperty(x.0.clone()))
                    == self.rows(&OP::InverseObjectProperty(x.1.clone()))
            }
            C::SymmetricObjectProperty(x) => {
                let rows = self.rows(&x.0);
                d.all(|i| (0..self.size).all(|j| (rows[i] >> j) & 1 == (rows[j] >> i) & 1))
            }
            C::IrreflexiveObjectProperty(x) => {
                let rows = self.rows(&x.0);
                d.all(|i| rows[i] & (1 << i) == 0)
            }
            C::TransitiveObjectProperty(x) => {
                let rows = self.rows(&x.0);
                d.all(|i| Self::image(&rows, rows[i]) & !rows[i] == 0)
            }
            _ => return None,
        })
    }
}

impl Model {
    /// The error says what failed first. Axioms are visited in no fixed order.
    pub(super) fn check(&self, onto: &Ontology, query: &[String]) -> Result<(), String> {
        // The index relies on both range checks.
        if !(1..=MAX).contains(&self.size) {
            return Err(format!("size {} is not 1 through {MAX}", self.size));
        }
        let mut elements = (self.classes.values().flatten())
            .chain(self.properties.values().flatten().flat_map(|(i, j)| [i, j]))
            .chain(self.individuals.values());
        if let Some(i) = elements.find(|&&i| i >= self.size) {
            return Err(format!("element {i} is outside size {}", self.size));
        }
        let index = Index::new(self);
        for ac in onto {
            match index.holds(&ac.component) {
                Some(true) => (),
                Some(false) => return Err(format!("{} does not hold", kind(&ac.component))),
                None => return Err(format!("{} cannot be evaluated", kind(&ac.component))),
            }
        }
        let witness = match query {
            [] => true,
            [c] => index.class(c) != 0,
            [c, d] => index.class(c) & !index.class(d) != 0,
            _ => false,
        };
        if witness {
            Ok(())
        } else {
            Err("no element answers the query".into())
        }
    }
}
