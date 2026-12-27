//! Ground a plan over one domain and solve it. Each condition yields one
//! literal per element. No solver state survives a size change.
use super::plan::{F, Key, Kind, Plan, Rule};
use super::{ALL, EMPTY, Instant, Iri, Model, OP};
use batsat::{Callbacks, ClauseKind, Lit, Solver, SolverInterface, lbool};
use std::{collections::HashMap, ops::RangeInclusive, rc::Rc};

struct Budget {
    end: Instant,
    conflicts: usize,
}
impl Callbacks for Budget {
    fn on_new_clause(&mut self, _: &[Lit], kind: ClauseKind) {
        if kind == ClauseKind::Learnt {
            self.conflicts = self.conflicts.saturating_sub(1);
        }
    }
    fn stop(&self) -> bool {
        self.conflicts == 0 || Instant::now() >= self.end
    }
}
pub(super) enum Stop {
    Limit,
    /// This size used up its allowance. It may or may not have a model.
    Open,
    Unsupported(String),
}
type Result<T> = std::result::Result<T, Stop>;
type Row = Rc<[Lit]>;

struct Search<'a> {
    b: Solver<Budget>,
    yes: Lit,
    n: usize,
    end: Instant,
    buffer: Vec<Lit>,
    /// One literal per element or, for a role, per pair.
    vars: HashMap<Key, Row>,
    /// Individuals in order of first use, for `name`.
    names: Vec<Row>,
    /// The lowest interchangeable element: one if zero answers a query.
    first: usize,
    /// Conditions encoded so far.
    rows: HashMap<&'a F, Row>,
}
impl<'a> Search<'a> {
    fn var(&mut self) -> Lit {
        Lit::new(self.b.new_var_default(), true)
    }
    fn emit(&mut self, clause: &[Lit], more: &[Lit]) {
        self.buffer.clear();
        self.buffer.extend(clause);
        self.buffer.extend(more);
        self.b.add_clause_reuse(&mut self.buffer);
    }
    fn vars(&mut self, kind: Kind, iri: &Iri) -> Row {
        let key = (kind, iri.clone());
        if let Some(row) = self.vars.get(&key) {
            return row.clone();
        }
        let n = self.n;
        let row: Row = match kind {
            Kind::Class | Kind::Name => (0..n).map(|_| self.var()).collect(),
            Kind::Role => (0..n * n).map(|_| self.var()).collect(),
            Kind::Inverse => {
                let row = self.vars(Kind::Role, iri);
                (0..n * n).map(|k| row[k % n * n + k / n]).collect()
            }
        };
        if kind == Kind::Name {
            self.name(&row);
        }
        self.vars.insert(key, row.clone());
        row
    }
    /// Exactly one element. Elements are interchangeable apart from zero in a
    /// query, so number them in the order in which the individuals first use
    /// them: a new element must directly follow the ones in use.
    fn name(&mut self, row: &Row) {
        self.emit(row, &[]);
        for (i, &v) in row.iter().enumerate() {
            for &w in &row[..i] {
                self.emit(&[!v, !w], &[]);
            }
        }
        // Later individuals add many clauses and rarely a new element.
        if self.names.len() < self.n {
            for i in self.first + 1..self.n {
                let before: Vec<_> = self.names.iter().map(|x| x[i - 1]).collect();
                self.emit(&before, &[!row[i]]);
            }
            self.names.push(row.clone());
        }
    }
    /// All pairs, row by row.
    fn edges(&mut self, role: &OP) -> Row {
        let (kind, r) = match role {
            OP::ObjectProperty(r) => (Kind::Role, r),
            OP::InverseObjectProperty(r) => (Kind::Inverse, r),
        };
        match r.0.as_ref() {
            ALL => vec![self.yes; self.n * self.n].into(),
            EMPTY => vec![!self.yes; self.n * self.n].into(),
            _ => self.vars(kind, &r.0),
        }
    }
    /// Literals that each imply the condition at their element. The converse
    /// is not encoded: conditions occur only where they are required.
    fn row(&mut self, f: &'a F) -> Result<Row> {
        let sign = |row: &Row, yes: bool| row.iter().map(|&l| if yes { l } else { !l }).collect();
        Ok(match f {
            F::Const(yes) => sign(&vec![self.yes; self.n].into(), *yes),
            F::Is((kind, iri), yes) => sign(&self.vars(*kind, iri), *yes),
            F::Loop(role, yes) => {
                let edges = self.edges(role);
                sign(&edges.iter().copied().step_by(self.n + 1).collect(), *yes)
            }
            _ => {
                if let Some(row) = self.rows.get(f) {
                    return Ok(row.clone());
                }
                let row: Row = (0..self.n).map(|_| self.var()).collect();
                self.require(row.iter().map(|&l| vec![!l]).collect(), f)?;
                self.rows.insert(f, row.clone());
                row
            }
        })
    }
    /// At each element the clause or the condition holds.
    fn require(&mut self, mut clauses: Vec<Vec<Lit>>, f: &'a F) -> Result<()> {
        if Instant::now() >= self.end {
            return Err(Stop::Limit);
        }
        let n = self.n;
        match f {
            F::And(parts) => {
                for part in parts {
                    self.require(clauses.clone(), part)?;
                }
            }
            F::Or(parts) => {
                // One conjunctive part can take the others as its premise.
                let conjunctive = |f: &F| matches!(f, F::And(_) | F::AllBut(..) | F::Value(..));
                let last = parts.iter().rposition(conjunctive);
                for (_, part) in parts.iter().enumerate().filter(|(k, _)| Some(*k) != last) {
                    let row = self.row(part)?;
                    clauses.iter_mut().zip(&*row).for_each(|(c, &l)| c.push(l));
                }
                match last {
                    Some(k) => self.require(clauses, &parts[k])?,
                    None => clauses.iter().for_each(|c| self.emit(c, &[])),
                }
            }
            F::Value(role, a) => {
                let (edges, a) = (self.edges(role), self.vars(Kind::Name, a));
                for (i, clause) in clauses.iter().enumerate() {
                    for j in 0..n {
                        self.emit(clause, &[!a[j], edges[i * n + j]]);
                    }
                }
            }
            F::AllBut(k, role, fill) => {
                let (edges, fill) = (self.edges(role), self.row(fill)?);
                for (clause, edges) in clauses.iter().zip(edges.chunks(n)) {
                    if *k == 0 {
                        for (&edge, &fill) in edges.iter().zip(&*fill) {
                            self.emit(clause, &[!edge, fill]);
                        }
                        continue;
                    }
                    let mut failing = vec![];
                    for (&edge, &fill) in edges.iter().zip(&*fill) {
                        let fails = self.var();
                        self.emit(&[!edge, fill, fails], &[]);
                        failing.push(fails);
                    }
                    let above = self.count(&failing, k + 1, false);
                    self.emit(clause, &[!above]);
                }
            }
            F::AtLeast(k, role, fill) => {
                let (edges, fill) = (self.edges(role), self.row(fill)?);
                for (clause, edges) in clauses.iter().zip(edges.chunks(n)) {
                    let mut witnesses = vec![];
                    for (&edge, &fill) in edges.iter().zip(&*fill) {
                        let witness = self.var();
                        self.emit(&[!witness, edge], &[]);
                        self.emit(&[!witness, fill], &[]);
                        witnesses.push(witness);
                    }
                    if *k > 1 {
                        witnesses = vec![self.count(&witnesses, *k, true)];
                    }
                    self.emit(clause, &witnesses);
                }
            }
            _ => {
                let row = self.row(f)?;
                for (clause, &l) in clauses.iter().zip(&*row) {
                    self.emit(clause, &[l]);
                }
            }
        }
        Ok(())
    }
    /// A literal for "at least `k` of these". With `needs` it implies the
    /// count, otherwise the count implies it.
    fn count(&mut self, of: &[Lit], k: usize, needs: bool) -> Lit {
        if k > of.len() {
            return !self.yes;
        }
        // seen[t] stands for at least t among the literals so far.
        let mut seen = vec![!self.yes; k + 1];
        seen[0] = self.yes;
        for (j, &l) in of.iter().enumerate() {
            for t in (1..=k.min(j + 1)).rev() {
                let next = self.var();
                if needs {
                    self.emit(&[!next, seen[t], l], &[]);
                    self.emit(&[!next, seen[t], seen[t - 1]], &[]);
                } else {
                    self.emit(&[!seen[t], next], &[]);
                    self.emit(&[!l, !seen[t - 1], next], &[]);
                }
                seen[t] = next;
            }
        }
        seen[k]
    }
    fn rule(&mut self, rule: &'a Rule) -> Result<()> {
        let n = self.n;
        match rule {
            Rule::Every(f) => self.require(vec![vec![]; n], f)?,
            Rule::AllButOne(parts) => {
                let mut rows = vec![];
                for part in parts {
                    rows.push(self.row(part)?);
                }
                for i in 0..n {
                    let failing: Vec<_> = rows.iter().map(|row| !row[i]).collect();
                    let two = self.count(&failing, 2, false);
                    self.emit(&[!two], &[]);
                }
            }
            Rule::Role(from, to) => {
                let to = self.edges(to);
                let first = self.edges(&from[0]);
                if from.len() == 1 {
                    for (&a, &b) in first.iter().zip(&*to) {
                        self.emit(&[!a, b], &[]);
                    }
                    return Ok(());
                }
                let second = self.edges(&from[1]);
                for i in 0..n {
                    for k in 0..n {
                        for j in 0..n {
                            let (a, b) = (first[i * n + k], second[k * n + j]);
                            self.emit(&[!a, !b, to[i * n + j]], &[]);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
/// Conflicts allowed per size in the first round.
pub(super) const CONFLICTS: usize = 1000;
/// Try all sizes with a small allowance, then those still open with a larger
/// one. Refuting a size that is slightly too small can take exponentially long
/// while a larger one has a model that is easy to find. `None` means that every
/// size was refuted.
pub(super) fn run(
    plan: &Plan,
    sizes: RangeInclusive<usize>,
    mut conflicts: usize,
    end: Instant,
) -> Result<Option<Model>> {
    let mut open: Vec<_> = sizes.collect();
    while !open.is_empty() {
        let mut left = vec![];
        for n in open {
            match find(plan, n, conflicts, end) {
                Err(Stop::Open) => left.push(n),
                Ok(None) => (),
                done => return done,
            }
        }
        open = left;
        conflicts = conflicts.saturating_mul(4);
    }
    Ok(None)
}
fn find(plan: &Plan, n: usize, conflicts: usize, end: Instant) -> Result<Option<Model>> {
    let budget = Budget { end, conflicts };
    let mut solver = Solver::new(batsat::SolverOpts::default(), budget);
    let yes = Lit::new(solver.new_var_default(), true);
    let mut search = Search {
        b: solver,
        yes,
        n,
        end,
        buffer: vec![],
        vars: HashMap::new(),
        names: vec![],
        first: usize::from(!plan.query.is_empty()),
        rows: HashMap::new(),
    };
    search.emit(&[yes], &[]);
    // Any witness can be renamed to domain element zero.
    for f in &plan.query {
        let row = search.row(f)?;
        search.emit(&[row[0]], &[]);
    }
    for rule in &plan.rules {
        if Instant::now() >= end {
            return Err(Stop::Limit);
        }
        search.rule(rule)?;
    }
    let solved = search.b.solve_limited(&[]);
    if Instant::now() >= end {
        return Err(Stop::Limit);
    }
    if solved == lbool::UNDEF {
        return Err(Stop::Open);
    }
    if solved == lbool::FALSE {
        return Ok(None);
    }
    let mut model = Model {
        size: n,
        ..Model::default()
    };
    for ((kind, iri), row) in &search.vars {
        let iri = iri.to_string();
        let mut on = (0..row.len()).filter(|&i| search.b.value_lit(row[i]) == lbool::TRUE);
        match kind {
            Kind::Class => {
                model.classes.insert(iri, on.collect());
            }
            Kind::Role => {
                let pairs = on.map(|k| (k / n, k % n)).collect();
                model.properties.insert(iri, pairs);
            }
            Kind::Name => {
                model.individuals.extend(on.next().map(|i| (iri, i)));
            }
            Kind::Inverse => (),
        }
    }
    Ok(Some(model))
}
