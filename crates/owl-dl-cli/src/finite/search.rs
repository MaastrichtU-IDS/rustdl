//! Ground the original components over one domain. Each class expression
//! yields one literal per element. No solver state survives a size change.
use super::{ALL, BOTTOM, C, CE, EMPTY, Instant, Model, OP, Ontology, Person, SP, TOP};
use batsat::{Callbacks, Lit, Solver, SolverInterface, lbool};
use horned_owl::model::Kinded;
use std::collections::HashMap;

struct Deadline(Instant);
impl Callbacks for Deadline {
    fn stop(&self) -> bool {
        Instant::now() >= self.0
    }
}
pub(super) enum Stop {
    Limit,
    Unsupported(String),
}
type Result<T> = std::result::Result<T, Stop>;

#[derive(Hash, Eq, PartialEq)]
enum Atom {
    Class(String, usize),
    Edge(String, usize, usize),
    Name(String, usize),
}
struct Search {
    b: Solver<Deadline>,
    yes: Lit,
    n: usize,
    end: Instant,
    vars: HashMap<Atom, Lit>,
}
impl Search {
    fn atom(&mut self, a: Atom) -> Lit {
        *self
            .vars
            .entry(a)
            .or_insert_with(|| Lit::new(self.b.new_var_default(), true))
    }
    fn emit(&mut self, mut clause: Vec<Lit>) {
        self.b.add_clause_reuse(&mut clause);
    }
    fn and(&mut self, mut a: Vec<Lit>) -> Lit {
        if a.contains(&!self.yes) {
            return !self.yes;
        }
        a.retain(|v| *v != self.yes);
        match a.len() {
            0 => return self.yes,
            1 => return a[0],
            _ => (),
        }
        let x = Lit::new(self.b.new_var_default(), true);
        for l in &mut a {
            self.emit(vec![!x, *l]);
            *l = !*l;
        }
        a.push(x);
        self.emit(a);
        x
    }
    fn or(&mut self, a: Vec<Lit>) -> Lit {
        !self.and(a.into_iter().map(|x| !x).collect())
    }
    fn class(&mut self, s: &str, i: usize) -> Lit {
        match s {
            TOP => self.yes,
            BOTTOM => !self.yes,
            _ => self.atom(Atom::Class(s.into(), i)),
        }
    }
    fn edge(&mut self, property: &OP, i: usize, j: usize) -> Lit {
        let (role, from, to) = match property {
            OP::ObjectProperty(role) => (role, i, j),
            OP::InverseObjectProperty(role) => (role, j, i),
        };
        match role.0.as_ref() {
            ALL => self.yes,
            EMPTY => !self.yes,
            s => self.atom(Atom::Edge(s.into(), from, to)),
        }
    }
    fn name(&mut self, a: &Person) -> Result<Vec<Lit>> {
        let Person::Named(x) = a else {
            return Err(Stop::Unsupported("anonymous individual".into()));
        };
        let row: Vec<_> = (0..self.n)
            .map(|i| self.atom(Atom::Name(x.0.to_string(), i)))
            .collect();
        self.emit(row.clone());
        for (i, &v) in row.iter().enumerate() {
            for &w in &row[..i] {
                self.emit(vec![!v, !w]);
            }
        }
        Ok(row)
    }
    fn ext(&mut self, expr: &CE) -> Result<Vec<Lit>> {
        if Instant::now() >= self.end {
            return Err(Stop::Limit);
        }
        let domain = 0..self.n;
        Ok(match expr {
            CE::Class(x) => domain.map(|i| self.class(x.0.as_ref(), i)).collect(),
            CE::ObjectComplementOf(x) => self.ext(x)?.into_iter().map(|l| !l).collect(),
            CE::ObjectHasSelf(role) => domain.map(|i| self.edge(role, i, i)).collect(),
            CE::ObjectIntersectionOf(xs) | CE::ObjectUnionOf(xs) => {
                let rows = xs.iter().map(|x| self.ext(x)).collect::<Result<Vec<_>>>()?;
                domain
                    .map(|i| {
                        let v = rows.iter().map(|r| r[i]).collect();
                        if matches!(expr, CE::ObjectIntersectionOf(_)) {
                            self.and(v)
                        } else {
                            self.or(v)
                        }
                    })
                    .collect()
            }
            CE::ObjectOneOf(xs) => {
                let rows = xs
                    .iter()
                    .map(|x| self.name(x))
                    .collect::<Result<Vec<_>>>()?;
                domain
                    .map(|i| self.or(rows.iter().map(|r| r[i]).collect()))
                    .collect()
            }
            _ => {
                // Universals exclude counterexamples. Exact counts require
                // both adjacent thresholds, including for cardinality zero.
                let (role, fill, k) = match expr {
                    CE::ObjectHasValue { ope, i } => (ope, self.name(i)?, 1),
                    CE::ObjectSomeValuesFrom { ope, bce } => (ope, self.ext(bce)?, 1),
                    CE::ObjectAllValuesFrom { ope, bce } => {
                        (ope, self.ext(bce)?.into_iter().map(|l| !l).collect(), 0)
                    }
                    CE::ObjectMinCardinality { n, ope, bce }
                    | CE::ObjectMaxCardinality { n, ope, bce }
                    | CE::ObjectExactCardinality { n, ope, bce } => {
                        (ope, self.ext(bce)?, *n as usize)
                    }
                    _ => return Err(Stop::Unsupported(format!("class expression {expr:?}"))),
                };
                let k = k.min(self.n + 1);
                let threshold = k + usize::from(matches!(
                    expr,
                    CE::ObjectMaxCardinality { .. }
                        | CE::ObjectExactCardinality { .. }
                        | CE::ObjectAllValuesFrom { .. }
                ));
                domain
                    .map(|i| {
                        // dp[t] iff at least t distinct targets seen so far qualify.
                        let mut dp = vec![!self.yes; self.n + 2];
                        dp[0] = self.yes;
                        for (j, &member) in fill.iter().enumerate() {
                            let edge = self.edge(role, i, j);
                            let witness = self.and(vec![edge, member]);
                            for t in (1..=(j + 1).min(threshold)).rev() {
                                let hit = self.and(vec![witness, dp[t - 1]]);
                                dp[t] = self.or(vec![dp[t], hit]);
                            }
                        }
                        let upper = !dp.get(k + 1).copied().unwrap_or(!self.yes);
                        match expr {
                            CE::ObjectAllValuesFrom { .. } | CE::ObjectMaxCardinality { .. } => {
                                upper
                            }
                            CE::ObjectExactCardinality { .. } => self.and(vec![dp[k], upper]),
                            _ => dp[k],
                        }
                    })
                    .collect()
            }
        })
    }
    fn relate(&mut self, rows: &[Vec<Lit>], disjoint: bool) -> Result<()> {
        for (k, row) in rows.iter().enumerate() {
            if Instant::now() >= self.end {
                return Err(Stop::Limit);
            }
            for prev in &rows[..k] {
                for (&a, &b) in row.iter().zip(prev) {
                    if disjoint {
                        self.emit(vec![!a, !b]);
                    } else {
                        self.equal(a, b);
                    }
                }
            }
        }
        Ok(())
    }
    fn equal(&mut self, a: Lit, b: Lit) {
        self.emit(vec![!a, b]);
        self.emit(vec![a, !b]);
    }
    fn axiom(&mut self, component: &C) -> Result<()> {
        let domain = 0..self.n;
        match component {
            C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::DeclareAnnotationProperty(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_)
            | C::DeclareClass(_)
            | C::DeclareObjectProperty(_) => (),
            C::DeclareNamedIndividual(x) => {
                self.name(&Person::Named(x.0.clone()))?;
            }
            C::SubClassOf(x) => {
                for (left, right) in self.ext(&x.sub)?.into_iter().zip(self.ext(&x.sup)?) {
                    self.emit(vec![!left, right]);
                }
            }
            C::EquivalentClasses(x) => {
                let rows =
                    x.0.iter()
                        .map(|expr| self.ext(expr))
                        .collect::<Result<Vec<_>>>()?;
                self.relate(&rows, false)?;
            }
            C::DisjointClasses(x) => {
                let rows =
                    x.0.iter()
                        .map(|expr| self.ext(expr))
                        .collect::<Result<Vec<_>>>()?;
                self.relate(&rows, true)?;
            }
            C::SameIndividual(x) => {
                let rows =
                    x.0.iter()
                        .map(|person| self.name(person))
                        .collect::<Result<Vec<_>>>()?;
                self.relate(&rows, false)?;
            }
            C::DifferentIndividuals(x) => {
                let rows =
                    x.0.iter()
                        .map(|person| self.name(person))
                        .collect::<Result<Vec<_>>>()?;
                self.relate(&rows, true)?;
            }
            C::ClassAssertion(x) => {
                for (left, right) in self.name(&x.i)?.into_iter().zip(self.ext(&x.ce)?) {
                    self.emit(vec![!left, right]);
                }
            }
            C::ObjectPropertyAssertion(_) | C::NegativeObjectPropertyAssertion(_) => {
                let (property, left, right, positive) = match component {
                    C::ObjectPropertyAssertion(x) => (&x.ope, &x.from, &x.to, true),
                    C::NegativeObjectPropertyAssertion(x) => (&x.ope, &x.from, &x.to, false),
                    _ => unreachable!(),
                };
                let (from, to) = (self.name(left)?, self.name(right)?);
                for i in domain.clone() {
                    for j in domain.clone() {
                        let edge = self.edge(property, i, j);
                        self.emit(vec![!from[i], !to[j], if positive { edge } else { !edge }]);
                    }
                }
            }
            C::ObjectPropertyDomain(_) | C::ObjectPropertyRange(_) => {
                let (property, parts, is_domain) = match component {
                    C::ObjectPropertyDomain(x) => (&x.ope, self.ext(&x.ce)?, true),
                    C::ObjectPropertyRange(x) => (&x.ope, self.ext(&x.ce)?, false),
                    _ => unreachable!(),
                };
                for i in domain.clone() {
                    for j in domain.clone() {
                        let edge = self.edge(property, i, j);
                        self.emit(vec![!edge, parts[if is_domain { i } else { j }]]);
                    }
                }
            }
            _ => {
                for i in domain.clone() {
                    for j in domain.clone() {
                        match component {
                            C::IrreflexiveObjectProperty(x) => {
                                let edge = self.edge(&x.0, i, i);
                                self.emit(vec![!edge]);
                            }
                            C::SymmetricObjectProperty(x) => {
                                let left = self.edge(&x.0, i, j);
                                let right = self.edge(&x.0, j, i);
                                self.equal(left, right);
                            }
                            C::InverseObjectProperties(x) => {
                                let left = self.edge(&OP::ObjectProperty(x.0.clone()), i, j);
                                let right = self.edge(&OP::ObjectProperty(x.1.clone()), j, i);
                                self.equal(left, right);
                            }
                            C::EquivalentObjectProperties(x) if x.0.len() == 2 => {
                                let left = self.edge(&x.0[0], i, j);
                                let right = self.edge(&x.0[1], i, j);
                                self.equal(left, right);
                            }
                            C::TransitiveObjectProperty(x) => self.chain(&x.0, &x.0, &x.0, i, j),
                            C::SubObjectPropertyOf(x) => match &x.sub {
                                SP::ObjectPropertyExpression(property) => {
                                    let left = self.edge(property, i, j);
                                    let right = self.edge(&x.sup, i, j);
                                    self.emit(vec![!left, right]);
                                }
                                SP::ObjectPropertyChain(parts) if parts.len() == 2 => {
                                    self.chain(&parts[0], &parts[1], &x.sup, i, j);
                                }
                                SP::ObjectPropertyChain(_) => {
                                    return Err(Stop::Unsupported(
                                        "expected two properties in chain".into(),
                                    ));
                                }
                            },
                            _ => return Err(Stop::Unsupported(format!("{:?}", component.kind()))),
                        }
                    }
                }
            }
        }
        Ok(())
    }
    fn chain(&mut self, first: &OP, second: &OP, sup: &OP, i: usize, j: usize) {
        let conclusion = self.edge(sup, i, j);
        for k in 0..self.n {
            let left = self.edge(first, i, k);
            let right = self.edge(second, k, j);
            self.emit(vec![!left, !right, conclusion]);
        }
    }
}
pub(super) fn find(
    onto: &Ontology,
    query: &[String],
    n: usize,
    end: Instant,
) -> Result<Option<Model>> {
    let mut solver = Solver::new(batsat::SolverOpts::default(), Deadline(end));
    let yes = Lit::new(solver.new_var_default(), true);
    let mut search = Search {
        b: solver,
        yes,
        n,
        end,
        vars: HashMap::new(),
    };
    search.emit(vec![yes]);
    for ac in onto {
        if Instant::now() >= end {
            return Err(Stop::Limit);
        }
        search.axiom(&ac.component)?;
    }
    // Any witness can be renamed to domain element zero.
    for (i, name) in query.iter().enumerate() {
        let lit = search.class(name, 0);
        search.emit(vec![if i == 0 { lit } else { !lit }]);
    }
    let solved = search.b.solve_limited(&[]);
    if Instant::now() >= end || solved == lbool::UNDEF {
        return Err(Stop::Limit);
    }
    if solved == lbool::FALSE {
        return Ok(None);
    }
    let mut model = Model {
        size: n,
        ..Model::default()
    };
    for (atom, lit) in search.vars {
        if search.b.value_lit(lit) == lbool::TRUE {
            match atom {
                Atom::Class(x, i) => {
                    model.classes.entry(x).or_default().insert(i);
                }
                Atom::Edge(x, i, j) => {
                    model.properties.entry(x).or_default().insert((i, j));
                }
                Atom::Name(x, i) => {
                    model.individuals.insert(x, i);
                }
            }
        }
    }
    Ok(Some(model))
}
