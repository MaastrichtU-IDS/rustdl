//! One finite model for all classes of an ontology (`rustdl shared-model`, and `classify` with
//! `RUSTDL_SHARED_MODEL=1`).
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
use construct::Constructor;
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
    Nominal,
    SameIndividual,
    /// An individual's element clashes without any choice.
    IndividualClash,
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
            Self::Nominal => "nominals",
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
    /// What is proved about each class (see [`checker`]).
    pub certificate: Certificate,
    /// Per certified class, the possible superclasses that the closure does not have: the
    /// pairs left to decide. Empty: the closure's row is proved complete.
    pub open: BTreeMap<u32, Vec<u32>>,
    /// Classes that the closure proves unsatisfiable.
    pub closure_unsatisfiable: Vec<u32>,
    /// Uncertified classes whose element clashed before any choice. Leads, not results.
    pub clashing: Vec<u32>,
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

/// [`run`] for a source that is read, converted and saturated already. `internal` and
/// `closure` steer the construction; the certificate rests on `checker` alone.
///
/// # Errors
///
/// When nothing is certified, and why.
pub fn run_on(
    mut checker: Checker,
    internal: &InternalOntology,
    closure: &Subsumers,
    limits: &Limits,
) -> Result<Report, Nothing> {
    checker.set_deadline(limits.deadline);
    let left = unaccounted(&checker, internal);
    if !left.is_empty() {
        return Err(Nothing::Dropped(left));
    }
    if closure.globally_inconsistent() || closure.top_is_unsat() {
        return Err(Nothing::Inconsistent);
    }
    let mut cost = Cost::default();
    let gave_up = |reason| Nothing::NoModel(vec![Attempt::GaveUp(reason)]);
    let roles = internal.vocabulary.roles().map(|(_, iri)| iri);
    let automata = checker.automata(roles);
    let rules = Rules::new(internal, closure, automata, checker.rules() > 0).map_err(gave_up)?;
    // The classes to build for: those of the source that the closure leaves satisfiable.
    let mut ids: Vec<Option<ClassId>> = Vec::new();
    let mut roots = Vec::new();
    // The fewest superclasses that can remain: those of the closure.
    let mut fewest = 0;
    let mut closure_unsatisfiable = Vec::new();
    for (i, iri) in (0u32..).zip(checker.classes()) {
        let id = internal.vocabulary.class_id(iri);
        ids.push(id);
        match id {
            Some(id) if closure.is_unsatisfiable(id) => closure_unsatisfiable.push(i),
            Some(id) => {
                roots.push(id.index());
                fewest += rules.rows[id.index() as usize].len();
            }
            None => {}
        }
    }
    let names = checker.individuals();
    let constructor =
        Constructor::new(internal, &rules, &roots, names, limits, &mut cost).map_err(gave_up)?;
    let mut certificate: Option<Certificate> = None;
    let mut attempts = Vec::new();
    // Nothing is left to decide, or nothing more can be decided.
    let mut over = false;
    for reverse in [false, true] {
        if over {
            break;
        }
        let mut first = true;
        let built = constructor.build(reverse, &mut cost, |candidate| {
            let (work, rounds) = (limits.max_check_work, limits.max_check_rounds);
            match checker.certify(&candidate, work, rounds) {
                Ok(new) => {
                    attempts.push(Attempt::Checked);
                    let failing = new.first_failing.clone();
                    // `None`: this is the first certificate.
                    let mut before = None;
                    let c = match &mut certificate {
                        Some(c) => {
                            before = Some((c.certified(), c.unrefuted()));
                            c.merge(new);
                            c
                        }
                        none => none.insert(new),
                    };
                    let now = (c.certified(), c.unrefuted());
                    over = now == (roots.len(), fewest);
                    if over {
                        return None;
                    }
                    // Another round only while they help; the first of an order always counts.
                    let first = before.is_none() || std::mem::take(&mut first);
                    (first || before != Some(now)).then_some(failing)
                }
                Err(reason) => {
                    attempts.push(Attempt::Failed(reason));
                    // These would stop the next candidate too.
                    over = matches!(reason, CheckFailure::Deadline | CheckFailure::RuleBound);
                    (!over).then(Vec::new)
                }
            }
        });
        if let Err(reason) = built {
            attempts.push(Attempt::GaveUp(reason));
        }
    }
    let Some(certificate) = certificate else {
        return Err(Nothing::NoModel(attempts));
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
    let clashing = constructor.clashing().iter();
    let mut clashing: Vec<u32> = clashing.filter_map(|&c| position(c)).collect();
    clashing.retain(|&c| certificate.supers(c).is_none());
    clashing.sort_unstable();
    Ok(Report {
        classes: checker.classes().to_vec(),
        certificate,
        open,
        closure_unsatisfiable,
        clashing,
        contradictions,
        attempts,
        cost,
    })
}
