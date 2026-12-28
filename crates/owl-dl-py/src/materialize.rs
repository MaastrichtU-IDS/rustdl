//! Inference-materialization helpers — derive lists of inferred
//! axioms from classify/realize results. Reuses the existing
//! reasoner; no engine changes.

use pyo3::prelude::*;

use crate::classify::PyClassification;
use crate::errors::reason_error_to_py;
use crate::load;

/// Returns every (sub, sup) class IRI pair `(sub, sup)` such that
/// `sub ⊑ sup` is entailed. Excludes:
/// - Reflexive pairs (`sub == sup`)
/// - Pairs involving `owl:Thing` or `owl:Nothing`
/// - Pairs from unsatisfiable classes (which trivially subsume all)
///
/// Also returns the `Classification` the pairs were read off. The Python
/// wrapper (`__init__.py`) warns on its completeness signals as `classify` does
/// (#391) and returns just the pairs.
#[pyfunction]
pub(crate) fn materialize_inferred_subclass_axioms(
    path: &str,
) -> PyResult<(Vec<(String, String)>, PyClassification)> {
    let ontology = load::load_path_noted(path)?;
    let classification = owl_dl_reasoner::classify(&ontology).map_err(reason_error_to_py)?;
    let classes = classification.classes();
    let unsat: std::collections::HashSet<&str> =
        classification.unsatisfiable_classes().into_iter().collect();
    let mut out = Vec::new();
    for sub in classes {
        if unsat.contains(sub.as_str()) {
            continue;
        }
        if sub == "http://www.w3.org/2002/07/owl#Thing"
            || sub == "http://www.w3.org/2002/07/owl#Nothing"
        {
            continue;
        }
        for sup in classes {
            if sub == sup {
                continue;
            }
            if sup == "http://www.w3.org/2002/07/owl#Thing"
                || sup == "http://www.w3.org/2002/07/owl#Nothing"
            {
                continue;
            }
            if classification.is_subclass(sub, sup) {
                out.push((sub.clone(), sup.clone()));
            }
        }
    }
    Ok((out, PyClassification::new(classification)))
}

/// Returns a `(class IRI, individual IRI)` pair for each MOST-SPECIFIC entailed
/// type of each named individual, as `realize` reports them: an entailed type
/// with an entailed strict subtype in the list is left out.
///
/// Also returns `realize`'s `incomplete` (a probe was cut, so a type may be
/// missing) and `direct_types_unverified` (#388: a listed type may be a
/// superclass of another) and `witness_prune_may_drop` (#387: the pseudo-model
/// prune may have dropped a type); the Python wrapper warns on them (#391).
/// Then #429's `relies_on_trusted_consistency`; then #493's `no_verdict`
/// (`Realization::no_verdict`, a likely-bug `NoVerdict`, #449); the last value is
/// #510's `depth_capped` (`Realization::depth_capped`), then #613's
/// `complex_disjoint_unverified` (`Realization::complex_disjoint_unverified`).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_inferred_class_assertions(
    path: &str,
) -> PyResult<(
    Vec<(String, String)>,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    usize,
)> {
    let ontology = load::load_path_noted(path)?;
    let realization = owl_dl_reasoner::realize(&ontology).map_err(reason_error_to_py)?;
    let mut out = Vec::new();
    for ind in realization.individuals() {
        for c in realization.most_specific_types(ind) {
            out.push((c.clone(), ind.clone()));
        }
    }
    Ok((
        out,
        realization.incomplete(),
        realization.direct_types_unverified(),
        realization.witness_prune_may_drop(),
        realization.relies_on_trusted_consistency(),
        realization.no_verdict(),
        realization.depth_capped(),
        realization.complex_disjoint_unverified(),
    ))
}

/// Returns every inferred object property assertion `(subject, property, object)`
/// entailed over named individuals (asserted + derived via property hierarchy /
/// inverse / symmetric / role chains / transitivity). Sound under-approximation
/// (no anonymous-witness, disjunctive-derived or rule-derived edges). Raises if the
/// ontology is inconsistent. The second element is `["object-rules"]` when SWRL rules were
/// applied, else empty.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_inferred_property_assertions(
    path: &str,
) -> PyResult<(Vec<(String, String, String)>, Vec<String>, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let (rows, s) = owl_dl_reasoner::materialize_object_property_assertions_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    let gaps = if s.rule_values_may_be_missing {
        vec!["object-rules".to_owned()]
    } else {
        Vec::new()
    };
    Ok((
        rows,
        gaps,
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Returns every inferred data property assertion as a 5-tuple
/// `(subject, property, lexical, datatype, lang)` entailed over named individuals
/// (asserted + derived via sub-data-property hierarchy / equivalent-data-properties).
/// `lang` is "" except for language-tagged literals. Sound under-approximation
/// (no `SameIndividual` / class-axiom-derived assertions). Raises if inconsistent.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_inferred_data_property_assertions(
    path: &str,
) -> PyResult<(
    Vec<(String, String, String, String, String)>,
    Vec<String>,
    bool,
    bool,
    u64,
)> {
    let ontology = load::load_path_noted(path)?;
    let (rows, s) = owl_dl_reasoner::materialize_data_property_assertions_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    Ok((
        rows,
        crate::queries::gaps(&ontology)?.data_values().to_vec(),
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Returns every inferred object property subsumption `(sub, sup)` over named object
/// properties (told + equivalent + inverse closure). Raises if inconsistent.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_inferred_subobjectproperty_axioms(
    path: &str,
) -> PyResult<(Vec<(String, String)>, Vec<String>, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let (rows, s) = owl_dl_reasoner::materialize_subobjectproperty_axioms_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    Ok((
        rows,
        crate::queries::gaps(&ontology)?.object_hierarchy().to_vec(),
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Returns every inferred data property subsumption `(sub, sup)` over named data
/// properties (told + equivalent closure). Raises if inconsistent.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_inferred_subdataproperty_axioms(
    path: &str,
) -> PyResult<(Vec<(String, String)>, Vec<String>, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let (rows, s) = owl_dl_reasoner::materialize_subdataproperty_axioms_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    Ok((
        rows,
        crate::queries::gaps(&ontology)?.data_hierarchy().to_vec(),
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Returns the entailed existential successors of named individuals as 4-tuples
/// `(subject, property, witness_blank_id, filler_class)` — one per entailed
/// `a : exists R.C`. NOTE: a blank-node REPRESENTATION of entailed existential
/// restrictions, NOT entailed ground triples (the specific witness is model-relative).
/// Raises if the ontology is inconsistent.
///
/// Also returns `incomplete` (a probe was cut) and `witness_prune_may_drop` (the
/// pseudo-model prune may have dropped a type, #387) from the `realize` run
/// underneath, either of which means rows may be missing; the Python wrapper
/// warns on them (#391). Then #493's `no_verdict` (a likely-bug `NoVerdict` in that
/// `realize` run, #449); the last value is #510's `depth_capped`.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn materialize_existential_successors(
    path: &str,
) -> PyResult<(
    Vec<(String, String, String, String)>,
    bool,
    bool,
    bool,
    bool,
    bool,
)> {
    let ontology = load::load_path_noted(path)?;
    owl_dl_reasoner::materialize_existential_successors_reporting(&ontology)
        .map(|(rows, flags)| {
            (
                rows,
                flags.incomplete,
                flags.witness_prune_may_drop,
                flags.relies_on_trusted_consistency,
                flags.no_verdict,
                flags.depth_capped,
            )
        })
        .map_err(reason_error_to_py)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(materialize_inferred_subclass_axioms, m)?)?;
    m.add_function(wrap_pyfunction!(materialize_inferred_class_assertions, m)?)?;
    m.add_function(wrap_pyfunction!(
        materialize_inferred_property_assertions,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(
        materialize_inferred_data_property_assertions,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(
        materialize_inferred_subobjectproperty_axioms,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(
        materialize_inferred_subdataproperty_axioms,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(materialize_existential_successors, m)?)?;
    Ok(())
}
