//! Top-level query bindings: consistency, satisfiability, subsumption,
//! instance checks, realization.
//!
//! #722 stage 3b: every tuple below ends with `string_check_incomplete`, the number of
//! string-language checks the `RUSTDL_STRING_CHECK_WORK` budget cut (a clash may be
//! missing, never a false one); the Python wrappers warn on it.

use std::collections::HashMap;

use pyo3::prelude::*;

use crate::errors::reason_error_to_py;
use crate::load;

/// `(consistent, incomplete, relies_on_trusted_consistency, wedge_clauses_refused,
/// wedge_clauses_deferred, complex_disjoint_unverified)` for the ontology at `path`. `incomplete` is set when
/// "consistent" is a give-up rather than a verdict (the `QueryStats` contract, #363
/// A2); the third flag when it rests only on the consistency wedge's unverified
/// `Sat` (#392); the two counts (#558) say how much weaker than the input that
/// wedge's KB is. The Python wrapper (`__init__.py`) warns on each and returns the
/// bool.
#[pyfunction]
pub(crate) fn is_consistent(path: &str) -> PyResult<(bool, bool, bool, usize, usize, usize, u64)> {
    let ontology = load::load_path(path)?;
    // #674: a state-cap fallback is retried with minimised automata for this query only,
    // as the CLI's per-query commands do; `classify` and `realize` keep main's fallback.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let (verdict, stats) =
        owl_dl_reasoner::is_consistent_with_stats(&ontology).map_err(reason_error_to_py)?;
    // #597: the query's own conversion stamped these; the kinds need a second
    // conversion (no second parse) only when something was dropped.
    if stats.dropped_axioms > 0 {
        load::note_conversion(&ontology);
    } else {
        load::set_notes((
            std::collections::BTreeMap::new(),
            stats.universal_role_ordinary,
            stats.universal_role_ordinary,
            stats.data_case_split_risk,
            stats.nonsimple_out_of_profile,
        ));
    }
    Ok((
        verdict,
        verdict && stats.incomplete,
        stats.relies_on_trusted_consistency,
        stats.wedge_clauses_refused,
        stats.wedge_clauses_deferred,
        stats.complex_disjoint_unverified,
        stats.string_check_incomplete,
    ))
}

/// `(satisfiable, incomplete, relies_on_trusted_consistency,
/// consistency_undetermined)`: `incomplete` means the tableau probe gave up (node
/// cap) and "satisfiable" is the sound direction of no verdict; the third flag is
/// #401's `QueryStats::relies_on_trusted_consistency`, the fourth #428's
/// `QueryStats::consistency_undetermined`.
#[pyfunction]
pub(crate) fn is_class_satisfiable(
    path: &str,
    class_iri: &str,
) -> PyResult<(bool, bool, bool, bool, bool, u64)> {
    let ontology = load::load_path(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: a state-cap fallback is retried with minimised automata for this query only,
    // as the CLI's per-query commands do; `classify` and `realize` keep main's fallback.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let (sat, stats) = owl_dl_reasoner::is_class_satisfiable_with_stats(&ontology, class_iri)
        .map_err(reason_error_to_py)?;
    // #597: the query's own conversion stamped these; the kinds need a second
    // conversion (no second parse) only when something was dropped.
    if stats.dropped_axioms > 0 {
        load::note_conversion(&ontology);
    } else {
        load::set_notes((
            std::collections::BTreeMap::new(),
            stats.universal_role_ordinary,
            stats.universal_role_ordinary,
            stats.data_case_split_risk,
            stats.nonsimple_out_of_profile,
        ));
    }
    Ok((
        sat,
        stats.incomplete,
        stats.relies_on_trusted_consistency,
        stats.consistency_undetermined,
        // #493: a likely-bug NoVerdict (#449); the wrapper warns with that text.
        stats.no_verdict,
        stats.string_check_incomplete,
    ))
}

/// `(subsumed, incomplete, relies_on_trusted_consistency,
/// consistency_undetermined)`: `incomplete` means the probe gave up and "not
/// subsumed" is the sound direction of no verdict; the third flag is #401's
/// `QueryStats::relies_on_trusted_consistency`, the fourth #428's
/// `QueryStats::consistency_undetermined`.
#[pyfunction]
pub(crate) fn is_subclass_of(
    path: &str,
    sub: &str,
    sup: &str,
) -> PyResult<(bool, bool, bool, bool, bool, u64)> {
    let ontology = load::load_path(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: a state-cap fallback is retried with minimised automata for this query only,
    // as the CLI's per-query commands do; `classify` and `realize` keep main's fallback.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let (subsumed, stats) = owl_dl_reasoner::is_subclass_of_with_stats(&ontology, sub, sup)
        .map_err(reason_error_to_py)?;
    // #597: the query's own conversion stamped these; the kinds need a second
    // conversion (no second parse) only when something was dropped.
    if stats.dropped_axioms > 0 {
        load::note_conversion(&ontology);
    } else {
        load::set_notes((
            std::collections::BTreeMap::new(),
            stats.universal_role_ordinary,
            stats.universal_role_ordinary,
            stats.data_case_split_risk,
            stats.nonsimple_out_of_profile,
        ));
    }
    Ok((
        subsumed,
        stats.incomplete,
        stats.relies_on_trusted_consistency,
        stats.consistency_undetermined,
        // #493: a likely-bug NoVerdict (#449); the wrapper warns with that text.
        stats.no_verdict,
        stats.string_check_incomplete,
    ))
}

/// `(is_instance, incomplete, consistency_undetermined, no_verdict, depth_capped,
/// depth_cap_hit, retry_cut)`: `incomplete` means the probe was cut (deadline, node cap
/// or depth limit) and "no" is the sound direction; `consistency_undetermined` (#369)
/// means a "yes" may be the vacuous answer of an inconsistent KB; `depth_capped` (#510)
/// means the cut was the decision-depth limit, which a larger budget does not recover;
/// `depth_cap_hit` (#510 C) means a budget cut the probe after it had hit that limit
/// (`InstanceFlags`); `retry_cut` (#510, 2b) means the deep retry after a depth cut (or a
/// hit, #510 C) was
/// cut by its own budget or the node cap (`InstanceDepthFallback::Cut`).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn is_instance_of(
    path: &str,
    class_iri: &str,
    individual_iri: &str,
) -> PyResult<(bool, bool, bool, bool, bool, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: the state-cap retry, as on the CLI's `instance` / `instances`.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let (holds, flags) =
        owl_dl_reasoner::is_instance_of_reporting(&ontology, class_iri, individual_iri)
            .map_err(reason_error_to_py)?;
    // #493: a likely-bug `NoVerdict` raises, as a deadline-free one always did.
    if flags.no_verdict && !holds {
        return Err(reason_error_to_py(owl_dl_reasoner::ReasonError::NoVerdict));
    }
    // #493: on a "yes", the lazy check's own stall; the wrapper warns.
    Ok((
        holds,
        flags.incomplete,
        flags.consistency_undetermined,
        flags.no_verdict,
        flags.depth_capped,
        flags.depth_cap_hit,
        flags.depth_fallback == owl_dl_reasoner::InstanceDepthFallback::Cut,
        flags.string_check_incomplete,
    ))
}

/// `(individuals, incomplete, consistency_undetermined, no_verdict, depth_capped)`:
/// named individuals entailed to be instances of `class_iri`; `incomplete` means at
/// least one probe was cut; `consistency_undetermined` as in `is_instance_of` (#369);
/// `no_verdict` (#493) means a cut was a likely-bug `NoVerdict` (#449); `depth_capped`
/// (#510) means a cut was the decision-depth limit.
#[pyfunction]
pub(crate) fn instances_of(
    path: &str,
    class_iri: &str,
) -> PyResult<(Vec<String>, bool, bool, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: the state-cap retry, as on the CLI's `instance` / `instances`.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let (members, flags) = owl_dl_reasoner::instances_of_reporting(&ontology, class_iri)
        .map_err(reason_error_to_py)?;
    Ok((
        members,
        flags.incomplete,
        flags.consistency_undetermined,
        flags.no_verdict,
        flags.depth_capped,
        flags.string_check_incomplete,
    ))
}

/// `(types, incomplete, direct_types_unverified, witness_prune_may_drop)`: each
/// named individual mapped to its most-specific entailed types; `incomplete`
/// means at least one instance probe was cut (`Realization::incomplete`);
/// `direct_types_unverified` means a most-specific set may list a superclass of
/// another listed type (`Realization::direct_types_unverified`, #388);
/// `witness_prune_may_drop` means the pseudo-model prune ran on a witness with a
/// known reason to lack an entailed type (`Realization::witness_prune_may_drop`,
/// #387); then #429's `relies_on_trusted_consistency`; then #493's `no_verdict`
/// (`Realization::no_verdict`, a likely-bug `NoVerdict`, #449); the last value is
/// #510's `depth_capped` (`Realization::depth_capped`).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn realize(
    path: &str,
) -> PyResult<(
    HashMap<String, Vec<String>>,
    bool,
    bool,
    bool,
    bool,
    bool,
    bool,
    usize,
    u64,
)> {
    let ontology = load::load_path_noted(path)?;
    let rs_realization = owl_dl_reasoner::realize(&ontology).map_err(reason_error_to_py)?;
    Ok((
        realization_to_dict(&rs_realization),
        rs_realization.incomplete(),
        rs_realization.direct_types_unverified(),
        rs_realization.witness_prune_may_drop(),
        rs_realization.relies_on_trusted_consistency(),
        rs_realization.no_verdict(),
        rs_realization.depth_capped(),
        rs_realization.complex_disjoint_unverified(),
        rs_realization.string_check_incomplete(),
    ))
}

fn realization_to_dict(realization: &owl_dl_reasoner::Realization) -> HashMap<String, Vec<String>> {
    realization
        .individuals()
        .iter()
        .map(|ind| (ind.clone(), realization.most_specific_types(ind).to_vec()))
        .collect()
}

/// Entailed disjoint named-class pairs `(c, d)` — `C ⊓ D` is proven
/// unsatisfiable — plus a completeness flag. Bounded by a 1s per-pair
/// deadline. The Python-level wrapper (`__init__.py`) unpacks the tuple,
/// warns on `incomplete`, and returns just the pair list (see
/// `IncompleteQueryWarning`).
#[pyfunction]
pub(crate) fn disjoint_classes(path: &str) -> PyResult<(Vec<(String, String)>, bool)> {
    let ontology = load::load_path_noted(path)?;
    owl_dl_reasoner::disjoint_classes(&ontology, Some(std::time::Duration::from_secs(1)))
        .map(|d| (d.pairs().to_vec(), d.incomplete()))
        .map_err(reason_error_to_py)
}

/// The #389/#390 structural gaps of `onto`; see
/// `owl_dl_reasoner::property_structural_gaps`.
pub(crate) fn gaps<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> PyResult<owl_dl_reasoner::PropertyStructuralGaps> {
    owl_dl_reasoner::property_structural_gaps(onto).map_err(reason_error_to_py)
}

/// Told-disjoint object property pairs `(a, b)`, plus the structural gaps (#389) and
/// the consistency signals (#739: `consistency_undetermined`,
/// `relies_on_trusted_consistency`). The Python wrapper unpacks the tuple and emits
/// `StructuralGapWarning` / `ConsistencyUndeterminedWarning` /
/// `TrustedConsistencyWarning`.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn disjoint_object_properties(
    path: &str,
) -> PyResult<(Vec<(String, String)>, Vec<String>, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let (pairs, s) = owl_dl_reasoner::disjoint_object_properties_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    Ok((
        pairs,
        gaps(&ontology)?.object_disjoint().to_vec(),
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Told-disjoint data property pairs `(a, b)`, plus the structural gaps (#389) and
/// the consistency signals, as [`disjoint_object_properties`].
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn disjoint_data_properties(
    path: &str,
) -> PyResult<(Vec<(String, String)>, Vec<String>, bool, bool, u64)> {
    let ontology = load::load_path_noted(path)?;
    let (pairs, s) = owl_dl_reasoner::disjoint_data_properties_reporting(&ontology)
        .map_err(reason_error_to_py)?;
    Ok((
        pairs,
        gaps(&ontology)?.data_disjoint().to_vec(),
        s.consistency_undetermined,
        s.relies_on_trusted_consistency,
        s.string_check_incomplete,
    ))
}

/// Inferred object property hierarchy: `(equivalent_groups, direct_subsumptions,
/// structural_gaps, consistency_undetermined, relies_on_trusted_consistency)` (#389,
/// #732).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn object_property_hierarchy(
    path: &str,
) -> PyResult<(
    Vec<Vec<String>>,
    Vec<(String, String)>,
    Vec<String>,
    bool,
    bool,
    u64,
)> {
    let o = load::load_path_noted(path)?;
    // #732: as `is_consistent` holds it, for the same consistency decision (#674).
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let h = owl_dl_reasoner::classify_property_hierarchies(&o).map_err(reason_error_to_py)?;
    Ok((
        h.object.equivalent_groups().to_vec(),
        h.object.direct_subsumptions().to_vec(),
        h.gaps.object_hierarchy().to_vec(),
        h.consistency_undetermined,
        h.relies_on_trusted_consistency,
        h.string_check_incomplete,
    ))
}

/// Inferred data property hierarchy: `(equivalent_groups, direct_subsumptions,
/// structural_gaps, consistency_undetermined, relies_on_trusted_consistency)` (#389,
/// #732).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn data_property_hierarchy(
    path: &str,
) -> PyResult<(
    Vec<Vec<String>>,
    Vec<(String, String)>,
    Vec<String>,
    bool,
    bool,
    u64,
)> {
    let o = load::load_path_noted(path)?;
    // #732: as `is_consistent` holds it, for the same consistency decision (#674).
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let h = owl_dl_reasoner::classify_property_hierarchies(&o).map_err(reason_error_to_py)?;
    Ok((
        h.data.equivalent_groups().to_vec(),
        h.data.direct_subsumptions().to_vec(),
        h.gaps.data_hierarchy().to_vec(),
        h.consistency_undetermined,
        h.relies_on_trusted_consistency,
        h.string_check_incomplete,
    ))
}

/// Entailed same-individual equivalence groups (asserted + functional-forced
/// + entailed), plus a completeness flag. Bounded by a 1s per-pair deadline.
/// See `disjoint_classes` for the tuple/wrapper convention.
#[pyfunction]
pub(crate) fn same_individuals(path: &str) -> PyResult<(Vec<Vec<String>>, bool, bool)> {
    let o = load::load_path_noted(path)?;
    owl_dl_reasoner::same_individuals(&o, Some(std::time::Duration::from_secs(1)))
        .map(|s| {
            (
                s.groups().to_vec(),
                s.incomplete(),
                s.consistency_undetermined(),
            )
        })
        .map_err(reason_error_to_py)
}

/// Entailed different-individual pairs `(a, b)` — `{a} ⊓ {b}` is proven
/// unsatisfiable — plus a completeness flag. Bounded by a 1s per-pair
/// deadline. See `disjoint_classes` for the tuple/wrapper convention.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn different_individuals(path: &str) -> PyResult<(Vec<(String, String)>, bool, bool)> {
    let o = load::load_path_noted(path)?;
    owl_dl_reasoner::different_individuals(&o, Some(std::time::Duration::from_secs(1)))
        .map(|d| {
            (
                d.pairs().to_vec(),
                d.incomplete(),
                d.consistency_undetermined(),
            )
        })
        .map_err(reason_error_to_py)
}

/// Inferred object property values `(subject, property, object)` over named
/// individuals, plus a completeness flag. Bounded by a 1s per-pair deadline.
/// See `disjoint_classes` for the tuple/wrapper convention.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn object_property_values(
    path: &str,
) -> PyResult<(Vec<(String, String, String)>, bool, bool)> {
    let o = load::load_path_noted(path)?;
    owl_dl_reasoner::inferred_object_property_values(&o, Some(std::time::Duration::from_secs(1)))
        .map(|v| {
            (
                v.triples().to_vec(),
                v.incomplete(),
                v.consistency_undetermined(),
            )
        })
        .map_err(reason_error_to_py)
}

/// Inferred data property values `(subject, property, lexical, datatype, lang)`
/// over named individuals, plus the structural gaps (#390).
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn data_property_values(
    path: &str,
) -> PyResult<(
    Vec<(String, String, String, String, String)>,
    Vec<String>,
    bool,
)> {
    let o = load::load_path_noted(path)?;
    let v = owl_dl_reasoner::inferred_data_property_values(&o).map_err(reason_error_to_py)?;
    Ok((
        v.quints().to_vec(),
        gaps(&o)?.data_values().to_vec(),
        v.consistency_undetermined(),
    ))
}

/// Kinds and counts of axioms conversion could not represent (a sound
/// under-approximation) — conversion never aborts on an unsupported
/// construct, it records the drop and continues, so `classify` /
/// `is_consistent` / `realize` still succeed on such inputs.
#[pyfunction]
pub(crate) fn dropped_axioms(path: &str) -> PyResult<std::collections::BTreeMap<String, u64>> {
    let o = load::load_path(path)?;
    owl_dl_reasoner::dropped_axioms(&o)
        .map(|d| d.by_kind().clone())
        .map_err(reason_error_to_py)
}

/// #543: does the ontology at `path` use a universal role where rustdl's
/// ordinary-property reading can miss entailments? Parsed and converted (#619: no byte
/// prefilter any more; a prefix that cuts inside the name hid the use from it).
/// `role_level=True` gives the role-level flag: also a role above a top property, or a
/// property disjointness with a universal member (#624), whose consequences the
/// role-level functions (property values and hierarchy, property disjointness,
/// same/different individuals) do not list.
#[pyfunction]
#[pyo3(signature = (path, role_level=false))]
pub(crate) fn universal_role_ordinary(path: &str, role_level: bool) -> PyResult<bool> {
    let o = load::load_path(path)?;
    if role_level {
        return owl_dl_reasoner::universal_role_ordinary_for_roles(&o).map_err(reason_error_to_py);
    }
    owl_dl_reasoner::conversion_report(&o)
        .map(|(_, uro)| uro)
        .map_err(reason_error_to_py)
}

/// #589: may the ontology at `path` need reasoning about data values that rustdl does not
/// do? For example, a data range that is not a single value meets another range of its
/// datatype without a seeded `⊑` into it, on a data property where a split can matter
/// (#589 D): `C ⊑ ∃d.{1,2}` with `hasValue(d,1) ⊑ E` and `hasValue(d,2) ⊑ E` entails
/// `C ⊑ E`, which is missed. Also set for `DisjointDataProperties` over data roles (#645)
/// and for a plain, language-tagged or complement filter beside a qualified count on one
/// property (#651). Positive answers are sound; a negative answer or a missing
/// entailment may be wrong. Parsed and converted, as `universal_role_ordinary`.
#[pyfunction]
pub(crate) fn data_case_split_risk(path: &str) -> PyResult<bool> {
    let o = load::load_path(path)?;
    owl_dl_reasoner::conversion_flags(&o)
        .map(|f| f.data_case_split_risk)
        .map_err(reason_error_to_py)
}

/// #597 / #589 / #692: `(dropped, universal_role_ordinary,
/// universal_role_ordinary_for_roles, data_case_split_risk, nonsimple_out_of_profile)`
/// for the ontology at
/// `path`, from one parse and one conversion. The Python wrappers take these from
/// the query's own native instead (`_take_conversion_notes`); this is their
/// fallback, should a native not record them.
#[pyfunction]
#[allow(clippy::type_complexity)]
pub(crate) fn conversion_notes(path: &str) -> PyResult<load::ConversionNotes> {
    let o = load::load_path(path)?;
    owl_dl_reasoner::conversion_flags(&o)
        .map(|f| {
            (
                f.dropped.by_kind().clone(),
                f.universal_role_ordinary,
                f.universal_role_ordinary_for_roles,
                f.data_case_split_risk,
                f.nonsimple_out_of_profile,
            )
        })
        .map_err(reason_error_to_py)
}

/// Parse a Manchester-syntax class expression against the ontology's own
/// prefix map (so e.g. `:A` resolves via the file's `Prefix(:=...)`).
fn parse_ce(
    ce: &str,
    pm: &horned_owl::curie::PrefixMapping,
    build: &horned_owl::model::Build<horned_owl::model::RcStr>,
) -> PyResult<horned_owl::model::ClassExpression<horned_owl::model::RcStr>> {
    horned_owl::io::omn::reader::parse_class_expression(ce, pm, build)
        .map_err(|e| pyo3::exceptions::PyValueError::new_err(format!("class expression: {e}")))
}

/// #552: the signals of an expression verdict as a dict, so a position can never
/// be transposed (they were five positional bools). The Python wrappers build the
/// `ClassExpressionVerdict` result from it.
fn ce_verdict_dict<'py>(
    py: Python<'py>,
    v: &owl_dl_reasoner::CeVerdict,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let d = pyo3::types::PyDict::new(py);
    d.set_item("holds", v.holds())?;
    d.set_item("incomplete", v.incomplete())?;
    d.set_item("completeness_guaranteed", v.completeness_guaranteed())?;
    d.set_item(
        "relies_on_trusted_consistency",
        v.relies_on_trusted_consistency(),
    )?;
    d.set_item("consistency_undetermined", v.consistency_undetermined())?;
    // #462/#493: a likely-bug NoVerdict (#449); the wrapper warns with that text.
    d.set_item("no_verdict", v.no_verdict())?;
    // #540/#552: the PROBED conversion's drops, the query expression's included.
    d.set_item("dropped", v.dropped().by_kind().clone())?;
    // #543: the probed conversion's, so a universal role in the query counts too.
    d.set_item("universal_role_ordinary", v.universal_role_ordinary())?;
    // #589: the probed conversion's, so a data range in the query counts too.
    d.set_item("data_case_split_risk", v.data_case_split_risk())?;
    Ok(d)
}

/// The class expression `ce`'s satisfiability and its signals (see
/// `ce_verdict_dict`): `incomplete` means the probe gave up (node cap) and
/// "satisfiable" is the sound direction (#363 A2); an answer off pure EL is not
/// `incomplete`. Runs under the single-query node cap, like `is_class_satisfiable`.
#[pyfunction]
pub(crate) fn class_expression_satisfiable<'py>(
    py: Python<'py>,
    path: &str,
    ce: &str,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let (o, pm) = load::load_path_with_pm(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: a state-cap fallback is retried with minimised automata for this query only,
    // as the CLI's per-query commands do; `classify` and `realize` keep main's fallback.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let build: horned_owl::model::Build<horned_owl::model::RcStr> = horned_owl::model::Build::new();
    let ce = parse_ce(ce, &pm, &build)?;
    let v = owl_dl_reasoner::class_expression_satisfiable(&o, &ce).map_err(reason_error_to_py)?;
    ce_verdict_dict(py, &v)
}

/// Whether `sub_ce ⊑ sup_ce` is entailed, and its signals (as in
/// `class_expression_satisfiable`): `incomplete` means the probe gave up and "not
/// entailed" is the sound direction. Runs under the single-query node cap, like
/// `is_subclass_of`.
#[pyfunction]
pub(crate) fn class_expression_entailed_subclass<'py>(
    py: Python<'py>,
    path: &str,
    sub_ce: &str,
    sup_ce: &str,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let (o, pm) = load::load_path_with_pm(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: a state-cap fallback is retried with minimised automata for this query only,
    // as the CLI's per-query commands do; `classify` and `realize` keep main's fallback.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let build: horned_owl::model::Build<horned_owl::model::RcStr> = horned_owl::model::Build::new();
    let sub_ce = parse_ce(sub_ce, &pm, &build)?;
    let sup_ce = parse_ce(sup_ce, &pm, &build)?;
    let v = owl_dl_reasoner::class_expression_entailed_subclass(&o, &sub_ce, &sup_ce)
        .map_err(reason_error_to_py)?;
    ce_verdict_dict(py, &v)
}

/// The named individuals provably in `ce`, and the signals: `incomplete` means at
/// least one instance probe was cut, so members may be missing (those returned are
/// sound); the rest as in `instances_of`, plus `completeness_guaranteed` and the
/// probed conversion's `dropped` (#552). Runs under the single-query node cap.
#[pyfunction]
pub(crate) fn class_expression_instances<'py>(
    py: Python<'py>,
    path: &str,
    ce: &str,
) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
    let (o, pm) = load::load_path_with_pm(path)?;
    let _cap = owl_dl_reasoner::single_query_node_cap();
    // #674: the state-cap retry, as on the CLI's `instance` / `instances`.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let build: horned_owl::model::Build<horned_owl::model::RcStr> = horned_owl::model::Build::new();
    let ce = parse_ce(ce, &pm, &build)?;
    let r = owl_dl_reasoner::class_expression_instances(&o, &ce).map_err(reason_error_to_py)?;
    let d = pyo3::types::PyDict::new(py);
    d.set_item("individuals", r.individuals().to_vec())?;
    d.set_item("incomplete", r.incomplete())?;
    d.set_item("completeness_guaranteed", r.completeness_guaranteed())?;
    d.set_item("consistency_undetermined", r.consistency_undetermined())?;
    // #493: a likely-bug `NoVerdict` (#449); the wrapper warns with that text.
    d.set_item("no_verdict", r.no_verdict())?;
    // #510: a depth cut; the wrapper names the limit.
    d.set_item("depth_capped", r.depth_capped())?;
    d.set_item("dropped", r.dropped().by_kind().clone())?;
    d.set_item("universal_role_ordinary", r.universal_role_ordinary())?;
    d.set_item("data_case_split_risk", r.data_case_split_risk())?;
    Ok(d)
}

/// #661: how many consistency-wedge models this process did not trust because their graph
/// held a non-equality block, and decided again on the main tableau. Cumulative over the
/// process, like `consistency_wedge_blocks_reverified` in `rustdl consistent --json`.
#[pyfunction]
pub(crate) fn consistency_wedge_blocks_reverified() -> u64 {
    owl_dl_reasoner::consistency_wedge_blocks_reverified()
}

/// #712: main-tableau `Sat`s in this process that rested on a pair block in a context with
/// role chains the #671 encoding does not cover. Cumulative over
/// the process, like `unencoded_chain_block_sats` in `rustdl sat-expr --json`.
#[pyfunction]
pub(crate) fn unencoded_chain_block_sats() -> u64 {
    owl_dl_reasoner::unencoded_chain_block_sats()
}

/// How often `RUSTDL_SAT_INVERSE` stopped early in this process: `(at a bound, at a deadline)`. By
/// default only classification and the consistency check have it. Like `saturation_inverse_cuts` in `rustdl classify --json`.
#[pyfunction]
pub(crate) fn saturation_inverse_cuts() -> (u64, u64) {
    owl_dl_reasoner::saturation_inverse_cuts()
}

/// How often `RUSTDL_SAT_UNION=1` did less than it can in this process: `(at a bound, at a
/// deadline, only for classes)`, like `saturation_union_cuts` in `rustdl classify --json`.
#[pyfunction]
pub(crate) fn saturation_union_cuts() -> (u64, u64, u64) {
    let cuts = owl_dl_reasoner::saturation_union_cuts();
    (cuts.bound, cuts.deadline, cuts.classes_only)
}

/// How often the saturation stopped at a bound in this process while it counted distinct
/// successors, like `saturation_count_cuts` in `rustdl classify --json`.
#[pyfunction]
pub(crate) fn saturation_count_cuts() -> u64 {
    owl_dl_reasoner::saturation_count_cuts()
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(saturation_inverse_cuts, m)?)?;
    m.add_function(wrap_pyfunction!(saturation_union_cuts, m)?)?;
    m.add_function(wrap_pyfunction!(saturation_count_cuts, m)?)?;
    m.add_function(wrap_pyfunction!(consistency_wedge_blocks_reverified, m)?)?;
    m.add_function(wrap_pyfunction!(unencoded_chain_block_sats, m)?)?;
    m.add_function(wrap_pyfunction!(is_consistent, m)?)?;
    m.add_function(wrap_pyfunction!(is_class_satisfiable, m)?)?;
    m.add_function(wrap_pyfunction!(is_subclass_of, m)?)?;
    m.add_function(wrap_pyfunction!(is_instance_of, m)?)?;
    m.add_function(wrap_pyfunction!(instances_of, m)?)?;
    m.add_function(wrap_pyfunction!(realize, m)?)?;
    m.add_function(wrap_pyfunction!(disjoint_classes, m)?)?;
    m.add_function(wrap_pyfunction!(disjoint_object_properties, m)?)?;
    m.add_function(wrap_pyfunction!(disjoint_data_properties, m)?)?;
    m.add_function(wrap_pyfunction!(object_property_hierarchy, m)?)?;
    m.add_function(wrap_pyfunction!(data_property_hierarchy, m)?)?;
    m.add_function(wrap_pyfunction!(same_individuals, m)?)?;
    m.add_function(wrap_pyfunction!(different_individuals, m)?)?;
    m.add_function(wrap_pyfunction!(object_property_values, m)?)?;
    m.add_function(wrap_pyfunction!(data_property_values, m)?)?;
    m.add_function(wrap_pyfunction!(class_expression_satisfiable, m)?)?;
    m.add_function(wrap_pyfunction!(class_expression_entailed_subclass, m)?)?;
    m.add_function(wrap_pyfunction!(class_expression_instances, m)?)?;
    m.add_function(wrap_pyfunction!(dropped_axioms, m)?)?;
    m.add_function(wrap_pyfunction!(universal_role_ordinary, m)?)?;
    m.add_function(wrap_pyfunction!(data_case_split_risk, m)?)?;
    m.add_function(wrap_pyfunction!(conversion_notes, m)?)?;
    m.add_function(wrap_pyfunction!(load::take_conversion_notes, m)?)?;
    Ok(())
}
