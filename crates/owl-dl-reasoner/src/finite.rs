//! Optional finite witnesses for label probes. Only the evaluator can promote a
//! candidate to a cache entry. Both paths use the original parsed axioms, before
//! the DL compiler introduces names or drops unsupported axioms.
use horned_owl::{
    model::{
        ClassExpression as CE, Component as C, ForIRI, Individual, ObjectPropertyExpression as OP,
        SubObjectPropertyExpression as SP,
    },
    ontology::set::SetOntology,
};
use owl_dl_core::{ClassId, InternalOntology};
use std::{
    collections::{HashMap, HashSet},
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
mod search;
mod verify;
const OWL: &str = "http://www.w3.org/2002/07/owl#";

#[derive(Debug)]
struct Expr {
    t: usize,
    a: Vec<Expr>,
}
#[derive(Default)]
struct Names {
    v: Vec<String>,
    m: HashMap<String, usize>,
}
impl Names {
    fn id(&mut self, s: &str) -> usize {
        if let Some(&v) = self.m.get(s) {
            return v;
        }
        let i = self.v.len();
        self.v.push(s.into());
        self.m.insert(s.into(), i);
        i
    }
    fn term(&mut self, s: &str, a: Vec<Expr>) -> Expr {
        Expr { t: self.id(s), a }
    }
    fn name(&mut self, s: &str) -> Expr {
        self.term(&format!("<{s}>"), vec![])
    }
    fn role(&mut self, s: &str) -> Option<Expr> {
        match s.strip_prefix(OWL) {
            Some("topObjectProperty") => Some(self.term("owl:topObjectProperty", vec![])),
            Some(_) => None,
            None => Some(self.name(s)),
        }
    }
    fn prop<A: ForIRI>(&mut self, p: &OP<A>) -> Option<Expr> {
        match p {
            OP::ObjectProperty(x) => self.role(x.0.as_ref()),
            OP::InverseObjectProperty(_) => None,
        }
    }
    fn class<A: ForIRI>(&mut self, c: &CE<A>, depth: u8) -> Option<Expr> {
        if depth > 16 {
            return None;
        }
        let next = depth + 1;
        let (tag, args) = match c {
            CE::Class(x) => {
                return match x.0.as_ref().strip_prefix(OWL) {
                    Some("Nothing") => Some(self.term("owl:Nothing", vec![])),
                    Some("Thing") => Some(self.term("owl:Thing", vec![])),
                    Some(_) => None,
                    None => Some(self.name(x.0.as_ref())),
                };
            }
            CE::ObjectSomeValuesFrom { ope, bce } => (
                "ObjectSomeValuesFrom",
                vec![self.prop(ope)?, self.class(bce, next)?],
            ),
            CE::ObjectMinCardinality { n, ope, bce } | CE::ObjectMaxCardinality { n, ope, bce }
                if *n <= 16 =>
            {
                (
                    if matches!(c, CE::ObjectMinCardinality { .. }) {
                        "ObjectMinCardinality"
                    } else {
                        "ObjectMaxCardinality"
                    },
                    vec![
                        self.term(&n.to_string(), vec![]),
                        self.prop(ope)?,
                        self.class(bce, next)?,
                    ],
                )
            }
            CE::ObjectComplementOf(b) => ("ObjectComplementOf", vec![self.class(b, next)?]),
            CE::ObjectIntersectionOf(xs) | CE::ObjectUnionOf(xs) if !xs.is_empty() => (
                if matches!(c, CE::ObjectIntersectionOf(_)) {
                    "ObjectIntersectionOf"
                } else {
                    "ObjectUnionOf"
                },
                xs.iter()
                    .map(|x| self.class(x, next))
                    .collect::<Option<_>>()?,
            ),
            _ => return None,
        };
        Some(self.term(tag, args))
    }
    fn axiom<A: ForIRI>(&mut self, c: &C<A>) -> Option<Expr> {
        let (tag, args) = match c {
            C::SubClassOf(x) => (
                "SubClassOf",
                vec![self.class(&x.sub, 0)?, self.class(&x.sup, 0)?],
            ),
            C::EquivalentClasses(x) if x.0.len() >= 2 => (
                "EquivalentClasses",
                x.0.iter()
                    .map(|y| self.class(y, 0))
                    .collect::<Option<_>>()?,
            ),
            C::DisjointClasses(x) if (2..=64).contains(&x.0.len()) => (
                "DisjointClasses",
                x.0.iter()
                    .map(|y| self.class(y, 0))
                    .collect::<Option<_>>()?,
            ),
            C::ClassAssertion(x) => {
                let Individual::Named(i) = &x.i else {
                    return None;
                };
                (
                    "ClassAssertion",
                    vec![self.class(&x.ce, 0)?, self.name(i.0.as_ref())],
                )
            }
            C::SubObjectPropertyOf(x) => {
                let sub = match &x.sub {
                    SP::ObjectPropertyExpression(v) => self.prop(v)?,
                    SP::ObjectPropertyChain(v) if v.len() == 2 => {
                        let pair = vec![self.prop(&v[0])?, self.prop(&v[1])?];
                        self.term("ObjectPropertyChain", pair)
                    }
                    SP::ObjectPropertyChain(_) => return None,
                };
                ("SubObjectPropertyOf", vec![sub, self.prop(&x.sup)?])
            }
            C::InverseObjectProperties(x) => (
                "InverseObjectProperties",
                vec![self.role(x.0.0.as_ref())?, self.role(x.1.0.as_ref())?],
            ),
            C::EquivalentObjectProperties(x) if x.0.len() == 2 => (
                "EquivalentObjectProperties",
                vec![self.prop(&x.0[0])?, self.prop(&x.0[1])?],
            ),
            C::ObjectPropertyDomain(x) => (
                "ObjectPropertyDomain",
                vec![self.prop(&x.ope)?, self.class(&x.ce, 0)?],
            ),
            C::ObjectPropertyRange(x) => (
                "ObjectPropertyRange",
                vec![self.prop(&x.ope)?, self.class(&x.ce, 0)?],
            ),
            C::TransitiveObjectProperty(x) => ("TransitiveObjectProperty", vec![self.prop(&x.0)?]),
            C::SymmetricObjectProperty(x) => ("SymmetricObjectProperty", vec![self.prop(&x.0)?]),
            C::IrreflexiveObjectProperty(x) => {
                ("IrreflexiveObjectProperty", vec![self.prop(&x.0)?])
            }
            _ => return None,
        };
        Some(self.term(tag, args))
    }
}
#[derive(Default)]
struct Timer {
    us: AtomicUsize,
    peak: AtomicUsize,
    calls: AtomicUsize,
}
impl Timer {
    fn record(&self, start: Instant) {
        let us = usize::try_from(start.elapsed().as_micros()).unwrap_or(usize::MAX);
        self.us.fetch_add(us, Ordering::Relaxed);
        self.peak.fetch_max(us, Ordering::Relaxed);
        self.calls.fetch_add(1, Ordering::Relaxed);
    }
}
#[derive(Default)]
struct Evidence {
    // Each remaining member co-occurs with the key in every retained
    // witness. Absence refutes a pair. Presence never proves it.
    rows: HashMap<ClassId, HashSet<ClassId>>,
    entries: usize,
    elements: usize,
    updates: usize,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Query {
    Label,
    Parents,
    Retry,
    Local,
    Large,
    Focus(usize),
    Rescue,
    Class,
    ParentWitness,
    CompactBatch,
    Regroup,
    Frontier {
        short: bool,
    },
    #[cfg(test)]
    Replay,
    #[cfg(test)]
    Module(usize),
}

pub(super) struct Source {
    selection: Option<search::Index>,
    verification: Option<verify::Index>,
    solvers: [std::sync::Mutex<Option<search::Search>>; 17],
    pub(super) parent_retry: bool,
    pub(super) large_cap: Option<Duration>,
    large_timer: Timer,
    class_probe: Timer,
    class_models: AtomicUsize,
    rescue: Timer,
    rescued: AtomicUsize,
    large_verified: AtomicUsize,
    large_reused: AtomicUsize,
    relaxed: AtomicUsize,
    recovered: AtomicUsize,
    compact: bool,
    clauses: AtomicUsize,
    assumptions: Timer,
    adaptive: bool,
    overlap_resets: AtomicUsize,
    cost_resets: AtomicUsize,
    reused: AtomicUsize,
    appended: AtomicUsize,
    retained: AtomicUsize,
    decode: Timer,
    evidence: std::sync::Mutex<Evidence>,
    hits: AtomicUsize,
    wedge: Timer,
    retry: Timer,
    select: Timer,
    encode: Timer,
    solve: Timer,
    verify: Timer,
    publish: Timer,
    names: Names,
    axioms: Vec<Expr>,
    asserted_individuals: Vec<usize>,
    ids: HashMap<usize, ClassId>,
    roots: Vec<Option<usize>>,
    pub(super) attempts: AtomicUsize,
    pub(super) checked: AtomicUsize,
    running: AtomicUsize,
}
fn trigger<A: ForIRI>(c: &C<A>) -> bool {
    let some = |x: &CE<A>| matches!(x, CE::ObjectSomeValuesFrom { .. });
    match c {
        C::EquivalentClasses(x) => {
            x.0.iter().any(some)
                && x.0
                    .iter()
                    .any(|e| matches!(e,CE::ObjectComplementOf(y) if some(y)))
        }
        C::SubClassOf(x) => {
            matches!(&x.sub,CE::Class(t) if t.0.as_ref().strip_prefix(OWL)==Some("Thing"))
                && matches!(&x.sup,CE::ObjectUnionOf(v) if v.len()>=2 && v.iter().all(some))
        }
        _ => false,
    }
}
impl Source {
    pub(super) fn build<A: ForIRI>(
        o: &SetOntology<A>,
        ir: &InternalOntology,
        deadline: Option<Instant>,
    ) -> Option<Self> {
        if !o.iter().any(|x| trigger(&x.component)) {
            return None;
        }
        let mut names = Names::default();
        let mut axioms = vec![];
        let mut parts: Vec<_> = o.iter().map(|x| &x.component).collect();
        parts.sort_unstable();
        for c in parts {
            if axioms.len() % 512 == 0 && deadline.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
            match c {
                C::OntologyID(_)
                | C::DocIRI(_)
                | C::DeclareClass(_)
                | C::DeclareObjectProperty(_)
                | C::DeclareNamedIndividual(_)
                | C::DeclareAnnotationProperty(_)
                | C::AnnotationAssertion(_)
                | C::OntologyAnnotation(_) => (),
                _ => axioms.push(names.axiom(c)?),
            }
        }
        let mut roots = vec![None; ir.vocabulary.num_classes()];
        let mut ids = HashMap::new();
        for (id, iri) in ir.vocabulary.classes() {
            if iri.starts_with(OWL) {
                return None;
            }
            let key = names.name(iri).t;
            roots[id.index() as usize] = Some(key);
            ids.insert(key, id);
        }
        let selection = if std::env::var("RUSTDL_FINITE_INDEX").as_deref() == Ok("1") {
            Some(search::Index::build(&names, &axioms, deadline)?)
        } else {
            None
        };
        let verification = if std::env::var("RUSTDL_VERIFY_INDEX").as_deref() == Ok("1") {
            Some(verify::Index::build(&names, &axioms, deadline)?)
        } else {
            None
        };
        // Decode the same individual assignments for every candidate.
        let asserted_individuals = axioms
            .iter()
            .filter(|ax| names.v[ax.t] == "ClassAssertion")
            .map(|ax| ax.a[1].t)
            .collect();
        Some(Self {
            asserted_individuals,
            verification,
            selection,
            names,
            axioms,
            roots,
            ids,
            attempts: AtomicUsize::new(0),
            checked: AtomicUsize::new(0),
            running: AtomicUsize::new(0),
            solvers: std::array::from_fn(|_| std::sync::Mutex::default()),
            parent_retry: std::env::var("RUSTDL_PARENT_RETRY").as_deref() == Ok("1"),
            large_cap: (std::env::var("RUSTDL_LARGE_PROBE").as_deref() == Ok("1"))
                .then_some(Duration::from_millis(400)),
            large_timer: Timer::default(),
            class_probe: Timer::default(),
            class_models: AtomicUsize::new(0),
            rescue: Timer::default(),
            rescued: AtomicUsize::new(0),
            large_verified: AtomicUsize::new(0),
            large_reused: AtomicUsize::new(0),
            relaxed: AtomicUsize::new(0),
            recovered: AtomicUsize::new(0),
            compact: std::env::var("RUSTDL_COMPACT_SAT").as_deref() == Ok("1"),
            clauses: AtomicUsize::new(0),
            assumptions: Timer::default(),
            adaptive: std::env::var("RUSTDL_ADAPTIVE_SAT").as_deref() != Ok("0"),
            overlap_resets: AtomicUsize::new(0),
            cost_resets: AtomicUsize::new(0),
            reused: AtomicUsize::new(0),
            appended: AtomicUsize::new(0),
            retained: AtomicUsize::new(0),
            decode: Timer::default(),
            evidence: std::sync::Mutex::default(),
            hits: AtomicUsize::new(0),
            wedge: Timer::default(),
            retry: Timer::default(),
            select: Timer::default(),
            encode: Timer::default(),
            solve: Timer::default(),
            verify: Timer::default(),
            publish: Timer::default(),
        })
    }
    pub(super) fn report(&self) {
        let e = self
            .evidence
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        eprintln!(
            "EVIDENCE elements={} classes={} updates={} hits={}",
            e.elements,
            e.rows.len(),
            e.updates,
            self.hits.load(Ordering::Relaxed)
        );
        // Optional audit of verified rows, including evidence obtained
        // before the local walk. Never feed trace input to the reasoner.
        if std::env::var("RUSTDL_TRACE_EVIDENCE").as_deref() == Ok("1") {
            use std::fmt::Write as _;
            for (root, row) in &e.rows {
                let mut line = String::new();
                for id in std::iter::once(root).chain(row) {
                    let name = self.roots[id.index() as usize].expect("verified source class");
                    let _ = write!(line, "\t{}", self.names.v[name]);
                }
                eprintln!("FINITE_ROW{line}\tEND");
            }
        }
        eprintln!(
            "INCREMENTAL overlap_resets={} cost_resets={} reused={} appended={} retained={}",
            self.overlap_resets.load(Ordering::Relaxed),
            self.cost_resets.load(Ordering::Relaxed),
            self.reused.load(Ordering::Relaxed),
            self.appended.load(Ordering::Relaxed),
            self.retained.load(Ordering::Relaxed)
        );
        if let Some(index) = &self.verification {
            index.report(self.axioms.len());
        }
        eprintln!(
            "SAT_CNF compact={} clauses={}",
            self.compact,
            self.clauses.load(Ordering::Relaxed)
        );
        eprintln!(
            "PARENT_RETRY enabled={} solves={} verified={}",
            self.parent_retry,
            self.relaxed.load(Ordering::Relaxed),
            self.recovered.load(Ordering::Relaxed)
        );
        eprintln!(
            "LARGE_PROBE attempts={} verified={} reused={} total_us={}",
            self.large_timer.calls.load(Ordering::Relaxed),
            self.large_verified.load(Ordering::Relaxed),
            self.large_reused.load(Ordering::Relaxed),
            self.large_timer.us.load(Ordering::Relaxed)
        );
        for (name, timer, hits) in [
            ("CLASS_WITNESS", &self.class_probe, &self.class_models),
            ("ROOT_RESCUE", &self.rescue, &self.rescued),
        ] {
            eprintln!(
                "{name} attempts={} verified={} total_us={}",
                timer.calls.load(Ordering::Relaxed),
                hits.load(Ordering::Relaxed),
                timer.us.load(Ordering::Relaxed)
            );
        }
        for (name, t) in [
            ("assumptions", &self.assumptions),
            ("decode", &self.decode),
            ("wedge", &self.wedge),
            ("retry", &self.retry),
            ("select", &self.select),
            ("encode", &self.encode),
            ("solve", &self.solve),
            ("verify", &self.verify),
            ("publish", &self.publish),
        ] {
            eprintln!(
                "FINITE phase={name} calls={} total_us={} max_us={}",
                t.calls.load(Ordering::Relaxed),
                t.us.load(Ordering::Relaxed),
                t.peak.load(Ordering::Relaxed)
            );
        }
    }
    pub(super) fn cached(&self, id: ClassId) -> Option<HashSet<ClassId>> {
        self.evidence
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .rows
            .get(&id)
            .cloned()
    }
    pub(super) fn probe(
        &self,
        class_id: ClassId,
        deadline: Option<Instant>,
        reserve_hierarchy: bool,
        mut wedge: impl FnMut(Option<Instant>) -> crate::LabelOracle,
    ) -> crate::LabelOracle {
        if let Some(row) = self.cached(class_id) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return crate::LabelOracle::Finite(row);
        }
        let start = Instant::now();
        // Reserve part of the existing budget for a checked witness. On
        // failure, avoid spending the entire phase on one global-budget retry.
        let first = Instant::now() + Duration::from_millis(2);
        if deadline.is_some_and(|d| d <= first) {
            let r = wedge(deadline);
            self.wedge.record(start);
            return r;
        }
        let answer = wedge(Some(first));
        self.wedge.record(start);
        if !matches!(answer, crate::LabelOracle::NoVerdict) {
            return answer;
        }
        if let Some(labels) = self.witness(class_id, deadline) {
            return crate::LabelOracle::Finite(labels);
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            answer
        } else {
            let start = Instant::now();
            let retry_end = if reserve_hierarchy {
                deadline.map(|d| d.min(start + Duration::from_millis(5)))
            } else {
                deadline
            };
            let r = wedge(retry_end);
            self.retry.record(start);
            r
        }
    }
    // On large, time-bounded classifications prefer a broad set of cheap
    // checked models. Failure, including domain exhaustion, is inconclusive.
    pub(super) fn cover_probe(
        &self,
        id: ClassId,
        end: Instant,
        proven: impl Fn(ClassId) -> bool,
        wedge: impl FnOnce(Instant) -> crate::LabelOracle,
    ) -> crate::LabelOracle {
        if let Some(row) = self.cached(id) {
            self.hits.fetch_add(1, Ordering::Relaxed);
            return crate::LabelOracle::Finite(row);
        }
        let limit = end.min(Instant::now() + Duration::from_millis(25));
        if let Some(row) = self.try_witness(id, Some(limit), Some(&proven), Query::Label) {
            return crate::LabelOracle::Finite(row);
        }
        let start = Instant::now();
        if start >= end {
            return crate::LabelOracle::NoVerdict;
        }
        let result = wedge(end.min(start + Duration::from_millis(2)));
        self.wedge.record(start);
        result
    }

    fn witness(&self, id: ClassId, limit: Option<Instant>) -> Option<HashSet<ClassId>> {
        self.try_witness(id, limit, None, Query::Label)
    }
    // A verified row may still include candidates after a relaxed query.
    // Neither a failed group nor its conflict is evidence of entailment.
    pub(super) fn check_parents(
        &self,
        id: ClassId,
        end: Instant,
        retry: bool,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        let limit = end.min(Instant::now() + Duration::from_millis(18));
        self.try_witness(
            id,
            Some(limit),
            Some(&keep),
            if retry && self.parent_retry {
                Query::Retry
            } else {
                Query::Parents
            },
        )
    }

    // One row-level search can refute many parent candidates. Use
    // separate solver slots for the larger domains, retaining clauses
    // between rows but never retaining exclusions as permanent facts.
    pub(super) fn local_row(
        &self,
        id: ClassId,
        end: Instant,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        self.try_witness(id, Some(end), Some(&keep), Query::Local)
    }

    // The local walk only needs sizes 4, 6, 8 and 12. Discard idle
    // preparation solvers without touching active leases or checked rows.
    pub(super) fn prepare_local_walk(&self) {
        for size in [2, 3, 10, 16] {
            self.solvers[size]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
    }

    fn indexed_demands(&self, id: ClassId) -> Option<(usize, usize)> {
        let root = self.roots.get(id.index() as usize).copied().flatten()?;
        Some(self.selection.as_ref()?.demands(self, root))
    }

    pub(super) fn no_explicit_demands(&self, id: ClassId) -> bool {
        self.indexed_demands(id) == Some((0, 0))
    }

    pub(super) fn mixed_demands(&self, id: ClassId) -> bool {
        self.indexed_demands(id)
            .is_some_and(|(count, distinct)| distinct > 1 && distinct * 4 <= count * 3)
    }

    pub(super) fn repeated_single_role(&self, id: ClassId) -> bool {
        matches!(self.indexed_demands(id), Some((2.., 1)))
    }

    pub(super) fn large_row(
        &self,
        id: ClassId,
        end: Instant,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        if Instant::now() >= end {
            return None;
        }
        let start = Instant::now();
        let row = self.try_witness(id, Some(end), Some(&keep), Query::Large);
        self.large_timer.record(start);
        if row.is_some() {
            self.large_verified.fetch_add(1, Ordering::Relaxed);
        }
        row
    }

    // Several independent roles can share a small domain even when the
    // pooled two- and three-element searches failed. Keep this search
    // private so its outcome does not depend on earlier groups.
    pub(super) fn compact_parent_row(
        &self,
        id: ClassId,
        end: Instant,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        let (count, distinct) = self.indexed_demands(id)?;
        if distinct < 3 || distinct != count || self.cached(id).is_some() {
            return None;
        }
        let limit = end.min(Instant::now() + Duration::from_millis(20));
        self.try_witness(id, Some(limit), Some(&keep), Query::Focus(4))
    }

    pub(super) fn parent_witness(
        &self,
        id: ClassId,
        end: Instant,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        self.try_witness(id, Some(end), Some(&keep), Query::ParentWitness)
    }

    pub(super) fn regroup_row(
        &self,
        id: ClassId,
        end: Instant,
        keep: impl Fn(ClassId) -> bool,
    ) -> Option<HashSet<ClassId>> {
        self.try_witness(id, Some(end), Some(&keep), Query::Regroup)
    }

    pub(super) fn inherited_batch(
        &self,
        id: ClassId,
        end: Instant,
        targets: &HashSet<ClassId>,
    ) -> Option<HashSet<ClassId>> {
        // With inherited obligations the joint exclusions may conflict.
        // Require only the root and inspect the checked row for omissions.
        let mut best = None;
        for size in [8, 10, 6] {
            if Instant::now() >= end {
                break;
            }
            if let Some(row) = self.try_witness(id, Some(end), Some(&|_| true), Query::Focus(size))
            {
                // Publication intersects checked evidence. Keep the best
                // result even when the evidence cache reached capacity.
                let left = targets.intersection(&row).count();
                if left < 8 {
                    return Some(row);
                }
                if best.as_ref().is_none_or(|(n, _)| left < *n) {
                    best = Some((left, row));
                }
            }
        }
        best.map(|(_, row)| row)
    }

    pub(super) fn compact_batch(
        &self,
        id: ClassId,
        end: Instant,
        targets: &HashSet<ClassId>,
    ) -> Option<HashSet<ClassId>> {
        self.try_witness(
            id,
            Some(end),
            Some(&|d| !targets.contains(&d)),
            Query::CompactBatch,
        )
    }

    // Each search uses a fresh encoding. Request exactly the unresolved
    // exclusions together, preserving the root and all inactive-name constraints.
    pub(super) fn check_frontier(
        &self,
        id: ClassId,
        end: Instant,
        targets: &HashSet<ClassId>,
        short: bool,
    ) -> Option<HashSet<ClassId>> {
        self.try_witness(
            id,
            Some(end),
            Some(&|d| !targets.contains(&d)),
            Query::Frontier { short },
        )
    }

    pub(super) fn class_witness(&self, id: ClassId, end: Instant) -> bool {
        let start = Instant::now();
        let verified = self
            .try_witness(id, Some(end), Some(&|_| true), Query::Class)
            .is_some();
        self.class_probe.record(start);
        if verified {
            self.class_models.fetch_add(1, Ordering::Relaxed);
        }
        verified
    }

    // A group of exclusions may be impossible even though the root has
    // a small interpretation. Ask for the root alone, then use only
    // absences from the verified row.
    pub(super) fn rescue_row(&self, id: ClassId, end: Instant) -> Option<HashSet<ClassId>> {
        let start = Instant::now();
        let row = self.try_witness(id, Some(end), Some(&|_| true), Query::Rescue);
        self.rescue.record(start);
        if row.is_some() {
            self.rescued.fetch_add(1, Ordering::Relaxed);
        }
        row
    }

    // A private model for a candidate that survived both
    // group attempts. Never relax the exclusion or publish a failure.
    pub(super) fn focus_row(
        &self,
        id: ClassId,
        target: ClassId,
        attempt: usize,
        extended: bool,
        end: Instant,
    ) -> Option<HashSet<ClassId>> {
        // A different domain can solve a target that exhausted the
        // preceding search. In particular, retain headroom for size 12
        // under load instead of retrying identical small encodings.
        let (size, ms) = match (extended, attempt) {
            (true, 0) => (11, 800),
            (true, 1) => (10, 320),
            (true, 2) => (12, 420),
            (true, 3) => (13, 240),
            (false, 0) => (11, 260),
            (false, 1) => (12, 200),
            (_, 2..=4) => (4, 20),
            _ => return None,
        };
        if Instant::now() >= end {
            return None;
        }
        self.try_witness(
            id,
            Some(end.min(Instant::now() + Duration::from_millis(ms))),
            Some(&|other| other != target),
            Query::Focus(size),
        )
    }

    fn try_witness(
        &self,
        id: ClassId,
        limit: Option<Instant>,
        proven: Option<&dyn Fn(ClassId) -> bool>,
        query: Query,
    ) -> Option<HashSet<ClassId>> {
        let root = self.roots.get(id.index() as usize).copied().flatten()?;
        if self.running.fetch_add(1, Ordering::Relaxed) >= 2 {
            self.running.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let end = Instant::now() + Duration::from_secs(2);
        let end = limit.map_or(end, |x| x.min(end));
        self.attempts.fetch_add(1, Ordering::Relaxed);
        let r = if let Some(known) = proven {
            search::find_with_limit(self, root, end, Some(known), query)
        } else {
            search::find(self, root, end)
        };
        self.running.fetch_sub(1, Ordering::Relaxed);
        if r.is_some() {
            self.checked.fetch_add(1, Ordering::Relaxed);
        }
        r
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use horned_owl::{io::ofn::reader::read, model::RcStr};
    use owl_dl_core::convert::convert_ontology;
    use std::io::Cursor;
    use verify::Model;
    const CHOICE: &str = "SubClassOf(owl:Thing ObjectUnionOf(ObjectSomeValuesFrom(:r :B) ObjectSomeValuesFrom(:s :C)))";
    fn source(text: &str) -> Option<Source> {
        let (o, _): (SetOntology<RcStr>, _) =
            read(&mut Cursor::new(text), Default::default()).unwrap();
        let ir = convert_ontology(&o).unwrap();
        Source::build(&o, &ir, None)
    }
    pub(super) fn fixture(extra: &str) -> Option<Source> {
        source(&format!(
            "Prefix(:=<http://ex/>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>) Ontology(Declaration(Class(:A)) {CHOICE} {extra})"
        ))
    }
    fn key(s: &Source, name: &str) -> usize {
        s.names.m[&format!("<http://ex/{name}>")]
    }
    #[test]
    fn compact_sat_matches_concrete_interpretations() {
        let s = fixture(
            "SubClassOf(ObjectIntersectionOf(:A :B) ObjectUnionOf(:C ObjectComplementOf(:B)))
            SubClassOf(:A ObjectSomeValuesFrom(:r :B))
            SubClassOf(ObjectSomeValuesFrom(:r :C) :A)
            SubClassOf(ObjectUnionOf(:A :B) ObjectIntersectionOf(:B :C))
            EquivalentClasses(:A ObjectMinCardinality(1 :r :B))
            EquivalentClasses(:C ObjectMaxCardinality(0 :r :A))
            SubClassOf(:B ObjectMinCardinality(0 :r :A))
            SubClassOf(:A ObjectMinCardinality(2 :r :B))
            SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)))
            SubClassOf(:B ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :C)))
            SubClassOf(:A ObjectSomeValuesFrom(owl:topObjectProperty :B))",
        )
        .unwrap();
        search::compare_cnf(&s, ["A", "B", "C", "r"].map(|v| key(&s, v)));
    }
    #[test]
    fn verify_every_omission_on_two_elements() {
        let s = fixture(
            "SubClassOf(:A :B)
         SubClassOf(ObjectIntersectionOf(:A :B) :C)
         SubClassOf(ObjectSomeValuesFrom(:r :B) :C)
         SubClassOf(ObjectMinCardinality(1 :r :A) :B)
         SubClassOf(ObjectMinCardinality(0 :r :A) :B)
         SubClassOf(ObjectMaxCardinality(0 :r :A) :C)
         SubClassOf(ObjectComplementOf(:A) :B)
         SubClassOf(ObjectUnionOf(:A :B) :C)
         EquivalentClasses(:A :B ObjectSomeValuesFrom(:r :C))
         EquivalentClasses(:B ObjectComplementOf(:C))
         DisjointClasses(:A :B :C)
         DisjointClasses(owl:Thing :A)
         ObjectPropertyRange(:r :A) ClassAssertion(:B :i)",
        )
        .unwrap();
        let index = verify::Index::build(&s.names, &s.axioms, None).unwrap();
        assert!(verify::Index::build(&s.names, &s.axioms, Some(Instant::now())).is_none());
        let [a, b, c, r] = ["A", "B", "C", "r"].map(|v| key(&s, v));
        for bits in 0..1024u32 {
            let model = Model {
                size: 2,
                classes: HashMap::from([(a, bits & 3), (b, (bits >> 2) & 3), (c, (bits >> 4) & 3)]),
                edges: HashMap::from([((r, 0), (bits >> 6) & 3), ((r, 1), bits >> 8)]),
                individuals: HashMap::new(),
            };
            verify::check_omissions(&s, &model, &index);
        }
    }
    #[test]
    #[ignore = "requires RUSTDL_ORE_DIR with the four matched ORE inputs"]
    fn verify_index_matched_inputs() {
        let dir = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        for id in ["1066", "11196", "11553", "15695"] {
            let path = dir.join(format!("ore_ont_{id}.owl"));
            let mut s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
            s.verification = Some(verify::Index::build(&s.names, &s.axioms, None).unwrap());
            let end = Instant::now() + Duration::from_secs(30);
            // Test builds compare the two verdicts before publishing evidence.
            let stride = s.roots.iter().flatten().count().div_ceil(256).max(1);
            for root in s.roots.iter().flatten().step_by(stride) {
                assert!(Instant::now() < end);
                let _ = s.witness(
                    s.ids[root],
                    Some(Instant::now() + Duration::from_millis(40)),
                );
            }
            eprintln!("ORE {id} verified={}", s.checked.load(Ordering::Relaxed));
            s.report();
            assert!(s.checked.load(Ordering::Relaxed) > 0);
        }
    }
    #[test]
    fn indexed_selection_matches_scan_across_roots() {
        let s = fixture(
            "ClassAssertion(:K :i)
         SubClassOf(:A ObjectSomeValuesFrom(:p :D))
         ObjectPropertyDomain(:p :E) ObjectPropertyRange(:p :F)
         EquivalentClasses(:G ObjectIntersectionOf(:E :F))
         SubClassOf(ObjectSomeValuesFrom(:p :G) :H)
         SubClassOf(ObjectMinCardinality(1 :p :D) :J)
         SubClassOf(ObjectUnionOf(:J :Z) :A)
         DisjointClasses(:K :J :H)
         SubClassOf(ObjectComplementOf(:A) :Y)
         SubClassOf(ObjectMaxCardinality(1 :q :H) :M)
         SubClassOf(ObjectMinCardinality(0 :q :G) :L)",
        )
        .unwrap();
        search::compare_selection(&s, 1);
    }
    #[test]
    #[ignore = "requires RUSTDL_ORE_DIR with ore_ont_15695.owl"]
    fn indexed_selection_15695() {
        let path = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap())
            .join("ore_ont_15695.owl");
        let s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
        search::compare_selection(&s, 64);
    }
    #[test]
    fn coverage_requires_a_checked_witness_and_reuses_it() {
        use crate::LabelOracle::{Finite, NoVerdict};
        let s = fixture("SubClassOf(:A :B) DisjointClasses(:B :C)").unwrap();
        let (a, b, c) = (
            s.ids[&key(&s, "A")],
            s.ids[&key(&s, "B")],
            s.ids[&key(&s, "C")],
        );
        let limit = Instant::now() + Duration::from_secs(5);
        let answer = s.cover_probe(a, limit, |d| d == a, |_| NoVerdict);
        assert!(
            matches!(answer,Finite(row) if row.contains(&a) && row.contains(&b) && !row.contains(&c))
        );
        let reply = s.cover_probe(b, limit, |d| d == b, |_| unreachable!());
        assert!(matches!(reply,Finite(row) if row.contains(&b) && !row.contains(&c)));
        assert_eq!(s.checked.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn relaxed_parent_query_keeps_entailed_class_and_reuses_other_witnesses() {
        let mut s = fixture("SubClassOf(:A :B) SubClassOf(:A ObjectUnionOf(:C :D))").unwrap();
        s.parent_retry = true;
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(5);
        assert!(
            s.check_parents(a, Instant::now(), true, |_| false)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        assert!(
            s.check_parents(a, end, false, |id| id != b && id != c)
                .is_none()
        );
        assert_eq!(s.relaxed.load(Ordering::Relaxed), 0);
        let row = s
            .check_parents(a, end, true, |id| id != b && id != c)
            .unwrap();
        assert!(row.contains(&a) && row.contains(&b) && row.contains(&d) && !row.contains(&c));
        assert_eq!(s.recovered.load(Ordering::Relaxed), 1);
        // Reversing the exclusion witnesses the other disjunct. Neither
        // witness alone can eliminate both candidates from the cached row.
        let row = s.check_parents(a, end, true, |id| id != d).unwrap();
        assert!(row.contains(&a) && row.contains(&b) && !row.contains(&c) && !row.contains(&d));
        assert!(s.check_parents(a, end, true, |id| id != b).is_none());
        assert_eq!(s.cached(a).unwrap(), row);
    }

    #[test]
    fn relaxed_parent_query_is_bounded_and_failure_is_inconclusive() {
        let mut s =
            fixture("SubClassOf(:A ObjectIntersectionOf(:B :C :D :E :F :G :H :I))").unwrap();
        s.parent_retry = true;
        let a = s.ids[&key(&s, "A")];
        let end = Instant::now() + Duration::from_secs(5);
        assert!(s.check_parents(a, end, true, |_| false).is_none());
        assert!(s.cached(a).is_none());
        assert_eq!(s.relaxed.load(Ordering::Relaxed), 6);
        assert_eq!(s.recovered.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn parent_group_exclusions_are_local_and_failure_publishes_nothing() {
        let s = fixture("SubClassOf(:A :B) DisjointClasses(:A :C)").unwrap();
        let a = s.ids[&key(&s, "A")];
        let b = s.ids[&key(&s, "B")];
        let c = s.ids[&key(&s, "C")];
        let end = Instant::now() + Duration::from_secs(5);
        // Asking to exclude B is impossible. Neither exclusion is evidence.
        assert!(
            s.check_parents(a, end, false, |id| id != b && id != c)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        assert_eq!(s.checked.load(Ordering::Relaxed), 0);
        let row = s.check_parents(a, end, false, |id| id != c).unwrap();
        assert!(row.contains(&a) && row.contains(&b) && !row.contains(&c));
        // Reusing the solver must not carry the negative C assumption.
        let row = s.check_parents(c, end, false, |id| id != a).unwrap();
        assert!(row.contains(&c) && !row.contains(&a));
        assert_eq!(s.checked.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn parent_group_failure_on_a_disjunction_proves_neither_disjunct() {
        let s = fixture("SubClassOf(:A ObjectUnionOf(:B :C))").unwrap();
        let a = s.ids[&key(&s, "A")];
        let b = s.ids[&key(&s, "B")];
        let c = s.ids[&key(&s, "C")];
        let end = Instant::now() + Duration::from_secs(5);
        assert!(
            s.check_parents(a, end, false, |id| id != b && id != c)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        assert!(s.check_parents(a, end, false, |id| id != b).is_some());
        assert!(s.check_parents(a, end, false, |id| id != c).is_some());
        let row = s.cached(a).unwrap();
        assert!(row.contains(&a) && !row.contains(&b) && !row.contains(&c));
    }

    #[test]
    #[ignore = "requires RUSTDL_ORE_DIR and RUSTDL_PAIR_TRACES with traced walk logs"]
    fn replay_local_refutations_with_full_checker() {
        use std::{collections::BTreeMap, fs, path::PathBuf};
        let files = PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        let traces = PathBuf::from(std::env::var_os("RUSTDL_PAIR_TRACES").unwrap());
        for id in ["11196", "11553"] {
            let path = files.join(format!("ore_ont_{id}.owl"));
            let mut s = source(&fs::read_to_string(path).unwrap()).unwrap();
            s.verification = None;
            let mut rows = BTreeMap::new();
            for line in fs::read_to_string(traces.join(format!("{id}-1.log")))
                .unwrap()
                .lines()
            {
                if let Some(pair) = line.strip_prefix("LOCAL\t") {
                    let (a, b) = pair.split_once('\t').unwrap();
                    let get = |name: &str| s.ids[&s.names.m[&format!("<{name}>")]];
                    rows.entry(get(a))
                        .or_insert_with(HashSet::new)
                        .insert(get(b));
                }
            }
            let total: usize = rows.values().map(HashSet::len).sum();
            assert!(total > 0);
            let end = Instant::now() + Duration::from_secs(60);
            for _ in 0..3 {
                for (&a, targets) in &mut rows {
                    if targets.is_empty() {
                        continue;
                    }
                    assert!(Instant::now() < end);
                    if let Some(row) = s.local_row(a, end, |b| !targets.contains(&b)) {
                        targets.retain(|d| row.contains(d));
                    }
                }
            }
            // The original row may also have inherited evidence from
            // smaller domains. Retry individual targets on fresh solvers.
            for (&a, targets) in &mut rows {
                targets.retain(|&d| {
                    for mode in [Query::Label, Query::Parents, Query::Replay] {
                        assert!(Instant::now() < end);
                        for solver in &s.solvers {
                            solver.lock().unwrap().take();
                        }
                        if s.try_witness(a, Some(end), Some(&|b| b != d), mode)
                            .is_some_and(|row| !row.contains(&d))
                        {
                            return false;
                        }
                    }
                    let name = |x: ClassId| &s.names.v[s.roots[x.index() as usize].unwrap()];
                    println!("unresolved {} {}", name(a), name(d));
                    true
                });
            }
            let remaining: usize = rows.values().map(HashSet::len).sum();
            println!("REPLAY {id} total={total} remaining={remaining}");
            assert_eq!(remaining, 0);
        }
    }

    // These are search hints for a fixed corpus, never semantic bounds.
    // Always check the model against the original input, not a module.
    #[test]
    #[ignore = "requires RUSTDL_ORE_DIR and extended SAT budgets"]
    fn replay_module_counterexamples() {
        use std::{fs, path::PathBuf};
        let files = PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        for (id, expected) in [("11196", 2768), ("11553", 2864)] {
            let path = files.join(format!("ore_ont_{id}.owl"));
            let mut s = source(&fs::read_to_string(path).unwrap()).unwrap();
            s.verification = None;
            let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../scripts/ore-modules")
                .join(format!("{id}.tsv"));
            let (mut checked, mut cached, mut small, mut large) = (0, 0, 0, 0);
            for line in fs::read_to_string(file).unwrap().lines() {
                let mut fields = line.split('\t');
                let hint = fields.nth(1).unwrap().strip_prefix("finite").unwrap_or("");
                let mut ids = fields.map(|name| {
                    let iri = name.replace("obo:", "http://purl.obolibrary.org/obo/");
                    s.ids[&s.names.m[&format!("<{iri}>")]]
                });
                let a = ids.next().unwrap();
                let mut targets: HashSet<_> = ids.collect();
                checked += targets.len();
                if let Some(labels) = s.cached(a) {
                    let n = targets.len();
                    targets.retain(|d| labels.contains(d));
                    cached += n - targets.len();
                }
                if targets.is_empty() {
                    continue;
                }
                let n = targets.len();
                if let Some(row) =
                    s.local_row(a, Instant::now() + Duration::from_millis(150), |b| {
                        !targets.contains(&b)
                    })
                {
                    targets.retain(|d| row.contains(d));
                }
                small += n - targets.len();
                if targets.is_empty() {
                    continue;
                }
                let n = targets.len();
                if let Some(row) =
                    s.large_row(a, Instant::now() + Duration::from_millis(400), |b| {
                        !targets.contains(&b)
                    })
                {
                    targets.retain(|d| row.contains(d));
                }
                large += n - targets.len();
                if targets.is_empty() {
                    continue;
                }
                println!(
                    "retry {id} {} pairs={}",
                    s.names.v[s.roots[a.index() as usize].unwrap()],
                    targets.len()
                );
                let root = s.roots[a.index() as usize].unwrap();
                let mut sizes = vec![4, 6, 8, 12];
                if !hint.is_empty() {
                    sizes = vec![hint.parse().unwrap()];
                }
                let success = sizes.into_iter().any(|size| {
                    assert!((2..=16).contains(&size));
                    s.solvers[size].lock().unwrap().take();
                    let deadline =
                        Instant::now() + Duration::from_secs(if hint.is_empty() { 5 } else { 150 });
                    let result = search::find_with_limit(
                        &s,
                        root,
                        deadline,
                        Some(&|b| !targets.contains(&b)),
                        Query::Module(size),
                    );
                    if result.is_some_and(|labels| labels.is_disjoint(&targets)) {
                        println!(
                            "verified {id} {} size={size} pairs={}",
                            s.names.v[root],
                            targets.len()
                        );
                        true
                    } else {
                        false
                    }
                });
                assert!(
                    success,
                    "no verified countermodel for {id} {}",
                    s.names.v[root]
                );
            }
            println!(
                "MODULE {id} pairs={checked} cached={cached} small={small} large={large} extended={} large_reused={}",
                checked - cached - small - large,
                s.large_reused.load(Ordering::Relaxed)
            );
            assert_eq!(checked, expected);
        }
    }

    #[test]
    fn walk_releases_preparation_slots_but_keeps_evidence_and_large_solver() {
        let s = fixture("SubClassOf(:A :B) SubClassOf(:X ObjectMinCardinality(12 :r :B))").unwrap();
        let [a, b, x] = ["A", "B", "X"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(5);
        let row = s.check_parents(a, end, false, |_| true).unwrap();
        assert!(row.contains(&b));
        assert!(s.solvers[3].lock().unwrap().is_some());
        s.prepare_local_walk();
        assert!(s.solvers[3].lock().unwrap().is_none());
        assert_eq!(s.cached(a), Some(row));
        assert!(s.large_row(x, end, |_| true).is_some());
        s.prepare_local_walk();
        assert!(s.solvers[12].lock().unwrap().is_some());
        for size in [10, 11] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn class_and_root_retries_only_publish_verified_evidence() {
        let source = fixture("SubClassOf(:A :B) SubClassOf(:X ObjectMinCardinality(5 :r :B)) SubClassOf(:Y owl:Nothing)").unwrap();
        let [a, b, x, y] = ["A", "B", "X", "Y"].map(|v| source.ids[&key(&source, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(source.class_witness(a, end));
        assert!(source.cached(a).unwrap().contains(&b));
        assert!(!source.class_witness(x, end));
        assert!(source.cached(x).is_none());
        assert!(source.rescue_row(x, Instant::now()).is_none());
        assert!(source.rescue_row(x, end).unwrap().contains(&x));
        assert!(source.rescue_row(y, end).is_none());
        assert!(source.cached(y).is_none());
        for size in [9, 10, 12, 13, 14] {
            assert!(source.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn private_rescue_can_verify_a_fourteen_element_witness() {
        let source = fixture("SubClassOf(:A ObjectMinCardinality(14 :r :B))").unwrap();
        let a = source.ids[&key(&source, "A")];
        let end = Instant::now() + Duration::from_secs(3);
        assert!(source.rescue_row(a, end).unwrap().contains(&a));
        assert!(source.cached(a).is_some());
        assert!(source.solvers[14].lock().unwrap().is_none());
    }

    #[test]
    fn parent_witness_requires_a_model_and_keeps_exclusions_temporary() {
        let source = fixture("SubClassOf(:A ObjectMinCardinality(6 :r :B)) SubClassOf(:A :C) SubClassOf(:D ObjectMinCardinality(7 :r :B))").unwrap();
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| source.ids[&key(&source, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(source.parent_witness(a, Instant::now(), |_| true).is_none());
        assert!(source.parent_witness(a, end, |id| id != c).is_none());
        assert!(source.cached(a).is_none());
        let row = source.parent_witness(a, end, |id| id != d).unwrap();
        assert!(row.contains(&c) && row.contains(&b) && !row.contains(&d));
        assert!(source.parent_witness(d, end, |_| true).is_none());
        assert!(source.cached(d).is_none());
    }

    #[test]
    fn adaptive_batches_preserve_required_labels_and_check_partial_rows() {
        let s = fixture(
            "SubClassOf(:A :B) SubClassOf(:B ObjectMinCardinality(6 :r :C)) SubClassOf(:D :E)",
        )
        .unwrap();
        let [a, b, _c, d, e] = ["A", "B", "C", "D", "E"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(
            s.inherited_batch(a, Instant::now(), &HashSet::from([d]))
                .is_none()
        );
        assert!(s.compact_batch(a, end, &HashSet::from([b, d])).is_none());
        assert!(
            s.check_frontier(a, end, &HashSet::from([b, e]), false)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        for row in [
            s.compact_batch(a, end, &HashSet::from([d, e])),
            s.inherited_batch(a, end, &HashSet::from([e])),
        ] {
            let row = row.unwrap();
            assert!(row.contains(&a) && row.contains(&b) && !row.contains(&e));
        }
        for size in [4, 6, 8, 10, 14] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn frontier_requires_verified_exclusions_and_drops_private_solvers() {
        let s = fixture("SubClassOf(:A :B) SubClassOf(:A ObjectUnionOf(:C :D))").unwrap();
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(
            s.check_frontier(a, Instant::now(), &HashSet::from([c]), false)
                .is_none()
        );
        for group in [HashSet::from([b]), HashSet::from([c, d])] {
            assert!(s.check_frontier(a, end, &group, false).is_none());
            assert!(s.cached(a).is_none());
        }
        let row = s
            .check_frontier(a, end, &HashSet::from([c]), false)
            .unwrap();
        assert!(row.contains(&b) && row.contains(&d) && !row.contains(&c));
        for size in [13, 15] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn compact_parent_probe_keeps_entailed_parents_and_discards_private_state() {
        let mut s = fixture(
            "SubClassOf(:A :D)
             SubClassOf(:A ObjectSomeValuesFrom(:p :X))
             SubClassOf(:A ObjectSomeValuesFrom(:q :Y))
             SubClassOf(:A ObjectSomeValuesFrom(:t :Z))",
        )
        .unwrap();
        s.selection = Some(search::Index::build(&s.names, &s.axioms, None).unwrap());
        let [a, d, x] = ["A", "D", "X"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(2);
        assert!(s.compact_parent_row(a, Instant::now(), |_| true).is_none());
        assert!(s.compact_parent_row(a, end, |id| id != d).is_none());
        assert!(s.cached(a).is_none());
        let row = s.compact_parent_row(a, end, |id| id != x).unwrap();
        assert!(row.contains(&a) && row.contains(&d) && !row.contains(&x));
        assert!(s.solvers[4].lock().unwrap().is_none());
        assert!(s.compact_parent_row(a, end, |_| true).is_none());
    }

    #[test]
    fn extended_ordered_budget_needs_mixed_roles_and_repeated_demands() {
        let mut s = fixture(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :X))
             SubClassOf(:A ObjectSomeValuesFrom(:r :Y))
             SubClassOf(:A ObjectSomeValuesFrom(:s :Z))
             SubClassOf(:P ObjectSomeValuesFrom(:r :X))
             SubClassOf(:P ObjectSomeValuesFrom(:s :Y))
             SubClassOf(:Q ObjectSomeValuesFrom(:r :X))
             SubClassOf(:Q ObjectSomeValuesFrom(:r :Y))",
        )
        .unwrap();
        let [a, p, q] = ["A", "P", "Q"].map(|v| s.ids[&key(&s, v)]);
        s.selection = Some(search::Index::build(&s.names, &s.axioms, None).unwrap());
        assert!(s.mixed_demands(a));
        assert!(!s.mixed_demands(p));
        assert!(!s.mixed_demands(q));
        assert!(s.repeated_single_role(q));
        assert!(!s.repeated_single_role(p));
        assert!(!s.repeated_single_role(a));
        s.selection = None;
        assert!(!s.mixed_demands(a));
    }

    #[test]
    fn implicit_and_single_role_batches_preserve_required_parents() {
        for axiom in [
            "EquivalentClasses(:A ObjectIntersectionOf(:D ObjectSomeValuesFrom(:r :B)))",
            "SubClassOf(:A :D) SubClassOf(:A ObjectSomeValuesFrom(:r :B))",
        ] {
            let s = fixture(axiom).unwrap();
            let [a, b, d] = ["A", "B", "D"].map(|v| s.ids[&key(&s, v)]);
            let end = Instant::now() + Duration::from_secs(3);
            assert!(
                s.check_frontier(a, end, &HashSet::from([d]), true)
                    .is_none()
            );
            let row = s.check_frontier(a, end, &HashSet::from([b]), true).unwrap();
            assert!(row.contains(&a) && row.contains(&d) && !row.contains(&b));
            for size in [10, 14, 15, 16] {
                assert!(s.solvers[size].lock().unwrap().is_none());
            }
        }
    }

    // Sample by position across the whole cut, outside the timed classifier.
    // Rebuild ordinary saturation only. Include even earlier empty classes,
    // so the exclusion request can be stricter than the actual walk.
    #[test]
    #[ignore = "requires a matching ORE input and unvisited trace"]
    fn profile_unvisited_roots() {
        let input = std::fs::read(std::env::var_os("RUSTDL_PROFILE_INPUT").unwrap()).unwrap();
        let trace =
            std::fs::read_to_string(std::env::var_os("RUSTDL_PROFILE_TRACE").unwrap()).unwrap();
        let (o, _): (SetOntology<RcStr>, _) =
            read(&mut Cursor::new(input), Default::default()).unwrap();
        let ir = convert_ontology(&o).unwrap();
        let closure = owl_dl_saturation::saturate(&ir);
        let mut s = Source::build(&o, &ir, None).unwrap();
        s.compact = true;
        let roots: Vec<_> = trace
            .lines()
            .filter_map(|line| line.strip_prefix("UNVISITED\t"))
            .map(|line| line.split('\t').next().unwrap())
            .collect();
        assert!(!roots.is_empty());
        let n = roots.len().min(192);
        for i in 0..n {
            let iri = roots[(2 * i + 1) * roots.len() / (2 * n)];
            let id = s.ids[&s.names.m[&format!("<{iri}>")]];
            let rank = closure.subsumers_count(id);
            let keep = |d| closure.subsumers_count(d) >= rank || closure.contains(id, d);
            for (size, ms) in [(4, 20), (6, 40), (10, 100)] {
                let start = Instant::now();
                let row = s.try_witness(
                    id,
                    Some(start + Duration::from_millis(ms)),
                    Some(&keep),
                    Query::Focus(size),
                );
                let hit = row.is_some_and(|r| r.contains(&id) && r.into_iter().all(keep));
                eprintln!(
                    "PROFILE\t{iri}\t{size}\t{hit}\t{}",
                    start.elapsed().as_micros()
                );
                if hit {
                    break;
                }
            }
        }
    }

    #[test]
    fn distinct_role_frontier_keeps_entailed_parents_and_discards_solver() {
        let s = fixture(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B))
             SubClassOf(:A ObjectSomeValuesFrom(:s :C))
             SubClassOf(:A :D)",
        )
        .unwrap();
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(
            s.check_frontier(a, end, &HashSet::from([b, d]), false)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        let row = s
            .check_frontier(a, end, &HashSet::from([b, c]), false)
            .unwrap();
        assert!(row.contains(&a) && row.contains(&d));
        assert!(!row.contains(&b) && !row.contains(&c));
        for size in [11, 12, 14] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn mixed_role_frontier_retries_without_ordering_when_an_individual_is_pinned() {
        let s = fixture(
            "SubClassOf(:A ObjectMinCardinality(9 :r :A))
             SubClassOf(:A ObjectSomeValuesFrom(:r :B))
             SubClassOf(:A ObjectSomeValuesFrom(:s :C))
             SubClassOf(:A ObjectSomeValuesFrom(:r :E))
             SubClassOf(:A :D)
             ClassAssertion(ObjectComplementOf(:A) :fixed)",
        )
        .unwrap();
        let [a, b, d] = ["A", "B", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        // The ordering puts A first, but element one is fixed outside A.
        // The unrestricted retry can satisfy the nine required A successors.
        assert!(
            s.check_frontier(a, end, &HashSet::from([d]), false)
                .is_none()
        );
        assert!(s.cached(a).is_none());
        let row = s
            .check_frontier(a, end, &HashSet::from([b]), false)
            .unwrap();
        assert!(row.contains(&a) && row.contains(&d) && !row.contains(&b));
        for size in [11, 13] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    #[ignore = "requires ORE 11196, 11553 and release-mode SAT budgets"]
    fn replay_frontier_groups() {
        let dir = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        for (id, counts) in [
            ("11196", &[22, 27, 31][..]),
            ("11553", &[18, 91, 18, 79][..]),
        ] {
            let path = dir.join(format!("ore_ont_{id}.owl"));
            let mut s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
            s.compact = true;
            let groups = residual_groups(&s, id, "frontier");
            assert_eq!(
                groups.values().map(HashSet::len).collect::<Vec<_>>(),
                counts
            );
            for (root, targets) in groups {
                *s.evidence.lock().unwrap() = Evidence::default();
                let class = s.ids[&s.names.m[&format!("<{root}>")]];
                let start = Instant::now();
                let row = s
                    .check_frontier(class, start + Duration::from_secs(2), &targets, true)
                    .unwrap();
                assert!(row.contains(&class) && row.is_disjoint(&targets));
                println!(
                    "FRONTIER {root} verified={} ms={}",
                    targets.len(),
                    start.elapsed().as_millis()
                );
            }
        }
    }

    #[test]
    #[ignore = "requires ORE 11196 and release-mode SAT budgets"]
    fn replay_inherited_frontiers() {
        let path = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap())
            .join("ore_ont_11196.owl");
        let mut s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
        s.compact = true;
        s.verification = None;
        let groups = residual_groups(&s, "11196", "inherited");
        assert_eq!(groups.len(), 2);
        for (root, targets) in groups {
            *s.evidence.lock().unwrap() = Evidence::default();
            let id = s.ids[&s.names.m[&format!("<{root}>")]];
            assert_eq!(targets.len(), 226);
            assert!(s.no_explicit_demands(id));
            let end = Instant::now() + Duration::from_millis(3500);
            let row = s
                .inherited_batch(id, end, &targets)
                .expect("checked inherited row");
            assert!(row.contains(&id));
            let left = targets.intersection(&row).count();
            eprintln!("{root} excluded {}/226", 226 - left);
            assert!(left <= 30);
        }
    }

    // Independent diagnostic only. Probe the survivors one at a time,
    // reusing omissions but never assuming that a miss proves a link.
    #[test]
    #[ignore = "requires ORE 11196 and several minutes of SAT search"]
    fn profile_inherited_survivors() {
        let path = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap())
            .join("ore_ont_11196.owl");
        let mut s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
        s.compact = true;
        s.verification = None;
        for (root, mut pending) in residual_groups(&s, "11196", "inherited") {
            *s.evidence.lock().unwrap() = Evidence::default();
            let name = s.names.m[&format!("<{root}>")];
            let id = s.ids[&name];
            let end = Instant::now() + Duration::from_millis(3500);
            let row = s.inherited_batch(id, end, &pending).unwrap();
            pending.retain(|d| row.contains(d));
            let mut order: Vec<_> = pending.iter().copied().collect();
            let iri = |d: ClassId| &s.names.v[s.roots[d.index() as usize].unwrap()];
            order.sort_by_key(|&d| iri(d));
            eprintln!("{root} initial survivors {}", pending.len());
            for size in [6, 8, 10, 11] {
                if pending.is_empty() {
                    break;
                }
                for &d in &order {
                    if !pending.contains(&d) {
                        continue;
                    }
                    s.solvers[size].lock().unwrap().take();
                    let end = Instant::now() + Duration::from_secs(4);
                    if let Some(labels) = search::find_with_limit(
                        &s,
                        name,
                        end,
                        Some(&|x| x != d),
                        Query::Module(size),
                    ) {
                        assert!(labels.contains(&id) && !labels.contains(&d));
                        pending.retain(|x| labels.contains(x));
                    }
                }
                eprintln!("{root} size={size} survivors={}", pending.len());
            }
            for d in order {
                if pending.contains(&d) {
                    eprintln!("OPEN\t{root}\t{}", iri(d));
                }
            }
            assert!(pending.is_empty(), "unresolved targets for {root}");
        }
    }

    #[test]
    fn regrouping_keeps_entailed_labels_and_discards_the_solver() {
        let s = fixture("SubClassOf(:A :B) SubClassOf(:A ObjectUnionOf(:C :D))").unwrap();
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(s.regroup_row(a, Instant::now(), |_| true).is_none());
        assert!(s.regroup_row(a, end, |id| id != b).is_none());
        assert!(s.cached(a).is_none());
        let row = s.regroup_row(a, end, |id| id != c && id != d).unwrap();
        assert!(row.contains(&b));
        assert_ne!(row.contains(&c), row.contains(&d));
        assert!(s.solvers[11].lock().unwrap().is_none());
    }

    #[test]
    fn focused_retry_never_accepts_an_entailed_exclusion_or_reuses_the_solver() {
        let s = fixture("SubClassOf(:A :B) SubClassOf(:A ObjectUnionOf(:C :D))").unwrap();
        let [a, b, c, d] = ["A", "B", "C", "D"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(3);
        assert!(s.focus_row(a, c, 1, false, Instant::now()).is_none());
        assert!(s.focus_row(a, b, 1, false, end).is_none());
        assert!(s.cached(a).is_none());
        let first = s.focus_row(a, c, 0, false, end).unwrap();
        assert!(first.contains(&b) && first.contains(&d) && !first.contains(&c));
        let next = s.focus_row(a, d, 1, false, end).unwrap();
        assert!(next.contains(&b) && !next.contains(&c) && !next.contains(&d));
        assert!(s.focus_row(a, b, 2, false, end).is_none());
        assert!(s.focus_row(a, d, 4, false, end).is_some());
        for attempt in 0..5 {
            assert!(s.focus_row(a, b, attempt, true, end).is_none());
            assert!(s.focus_row(a, d, attempt, true, end).is_some());
        }
        assert!(s.focus_row(a, d, 5, true, end).is_none());
        for size in [4, 10, 11, 12, 13] {
            assert!(s.solvers[size].lock().unwrap().is_none());
        }
    }

    #[test]
    fn large_rows_keep_exclusions_temporary_and_check_each_model() {
        let s = fixture(
            "SubClassOf(:A ObjectMinCardinality(8 :r :B))
          SubClassOf(:A ObjectUnionOf(:D :E)) SubClassOf(:A :F)
          SubClassOf(:X ObjectMinCardinality(13 :r :B))",
        )
        .unwrap();
        let [a, b, d, e, f, x] = ["A", "B", "D", "E", "F", "X"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(5);
        assert!(s.large_row(a, Instant::now(), |_| true).is_none());
        assert!(s.local_row(a, end, |_| true).is_none());
        let first = s.large_row(a, end, |id| id != d).unwrap();
        assert!(first.contains(&e) && first.contains(&f) && !first.contains(&d));
        assert!(s.cached(b).is_some());
        let second = s.large_row(a, end, |id| id != e).unwrap();
        assert!(second.contains(&f) && !second.contains(&d) && !second.contains(&e));
        assert!(s.large_reused.load(Ordering::Relaxed) > 0);
        assert!(s.large_row(x, end, |_| true).is_none());
        assert!(s.cached(x).is_none());
    }

    #[test]
    fn local_row_reuses_verified_evidence_without_leaking_exclusions() {
        let s = fixture(
            "SubClassOf(:A ObjectMinCardinality(4 :r :B))
            SubClassOf(:A ObjectUnionOf(:D :E)) SubClassOf(:A :F)",
        )
        .unwrap();
        let [a, b, d, e, f] = ["A", "B", "D", "E", "F"].map(|v| s.ids[&key(&s, v)]);
        let end = Instant::now() + Duration::from_secs(5);
        assert!(s.check_parents(a, end, false, |_| true).is_none());
        let first = s.local_row(a, end, |id| id != d).unwrap();
        assert!(first.contains(&e) && first.contains(&f) && !first.contains(&d));
        assert!(s.cached(b).is_some());
        let second = s.local_row(a, end, |id| id != e).unwrap();
        assert!(second.contains(&a) && second.contains(&f));
        assert!(!second.contains(&d) && !second.contains(&e));
        assert!(s.reused.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn local_row_expiry_and_domain_exhaustion_publish_nothing() {
        let s = fixture(
            "SubClassOf(:A ObjectMinCardinality(5 :r :B))
            SubClassOf(:D ObjectMinCardinality(7 :r :B))",
        )
        .unwrap();
        let [a, d] = ["A", "D"].map(|v| s.ids[&key(&s, v)]);
        assert!(s.local_row(a, Instant::now(), |_| true).is_none());
        assert!(s.cached(a).is_none());
        let end = Instant::now() + Duration::from_secs(5);
        assert!(s.local_row(d, end, |_| true).is_none());
        assert!(s.cached(d).is_none());
        assert!(s.local_row(a, end, |_| true).unwrap().contains(&a));
        assert!(s.witness(d, Some(end)).is_some());
    }

    #[test]
    fn small_domains_are_not_a_satisfiability_bound() {
        use crate::LabelOracle::NoVerdict;
        let s = fixture("SubClassOf(:A ObjectMinCardinality(4 :r :B))").unwrap();
        let a = s.ids[&key(&s, "A")];
        let limit = Instant::now() + Duration::from_secs(5);
        let mut fallback = false;
        let result = s.cover_probe(
            a,
            limit,
            |d| d == a,
            |end| {
                assert!(end <= limit);
                fallback = true;
                NoVerdict
            },
        );
        assert!(fallback && matches!(result, NoVerdict));
        assert!(s.cached(a).is_none());
        assert!(s.witness(a, Some(limit)).is_some());
    }

    #[test]
    fn label_probe_preserves_answers_and_retries_only_on_failure() {
        use crate::LabelOracle::{Finite, NoVerdict, Unsat};
        let s = fixture("DisjointClasses(:A :B)").unwrap();
        let a = s.ids[&key(&s, "A")];
        let b = s.ids[&key(&s, "B")];
        assert!(matches!(s.probe(a, None, false, |_| Unsat), Unsat));
        assert_eq!(s.attempts.load(Ordering::Relaxed), 0);
        let mut calls = 0;
        let answer = s.probe(a, None, false, |_| {
            calls += 1;
            NoVerdict
        });
        assert!(matches!(answer,Finite(labels) if labels.contains(&a) && !labels.contains(&b)));
        assert_eq!(calls, 1);
        let s = fixture("SubClassOf(:A owl:Nothing)").unwrap();
        let a = s.ids[&key(&s, "A")];
        let mut limits = Vec::new();
        let answer = s.probe(a, None, false, |limit| {
            limits.push(limit);
            if limit.is_some() { NoVerdict } else { Unsat }
        });
        assert!(matches!(answer, Unsat));
        assert_eq!(limits.len(), 2);
        assert!(limits[0].is_some() && limits[1].is_none());
        assert_eq!(s.checked.load(Ordering::Relaxed), 0);
        let mut calls = 0;
        let outer = Instant::now() + Duration::from_secs(5);
        let answer = s.probe(a, Some(outer), true, |end| {
            calls += 1;
            assert!(end.unwrap() <= Instant::now() + Duration::from_millis(5));
            NoVerdict
        });
        assert!(matches!(answer, NoVerdict));
        assert_eq!(calls, 2);
    }
    #[test]
    fn nonroot_and_repeated_membership_refute_independently() {
        let s = fixture("SubClassOf(:A :B)").unwrap();
        let (a, b, c, r) = (key(&s, "A"), key(&s, "B"), key(&s, "C"), key(&s, "r"));
        let mut m = Model {
            size: 3,
            classes: HashMap::from([(a, 1), (b, 7), (c, 6)]),
            edges: HashMap::from([((r, 0), 1), ((r, 1), 2)]),
            individuals: HashMap::new(),
        };
        let end = Instant::now() + Duration::from_secs(2);
        // Missing the final element's existential invalidates the entire model.
        assert!(m.check(&s, a, end).is_none());
        for k in [a, b, c] {
            assert!(s.cached(s.ids[&k]).is_none());
        }
        m.edges.insert((r, 2), 4);
        assert_eq!(
            m.check(&s, a, end),
            Some(HashSet::from([s.ids[&a], s.ids[&b]]))
        );
        assert_eq!(s.cached(s.ids[&b]), Some(HashSet::from([s.ids[&b]])));
        let reply = s.probe(s.ids[&c], None, false, |_| unreachable!());
        assert!(
            matches!(reply,crate::LabelOracle::Finite(row) if row==HashSet::from([s.ids[&b],s.ids[&c]]))
        );
        // A second checked interpretation separates C from B.
        m.classes.insert(b, 3);
        m.edges.insert((key(&s, "s"), 2), 4);
        assert!(m.check(&s, a, end).is_some());
        assert_eq!(s.cached(s.ids[&c]), Some(HashSet::from([s.ids[&c]])));
        assert_eq!(s.attempts.load(Ordering::Relaxed), 0);
    }
    #[test]
    fn solver_reuse_scopes_root_and_negative_assumptions() {
        let s = fixture("DisjointClasses(:A :B) SubClassOf(:D :A) SubClassOf(:D :B)").unwrap();
        let id = |name| s.ids[&key(&s, name)];
        let a = id("A");
        let b = id("B");
        let d = id("D");
        // D is impossible. Neither that failed assumption nor the other
        // root's negative assumptions may constrain the next query.
        for (root, absent) in [(a, b), (b, a), (a, b)] {
            let row = s.witness(root, None).unwrap();
            assert!(row.contains(&root) && !row.contains(&absent));
            assert!(s.witness(d, None).is_none());
        }
        assert!(s.reused.load(Ordering::Relaxed) >= 3);
        assert!(s.retained.load(Ordering::Relaxed) > 0);
        assert!(s.cached(d).is_none());
        assert!(s.witness(a, Some(Instant::now())).is_none());
        assert!(s.witness(b, None).is_some());
    }

    #[test]
    fn solver_rollover_and_parallel_leases_preserve_disjointness() {
        let s = fixture("DisjointClasses(:A :B)").unwrap();
        let a = s.ids[&key(&s, "A")];
        let b = s.ids[&key(&s, "B")];
        std::thread::scope(|scope| {
            for (root, absent) in [(a, b), (b, a)] {
                let source = &s;
                scope.spawn(move || {
                    for _ in 0..70 {
                        let row = source.witness(root, None).unwrap();
                        assert!(row.contains(&root) && !row.contains(&absent));
                    }
                });
            }
        });
        assert_eq!(s.checked.load(Ordering::Relaxed), 140);
    }

    #[test]
    fn checks_every_element_and_root() {
        let s =
            fixture("DisjointClasses(:A :B) SubClassOf(:A ObjectMaxCardinality(1 :r owl:Thing))")
                .unwrap();
        let root = key(&s, "A");
        let r = key(&s, "r");
        let mut m = Model {
            size: 2,
            classes: HashMap::from([(root, 1), (key(&s, "B"), 2)]),
            edges: HashMap::from([((r, 0), 2), ((r, 1), 2)]),
            individuals: HashMap::new(),
        };
        let check = |m: &Model| m.check(&s, root, Instant::now() + Duration::from_secs(1));
        assert_eq!(check(&m), Some(HashSet::from([s.ids[&root]])));
        m.edges.remove(&(r, 1));
        assert!(check(&m).is_none());
        m.edges.insert((r, 1), 2);
        m.edges.insert((r, 0), 3);
        assert!(check(&m).is_none());
        m.edges.insert((r, 0), 2);
        m.classes.insert(root, 3);
        assert!(check(&m).is_none());
        m.classes.remove(&root);
        assert!(check(&m).is_none());
    }
    #[test]
    fn unsupported_or_missing_trigger_disables_search() {
        assert!(fixture("FunctionalObjectProperty(:r)").is_none());
        assert!(fixture("SubClassOf(:A ObjectAllValuesFrom(:r :B))").is_none());
        assert!(source("Ontology(Declaration(Class(<http://ex/A>)))").is_none());
    }
    #[test]
    fn failure_or_expiry_gives_no_verdict() {
        let s = fixture("SubClassOf(:A owl:Nothing)").unwrap();
        let a = s.ids[&key(&s, "A")];
        assert!(s.witness(a, None).is_none());
        let s = fixture("SubClassOf(:A :B)").unwrap();
        let a = s.ids[&key(&s, "A")];
        assert!(s.witness(a, Some(Instant::now())).is_none());
        let labels = s.witness(a, None).unwrap();
        assert!(labels.contains(&a) && labels.contains(&s.ids[&key(&s, "B")]));
    }
    #[test]
    fn checks_role_closure_and_individual() {
        let s=fixture("SubObjectPropertyOf(ObjectPropertyChain(:r :r) :t) InverseObjectProperties(:t :u) ClassAssertion(:B :i)").unwrap();
        let root = key(&s, "A");
        let mut m = Model {
            size: 2,
            classes: HashMap::from([(root, 1), (key(&s, "B"), 2)]),
            edges: HashMap::from([
                ((key(&s, "r"), 0), 2),
                ((key(&s, "r"), 1), 2),
                ((key(&s, "t"), 0), 2),
                ((key(&s, "t"), 1), 2),
                ((key(&s, "u"), 1), 3),
            ]),
            individuals: HashMap::from([(key(&s, "i"), 1)]),
        };
        let check = |m: &Model| m.check(&s, root, Instant::now() + Duration::from_secs(1));
        assert!(check(&m).is_some());
        m.individuals.insert(key(&s, "i"), 0);
        assert!(check(&m).is_none());
        m.individuals.insert(key(&s, "i"), 1);
        m.edges.remove(&(key(&s, "u"), 1));
        assert!(check(&m).is_none());
        m.edges.remove(&(key(&s, "t"), 0));
        m.edges.remove(&(key(&s, "t"), 1));
        assert!(check(&m).is_none());
    }
    /// Same class order, selector, assumptions, domains and checker. Alternate
    /// the first arm to limit ordering effects. Bypass the label-cache shortcut.
    #[test]
    #[ignore = "requires RUSTDL_FINITE_FIXTURES with the four ORE inputs and stalled.tsv"]
    fn fixed_query_comparison() {
        use std::{fs, path::PathBuf};
        let base = PathBuf::from(std::env::var_os("RUSTDL_FINITE_FIXTURES").unwrap());
        let rows = fs::read_to_string(base.join("stalled.tsv")).unwrap();
        let mut count = 0;
        for id in ["1066", "11196", "11553", "15695"] {
            let text = fs::read_to_string(base.join(format!("inputs/ore_ont_{id}.owl"))).unwrap();
            let arms = [source(&text).unwrap(), source(&text).unwrap()];
            for row in rows.lines() {
                let mut fields = row.split_whitespace();
                if fields.next() != Some(id) {
                    continue;
                }
                let iri = fields.next().unwrap();
                for arm in [count % 2, 1 - count % 2] {
                    let s = &arms[arm];
                    let class = s.ids[&s.names.m[&format!("<{iri}>")]];
                    let enc = s.encode.us.load(Ordering::Relaxed);
                    let solve = s.solve.us.load(Ordering::Relaxed);
                    let t = Instant::now();
                    let result = s.witness(class, None);
                    if arm == 0 {
                        for solver in &s.solvers {
                            solver.lock().unwrap().take();
                        }
                    }
                    let wall = t.elapsed().as_micros();
                    assert!(result.as_ref().is_none_or(|r| r.contains(&class)));
                    println!(
                        "FIXED,{id},{iri},{arm},{},{wall},{},{}",
                        result.is_some(),
                        s.encode.us.load(Ordering::Relaxed) - enc,
                        s.solve.us.load(Ordering::Relaxed) - solve
                    );
                }
                count += 1;
            }
        }
        assert_eq!(count, 166);
    }
    /// Replay external, independently checked interpretations without invoking SAT.
    #[test]
    #[ignore = "requires RUSTDL_FINITE_FIXTURES with the four ORE inputs and OWLAPI-checked models"]
    fn replay_owlapi_models() {
        use std::{fs, path::PathBuf};
        let base = PathBuf::from(std::env::var_os("RUSTDL_FINITE_FIXTURES").unwrap());
        let rows = fs::read_to_string(base.join("stalled.tsv")).unwrap();
        let mut count = 0;
        for id in ["1066", "11196", "11553", "15695"] {
            let s =
                source(&fs::read_to_string(base.join(format!("inputs/ore_ont_{id}.owl"))).unwrap())
                    .unwrap();
            for row in rows.lines() {
                let mut fields = row.split_whitespace();
                if fields.next() != Some(id) {
                    continue;
                }
                let iri = fields.next().unwrap();
                let root = s.names.m[&format!("<{iri}>")];
                let path = base.join(format!(
                    "extended/{id}-{}.model",
                    iri.rsplit('/').next().unwrap()
                ));
                let mut data = fs::read_to_string(&path).unwrap_or_default();
                if data.trim().is_empty() {
                    data = fs::read_to_string(path.with_extension("retry.model")).unwrap();
                }
                let mut m = Model {
                    size: 0,
                    classes: HashMap::new(),
                    edges: HashMap::new(),
                    individuals: HashMap::new(),
                };
                for line in data.lines() {
                    let v: Vec<_> = line.split_whitespace().collect();
                    match v.as_slice() {
                        ["N", n] => m.size = n.parse().unwrap(),
                        ["C", c, i] => {
                            *m.classes.entry(s.names.m[*c]).or_default() |=
                                1 << i.parse::<usize>().unwrap()
                        }
                        ["R", r, i, j] => {
                            *m.edges
                                .entry((s.names.m[*r], i.parse().unwrap()))
                                .or_default() |= 1 << j.parse::<usize>().unwrap()
                        }
                        ["I", name, i] => {
                            m.individuals.insert(s.names.m[*name], i.parse().unwrap());
                        }
                        _ => panic!("invalid fixture {line}"),
                    }
                }
                let end = Instant::now() + Duration::from_secs(5);
                assert!(m.check(&s, root, end).is_some(), "{id} {iri}");
                m.classes.remove(&root);
                assert!(m.check(&s, root, end).is_none());
                count += 1;
            }
        }
        assert_eq!(count, 166);
    }

    #[test]
    #[ignore = "requires RUSTDL_MISS_DIR with original ontologies and HermiT query TSVs"]
    fn targeted_gaps() {
        let base = std::path::PathBuf::from(std::env::var_os("RUSTDL_MISS_DIR").unwrap());
        for id in ["11196", "1066"] {
            let text = std::fs::read(base.join(format!("ore_ont_{id}.owl"))).unwrap();
            let (o, _): (SetOntology<RcStr>, _) =
                read(&mut Cursor::new(text), Default::default()).unwrap();
            let ir = convert_ontology(&o).unwrap();
            let map: HashMap<_, _> = ir
                .vocabulary
                .classes()
                .map(|(k, v)| (v.to_owned(), k))
                .collect();
            let closure = owl_dl_saturation::saturate(&ir);
            let prep = crate::PreparedOntology::from_internal_with_deadline(
                ir,
                None,
                Some(closure.clone()),
            )
            .unwrap()
            .unwrap();
            let rows = std::fs::read_to_string(base.join(format!("hermit{id}.tsv"))).unwrap();
            for ms in [5, 100, 1000] {
                for line in rows.lines() {
                    let mut fields = line.split_whitespace();
                    let a = fields.next().unwrap();
                    let b = fields.next().unwrap();
                    let sub = map[a];
                    let sup = map.get(b).copied();
                    let early = sup.map_or_else(
                        || closure.is_unsatisfiable(sub),
                        |k| closure.contains(sub, k),
                    );
                    let start = Instant::now();
                    let limit = start + Duration::from_millis(ms);
                    let wedge = if let Some(k) = sup {
                        format!("{:?}", prep.hyper_decide_blind(sub, k, Some(limit)).0)
                    } else {
                        match prep.classify_labels(sub, Some(limit)) {
                            crate::LabelOracle::Unsat => "Unsat",
                            crate::LabelOracle::NoVerdict => "Unknown",
                            _ => "Sat",
                        }
                        .to_owned()
                    };
                    let wu = start.elapsed().as_micros();
                    let start = Instant::now();
                    let main = prep.decide_classify_with_deadline(
                        start + Duration::from_millis(ms),
                        move |pool| {
                            let c = pool.atomic(sub);
                            if let Some(k) = sup {
                                let d = pool.atomic(k);
                                let neg = pool.not(d);
                                pool.and(vec![c, neg])
                            } else {
                                c
                            }
                        },
                    );
                    println!(
                        "GAP,{id},{a},{b},{ms},{early},{wedge},{wu},{main:?},{}",
                        start.elapsed().as_micros()
                    );
                }
            }
        }
    }
    fn residual_groups(
        s: &Source,
        id: &str,
        suffix: &str,
    ) -> std::collections::BTreeMap<String, HashSet<ClassId>> {
        use std::{fs, path::PathBuf};
        let traces = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/ore-modules");
        let mut groups = std::collections::BTreeMap::<String, HashSet<ClassId>>::new();
        for line in fs::read_to_string(traces.join(format!("{id}.{suffix}.tsv")))
            .unwrap()
            .lines()
        {
            let mut fields = line
                .split('\t')
                .map(|iri| iri.replace("obo:", "http://purl.obolibrary.org/obo/"));
            let row = groups.entry(fields.next().unwrap()).or_default();
            for target in fields {
                assert!(row.insert(s.ids[&s.names.m[&format!("<{target}>")]]));
            }
        }
        groups
    }

    // Timings are observations. Require a checked countermodel for each
    // target at least once, without making every short trial a CI gate.
    #[test]
    #[ignore = "requires ORE 11196, 11553 and release-mode SAT budgets"]
    fn replay_dense_roots() {
        let path = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap())
            .join("ore_ont_11196.owl");
        let mut s = source(&std::fs::read_to_string(path).unwrap()).unwrap();
        s.verification = None;
        s.compact = true;
        let mut rows: Vec<_> = residual_groups(&s, "11196", "residual")
            .into_iter()
            .filter(|(_, r)| r.len() >= 90)
            .collect();
        assert_eq!(
            rows.iter().map(|(_, r)| r.len()).collect::<Vec<_>>(),
            [106, 95]
        );
        let mut solved = HashSet::new();
        for ms in [400, 350, 300] {
            for reverse in [false, true] {
                if reverse {
                    rows.reverse();
                }
                for (root, targets) in &rows {
                    // Retain the solver pool but require fresh certificates.
                    *s.evidence.lock().unwrap() = Evidence::default();
                    let class = s.ids[&s.names.m[&format!("<{root}>")]];
                    let start = Instant::now();
                    let result = s.large_row(class, start + Duration::from_millis(ms), |b| {
                        !targets.contains(&b)
                    });
                    let count = result.map_or(0, |row| targets.difference(&row).count());
                    println!(
                        "DENSE {root} ms={ms} reverse={reverse} checked={count} elapsed_ms={}",
                        start.elapsed().as_millis()
                    );
                    if count == targets.len() {
                        solved.insert(class);
                    }
                }
                if reverse {
                    rows.reverse();
                }
            }
        }
        assert_eq!(solved.len(), 2);
    }

    #[test]
    #[ignore = "requires ORE sources and fixed walk residuals"]
    fn profile_large_rows() {
        profile_rows("residual", [249, 373], 400, false, false);
    }

    #[test]
    #[ignore = "requires ORE sources and the union of two timed walks"]
    fn profile_walk_gaps() {
        profile_rows("gaps", [82, 72], 400, false, false);
    }

    #[test]
    #[ignore = "requires ORE sources and fixed walk gaps"]
    fn replay_short_gaps() {
        for reverse in [false, true] {
            profile_rows("gaps", [82, 72], 300, reverse, false);
        }
    }

    #[test]
    #[ignore = "requires ORE sources and fixed walk gaps"]
    fn replay_pooled_gaps() {
        for reverse in [false, true] {
            profile_rows("gaps", [82, 72], 300, reverse, true);
        }
    }

    fn profile_rows(
        suffix: &str,
        expected_counts: [usize; 2],
        large_ms: u64,
        reverse: bool,
        pooled: bool,
    ) {
        use std::{fs, path::PathBuf};
        let files = PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());

        for (id, expected) in ["11196", "11553"].into_iter().zip(expected_counts) {
            let path = files.join(format!("ore_ont_{id}.owl"));
            let mut s = source(&fs::read_to_string(path).unwrap()).unwrap();
            s.verification = None;
            let mut groups: Vec<_> = residual_groups(&s, id, suffix).into_iter().collect();
            if reverse {
                groups.reverse();
            }
            let short = large_ms < 400;
            let mut unresolved = 0;
            let mut total = 0;
            for (root, targets) in groups {
                let name = s.names.m[&format!("<{root}>")];
                let class = s.ids[&name];
                total += targets.len();
                if !short && targets.len() >= 40 {
                    search::profile_encoding(&s, name);
                }
                let mut left = targets;
                if let Some(row) = s.cached(class) {
                    left.retain(|d| row.contains(d));
                }
                // Keep the same total row allowance, allowing an in-flight
                // private solver to use the focus slice instead of restarting.
                let shared_end = Instant::now() + Duration::from_millis(100 + large_ms + 180);
                for large in [false, true] {
                    if left.is_empty() {
                        break;
                    }
                    let keep = |b| !left.contains(&b);
                    let row = if large {
                        s.large_row(
                            class,
                            if pooled {
                                shared_end
                            } else {
                                Instant::now() + Duration::from_millis(large_ms)
                            },
                            keep,
                        )
                    } else {
                        s.local_row(
                            class,
                            Instant::now() + Duration::from_millis(if short { 100 } else { 150 }),
                            keep,
                        )
                    };
                    if let Some(labels) = row {
                        left.retain(|d| labels.contains(d));
                    }
                }
                if suffix == "gaps"
                    && let Some(&target) = left.iter().min_by_key(|id| id.index())
                    && let Some(labels) = s.focus_row(
                        class,
                        target,
                        0,
                        false,
                        if pooled {
                            shared_end.min(Instant::now() + Duration::from_millis(180))
                        } else {
                            Instant::now() + Duration::from_millis(if short { 180 } else { 260 })
                        },
                    )
                {
                    left.retain(|d| labels.contains(d));
                }
                unresolved += left.len();
                if !left.is_empty() {
                    println!("open {root} {}", left.len());
                }
            }
            assert_eq!(total, expected);
            println!(
                "RESIDUAL {id} total={total} open={unresolved} large_ms={large_ms} reverse={reverse} pooled={pooled}"
            );
            if short {
                assert_eq!(unresolved, 0);
            }
        }
    }
}
