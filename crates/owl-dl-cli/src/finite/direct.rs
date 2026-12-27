//! The checker as it was before `verify` got its index: every lookup scans the
//! stored model. Tests compare the two, so share no code with `verify`.
use super::{ALL, BOTTOM, C, CE, EMPTY, Model, OP, Ontology, Person, SP, TOP, kind};

impl Model {
    fn all(&self) -> u32 {
        (1 << self.size) - 1
    }
    fn class(&self, s: &str) -> u32 {
        match s {
            TOP => self.all(),
            BOTTOM => 0,
            _ => self
                .classes
                .get(s)
                .into_iter()
                .flatten()
                .fold(0, |v, i| v | (1 << i)),
        }
    }
    fn person(&self, a: &Person) -> Option<usize> {
        let Person::Named(x) = a else { return None };
        self.individuals.get(x.0.as_ref()).copied()
    }
    fn row(&self, p: &OP, i: usize) -> u32 {
        let (r, inverse) = match p {
            OP::ObjectProperty(x) => (x, false),
            OP::InverseObjectProperty(x) => (x, true),
        };
        match r.0.as_ref() {
            ALL => self.all(),
            EMPTY => 0,
            name => self
                .properties
                .get(name)
                .into_iter()
                .flatten()
                .fold(0, |set, &(a, b)| {
                    let (from, to) = if inverse { (b, a) } else { (a, b) };
                    if i == from { set | (1 << to) } else { set }
                }),
        }
    }
    fn image(&self, p: &OP, mut set: u32) -> u32 {
        let mut out = 0;
        while set != 0 {
            out |= self.row(p, set.trailing_zeros() as usize);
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
            CE::ObjectHasSelf(p) => self.select(|i| self.row(p, i) & (1 << i) != 0),
            CE::ObjectHasValue { ope, i } => {
                let bit = 1 << self.person(i)?;
                self.select(|x| self.row(ope, x) & bit != 0)
            }
            CE::ObjectSomeValuesFrom { ope, bce } => {
                let f = self.ext(bce)?;
                self.select(|i| self.row(ope, i) & f != 0)
            }
            CE::ObjectAllValuesFrom { ope, bce } => {
                let f = self.ext(bce)?;
                self.select(|i| self.row(ope, i) & !f == 0)
            }
            CE::ObjectMinCardinality { n, ope, bce }
            | CE::ObjectMaxCardinality { n, ope, bce }
            | CE::ObjectExactCardinality { n, ope, bce } => {
                let f = self.ext(bce)?;
                self.select(|i| {
                    let count = (self.row(ope, i) & f).count_ones();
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
                self.row(&x.ope, self.person(&x.from)?) & (1 << self.person(&x.to)?) != 0
            }
            C::NegativeObjectPropertyAssertion(x) => {
                self.row(&x.ope, self.person(&x.from)?) & (1 << self.person(&x.to)?) == 0
            }
            C::ObjectPropertyDomain(x) => {
                let v = self.ext(&x.ce)?;
                d.all(|i| self.row(&x.ope, i) == 0 || v & (1 << i) != 0)
            }
            C::ObjectPropertyRange(x) => self.image(&x.ope, self.all()) & !self.ext(&x.ce)? == 0,
            C::SubObjectPropertyOf(x) => d.all(|i| {
                let targets = match &x.sub {
                    SP::ObjectPropertyExpression(p) => self.row(p, i),
                    SP::ObjectPropertyChain(ps) => {
                        ps.iter().fold(1 << i, |set, p| self.image(p, set))
                    }
                };
                targets & !self.row(&x.sup, i) == 0
            }),
            C::EquivalentObjectProperties(x) => d.all(|i| {
                x.0.windows(2)
                    .all(|p| self.row(&p[0], i) == self.row(&p[1], i))
            }),
            C::InverseObjectProperties(x) => d.all(|i| {
                self.row(&OP::ObjectProperty(x.0.clone()), i)
                    == self.row(&OP::InverseObjectProperty(x.1.clone()), i)
            }),
            C::SymmetricObjectProperty(x) => d.all(|i| {
                (0..self.size)
                    .all(|j| ((self.row(&x.0, i) >> j) & 1) == ((self.row(&x.0, j) >> i) & 1))
            }),
            C::IrreflexiveObjectProperty(x) => d.all(|i| self.row(&x.0, i) & (1 << i) == 0),
            C::TransitiveObjectProperty(x) => d.all(|i| {
                let row = self.row(&x.0, i);
                self.image(&x.0, row) & !row == 0
            }),
            _ => return None,
        })
    }
    /// The error says what failed first. Axioms are visited in no fixed order.
    pub(super) fn check_direct(&self, onto: &Ontology, query: &[String]) -> Result<(), String> {
        // The bit sets below rely on both range checks.
        if !(1..=16).contains(&self.size) {
            return Err(format!("size {} is not 1 through 16", self.size));
        }
        let mut elements = (self.classes.values().flatten())
            .chain(self.properties.values().flatten().flat_map(|(i, j)| [i, j]))
            .chain(self.individuals.values());
        if let Some(i) = elements.find(|&&i| i >= self.size) {
            return Err(format!("element {i} is outside size {}", self.size));
        }
        for ac in onto {
            match self.holds(&ac.component) {
                Some(true) => (),
                Some(false) => return Err(format!("{} does not hold", kind(&ac.component))),
                None => return Err(format!("{} cannot be evaluated", kind(&ac.component))),
            }
        }
        let witness = match query {
            [] => true,
            [c] => self.class(c) != 0,
            [c, d] => self.class(c) & !self.class(d) != 0,
            _ => false,
        };
        if witness {
            Ok(())
        } else {
            Err("no element answers the query".into())
        }
    }
}
