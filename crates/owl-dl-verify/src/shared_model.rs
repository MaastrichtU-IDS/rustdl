//! One finite model for all classes of an ontology (`rustdl shared-model`, and `classify` with
//! `RUSTDL_SHARED_MODEL`, on by default).
//!
//! A classifier has to refute `C ⊑ D` for every pair that does not hold. One finite model in
//! which every satisfiable class has an element refutes most of them at once. This module
//! has two strictly separate parts:
//!
//! - the construction (`rules`, `construct`) turns the converted ontology and its saturation
//!   closure into a candidate interpretation. It is heuristic and may give up;
//! - the [`checker`] tests a candidate against the axioms of the source ontology. What it
//!   certifies is proved, and it certifies nothing for an ontology with anything it does not
//!   evaluate exactly. Its module documentation states the claim and the proof.
//!
//! The only thing both use is the role automata, which the checker verifies axiom by axiom
//! before trusting them.
//!
//! [`run`] puts them together: several candidates (alternatives of a disjunction taken in
//! either order, choices revised after clashes), each checked by itself. A class certified by
//! one of them is certified; a possible superclass remains only if no candidate refutes it.
//!
//! *Alternatives* that are classes. The two orders begin with the first and the last. If all
//! classes are built for together and at most 1,000 stay undecided, up to four passes begin with
//! the second to the fifth, whatever the passes before them brought. The others are taken only
//! where those before them clash. In batches there are no such passes. Successors are shared
//! under an at-most bound up to a size only.
//!
//! *Batches.* If all classes together are too many, the construction starts from some of them
//! at a time. Each batch gives interpretations that are checked against all axioms by
//! themselves, so their certificates are united like those of several candidates.
//!
//! *Clashes.* A class that clashes in the construction before any choice is probably
//! unsatisfiable. [`Report::clash_axioms`] has the axioms on the way there, usually few, for
//! an engine that can prove it. Nothing here does.

pub(crate) mod automata;
pub mod checker;
mod construct;
mod rules;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fmt;
use std::time::Instant;

use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::ClassId;
use owl_dl_core::convert::convert_ontology;
use owl_dl_core::ontology::InternalOntology;
use owl_dl_saturation::{Subsumers, saturate};

use checker::{Certificate, CheckFailure, Checker, Refusal};
use construct::{Constructor, Way};
use rules::Rules;

/// How the reasons start under which conversion records a rule that it does not apply.
const DROPPED_RULE: &str = "Rule: ";

/// Bounds of a run. All but the deadline are counted, so without one equal input gives
/// equal output.
#[derive(Clone, Debug)]
pub struct Limits {
    /// Elements of the structure under construction, abandoned ones included.
    pub max_contexts: usize,
    /// (element, label) pairs, internal labels included.
    pub max_facts: usize,
    /// Estimated heap bytes of the construction. The ontology and its closure, and the
    /// checker, come on top.
    pub max_bytes: usize,
    /// Rounds of revising choices, per order of choices.
    pub max_choice_rounds: usize,
    /// Steps of the checker, per candidate.
    pub max_check_work: u64,
    /// Rounds of removing and rechecking, per candidate.
    pub max_check_rounds: usize,
    /// Tell children only what an over-approximation finds relevant.
    pub relevance: bool,
    /// Build for at most this many classes at a time; 0: for all, and in batches only if that
    /// reaches one of the bounds above.
    pub batch: usize,
    /// Stop, keeping what is certified so far.
    pub deadline: Option<Instant>,
}

impl Limits {
    fn expired(&self) -> bool {
        self.deadline.is_some_and(|d| Instant::now() >= d)
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_contexts: 1_000_000,
            max_facts: 60_000_000,
            max_bytes: 2_500_000_000,
            max_choice_rounds: 6,
            max_check_work: 20_000_000_000,
            max_check_rounds: 50,
            relevance: true,
            batch: 0,
            deadline: None,
        }
    }
}

/// Why the construction stopped without a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GaveUp {
    Contexts,
    Facts,
    Bytes,
    Deadline,
    /// Too many rules or internal labels.
    Rules,
    /// A number restriction asks for too many successors.
    Cardinality,
    SameIndividual,
    /// An individual's element clashes without any choice.
    IndividualClash,
}

impl GaveUp {
    /// Whether fewer classes at a time can help.
    fn by_size(self) -> bool {
        matches!(self, Self::Contexts | Self::Facts | Self::Bytes)
    }
}

impl fmt::Display for GaveUp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Contexts => "the bound on contexts was reached",
            Self::Facts => "the bound on facts was reached",
            Self::Bytes => "the bound on estimated memory was reached",
            Self::Deadline => "the deadline passed",
            Self::Rules => "too many rules",
            Self::Cardinality => "a number restriction asks for too many successors",
            Self::SameIndividual => "SameIndividual",
            Self::IndividualClash => "an individual clashes",
        })
    }
}

/// What a run used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cost {
    /// The largest number of contexts and facts of a structure.
    pub contexts: usize,
    pub facts: usize,
    /// The largest estimate of the construction's heap bytes.
    pub peak_bytes: usize,
    /// Rounds of choices, over all candidates.
    pub choice_rounds: usize,
}

/// Why a run certified nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Nothing {
    /// The checker does not support the ontology.
    Refused(Refusal),
    /// Conversion failed.
    Conversion(String),
    /// Conversion dropped or approximated axioms, by kind.
    Dropped(Vec<(String, u64)>),
    /// The saturation closure proves the ontology inconsistent.
    Inconsistent,
    /// No candidate was built and checked: what stopped each attempt.
    NoModel(Vec<Attempt>),
}

impl fmt::Display for Nothing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(r) => write!(f, "refused: {r}"),
            Self::Conversion(e) => write!(f, "conversion failed: {e}"),
            Self::Dropped(kinds) => {
                write!(f, "conversion dropped axioms:")?;
                kinds.iter().try_for_each(|(k, n)| write!(f, " {k} ({n})"))
            }
            Self::Inconsistent => write!(f, "the ontology is inconsistent"),
            Self::NoModel(attempts) => {
                write!(f, "no model:")?;
                attempts.iter().try_for_each(|a| write!(f, " {a};"))
            }
        }
    }
}

/// How one candidate, or one order of choices, ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attempt {
    Checked,
    GaveUp(GaveUp),
    Failed(CheckFailure),
}

impl fmt::Display for Attempt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Checked => write!(f, "checked"),
            Self::GaveUp(r) => write!(f, "construction gave up: {r}"),
            Self::Failed(r) => write!(f, "check failed: {r}"),
        }
    }
}

/// The outcome of a run that certified something, or could have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    /// The class names; the numbers below are positions in it.
    pub classes: Vec<String>,
    /// What is proved about each class (see [`checker`]). Without any class if no candidate
    /// passed: then the report is about the clashes only.
    pub certificate: Certificate,
    /// Per certified class, the possible superclasses that the closure does not have: the
    /// pairs left to decide. Empty: the closure's row is proved complete.
    pub open: BTreeMap<u32, Vec<u32>>,
    /// Classes that the closure proves unsatisfiable.
    pub closure_unsatisfiable: Vec<u32>,
    /// Uncertified classes whose element clashed before any choice. Leads, not results.
    pub clashing: Vec<u32>,
    /// For each of them, the axioms used on the way to the clash, as positions in the
    /// converted ontology. A lead too: a class is unsatisfiable only if a sound reasoner
    /// derives that from them.
    pub clash_axioms: BTreeMap<u32, Vec<u32>>,
    /// Certified facts that contradict the closure. Always empty unless there is a defect.
    pub contradictions: Vec<(u32, u32)>,
    pub attempts: Vec<Attempt>,
    pub cost: Cost,
}

/// Build and check models of `source`.
///
/// # Errors
///
/// When nothing is certified, and why.
pub fn run<A: ForIRI>(source: &SetOntology<A>, limits: &Limits) -> Result<Report, Nothing> {
    let checker = Checker::new(source).map_err(Nothing::Refused)?;
    let internal = convert_ontology(source).map_err(|e| Nothing::Conversion(e.to_string()))?;
    // Not the axioms the rules are lowered to: the checker tests the rules themselves.
    let internal = match &internal.rule_check {
        Some(check) => &*check.ontology,
        None => &internal,
    };
    run_on(checker, internal, &saturate(internal), limits)
}

/// The axioms that conversion dropped or approximated, by kind, less the rules that `checker`
/// has compiled into tests on the source. Only rules are excused, and only as many as the
/// checker tests: it refuses an ontology with a rule it cannot test, so its count covers
/// every rule of the source, whether conversion drops all, some or none of them. Anything
/// else that conversion dropped is unaccounted for.
fn unaccounted(checker: &Checker, internal: &InternalOntology) -> Vec<(String, u64)> {
    let kinds = || internal.dropped.by_kind().iter();
    let is_rule = |kind: &str| kind.starts_with(DROPPED_RULE);
    let rules: u64 = kinds().filter(|(k, _)| is_rule(k)).map(|(_, n)| n).sum();
    let tested = rules <= checker.rules() as u64;
    let left = kinds().filter(|(kind, _)| !(tested && is_rule(kind)));
    left.map(|(kind, &n)| (kind.clone(), n)).collect()
}

/// The size of a batch once all classes together are too many.
const LARGE_BATCH: usize = 1000;
/// A batch this small is not divided any more.
const SMALL_BATCH: usize = 10;
/// Stop after this many of those in a row that are still too large.
const MAX_HOPELESS: usize = 3;

/// At most this many passes that begin with an alternative between the first and the last.
const MAX_SHIFTS: usize = 4;
/// These passes are for at most this many classes that are not decided yet.
const MAX_LEFT: usize = 1000;

const FORWARD: Way = Way {
    reverse: false,
    shift: 0,
    bounds: true,
};
const REVERSED: Way = Way {
    reverse: true,
    ..FORWARD
};
/// The two orders without a look at at-most bounds. What looks better at one element can be
/// worse for another, so classes that are left get these as well.
const UNBOUNDED: [Way; 2] = [
    Way {
        bounds: false,
        ..REVERSED
    },
    Way {
        bounds: false,
        ..FORWARD
    },
];

/// What the batches of a run share.
struct Run<'a> {
    checker: &'a Checker,
    internal: &'a InternalOntology,
    rules: &'a Rules,
    limits: &'a Limits,
    certificate: Option<Certificate>,
    attempts: Vec<Attempt>,
    /// By converted class id, the axioms used on the way to the clash.
    clashing: BTreeMap<u32, Vec<u32>>,
    cost: Cost,
    /// Nothing more can be decided.
    over: bool,
    /// Batches in a row that were too large although no batch is smaller.
    hopeless: usize,
}

impl Run<'_> {
    /// Whether class `i`, `id` in the converted ontology, is certified with no superclass
    /// left but those of the closure.
    fn decided(&self, (i, id): (u32, u32)) -> bool {
        let supers = self.certificate.as_ref().and_then(|c| c.supers(i));
        supers.is_some_and(|s| s.len() == self.rules.rows[id as usize].len())
    }

    /// Build and check models with an element for each of `roots`, with the choices made in
    /// each of these ways. An error: no candidate was
    /// checked, for this reason.
    fn batch(&mut self, roots: &[(u32, u32)], ways: &[Way]) -> Result<(), GaveUp> {
        let limits = self.limits;
        let classes: Vec<u32> = roots.iter().map(|r| r.1).collect();
        let names = self.checker.individuals();
        let constructor = Constructor::new(
            self.internal,
            self.rules,
            &classes,
            names,
            limits,
            &mut self.cost,
        )?;
        let mut explained = constructor.explained().iter().cloned();
        for &c in constructor.clashing() {
            self.clashing
                .insert(c, explained.next().unwrap_or_default());
        }
        let mut cost = self.cost;
        let mut tried = false;
        for &way in ways {
            let done = !roots.is_empty() && roots.iter().all(|&root| self.decided(root));
            if self.over || done {
                break;
            }
            let mut first = true;
            let built = constructor.build(way, ways.len() > 1, &mut cost, |candidate| {
                tried = true;
                self.check(&candidate, roots, std::mem::take(&mut first))
            });
            match built {
                Err(reason) if !tried => return Err(reason),
                Err(reason) => self.attempts.push(Attempt::GaveUp(reason)),
                Ok(()) => {}
            }
        }
        self.cost = cost;
        Ok(())
    }

    /// Further passes for the `roots` that both orders leave undecided. Their number is fixed.
    /// One that certifies nothing new does not end them: the next begins with another
    /// alternative.
    fn further(&mut self, roots: &[(u32, u32)]) {
        // The first and the last alternative had their turn.
        let between = self.rules.widest.saturating_sub(2).min(MAX_SHIFTS);
        for shift in 1..=between {
            self.pass(roots, &[Way { shift, ..FORWARD }], MAX_LEFT);
        }
        if !self.rules.bounds.is_empty() {
            self.pass(roots, &UNBOUNDED, usize::MAX);
        }
    }

    /// Try these ways for the undecided ones of `roots`, unless there are more than `most`.
    fn pass(&mut self, roots: &[(u32, u32)], ways: &[Way], most: usize) {
        let left = |r: &(u32, u32)| !self.clashing.contains_key(&r.1) && !self.decided(*r);
        let left: Vec<(u32, u32)> = roots.iter().copied().filter(left).collect();
        if self.over || left.is_empty() || left.len() > most {
            return;
        }
        if let Err(reason) = self.batch(&left, ways) {
            self.attempts.push(Attempt::GaveUp(reason));
        }
    }

    /// Whether a structure for the individuals alone stays within the bounds.
    fn individuals_fit(&mut self) -> bool {
        if self.rules.individuals.is_empty() {
            return true;
        }
        let made = self.batch(&[], &[REVERSED]);
        if let Err(reason) = made {
            self.attempts.push(Attempt::GaveUp(reason));
        }
        made.is_ok() && !self.over
    }

    /// Check a candidate and keep what it certifies. The elements that failed at first, if
    /// another round of choices is worth it; after the `first` of an order it always is.
    fn check(
        &mut self,
        candidate: &checker::Candidate,
        roots: &[(u32, u32)],
        first: bool,
    ) -> Option<Vec<u32>> {
        let (work, rounds) = (self.limits.max_check_work, self.limits.max_check_rounds);
        match self.checker.certify(candidate, work, rounds) {
            Ok(new) => {
                self.attempts.push(Attempt::Checked);
                let failing = new.first_failing.clone();
                let before = self
                    .certificate
                    .as_ref()
                    .map(|c| (c.certified(), c.unrefuted()));
                let c = match &mut self.certificate {
                    Some(c) => {
                        c.merge(new);
                        c
                    }
                    none => none.insert(new),
                };
                let helped = before != Some((c.certified(), c.unrefuted()));
                let done = roots.iter().all(|&root| self.decided(root));
                (!done && (first || helped)).then_some(failing)
            }
            Err(reason) => {
                self.attempts.push(Attempt::Failed(reason));
                // These would stop the next candidate too.
                self.over = matches!(reason, CheckFailure::Deadline | CheckFailure::RuleBound);
                (!self.over).then(Vec::new)
            }
        }
    }
}

/// [`run`] for a source that is read, converted and saturated already. `internal` and
/// `closure` steer the construction; the certificate rests on `checker` alone.
///
/// # Errors
///
/// When nothing is certified, and why.
pub fn run_on(
    checker: Checker,
    internal: &InternalOntology,
    closure: &Subsumers,
    limits: &Limits,
) -> Result<Report, Nothing> {
    run_with(checker, internal, closure, limits, |_| {})
}

/// `change` is for tests: what a run is without some of what the rules know.
fn run_with(
    mut checker: Checker,
    internal: &InternalOntology,
    closure: &Subsumers,
    limits: &Limits,
    change: impl Fn(&mut Rules),
) -> Result<Report, Nothing> {
    checker.set_deadline(limits.deadline);
    let left = unaccounted(&checker, internal);
    if !left.is_empty() {
        return Err(Nothing::Dropped(left));
    }
    if closure.globally_inconsistent() || closure.top_is_unsat() {
        return Err(Nothing::Inconsistent);
    }
    let gave_up = |reason| Nothing::NoModel(vec![Attempt::GaveUp(reason)]);
    let roles = internal.vocabulary.roles().map(|(_, iri)| iri);
    let automata = checker.automata(roles);
    let mut rules =
        Rules::new(internal, closure, automata, checker.rules() > 0).map_err(gave_up)?;
    change(&mut rules);
    // The classes to build for, with their positions: those of the source that the closure
    // leaves satisfiable.
    let mut ids: Vec<Option<ClassId>> = Vec::new();
    let mut roots = Vec::new();
    let mut closure_unsatisfiable = Vec::new();
    for (i, iri) in (0u32..).zip(checker.classes()) {
        let id = internal.vocabulary.class_id(iri);
        ids.push(id);
        match id {
            Some(id) if closure.is_unsatisfiable(id) => closure_unsatisfiable.push(i),
            Some(id) => roots.push((i, id.index())),
            None => {}
        }
    }
    let mut run = Run {
        checker: &checker,
        internal,
        rules: &rules,
        limits,
        certificate: None,
        attempts: Vec::new(),
        clashing: BTreeMap::new(),
        cost: Cost::default(),
        over: false,
        hopeless: 0,
    };
    // Every batch gives models of the whole ontology, so what they certify can be united.
    if limits.batch == 0 {
        match run.batch(&roots, &[FORWARD, REVERSED]) {
            Ok(()) => {
                run.further(&roots);
                roots.clear();
            }
            Err(reason) => {
                run.attempts.push(Attempt::GaveUp(reason));
                // Every batch has all individuals. If these are too many, no batch is small
                // enough.
                let alone = reason.by_size() && run.individuals_fit();
                if !alone {
                    roots.clear();
                }
            }
        }
    }
    // In batches, the second order of choices is for the classes that the first certifies
    // nothing about. To decide more pairs of the others takes longer than it saves.
    let size = if limits.batch == 0 {
        LARGE_BATCH
    } else {
        limits.batch
    };
    let unbounded = UNBOUNDED.iter().filter(|_| !rules.bounds.is_empty());
    for way in [REVERSED, FORWARD].iter().chain(unbounded) {
        let mut batches: Vec<Vec<(u32, u32)>> =
            roots.chunks(size).rev().map(<[_]>::to_vec).collect();
        while let Some(mut batch) = batches.pop() {
            batch.retain(|&root| !run.decided(root));
            if batch.is_empty() || run.over {
                continue;
            }
            if let Err(reason) = run.batch(&batch, std::slice::from_ref(way)) {
                run.attempts.push(Attempt::GaveUp(reason));
                if !reason.by_size() {
                    run.over = true;
                } else if batch.len() > SMALL_BATCH {
                    let half = batch.len().div_ceil(2);
                    batches.extend(batch.chunks(half).rev().map(<[_]>::to_vec));
                } else {
                    run.hopeless += 1;
                    run.over = run.hopeless == MAX_HOPELESS;
                }
            } else {
                run.hopeless = 0;
            }
        }
        let certificate = run.certificate.as_ref();
        roots.retain(|&(i, id)| {
            let certified = certificate.is_some_and(|c| c.supers(i).is_some());
            !certified && !run.clashing.contains_key(&id)
        });
    }
    let Run {
        certificate,
        attempts,
        clashing,
        cost,
        ..
    } = run;
    let certificate = match certificate {
        Some(certificate) => certificate,
        // The clashes may still be proved.
        None if clashing.values().any(|axioms| !axioms.is_empty()) => Certificate::default(),
        None => return Err(Nothing::NoModel(attempts)),
    };
    let known = u32::try_from(internal.vocabulary.num_classes()).unwrap_or(u32::MAX);
    let position = |c: u32| checker.class(internal.vocabulary.class_iri(ClassId::new(c)));
    let mut open = BTreeMap::new();
    let mut contradictions = Vec::new();
    for (i, id) in (0u32..).zip(&ids) {
        let Some(supers) = certificate.supers(i) else {
            continue;
        };
        let mut row: Vec<u32> = match id {
            Some(id) if closure.is_unsatisfiable(*id) => {
                contradictions.push((i, i));
                continue;
            }
            Some(id) => {
                let row = closure.subsumers_of(*id);
                row.iter()
                    // The saturator also returns names of its own, past the vocabulary.
                    .filter(|d| d.index() < known)
                    .filter_map(|d| position(d.index()))
                    .collect()
            }
            None => Vec::new(),
        };
        row.push(i);
        row.sort_unstable();
        let refuted = row.iter().filter(|d| supers.binary_search(d).is_err());
        contradictions.extend(refuted.map(|&d| (i, d)));
        let rest = supers.iter().copied();
        open.insert(i, rest.filter(|d| row.binary_search(d).is_err()).collect());
    }
    let clashing = clashing.into_iter();
    let mut clash_axioms: BTreeMap<u32, Vec<u32>> = clashing
        .filter_map(|(c, axioms)| Some((position(c)?, axioms)))
        .collect();
    clash_axioms.retain(|&c, _| certificate.supers(c).is_none());
    Ok(Report {
        classes: checker.classes().to_vec(),
        certificate,
        open,
        closure_unsatisfiable,
        clashing: clash_axioms.keys().copied().collect(),
        clash_axioms,
        contradictions,
        attempts,
        cost,
    })
}
