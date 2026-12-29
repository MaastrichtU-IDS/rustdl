//! The construction's rules, compiled from the converted ontology.
//!
//! Labels of the construction are *props*: a class, `⊤` ([`Rules::top`]), a name for a
//! subexpression, or a *marker* `(q, f)`: from automaton state `q`, some walk reaches an
//! element with prop `f`. So `∃r.f` is the marker of `r`'s initial state, and markers travel
//! one edge at a time. `C ⊑ ∀r.D` is read as `∃r⁻.C ⊑ D`, ranges and domains likewise.
//!
//! Heuristic: a wrong or missing rule costs certified classes, nothing else.

use std::collections::BTreeMap;

use hashbrown::HashMap;
use owl_dl_core::ir::{ConceptExpr, ConceptId, ConceptPool, Role};
use owl_dl_core::ontology::{Axiom, InternalOntology};
use owl_dl_saturation::Subsumers;

use super::GaveUp;
use super::automata::{RoleAutomata, Signed, at};

pub(super) const NONE: u32 = u32::MAX;
/// Props stay below this, so that they fit the packed keys of the construction.
pub(super) const MAX_PROPS: u32 = 1 << 25;
const MAX_RULES: usize = 4_000_000;
/// Bound of [`Growth`] over all axioms.
const MAX_GROWTH: u64 = 20_000_000;

/// A class expression in negation normal form, `¬` only before names and `Self`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Nnf {
    Top,
    Bot,
    Name(u32),
    And(Vec<Nnf>),
    Or(Vec<Nnf>),
    Not(Box<Nnf>),
    Some(Signed, Box<Nnf>),
    All(Signed, Box<Nnf>),
    Min(u32, Signed, Box<Nnf>),
    Max(u32, Signed, Box<Nnf>),
    HasSelf(Signed),
}

impl Nnf {
    /// The normal form of this expression's complement.
    fn not(&self) -> Self {
        let each = |v: &[Self]| v.iter().map(Self::not).collect();
        match self {
            Self::Top => Self::Bot,
            Self::Bot => Self::Top,
            Self::Name(_) | Self::HasSelf(_) => Self::Not(Box::new(self.clone())),
            Self::Not(x) => (**x).clone(),
            Self::And(v) => Self::Or(each(v)),
            Self::Or(v) => Self::And(each(v)),
            Self::Some(r, x) => Self::All(*r, Box::new(x.not())),
            Self::All(r, x) => Self::Some(*r, Box::new(x.not())),
            Self::Min(n, r, x) => Self::max(n - 1, *r, (**x).clone()),
            Self::Max(n, r, x) => Self::min(n.saturating_add(1), *r, (**x).clone()),
        }
    }

    fn min(n: u32, r: Signed, x: Self) -> Self {
        match n {
            0 => Self::Top,
            1 => Self::Some(r, Box::new(x)),
            _ => Self::Min(n, r, Box::new(x)),
        }
    }

    fn max(n: u32, r: Signed, x: Self) -> Self {
        match n {
            0 => Self::All(r, Box::new(x.not())),
            _ => Self::Max(n, r, Box::new(x)),
        }
    }

    /// Whether the expression can be read off the labels as a rule body.
    fn readable(&self) -> bool {
        match self {
            Self::Top | Self::Bot | Self::Name(_) | Self::HasSelf(_) => true,
            Self::And(v) | Self::Or(v) => v.iter().all(Self::readable),
            Self::Some(_, x) => x.readable(),
            Self::Not(_) | Self::All(..) | Self::Min(..) | Self::Max(..) => false,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Head {
    Prop(u32),
    /// `(role, filler, n)`: `n` distinct successors.
    Edge(Signed, u32, u32),
    Loop(Signed),
    Clash,
    /// Alternatives `(prop that shows it holds or NONE, prop that makes it hold)`.
    Choice(Vec<(u32, u32)>),
}

#[derive(Clone, Debug)]
pub(super) struct Rule {
    pub(super) body: Vec<u32>,
    pub(super) head: Head,
    /// The axiom it comes from, or `NONE` for the definition of a prop.
    pub(super) axiom: u32,
}

/// The compiled ontology.
#[derive(Debug, Default)]
pub(super) struct Rules {
    pub(super) automata: RoleAutomata,
    /// The prop `⊤`; smaller props are classes.
    pub(super) top: u32,
    pub(super) props: u32,
    pub(super) list: Vec<Rule>,
    /// Rules by body prop.
    pub(super) with_body: Vec<Vec<u32>>,
    /// Markers in an accepting state, by filler prop: they hold wherever the filler does.
    pub(super) starts: Vec<Vec<u32>>,
    /// By marker `(p, f)`: `(letter, marker (q, f))` for the moves `q -letter-> p`; sorted.
    pub(super) back: Vec<Vec<(u32, u32)>>,
    /// By letter: the markers at the start of every edge.
    pub(super) implied: Vec<Vec<u32>>,
    /// The `(state, filler)` of a marker, or `(NONE, 0)`.
    pub(super) marker_of: Vec<(u32, u32)>,
    pub(super) markers: HashMap<(u32, u32), u32>,
    /// `(letter, prop)` for `∃r.Self` in a rule body.
    pub(super) loops: Vec<(u32, u32)>,
    /// Letters of functional roles.
    pub(super) functional: Vec<u32>,
    /// The closure: sorted superclasses of each class; empty if it is unsatisfiable.
    pub(super) rows: Vec<Vec<u32>>,
    /// The prop of each individual that needs an element, by individual index: those of the
    /// assertions, and all declared ones on request.
    pub(super) individuals: BTreeMap<u32, u32>,
    /// `(subject, role, object, axiom)`.
    pub(super) assertions: Vec<(u32, Signed, u32, u32)>,
    /// By prop: the at-most bounds `(n, letter, filler)` that hold where it does. They derive
    /// nothing; choices look at them.
    pub(super) bounds: HashMap<u32, Vec<(u32, u32, u32)>>,
    /// The most alternatives of one choice that are classes.
    pub(super) widest: usize,
    /// The axioms behind the automata and `functional`.
    pub(super) role_axioms: Vec<u32>,
    /// The axiom being read, or `NONE` while a prop is defined.
    axiom: u32,
    known: HashMap<Nnf, u32>,
    wanted: HashMap<Nnf, u32>,
    joins: HashMap<Vec<u32>, u32>,
}

fn signed(r: Role) -> Signed {
    match r {
        Role::Named(id) => 2 * id.index(),
        Role::Inverse(id) => 2 * id.index() + 1,
    }
}

/// Whether the automata depend on `axiom`.
fn about_roles(axiom: &Axiom) -> bool {
    matches!(
        axiom,
        Axiom::SubObjectPropertyOf { .. }
            | Axiom::EquivalentObjectProperties(_)
            | Axiom::InverseObjectProperties(..)
            | Axiom::TransitiveRole(_)
            | Axiom::SymmetricRole(_)
            | Axiom::ReflexiveRole(_)
    )
}

/// How much an axiom of the converted ontology grows when shared subexpressions are written
/// out: for each expression, the nodes of its tree, and the sum of that over all its nodes
/// (a bound on the keys and complements made of them).
struct Growth {
    known: HashMap<ConceptId, (u64, u64)>,
    /// What [`MAX_GROWTH`] leaves.
    room: u64,
}

impl Growth {
    /// Charge for writing out `c`, before anything is allocated.
    fn charge(&mut self, pool: &ConceptPool, c: ConceptId) -> Result<(), GaveUp> {
        let sum = self.of(pool, c).1;
        self.room = self.room.checked_sub(sum).ok_or(GaveUp::Rules)?;
        Ok(())
    }

    fn of(&mut self, pool: &ConceptPool, c: ConceptId) -> (u64, u64) {
        if let Some(&n) = self.known.get(&c) {
            return n;
        }
        let parts: &[ConceptId] = match pool.get(c) {
            ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Atomic(_)
            | ConceptExpr::Nominal(_)
            | ConceptExpr::SelfRestriction(_) => &[],
            ConceptExpr::And(v) | ConceptExpr::Or(v) => v,
            ConceptExpr::Not(x)
            | ConceptExpr::Some(_, x)
            | ConceptExpr::All(_, x)
            | ConceptExpr::Min(_, _, x)
            | ConceptExpr::Max(_, _, x) => std::slice::from_ref(x),
        };
        let (mut size, mut sum) = (1u64, 0u64);
        for &x in parts {
            let (a, b) = self.of(pool, x);
            size = size.saturating_add(a);
            sum = sum.saturating_add(b);
        }
        let n = (size, sum.saturating_add(size));
        self.known.insert(c, n);
        n
    }
}

/// `nominals`: the prop of each individual that an expression names.
fn read(pool: &ConceptPool, nominals: &BTreeMap<u32, u32>, c: ConceptId) -> Result<Nnf, GaveUp> {
    let each = |v: &[ConceptId]| -> Result<Vec<Nnf>, GaveUp> {
        v.iter().map(|&x| read(pool, nominals, x)).collect()
    };
    Ok(match pool.get(c) {
        ConceptExpr::Top => Nnf::Top,
        ConceptExpr::Bot => Nnf::Bot,
        ConceptExpr::Atomic(a) => Nnf::Name(a.index()),
        ConceptExpr::Nominal(i) => Nnf::Name(nominals[&i.index()]),
        ConceptExpr::SelfRestriction(r) => Nnf::HasSelf(signed(*r)),
        ConceptExpr::Not(x) => read(pool, nominals, *x)?.not(),
        ConceptExpr::And(v) => Nnf::And(each(v)?),
        ConceptExpr::Or(v) => Nnf::Or(each(v)?),
        ConceptExpr::Some(r, x) => Nnf::Some(signed(*r), Box::new(read(pool, nominals, *x)?)),
        ConceptExpr::All(r, x) => Nnf::All(signed(*r), Box::new(read(pool, nominals, *x)?)),
        ConceptExpr::Min(n, r, x) => Nnf::min(*n, signed(*r), read(pool, nominals, *x)?),
        ConceptExpr::Max(n, r, x) => Nnf::max(*n, signed(*r), read(pool, nominals, *x)?),
    })
}

impl Rules {
    /// `automata`: those of the roles of `o`, in the order of its vocabulary. With
    /// `every_individual`, individuals that are only declared get an element too: the
    /// variables of the source's rules range over them.
    pub(super) fn new(
        o: &InternalOntology,
        closure: &Subsumers,
        automata: RoleAutomata,
        every_individual: bool,
    ) -> Result<Self, GaveUp> {
        let top = u32::try_from(o.vocabulary.num_classes()).map_err(|_| GaveUp::Rules)?;
        let rows = o
            .vocabulary
            .classes()
            .map(|(id, _)| {
                if closure.is_unsatisfiable(id) {
                    return Vec::new();
                }
                // The saturator also returns names of its own, past the vocabulary.
                let mut row: Vec<u32> = closure
                    .subsumers_of(id)
                    .iter()
                    .map(|d| d.index())
                    .filter(|&d| d < top)
                    .collect();
                row.push(id.index());
                row.sort_unstable();
                row.dedup();
                row
            })
            .collect();
        let mut out = Self {
            automata: automata.shared(),
            top,
            props: top + 1,
            rows,
            ..Self::default()
        };
        let mut growth = Growth {
            known: HashMap::new(),
            room: MAX_GROWTH,
        };
        for c in o.concepts.iter_exprs() {
            if let ConceptExpr::Nominal(i) = c {
                out.individual(i.index());
            }
        }
        let nominals = out.individuals.clone();
        for (i, axiom) in (0u32..).zip(&o.axioms) {
            out.axiom = i;
            let functional = out.functional.len();
            out.axiom(&o.concepts, &nominals, axiom, &mut growth)?;
            if out.functional.len() > functional || about_roles(axiom) {
                out.role_axioms.push(i);
            }
            if out.list.len() > MAX_RULES || out.props > MAX_PROPS {
                return Err(GaveUp::Rules);
            }
        }
        if every_individual {
            for axiom in &o.axioms {
                if let Axiom::DeclareNamedIndividual(i) = axiom {
                    out.individual(i.index());
                }
            }
        }
        out.functional.sort_unstable();
        out.functional.dedup();
        out.finish()?;
        Ok(out)
    }

    fn axiom(
        &mut self,
        pool: &ConceptPool,
        nominals: &BTreeMap<u32, u32>,
        axiom: &Axiom,
        growth: &mut Growth,
    ) -> Result<(), GaveUp> {
        let mut read = |c: ConceptId| {
            growth.charge(pool, c)?;
            read(pool, nominals, c)
        };
        let mut each =
            |v: &[ConceptId]| -> Result<Vec<Nnf>, GaveUp> { v.iter().map(|&c| read(c)).collect() };
        match axiom {
            Axiom::SubClassOf { sub, sup } => {
                self.include(&read(*sub)?, &read(*sup)?);
            }
            Axiom::EquivalentClasses(v) => self.equal(&each(v)?),
            Axiom::DisjointClasses(v) => self.disjoint(&each(v)?)?,
            Axiom::DisjointUnion { class, members } => {
                let members = each(members)?;
                self.disjoint(&members)?;
                self.equal(&[Nnf::Name(class.index()), Nnf::Or(members)]);
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                let some = Nnf::Some(signed(*role), Box::new(Nnf::Top));
                self.include(&some, &read(*domain)?);
            }
            Axiom::ObjectPropertyRange { role, range } => {
                let only = Nnf::All(signed(*role), Box::new(read(*range)?));
                self.include(&Nnf::Top, &only);
            }
            Axiom::FunctionalRole(r) => self.functional.push(self.automata.of(signed(*r))),
            Axiom::InverseFunctionalRole(r) => {
                self.functional.push(self.automata.of(signed(*r) ^ 1));
            }
            Axiom::ClassAssertion { class, individual } => {
                let i = self.individual(individual.index());
                self.imply(vec![i], &read(*class)?);
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (x, y) = (subject.index(), object.index());
                self.individual(x);
                self.individual(y);
                self.assertions.push((x, signed(*role), y, self.axiom));
            }
            Axiom::NegativeObjectPropertyAssertion {
                subject, object, ..
            } => {
                self.individual(subject.index());
                self.individual(object.index());
            }
            Axiom::DifferentIndividuals(v) => {
                for i in v {
                    self.individual(i.index());
                }
            }
            Axiom::SameIndividual(_) => return Err(GaveUp::SameIndividual),
            // In the automata, or left to the checker (see `inclusions`).
            Axiom::SubObjectPropertyOf { .. }
            | Axiom::EquivalentObjectProperties(_)
            | Axiom::InverseObjectProperties(..)
            | Axiom::TransitiveRole(_)
            | Axiom::SymmetricRole(_)
            | Axiom::ReflexiveRole(_)
            | Axiom::DisjointObjectProperties(_)
            | Axiom::AsymmetricRole(_)
            | Axiom::IrreflexiveRole(_)
            | Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_) => {}
        }
        Ok(())
    }

    fn equal(&mut self, v: &[Nnf]) {
        for (i, c) in v.iter().enumerate() {
            self.include(c, &v[(i + 1) % v.len()]);
        }
    }

    fn disjoint(&mut self, v: &[Nnf]) -> Result<(), GaveUp> {
        for (i, c) in v.iter().enumerate() {
            for d in &v[..i] {
                self.include(&Nnf::And(vec![c.clone(), d.clone()]), &Nnf::Bot);
            }
            if self.list.len() > MAX_RULES {
                return Err(GaveUp::Rules);
            }
        }
        Ok(())
    }

    fn individual(&mut self, i: u32) -> u32 {
        if let Some(&p) = self.individuals.get(&i) {
            return p;
        }
        let p = self.fresh();
        self.individuals.insert(i, p);
        p
    }

    fn fresh(&mut self) -> u32 {
        self.props += 1;
        self.props - 1
    }

    fn tidy(&self, body: &mut Vec<u32>) {
        body.sort_unstable();
        body.dedup();
        if body.len() > 1 {
            body.retain(|&p| p != self.top);
        }
    }

    fn rule(&mut self, mut body: Vec<u32>, head: Head) {
        self.tidy(&mut body);
        let axiom = self.axiom;
        self.list.push(Rule { body, head, axiom });
    }

    /// The rules that `make` adds define a prop and rest on no axiom.
    fn define<T>(&mut self, make: impl FnOnce(&mut Self) -> T) -> T {
        let axiom = std::mem::replace(&mut self.axiom, NONE);
        let made = make(self);
        self.axiom = axiom;
        made
    }

    fn marker(&mut self, state: u32, filler: u32) -> u32 {
        if let Some(&m) = self.markers.get(&(state, filler)) {
            return m;
        }
        let m = self.fresh();
        self.markers.insert((state, filler), m);
        m
    }

    fn some(&mut self, r: Signed, filler: u32) -> u32 {
        self.marker(self.automata.start[self.automata.of(r) as usize], filler)
    }

    /// The prop that holds exactly where the readable expression `c` does.
    fn known(&mut self, c: &Nnf) -> u32 {
        match c {
            Nnf::Name(a) => return *a,
            Nnf::Top => return self.top,
            _ => {}
        }
        if let Some(&p) = self.known.get(c) {
            return p;
        }
        let p = match c {
            Nnf::And(v) => {
                let body = v.iter().map(|x| self.known(x)).collect();
                self.join(body)
            }
            Nnf::Or(v) => {
                let p = self.fresh();
                for x in v {
                    let b = self.known(x);
                    self.define(|r| r.rule(vec![b], Head::Prop(p)));
                }
                p
            }
            Nnf::Some(r, x) => {
                let filler = self.known(x);
                self.some(*r, filler)
            }
            Nnf::HasSelf(r) => {
                let p = self.fresh();
                self.loops.push((self.automata.of(*r), p));
                p
            }
            // `⊥`, and what `readable` excludes: a prop that never holds.
            Nnf::Bot
            | Nnf::Top
            | Nnf::Name(_)
            | Nnf::Not(_)
            | Nnf::All(..)
            | Nnf::Min(..)
            | Nnf::Max(..) => self.fresh(),
        };
        self.known.insert(c.clone(), p);
        p
    }

    fn join(&mut self, mut body: Vec<u32>) -> u32 {
        self.tidy(&mut body);
        match body[..] {
            [] => return self.top,
            [p] => return p,
            _ => {}
        }
        if let Some(&p) = self.joins.get(&body) {
            return p;
        }
        let p = self.fresh();
        self.joins.insert(body.clone(), p);
        self.define(|r| r.rule(body, Head::Prop(p)));
        p
    }

    /// A prop that makes `c` hold.
    fn wanted(&mut self, c: &Nnf) -> u32 {
        match c {
            Nnf::Name(a) => return *a,
            Nnf::Top => return self.top,
            _ => {}
        }
        if let Some(&p) = self.wanted.get(c) {
            return p;
        }
        let p = self.fresh();
        self.wanted.insert(c.clone(), p);
        self.define(|r| r.imply(vec![p], c));
        p
    }

    fn clash_with(&mut self, mut body: Vec<u32>, not: &Nnf) {
        body.push(self.known(not));
        self.rule(body, Head::Clash);
    }

    /// `body ⊑ c`.
    fn imply(&mut self, mut body: Vec<u32>, c: &Nnf) {
        match c {
            Nnf::Top => {}
            Nnf::Bot => self.rule(body, Head::Clash),
            Nnf::Name(a) => self.rule(body, Head::Prop(*a)),
            Nnf::And(v) => {
                for x in v {
                    self.imply(body.clone(), x);
                }
            }
            Nnf::Some(r, x) => {
                let filler = self.wanted(x);
                self.rule(body, Head::Edge(*r, filler, 1));
            }
            Nnf::Min(n, r, x) => {
                let filler = self.wanted(x);
                self.rule(body, Head::Edge(*r, filler, *n));
            }
            Nnf::HasSelf(r) => self.rule(body, Head::Loop(*r)),
            Nnf::Not(x) => self.clash_with(body, x),
            Nnf::All(r, x) => {
                let not = c.not();
                if not.readable() {
                    return self.clash_with(body, &not);
                }
                let here = self.join(body);
                let there = self.some(r ^ 1, here);
                self.imply(vec![there], x);
            }
            Nnf::Max(n, r, x) => {
                // Only functionality derives something. Other bounds steer choices, and the
                // checker tests them.
                if *n == 1 && **x == Nnf::Top && body == [self.top] {
                    self.functional.push(self.automata.of(*r));
                } else if x.readable() {
                    let (letter, filler) = (self.automata.of(*r), self.known(x));
                    let here = self.join(body);
                    self.bounds
                        .entry(here)
                        .or_default()
                        .push((*n, letter, filler));
                }
            }
            Nnf::Or(v) => {
                let mut open: Vec<&Nnf> = Vec::new();
                let mut stack: Vec<&Nnf> = v.iter().rev().collect();
                while let Some(x) = stack.pop() {
                    if let Nnf::Or(w) = x {
                        stack.extend(w.iter().rev());
                        continue;
                    }
                    let not = x.not();
                    if not.readable() {
                        body.push(self.known(&not));
                    } else {
                        open.push(x);
                    }
                }
                match open[..] {
                    [] => self.rule(body, Head::Clash),
                    [x] => self.imply(body, x),
                    _ => {
                        let choice = open
                            .iter()
                            .map(|x| {
                                let shown = if x.readable() { self.known(x) } else { NONE };
                                (shown, self.wanted(x))
                            })
                            .collect();
                        self.rule(body, Head::Choice(choice));
                    }
                }
            }
        }
    }

    /// `c ⊑ d`: what can be read of `c` is the body, the rest moves to the right.
    fn include(&mut self, c: &Nnf, d: &Nnf) {
        if let Nnf::Or(v) = c {
            for x in v {
                self.include(x, d);
            }
            return;
        }
        let mut body = Vec::new();
        let mut right = vec![d.clone()];
        let mut stack = vec![c];
        while let Some(x) = stack.pop() {
            match x {
                Nnf::And(v) => stack.extend(v),
                Nnf::Bot => return,
                x if x.readable() => body.push(self.known(x)),
                x => right.push(x.not()),
            }
        }
        if body.is_empty() {
            body.push(self.top);
        }
        if right.len() == 1 {
            self.imply(body, d);
        } else {
            self.imply(body, &Nnf::Or(right));
        }
    }

    /// Complete the markers and build the indexes.
    fn finish(&mut self) -> Result<(), GaveUp> {
        let mut asked: Vec<(u32, u32)> = self.markers.keys().copied().collect();
        asked.sort_unstable();
        // With a marker, those that lead to it: of the states that its state can reach.
        while let Some((q, filler)) = asked.pop() {
            for i in 0..self.automata.next[q as usize].len() {
                let p = self.automata.next[q as usize][i].1;
                if !self.markers.contains_key(&(p, filler)) {
                    self.marker(p, filler);
                    asked.push((p, filler));
                }
            }
            if self.props > MAX_PROPS {
                return Err(GaveUp::Rules);
            }
        }
        let n = self.props as usize;
        self.marker_of = vec![(NONE, 0); n];
        self.starts = vec![Vec::new(); n];
        self.back = vec![Vec::new(); n];
        self.with_body = vec![Vec::new(); n];
        for (&(q, filler), &m) in &self.markers {
            self.marker_of[m as usize] = (q, filler);
            if self.automata.accepts[q as usize] {
                self.starts[filler as usize].push(m);
            }
            self.back[m as usize] = self.automata.prev[q as usize]
                .iter()
                // A state that is not asked for with this filler has no marker.
                .filter_map(|&(l, p)| Some((l, *self.markers.get(&(p, filler))?)))
                .collect();
        }
        self.everywhere();
        for list in &mut self.starts {
            list.sort_unstable();
        }
        for list in &mut self.back {
            list.sort_unstable();
        }
        for (i, rule) in (0u32..).zip(&self.list) {
            for &p in &rule.body {
                self.with_body[p as usize].push(i);
            }
            if let Head::Choice(options) = &rule.head {
                let classes = options.iter().filter(|o| o.1 < self.top).count();
                self.widest = self.widest.max(classes);
            }
        }
        self.known = HashMap::new();
        self.wanted = HashMap::new();
        self.joins = HashMap::new();
        Ok(())
    }

    /// `(q, ⊤)` holds at every element if `q` accepts: leave it out of the labels. What it
    /// would send over an edge goes to `implied`.
    fn everywhere(&mut self) {
        let mut everywhere = std::mem::take(&mut self.starts[self.top as usize]);
        // They come from a hash map.
        everywhere.sort_unstable();
        self.implied = vec![Vec::new(); self.automata.letters()];
        for &m in &everywhere {
            for (letter, to) in std::mem::take(&mut self.back[m as usize]) {
                if everywhere.binary_search(&to).is_err() {
                    self.implied[letter as usize].push(to);
                }
            }
        }
        for list in &mut self.implied {
            list.sort_unstable();
            list.dedup();
        }
        let top = self.top;
        for rule in &mut self.list {
            rule.body.retain(|p| everywhere.binary_search(p).is_err());
            if rule.body.is_empty() {
                rule.body.push(top);
            }
            if let Head::Choice(options) = &rule.head
                && options
                    .iter()
                    .any(|o| everywhere.binary_search(&o.0).is_ok())
            {
                rule.head = Head::Prop(top);
            }
        }
    }

    /// Whether every edge of letter `a` is one of letter `b`.
    pub(super) fn role_below(&self, a: u32, b: u32) -> bool {
        a == b
            || at(
                &self.automata.next[self.automata.start[b as usize] as usize],
                a,
            )
            .first()
            .is_some_and(|&(_, q)| self.automata.accepts[q as usize])
    }

    /// Whether prop `a` is known to imply prop `b`.
    pub(super) fn below(&self, a: u32, b: u32) -> bool {
        a == b
            || b == self.top
            || (a < self.top && b < self.top && self.rows[a as usize].binary_search(&b).is_ok())
    }

    /// One step of lookahead: whether adding `p` where `has` holds completes a clash.
    pub(super) fn would_clash(&self, p: u32, has: impl Fn(u32) -> bool) -> bool {
        let single = [p];
        let added: &[u32] = if p < self.top && !self.rows[p as usize].is_empty() {
            &self.rows[p as usize]
        } else {
            &single
        };
        added.iter().any(|&s| {
            self.with_body[s as usize].iter().any(|&r| {
                let rule = &self.list[r as usize];
                matches!(rule.head, Head::Clash)
                    && rule.body.iter().all(|&b| added.contains(&b) || has(b))
            })
        })
    }

    /// The markers that an element with `props` sends over an edge read as letter `a`, sorted,
    /// distinct.
    pub(super) fn sent(&self, props: &[u32], a: u32) -> Vec<u32> {
        let mut out: Vec<u32> = props
            .iter()
            .flat_map(|&p| at(&self.back[p as usize], a).iter().map(|z| z.1))
            .chain(self.implied[a as usize].iter().copied())
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}
