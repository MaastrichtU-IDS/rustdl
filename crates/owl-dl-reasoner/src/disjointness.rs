//! Inferred disjointness queries (issue #47). Sound: a disjoint pair is
//! reported only when `C ⊓ D` is proven unsatisfiable (or told disjoint).
use crate::{ConsistencySignals, PreparedOntology, ReasonError};
use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::convert_ontology;
use std::time::{Duration, Instant};

/// Entailed disjoint named-class pairs, plus a completeness flag.
#[derive(Debug, Clone)]
pub struct Disjointness {
    pairs: Vec<(String, String)>,
    incomplete: bool,
    no_verdict: bool,
}

impl Disjointness {
    /// `(c, d)` pairs with `c < d`, sorted and deduplicated, over named
    /// satisfiable classes (excludes owl:Thing/owl:Nothing, unsatisfiable
    /// classes, and self-pairs).
    #[must_use]
    pub fn pairs(&self) -> &[(String, String)] {
        &self.pairs
    }

    /// `true` iff a probe timed out, or classification was not
    /// complete-by-construction — i.e. the reported set may be missing
    /// entailed pairs.
    #[must_use]
    pub fn incomplete(&self) -> bool {
        self.incomplete
    }

    /// #462: a probe ended in `NoVerdict` on an internal limit (likely a reasoner bug,
    /// #449): a deadline-free probe, or (#475) one whose saturation stalled; a `C ⊓ D`
    /// probe, or a probe of the classification pass (its `no_verdict_pairs`).
    /// [`Self::incomplete`] is set too. Any other `NoVerdict` on a probe with a pair
    /// deadline is the routine depth-cap cut and only sets `incomplete`.
    #[must_use]
    pub fn no_verdict(&self) -> bool {
        self.no_verdict
    }
}

const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

/// Entailed disjoint named-class pairs. `pair_deadline` bounds each `C ⊓ D`
/// probe, AND each per-class/per-pair probe the up-front classification pass
/// runs to find the unsatisfiable-class set; `None` = unbounded.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent;
/// [`ReasonError::Conversion`] if the input can't be lowered to the
/// internal IR.
pub fn disjoint_classes<A: ForIRI>(
    onto: &SetOntology<A>,
    pair_deadline: Option<Duration>,
) -> Result<Disjointness, ReasonError> {
    let internal = convert_ontology(onto)?;
    if crate::query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }
    // Candidate named classes = declared classes minus unsat/Thing/Nothing.
    // Use classify to get the unsat set + the reportable class list. Threads
    // the same `pair_deadline` the caller gave us into the per-class/per-pair
    // probes classification itself runs (`classify_internal` == `_with_timeout`
    // with `None`, so this is a no-op when the caller passes `None`) — without
    // this, classification's own probes ignored `pair_deadline` entirely and
    // could dominate the wall time this function is trying to bound.
    let classification = crate::classify::classify_internal_with_timeout(&internal, pair_deadline)?;
    // Classify's own pre-check (incl. the individual-seeded wedge) can prove an
    // inconsistency the cheap guard above misses; it then marks every class unsat
    // and the loop below would answer "no disjoint pairs". Mirrors realize (#310);
    // part of the #313 query guard, so `RUSTDL_QUERY_INCONSISTENCY_GUARD=0` reverts it.
    if crate::query_inconsistency_guard_enabled()
        && crate::sat_inconsistency_all_surfaces_enabled()
        && classification.stats().inconsistent
    {
        return Err(ReasonError::Inconsistent);
    }
    let unsat: std::collections::HashSet<&str> =
        classification.unsatisfiable_classes().into_iter().collect();
    let mut incomplete = !classification.completeness_guaranteed();
    let mut no_verdict = classification.stats().no_verdict_pairs > 0;
    // `from_internal` clones `internal.vocabulary` before consuming `internal`,
    // so `prepared.vocabulary` resolves the same IRI ↔ id mapping.
    let prepared = PreparedOntology::from_internal(internal)?;
    let mut names: Vec<(String, owl_dl_core::ir::ClassId)> = Vec::new();
    for c in classification.classes() {
        if c == THING || c == NOTHING || unsat.contains(c.as_str()) {
            continue;
        }
        if let Some(id) = prepared.vocabulary.class_id(c) {
            names.push((c.clone(), id));
        }
    }
    let mut pairs: Vec<(String, String)> = Vec::new();
    for i in 0..names.len() {
        for j in (i + 1)..names.len() {
            let (ci, cj) = (names[i].1, names[j].1);
            // Told-disjoint (asserted `DisjointClasses`/`Not`-subclass/
            // `DisjointUnion`) is sound on its own — the pair is entailed
            // disjoint without running the tableau probe at all. Task 1.1:
            // this is what turns the O(n^2) full-probe loop into "probe only
            // the pairs that aren't already known".
            if prepared.told.are_told_disjoint(ci, cj) {
                let (a, b) = (&names[i].0, &names[j].0);
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                pairs.push((lo.clone(), hi.clone()));
                continue;
            }
            let deadline = pair_deadline.map(|d| Instant::now() + d);
            let probe = match prepared.pair_disjoint_with_deadline(ci, cj, deadline) {
                // #462: no verdict, so not reported disjoint. Only a deadline-free
                // probe's `NoVerdict`, or (#475) a stalled one, is an internal limit.
                Err(ReasonError::NoVerdict) => {
                    no_verdict |= crate::no_verdict_is_a_bug(deadline);
                    None
                }
                r => r?,
            };
            match probe {
                Some(true) => {
                    let (a, b) = (&names[i].0, &names[j].0);
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    pairs.push((lo.clone(), hi.clone()));
                }
                Some(false) => {}
                None => incomplete = true,
            }
        }
    }
    pairs.sort();
    pairs.dedup();
    Ok(Disjointness {
        pairs,
        incomplete: incomplete || no_verdict,
        no_verdict,
    })
}

fn pairwise_sorted(names: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for i in 0..names.len() {
        for j in (i + 1)..names.len() {
            let (a, b) = (&names[i], &names[j]);
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            out.push((lo.clone(), hi.clone()));
        }
    }
    out
}

/// Told-disjoint object property pairs (`a < b`), read directly from the
/// horned-owl ontology's `DisjointObjectProperties` axioms. Structural only
/// (no entailment probe): only named `ObjectProperty` members are kept,
/// `InverseObjectProperty` members are skipped.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent;
/// [`ReasonError::Conversion`] if the input can't be lowered to the internal
/// IR.
pub fn disjoint_object_properties<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<Vec<(String, String)>, ReasonError> {
    disjoint_object_properties_reporting(onto).map(|(pairs, _)| pairs)
}

/// [`disjoint_object_properties`] plus the signals of the consistency decision it
/// rests on (#739): the cheap guard, then the same bounded decision as
/// `property-hierarchy` ([`crate::property_consistency_enabled`]), under the per-query
/// scope, on an empty answer too. An inconsistent KB is an error. With
/// `RUSTDL_PROPERTY_CONSISTENCY=0`, 0.6's route: the guard and #369's light lazy check
/// on a non-empty answer. For both kinds, [`disjoint_properties_reporting`] pays the
/// decision once.
///
/// # Errors
/// As [`disjoint_object_properties`].
pub fn disjoint_object_properties_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<(Vec<(String, String)>, ConsistencySignals), ReasonError> {
    checked(onto, "disjoint_object_properties", |o| {
        (object_property_pairs(o), Vec::new())
    })
    .map(|(pairs, _, signals)| (pairs, signals))
}

/// #739: [`disjoint_object_properties_reporting`] and
/// [`disjoint_data_properties_reporting`] on one conversion and one consistency
/// decision (the CLI's `disjoint`): `(object pairs, data pairs, signals)`.
///
/// # Errors
/// As [`disjoint_object_properties`].
#[allow(clippy::type_complexity)]
pub fn disjoint_properties_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<
    (
        Vec<(String, String)>,
        Vec<(String, String)>,
        ConsistencySignals,
    ),
    ReasonError,
> {
    checked(onto, "disjoint_properties", |o| {
        (object_property_pairs(o), data_property_pairs(o))
    })
}

/// The told and (#424) structural disjoint object property pairs, unchecked.
fn object_property_pairs<A: ForIRI>(onto: &SetOntology<A>) -> Vec<(String, String)> {
    use horned_owl::model::Component as C;
    use horned_owl::model::ObjectPropertyExpression as OPE;

    if crate::property_disjoint_down_enabled() {
        let asymmetric = crate::property_asymmetric_disjoint_enabled();
        let sets: Vec<Vec<crate::property_closure::Signed>> =
            owl_dl_core::set_operands::components(onto)
                .filter_map(|ac| match &ac.component {
                    C::DisjointObjectProperties(ax) => {
                        Some(ax.0.iter().map(crate::property_closure::signed).collect())
                    }
                    // `Asymmetric(p)` is `Disjoint(p, p⁻)` (F3).
                    C::AsymmetricObjectProperty(ax) if asymmetric => {
                        let p = crate::property_closure::signed(&ax.0).0;
                        Some(vec![(p.clone(), false), (p, true)])
                    }
                    _ => None,
                })
                .collect();
        let edges = crate::property_closure::object_edges(onto);
        return crate::property_closure::disjoint_down(
            &edges,
            &sets,
            &[
                crate::property_closure::OBJ_TOP,
                crate::property_closure::OBJ_BOT,
            ],
        );
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for ac in owl_dl_core::set_operands::components(onto) {
        if let C::DisjointObjectProperties(ax) = &ac.component {
            let names: Vec<String> =
                ax.0.iter()
                    .filter_map(|ope| match ope {
                        OPE::ObjectProperty(op) => Some(op.0.as_ref().to_string()),
                        OPE::InverseObjectProperty(_) => None,
                    })
                    .collect();
            out.extend(pairwise_sorted(&names));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Told-disjoint data property pairs (`a < b`), read directly from the
/// horned-owl ontology's `DisjointDataProperties` axioms. Structural only
/// (no entailment probe).
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent;
/// [`ReasonError::Conversion`] if the input can't be lowered to the internal
/// IR.
pub fn disjoint_data_properties<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<Vec<(String, String)>, ReasonError> {
    disjoint_data_properties_reporting(onto).map(|(pairs, _)| pairs)
}

/// [`disjoint_data_properties`] plus the signals of the consistency decision it rests
/// on, as [`disjoint_object_properties_reporting`] (#739).
///
/// # Errors
/// As [`disjoint_data_properties`].
pub fn disjoint_data_properties_reporting<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<(Vec<(String, String)>, ConsistencySignals), ReasonError> {
    checked(onto, "disjoint_data_properties", |o| {
        (Vec::new(), data_property_pairs(o))
    })
    .map(|(_, pairs, signals)| (pairs, signals))
}

/// The told and (#424) structural disjoint data property pairs, unchecked.
fn data_property_pairs<A: ForIRI>(onto: &SetOntology<A>) -> Vec<(String, String)> {
    use horned_owl::model::Component as C;

    if crate::property_disjoint_down_enabled() {
        let sets: Vec<Vec<(String, bool)>> = owl_dl_core::set_operands::components(onto)
            .filter_map(|ac| match &ac.component {
                C::DisjointDataProperties(ax) => Some(
                    ax.0.iter()
                        .map(|dp| (dp.0.as_ref().to_string(), false))
                        .collect(),
                ),
                _ => None,
            })
            .collect();
        let edges = crate::property_closure::data_edges(onto)
            .into_iter()
            .map(|(a, b)| ((a, false), (b, false)))
            .collect();
        return crate::property_closure::disjoint_down(
            &edges,
            &sets,
            &[
                crate::property_closure::DATA_TOP,
                crate::property_closure::DATA_BOT,
            ],
        );
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for ac in owl_dl_core::set_operands::components(onto) {
        if let C::DisjointDataProperties(ax) = &ac.component {
            let names: Vec<String> = ax.0.iter().map(|dp| dp.0.as_ref().to_string()).collect();
            out.extend(pairwise_sorted(&names));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// #739: the property disjointness answers are told or structural, so on an
/// inconsistent KB they are vacuous: the guard and the consistency decision run first
/// (on the light route, 0.6's guard and #369's light check on a non-empty answer).
#[allow(clippy::type_complexity)]
fn checked<A: ForIRI>(
    onto: &SetOntology<A>,
    surface: &str,
    pairs: impl FnOnce(&SetOntology<A>) -> (Vec<(String, String)>, Vec<(String, String)>),
) -> Result<
    (
        Vec<(String, String)>,
        Vec<(String, String)>,
        ConsistencySignals,
    ),
    ReasonError,
> {
    let _pq = crate::property_classify::surface_scope();
    let internal = convert_ontology(onto)?;
    let decided = crate::property_classify::surface_decision(onto, &internal, surface)?;
    if decided.is_none() && crate::query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }
    let (object, data) = pairs(onto);
    let signals = crate::property_classify::surface_signals(
        decided.as_ref().map(|d| d.signals),
        &internal,
        surface,
        object.is_empty() && data.is_empty(),
    )?;
    Ok((object, data, signals))
}
