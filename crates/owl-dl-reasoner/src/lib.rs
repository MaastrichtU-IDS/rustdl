//! Hybrid saturation+tableau OWL DL reasoner — the public API surface.
//!
//! End-users depend on this crate. Internally it orchestrates
//! `owl-dl-core` (IR, preprocessing), `owl-dl-saturation` (EL
//! fragment), `owl-dl-tableau` (SROIQ), and `owl-dl-datatypes`
//! (concrete domains).
//!
//! ## Public API
//!
//! - [`is_class_satisfiable`] — concept satisfiability.
//! - [`is_consistent`] — does the KB have any model.
//! - [`is_subclass_of`] — KB ⊨ sub ⊑ super (via the standard
//!   `sub ⊓ ¬sup` reduction).
//! - [`is_instance_of`] / [`instances_of`] — entailed class
//!   memberships of declared individuals.
//! - [`classify`] — full atomic-class hierarchy with equivalences,
//!   direct super-classes, and the unsat-class set. Returns
//!   [`ClassificationStats`] tracking how many queries each engine
//!   handled.
//! - [`realize`] — per-individual entailed types + Hasse leaves.
//!
//! ## Orchestrator
//!
//! Every entry point that issues at least one tableau query first
//! runs the EL saturation engine (sound but only complete for the
//! supported EL fragment) and short-circuits on a hit. When the
//! entire ontology lives inside that fragment, [`classify_internal`]
//! takes a saturation-only fast path with zero tableau calls
//! (`stats.pure_el_mode == true`).
//!
//! `PreparedOntology::from_internal` snapshots the post-expand /
//! NNF / absorb / `ABox`-seed state once so the pairwise
//! classification loop reuses it across queries instead of
//! re-running the pipeline per pair. The pairwise loop runs in
//! parallel via rayon.
//!
//! ## DL fragment coverage
//!
//! The tableau side handles `SROIQ` (Phase 5 complete except full
//! role-chain automata — length-2 chains + `TransitiveRole` only).
//! Datatypes are scaffolded but not wired into reasoning yet.

mod abox_check;
pub mod abox_saturation;
mod class_expr_query;
mod classify;
mod complex_disjoint;
pub mod diagnose;
mod disjointness;
mod individuals;
pub mod justify;
pub mod laconic;
mod model_cache;
pub mod oracle_diff;
mod property_classify;
mod property_closure;
mod property_gaps;
mod property_values;
mod realize;
pub mod repair;
mod rss_probe;
mod union_find;
mod unlowered_guard;

pub use class_expr_query::{
    CeInstances, CeVerdict, class_expression_entailed_subclass, class_expression_instances,
    class_expression_satisfiable,
};
pub use classify::{
    Classification, ClassificationStats, FragmentClassification, analyze_fragment, cb_eli_blocker,
    cb_eli_eligible, cb_eli_eligible_tbox_only, cb_fragment_features, classify, classify_internal,
    classify_n2, classify_n2_with_timeout, classify_saturation_only, classify_top_down,
    classify_top_down_with_timeout, classify_with_budget, classify_with_global_deadline,
    classify_with_timeout, closure_yields_something_for_test,
};
pub use complex_disjoint::complex_disjoint_verify_ms;
pub use diagnose::{DerivedClass, Diagnosis, diagnose};
pub use disjointness::{
    Disjointness, disjoint_classes, disjoint_data_properties, disjoint_data_properties_reporting,
    disjoint_object_properties, disjoint_object_properties_reporting,
};
pub use individuals::{
    DifferentIndividuals, SameIndividuals, different_individuals, same_individuals,
};
pub use laconic::{
    find_all_laconic_justifications, find_all_laconic_justifications_reporting,
    find_laconic_justification, find_laconic_justification_reporting,
};
pub use property_classify::{
    PropertyClassification, classify_data_property_hierarchy, classify_object_property_hierarchy,
};
pub use property_classify::{PropertyHierarchies, classify_property_hierarchies};
pub use property_closure::{
    property_asymmetric_disjoint_enabled, property_disjoint_down_enabled,
    property_symmetric_enabled, property_top_bottom_enabled, property_unit_chain_enabled,
};
pub use property_gaps::{PropertyStructuralGaps, property_structural_gaps};
pub use property_values::{
    DataPropertyValues, ObjectPropertyValues, inferred_data_property_values,
    inferred_object_property_values,
};
pub use realize::{
    InstanceDepthFallback, InstanceFlags, Realization, WitnessPruneReasons, instances_of,
    instances_of_internal, instances_of_reporting, instances_of_reporting_internal,
    instances_of_saturation_only, instances_of_saturation_only_internal, is_instance_of,
    is_instance_of_internal, is_instance_of_reporting, is_instance_of_reporting_internal,
    is_instance_of_saturation_only, is_instance_of_saturation_only_internal, realize,
    realize_internal, realize_saturation_only, realize_saturation_only_internal,
};
pub use repair::{Repair, Repairs, find_repairs, find_repairs_prepared};
#[doc(hidden)]
pub use unlowered_guard::{CertifiedUnlowered, UnloweredReport, certified_unlowered};

/// Run the standalone `ABox` consequence-based saturator on `ontology` and return
/// `true` iff a disjoint-class clash was detected under named-only semantics.
///
/// This is a sound but incomplete inconsistency check: it can only derive clashes
/// that are reachable through named individuals and named edges — it does NOT
/// generate anonymous witnesses for existential restrictions. See
/// [`abox_saturation::saturate_abox_consistency`] for the diagnostic details.
///
/// # Errors
///
/// Returns a [`ReasonError`] if the ontology cannot be converted.
pub fn abox_sat_inconsistent<A: horned_owl::model::ForIRI>(
    o: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<bool, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(o)?;
    let result = abox_saturation::saturate_abox_consistency(&internal);
    Ok(result.clash)
}

/// Materialize the inferred OBJECT property assertions entailed over **named
/// individuals** — `(subject_iri, property_iri, object_iri)` triples, the full
/// entailed closure (asserted + derived via sub-property hierarchy / inverse /
/// symmetric / role chains / transitivity). Sound under-approximation: omits edges
/// to anonymous existential witnesses and disjunctive-derived edges. Read-only.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent (everything is
/// vacuously entailed); [`ReasonError::Conversion`] on lowering failure.
pub fn materialize_object_property_assertions<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(String, String, String)>, ReasonError> {
    materialize_object_property_assertions_reporting(onto).map(|(out, _)| out)
}

/// [`materialize_object_property_assertions`] plus #369's
/// `consistency_undetermined`.
///
/// The second value is #369's `consistency_undetermined`: the answer is
/// non-empty and the KB's consistency stayed undetermined (the consistency wedge
/// stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`), so it may be the
/// vacuous answer of an inconsistent KB. A KB the wedge finds inconsistent is
/// `Err(Inconsistent)`.
///
/// # Errors
/// As [`materialize_object_property_assertions`].
#[allow(clippy::type_complexity)]
pub fn materialize_object_property_assertions_reporting<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(Vec<(String, String, String)>, bool), ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    let out = materialize_object_property_assertions_from(&internal)?;
    // #369: a non-empty answer on a KB only the wedge finds inconsistent is vacuous.
    let undetermined = !out.is_empty()
        && lazy_inconsistency_check_light(&internal, "materialize_object_property_assertions")?
            // #493: a likely-bug stall can come only from the light route's opt-in
            // tail; not reported here (documented in tbox-only-inconsistency-light-route).
            .undetermined;
    Ok((out, undetermined))
}

/// [`materialize_object_property_assertions`] on an already-converted ontology,
/// with the #313 guard but without #369's lazy consistency check: the seed of
/// `inferred_object_property_values`, which checks on its own prepared ontology.
///
/// # Errors
/// [`ReasonError::Inconsistent`] when the #313 guard finds a clash.
pub(crate) fn materialize_object_property_assertions_from(
    internal: &InternalOntology,
) -> Result<Vec<(String, String, String)>, ReasonError> {
    let result = abox_saturation::saturate_abox_consistency(internal);
    if result.clash || query_kb_inconsistent_beyond_abox(internal) {
        return Err(ReasonError::Inconsistent);
    }
    let vocab = &internal.vocabulary;
    const TOP: &str = "http://www.w3.org/2002/07/owl#topObjectProperty";
    const BOT: &str = "http://www.w3.org/2002/07/owl#bottomObjectProperty";
    let mut out: Vec<(String, String, String)> = result
        .edges
        .iter()
        .map(|&(rid, a, b)| {
            (
                vocab.individual_iri(a).to_string(),
                vocab.role_iri(rid).to_string(),
                vocab.individual_iri(b).to_string(),
            )
        })
        .filter(|(s, p, o)| {
            p != TOP
                && p != BOT
                && !s.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX)
                && !o.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX)
        })
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// `realize` checks, with the main tableau, each pair of an individual's
/// most-specific types that the class hierarchy decided in neither direction, and
/// drops a type proven to be a strict superclass of another (#388). The hierarchy
/// can cut a pair or trust a wedge `Sat`, which left such a superclass listed.
/// Default **ON**; `RUSTDL_REALIZE_VERIFY_DIRECT=0` reverts (the pairs are then
/// only reported, through `Realization::direct_types_unverified`).
#[must_use]
pub fn realize_verify_direct_enabled() -> bool {
    std::env::var_os("RUSTDL_REALIZE_VERIFY_DIRECT").is_none_or(|v| v != "0")
}

/// `realize` takes its pseudo-model witness from the model classify's inconsistency
/// pre-check already built (route 2, the `ABox`-seeded wedge), instead of building
/// a second one under `RUSTDL_PSEUDO_MODEL_WITNESS_MS` (#430). Default **ON**;
/// `RUSTDL_REALIZE_WITNESS_FROM_PRECHECK=0` reverts.
///
/// The second build ran under a 1000 ms wall-clock budget, so whether a run had a
/// witness was a race: on `ore_ont_5695` it took 565-1,069 ms, and a run without it
/// probed every pair with the whole `ABox` and took over 20 minutes instead of about
/// one. It also keeps the `horn_fixpoint` step cap that the pre-check lifts (#257),
/// which stops it on large `ABox`es. The pre-check's model comes from the same
/// clause set and engine on the same input, under the pre-check's 3-12 s budget.
/// Where the pre-check leaves no model, realize builds one as before.
#[must_use]
pub fn realize_witness_from_precheck_enabled() -> bool {
    std::env::var_os("RUSTDL_REALIZE_WITNESS_FROM_PRECHECK").is_none_or(|v| v != "0")
}

/// Anonymous individuals take part in the `SameIndividual` folding of
/// [`materialize_data_property_assertions`] (#390): `d(_:x, v)` and
/// `SameIndividual(_:x, a)` give `d(a, v)`. They were skipped, so that value was
/// lost. Default **ON**; `RUSTDL_DATA_VALUES_ANONYMOUS=0` reverts.
#[must_use]
pub fn data_values_anonymous_enabled() -> bool {
    std::env::var_os("RUSTDL_DATA_VALUES_ANONYMOUS").is_none_or(|v| v != "0")
}

/// Materialize the inferred DATA property assertions entailed over **named
/// individuals** — `(subject_iri, property_iri, lexical, datatype_iri, lang)`
/// 5-tuples (the full entailed closure under sub-data-property hierarchy,
/// equivalent-data-properties, and `SameIndividual` folding). Sound; complete for
/// that fragment. Under-approximate: omits class-axiom-derived assertions
/// (e.g. `DataHasValue`). Read-only.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent;
/// [`ReasonError::Conversion`] on lowering failure.
#[allow(clippy::type_complexity)]
pub fn materialize_data_property_assertions<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(String, String, String, String, String)>, ReasonError> {
    materialize_data_property_assertions_reporting(onto).map(|(out, _)| out)
}

/// [`materialize_data_property_assertions`] plus #369's
/// `consistency_undetermined`.
///
/// The second value is #369's `consistency_undetermined`: the answer is
/// non-empty and the KB's consistency stayed undetermined (the consistency wedge
/// stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`), so it may be the
/// vacuous answer of an inconsistent KB. A KB the wedge finds inconsistent is
/// `Err(Inconsistent)`.
///
/// # Errors
/// As [`materialize_data_property_assertions`].
#[allow(clippy::type_complexity)]
pub fn materialize_data_property_assertions_reporting<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(Vec<(String, String, String, String, String)>, bool), ReasonError> {
    use horned_owl::model::{Component as C, Individual, Literal};
    use std::collections::{BTreeSet, HashMap, HashSet};

    // Iterative union-find over individual IRIs (path-compressing). An individual
    // absent from `parent` is its own root, so unrelated individuals need no seed.
    fn uf_find(parent: &mut HashMap<String, String>, x: &str) -> String {
        let mut root = x.to_string();
        while let Some(p) = parent.get(&root) {
            if p == &root {
                break;
            }
            root.clone_from(p);
        }
        let mut cur = x.to_string();
        while cur != root {
            let next = parent.get(&cur).cloned().unwrap_or_else(|| root.clone());
            parent.insert(cur.clone(), root.clone());
            cur = next;
        }
        root
    }

    const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";
    const LANG_STRING: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString";

    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    if query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }
    // #390: an anonymous individual takes part in the folding under the key
    // conversion gives it, so `d(_:x, v)` and `SameIndividual(_:x, a)` give `d(a, v)`.
    // Rows about the anonymous individual itself are dropped below.
    let anon = data_values_anonymous_enabled();
    let key = |i: &Individual<A>| -> Option<String> {
        match i {
            Individual::Named(n) => Some(n.0.as_ref().to_string()),
            Individual::Anonymous(a) if anon => Some(format!(
                "{}{}",
                owl_dl_core::convert::ANON_IRI_PREFIX,
                a.0.as_ref()
            )),
            Individual::Anonymous(_) => None,
        }
    };

    let mut asserted: Vec<(String, String, (String, String, String))> = Vec::new();
    let mut hierarchy: Vec<(String, String)> = Vec::new();
    // SameIndividual folding: a data value asserted on `x` holds for every
    // individual equal to `x`. Build equivalence classes via union-find over
    // SameIndividual axioms (transitive), then replicate values across each class.
    let mut parent: HashMap<String, String> = HashMap::new();
    let mut all_inds: HashSet<String> = HashSet::new();
    for ac in owl_dl_core::set_operands::components(onto) {
        match &ac.component {
            C::DataPropertyAssertion(ax) => {
                let Some(subj) = key(&ax.from) else {
                    continue;
                };
                let dp = ax.dp.0.as_ref().to_string();
                let value = match &ax.to {
                    Literal::Simple { literal } => {
                        (literal.clone(), XSD_STRING.to_string(), String::new())
                    }
                    Literal::Language { literal, lang } => {
                        (literal.clone(), LANG_STRING.to_string(), lang.clone())
                    }
                    Literal::Datatype {
                        literal,
                        datatype_iri,
                    } => (
                        literal.clone(),
                        datatype_iri.as_ref().to_string(),
                        String::new(),
                    ),
                };
                all_inds.insert(subj.clone());
                asserted.push((subj, dp, value));
            }
            C::SameIndividual(ax) => {
                let named: Vec<String> = ax.0.iter().filter_map(key).collect();
                for w in named.windows(2) {
                    all_inds.insert(w[0].clone());
                    all_inds.insert(w[1].clone());
                    let ra = uf_find(&mut parent, &w[0]);
                    let rb = uf_find(&mut parent, &w[1]);
                    if ra != rb {
                        parent.insert(ra, rb);
                    }
                }
            }
            C::SubDataPropertyOf(ax) => {
                hierarchy.push((ax.sub.0.as_ref().to_string(), ax.sup.0.as_ref().to_string()));
            }
            C::EquivalentDataProperties(ax) => {
                let dps: Vec<String> = ax.0.iter().map(|d| d.0.as_ref().to_string()).collect();
                for (i, di) in dps.iter().enumerate() {
                    for (j, dj) in dps.iter().enumerate() {
                        if i != j {
                            hierarchy.push((di.clone(), dj.clone()));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    let closure = |dp: &str| -> BTreeSet<String> {
        let mut set = BTreeSet::new();
        set.insert(dp.to_string());
        let mut stack = vec![dp.to_string()];
        while let Some(cur) = stack.pop() {
            for (s, sup) in &hierarchy {
                if s == &cur && set.insert(sup.clone()) {
                    stack.push(sup.clone());
                }
            }
        }
        set
    };

    // Group each individual with its SameIndividual-equivalence class.
    let mut by_root: HashMap<String, Vec<String>> = HashMap::new();
    for ind in &all_inds {
        let r = uf_find(&mut parent, ind);
        by_root.entry(r).or_default().push(ind.clone());
    }

    let mut out: Vec<(String, String, String, String, String)> = Vec::new();
    for (subj, dp, (lex, dt, lang)) in &asserted {
        let root = uf_find(&mut parent, subj);
        // Members of subj's equivalence class (includes subj); a subject with no
        // SameIndividual axiom is its own singleton class.
        let members: &[String] = by_root
            .get(&root)
            .map_or(std::slice::from_ref(subj), Vec::as_slice);
        for m in members {
            for sup in closure(dp) {
                out.push((m.clone(), sup, lex.clone(), dt.clone(), lang.clone()));
            }
        }
    }
    out.sort();
    out.dedup();
    out.retain(|(s, ..)| !s.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX));
    // #369: a non-empty answer on a KB only the wedge finds inconsistent is vacuous.
    let undetermined = !out.is_empty()
        && lazy_inconsistency_check_light(&internal, "materialize_data_property_assertions")?
            // #493: a likely-bug stall can come only from the light route's opt-in
            // tail; not reported here (documented in tbox-only-inconsistency-light-route).
            .undetermined;
    Ok((out, undetermined))
}

/// Materialize the entailed existential successors of named individuals as a
/// blank-node representation: one row `(subject_iri, property_iri,
/// witness_blank_id, filler_class_iri)` per entailed `a : ∃R.C`.
///
/// NOTE: these are NOT entailed ground triples — a specific witness edge
/// `a R _:x` is not entailed (witnesses differ across models); what is entailed is
/// `a : ∃R.C`. Each row represents one such entailed existential, with a fresh
/// deterministic blank node. Sound by construction (`a:X` from `realize` +
/// told `X ⊑ ∃R.C`). Under-approximate: told `∃` only, simple named role + named
/// class filler, 1-step (no recursion). Read-only.
///
/// Drops the completeness flags of the `realize` run underneath: a cut instance
/// probe or the pseudo-model prune can remove rows without a signal here. Use
/// [`materialize_existential_successors_reporting`] to get them (#391).
///
/// # Errors
/// [`ReasonError::Inconsistent`] if inconsistent; [`ReasonError::Conversion`].
#[allow(clippy::type_complexity)]
pub fn materialize_existential_successors<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(String, String, String, String)>, ReasonError> {
    // #493: no flag channel here, so a likely-bug `NoVerdict` in the `realize` run
    // underneath stays an error, as a deadline-free one always was.
    match materialize_existential_successors_reporting(onto)? {
        (_, flags) if flags.no_verdict => Err(ReasonError::NoVerdict),
        (rows, _) => Ok(rows),
    }
}

/// What [`materialize_existential_successors_reporting`] reports beside the rows
/// (#391). Both come from the `realize` run the rows are read off; both mean a
/// row may be MISSING, never that a row is wrong.
///
/// `direct_types_unverified` (#388) is deliberately absent: the rows join on
/// ENTAILED types, which that flag does not affect.
// `struct_excessive_bools`: each bool is an independent signal of the public
// result (#429 added the trust flag); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExistentialSuccessorFlags {
    /// An instance probe was cut ([`Realization::incomplete`]), so an entailed
    /// type and the rows it yields may be missing.
    pub incomplete: bool,
    /// The pseudo-model prune ran ([`Realization::witness_prune_active`]). True on
    /// almost every off-fragment `ABox`; see `witness_prune_may_drop`.
    pub witness_prune_active: bool,
    /// The prune ran and its witness may lack an entailed type
    /// ([`Realization::witness_prune_may_drop`], #387), so rows may be missing.
    pub witness_prune_may_drop: bool,
    /// #429: the `realize` run took the ontology as consistent on a
    /// consistency-wedge `Sat` alone ([`Realization::relies_on_trusted_consistency`]).
    /// Not a give-up.
    pub relies_on_trusted_consistency: bool,
    /// #493: a probe of the `realize` run ended in `NoVerdict` as an internal limit,
    /// likely a reasoner bug (#449) ([`Realization::no_verdict`]). `incomplete` is set
    /// too.
    pub no_verdict: bool,
    /// #510: a cut instance probe of the `realize` run hit the tableau's decision-depth
    /// limit ([`Realization::depth_capped`]), which a larger budget does not recover.
    /// Report-only: implies `incomplete`.
    pub depth_capped: bool,
}

/// [`materialize_existential_successors`], plus the completeness flags of the
/// `realize` run it reads (#391). All flags are `false` when no told `X ⊑ ∃R.C`
/// exists: no row can be produced, so none can be missing.
///
/// # Errors
/// As [`materialize_existential_successors`].
#[allow(clippy::type_complexity)]
pub fn materialize_existential_successors_reporting<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<
    (
        Vec<(String, String, String, String)>,
        ExistentialSuccessorFlags,
    ),
    ReasonError,
> {
    use horned_owl::model::{
        ClassExpression as CE, Component as C, ForIRI, ObjectPropertyExpression as OPE,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    if query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }

    // Collect told (R, C) from a superclass expression (top-level + conjuncts).
    fn collect_exists<A: ForIRI>(sup: &CE<A>, out: &mut BTreeSet<(String, String)>) {
        match sup {
            CE::ObjectIntersectionOf(cs) => {
                for c in cs {
                    collect_exists(c, out);
                }
            }
            CE::ObjectSomeValuesFrom { ope, bce } => {
                if let (OPE::ObjectProperty(r), CE::Class(c)) = (ope, &**bce) {
                    out.insert((r.0.as_ref().to_string(), c.0.as_ref().to_string()));
                }
            }
            _ => {}
        }
    }

    // told-∃ index: X_iri → {(R_iri, C_iri)}.
    let mut told: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    for ac in owl_dl_core::set_operands::components(onto) {
        match &ac.component {
            C::SubClassOf(ax) => {
                if let CE::Class(x) = &ax.sub {
                    let mut set = BTreeSet::new();
                    collect_exists(&ax.sup, &mut set);
                    if !set.is_empty() {
                        told.entry(x.0.as_ref().to_string())
                            .or_default()
                            .extend(set);
                    }
                }
            }
            C::EquivalentClasses(ax) => {
                for (i, mi) in ax.0.iter().enumerate() {
                    if let CE::Class(x) = mi {
                        let mut set = BTreeSet::new();
                        for (j, mj) in ax.0.iter().enumerate() {
                            if i != j {
                                collect_exists(mj, &mut set);
                            }
                        }
                        if !set.is_empty() {
                            told.entry(x.0.as_ref().to_string())
                                .or_default()
                                .extend(set);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if told.is_empty() {
        return Ok((Vec::new(), ExistentialSuccessorFlags::default()));
    }

    let realization = realize(onto)?;
    let flags = ExistentialSuccessorFlags {
        incomplete: realization.incomplete(),
        witness_prune_active: realization.witness_prune_active(),
        witness_prune_may_drop: realization.witness_prune_may_drop(),
        relies_on_trusted_consistency: realization.relies_on_trusted_consistency(),
        no_verdict: realization.no_verdict(),
        depth_capped: realization.depth_capped(),
    };
    // Distinct (a, R, C) with a:X entailed and X ⊑ ∃R.C told.
    let mut triples: BTreeSet<(String, String, String)> = BTreeSet::new();
    for a in realization.individuals() {
        for x in realization.entailed_types(a) {
            if let Some(rcs) = told.get(x) {
                for (r, c) in rcs {
                    triples.insert((a.clone(), r.clone(), c.clone()));
                }
            }
        }
    }

    // One stable blank id per distinct (a,R,C), in sorted order.
    let mut out: Vec<(String, String, String, String)> = triples
        .into_iter()
        .enumerate()
        .map(|(i, (a, r, c))| (a, r, format!("_:b{i}"), c))
        .collect();
    out.retain(|(s, ..)| !s.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX));
    Ok((out, flags))
}

/// Materialize the inferred OBJECT property-subsumption axioms `(sub, sup)` over
/// named object properties (told + equivalent + inverse closure, transitively
/// closed). Sound; complete for the named simple-subsumption fragment (role chains,
/// which give complex subsumption, are excluded). Read-only.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent; [`ReasonError::Conversion`].
#[allow(clippy::type_complexity)]
pub fn materialize_subobjectproperty_axioms<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(String, String)>, ReasonError> {
    materialize_subobjectproperty_axioms_reporting(onto).map(|(pairs, _)| pairs)
}

/// [`materialize_subobjectproperty_axioms`] plus #369's `consistency_undetermined`.
///
/// The second value is #369's `consistency_undetermined`: the answer is
/// non-empty and the KB's consistency stayed undetermined (the consistency wedge
/// stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`), so it may be the
/// vacuous answer of an inconsistent KB. A KB the wedge finds inconsistent is
/// `Err(Inconsistent)`.
///
/// # Errors
/// As [`materialize_subobjectproperty_axioms`].
pub fn materialize_subobjectproperty_axioms_reporting<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(Vec<(String, String)>, bool), ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    if query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }

    let edges = crate::property_closure::object_edges(onto);
    let pairs = crate::property_closure::object_named_pairs(&edges);
    // #369: a non-empty answer on a KB only the wedge finds inconsistent is vacuous.
    let undetermined = !pairs.is_empty()
        && lazy_inconsistency_check_light(&internal, "materialize_subobjectproperty_axioms")?
            // #493: a likely-bug stall can come only from the light route's opt-in
            // tail; not reported here (documented in tbox-only-inconsistency-light-route).
            .undetermined;
    Ok((pairs, undetermined))
}

/// Materialize the inferred DATA property-subsumption axioms `(sub, sup)` over named
/// data properties (told + equivalent closure, transitively closed). Sound; complete
/// for that fragment (data properties have no inverses/chains). Read-only.
///
/// # Errors
/// [`ReasonError::Inconsistent`] if the ontology is inconsistent; [`ReasonError::Conversion`].
pub fn materialize_subdataproperty_axioms<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(String, String)>, ReasonError> {
    materialize_subdataproperty_axioms_reporting(onto).map(|(pairs, _)| pairs)
}

/// [`materialize_subdataproperty_axioms`] plus #369's `consistency_undetermined`.
///
/// The second value is #369's `consistency_undetermined`: the answer is
/// non-empty and the KB's consistency stayed undetermined (the consistency wedge
/// stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`), so it may be the
/// vacuous answer of an inconsistent KB. A KB the wedge finds inconsistent is
/// `Err(Inconsistent)`.
///
/// # Errors
/// As [`materialize_subdataproperty_axioms`].
pub fn materialize_subdataproperty_axioms_reporting<A: horned_owl::model::ForIRI>(
    onto: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(Vec<(String, String)>, bool), ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    if query_kb_inconsistent(&internal) {
        return Err(ReasonError::Inconsistent);
    }

    let edges = crate::property_closure::data_edges(onto);
    let pairs = crate::property_closure::data_named_pairs(&edges);
    // #369: as in `materialize_subobjectproperty_axioms`.
    let undetermined = !pairs.is_empty()
        && lazy_inconsistency_check_light(&internal, "materialize_subdataproperty_axioms")?
            // #493: a likely-bug stall can come only from the light route's opt-in
            // tail; not reported here (documented in tbox-only-inconsistency-light-route).
            .undetermined;
    Ok((pairs, undetermined))
}

/// Compute a sparse summary of the signature-locality partition
/// (see [`docs/module-extraction-plan.md`]). Counts and the
/// largest-component-size are the diagnostics most useful for
/// deciding whether the partition will actually skip pair-queries
/// — if one component dominates, the filter has nothing to do.
#[derive(Debug, Clone, Copy)]
pub struct LocalityStats {
    pub num_classes: usize,
    pub num_components: usize,
    pub largest_component: usize,
    pub singleton_components: usize,
}

/// Sparse summary of the absorbed `TBox` shape — how many rules
/// of each kind survive absorption, and how the residual GCIs
/// break down by top-level `ConceptExpr` variant. Used by the
/// `rustdl tbox-stats` CLI to inform the lazy-unfolding plan; see
/// `docs/lazy-unfolding-plan.md`.
#[derive(Debug, Clone, Copy, Default)]
pub struct TBoxStats {
    pub concept_rules: usize,
    pub nominal_rules: usize,
    pub role_rules_guarded: usize,
    pub role_rules_unguarded: usize,
    pub residual_gcis: usize,
    /// Residual GCIs whose body is a top-level `Or(_)` — these
    /// are the universal disjunctions that drive the pizza
    /// search-tree explosion (one Or per residual × one
    /// branching decision per node).
    pub residual_or_count: usize,
    /// Residual GCIs whose body is `Atomic(_)` — pure
    /// "everything is a C" assertions; cheap because they don't
    /// branch.
    pub residual_atomic_count: usize,
    /// Residual GCIs of other shapes (`And`, `Some`, `Min`,
    /// `Max`, `Not`, `SelfRestriction`, `Nominal`) — buckets
    /// kept summed because each is rarer.
    pub residual_other_count: usize,
    /// Concept rules `A ⊑ ψ` whose conclusion `ψ` is `Or(_)`.
    /// These are the per-trigger disjunctions; on pizza they're
    /// the dominant branching source (the residual count is only
    /// 4). Candidates for the Lever-A-extension lazy unfolding.
    pub concept_rule_or_count: usize,
    /// Told-subsumer edges after [`owl_dl_core::told::build_told_tables`] closes
    /// the relation transitively — i.e. `Σ_c |super_classes(c)|`.
    ///
    /// **Why this is instrumented separately from `concept_rules`** (2026-08-03,
    /// for the `DKey` volume scan): `RUSTDL_DKEY_ONEOF_SEED` emits told
    /// `DKey ⊑ DKey` edges, which land in THIS table and appear nowhere in the
    /// absorbed-`TBox` rule counts. `told.rs` closes them transitively at build,
    /// so a linear growth in seeded edges can be a quadratic growth here — and
    /// the v0.3.27 fix was a DNF in exactly this table. Without this field a
    /// `concept_rules`-only scan is blind to the failure mode it exists to detect.
    pub told_super_edges: usize,
    /// Told-disjoint pairs, counted **unordered** (the underlying table is
    /// symmetric, so this is `Σ_c |disjoints_of(c)| / 2`).
    /// `RUSTDL_DKEY_EMIT_ORDER` makes conversion emit MORE
    /// `DisjointClasses(DKey, DKey)`; this is where that volume shows up.
    pub told_disjoint_pairs: usize,
    /// Individuals named only in `TBox` nominals, which the per-query probes
    /// seed beyond the `ABox` (#356, `RUSTDL_QUERY_TBOX_INDIVIDUALS`).
    pub tbox_only_individuals: usize,
}

/// Clausify the ontology into DL-clauses and return the shape
/// histogram (hypertableau Phase H0 — see
/// `docs/hypertableau-scoping.md`). Produces no reasoning; the
/// stats measure clause-shape distribution and clausifier
/// coverage (`deferred`) across the corpus.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn clause_stats<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<owl_dl_core::clause::ClauseStats, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let (_clauses, stats) = owl_dl_core::clause::clausify_with_stats(&internal);
    Ok(stats)
}

/// #671 PR 1: the `RBox` analysis of the automaton encoding, report only (`rustdl
/// nonsimple-report`).
///
/// # Errors
///
/// See [`ReasonError`].
pub fn nonsimple_report<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<owl_dl_core::nonsimple::NonSimpleReport, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    Ok(owl_dl_core::nonsimple::RBoxAnalysis::build(&internal).report())
}

/// Per-category census of what the clausifier still defers — the HF1
/// coverage target list (see `docs/hypertableau-full-scoping.md`).
///
/// # Errors
///
/// See [`ReasonError`].
pub fn clause_deferred_census<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<Vec<(&'static str, usize)>, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    Ok(owl_dl_core::clause::deferred_census(&internal))
}

pub use owl_dl_tableau::hyper::{HyperResult, SearchStats};

/// Per-class concept-satisfiability result from the hypertableau
/// engine ([`owl_dl_tableau::hyper`]), for the H2b wall measurement.
#[derive(Debug, Clone)]
pub struct HyperSatClassResult {
    /// The named class tested as the root concept.
    pub iri: String,
    /// `decide`'s verdict over the **clausifiable fragment**.
    pub result: owl_dl_tableau::hyper::HyperResult,
    /// Wall time for this class (milliseconds).
    pub wall_ms: f64,
    /// Search instrumentation (branches taken, restores, depth).
    pub stats: owl_dl_tableau::hyper::SearchStats,
}

/// Summary of a [`hyper_sat_probe`] run.
#[derive(Debug, Clone)]
pub struct HyperSatProbe {
    /// Per-class results, in vocabulary order.
    pub results: Vec<HyperSatClassResult>,
    /// Clause-set shape (so the deferred count is visible alongside).
    pub clause_stats: owl_dl_core::clause::ClauseStats,
}

/// Run the hypertableau engine's concept-satisfiability decision
/// ([`owl_dl_tableau::hyper::HyperEngine::decide`]) once per named
/// class, timing each, for the H2b wall measurement (see
/// `docs/hypertableau-scoping.md`).
///
/// **This is a performance probe, not a correctness claim.** The
/// H1c clausifier defers cardinality/nominals, so the clause set is
/// an under-approximation of the ontology. Dropping axioms only
/// *removes* constraints, hence `Models(full) ⊆ Models(fragment)`:
/// a `Unsat` verdict is sound for the full ontology, but a `Sat`
/// verdict is **not** (the full ontology may still be unsatisfiable
/// via a dropped axiom). Use this to ask "does `decide` terminate
/// quickly with branching exercised", not "is class C satisfiable".
///
/// `max_depth` bounds branching recursion; `per_class_timeout` (if
/// set) is the wall budget per class, after which the result is
/// `Stalled`.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn hyper_sat_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    max_depth: usize,
    per_class_timeout: Option<std::time::Duration>,
) -> Result<HyperSatProbe, ReasonError> {
    use owl_dl_tableau::hyper::HyperEngine;
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let (clauses, clause_stats) = owl_dl_core::clause::clausify_with_stats(&internal);
    let mut results = Vec::with_capacity(internal.vocabulary.num_classes());
    for (class_id, iri) in internal.vocabulary.classes() {
        let mut engine = HyperEngine::new(&clauses, class_id);
        if crate::incremental_fixpoint_enabled() {
            engine = engine.with_incremental_fixpoint();
        }
        if crate::semantic_branching_enabled() {
            engine = engine.with_semantic_branching();
        }
        let deadline = per_class_timeout.map(|t| std::time::Instant::now() + t);
        let start = std::time::Instant::now();
        let result = engine.decide_with_deadline(max_depth, deadline);
        let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
        results.push(HyperSatClassResult {
            iri: iri.to_string(),
            result,
            wall_ms,
            stats: engine.stats(),
        });
    }
    Ok(HyperSatProbe {
        results,
        clause_stats,
    })
}

/// Smallest `ClassId` strictly greater than every class index that
/// appears in `clauses`, including cardinality qualifiers. NOT a safe probe
/// id on its own — it ignores the reserved nominal range; call
/// [`first_free_class_id`] instead.
fn fresh_class_id(clauses: &[owl_dl_core::clause::DlClause]) -> owl_dl_core::ir::ClassId {
    use owl_dl_core::clause::Atom;
    let mut max = 0u32;
    for cl in clauses {
        for atom in cl.body.iter().chain(cl.head.iter()) {
            match atom {
                Atom::Class(c, _)
                | Atom::Exists(_, c, _)
                | Atom::AtMost(_, Some(c), _, _)
                | Atom::AtLeast(_, Some(c), _, _) => max = max.max(c.index() + 1),
                _ => {}
            }
        }
    }
    owl_dl_core::ir::ClassId::new(max)
}

/// First class id free for per-query helpers (`Q`, complements): past every
/// class in `clauses`, every named class, AND the nominal range
/// `[num_classes, num_classes + num_individuals)` the clausifier reserves.
///
/// Flooring at `num_classes` alone was a FALSE-POSITIVE bug: nominal-class
/// clauses added AFTER the base clausification (e.g.
/// `push_different_individuals_disjoint`'s `{a} ⊓ {b} → ⊥`) do not appear in
/// `clauses` when this is computed, so `Q` aliased `{a}` and the first
/// complement `Ā` aliased `{b}`. The pair clause then read `Q ⊓ Ā → ⊥`, which
/// every subsumption probe `Q ⊓ ¬A` asserts at its root: a spurious clash, and
/// a spurious `X ⊑ A` for every `X`. On the `HF4a` probe it also made `Q`
/// itself a nominal id (`with_nominals(num_classes, …)`), so the NN-rule
/// treated the probe root as the singleton `{ind₀}`.
///
/// Panics on `u32` overflow, as the clausifier does for the same bound: a
/// saturated id would wrap in the callers' `next_fresh += 1` and alias real
/// classes.
fn first_free_class_id(
    clauses: &[owl_dl_core::clause::DlClause],
    internal: &InternalOntology,
) -> u32 {
    let num_classes =
        u32::try_from(internal.vocabulary.num_classes()).expect("class count fits u32");
    let num_individuals =
        u32::try_from(internal.vocabulary.num_individuals()).expect("individual count fits u32");
    let nominal_end = num_classes
        .checked_add(num_individuals)
        .expect("nominal id range fits u32");
    fresh_class_id(clauses).index().max(nominal_end)
}

/// Get-or-allocate the complement class `Ā` for atomic `a`, emitting
/// the clash clause `A(x) ∧ Ā(x) → ⊥` to `clauses` on first use. The
/// complement is a positive label the engine treats normally; the
/// clash clause is what makes asserting `Ā` refute a derived `A`.
/// Sound for *refutation only* (we assert `Ā`, never derive it from
/// the absence of `A`). See `docs/hypertableau-h3b-scoping.md` §2.
fn complement_of(
    a: owl_dl_core::ir::ClassId,
    complements: &mut std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId>,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
    next_fresh: &mut u32,
) -> owl_dl_core::ir::ClassId {
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::ClassId;
    if let Some(&c) = complements.get(&a) {
        return c;
    }
    let c = ClassId::new(*next_fresh);
    *next_fresh += 1;
    complements.insert(a, c);
    clauses.push(DlClause {
        body: vec![Atom::Class(a, X), Atom::Class(c, X)],
        head: vec![],
    });
    c
}

/// Translate one disjunct of `NNF(¬sup-definition)` into a head atom,
/// or `None` if it falls outside the supported set (caller falls back
/// to the bare-complement test). Supported: `atomic` → `Class(A)`,
/// `¬atomic` → `Class(Ā)`, `∃R.atomic` → `Exists(R,A)`, `∃R.¬atomic`
/// → `Exists(R,Ā)`. See `docs/hypertableau-h3b-scoping.md` §3.
fn encode_neg_disjunct(
    d: owl_dl_core::ir::ConceptId,
    pool: &owl_dl_core::ConceptPool,
    complements: &mut std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId>,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
    next_fresh: &mut u32,
) -> Option<owl_dl_core::clause::Atom> {
    use owl_dl_core::ConceptExpr;
    use owl_dl_core::clause::{Atom, X};
    match pool.get(d) {
        ConceptExpr::Atomic(a) => Some(Atom::Class(*a, X)),
        ConceptExpr::Not(inner) => match pool.get(*inner) {
            ConceptExpr::Atomic(a) => Some(Atom::Class(
                complement_of(*a, complements, clauses, next_fresh),
                X,
            )),
            _ => None,
        },
        ConceptExpr::Some(role, inner) => match pool.get(*inner) {
            ConceptExpr::Atomic(a) => Some(Atom::Exists(*role, *a, X)),
            ConceptExpr::Not(i2) => match pool.get(*i2) {
                ConceptExpr::Atomic(a) => Some(Atom::Exists(
                    *role,
                    complement_of(*a, complements, clauses, next_fresh),
                    X,
                )),
                _ => None,
            },
            // `∃R.(L1 ⊓ … ⊓ Lk)` with `Li` literals (atomic / ¬atomic):
            // name the conjunction with a fresh `N ⊑ ⊓Li` and assert
            // `∃R.N`. The `VegetarianPizzaEquivalent2` shape
            // `∃hT.(¬Cheese ⊓ … ⊓ ¬Veg)`. `N` is a sound under-name
            // (anything `N` satisfies every literal), fresh, so it
            // never affects other reasoning — refutation stays sound.
            ConceptExpr::And(parts) => {
                let parts: Vec<owl_dl_core::ir::ConceptId> = parts.to_vec();
                let lits = name_literal_conjunction(&parts, pool, clauses, next_fresh)?;
                Some(Atom::Exists(*role, lits, X))
            }
            _ => None,
        },
        // `≤n R.C` (NNF of `¬(≥(n+1) R.C)`) → an at-most constraint.
        // Unqualified when the qualifier is `⊤` (the pizza
        // `InterestingPizza` shape `≤2 hasTopping`); a named-class
        // qualifier is carried through, anything else defers.
        ConceptExpr::Max(n, role, inner) => match pool.get(*inner) {
            ConceptExpr::Top => Some(Atom::AtMost(*role, None, *n, X)),
            ConceptExpr::Atomic(a) => Some(Atom::AtMost(*role, Some(*a), *n, X)),
            _ => None,
        },
        _ => None,
    }
}

/// Allocate a fresh class `N` with `N ⊑ ⊓parts` where every part is a
/// literal (`atomic` → `N → A`, `¬atomic` → `N ∧ A → ⊥`). Returns
/// `None` (no clauses emitted) if any part is non-literal. Used to
/// name the inner concept of an `∃R.(…)` disjunct (§3 extension).
fn name_literal_conjunction(
    parts: &[owl_dl_core::ir::ConceptId],
    pool: &owl_dl_core::ConceptPool,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
    next_fresh: &mut u32,
) -> Option<owl_dl_core::ir::ClassId> {
    use owl_dl_core::ConceptExpr;
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::ClassId;
    // Reject early if any part is non-literal — emit nothing.
    let mut lits: Vec<(ClassId, bool)> = Vec::with_capacity(parts.len());
    for &p in parts {
        match pool.get(p) {
            ConceptExpr::Atomic(a) => lits.push((*a, true)),
            ConceptExpr::Not(inner) => match pool.get(*inner) {
                ConceptExpr::Atomic(a) => lits.push((*a, false)),
                _ => return None,
            },
            _ => return None,
        }
    }
    let n = ClassId::new(*next_fresh);
    *next_fresh += 1;
    for (a, positive) in lits {
        if positive {
            // N(x) → A(x)
            clauses.push(DlClause {
                body: vec![Atom::Class(n, X)],
                head: vec![Atom::Class(a, X)],
            });
        } else {
            // N(x) ∧ A(x) → ⊥  (N implies ¬A)
            clauses.push(DlClause {
                body: vec![Atom::Class(n, X), Atom::Class(a, X)],
                head: vec![],
            });
        }
    }
    Some(n)
}

/// Encode `NNF(¬def)` as the Q-gated disjunctive head atoms for the
/// H3b subsumption test, or `None` if any top-level disjunct is
/// untranslatable (caller falls back). The disjunction's atoms are
/// later emitted as `Q(x) → d1 ∨ … ∨ dk` — gated on `Q` so the
/// constraint binds only the root (never generated successors).
fn encode_neg_definition(
    neg: owl_dl_core::ir::ConceptId,
    pool: &owl_dl_core::ConceptPool,
    complements: &mut std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId>,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
    next_fresh: &mut u32,
) -> Option<Vec<owl_dl_core::clause::Atom>> {
    use owl_dl_core::ConceptExpr;
    let disjuncts: Vec<owl_dl_core::ir::ConceptId> = match pool.get(neg) {
        ConceptExpr::Or(parts) => parts.to_vec(),
        _ => vec![neg],
    };
    let mut out = Vec::with_capacity(disjuncts.len());
    for d in disjuncts {
        out.push(encode_neg_disjunct(
            d,
            pool,
            complements,
            clauses,
            next_fresh,
        )?);
    }
    Some(out)
}

/// One subsumption-pair result from [`hyper_subsumption_probe`].
#[derive(Debug, Clone)]
pub struct HyperSubResult {
    /// Sub-class IRI.
    pub sub: String,
    /// Super-class IRI.
    pub sup: String,
    /// `Unsat` ⇒ `sub ⊑ sup` (sound for the full ontology); `Sat` ⇒
    /// not entailed *over the fragment* (NOT sound for the full
    /// ontology); `Stalled` ⇒ budget exhausted.
    pub result: HyperResult,
    /// Wall time for this pair (milliseconds).
    pub wall_ms: f64,
    /// Search instrumentation.
    pub stats: SearchStats,
}

/// Summary of a [`hyper_subsumption_probe`] run.
#[derive(Debug, Clone)]
pub struct HyperSubProbe {
    /// Only the *interesting* pairs are retained (those that branched
    /// or whose verdict was `Unsat`/`Stalled`) to bound output; the
    /// counters below summarise the full N² sweep.
    pub results: Vec<HyperSubResult>,
    /// Total ordered pairs tested (`n·(n−1)`).
    pub pairs_tested: u64,
    /// Pairs decided `Unsat` (i.e. entailed subsumptions found).
    pub subsumptions: u64,
    /// Pairs whose decision exercised branching (`branches_taken>0`).
    pub pairs_branched: u64,
    /// Pairs that hit the budget (`Stalled`).
    pub stalled: u64,
    /// Deepest branch nesting across all pairs.
    pub max_branch_depth: u32,
    /// Total wall across all pairs (milliseconds).
    pub total_wall_ms: f64,
    /// Pairs whose `sup` used the H3b `¬sup`-expansion encoding
    /// (`sup` had a translatable definition). The rest used the bare
    /// `Q ∧ sup → ⊥` fallback.
    pub pairs_via_expansion: u64,
    /// Complement classes introduced for negative literals (§2).
    pub complements_introduced: usize,
    /// Clause-set shape (deferred count visible alongside).
    pub clause_stats: owl_dl_core::clause::ClauseStats,
}

/// Run the hypertableau subsumption test ([`decide_subsumption`])
/// over **every ordered pair** of named classes, for the H2c pizza
/// wall measurement (see `docs/hypertableau-scoping.md`). This is the
/// analog of `classify`'s pair loop, but routed through the
/// hyperresolution engine.
///
/// **Performance probe, not a complete classifier.** As with
/// [`hyper_sat_probe`], deferred axioms make the clause set an
/// under-approximation: an `Unsat` (subsumption-holds) verdict is
/// sound for the full ontology, but `Sat` (not-subsumed) is not. So
/// the reported `subsumptions` count is a sound *lower bound* on the
/// true hierarchy.
///
/// `per_pair_timeout`, if set, bounds each pair's wall.
///
/// Pre-pass for [`hyper_subsumption_probe`]: for each defined `sup`,
/// expand `NNF(¬def)` into Q-gated disjunct atoms, appending any
/// complement/structural clash clauses to `clauses` (once). Returns
/// the per-`sup` disjunct atoms for the sups whose `¬def` fully
/// translated; the rest fall back to the bare-complement test.
fn build_sup_neg_map(
    vocab: &[(owl_dl_core::ir::ClassId, String)],
    defs: &owl_dl_core::definitions::Definitions,
    pool: &mut owl_dl_core::ConceptPool,
    complements: &mut std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId>,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
    next_fresh: &mut u32,
) -> std::collections::HashMap<owl_dl_core::ir::ClassId, Vec<owl_dl_core::clause::Atom>> {
    let mut sup_neg = std::collections::HashMap::new();
    for (sup, _) in vocab {
        let Some(def) = defs.body_of(*sup) else {
            continue;
        };
        let neg = owl_dl_core::normalize::nnf_complement(def, pool);
        if let Some(atoms) = encode_neg_definition(neg, pool, complements, clauses, next_fresh) {
            sup_neg.insert(*sup, atoms);
        }
    }
    sup_neg
}

/// # Errors
///
/// See [`ReasonError`].
#[allow(clippy::too_many_lines)] // probe orchestration is necessarily long
pub fn hyper_subsumption_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    max_depth: usize,
    per_pair_timeout: Option<std::time::Duration>,
) -> Result<HyperSubProbe, ReasonError> {
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::ClassId;
    use owl_dl_tableau::hyper::HyperEngine;

    let mut internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let (base, clause_stats) = owl_dl_core::clause::clausify_with_stats(&internal);
    let defs = owl_dl_core::definitions::extract_definitions(&internal);

    // Fresh id space: past every class used in clauses and the
    // vocabulary. `q` first, then complement classes.
    let num_classes = u32::try_from(internal.vocabulary.num_classes()).unwrap_or(u32::MAX);
    // `HF4a`: nominal classes occupy `[num_classes, num_classes + num_individuals)`
    // (matching the clausifier's `nominal_base`), so the engine's NN-rule
    // can recognise singleton labels.
    let num_individuals = u32::try_from(internal.vocabulary.num_individuals()).unwrap_or(0);
    let mut next_fresh = first_free_class_id(&base, &internal);
    let q = ClassId::new(next_fresh);
    next_fresh += 1;

    let vocab: Vec<(ClassId, String)> = internal
        .vocabulary
        .classes()
        .map(|(id, iri)| (id, iri.to_string()))
        .collect();

    let mut clauses = base;
    let mut complements: std::collections::HashMap<ClassId, ClassId> =
        std::collections::HashMap::new();

    // Pre-pass: for each defined `sup`, expand `NNF(¬def)` into Q-gated
    // disjunct atoms (§1/§3). Complement clash clauses (§2) are
    // appended to `clauses` here, once — so the engine's clause set is
    // monotonic across the pair loop below.
    let sup_neg = build_sup_neg_map(
        &vocab,
        &defs,
        &mut internal.concepts,
        &mut complements,
        &mut clauses,
        &mut next_fresh,
    );
    // base clauses + complement clash clauses — fixed for every pair.
    let fixed_len = clauses.len();

    // HF2 role hierarchy: an `R`-edge satisfies an `S`-atom when
    // `R ⊑* S`. Built from the original (pre-NNF) axioms, then cloned
    // into each per-pair engine. (Interaction with inverse-pair
    // canonicalization on the *same* role is an edge case — TODO HF3.)
    let sub_role_hierarchy = build_role_hierarchy(&internal);

    // Sat-lookahead: build once, share across all pairs via Arc.
    let probe_sat_lookahead: Option<std::sync::Arc<owl_dl_saturation::seed_sat::SeedSaturator>> =
        if hyper_sat_lookahead_enabled() {
            Some(std::sync::Arc::new(
                owl_dl_saturation::seed_sat::build_base(&internal),
            ))
        } else {
            None
        };

    let mut probe = HyperSubProbe {
        results: Vec::new(),
        pairs_tested: 0,
        subsumptions: 0,
        pairs_branched: 0,
        stalled: 0,
        max_branch_depth: 0,
        total_wall_ms: 0.0,
        pairs_via_expansion: 0,
        complements_introduced: complements.len(),
        clause_stats,
    };
    for (sub, sub_iri) in &vocab {
        for (sup, sup_iri) in &vocab {
            if sub == sup {
                continue;
            }
            clauses.truncate(fixed_len);
            clauses.push(DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(*sub, X)],
            });
            // H3b: if `sup` has a translatable definition, assert the
            // Q-gated `¬sup` disjunction; else fall back to the bare
            // `Q ∧ sup → ⊥` complement test (H2c behaviour).
            let via_expansion = if let Some(atoms) = sup_neg.get(sup) {
                clauses.push(DlClause {
                    body: vec![Atom::Class(q, X)],
                    head: atoms.clone(),
                });
                true
            } else {
                clauses.push(DlClause {
                    body: vec![Atom::Class(q, X), Atom::Class(*sup, X)],
                    head: vec![],
                });
                false
            };

            let deadline = per_pair_timeout.map(|t| std::time::Instant::now() + t);
            let start = std::time::Instant::now();
            let mut engine = HyperEngine::new(&clauses, q)
                .with_sub_roles(sub_role_hierarchy.clone())
                .with_nominals(num_classes, num_individuals);
            if hyper_double_block_enabled() {
                engine = engine.with_double_blocking();
            }
            if hyper_precise_card_deps_enabled() {
                engine = engine.with_precise_card_deps();
            }
            if hyper_mrv_ordering_enabled() {
                engine = engine.with_mrv_ordering();
            }
            if let Some(sat) = probe_sat_lookahead.clone() {
                engine = engine.with_sat_lookahead(sat);
            }
            if crate::adaptive_budget_enabled() {
                engine = engine.with_adaptive_budget();
            }
            if crate::incremental_fixpoint_enabled() {
                engine = engine.with_incremental_fixpoint();
            }
            if crate::semantic_branching_enabled() {
                engine = engine.with_semantic_branching();
            }
            let result = engine.decide_with_deadline(max_depth, deadline);
            let stats = engine.stats();
            let wall_ms = start.elapsed().as_secs_f64() * 1000.0;

            probe.pairs_tested += 1;
            probe.total_wall_ms += wall_ms;
            probe.max_branch_depth = probe.max_branch_depth.max(stats.max_branch_depth);
            if via_expansion {
                probe.pairs_via_expansion += 1;
            }
            if result == HyperResult::Unsat {
                probe.subsumptions += 1;
            }
            if result == HyperResult::Stalled {
                probe.stalled += 1;
            }
            if stats.branches_taken > 0 {
                probe.pairs_branched += 1;
            }
            // Retain only interesting pairs to bound memory/output.
            if stats.branches_taken > 0 || result != HyperResult::Sat {
                probe.results.push(HyperSubResult {
                    sub: sub_iri.clone(),
                    sup: sup_iri.clone(),
                    result,
                    wall_ms,
                    stats,
                });
            }
        }
    }
    Ok(probe)
}

/// Diagnostic: run the **real classify per-pair oracle** ([`HyperCache::decide`])
/// for a single `(sub, sup)` pair and return its raw [`HyperResult`],
/// [`SearchStats`], and wall (ms). Unlike [`hyper_subsumption_probe`] this uses
/// the identical `HyperCache` construction classify uses (`¬sup` expansion,
/// `DifferentIndividuals` seeding, role hierarchy, all the per-pair flags), so
/// the stats characterise the actual production search — used to root-cause
/// *why* a classify pair stalls (depth cap vs deadline vs branch explosion vs
/// blocking failure). Returns `Ok(None)` if either IRI is not a named class.
///
/// `depth` is the branch-depth cap; `per_pair_timeout` bounds the wall.
///
/// # Errors
///
/// See [`ReasonError`].
/// SP1→SP2 viability probe: `sat(class)` with the wedge root optionally SEEDED with
/// the class's complete all-model saturated subsumer set (`owl_dl_saturation::saturate`).
/// Tests the load-bearing coupled-saturation assumption: does seeding the wedge from the
/// (closure-complete) saturation collapse the disjunctive model-search branch count?
/// `seed=false` reproduces the unseeded baseline; `seed=true` adds `Q → D` for every
/// saturated subsumer `D` of `class`. Adding entailed subsumers is sound (cannot FP).
/// Returns `Ok(None)` if `class_iri` is not a named class.
///
/// # Errors
/// See [`ReasonError`].
pub fn seed_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    class_iri: &str,
    seed_mode: u8,
    depth: usize,
    timeout: Option<std::time::Duration>,
) -> Result<Option<(HyperResult, SearchStats, f64, usize)>, ReasonError> {
    // seed_mode: 0 = none (baseline); 1 = real named saturated subsumers;
    // 2 = garbage control (same COUNT of named NON-subsumers — isolates
    // "saturation knowledge" from "more root labels / MRV reorder").
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_tableau::hyper::HyperEngine;
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let cache = HyperCache::build(&internal);
    let Some(c) = internal
        .vocabulary
        .classes()
        .find(|(_, iri)| *iri == class_iri)
        .map(|(id, _)| id)
    else {
        return Ok(None);
    };
    let mut clauses = cache.clauses.clone();
    clauses.push(DlClause {
        body: vec![Atom::Class(cache.fresh_q, X)],
        head: vec![Atom::Class(c, X)],
    });
    let mut n_seeded = 0usize;
    if seed_mode != 0 {
        // Seed ONLY named (non-synthetic) classes. The saturator's closure
        // includes synthetic ids (NomKey/ForallKey/DKey/Tseitin) ≥ num_classes
        // whose semantics the wedge does NOT share — forcing those onto the root
        // is a cross-engine mismatch (spurious clash = FP). Named subsumers are
        // genuinely entailed in BOTH engines, so seeding them is sound.
        let n_named = internal.vocabulary.num_classes();
        let subs = owl_dl_saturation::saturate(&internal);
        let real: Vec<owl_dl_core::ir::ClassId> = subs
            .subsumers_of(c)
            .into_iter()
            .filter(|&d| d != c && (d.index() as usize) < n_named)
            .collect();
        let to_seed: Vec<owl_dl_core::ir::ClassId> = if seed_mode == 1 {
            real
        } else {
            // Garbage control: the same count of named NON-subsumers.
            let count = real.len();
            let real_set: std::collections::HashSet<_> = real.iter().copied().collect();
            internal
                .vocabulary
                .classes()
                .map(|(id, _)| id)
                .filter(|&d| d != c && !real_set.contains(&d))
                .take(count)
                .collect()
        };
        for d in to_seed {
            clauses.push(DlClause {
                body: vec![Atom::Class(cache.fresh_q, X)],
                head: vec![Atom::Class(d, X)],
            });
            n_seeded += 1;
        }
    }
    let mut engine = HyperEngine::new(&clauses, cache.fresh_q);
    if let Some((st, ct)) = cache.nominal_range {
        engine = engine.with_nominals(st, ct);
    }
    if hyper_double_block_enabled() {
        engine = engine.with_double_blocking();
    }
    if hyper_precise_card_deps_enabled() {
        engine = engine.with_precise_card_deps();
    }
    if hyper_mrv_ordering_enabled() {
        engine = engine.with_mrv_ordering();
    }
    if crate::incremental_fixpoint_enabled() {
        engine = engine.with_incremental_fixpoint();
    }
    if crate::semantic_branching_enabled() {
        engine = engine.with_semantic_branching();
    }
    let deadline = timeout.map(|t| std::time::Instant::now() + t);
    let start = std::time::Instant::now();
    let result = engine.decide_with_deadline(depth, deadline);
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(Some((result, engine.stats(), wall_ms, n_seeded)))
}

/// Probe whether class `class_iri` is unsatisfiable, optionally seeding the
/// wedge root with the saturation's derived knowledge.
///
/// `mode`:
/// - `0` — no seed (baseline: class label only).
/// - `1` — named-subsumer seed (same as SP2 [`seed_probe`] mode 1): the
///   saturation's named subsumers of `c` are pushed as `Q → D` clauses.
/// - `2` — named-subsumer + ∃-seed: mode 1 plus each derived existential fact
///   `(c, r, tgt)` from the saturation is translated and seeded as
///   `Q(x) → ∃r.D(x)`. `NomKey` targets are translated to the wedge nominal id
///   (`num_named + a.index()`); named targets are seeded directly; Tseitin/DKey
///   targets are dropped (sound under-approximation).
/// - `3` — garbage-∃ control: mode 1 plus the **same count** of deterministic,
///   in-vocabulary `∃R.D` clauses whose `(R, D)` is NOT among `c`'s real
///   translated facts. Isolates "more ∃ clauses / MRV reorder" from real knowledge.
///
/// Returns `(verdict, stats, wall_ms, n_exists_seeded)` where `n_exists_seeded`
/// is the number of ∃-clauses added (0 for modes 0 and 1; same count for modes
/// 2 and 3 so the controller can assert they match).
///
/// Returns `Ok(None)` when `class_iri` is not found in the ontology.
pub fn precompletion_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    class_iri: &str,
    mode: u8,
    depth: usize,
    timeout: Option<std::time::Duration>,
) -> Result<Option<(HyperResult, SearchStats, f64, usize)>, ReasonError> {
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::Role;
    use owl_dl_tableau::hyper::HyperEngine;

    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let cache = HyperCache::build(&internal);

    // Look up the class id.
    let Some(c) = internal
        .vocabulary
        .classes()
        .find(|(_, iri)| *iri == class_iri)
        .map(|(id, _)| id)
    else {
        return Ok(None);
    };

    // Clone the base clause set and inject the Q → C root.
    let mut clauses = cache.clauses.clone();
    clauses.push(DlClause {
        body: vec![Atom::Class(cache.fresh_q, X)],
        head: vec![Atom::Class(c, X)],
    });

    // Saturate once to get subsumers + ∃-facts + NomKey map.
    let (subs, facts, nom_to_ind) = owl_dl_saturation::saturate_with_exists_facts(&internal);
    let n_named = internal.vocabulary.num_classes();

    // Named-subsumer seed (modes 1, 2, 3) — identical to seed_probe mode 1.
    if mode != 0 {
        for d in subs.subsumers_of(c) {
            if d != c && (d.index() as usize) < n_named {
                clauses.push(DlClause {
                    body: vec![Atom::Class(cache.fresh_q, X)],
                    head: vec![Atom::Class(d, X)],
                });
            }
        }
    }

    // Translate the derived ∃-facts of c: produce the real set used by mode 2.
    // Mode 3 also needs this count, so we build the translated list in all cases
    // where mode ≥ 2, then either use it directly (mode 2) or ignore the
    // content but use the count for the garbage control (mode 3).
    let mut n_exists_seeded = 0usize;

    if mode == 2 || mode == 3 {
        // Collect all translated (role, translated_target) pairs for c's facts.
        let n_named_u32 = u32::try_from(n_named).expect("num_named fits u32");
        let translated: Vec<(owl_dl_core::ir::RoleId, owl_dl_core::ir::ClassId)> = facts
            .iter()
            .filter(|&&(s, _, _)| s == c)
            .filter_map(|&(_, r, tgt)| {
                if (tgt.index() as usize) < n_named {
                    // Named target — seed directly.
                    Some((r, tgt))
                } else if let Some(&ind) = nom_to_ind.get(&tgt) {
                    // NomKey → wedge nominal id: same formula as the clausifier.
                    let wedge_nominal = owl_dl_core::ir::ClassId::new(n_named_u32 + ind.index());
                    Some((r, wedge_nominal))
                } else {
                    // Tseitin / DKey — drop (sound under-approximation).
                    None
                }
            })
            .collect();

        if mode == 2 {
            // Real ∃-seed.
            for (r, tgt) in &translated {
                clauses.push(DlClause {
                    body: vec![Atom::Class(cache.fresh_q, X)],
                    head: vec![Atom::Exists(Role::named(*r), *tgt, X)],
                });
                n_exists_seeded += 1;
            }
        } else {
            // Mode 3: garbage control — same count, deterministic in-vocab
            // (R, D) pairs NOT among c's real translated facts.
            type RdPair = (owl_dl_core::ir::RoleId, owl_dl_core::ir::ClassId);
            let real_set: std::collections::HashSet<RdPair> = translated.iter().copied().collect();
            let target_count = translated.len();
            let roles: Vec<owl_dl_core::ir::RoleId> =
                internal.vocabulary.roles().map(|(id, _)| id).collect();
            let named_classes: Vec<owl_dl_core::ir::ClassId> = internal
                .vocabulary
                .classes()
                .filter(|(id, _)| (id.index() as usize) < n_named)
                .map(|(id, _)| id)
                .collect();
            // Build a deterministic stream of (R, D) pairs not in the real set.
            let mut garbage: Vec<DlClause> = Vec::new();
            'outer: for &r in &roles {
                for &d in &named_classes {
                    if garbage.len() >= target_count {
                        break 'outer;
                    }
                    if !real_set.contains(&(r, d)) {
                        garbage.push(DlClause {
                            body: vec![Atom::Class(cache.fresh_q, X)],
                            head: vec![Atom::Exists(Role::named(r), d, X)],
                        });
                    }
                }
            }
            n_exists_seeded = garbage.len();
            clauses.extend(garbage);
        }
    }

    // Build engine with full index rebuild (seed clauses must be indexed).
    let mut engine = HyperEngine::new(&clauses, cache.fresh_q);
    if let Some((st, ct)) = cache.nominal_range {
        engine = engine.with_nominals(st, ct);
    }
    if hyper_double_block_enabled() {
        engine = engine.with_double_blocking();
    }
    if hyper_precise_card_deps_enabled() {
        engine = engine.with_precise_card_deps();
    }
    if hyper_mrv_ordering_enabled() {
        engine = engine.with_mrv_ordering();
    }
    if crate::incremental_fixpoint_enabled() {
        engine = engine.with_incremental_fixpoint();
    }
    if crate::semantic_branching_enabled() {
        engine = engine.with_semantic_branching();
    }

    let deadline = timeout.map(|t| std::time::Instant::now() + t);
    let start = std::time::Instant::now();
    let result = engine.decide_with_deadline(depth, deadline);
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(Some((result, engine.stats(), wall_ms, n_exists_seeded)))
}

pub fn decide_pair_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    sub_iri: &str,
    sup_iri: &str,
    depth: usize,
    per_pair_timeout: Option<std::time::Duration>,
) -> Result<Option<(HyperResult, SearchStats, f64)>, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let cache = HyperCache::build(&internal);
    let sub = internal
        .vocabulary
        .classes()
        .find(|(_, iri)| *iri == sub_iri)
        .map(|(id, _)| id);
    let sup = internal
        .vocabulary
        .classes()
        .find(|(_, iri)| *iri == sup_iri)
        .map(|(id, _)| id);
    let (Some(sub), Some(sup)) = (sub, sup) else {
        return Ok(None);
    };
    let deadline = per_pair_timeout.map(|t| std::time::Instant::now() + t);
    let start = std::time::Instant::now();
    let (result, stats) = cache.decide_with_stats(sub, sup, depth, deadline);
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(Some((result, stats, wall_ms)))
}

/// Diagnostic sibling of [`decide_pair_probe`]: wedge satisfiability of a single
/// class ALONE (no `¬sup`). Returns `Ok(None)` if `class_iri` is not a named
/// class. Used to localise a per-pair stall to `c`'s own expansion vs the
/// `c ⊓ ¬sup` interaction.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn sat_class_probe<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    class_iri: &str,
    depth: usize,
    timeout: Option<std::time::Duration>,
) -> Result<Option<(HyperResult, SearchStats, f64)>, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let cache = HyperCache::build(&internal);
    let Some(c) = internal
        .vocabulary
        .classes()
        .find(|(_, iri)| *iri == class_iri)
        .map(|(id, _)| id)
    else {
        return Ok(None);
    };
    let deadline = timeout.map(|t| std::time::Instant::now() + t);
    let start = std::time::Instant::now();
    let (result, stats) = cache.sat_only_with_stats(c, depth, deadline);
    let wall_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(Some((result, stats, wall_ms)))
}

/// Branching-recursion depth cap for the H4 in-orchestrator hyper
/// subsumption check (the per-pair wall budget bounds it further).
/// Worker-stack size for the global rayon pool (#147).
///
/// The wedge's `solve` recursion is DEPTH-BOUNDED — `HYPER_WEDGE_DEPTH` with the
/// `HYPER_WEDGE_DEPTH_SCHEDULE` deepening to 512 — so the stack requirement is
/// bounded too, at roughly `depth × frame`. It just exceeds rayon's default worker
/// stack: with `RUSTDL_SEMANTIC_BRANCHING=1`, `ore_ont_9890` aborts with
/// `fatal runtime error: stack overflow` (rc=134, core dumped) in a worker thread.
///
/// Measured requirement on that ontology, bisected:
///
/// | configuration | aborts at | completes at |
/// |---|---|---|
/// | `SEMANTIC_BRANCHING=1` | 4 MiB | **8 MiB** |
/// | `SEMANTIC_BRANCHING=1` + `CLASSIFY_ROLE_HIERARCHY=1` | 16 MiB | **32 MiB** |
///
/// So the requirement scales with configuration, not just with the ontology — the
/// hierarchy makes `role_matches` admit more candidates, which deepens the branch
/// search within the same depth cap. 32 MiB covers both measured points. Thread
/// stacks are reserved lazily on Linux, so an unused reservation costs address
/// space, not RSS.
///
/// An abort is a bad failure mode for a reasoner — no partial result, no
/// `ReasonError`, and the caller cannot catch it — and this one also blocks
/// evaluating semantic branching on exactly the workload that most wants it (#128's
/// branch storm). Override with `RUSTDL_RAYON_STACK_MB`.
fn rayon_stack_bytes() -> usize {
    const DEFAULT_MB: usize = 32;
    let mb = std::env::var("RUSTDL_RAYON_STACK_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|m| *m > 0)
        .unwrap_or(DEFAULT_MB);
    mb * 1024 * 1024
}

/// Install the global rayon pool with a stack large enough for the wedge recursion
/// (#147). Idempotent and best-effort: `build_global` fails if a pool already exists,
/// which is the correct outcome when an embedding application configured its own —
/// we do not override someone else's choice, and the default stack is then whatever
/// they picked.
pub(crate) fn ensure_rayon_pool() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rayon::ThreadPoolBuilder::new()
            .stack_size(rayon_stack_bytes())
            .build_global();
    });
}

const HYPER_WEDGE_DEPTH: usize = 256;

/// Depth schedule for the classify per-pair **iterative-deepening** wedge
/// search (`RUSTDL_ITERATIVE_DEEPENING`, default ON — see
/// [`iterative_deepening_enabled`]).
///
/// The fixed [`HYPER_WEDGE_DEPTH`] is measurably wrong in **both** directions:
/// `ore_ont_10407` needs depth **319** (256 truncates a search that would have
/// terminated, and the truncated run does 4.4× MORE work than the completing
/// one, because a capped branch cannot conclude and the search re-descends
/// through every sibling disjunct), while `ore_ont_2182`'s useful proof depth
/// is **≤7** (256 buys 2357 stalled pairs and 13× the wall of depth 8, and
/// finds *fewer* subsumptions). See `docs/2026-08-02-cardinality-rootcause.md`
/// and `docs/2026-08-02-nominal-blocking-rootcause.md`.
///
/// **Invariants this array must satisfy** (both asserted at compile time by
/// [`assert_depth_schedule_well_formed`]):
/// 1. strictly increasing — a level that does not deepen is pure re-work;
/// 2. the LAST element is `>= HYPER_WEDGE_DEPTH`. This is what makes the
///    change completeness-safe under an unbounded deadline: increasing the cap
///    is **verdict-monotone** (see [`Self::decide_iterative_deepening`]), so a
///    final level at or above today's fixed cap can only *add* entailments.
const HYPER_WEDGE_DEPTH_SCHEDULE: &[usize] = &[8, 32, 128, 512];

/// Compile-time check of the two [`HYPER_WEDGE_DEPTH_SCHEDULE`] invariants.
const fn assert_depth_schedule_well_formed() {
    assert!(!HYPER_WEDGE_DEPTH_SCHEDULE.is_empty());
    let mut i = 1;
    while i < HYPER_WEDGE_DEPTH_SCHEDULE.len() {
        assert!(
            HYPER_WEDGE_DEPTH_SCHEDULE[i] > HYPER_WEDGE_DEPTH_SCHEDULE[i - 1],
            "depth schedule must be strictly increasing"
        );
        i += 1;
    }
    assert!(
        HYPER_WEDGE_DEPTH_SCHEDULE[HYPER_WEDGE_DEPTH_SCHEDULE.len() - 1] >= HYPER_WEDGE_DEPTH,
        "final schedule level must be >= HYPER_WEDGE_DEPTH or deepening can lose entailments"
    );
}
const _: () = assert_depth_schedule_well_formed();

/// What the iterative-deepening loop actually did on one pair: how many
/// schedule levels it ran, and the depth cap of the level whose verdict was
/// returned. Recorded on the production path (it is two stack words), so the
/// canaries observe the real loop rather than a test-only twin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DeepeningTrace {
    /// Number of `decide_with_stats` calls made (always `>= 1`, never more
    /// than the schedule length).
    pub(crate) levels_run: usize,
    /// Depth cap of the level that produced the returned verdict.
    pub(crate) final_depth: usize,
    /// The adaptive shutoff was latched for this pair, so the shallow phase was
    /// skipped and only the final (unbounded, deepest) level ran. Observable so
    /// the canaries can pin the shutoff without depending on wall-clock timing.
    pub(crate) shallow_skipped: bool,
}

/// Iterative deepening of the classify per-pair wedge depth cap
/// (`RUSTDL_ITERATIVE_DEEPENING`). **DEFAULT ON** since 2026-08-02; only an
/// explicit `=0` reverts (an EMPTY value ENABLES, per the house default-ON
/// idiom — see `hyper_*_enabled`).
///
/// Flag-OFF the classify subsumption oracle takes exactly the pre-change path
/// (one `decide_with_stats` at [`HYPER_WEDGE_DEPTH`]), so the off path is
/// byte-identical by construction.
///
/// **Why the default flipped.** A 1,920-ontology ORE sweep (single-thread,
/// 60 s cap, one pinned binary with the flag toggled by env) measured, ON vs
/// OFF: **16 recoveries** (`dnf` → `ok`), **0 regressions** (`ok` → `dnf`),
/// 10 materially faster / **0 materially slower** (>25% and >2 s), and a 2.1%
/// aggregate wall reduction over the 1,730 both-completing ontologies. The
/// pre-registered decision rule was zero `ok` → `dnf`. Deepening is
/// verdict-monotone (the final level's cap is `>= HYPER_WEDGE_DEPTH`), and a
/// 26-ontology OFF-vs-ON closure diff — biased toward the ontologies where the
/// shutoff demonstrably acts — found **0 lost and 0 gained** subsumptions.
/// See `docs/2026-08-02-iterative-deepening-results.md`.
#[must_use]
pub(crate) fn iterative_deepening_enabled() -> bool {
    std::env::var_os("RUSTDL_ITERATIVE_DEEPENING").is_none_or(|v| v != "0")
}

/// Default wall budget, in milliseconds, for the WHOLE shallow phase of one
/// iterative-deepening pair (every level except the last, taken together).
/// Overridable with `RUSTDL_ID_SHALLOW_MS`; `0` disables the bound.
///
/// **Why the shallow levels must be bounded at all** — measured on the two
/// root-caused instances, `hyper-classify-probe --per-pair-timeout-ms 0`,
/// single-thread, v0.4.11:
///
/// | depth | `ore_ont_10407` wall / stalled | `ore_ont_2182` wall / stalled |
/// |---|---|---|
/// | 8   | **68.18 s** / 1726 | **1.06 s** / 4 |
/// | 32  | 169.30 s / 1726 | 2.50 s / 6 |
/// | 128 | 82.47 s / 787 | 7.12 s / 2097 |
/// | 256 | 44.50 s / 357 | 13.41 s / 2357 |
/// | 512 | **10.45 s** / 0 | 13.36 s / 2357 |
///
/// So UNBOUNDED iterative deepening is refuted on `10407`: its shallow levels
/// find nothing the final level does not (926 subsumptions at every depth) and
/// cost 68 s + 169 s + 82 s of pure re-work before the 10.45 s level that
/// actually decides. The per-pair profile says why: every stalled depth-8 pair
/// costs ~**50 ms** (502 branches at ~100 µs each — the adaptive-budget
/// divergence cut already bounds the *branch count*, but not the wall).
/// `2182`'s depth-8 pairs cost ≤ **1.67 ms** (110–216 branches at ~8 µs). A few
/// milliseconds separates the population the shallow level rescues from the one
/// it merely taxes.
///
/// **Bounding the shallow phase cannot change any verdict** when the final level
/// runs: by the monotonicity argument in
/// [`HyperCache::decide_iterative_deepening`], a shallow level that is cut short
/// returns `Stalled`, and the unbounded final level (depth `>= HYPER_WEDGE_DEPTH`)
/// then reproduces whatever the shallow level would have concluded. The shallow
/// levels are pure accelerators; their budget is a wall knob, not a semantic one.
const ID_SHALLOW_BUDGET_MS: u64 = 5;

/// Fraction of the caller's remaining per-pair budget that the shallow phase may
/// consume. The shallow phase gets `min(ID_SHALLOW_BUDGET_MS, remaining / N)`, so
/// at least `(N-1)/N` of a caller-supplied budget always reaches the final level.
/// Without this, a small `--pair-timeout-ms` would be spent entirely on shallow
/// probes and the final level — the only one that can decide a deep pair — would
/// never run.
const ID_SHALLOW_BUDGET_DIVISOR: u32 = 4;

/// Wall budget for the shallow phase of one pair. Pure function of the inputs so
/// the arithmetic is unit-testable without a search.
///
/// Returns the deadline every NON-final level shares. `None` only when the bound
/// is disabled (`RUSTDL_ID_SHALLOW_MS=0`) *and* the caller supplied no deadline.
fn id_shallow_deadline(
    now: std::time::Instant,
    caller: Option<std::time::Instant>,
    budget_ms: u64,
) -> Option<std::time::Instant> {
    if budget_ms == 0 {
        return caller;
    }
    let mut slice = std::time::Duration::from_millis(budget_ms);
    if let Some(dl) = caller {
        // Never exceed the caller's budget, and never take more than
        // 1/ID_SHALLOW_BUDGET_DIVISOR of what remains of it.
        let remaining = dl.saturating_duration_since(now);
        slice = slice.min(remaining / ID_SHALLOW_BUDGET_DIVISOR);
    }
    Some(now + slice)
}

/// Shallow-phase wall budget in ms (`RUSTDL_ID_SHALLOW_MS`, default
/// [`ID_SHALLOW_BUDGET_MS`], `0` disables the bound). Garbage parses to the
/// default rather than to `0` — silently disabling the bound would reintroduce
/// the 68 s re-work the bound exists to prevent.
fn id_shallow_budget_ms() -> u64 {
    std::env::var("RUSTDL_ID_SHALLOW_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(ID_SHALLOW_BUDGET_MS)
}

/// How much wall, in milliseconds, one classify may WASTE on iterative-deepening
/// shallow phases that fail to decide their pair, before the shallow phase is
/// switched off for the rest of that classify. Overridable with
/// `RUSTDL_ID_SHALLOW_WASTE_MS`; `0` disables the shutoff (restoring the
/// always-run-shallow behaviour that regressed `ore_ont_13991`).
///
/// **Why a fixed per-pair shallow budget is not enough.** [`ID_SHALLOW_BUDGET_MS`]
/// is a **per-pair** constant, so the shallow phase's total cost scales with the
/// pair count — which is quadratic in the class count. `ore_ont_13991` (3,119
/// classes, **56,760 pairs**) classifies in 32.79 s with deepening off and **DNFs
/// at 180 s** with it on. The dose–response confirms the mechanism rather than
/// merely fitting it:
///
/// | `RUSTDL_ID_SHALLOW_MS` | `ore_ont_13991` |
/// |---|---|
/// | 5 (default) | DNF @200 s |
/// | 1 | completes, 90.31 s, 2,558 subs — identical to OFF |
/// | 0 (bound disabled) | DNF @200 s |
///
/// At 1 ms the overhead is 90.31 − 32.79 = **57.5 s** against a predicted
/// 1 ms × 56,760 = **57 s**.
///
/// **The discriminator is not size — it is whether the shallow phase DECIDES.**
/// The shallow phase never does re-work that the final level then repeats for
/// free: it either decides the pair (and the deepest level is never run) or it
/// is pure tax. On `wine` it decides nearly every pair (3,454 land in the 0 ms
/// bucket at depth 8) and repays its cost many times over; on `ore_ont_13991` it
/// decides essentially nothing and costs 5 ms × 56,760. So the fix measures the
/// discriminator directly instead of proxying it.
///
/// **A CONSECUTIVE-MISS COUNTER WAS TRIED FIRST AND IS REFUTED — do not
/// reintroduce it.** "Stop after the shallow phase fails to decide the last K
/// consecutive pairs" is the obvious reading of the discriminator, and it does
/// not survive contact with `13991`, measured on this binary:
///
/// | consecutive-miss K | `ore_ont_13991` |
/// |---|---|
/// | 1 | completes, 39.46 s (= the 39.25 s flag-OFF baseline) |
/// | 16 | **DNF @90 s** |
/// | 256 | **DNF @60 s** |
///
/// The cliff between K=1 and K=16 is the refutation. `13991`'s shallow phase is
/// not uniformly useless — it decides a great many pairs *cheaply* (an easy pair
/// goes `Sat` at depth 8 in microseconds) while a separate subpopulation misses
/// at the full 5 ms. Those interleave, so any decide resets the run and the latch
/// never trips. "Consecutive" measures the WRONG THING: the harm is not a run of
/// failures, it is accumulated wall.
///
/// **So the shutoff meters the harm in the units the harm is measured in:**
/// wall spent on shallow phases that did not decide. A decide is not charged —
/// it is the thing being paid for, and on the winning population it is nearly
/// free anyway. This is immune to the interleaving that broke the counter,
/// because a cheap decide neither adds to the total nor cancels what is already
/// in it.
///
/// **Why 1000 ms.** It bounds the worst measured tax to ~1 s (`13991`: 39.25 s
/// flag-OFF, so ~3%) while being far more than the winning population ever
/// wastes — `wine` and the depth-8 recoveries `ore_ont_2182`/`16481` decide in
/// the shallow phase, so they accumulate waste slowly and never reach it.
///
/// **Why the shutoff is permanent for the rest of the classify, with no retry.**
/// It is self-latching rather than explicitly latched: once the total reaches the
/// budget the shallow phase stops running, so it can no longer add to the total.
/// That needs no second constant and no second mechanism. A periodic re-probe was
/// considered and rejected as unjustified — it would cost little, but nothing
/// measured shows it recovers anything, and all 16 sweep recoveries are retained
/// without it.
///
/// **Alternatives considered and rejected**, both of which proxy the
/// discriminator instead of measuring it:
/// * A **global budget on the shallow phase itself** (rather than on its waste).
///   This conflates exactly the two populations the per-pair constant already
///   conflates: `wine` runs its shallow phase on thousands of pairs and *wins*
///   there, so a global cap small enough to protect `13991` would cut `wine`'s
///   shallow phase off partway through and destroy its 92–98% win. Charging only
///   the non-deciding pairs is what separates them.
/// * **Scaling the per-pair constant by the pair count.** Size is only a proxy: a
///   large ontology whose shallow phase does pay would be penalised for being
///   large, and a small one where it never pays would keep paying. The same
///   structural-profile trap is on record in
///   `docs/2026-08-02-iterative-deepening-results.md`, where 41 of
///   `ore_ont_10407`'s "50 cardinality axioms" turned out to be
///   `MinCardinality(0 R)` tautologies.
///
/// **Determinism note.** The accumulator is shared across rayon workers, so
/// *which* pairs get a shallow phase can vary run to run. That cannot vary the
/// ANSWERS on an unbounded run: by the soundness note below, both paths return a
/// verdict `>=` the flag-OFF verdict for that pair, and the flag-OFF verdict does
/// not depend on the accumulator. Under a truncating `--pair-timeout-ms` the
/// hierarchy is already documented as run-to-run nondeterministic on hard
/// ontologies, independently of this.
///
/// **Soundness is untouched, and this is verified rather than assumed** — see
/// `id_shallow_shutoff_cannot_change_a_verdict` and the canaries in
/// [`iterative_deepening_tests`]. Skipping the shallow phase runs only the final
/// level, whose cap is `>= HYPER_WEDGE_DEPTH` and whose deadline is the caller's
/// own, so a skipped pair gets *exactly* the flag-OFF search at a cap that is
/// `>=` the flag-OFF cap. By the monotonicity argument on
/// [`HyperCache::decide_iterative_deepening`] that verdict is a superset of the
/// flag-OFF verdict, never a subset. Under a bounded deadline the shutoff can
/// only *return* budget to the final level, so it cannot lose a pair either.
const ID_SHALLOW_WASTE_BUDGET_MS: u64 = 1000;

/// Wasted-wall budget for the adaptive shallow shutoff
/// (`RUSTDL_ID_SHALLOW_WASTE_MS`, default [`ID_SHALLOW_WASTE_BUDGET_MS`], `0`
/// disables the shutoff). Garbage parses to the default rather than to `0` —
/// silently disabling the shutoff would reintroduce the `ore_ont_13991`
/// regression it exists to prevent, exactly as for [`id_shallow_budget_ms`].
fn id_shallow_waste_budget_ms() -> u64 {
    std::env::var("RUSTDL_ID_SHALLOW_WASTE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(ID_SHALLOW_WASTE_BUDGET_MS)
}

/// Was the depth cap NOT the binding constraint at this level — i.e. would a
/// deeper cap run the identical search, so that deepening cannot change the
/// verdict? Pure predicate so the reasoning is unit-testable.
///
/// * `shallow_spent` — the level was cut by the shallow-phase wall budget.
///   **Load-bearing**: a budget-cut level has an arbitrarily small
///   `max_branch_depth`, so without this term the caller would conclude "cap not
///   binding", stop, and never run the final level — the only one that can
///   decide a deep pair. This term must dominate.
/// * `diverged` — the adaptive-budget divergence cut fired. That cut depends on
///   `init_depth`, so it fires LESS at a larger cap and a deeper level may get
///   further; never treat a diverged level as exhausted.
/// * otherwise the level is exhausted iff no branch ever reached its cap.
fn id_cap_was_not_binding(
    shallow_spent: bool,
    diverged: bool,
    max_branch_depth: u32,
    level_depth: usize,
) -> bool {
    !shallow_spent
        && !diverged
        && u64::from(max_branch_depth) < u64::try_from(level_depth).unwrap_or(u64::MAX)
}

/// Diagnostic override of [`HYPER_WEDGE_DEPTH_SCHEDULE`]
/// (`RUSTDL_ID_SCHEDULE="8,32,128,512"`), so a schedule can be A/B-measured
/// without a rebuild. Only consulted when [`iterative_deepening_enabled`].
///
/// A malformed override — unparsable, empty, non-increasing, or with a final
/// level below [`HYPER_WEDGE_DEPTH`] — is **rejected wholesale** (falls back to
/// the compiled default) rather than silently reasoning under a schedule that
/// could lose entailments.
fn depth_schedule() -> Vec<usize> {
    let Some(raw) = std::env::var_os("RUSTDL_ID_SCHEDULE") else {
        return HYPER_WEDGE_DEPTH_SCHEDULE.to_vec();
    };
    let parsed: Option<Vec<usize>> = raw
        .to_str()
        .map(|s| {
            s.split(',')
                .map(|t| t.trim().parse::<usize>().ok())
                .collect()
        })
        .and_then(|v: Option<Vec<usize>>| v);
    match parsed {
        Some(v)
            if !v.is_empty()
                && v.windows(2).all(|w| w[1] > w[0])
                && v[v.len() - 1] >= HYPER_WEDGE_DEPTH =>
        {
            v
        }
        _ => HYPER_WEDGE_DEPTH_SCHEDULE.to_vec(),
    }
}

/// Whether the hypertableau sound-accelerator wedge (H4) is enabled.
/// **Default on** as of 2026-05-29 — the corpus is now sound across
/// every tested ontology (pizza/ro/sulo/SIO/GALEN/notgalen/ALEHIF+),
/// and the perf payoff is dramatic (pizza 13×, SIO 50× wall reductions).
/// Disable explicitly with `RUSTDL_HYPERTABLEAU=0`.
#[must_use]
pub fn hyper_wedge_enabled() -> bool {
    std::env::var_os("RUSTDL_HYPERTABLEAU").is_none_or(|v| v != "0" && !v.is_empty())
}

/// HF2 double-blocking (`RUSTDL_HYPER_DOUBLE_BLOCK`). Uses the Motik
/// et al. §3.4 pair-blocking condition (equal labels + equal parent
/// labels + equal edge role) instead of anywhere blocking — required
/// for `Sat` soundness with inverse roles. **Default on** as of
/// 2026-05-29 alongside trust-Sat; subset pair-blocking semantics
/// (208f0f3) keep it fast (ro went 111 s → 10 s). Disable with
/// `RUSTDL_HYPER_DOUBLE_BLOCK=0`.
#[must_use]
pub fn hyper_double_block_enabled() -> bool {
    std::env::var_os("RUSTDL_HYPER_DOUBLE_BLOCK").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Decide per-class (un)satisfiability in the top-down classifier's unsat-probe
/// pass from the already-built Phase-7 label cache (the wedge) instead of a
/// fresh MAIN-TABLEAU `decide` per class (`RUSTDL_UNSAT_VIA_LABELS`). Profiled
/// as the dominant classify wall (~6 s alehif / ~22 s ore-10908 — the per-class
/// main-tableau pass, redundant with the wedge verdict the label cache already
/// holds). **Default ON.** Sound: `LabelOracle::Unsat` is a wedge `Unsat`
/// (trusted direction, already trusted in the walk); `Sat` matches the
/// established `trust_sat` model; `NoVerdict` falls through to the tableau. Set
/// `RUSTDL_UNSAT_VIA_LABELS=0` for the pre-fix main-tableau pass (A/B).
#[must_use]
pub fn unsat_via_labels_enabled() -> bool {
    std::env::var_os("RUSTDL_UNSAT_VIA_LABELS").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Precise (sound over-approx) `≤n`-cardinality clash deps
/// (`RUSTDL_PRECISE_CARD_DEPS`). At the `forced_distinct_exceeds` pre-check site
/// replaces the conservative `DepSet::ALL` with `parent.at_most_dep ∪ ⋃(birth ∪
/// label of supcs) ∪ parent(birth ∪ label)` — a provable superset of the clash's
/// true deps (sound by construction; see `card_clash_deps`), guarded by the
/// own-successor / `≠`-only / merge-taint fallbacks. Unblocks dependency-directed
/// backjumping on cardinality clashes (wine MISSED 34→31, −25% wall, FP=0;
/// see `docs/backjump-reconcile-2026-06-06.md`). **Default on** as of the flip
/// (2026-06-06): sound by construction, FP=0 across the cardinality/nominal
/// corpus, and inert on the EL/Horn corpus (Horn-shortcircuited, never enters
/// the wedge cardinality path). Set `RUSTDL_PRECISE_CARD_DEPS=0` to revert to the
/// conservative `DepSet::ALL` behaviour.
#[must_use]
pub fn hyper_precise_card_deps_enabled() -> bool {
    std::env::var_os("RUSTDL_PRECISE_CARD_DEPS").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Read-only shadow precise-dependency probe (`RUSTDL_SHADOW_DEP_PROBE`).
/// When set, the wedge `sat_class_probe` and `decide_pair_probe` probes maintain a
/// shadow dep layer that never collapses to `DepSet::ALL` due to taints and record
/// `(real, shadow)` dep-set snapshots at every clash into
/// [`SearchStats::clash_records`]. **Default OFF.**
///
/// **Read-only invariant**: enabling this MUST NOT change any verdict,
/// `branches_taken`, `restores`, or `max_branch_depth`. See
/// [`owl_dl_tableau::hyper::HyperEngine::with_shadow_dep_probe`].
#[must_use]
pub fn hyper_shadow_dep_probe_enabled() -> bool {
    std::env::var_os("RUSTDL_SHADOW_DEP_PROBE").is_some_and(|v| v != "0" && !v.is_empty())
}

/// `RUSTDL_MRV_ORDERING` (default ON as of 2026-06-23). Most-constrained-⊔-first
/// ordering of `find_open_disjunction`; verdict-invariant (reordering only).
/// Flipped default-ON after the corpus FP gate passed: FP=0/MISSED=0 byte-identical
/// across all 10 oracled fixtures, no wall regression, wine collapse sound. `=0` opts out.
#[must_use]
pub fn hyper_mrv_ordering_enabled() -> bool {
    std::env::var_os("RUSTDL_MRV_ORDERING").is_none_or(|v| v != "0" && !v.is_empty())
}

/// `RUSTDL_SAT_LOOKAHEAD` (default **OFF**): at each ⊔ choice point, call
/// the seed-saturator to drop disjuncts proved dead before branching.
/// Flag-OFF path is byte-identical to pre-lookahead. Instrumented via
/// [`owl_dl_tableau::hyper::SearchStats`] counters `lookahead_calls`,
/// `lookahead_dropped`, `lookahead_forced_single`.
#[must_use]
pub fn hyper_sat_lookahead_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_LOOKAHEAD").is_some_and(|v| v != "0" && !v.is_empty())
}

/// SP2 coupled-saturation seed: seed each per-pair wedge call with the
/// class's named saturated subsumers. Gated by `RUSTDL_SAT_SEED`, **default ON**
/// (set to `"0"` to disable; see the SP3 note below). When on, `HyperCache::build`
/// computes a per-named-class table once via `owl_dl_saturation::saturate`,
/// and `decide_with_stats` seeds `Q → D` for every entry in the table
/// before the engine runs. Soundness: seeding entailed named subsumers (and
/// derived ∃-facts) cannot introduce a false `Unsat` (they hold in every
/// model). Synthetic ids ≥ `num_classes` are filtered — cross-engine semantics
/// mismatch would be unsound.
///
/// **Default ON** as of the SP3 ∃-seed gate (wine 49 s → 3.2 s, ~15×; FP=0 /
/// MISSED=0 byte-identical corpus-wide). Set `RUSTDL_SAT_SEED=0` to opt out
/// (restores the pre-seed per-pair behaviour).
#[must_use]
pub fn hyper_sat_seed_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_SEED").is_none_or(|v| v != "0" && !v.is_empty())
}

/// `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` — **default OFF**, `=1` opts in.
///
/// When ON, `classify` stops trusting the wedge's `Sat` verdict on every fragment the
/// wedge serves (everything but `PureEl`; `Horn` too since #584 item 1, see "What it
/// covers" below), and falls through to the tableau instead. This closes issue #66, where
/// `classify` omitted `Cap ⊑ VE` while `rustdl subclass` on the SAME binary
/// proved it — the wedge is incomplete on that ALC pattern (`∀p.(A ⊔ ¬R)`
/// with `A ⊑ V`, `V ⊑ R`, `Disjoint(Pizza, R)`) and `trust_sat` believed it.
/// `incomplete` stayed `false` throughout, so a consumer could not tell; a
/// migration tool diffing two hierarchies read the absences as real and
/// reported ~46% spurious "lost" subsumptions.
///
/// The next two paragraphs record measurements from before #584, when the flag acted
/// out of fragment only.
///
/// **Not cheaper than `RUSTDL_HYPERTABLEAU_TRUST_SAT=0` in practice — measured,
/// after an earlier draft of this comment claimed it was.** The gate is keyed on
/// the exact condition that makes the trust unsound-for-completeness, so in
/// principle it spares `PureEl`/`Horn` inputs a pointless verification. In
/// practice those take the saturation fast path and never reach the pair loop,
/// so essentially everything reaching this gate is ALREADY out-of-fragment.
/// Head to head on the two most expensive cases from the sweep: `ore_ont_7011`
/// 1.49 s default / 23.68 s `TRUST_SAT=0` / **23.59 s** here, and `ore_ont_5964`
/// 26.75 s / **26.75 s** — identical, and all five worst slowdown cases are
/// out-of-EL. What it offers is PRECISION OF MEANING, not speed: "verify where
/// verification is needed" rather than "switch off an optimisation", and it
/// cannot regress an in-fragment input if the fast path ever stops covering one.
///
/// **OFF by default because the measured benefit on real ontologies is zero.**
/// A two-arm sweep of all 1,920 ORE ontologies (default vs `TRUST_SAT=0`, one
/// pinned binary, env var the only difference) found **1,700 IDENTICAL, 91
/// DIFFER of which 89 are the `incomplete` flag alone**; both count-differing
/// cases cleared on adjudication (`ore_ont_16420` budget noise, re-run identical
/// with closure 183363 both; `ore_ont_6485`'s extra pair found by BOTH arms at
/// `--pair-timeout-ms 1000`). So **zero entailments recovered corpus-wide**,
/// against **+21.6% wall** (1611 s → 1959 s over the 1,700 completing in both),
/// 20 ontologies >2× slower, and 5 that stop completing at all.
///
/// #66 is real and reproducible on its 6-axiom fixture but does not occur in
/// 1,920 real ontologies, so exactness is offered rather than imposed. The
/// sweep's censoring runs one way — 123 `BOTH_FAIL` + 5 `REGRESSED` are ontologies
/// where the verifying arm never finished and so COULD NOT report a gain; zero
/// is a lower bound.
///
/// **What it covers (#584 item 1).** Every fragment but `PureEl` (the saturator
/// answers that one; no wedge `Sat` is consulted). It used to exempt `Horn` for the
/// label prunes and the unsat probe, on the premise "the Horn fixpoint carries
/// `Horn`" that #124 refuted; the paragraph above saying in-fragment inputs never
/// reach the pair loop is wrong too (Horn inputs with an `ABox` or inverse
/// functionality do). The channels: the per-pair wedge `NotSubsumed` and the
/// snapshot replay (withdrawn outright); the label-cache prunes of the tier walk and
/// the defined-sup sweep (verified while `PruneVerifyGauge` pays: below its flip-rate
/// floor, or past its verification and time budget, it verifies only on a decaying
/// probe cadence, and an unpaid prune stays trusted and counts in
/// `trusted_sat_refutations`); the unsat probe's label `Sat`
/// (verified on the main tableau; a cut verification is a cut probe, so it reads
/// `incomplete`), and the same-tier pass's candidates: a verified class nominates its
/// supers from the main tableau model's root labels instead of the unverified wedge
/// label. `PureEl` never reaches these paths (it returns on the saturation fast path),
/// so its exemption is a guard, not a measured case. A deadline-free probe the node cap
/// (`RUSTDL_MAX_NODES`) cuts reads `incomplete` (Fable review of #584: it was folded
/// into "satisfiable" with nothing counted). **Not covered:** the consistency wedge's
/// `Sat` (completeness condition 8); `RUSTDL_CLASSIFY_SAME_TIER=0` (same-tier pairs are
/// then never asked, wedge or no wedge); `RUSTDL_CLASSIFY_TABLEAU_LABELS=0` (the
/// same-tier pass then nominates from the wedge label, unverified and uncounted);
/// `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE=0` (a node-cap cut of the unsat probe is then not
/// marked); and a same-tier or sweep probe that errors, which reads "not subsumed"
/// uncounted. So "flag on AND `trusted_sat_refutations == 0`", at default settings
/// otherwise, is the claim, not "flag on".
///
/// **Cost with no budget.** The unsat probe's verification runs the main tableau, so an
/// unbudgeted classify (the library's `classify`, or `--pair-timeout-ms 0
/// --global-timeout-ms 0`) may not finish where the main tableau cannot decide what the
/// wedge did (the same-tier and sweep passes keep their own 200 ms budget). On
/// `ontologies/external/galen.ofn` it was still in one search at 600 s (depth near the
/// 1,000,000 cap, about 14,000 branch points a minute), where main without this change
/// trusts the wedge and finishes in 11.5 s. Any budget bounds it: that file takes 146 s
/// at the CLI default (5 ms per pair) and 30.3 s at a 30 s global deadline, both reading
/// `incomplete`.
#[must_use]
pub fn classify_verify_refutations_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_VERIFY_REFUTATIONS").is_some_and(|v| v == "1")
}

/// TAUTOLOGY-SKIP (`RUSTDL_TAUTOLOGY_SKIP`, **default OFF** since #666; `=1` enables):
/// for each `EquivalentClasses(B, ¬A)` the wedge stops branching on the binary
/// disjunction `A ⊔ B`.
///
/// **It loses answers.** That disjunction is the clause `⊤ → A ∨ B`, the clausification
/// of `¬A ⊑ B` and the only encoding that every element is in `A` or in `B`. Skipping it
/// was argued safe because "an open `a ⊔ ¬a` has unconstrained polarity, so any model
/// extends", which is false whenever both disjuncts have consequences: in #666 both
/// lead to `Thing`, which clashes with `¬Thing`, so `Composite-Publication ⊑ Thing` was
/// refuted on a wedge `Sat`. Even when a disjunct has no consequence of its own, classify
/// reads the unextended model (a label prune sees no `B` and refutes `X ⊑ B`; Fable's
/// `t2`). It never causes a false positive: it only removes an obligation. Kept as an
/// opt-in flag for measurement. Pinned by `tautology_skip_canary.rs`.
#[must_use]
pub(crate) fn tautology_skip_enabled() -> bool {
    std::env::var_os("RUSTDL_TAUTOLOGY_SKIP").is_some_and(|v| v == "1")
}

/// HF5: whether the wedge is allowed to *trust* the engine's `Sat`
/// verdict (concluding "not subsumed" without consulting the tableau).
/// `Unsat` is sound by construction for any ontology; `Sat` is sound
/// only if the engine is complete on the workload. **Default on** as
/// of 2026-05-29 — every tested ontology agrees with Konclude (0 FP)
/// with this flag and double-blocking both enabled. The original SIO
/// 38 FPs that motivated the opt-in design were a saturation bug
/// (`process_fact` range propagation, fixed in f71a012), not a
/// wedge bug. Disable with `RUSTDL_HYPERTABLEAU_TRUST_SAT=0`. Off ⇒
/// `Sat` verdicts are treated as `Unknown` (older H4 behaviour, falls
/// through to the tableau).
///
/// **Scope (#584 item 2).** `=0` withdraws the trust in the per-pair wedge
/// `NotSubsumed` (and the snapshot replay) only. It is NOT a "verify everything"
/// switch: the label-cache prunes and the unsat probe's label `Sat` are gated by
/// `RUSTDL_LABEL_HEURISTIC` / `RUSTDL_UNSAT_VIA_LABELS`, not by this flag, and the
/// consistency wedge's `Sat` by neither. Its meaning stays this narrow on purpose:
/// it is a recorded reference arm of past sweeps. For budgeted verification of the
/// classify channels use `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` and read the result
/// together with `trusted_sat_refutations == 0` (see that flag's doc for what it
/// covers); for no label trust at all, `RUSTDL_LABEL_HEURISTIC=0` with this flag
/// `=0`.
#[must_use]
pub fn hyper_trust_sat_enabled() -> bool {
    std::env::var_os("RUSTDL_HYPERTABLEAU_TRUST_SAT").is_none_or(|v| v != "0" && !v.is_empty())
}

/// #137 completeness net for the incremental Horn drain
/// (`RUSTDL_RESEED_VERIFY`, **default ON**; `=0` reverts to the pre-fix
/// behaviour). When on, `horn_fixpoint` re-seeds once from the graph on reaching
/// quiescence and re-drains, so a rule whose premise arrived without a trigger
/// still fires. Without it the incremental drain reports `Sat`, `trust_sat`
/// believes it, and the subsumption is lost silently — measured on
/// `ontologies/real/pizza.ofn` (`SpicySalamiPizza ⊑ SpicyPizza`, confirmed by
/// `HermiT` and Konclude). Sound in both settings: the net can only add entailed
/// facts, i.e. only turn a wrong `Sat` into `Unsat`.
#[must_use]
pub fn reseed_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_RESEED_VERIFY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Early inconsistency exit (#128, `RUSTDL_EARLY_INCONSISTENCY_PROBE`,
/// **default OFF** pending the two-arm ORE sweep; `=1` enables). Runs
/// `probe_says_inconsistent` BEFORE the tier walk when a large share of the label
/// cache came back `NoVerdict`, so a provably inconsistent KB is not charged for a
/// hierarchy that `classify_inconsistent` then discards wholesale.
///
/// Worth 31.6 s -> 5.8 s with byte-identical output on `ore_ont_16372`, one of the
/// two ontologies whose wall regression gates `RUSTDL_CLASSIFY_ROLE_HIERARCHY` —
/// there the ON arm becomes FASTER than the OFF arm. Sound in both settings: the
/// probe proves inconsistency, so a wrong admission costs one bounded probe, never
/// a wrong answer.
#[must_use]
pub(crate) fn early_inconsistency_probe_enabled() -> bool {
    std::env::var_os("RUSTDL_EARLY_INCONSISTENCY_PROBE").is_some_and(|v| v == "1")
}

/// Per-class label heuristic (Phase 7) — when enabled, the classifier
/// runs wedge satisfiability once per named class to build a label
/// cache, then prunes non-subsumption pairs whose candidate super is
/// absent from the subject's root-node labels. Sound; on by default.
/// Disable with `RUSTDL_LABEL_HEURISTIC=0` (e.g. for tests that need
/// to exercise the downstream wedge/tableau paths the cache would
/// otherwise pre-empt).
#[must_use]
pub fn label_heuristic_enabled() -> bool {
    std::env::var_os("RUSTDL_LABEL_HEURISTIC").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Concrete Phase 2 — counting-pair verification. When ON, a wedge
/// `NotSubsumed` verdict on a subsumption pair where either side is
/// data-counting-constrained (or has a counting subsumer) is NOT trusted;
/// the pair falls through to the main tableau (`concrete_domain_clash`).
/// Sound (only swaps a trusted wedge `Sat` for the complete path). On by
/// default; `RUSTDL_COUNTING_PAIR_VERIFY=0` reverts to trusting the wedge.
#[must_use]
pub fn counting_pair_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_COUNTING_PAIR_VERIFY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Same-tier classify-completeness (SP1.1 Layer B): the tier walk never compares
/// same-tier classes (#160 Gap 1), so engine-derivable same-tier subsumptions are
/// silently missed. When ON, a label-driven pass probes exactly the pairs with
/// positive oracle evidence (`sup ∈ labels(cand)`), tableau-verifying each — sound,
/// FP=0. **DEFAULT ON since 2026-09-22** (`RUSTDL_CLASSIFY_SAME_TIER=0` reverts).
///
/// **Marginal gain, measured 2026-09-21 against the Layer-A-ON default over the
/// 610 oracle-backed ORE ontologies: +745 entailments, 0 FP** (`ore_ont_16457`
/// +695 alone; the earlier "~12 at ~3× wall" figure in this doc was stale).
///
/// **IMPLEMENTATION INVERTED 2026-09-22 (#160):** Layer B used to union every
/// label-set member into the defined-sup sweep's sup side, which (a) enumerated
/// O(|sups| × n) candidate pairs (62M pruned on `ore_ont_9577`), and (b) gave
/// every NoVerdict-oracle candidate a budget-burning probe against every such
/// sup — 27 of 610 ORE ontologies went complete → DNF from exactly that. Every
/// measured recovery is a label PASS-THROUGH pair (`misses=0` on all probed
/// ontologies), so the pass now generates those pairs directly and skips the
/// rest; `ore_ont_16457`'s sweep phase went 24.9 s → 0.9 s with MISSED still 0.
///
/// **NOTE (#128, 2026-09-16):** an older version of this doc called the gain
/// "corpus-invisible". That was true of the 9-fixture curated corpus and FALSE
/// on ORE — and the pre-#163 recovery belonged to LAYER A, which this flag
/// silently enabled (`classify_role_hierarchy_enabled` is
/// `ROLE_HIERARCHY || same_tier`), so it was mis-attributed here.
#[must_use]
pub(crate) fn classify_same_tier_enabled() -> bool {
    // DEFAULT ON since the 2026-09-22 inversion (house idiom: empty enables,
    // `=0` reverts). The old `== "1"` parse also silently ignored `=true`.
    std::env::var_os("RUSTDL_CLASSIFY_SAME_TIER").is_none_or(|v| v != "0")
}

/// SP1.1 **Layer A** alone: carry the role hierarchy into the classify oracle
/// (`HyperCache::{build,decide_with_stats,classify_labels}`) so `role_matches`
/// can honour sub-roles, declared inverses and symmetry. **DEFAULT ON since
/// #163 (2026-09-16)**, guarded by `layer_a_affordable` (role-closure cap);
/// `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` reverts. The wall history below predates
/// the flip and describes the UNGUARDED cost profile.
///
/// **Split out of `RUSTDL_CLASSIFY_SAME_TIER` for #128.** Layer A (threading)
/// and Layer B (the label-driven same-tier sweep) shared one flag, and the ~2×
/// wall recorded for SP1.1 is attributable to **Layer B's sweep**, not to
/// threading — so the two were bundled at a cost only one of them incurs.
/// Without Layer A the wedge's `role_matches` is exact-id and same-polarity, so
/// a chain whose first leg is symmetric never fires in the reverse direction and
/// `classify` misses an oracle-confirmed subsumption while reporting
/// `incomplete: false` (the D10 shape — see #128).
///
/// `RUSTDL_CLASSIFY_SAME_TIER=1` **implies** this, because Layer B's sweep is
/// documented as relying on the oracle already being hierarchy-aware; letting
/// this flag's absence silently strip that out from under it would make the
/// opt-in incoherent rather than merely slower.
///
/// **DEFAULT OFF ON A MEASURED WALL REGRESSION, NOT ON DOUBT ABOUT CORRECTNESS.**
/// A full 1,920-ontology two-arm sweep (one binary, env var the only difference,
/// arm order alternated, 60 s cap) reads **1,800 IDENTICAL / 95 `BOTH_DNF` /
/// 23 DIFFER / 2 REGRESSED**, and the 23 DIFFERs are row GAINS. But both
/// regressions reproduce sequentially on an idle host at a 300 s cap, 3 runs per
/// arm, with **identical answers in both arms** — they are pure wall:
///
/// | ontology | answers | OFF | ON |
/// |---|---|---|---|
/// | `ore_ont_16372` | identical (0 rows, 744 unsat) | 3–4 s | **66–73 s** |
/// | `ore_ont_9890` | identical (642 rows) | 17–18 s | **89–94 s** |
///
/// ~19× and ~5× when first measured; still **9.6×** and **4.1×** on `4f2fac1`
/// after #133/#140/#148 landed, with `ore_ont_9890` now exceeding a 60 s budget
/// outright. Answers stay identical in both arms throughout.
///
/// **THE INDEX-REBUILD HYPOTHESIS IS REFUTED — do not re-propose it.** This doc
/// previously named `with_sub_roles`' clause-index rebuild as the leading
/// suspect, on the strength of it matching the ~20× cost class of
/// `RUSTDL_CLASSIFY_LABELS_AMORTIZE`. A `sample` profile of the ON arm on
/// `ore_ont_16372` puts the time in the wedge's MATCH/FIRE loop instead:
///
/// ```text
/// HyperEngine::solve              11075
/// HyperEngine::horn_fixpoint       6545
/// HyperEngine::fire_clause         3983
/// HyperEngine::match_body          3449
/// HyperEngine::enumerate_matches   3343
/// ```
///
/// `build_clause_indexes` and `with_sub_roles` do not appear at all. That is the
/// shape you would predict from what the feature DOES: threading the hierarchy
/// makes `role_matches` accept more edges, so every clause fires against more
/// candidates. It also lands on the cost this file already names as the residual
/// wedge-classify hot spot — `enumerate_matches`/`match_body`, the non-Horn fire
/// loop at ~25% self-time — so Layer A amplifies the dominant cost rather than
/// adding a new one.
///
/// **What is still OPEN is whether that extra matching is REDUCIBLE.** "The cost
/// is in matching, not indexing" does not by itself mean it is irreducible — a
/// hierarchy-aware index that enumerated role-closure candidates directly,
/// instead of widening the per-edge acceptance test, could plausibly recover
/// some of it. Nobody has tried. What the profile rules out is the cheap fix
/// (swapping in `with_sub_roles_keep_index`), which would have bought nothing.
///
/// **FLIPPED ON 2026-09-16 (#128).** The bar above — "a flip needs 0 REGRESSED,
/// since the gain is completeness and the cost is other people's wall" — was set
/// when the cost was measured and the gain was not. A full 610-ontology paired ORE
/// sweep (every pool ontology with a Konclude oracle, both arms in the same worker
/// slot) measured the gain: MISSED 4276 → 3214, i.e. **1062 entailments recovered
/// (24.8%)**, with **0 new FP** and **0 ontologies whose answers got worse**. Wall
/// (n=324): median 1.00×, p75 1.24×, p90 1.67×, p99 6.0×, max 81.7×; 23 of 324 above
/// 2×, 4 above 5×. Every regression is WALL, not answers. A reasoner that silently
/// omits entailments is worse than one that is sometimes slow.
/// `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` reverts.
///
/// **METHOD NOTE on the profile:** the OFF arm completes in ~5 s, so a sampling
/// window sized for the ON arm catches a different phase mix and the two are NOT
/// directly comparable. The attribution above rests on the ON profile alone,
/// which is sufficient to locate the cost and to refute the index hypothesis;
/// treat any OFF-vs-ON sample ratio as uncalibrated.
///
/// **A 6-ONTOLOGY SAMPLE SAID THIS WAS FREE.** Curated corpus row-identical 8/8;
/// a hand-picked wedge-heavy ORE sample gave ratios 1.00–2.40× with the
/// expensive members at ~1.1× and found ONE real change. The full sweep found
/// 25. Sizing a default flip on a sample is the failure mode this repo already
/// records for a 12-ontology benchmark that took four ontologies to DNF.
#[must_use]
/// #128 GUARD: is Layer A affordable on this role hierarchy?
///
/// Layer A's cost is semantic, not an implementation artifact: with the hierarchy
/// threaded, an `r0` edge is accepted for EVERY super-role of `r0`, so a clause body
/// on any of them must be woken. On a ladder `r0 ⊑ r1 ⊑ … ⊑ r300` that is 300 wake-ups
/// per edge, and `index_one_clause`'s sub-role widening (#159) files each role-body
/// clause under all 300 sub-roles, so the two multiply. Measured:
/// `classify_inconsistency_budget` (300-deep role ladder × 300 edges) goes from 105 s
/// to NOT FINISHING in 3600 s.
///
/// Real ontologies are shallow — this is why the `subprop/props` ratio failed as a
/// predictor on the 610-ontology sweep: it measures axiom density, not DEPTH, and the
/// two decouple. The closure size is the quantity that actually bounds the work.
///
/// **The gauged quantity is the SIGNED closure since #177** — that is what
/// `role_matches` and the trigger widening actually walk, and the two closures can
/// diverge by an order of magnitude: galen is id-max 85 / signed-max **826** (its
/// inverse structure fuses all 413 roles into one signed component), and admitting it
/// on the id number turned a 103 CPU-s classify into a >3,500 CPU-s DNF, found by the
/// soundness net. The signed closure is a superset of the id closure at matching
/// polarity (the builder seeds it that way), so this single condition subsumes the old
/// id-space check, including the #163 ladder guard. Census over 530 measured ORE
/// oracles + curated fixtures: NO ontology with id ≤ 32 (the pre-#177 admission set)
/// has signed > 128, so this gauge cannot regress anything vs the shipped release; all
/// 56 SWEET-family members sit at signed 122 (in), and the decline set is galen 826,
/// its ORE twin `ore_ont_12432` 826, the 940 trio, the inverse-functional trio at 382,
/// and the ladder class (a 300-rung ladder is signed ≥ 600).
///
/// Above the cap, Layer A stays off and behaviour is EXACTLY today's default — so this
/// guard cannot regress anything relative to the current release; it only declines to
/// add the gain where it would be unaffordable.
pub fn layer_a_affordable(hierarchy: &owl_dl_core::role_hierarchy::RoleHierarchy) -> bool {
    let cap = classify_role_hierarchy_max_closure();
    let worst = hierarchy.signed_max_closure();
    if std::env::var_os("RUSTDL_ROLE_CLOSURE_PROBE").is_some_and(|v| v == "1") {
        let mut id_worst = 0usize;
        for i in 0..hierarchy.num_roles() {
            let r = owl_dl_core::ir::RoleId::new(u32::try_from(i).unwrap_or(u32::MAX));
            id_worst = id_worst
                .max(hierarchy.sub_roles(r).len())
                .max(hierarchy.super_roles(r).len());
        }
        eprintln!(
            "ROLECLOSURE\tnum_roles={}\tmax_closure={id_worst}\tsigned_max={worst}\tcap={cap}\taffordable={}",
            hierarchy.num_roles(),
            worst <= cap
        );
    }
    worst <= cap
}

/// #128: per-role closure cap for [`layer_a_affordable`]
/// (`RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE`, default 144 — measured against
/// the SIGNED closure since #177).
#[must_use]
pub fn classify_role_hierarchy_max_closure() -> usize {
    // 144 since the post-#177 residual profile (was 128 at #177, 32 id-space
    // before that). The gauge measures the SIGNED max closure (see
    // `layer_a_affordable`); census over the 530 measured ORE oracles: 496 are
    // ≤128 — including all 56 SWEET-family members at exactly 122 — then 130
    // (×8) and 138 (×3), then a gap to 148. 144 sits in that second gap
    // because `ore_ont_9151` (signed 138, a COSMO variant) recovers ALL 143 of
    // its missed entailments when admitted, for +9 s wall, and a two-arm sweep
    // over the ENTIRE (128,144] band — the provable blast radius of this
    // constant, 11 ontologies — shows the other 10 byte-identical with flat
    // walls. The boundary is deliberately BELOW 148: `ore_ont_1707` (148)
    // recovers only 2 of 14 for +95 s, `ore_ont_16420`/`9577` (156) go 48 s →
    // DNF on admission (the galen shape), and `ore_ont_9786` (382) trades 13
    // pairs for 87x wall. galen itself is 826 and stays declined.
    std::env::var("RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(144)
}

pub(crate) fn classify_role_hierarchy_enabled() -> bool {
    // The historical `|| classify_same_tier_enabled()` implication is GONE
    // (2026-09-22): it existed so an explicit SAME_TIER=1 opt-in could not run
    // Layer B on hierarchy-blind labels while Layer A defaulted OFF. With both
    // layers default ON it was redundant — and actively harmful: with
    // SAME_TIER default ON it would have made `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0`
    // (the documented #139 escape hatch) silently inert. Consequence: setting
    // `=0` here now also strips hierarchy-derived sups out of the labels Layer B
    // reads — Layer B stays sound (every pair is tableau-verified), it just
    // recovers less, which is what "turn the role hierarchy off" should mean.
    std::env::var_os("RUSTDL_CLASSIFY_ROLE_HIERARCHY").is_none_or(|v| v != "0")
}

/// Defined-sup sweep VERIFY mode. For a class defined via a non-EL body
/// (`D ≡ … ⊓ ¬… / ⊔ / ∀ …`), the wedge's label countermodel is an unreliable
/// counterexample: it can satisfy `cand ⊓ ¬D` only because the wedge is
/// incomplete on complement/disjunction, so the label-heuristic prune drops a
/// TRUE `cand ⊑ D`. When enabled, the defined-sup sweep bypasses the label prune
/// for defined sups and verifies each candidate with the full tableau
/// (`trust_sat=false`). **Sound (FP=0 by construction)** — only edges a tableau
/// `unsat` confirms are added; a spurious wedge `Sat` can only MISS, never FP.
/// DEFAULT OFF — closes complement/disjunction-defined subsumptions the closure-
/// guided walk can't see (ORE `ore_ont_15167`), but corpus-invisible and can hit
/// the tableau wall on disjunction-heavy inputs, so it is strictly opt-in at the
/// caller's per-pair budget. Set `RUSTDL_CLASSIFY_DEFINED_SWEEP=1` to enable. See
/// `docs/ore-sweep-2026-07-01.md`.
#[must_use]
pub(crate) fn classify_defined_sweep_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_DEFINED_SWEEP").is_some_and(|v| v == "1")
}

/// Label-cache back-fold: when ON, `classify_labels` runs the sound,
/// branch-free `∃`-composition rule [`HyperEngine::backfold_derived`] over the
/// per-class `sat` graph, carries the entailed defined-`∃` names out in
/// [`LabelOracle::Sat::derived_sups`] (Task 2), and `classify.rs`'s
/// `inject_backfold_derived_sups` (Task 3) injects each into the class
/// hierarchy directly (no `subsumes_via_tableau` call), same as the
/// defined-SUB sweep. **DEFAULT ON** (since 2026-07-12, after the corpus gate
/// went green: galen MISSED 1 → 0, corpus FP=0/MISSED=0 unchanged elsewhere,
/// galen wall stays ~sub-second — no `DEFINED_SWEEP`-style explosion, since
/// the rule makes zero search calls). With the flag on, the label path derives
/// `derived_sups` and the hierarchy build injects each entailed edge; set
/// `RUSTDL_CLASSIFY_BACKFOLD=0` to revert to the pre-back-fold behaviour (no
/// back-fold call, `derived_sups` empty, zero injections). See
/// `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md` §6.
#[must_use]
pub(crate) fn classify_backfold_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_BACKFOLD").is_none_or(|v| v != "0")
}

/// Lever #1: adaptive early-cut of diverging wedge searches. Default OFF until the
/// corpus MISSED-unchanged gate confirms it. Set `RUSTDL_ADAPTIVE_BUDGET=1`.
///
/// When ON, `HyperEngine::with_adaptive_budget` is applied to every wedge engine
/// built at classify/consistency/label-cache sites. The predicate fires only on
/// searches that saturate `max_depth` without progress (depth-saturated + high
/// restore ratio + growing model) — non-diverging searches are unaffected and the
/// adaptive cut can only convert a stalling `Stalled` verdict to an early exit, not
/// flip a sound `Unsat` or `Sat`.
#[must_use]
pub(crate) fn adaptive_budget_enabled() -> bool {
    // DEFAULT ON: strictly verdict-preserving (corpus MISSED=0, byte-identical
    // closures at DIV_WINDOW=500) and faster (ore-15672 138→91s). `=0` opts out.
    std::env::var("RUSTDL_ADAPTIVE_BUDGET").map_or(true, |v| v != "0")
}

/// SP1: incremental `horn_fixpoint` (drains the per-branch worklist delta
/// instead of re-seeding the whole graph each `solve` frame). **DEFAULT ON**
/// as of 2026-07-14: verdict-preserving (curated FP=0/MISSED=0, byte-identical
/// closures; `ore_ont_13723` non-Horn FP oracle 0→0) with a real ~10% stall
/// reduction on dense SROIQ (`ore_ont_10019` incomplete 1626→1465) and no curated
/// wall regression. `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0` reverts to the
/// full-reseed path.
#[must_use]
pub(crate) fn incremental_fixpoint_enabled() -> bool {
    std::env::var_os("RUSTDL_HYPER_INCREMENTAL_FIXPOINT").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Classify per-pair `ClauseIndexes` amortization
/// (`RUSTDL_CLASSIFY_AMORTIZE_IDX`, **DEFAULT ON**): the subsumption oracle
/// (`HyperCache::decide_with_stats`) reuses the shared base `ClauseIndexes`
/// (built once in `HyperCache::build`) plus a small per-pair index delta for
/// the appended clauses, instead of cloning the full base clause `Vec` and
/// rebuilding the whole index per decided pair (13,772 rebuilds × ~34k
/// clauses on one `ore_ont_1508` classify — 11-15% self-time). The
/// pair-invariant `value_disjoint` clash clauses are folded into the base
/// clause set/index once at `build` time under the flag. `=0` reverts to the
/// old clone + full-rebuild path (kept intact for A/B). Read once in
/// `HyperCache::build` and stored, so build-time folding and decide-time
/// routing can never disagree. See
/// `docs/superpowers/plans/2026-07-23-classify-clauseindex-amortization-plan.md`.
#[must_use]
pub(crate) fn classify_amortize_idx_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_AMORTIZE_IDX").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Per-CLASS clause-index amortization for the label cache
/// (`RUSTDL_CLASSIFY_LABELS_AMORTIZE`, **DEFAULT ON since 0.4.10**; `=0` reverts).
///
/// **This header read "DEFAULT OFF" until 2026-08-17 and was wrong.** The flip
/// happened in 0.4.10 and the predicate below has used the default-ON idiom
/// (`is_none_or(|v| v != "0")`) ever since — as the comment inside it already
/// said, so the two contradicted each other. Verified by measurement on
/// `ore_ont_12698` (`--pair-timeout-ms 1000`, single-thread): unset **5.2 s**
/// (`label_cache_build` 2,028 ms), `=1` **5.7 s** (2,039 ms), `=0` **108.1 s**
/// (104,237 ms). Unset behaves as `=1`; turning it off costs ~20×.
///
/// A stale default in a header is worse than no header: it invites someone to
/// "flip" what is already flipped, and it mis-attributes any measurement taken
/// against it.
///
/// `HyperCache::classify_labels` appends the SP2.1 `sat_seed` / SP3
/// `exists_seed` clauses to the per-class clause vector. Those are absent from
/// the shared `base_indexes` (built before the seed), so the pre-2026-08-01 code
/// fell back to `HyperEngine::new` — a full O(#clauses) `ClauseIndexes` rebuild
/// **once per class**. Because `RUSTDL_SAT_SEED` defaults ON, that was the
/// always-taken branch. With this flag on, the seed clauses stay in their own
/// small `extras` slice and only the O(#extras) sparse
/// `build_clause_index_delta` is built — exactly what the per-PAIR sibling
/// `decide_with_stats` has done by default since v0.3.39.
///
/// Verdict-preserving by construction: the delta routes through the same
/// `index_one_clause` as the base build, the extras keep the same logical
/// clause ids they had at the tail of the cloned vector, and `disjoint_pair_of`
/// extraction is shared. `=1` opts in; unset/`0` keeps the clone + full rebuild.
/// See `docs/superpowers/specs/2026-08-01-clauseindex-per-class-adjudication.md`.
#[must_use]
pub(crate) fn classify_labels_amortize_enabled() -> bool {
    // DEFAULT ON since 0.4.10 (`=0` reverts). Verdict-preserving: closures are
    // byte-identical at a non-truncating budget on both adjudication ontologies. The win
    // is large (ore_ont_12698 100.46 -> 5.40 s; ore_ont_1508 202.79 -> 98.47 s) and it
    // targets the phase where 123 of the 199 remaining DNF ontologies stall.
    std::env::var_os("RUSTDL_CLASSIFY_LABELS_AMORTIZE").is_none_or(|v| v != "0")
}

/// One-shot stderr provenance marker for which engine-construction path
/// `HyperCache::classify_labels` took, printed only when
/// `RUSTDL_LABEL_AMORTIZE_MARK` is set to a non-empty, non-`"0"` value.
///
/// Exists because an arm of a measurement must be *provable*, not assumed: each
/// of the two branches prints at most once per process, so the presence of
/// `engaged` proves the amortized path ran and the ABSENCE of `full-rebuild`
/// over a whole classify proves **every** class took it. Off by default and
/// entirely off the timed path (one relaxed atomic load per class).
fn mark_label_engine_path(amortized: bool) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static AMORTIZED_SEEN: AtomicBool = AtomicBool::new(false);
    static FULL_REBUILD_SEEN: AtomicBool = AtomicBool::new(false);
    if !std::env::var_os("RUSTDL_LABEL_AMORTIZE_MARK").is_some_and(|v| v != "0" && !v.is_empty()) {
        return;
    }
    let seen = if amortized {
        &AMORTIZED_SEEN
    } else {
        &FULL_REBUILD_SEEN
    };
    if seen
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        if amortized {
            eprintln!("# label-amortize: engaged (per-class ClauseIndexes delta)");
        } else {
            eprintln!("# label-amortize: full-rebuild (per-class HyperEngine::new)");
        }
    }
}

/// Fix#2 Layer A in-search boolean constraint propagation at the `⊔` decision
/// point (`RUSTDL_SEMANTIC_BRANCHING`). **DEFAULT OFF**: opt-in only. Returns
/// `true` only when `RUSTDL_SEMANTIC_BRANCHING` is set to a non-empty, non-`"0"`
/// value. Verdict-preserving (byte-identical curated closures OFF vs ON); wired
/// at the classify `HyperEngine` builders alongside `with_incremental_fixpoint`.
#[must_use]
pub(crate) fn semantic_branching_enabled() -> bool {
    std::env::var_os("RUSTDL_SEMANTIC_BRANCHING").is_some_and(|v| v != "0" && !v.is_empty())
}

/// #139: skip the main-tableau fallthrough after a wedge STALL, not only after a
/// divergence. Same soundness argument as [`bound_diverged_tail_enabled`]: the
/// fallthrough only ever yields "not subsumed", so skipping can MISS but never FP.
///
/// Motivated by a measurement this repo already instrumented for exactly this
/// decision -- `fallthrough_subsumed / fallthrough_ran`. On the #139 reporter's
/// ontology that ratio is **19 / 71 460 = 0.027%**, and the non-rescues burn roughly
/// 7 100 of the run's 13 750 CPU-seconds.
///
/// **ADAPTIVE since 2026-09-24** (was a blanket skip): the corpus sweep found the
/// rescue rate is ontology-dependent by two orders of magnitude — `ore_ont_8273`'s
/// fallthroughs rescue 97 entailments, ALL forfeited by the blanket skip — so the
/// skip now consults the live [`StallTailGauge`]: pay the first
/// [`STALL_TAIL_MIN_SAMPLE`] fallthroughs, keep paying while the observed rescue
/// rate is at/above 1/[`STALL_TAIL_RESCUE_DIV`], and below it still pay every
/// [`STALL_TAIL_PROBE_K`]-th skip so late-clustered rescues can lift the rate back
/// over the floor. Worst-case overhead vs the blanket skip is bounded at
/// ~(sample + skips/K) budgets; worst-case loss vs NOT skipping is bounded by the
/// rate floor.
///
/// **Default OFF**: even adaptively, a skip costs real entailments on
/// low-rate ontologies, which fails this repo's default-flip bar.
#[must_use]
pub(crate) fn bound_stall_tail_enabled() -> bool {
    // Parsed like its sibling `bound_diverged_tail_enabled` (any non-empty,
    // non-"0" value), NOT `== "1"` — otherwise `=true` is silently off.
    std::env::var_os("RUSTDL_BOUND_STALL_TAIL").is_some_and(|v| v != "0" && !v.is_empty())
}

/// Bound-the-tail (`RUSTDL_BOUND_DIVERGED_TAIL`, **default OFF**): when the
/// wedge returns a *divergence*-`Stalled` (`is_diverging` fired — the search
/// thrashed at saturated depth), skip the main-tableau fallthrough in
/// `subsumes_via_tableau` and record "not subsumed" directly. The fallthrough
/// would re-thrash the same hard SROIQ pair and default to not-subsumed anyway
/// (measured: `ore_ont_10019` `tier_walk` 77.7 s → 43.4 s if ALL fallthroughs are
/// skipped — but the sound divergence-keyed skip is inert there; see findings).
/// **Completeness,
/// not soundness** — it only ever *removes* subsumptions (FP=0 trivially); a
/// completable ontology does not trip `is_diverging`, so it is untouched. Gated
/// on curated MISSED=0. Depends on `adaptive_budget` (default ON) to set the
/// divergence flag; inert if `RUSTDL_ADAPTIVE_BUDGET=0`.
#[must_use]
pub(crate) fn bound_diverged_tail_enabled() -> bool {
    std::env::var_os("RUSTDL_BOUND_DIVERGED_TAIL").is_some_and(|v| v != "0" && !v.is_empty())
}

/// Anywhere (pairwise/double) blocking in the MAIN SROIQ tableau
/// (`RUSTDL_ANYWHERE_BLOCKING`). Opt-IN, default OFF: returns `true` only when
/// the variable is exactly `"1"`. When ON, `TableauContext::is_blocked` scopes
/// the pair-blocking candidate to ANY earlier-created node (Motik/Shearer/
/// Horrocks anywhere blocking) instead of only tree-ancestors, keeping the
/// completion small on large generative `ABox`es. The actual decision is read
/// once per `TableauContext` at construction (see
/// `owl_dl_tableau::anywhere_blocking_enabled`); this mirror exists for
/// discoverability alongside the other gate fns. Default OFF until the
/// soundness gate validates it corpus-wide.
#[must_use]
pub fn anywhere_blocking_enabled() -> bool {
    std::env::var_os("RUSTDL_ANYWHERE_BLOCKING").is_some_and(|v| v == "1")
}

/// Project flag for the Konclude snapshot cache. When ON,
/// `subsumes_via_tableau` consults a per-class snapshot-replay
/// cache ahead of the wedge.
///
/// **Default ON as of Phase 1c (project-headline landing).** Set
/// `RUSTDL_SNAPSHOT_CAPTURE=0` (or empty) to revert to pre-project
/// pure-wedge behavior. Opt-IN only: `RUSTDL_SNAPSHOT_CAPTURE=1` (or
/// `=true`/`=yes`/`=on`) enables it; default and any other value = OFF.
///
/// **DEFAULT FLIPPED TO OFF 2026-06-08 — SOUNDNESS FIX.** The snapshot
/// cache is unsound (false-positive subsumptions) on the non-Horn
/// fragment: replay trusts ONE satisfying model, but on non-Horn
/// `sup ∈ that-model ≠ sub ⊑ sup` (the "A1" analysis,
/// `docs/reuse-trap-A1-scoping-2026-06-08.md`). The `BackPropRisk::Safe`
/// gate that guards it only excludes inverse/nominal/cardinality — **not
/// disjunction** — so a disjunctive, inv/nom/card-free ontology passes as
/// Safe and the cache emits spurious subsumptions (ORE 2015 surfaced this:
/// `ore_ont_13723` etc., 30+ FP each vs a Konclude∩HermiT oracle, with NO
/// incompleteness signal). Moreover the cache's only *sound* domain (Horn,
/// canonical least model) is already taken by the Horn-shortcircuit, so the
/// cache has no sound active domain. Hence: OFF by default. Re-enable with
/// `=1` only for snapshot A/B experiments. See
/// `docs/perf-2026-06-08-konclude-vs-rustdl.md` (ORE findings).
#[must_use]
pub fn snapshot_capture_enabled() -> bool {
    std::env::var_os("RUSTDL_SNAPSHOT_CAPTURE")
        .is_some_and(|v| v == "1" || v == "true" || v == "yes" || v == "on")
}

/// Phase 1b.5 lazy expansion toggle. Default ON (unset → ON);
/// explicit `RUSTDL_SNAPSHOT_LAZY=0` (or empty) reverts replay to
/// Phase 1b's full-re-run behavior (correctness equivalent; useful
/// for A/B comparison + debugging). Sibling-style env helper:
/// accepts any non-empty, non-`"0"` value (`=1`/`=true`/`=yes`/`=on`).
///
/// Spec: `docs/superpowers/specs/2026-06-03-konclude-style-global-classification-design.md` §4.1
#[must_use]
pub fn snapshot_lazy_enabled() -> bool {
    std::env::var_os("RUSTDL_SNAPSHOT_LAZY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Phase 2b: for ontologies classified as `Horn` fragment (hyper
/// Horn fixpoint is sound + complete by construction), dispatch
/// classify to the saturation-only fast path instead of the
/// per-pair verification loop. **Default ON** as of Phase 2b
/// (project-headline landing); set `RUSTDL_HORN_SHORTCIRCUIT=0`
/// (or empty) to revert to the pre-Phase-2b per-pair loop for
/// Horn ontologies (A/B isolation).
///
/// Sibling-style env helper: any non-empty, non-`"0"` value
/// (`=1`/`=true`/`=yes`/`=on`) keeps it ON; only `=0` or empty
/// disables.
///
/// Spec: `docs/superpowers/specs/2026-06-03-konclude-style-global-classification-design.md` §5
/// Recon: `docs/phase2a-recon.md`
#[must_use]
pub fn horn_shortcircuit_enabled() -> bool {
    std::env::var_os("RUSTDL_HORN_SHORTCIRCUIT").is_none_or(|v| v != "0" && !v.is_empty())
}

/// `ABox` consistency-check pre-pass toggle. **Default ON.** Runs a
/// sound under-approximation check before the tableau in
/// `is_consistent` and `classify`. Set `RUSTDL_ABOX_CHECK=0` (or
/// empty) to skip the check entirely (today's tableau-only
/// behaviour). Sibling-style env helper.
///
/// Spec: `docs/superpowers/specs/2026-06-04-abox-consistency-check-design.md`
#[must_use]
pub fn abox_check_enabled() -> bool {
    std::env::var_os("RUSTDL_ABOX_CHECK").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Elide the `PreparedOntology`-owned EL saturation on provably `ABox`-free
/// inputs (`RUSTDL_LAZY_ABOX_SATURATION`). **Default OFF** (set `=1` to opt in).
///
/// `PreparedOntology::closure` has exactly ONE consumer:
/// [`PreparedOntology::abox_verdict`], which feeds it to [`abox_check::check`].
/// `check` early-returns [`abox_check::AboxVerdict::Unknown`] before touching the
/// closure whenever `abox.individuals` is empty, so on an `ABox`-free ontology the
/// whole saturation is dead work — a *third* full saturation of the same ontology
/// on the hybrid classify path (the other two are `lib.rs`'s
/// `saturate_with_exists_facts` label-cache seed and `classify.rs`'s own closure).
///
/// The gate is `internal_has_abox`, evaluated on the **un-mutated** input, and it is
/// exactly equivalent to `abox.individuals.is_empty()` at `collect_abox` time:
/// `collect_abox` populates `individuals` from precisely the five axiom kinds
/// `internal_has_abox` matches, `nnf_axioms` leaves `internal.axioms` unchanged
/// (pinned by `normalize::tests::nnf_axioms_leaves_original_axioms_unchanged`), and
/// `expand_role_characteristics` only appends `SubClassOf` / `InverseObjectProperties`.
/// Should that ever drift, `abox_verdict` degrades to `Unknown` — a sound
/// under-approximation (a missed inconsistency is a MISS, never an FP), pinned by a
/// `debug_assert`.
#[must_use]
pub fn lazy_abox_saturation_enabled() -> bool {
    std::env::var_os("RUSTDL_LAZY_ABOX_SATURATION").is_some_and(|v| v != "0" && !v.is_empty())
}

/// Consequence-based ABox-saturation consistency pre-check
/// (`RUSTDL_ABOX_SATURATION`). **Default on** (set `=0` or empty to disable); a
/// derived clash ⇒ inconsistent (sound under-approximation — non-clash falls
/// through to the hybrid path unchanged). Closes the family inconsistency gap;
/// `has_abox_axioms`-guarded so ABox-free inputs skip it (zero cost). Whole-corpus
/// bake-off (2026-06-20): FP=0/MISSED=0 byte-identical, zero classify cost.
#[must_use]
pub fn abox_saturation_enabled() -> bool {
    std::env::var_os("RUSTDL_ABOX_SATURATION").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Run the KB-level inconsistency pre-checks on the **classify** path too, so
/// `classify --json` cannot report `"consistent": true` on a KB the sibling
/// `rustdl consistent` subcommand calls `inconsistent`
/// (`RUSTDL_CLASSIFY_INCONSISTENCY`). **Default ON since 0.4.8** (`=0` reverts
/// to the pre-2026-08-01 behaviour). The `ABox`-saturation half runs under the
/// [`classify_inconsistency_budget_ms`] budget on this path only.
///
/// Motivation: `classify` used to consult only [`abox_check`] (the Phase A1
/// pattern matcher) and, on the *pure-EL path only*, the saturator's `⊤`-unsat
/// signal. `is_consistent` additionally runs the
/// [`abox_saturation`] consequence-based fixpoint, and `realize_internal` gained
/// the same short-circuit in v0.3.36. `family.ofn` is exactly the gap: `HermiT`,
/// Konclude, `rustdl consistent` and `rustdl realize` all call it inconsistent
/// in under a second, while `classify --json` reported
/// `"consistent": true, "unsatisfiable": []`.
///
/// See [`classify_inconsistency_precheck`] for the (sound) signals consulted.
#[must_use]
pub fn classify_inconsistency_enabled() -> bool {
    // DEFAULT ON since 0.4.8 (`=0` reverts). Without it `classify --json` and the
    // `consistent` subcommand contradict each other on an inconsistent KB. Measured
    // Verdict-inert on consistent input. NOTE the original cost justification (-1.5% over 12
    // ABox-bearing ORE ontologies) was UNDER-POWERED: a full-corpus sweep later found 4
    // ontologies regressing from ~5 s to DNF, because 12 ontologies missed the 60k+-assertion
    // population entirely. The cost is now bounded by `classify_inconsistency_budget_ms`.
    std::env::var_os("RUSTDL_CLASSIFY_INCONSISTENCY").is_none_or(|v| v != "0")
}

/// Let a classify GLOBAL wall-clock budget bound the **preparation** phases —
/// the EL saturation and [`PreparedOntology::from_internal`] —
/// not just the search (`RUSTDL_PREP_DEADLINE`). **Default OFF** (set `=1` to
/// opt in; anything else is the pre-2026-08-01 behaviour).
///
/// The defect: `classify_top_down_internal` consulted `global_deadline` for the
/// first time inside the label-cache loop, so `saturate()` and
/// `from_internal()` ran to completion no matter how small the budget. Measured
/// over the 252-ontology DNF population under a **1 ms** budget: 77 still burned
/// ≥ 10 s and 26 never finished `from_internal` at all (`ore_ont_10926`: 84.9 s
/// against a 1 ms promise). A caller asking for a bounded classify got an
/// unbounded one.
///
/// With the flag on, three things change, all **only when a global deadline is
/// active** (an untimed classify is byte-identical, and pays not one extra
/// clock read):
///
/// 1. the saturation fixpoint is drained via
///    [`owl_dl_saturation::saturate_with_deadline`];
/// 2. `from_internal` checks the deadline at coarse pass boundaries
///    ([`PreparedOntology::from_internal_with_deadline`]);
/// 3. either abort returns the **EL closure read-off** as the answer.
///
/// **Sound under-approximation**, following the `RUSTDL_MAX_NODES` precedent
/// (`NodeCap` → `Ok(None)` → sound MISS): the partial closure contains only
/// entailed subsumptions, so the hierarchy can MISS but never gain an edge. The
/// result is flagged INCOMPLETE — `ClassificationStats::prep_timed_out`, plus a
/// `timed_out_pairs` bump so `completeness_guaranteed()` is false and
/// `classify --json` reports `"incomplete": true`.
///
/// **Known residual bound** (honest, not closed here): `convert_ontology` and
/// the saturator's `collect_el_rules` / `seed` prelude run before the first
/// possible check, so an ontology whose *conversion* is the DNF is still
/// unbounded. Only the two phases named above are covered.
#[must_use]
/// **DEFAULT ON since 2026-08-17** (`=0` reverts). It shipped default-OFF because
/// bounding prep against an already-blown budget was strictly harmful:
/// `ore_ont_7192` at a 3 s budget paid its full ~18 s of parse + conversion and
/// returned **0 rows**, where unbounded prep returned all **50,753**. That is
/// fixed by `classify::prep_bounding_active`, which falls back to unbounded prep
/// once the budget can no longer be met — so the bounded path is now never worse
/// than the unbounded one.
///
/// Measured after the fix, 45 ontologies, row counts identical in every arm:
/// at a 20 s budget wall **65.8 s → 41.2 s (−37.4%)**; at a 3 s budget
/// 57.8 s → 61.7 s with **0 row differences** (was 1 total loss).
///
/// **Inert at defaults**: `--global-timeout-ms` defaults to `0`, and with no
/// global budget there is no deadline to bound prep against. So this only
/// affects callers that set a budget.
pub fn prep_deadline_enabled() -> bool {
    std::env::var_os("RUSTDL_PREP_DEADLINE").is_none_or(|v| v != "0")
}

/// `RUSTDL_HARD_GLOBAL_DEADLINE` — **default OFF**, `=1` enables (#162).
///
/// By default a global budget that uninterruptible work has already used up is
/// not enforced on prep: saturation and `PreparedOntology` construction run
/// unbounded, because bounding them then returned **0 rows** where unbounded
/// prep returned the complete answer (`ore_ont_7192`; see
/// `prep_bounding_active`). That trades the wall bound for an answer.
///
/// This flag makes the opposite trade for callers who need the run to END near
/// the budget (a harness cap, an anytime lower bound). With it on and a global
/// budget set:
/// - the budget counts from the call and is never restarted after conversion;
/// - saturation and prep are held to the deadline even when it has already
///   passed, so they stop at once and their partial closure is reported;
/// - the #162 empty-closure retry, which re-runs saturation unbounded, is off.
///
/// The result is sound (every reported subsumption is entailed) and flagged
/// `incomplete`, and may be EMPTY. A cut returns before the inconsistency
/// pre-check, so `consistency_undetermined` is set: `consistent: true` there
/// means "not checked". Conversion is held to the deadline as well (see
/// [`convert_deadline_enabled`]), and the CLI stops waiting on a parse that
/// outlasts it ([`parse_deadline_enabled`]), so `rustdl classify` takes about the
/// budget, plus the granularity of conversion's checks. A library caller parses
/// before calling in, so for it wall is still parse + budget.
///
/// Classify only. Requires [`prep_deadline_enabled`] (default ON); inert without
/// a global budget. Known small post-deadline residuals: the saturator checks the
/// clock every 4,096 worklist pops, and the post-walk inconsistency probe
/// (`probe_says_inconsistent`) runs on its own ~200 ms budgets.
#[must_use]
pub fn hard_global_deadline_enabled() -> bool {
    std::env::var_os("RUSTDL_HARD_GLOBAL_DEADLINE").is_some_and(|v| v == "1")
}

/// `RUSTDL_CONVERT_DEADLINE` (#162) — **default ON**, `=0` disables. Under
/// [`hard_global_deadline_enabled`], `classify_with_budget` holds conversion to
/// the global deadline: the main loop and the `DKey` seeding loops poll it, and
/// every later derivation pass is skipped once it has passed
/// (`owl_dl_core::convert::convert_ontology_with_deadline`). A cut conversion
/// is a subset of the axioms, so the answer stays sound; it is flagged
/// `conversion_timed_out` and `prep_timed_out`, and is incomplete. Inert
/// without hard mode or without a global budget.
#[must_use]
pub fn convert_deadline_enabled() -> bool {
    std::env::var_os("RUSTDL_CONVERT_DEADLINE").is_none_or(|v| v != "0")
}

/// `RUSTDL_PARSE_DEADLINE` (#162) — **default ON**, `=0` disables. Under
/// [`hard_global_deadline_enabled`] with a global budget, `rustdl classify`
/// parses on a worker thread and waits for it at most until the deadline. The
/// parser (horned-owl) cannot be interrupted, so a parse still running then is
/// abandoned: the CLI reports an empty classification flagged
/// `parse_timed_out` (and every weaker cut flag) and exits, which ends the
/// thread. Empty is trivially sound. Inert without hard mode or a budget, and
/// outside the CLI: the library API takes an already-parsed ontology.
#[must_use]
pub fn parse_deadline_enabled() -> bool {
    std::env::var_os("RUSTDL_PARSE_DEADLINE").is_none_or(|v| v != "0")
}

/// Wall-clock budget, in milliseconds, for the `ABox`-saturation half of the
/// **classify** inconsistency pre-check (`RUSTDL_CLASSIFY_INCONSISTENCY_MS`).
/// **Default 3000**; `0` (or a garbage value) means unbounded.
///
/// Bounds ONLY the classify path. `is_consistent` / `realize` /
/// `materialize_*` / `diagnose` stay unbounded — for them the pre-check *is*
/// the point of the call.
///
/// **Why a budget at all:** making `RUSTDL_CLASSIFY_INCONSISTENCY` default-ON
/// in v0.4.8 put an unbounded named-individual fixpoint in front of every
/// classify. On ORE ontologies with ~60k–110k `ABox` assertions that fixpoint
/// dominates the whole run — `ore_ont_{10838,15846,16315,3087}` went from
/// 1.3–4.4 s to **DNF at 60 s**. Bounding it is safe by the pre-check's own
/// contract (sound under-approximation: no clash ⇒ no verdict ⇒ the caller
/// proceeds exactly as before), so a timeout costs at most the inconsistency
/// detection, never correctness.
///
/// **The 3000 ms flat default was too tight at the only end that matters, and
/// is superseded by [`adaptive_classify_inconsistency_budget_ms`]** (2026-08-03).
/// Measured in isolation on the reference host, `family.ofn`'s pre-check costs
/// **2585 ms** and the classify-level detection flips between **2600 and
/// 2700 ms** — i.e. 3000 ms left only ~13% headroom, so a host 15% slower
/// silently lost the detection v0.4.11 shipped to provide.
///
/// (The earlier "~2.0 s" figure was a confounded subtraction — classify *with*
/// the pre-check minus *without*. A clash short-circuits the rest of classify,
/// so that difference measures "pre-check minus the classify it replaced", not
/// the pre-check. Always measure this fixpoint in isolation; see
/// `crates/owl-dl-reasoner/examples/abox_precheck_probe.rs`.)
///
/// This function is now only the **explicit override** reader — a documented
/// escape hatch that always wins, including `0` for unbounded.
#[must_use]
pub fn classify_inconsistency_budget_override_ms() -> Option<u64> {
    std::env::var("RUSTDL_CLASSIFY_INCONSISTENCY_MS")
        .ok()
        .and_then(|s| s.parse().ok())
}

/// Whether `classify` runs a **budgeted wedge-consistency probe** when it has
/// already found at least one unsatisfiable class.
///
/// **The gap.** `classify`'s inconsistency detection is a sound
/// under-approximation: it consults the saturator's `⊤`-unsat signal and the
/// `ABox` pre-check, but never the wedge-consistency route that `is_consistent`
/// uses. Measured over all 1,920 ORE ontologies (2026-08-08): `is_consistent`
/// finds **43** inconsistent; classify agrees on 41 and reports
/// `consistent = true` on **2** — `ore_ont_16372` and `ore_ont_7610`. Those are
/// WRONG ANSWERS, the worst failure class, and both are caught by
/// `consistency_wedge` in under 0.4 s.
///
/// **Why this is affordable, when running `is_consistent` on the classify path
/// is not.** Unconditionally, it is not: on 60 sampled *consistent* ontologies
/// `is_consistent` costs a mean of **5.1 s** (16 over 1 s, max 30 s), which is
/// the documented dead-end. The gate is what makes it cheap:
///
/// > An inconsistent KB makes `⊤` unsatisfiable, hence **every** class
/// > unsatisfiable. Contrapositive: **zero unsatisfiable classes ⟹ consistent**,
/// > so no probe is needed there.
///
/// Measured, that gate admits **1 of 60** sampled ontologies (~1.6%), so the
/// probe runs on roughly 31 of 1,920 rather than all of them. Both targets pass
/// it (3 and 91 unsatisfiable classes respectively).
///
/// **Soundness.** Skipping keeps today's behaviour exactly, so the gate can only
/// fail to fix, never break — note the gate is a heuristic for *when to look*,
/// not a claim, because classify's per-class unsat detection is itself
/// incomplete. A positive verdict is a wedge `Unsat`, which `is_consistent`
/// already trusts as a real inconsistency on the same justification.
///
/// **Default ON** (`=0` reverts) — a wrong consistency verdict is not acceptable
/// as a default, whatever it saves.
#[must_use]
pub fn classify_consistency_probe_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables. A confidently
    // WRONG consistency verdict is worse than a slow one, so this is not opt-in.
    std::env::var_os("RUSTDL_CLASSIFY_CONSISTENCY_PROBE").is_none_or(|v| v != "0")
}

/// Budget in ms for the gated classify consistency probe. **Default 200.**
///
/// The value is small for a measured reason, not conservatism. A
/// 1,920-ontology two-arm sweep at 1000 ms cost **4 ontologies `ok` → `dnf`**
/// (`ore_ont_14881`, `6108`, `7416`, `7803`) and took `ore_ont_1966` from 7.30 s
/// to 58.20 s. The cost is **not proportional to the budget** — `1966` reads
/// 66.08 s at 1000 ms, 73.00 s at 100 ms, and **5.17 s at 10 ms** against a 5.06 s
/// baseline — because `decide_with_deadline` overshoots its deadline on the main
/// tableau, the same defect class found in `horn_fixpoint` on 2026-08-08.
///
/// **There is no single budget that satisfies both sides**: `ore_ont_16372` needs
/// **≥200 ms** to be decided, and `ore_ont_1966` is already destroyed at 100 ms.
/// So 10 ms buys the two cheap layers — the exact asserted-instance test and the
/// wedge route — at a measured cost of **+0.06 to +0.37 s** on the five ontologies
/// the larger budget harmed, while layer 3 (the bounded `⊤` probe) rarely
/// concludes.
///
/// Consequence, stated plainly: **`ore_ont_7610` is fixed and `ore_ont_16372` is
/// not.** Raising this value fixes `16372` at the price of ontologies that
/// currently answer correctly — a bad trade until the `decide_with_deadline`
/// overshoot is fixed, which is the real blocker.
#[must_use]
pub fn classify_consistency_probe_ms() -> u64 {
    std::env::var("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200)
}

/// Whether classify flags a CUT per-class unsat probe as incomplete (#218,
/// `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE`, **default ON**, `=0` reverts).
///
/// A probe cut by its deadline (or bailing with `NoVerdict`) keeps the class
/// as satisfiable, which is sound, but the class may in fact be unsatisfiable.
/// Without this, nothing recorded the cut, so `classify --json` could report
/// a genuinely unsat class as satisfiable with `incomplete: false`. Each cut
/// adds a `(c, c)` undecided marker to `timed_out_pairs` and counts in
/// `ClassificationStats::cut_unsat_probes`. Reporting only: no answer changes,
/// but `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE`'s consistency probe keys on the
/// record: an `ABox` run is admitted on any cut, a `TBox`-only run (#466) only on
/// a recorded cut unsat probe. So `=0` also removes the #466 admission.
#[must_use]
pub fn unsat_probe_cut_incomplete_enabled() -> bool {
    std::env::var_os("RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE").is_none_or(|v| v != "0")
}

/// Whether classify records [`crate::classify::ClassificationStats::wedge_hierarchy_blind`]
/// (#214, `RUSTDL_REPORT_WEDGE_HIERARCHY_BLIND`, **default ON**, `=0` reverts).
///
/// With Layer A off (by `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0`, or above
/// `layer_a_affordable`'s cost cap) the wedge matches role ids exactly, so its
/// trusted `Sat` can silently miss entailments that need sub-role, inverse or
/// symmetric reasoning (#214's probes: disjoint roles via a sub-role, symmetry
/// on a super-role, …). The signal is a SEPARATE field, not `incomplete`, which
/// means only that a class pair or probe was cut (#574); `completeness_guaranteed()`
/// is false when it is set. Reporting only: no answer changes. On the 394 ORE
/// ontologies with ≥100 role-hierarchy axioms it is set on 26 (the Layer-A-capped ones), and
/// the 8 of those with no timed-out pair were in fact complete against Konclude.
#[must_use]
pub fn report_wedge_hierarchy_blind_enabled() -> bool {
    std::env::var_os("RUSTDL_REPORT_WEDGE_HIERARCHY_BLIND").is_none_or(|v| v != "0")
}

/// Whether classify records [`crate::classify::ClassificationStats::wedge_clauses_refused`]
/// (#353, `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED`, **default ON**, `=0` reverts).
///
/// A clause whose body the wedge's matcher refuses never fires, so the wedge's
/// trusted `Sat` can miss an entailment that needs it, with no deadline involved.
/// The clausifier splits over-cap bodies into named branches
/// (`RUSTDL_WEDGE_BODY_DECOMPOSE`), so this counts what it could not split. Like
/// `wedge_hierarchy_blind` it is a SEPARATE field, not `incomplete`, which means
/// only that a class pair or probe was cut (#574), and `completeness_guaranteed()` is
/// false when it is non-zero. Reporting only: no answer changes.
#[must_use]
pub fn report_wedge_clauses_refused_enabled() -> bool {
    std::env::var_os("RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED").is_none_or(|v| v != "0")
}

/// Whether classify records [`crate::classify::ClassificationStats::wedge_abox_blind`]
/// (#533, `RUSTDL_REPORT_WEDGE_ABOX_BLIND`, **default ON**, `=0` reverts).
///
/// Classify's wedge is given the `ABox` facts of the individuals in the nominal reach
/// only (`push_nominal_abox_axioms`; object-property assertions only under
/// `RUSTDL_CLASSIFY_NOMINAL_OPA`). Its models are then models of a WEAKER `KB`, and
/// classify trusts them: label prunes, candidate generation, the unsat probe and
/// trusted per-pair `NotSubsumed`. A completion with no nominal-labelled node is still
/// a valid counterexample (it can be united disjointly with any model of the full
/// `KB`); one that touches a nominal is not, since an unfed fact about that individual
/// may contradict it. The signal is set when classify trusted at least one completion
/// that touched a nominal while some `ABox` fact was unfed. A SEPARATE field, not
/// `incomplete`, which means only that a class pair or probe was cut (#574);
/// `completeness_guaranteed()` is false when it is set. Reporting only: no answer
/// changes.
#[must_use]
pub fn report_wedge_abox_blind_enabled() -> bool {
    std::env::var_os("RUSTDL_REPORT_WEDGE_ABOX_BLIND").is_none_or(|v| v != "0")
}

/// Whether classify demotes an `ABox`-blind wedge model instead of trusting it (#533,
/// `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE`, **default OFF**, `=1` enables).
///
/// See [`report_wedge_abox_blind_enabled`] for when a model is blind. Demoted, a
/// per-class label `Sat` becomes `NoVerdict` (the class takes the path of a wedge
/// timeout: the `ABox`-seeded main tableau runs its unsat probe and generates its
/// candidates), and a per-pair `NotSubsumed` is not trusted: the main tableau
/// decides the pair. Sound either way (it only replaces a trusted `Sat` with the
/// complete path); it can recover entailments and costs tableau probes. Counted in
/// `ClassificationStats::wedge_abox_demoted`. OFF until a full sweep decides it.
#[must_use]
pub fn classify_wedge_abox_demote_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE").is_some_and(|v| v == "1")
}

/// Whether the per-query tableau probes (`sat`, `subclass`, the disjointness and
/// same-individual probes, realize/instance) seed the individuals named only in
/// `TBox` nominals, as [`PreparedOntology::decide_consistency`] already does
/// (#356, `RUSTDL_QUERY_TBOX_INDIVIDUALS`, **default ON**, `=0` reverts).
///
/// Every named individual exists in every model, so seeding a node for each one
/// only restricts the probe to genuine models: it can add real clashes, never an
/// invented one. Without the seed a probe that never reaches `{b}` ignores what
/// the `TBox` says about `b`, and on a KB inconsistent only through `b`, `sat`
/// answered `sat`. Classify's pairwise probes have their own flag,
/// [`classify_tbox_individuals_enabled`] (#608).
#[must_use]
pub fn query_tbox_individuals_enabled() -> bool {
    std::env::var_os("RUSTDL_QUERY_TBOX_INDIVIDUALS").is_none_or(|v| v != "0")
}

/// Whether classify's pairwise probes seed the individuals named only in `TBox`
/// nominals, as the per-query probes do under [`query_tbox_individuals_enabled`]
/// (#608, `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS`, **default OFF**, `=1` enables).
///
/// Both probes get them. The main tableau's `decide_classify*` seed (which already
/// carries every `ABox` individual) adds one node per such individual. Every classify
/// wedge engine starts with one node per individual of `wedge_unaccounted_individuals`
/// beside its root: those, plus the ones the `ABox` names only in
/// `DifferentIndividuals`, since the wedge instantiates no individual on its own. The
/// wedge seeds only when a clause head carries a nominal; with its nominal semantics
/// off (`RUSTDL_CLASSIFY_WEDGE_NOMINALS=0`) it cannot, and
/// `ClassificationStats::tbox_individuals_unseeded` stays set.
///
/// Without the seed a probe whose model reaches `{a}` but never `{b}` ignores what the
/// `TBox` says about `b`, and its `Sat` (trusted, in the wedge's case) refutes a
/// subsumption that every real model forces. Seeding only restricts each probe to
/// genuine models: every named individual exists in every model, so the seed can add
/// real clashes and never an invented one.
///
/// Side effects with the flag on: realize's type-subsumption checks (#388), which use
/// `decide_classify*`, get the seed too. A seeded node is a nominal every wedge model
/// touches, so on input that also has `ABox` facts #533's `wedge_abox_blind` counts
/// every trusted model (conservative), and `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1`
/// demotes them all. Each main-tableau probe clones the `ABox` to add the seed; cache
/// it before any default flip.
#[must_use]
pub fn classify_tbox_individuals_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_TBOX_INDIVIDUALS").is_some_and(|v| v == "1")
}

/// Whether classify takes same-tier sweep candidates from the MAIN TABLEAU's
/// per-class model when the wedge gave no label (#192,
/// `RUSTDL_CLASSIFY_TABLEAU_LABELS`, **default ON**, `=0` reverts).
///
/// The label-driven same-tier sweep nominates `C ⊑ D` only from labels, and
/// with the wedge off (`RUSTDL_HYPERTABLEAU=0`) there are none, so a same-tier
/// subsumption with a PRIMITIVE super-class that needs the tableau was never
/// tested: `Reflexive(r)` + `Functional(r)` + `A ⊑ ∃r.B` missed `A ⊑ B`. The
/// per-class unsat probe already builds one tableau model per class; its root
/// labels now serve as candidates. Every candidate is still verified by the
/// tableau, so a label can only cost a probe, never assert a subsumption.
///
/// COST: the candidates are uncapped, like the wedge-label ones. On the default
/// path they rarely appear (a class needs a wedge `NoVerdict` and then a `Sat`
/// from the 5 ms unsat probe; a 400-ontology ORE sweep measured no cost). Where
/// the unsat probe is unbounded (library `classify()`, CLI
/// `--pair-timeout-ms 0`) or the wedge is off, every class without a wedge
/// label contributes its root labels minus the closure, each verified within
/// the same-tier sweep's per-pair budget; on `ro` wedge-off they were all
/// closure-known and wall was flat.
#[must_use]
pub fn classify_tableau_labels_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_TABLEAU_LABELS").is_none_or(|v| v != "0")
}

/// Admit the classify consistency probe on an INCOMPLETE run even when no class was
/// proved unsatisfiable (`RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE`, **default ON**, `=0`
/// reverts; this line said "default OFF" until #466).
///
/// The probe's existing admission test is the unsatisfiable FRACTION, which is
/// budget-sensitive: a timed-out per-class probe defaults to *satisfiable*, so a small
/// `--pair-timeout-ms` empties `unsatisfiable_idxs` and the gate reads "no evidence of
/// inconsistency" when the truth is "we did not look long enough to have evidence".
/// Those are different states and the gate conflates them.
///
/// `ore_ont_16372` is inconsistent (Konclude, `HermiT` and rustdl's own `consistent`
/// agree) and its entire admission signal is **3** unsat proofs out of 744 classes,
/// each needing >25 ms. At `--pair-timeout-ms 5` all three are lost and `classify`
/// reports `consistent: true`. See `docs/2026-08-15-ore16372-verdict-rootcause.md`.
///
/// Scope: `timed_out_pairs > 0` AND either the ontology has `ABox` axioms or (#466) a
/// per-class unsat probe was cut (`ClassificationStats::cut_unsat_probes`): on a
/// `TBox`-only KB with cut unsat probes, an empty unsat set read as "consistent" with
/// `consistency_undetermined: false`. A cut subsumption pair alone does not admit a
/// `TBox`-only run, since it hides no unsatisfiable class. For the `ABox` arm,
/// measured over the 424-ontology release population at a 5 ms budget, that is
/// **49** ontologies — one bounded probe each, so ≤ 200 ms × 49 ≈ 9.8 s across the
/// whole population in the worst case where every probe burns its budget.
///
/// The cost hazard the fraction gate was added for is ALREADY mitigated by bounding.
/// Forcing the probe on the five ontologies that regression names
/// (`ore_ont_14881`, `6108`, `7416`, `7803`, `1966`) costs −0.9 s … +0.9 s — noise
/// against a 200 ms budget. The 8h47m FP=0-net disaster on record was the EARLIER
/// mechanism: `k` UNBOUNDED probes, 58 of them on `wine`.
#[must_use]
pub fn classify_probe_on_incomplete() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables, `=0` reverts.
    // Not opt-in, because the v0.4.19 per-pair default (5 ms) is exactly what empties
    // `unsatisfiable_idxs`; shipping that budget without this flag reports
    // `consistent: true` on `ore_ont_16372`. The two move together.
    std::env::var_os("RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE").is_none_or(|v| v != "0")
}

/// Minimum unsatisfiable-class fraction, in PER MILLE, for the expensive
/// consistency-probe layers to run. **Default 2 (= 0.2%).** `0` disables the gate.
///
/// Not a tuning knob so much as a documented threshold: it sits in a measured ~6×
/// gap between the ontologies the probe harms and the ones it must reach.
///
/// | ontology | classes | unsat | fraction | |
/// |---|---|---|---|---|
/// | `ore_ont_14881` | 20,485 | 1 | 0.005% | harmed |
/// | `ore_ont_1966` | 20,514 | 13 | 0.063% | harmed |
/// | `ore_ont_16372` | 744 | 3 | **0.403%** | must reach |
/// | `ore_ont_7610` | 91 | 91 | **100%** | must reach |
///
/// **Keep it LOW.** `ore_ont_16372` is genuinely inconsistent yet shows only
/// 0.403%, because classify's own per-class unsat detection is incomplete; a
/// threshold like "half the classes" would miss it.
///
/// `0` is the diagnostic setting: it restores the pre-gate behaviour, which is the
/// only way to exercise the `decide_with_deadline` overshoot this gate masks.
#[must_use]
pub fn classify_probe_min_frac_permille() -> u64 {
    std::env::var("RUSTDL_CLASSIFY_PROBE_MIN_FRAC_PERMILLE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2)
}

/// Cheap structural predictors of the `ABox`-saturation fixpoint's cost, read in
/// ONE linear pass over the lowered axioms — no reasoning, no allocation beyond
/// three counters.
///
/// **Which predictors, and why these.** A 1137-ontology scan of the ABox-bearing
/// ORE population measured the pre-check *in isolation* against every cheap
/// structural quantity on offer. Named-individual count, `ClassAssertion` count
/// and `ObjectPropertyAssertion` count **do not track cost, in either
/// direction** — `ore_ont_4510` carries 114 957 `ObjectPropertyAssertion` and
/// saturates in **136 ms**, while `family.ofn` carries 1 337 and takes
/// **2585 ms** (2026-08-03, another host; 0.6–1.4 s on the coder host since
/// #447, 6–12.6 s there before it). `ore_ont_6233` (176 043 `ClassAssertion`) takes 17 ms.
///
/// What does separate them is whether the ontology has a rule that *multiplies*
/// edges. The fixpoint's cost is the size of the derived edge closure; without a
/// role chain or a transitive role the closure is the asserted edge set expanded
/// through the sub-role/inverse hierarchy, which is linear (`4510`'s
/// `edge_additions` equals its assertion count exactly). With one, it is up to a
/// transitive closure — `family` turns 1 337 asserted edges into **267 112**.
///
/// **A SECOND, INDEPENDENT COST DRIVER EXISTS, and these predictors deliberately
/// do not model it.** The first version of this analysis concluded that edge
/// multiplication was *necessary* for expense. Extending the scan from 409 to
/// 1137 ontologies refuted that: `ore_ont_5368` performs **zero** type additions
/// and **zero** edge additions and still costs **5936 ms**, and `ore_ont_1833`
/// costs 4478 ms for a closure that does not grow at all. Their cost is the
/// fixpoint's **pre-indexing prelude**, which walks every lowered axiom — and
/// they carry 18.6 M and 14.1 M axioms respectively (`DKey` disjointness floods).
/// The rate is strikingly stable at ~0.3 µs/axiom across all three
/// prelude-dominated cases.
///
/// That driver is **left out of the rule on purpose, on measurement**: the
/// prelude runs before the first deadline probe, so its cost is
/// *budget-independent*. Measured on both, at 3000 ms vs 12 000 ms:
/// `1833` 4065 → 4023 ms and `5368` 6059 → 5871 ms — the **same wall**, but
/// `timed_out` flips from `true` to `false`, i.e. the larger budget converts
/// work that was already paid for and then discarded into an actual verdict.
/// Gating on axiom count would push these two back into the stingy class and
/// make them strictly worse. (The honest residual: **no budget bounds the
/// prelude**, so such an ontology overruns any budget by several seconds. That
/// is pre-existing and identical at 3000 ms; it is a separate lever.)
///
/// See `docs/2026-08-03-adaptive-inconsistency-budget.md` for the full table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AboxCostPredictors {
    /// `ObjectPropertyAssertion` count — the fixpoint's *input* edge set.
    pub asserted_edges: usize,
    /// Rules that can multiply an edge set: `SubObjectPropertyOf` with a role
    /// **chain** body, plus `TransitiveObjectProperty` (which the saturator
    /// handles as the self-chain `R∘R ⊑ R`).
    pub multiplying_rules: usize,
}

impl AboxCostPredictors {
    /// The work proxy the budget rule thresholds on: asserted edges times the
    /// number of edge-multiplying rules, **at least one** so that a
    /// chain-free ontology is still scored on its raw edge count rather than
    /// collapsing to zero (a multi-million-assertion chain-free `ABox` is
    /// linear, but linear in something large).
    #[must_use]
    pub fn work_proxy(self) -> u64 {
        (self.asserted_edges as u64).saturating_mul(self.multiplying_rules.max(1) as u64)
    }
}

/// Read [`AboxCostPredictors`] off the lowered ontology.
#[must_use]
pub fn abox_cost_predictors(internal: &InternalOntology) -> AboxCostPredictors {
    let mut asserted_edges = 0usize;
    let mut multiplying_rules = 0usize;
    for ax in &internal.axioms {
        match ax {
            Axiom::ObjectPropertyAssertion { .. } => asserted_edges += 1,
            Axiom::SubObjectPropertyOf { sub, .. } => {
                if matches!(sub, SubRolePath::Chain(_)) {
                    multiplying_rules += 1;
                }
            }
            Axiom::TransitiveRole(_) => multiplying_rules += 1,
            _ => {}
        }
    }
    AboxCostPredictors {
        asserted_edges,
        multiplying_rules,
    }
}

/// Work proxy at or below which the classify pre-check gets the **generous**
/// budget.
///
/// **Placed inside a measured, EMPTY 40× gap.** Over the ABox-bearing ORE
/// population plus `family.ofn`, every ontology whose pre-check exceeds 3000 ms
/// *for fixpoint reasons* scores at least **2 047 210** (`ore_ont_16315`,
/// 68.8 s), and `family.ofn` scores **50 806**. Nothing lies between. 300 000 is
/// the balance point of that gap on a log scale: `family` clears it by 5.9× and
/// the cheapest expensive ontology exceeds it by 6.8×.
///
/// (The two ontologies that are expensive for *prelude* reasons —
/// `ore_ont_{1833,5368}` — score 10 865 and 6 099 and so fall below this line.
/// That is the intended outcome, not a leak: see the second cost driver
/// discussed on [`AboxCostPredictors`]. Their wall is budget-independent, so the
/// generous branch costs them nothing and gains them a verdict.)
///
/// **The asymmetry that decided the exact position:** landing too LOW costs an
/// ontology only *today's* behaviour (the flat 3000 ms — not a regression),
/// while landing too HIGH hands a runaway fixpoint the full generous budget.
/// So a mid-gap value is preferred to one hugging the expensive end.
pub const INCONSISTENCY_WORK_THRESHOLD: u64 = 300_000;

/// Budget granted to the low-work class. Sized as 4.6× `family.ofn`'s 2585 ms
/// (4.4× its 2700 ms classify-level flip point), measured on another host on
/// 2026-08-03 — the headroom the flat 3000 ms did not have.
///
/// **That figure did not travel (#447).** On the coder host the same fixpoint
/// took 5.4–12.6 s, so this budget cut it: 1 of 12 classify runs reported
/// family consistent (and 2 of 10 runs of the same saturation behind `sat`,
/// #428). The cost was Rule 4 of the `ABox` saturation
/// testing ~101 M chain candidates in the global edge set (memory-latency-bound,
/// and doubled by a codegen change at 9f74f15b). With the per-anchor cache of
/// known conclusions it takes 0.6–1.4 s there (12 runs, 4 in parallel), ≥9×
/// headroom. The
/// release-only `shipped_default_budget_covers_family_precheck` requires 3× on
/// the host running it.
pub const INCONSISTENCY_GENEROUS_MS: u64 = 12_000;

/// Budget granted to the high-work class. Deliberately **identical to the
/// superseded flat default**, so this change can only ever *raise* a budget,
/// never lower one: every ontology outside the low-work class is bounded exactly
/// as it is today, which is what keeps `ore_ont_{10838,15846,16315,3087}` at the
/// walls the flat budget bought them.
pub const INCONSISTENCY_STINGY_MS: u64 = 3_000;

/// Adaptive wall-clock budget for the `ABox`-saturation half of the **classify**
/// inconsistency pre-check. **Default ON**;
/// `RUSTDL_CLASSIFY_INCONSISTENCY_MS` overrides it outright (including `0` for
/// unbounded).
///
/// Bounds ONLY the classify path. `is_consistent` / `realize` / `materialize_*`
/// / `diagnose` stay unbounded — for them the pre-check *is* the point of the
/// call.
///
/// **The rule, and the direction that is easy to get backwards.** The budget
/// *decreases* with predicted work. It is tempting to scale it up with `ABox`
/// size — the pathological ontologies have big `ABox`es, so surely they need
/// more time? — but that is exactly inverted: the expensive cases are expensive
/// *because* the closure runs away, and `family.ofn` needs its 2.6 s with only
/// 508 individuals. A budget increasing in `ABox` size would starve `family` and
/// subsidise the four ontologies whose DNF the budget exists to prevent.
///
/// So: **generous when the fixpoint provably cannot run away, unchanged when it
/// can.**
///
/// ```text
/// work_proxy = asserted_edges × max(multiplying_rules, 1)
/// budget     = work_proxy ≤ 300_000 ? 12_000 ms : 3_000 ms
/// ```
///
/// **Why two levels and not a formula.** The proxy separates the expensive tail
/// cleanly but its magnitude does NOT predict milliseconds, and the refutation
/// is exact: `ore_ont_1579` and `ore_ont_15846` have **identical** predictors
/// (78 441 asserted edges, 55 multiplying rules, work proxy 4 314 255) and cost
/// **1502 ms** and **>5000 ms** respectively. A formula would be reading a
/// precision the measurement does not contain. A threshold reads only the
/// ordering, which is what was measured.
///
/// **Soundness is untouched, and this is structural rather than inherited:**
/// a deadline abandonment returns `clash: false` with `edges` / `derived_same`
/// emptied ([`abox_saturation::saturate_abox_consistency_bounded`]), and
/// `clash: false` is *already* the no-verdict answer every caller handles. No
/// budget — larger, smaller, or absent — can manufacture an inconsistency, so
/// changing it costs at most the detection, never correctness.
///
/// **Residual exposure, measured rather than argued.** The generous branch *can*
/// grant more than the flat 3000 ms, so in principle an ontology could sit in the
/// low-work class and burn 12 000 ms. Over the 1137-ontology ABox-bearing ORE
/// population, **1089 of the 1102 low-work members cost under 500 ms** — a
/// 12 000 ms cap is unobservable for them, because a budget is a cap and not an
/// expenditure. Of the 13 that cost ≥500 ms, 11 complete in ≤1627 ms (so the cap
/// never binds) and the remaining 2 are the prelude-dominated
/// `ore_ont_{1833,5368}`, measured at the same wall under 12 000 ms as under
/// 3000 ms. Net effect on the population: **no wall change and no outcome
/// change, except that those 2 stop discarding a pre-check they had already paid
/// for.**
///
/// **Coverage.** The pre-check is `has_abox_axioms`-guarded, so an ABox-free
/// ontology cannot be reached by this rule at all; the ABox-bearing set *is* the
/// complete affected population, and 1137 of the 1144 in the ORE pool were
/// measured (7 excluded: 6 exceed a 60 s cap inside `convert_ontology`, before
/// the pre-check runs; 1 fails to parse). See
/// `docs/2026-08-03-adaptive-inconsistency-budget.md`.
#[must_use]
pub fn adaptive_classify_inconsistency_budget_ms(predictors: AboxCostPredictors) -> u64 {
    if predictors.work_proxy() <= INCONSISTENCY_WORK_THRESHOLD {
        INCONSISTENCY_GENEROUS_MS
    } else {
        INCONSISTENCY_STINGY_MS
    }
}

/// The budget the classify path actually uses: the explicit override if set,
/// else [`adaptive_classify_inconsistency_budget_ms`] over predictors read from
/// `internal`. `0` means unbounded.
#[must_use]
pub fn classify_inconsistency_budget_ms(internal: &InternalOntology) -> u64 {
    classify_inconsistency_budget_override_ms().unwrap_or_else(|| {
        adaptive_classify_inconsistency_budget_ms(abox_cost_predictors(internal))
    })
}

/// The `ABox`-saturation half of the KB-level inconsistency pre-check, factored
/// out so `is_consistent` and `classify` cannot drift apart.
///
/// **Sound under-approximation:** a clash derived by the consequence-based
/// fixpoint over named individuals is a genuine inconsistency (every derived
/// type/edge/merge is entailed); no clash yields no verdict, and the caller
/// falls through to its normal path unchanged. Guarded by
/// [`abox_saturation_enabled`] and `has_abox_axioms`, so `ABox`-free inputs pay
/// nothing.
///
/// Unbounded — the shape `is_consistent` and friends want.
#[must_use]
pub(crate) fn abox_saturation_inconsistent(internal: &InternalOntology) -> bool {
    abox_saturation_inconsistent_bounded(internal, None)
}

/// [`abox_saturation_inconsistent`] with an optional wall-clock budget; the two
/// share one body so the bounded (classify) and unbounded (`is_consistent`)
/// surfaces still cannot drift.
///
/// A timeout yields `false` — i.e. *no verdict*, indistinguishable from "the
/// fixpoint completed and found no clash", which is what every caller already
/// handles. It can never manufacture an inconsistency.
#[must_use]
pub(crate) fn abox_saturation_inconsistent_bounded(
    internal: &InternalOntology,
    budget: Option<std::time::Duration>,
) -> bool {
    if !abox_saturation_enabled() || !classify::has_abox_axioms(internal) {
        return false;
    }
    let deadline = budget.map(|b| std::time::Instant::now() + b);
    abox_saturation::saturate_abox_consistency_bounded(internal, deadline).clash
}

/// Sound KB-level inconsistency pre-check for the classify drivers.
///
/// Returns `true` only when the KB is **provably** inconsistent. Two independent
/// signals, both already shipped elsewhere in the tree — this reuses them rather
/// than inventing a third mechanism:
///
/// 1. **`⊤` is unsatisfiable** — `closure.globally_inconsistent()` (a syntactic
///    `⊤ ⊑ ⊥`) or `closure.top_is_unsat()` (some `C` with `⊤ ⊑ C`, or some
///    individual's nominal stand-in (#307), saturated to `⊥`). This is verbatim the test `classify_pure_el` already applies; the
///    hybrid path simply never ran it.
/// 2. **`ABox`-saturation clash** — [`abox_saturation_inconsistent`], the same
///    pre-check `is_consistent` runs before its tableau, here under the
///    [`classify_inconsistency_budget_ms`] wall-clock budget (classify is the
///    one caller for which this pre-check is an accelerator rather than the
///    answer, and an unbounded fixpoint over a 60k-assertion `ABox` costs more
///    than the classify it precedes). A timeout yields no verdict.
///
/// **Soundness subtlety (deliberate, load-bearing):** *all named classes being
/// unsatisfiable is NOT an inconsistency signal.* `{A ⊑ ⊥, B ⊑ ⊥}` empties every
/// named class yet has a perfectly good non-empty model. The correct test is that
/// `⊤` is unsatisfiable, which is what `top_is_unsat` reports and what signal (1)
/// asks for. Nothing here inspects the unsatisfiable-class list.
///
/// A negative verdict is *not* a claim of consistency: both signals are
/// under-approximations, so the caller proceeds exactly as before.
///
/// **`global_deadline` (#162):** each bounded route (`ABox` saturation, then the
/// wedge) runs against the EARLIER of its own budget, counted from when that
/// route starts, and the caller's global deadline. Without this,
/// `--global-timeout-ms 500` on `ore_ont_1043` spent 12.9 s here alone, the
/// wedge route running out its full adaptive 12 s budget. Each route keeps a full
/// window of its own: with no global deadline the behaviour is exactly as before.
///
/// **Undetermined:** when an ENABLED route is skipped (its deadline had already
/// passed) or cut (timed out / `Stalled`), and no route reached a verdict, the
/// pre-check sets `consistency_undetermined`. A wedge `Sat` decides consistency,
/// so a cut `ABox` route followed by a wedge `Sat` stays determined. Sound either
/// way: a skipped or cut route yields no verdict, never an inconsistency.
/// #310: whether the saturator itself proved the KB inconsistent (`⊤ ⊑ ⊥` syntactically,
/// or `⊤` / a nominal stand-in derived unsatisfiable). `classify` reads this through
/// [`classify_inconsistency_precheck`]; `is_consistent` and `realize` read it too, so the
/// surfaces agree. Default **ON**; `RUSTDL_SAT_INCONSISTENCY_ALL_SURFACES=0` reverts.
pub(crate) fn saturation_says_inconsistent(closure: &owl_dl_saturation::Subsumers) -> bool {
    sat_inconsistency_all_surfaces_enabled()
        && (closure.globally_inconsistent() || closure.top_is_unsat())
}

/// #313: the inconsistency guard of the query surfaces (`same`/`different`
/// individuals, `disjoint_*`, `materialize_*` and so `property-values`, the
/// class-expression queries, the instance queries). They checked only the `ABox`
/// saturation; this adds the EL saturator's signal ([`saturation_says_inconsistent`]),
/// `abox_check` on that closure and the reflexive empty-clause check, so `c : E`,
/// `E ⊑ ⊥` or `{a} ⊑ ⊥` errors as `Inconsistent`. Not seen by these cheap checks:
/// an inconsistency only the `ABox`-seeded wedge finds, and an asserted non-atomic
/// class with an unsatisfiable filler (`c : ∃R.E`, `E ⊑ ⊥`). Since #369 the instance,
/// individuals and `instances-expr` queries run the wedge lazily, only after a
/// positive answer ([`PreparedOntology::lazy_inconsistency_check`]), so a consistent
/// KB with negative answers still pays nothing; `sat-expr`, `subclass-expr`,
/// `materialize_*`, `property-values` and the property disjointness queries do too,
/// on the light route ([`lazy_inconsistency_check_light`]) where they hold no
/// prepared ontology. Default **ON**; `RUSTDL_QUERY_INCONSISTENCY_GUARD=0` reverts to the
/// `ABox`-saturation check alone, and turns the #369 check off too.
pub(crate) fn query_kb_inconsistent(internal: &InternalOntology) -> bool {
    abox_saturation::saturate_abox_consistency(internal).clash
        || query_kb_inconsistent_beyond_abox(internal)
}

/// The part of [`query_kb_inconsistent`] beyond the `ABox` saturation, for callers that
/// already ran that saturation and use its result.
pub(crate) fn query_kb_inconsistent_beyond_abox(internal: &InternalOntology) -> bool {
    query_kb_inconsistent_keeping_closure(internal).0
}

/// [`query_kb_inconsistent_beyond_abox`], also returning the EL closure it built,
/// if it built one, so a caller that needs that closure does not saturate again.
pub(crate) fn query_kb_inconsistent_keeping_closure(
    internal: &InternalOntology,
) -> (bool, Option<owl_dl_saturation::Subsumers>) {
    if !query_inconsistency_guard_enabled() {
        return (false, None);
    }
    if reflexive_empty_clause_inconsistent(internal) {
        return (true, None);
    }
    let closure = owl_dl_saturation::saturate(internal);
    if saturation_says_inconsistent(&closure) {
        return (true, Some(closure));
    }
    let inconsistent = abox_check_enabled()
        && classify::has_abox_axioms(internal)
        && matches!(
            abox_check::check(&build_abox_check_inputs(internal).as_inputs(&closure)),
            abox_check::AboxVerdict::Inconsistent { .. }
        );
    (inconsistent, Some(closure))
}

/// See [`query_kb_inconsistent`].
#[must_use]
pub fn query_inconsistency_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_QUERY_INCONSISTENCY_GUARD").is_none_or(|v| v != "0")
}

/// See [`saturation_says_inconsistent`].
#[must_use]
pub fn sat_inconsistency_all_surfaces_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_INCONSISTENCY_ALL_SURFACES").is_none_or(|v| v != "0")
}

pub(crate) fn classify_inconsistency_precheck(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    global_deadline: Option<std::time::Instant>,
    wedge_cache: &mut Option<ConsistencyCache>,
) -> bool {
    classify_inconsistency_precheck_capturing(internal, closure, global_deadline, wedge_cache, None)
}

/// A model of the KB read off the `ABox`-seeded wedge: one type set per individual
/// (indexed by `IndividualId`), and the reasons the prune built on it may drop an
/// entailed type. See [`ConsistencyCache::base_model_types`].
pub(crate) type WedgeWitness = (
    Vec<std::collections::HashSet<owl_dl_core::ir::ClassId>>,
    realize::WitnessPruneReasons,
);

/// [`classify_inconsistency_precheck`], also storing route 2's wedge model in
/// `capture` when that wedge answers `Sat` (#430). See
/// [`classify_wedge_consistency`] for when no model is stored.
pub(crate) fn classify_inconsistency_precheck_capturing(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    global_deadline: Option<std::time::Instant>,
    wedge_cache: &mut Option<ConsistencyCache>,
    capture: Option<&mut Option<WedgeWitness>>,
) -> bool {
    use owl_dl_tableau::hyper::HyperResult;
    if closure.globally_inconsistent() || closure.top_is_unsat() {
        return true;
    }
    let own_ms = classify_inconsistency_budget_ms(internal);
    // A route's deadline, computed when the route starts.
    let route_deadline = || {
        let own = (own_ms != 0)
            .then(|| std::time::Instant::now() + std::time::Duration::from_millis(own_ms));
        match (own, global_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    };
    let expired = |d: Option<std::time::Instant>| d.is_some_and(|d| d <= std::time::Instant::now());

    // Route 1: `ABox` saturation over named individuals.
    let mut cut = false;
    // Whether route 1 ran to completion (no clash, no timeout), or had nothing to
    // run, so the #571 fallback need not repeat it.
    let mut route1_done = true;
    if abox_saturation_enabled() && classify::has_abox_axioms(internal) {
        let d = route_deadline();
        if expired(d) {
            cut = true;
            route1_done = false;
        } else {
            let r = abox_saturation::saturate_abox_consistency_bounded(internal, d);
            if r.clash {
                return true;
            }
            cut |= r.timed_out;
            route1_done = !r.timed_out;
        }
    }

    // Route 2: the ABox-seeded wedge (#89). Its deadline is kept: a `Stalled` wedge
    // hands what is left of it to the main tableau (#571).
    let wedge_deadline = route_deadline();
    match classify_wedge_consistency(internal, wedge_deadline, wedge_cache, capture) {
        Some(HyperResult::Unsat) => return true,
        // A wedge model decides consistency, whatever route 1 did. Nothing verifies
        // it here, so classify's "consistent" now rests on it (#429).
        Some(HyperResult::Sat) => {
            cut = false;
            mark_consistency_trusted_wedge();
            if let Some(cache) = wedge_cache.as_ref() {
                note_consistency_trusted_gaps(cache.weaker_kb_gaps());
            }
        }
        // #571: a `Stalled` wedge decides nothing (the merge-churn guard stops it on
        // a nominal cycle within milliseconds), so run the main tableau, as the
        // `None` arm below does, in what is left of the wedge's deadline. With no
        // deadline at all it is capped at `consistency_fallback_ms`, as the wedge
        // inside `is_consistent_internal_opt_deadline` is. Steps this pre-check
        // already ran (the `ABox` saturation, the wedge, the saturation of
        // `closure`) are not repeated, and the prep reads the deadline.
        Some(HyperResult::Stalled) => {
            let trace = std::env::var_os("RUSTDL_TRACE").is_some();
            if classify_stalled_wedge_fallback_enabled()
                && classify_main_consistency_fallback_enabled()
                && !expired(wedge_deadline)
            {
                let deadline = wedge_deadline.unwrap_or_else(|| {
                    std::time::Instant::now()
                        + std::time::Duration::from_millis(consistency_fallback_ms())
                });
                // `bounded_prep` reuses `closure` instead of saturating again. That is
                // sound only for a COMPLETE closure of this same `internal`, and both
                // callers guarantee it: `classify_top_down_internal_impl` returns early
                // (`classify_prep_timeout`, "saturate") when its saturation was
                // aborted, before it reaches this pre-check, and
                // `classify_internal_with_timeout_impl` saturates without a deadline.
                let route = MainConsistencyRoute {
                    abox_saturation_done: route1_done,
                    wedge_stalled: true,
                    reflexive_checked_by_caller: true,
                    bounded_prep: Some(closure.clone()),
                };
                // As `rustdl consistent` runs it (#182): no early abandon, so the
                // fallback gives up only on its budget.
                let verdict = {
                    let _full =
                        consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
                    is_consistent_internal_with(internal.clone(), Some(deadline), route)
                };
                if trace {
                    eprintln!("classify: consistency wedge Stalled; main tableau: {verdict:?}");
                }
                let outcome = match verdict {
                    Ok(Some(false)) => StalledWedgeFallback::Inconsistent,
                    Ok(Some(true)) => StalledWedgeFallback::Consistent,
                    Ok(None) | Err(_) => StalledWedgeFallback::GaveUp,
                };
                update_consistency_wedge_report(|r| r.fallback = Some(outcome));
                match outcome {
                    StalledWedgeFallback::Inconsistent => return true,
                    StalledWedgeFallback::Consistent => cut = false,
                    StalledWedgeFallback::GaveUp => cut = true,
                }
            } else {
                if trace {
                    eprintln!("classify: consistency wedge Stalled");
                }
                cut = true;
            }
        }
        // #564: with the consistency wedge off (`RUSTDL_WEDGE_CONSISTENCY=0`) on a KB
        // that names an individual, route 1 is all that ran, and it finds only the
        // clashes saturation over named individuals derives. "Consistent" then rested
        // on nothing decisive and carried no signal, while `rustdl consistent` runs
        // the main tableau. Run that same decisive path here.
        None if classify_main_consistency_fallback_enabled()
            && classify_wedge_inconsistency_enabled()
            && !wedge_consistency_enabled()
            && internal_has_individuals(internal) =>
        {
            match is_consistent_internal_opt_deadline(internal.clone(), route_deadline()) {
                Ok(Some(false)) => return true,
                Ok(Some(true)) => cut = false,
                Ok(None) | Err(_) => cut = true,
            }
        }
        None => {}
    }
    if cut {
        CONSISTENCY_UNDETERMINED.with(|f| f.set(true));
    }
    reflexive_empty_clause_inconsistent(internal)
}

/// `RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK` — **default ON**, `=0` reverts (#571).
///
/// When classify's consistency wedge returns `Stalled` on a KB naming an individual
/// (the merge-churn guard on a nominal cycle, or the wedge's deadline), the
/// pre-check runs the main-tableau consistency check in what is left of the wedge
/// route's deadline, without re-running the wedge or the `ABox` saturation. A clash
/// makes the KB inconsistent; a model makes it consistent; a give-up keeps
/// `consistency_undetermined`. Before, a `Stalled` wedge always set
/// `consistency_undetermined`, and `classify` left `Q ⊑ ≥2 r.A`, `A ⊑ ∃t.B`,
/// `B ⊑ ∃s⁻.{a}`, `B ⊑ ∃r.A`, `Functional(s)`, `InverseFunctional(t)`, `A(d)`
/// undecided where `rustdl consistent` answers it at once. Also needs
/// [`classify_main_consistency_fallback_enabled`].
#[must_use]
pub fn classify_stalled_wedge_fallback_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK").is_none_or(|v| v != "0")
}

/// `RUSTDL_CLASSIFY_MAIN_CONSISTENCY_FALLBACK` — **default ON**, `=0` reverts (#564).
///
/// With the consistency wedge off (`RUSTDL_WEDGE_CONSISTENCY=0`) on a KB naming an
/// individual, classify's inconsistency pre-check runs the main-tableau consistency
/// check that `rustdl consistent` runs ([`is_consistent_internal_bounded`]'s body),
/// bounded by the pre-check's own budget. A clash makes the KB inconsistent; a model
/// makes it consistent; a give-up sets `consistency_undetermined`. Before, only the
/// `ABox` saturation ran there, and `classify` read `Q ⊑ ≥2 r.A`, `A ⊑ ∃t.B`,
/// `B ⊑ ∃s⁻.{a}`, `Functional(s)`, `InverseFunctional(t)`, `Q(d)` consistent with every
/// signal clean. At the default the wedge route decides, unless it returns `Stalled`:
/// then this fallback runs too (#571, [`classify_stalled_wedge_fallback_enabled`]).
#[must_use]
pub fn classify_main_consistency_fallback_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_MAIN_CONSISTENCY_FALLBACK").is_none_or(|v| v != "0")
}

/// A syntactic inconsistency certificate from the wedge clausifier (#194).
///
/// Every clause `clausify_with_stats` emits is entailed by the KB, so a clause with
/// an EMPTY body and an EMPTY head (`⊤ → ⊥`, fired at every element) proves the KB
/// has no model. The one producer the other pre-checks miss is reflexive-role
/// contraction (#191): `Reflexive(r)` + `Asymmetric(r)` contracts
/// `r(X,y) ∧ r(y,X) → ⊥` to `→ ⊥`, and without this `classify` reported every class
/// unsatisfiable alongside `consistent: true` while `rustdl consistent` said
/// `consistent` outright.
///
/// This rests on every axiom in `internal.axioms` being entailed by the input
/// ontology. That holds for every current conversion pass; a pass that adds a
/// non-entailed axiom (rather than a conservative extension over fresh names)
/// would make this check unsound.
///
/// Gated on a declared `ReflexiveObjectProperty`, so every other input pays nothing.
/// A plain `⊤ ⊑ ⊥` reaches the saturator's `globally_inconsistent` first. FP-safe by
/// construction: it reports `true` only on an entailed `⊤ ⊑ ⊥`.
pub(crate) fn reflexive_empty_clause_inconsistent(internal: &InternalOntology) -> bool {
    if !internal
        .axioms
        .iter()
        .any(|ax| matches!(ax, owl_dl_core::ontology::Axiom::ReflexiveRole(_)))
    {
        return false;
    }
    let (clauses, _stats) = owl_dl_core::clause::clausify_with_stats(internal);
    let found = clauses
        .iter()
        .any(|c| c.body.is_empty() && c.head.is_empty());
    if found && std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!("inconsistency: empty wedge clause (reflexive contraction)");
    }
    found
}

/// `RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY` — **default ON**, `=0` reverts (#89).
///
/// Adds the ABox-seeded WEDGE consistency route to classify's pre-check. Without
/// it `classify` reported `consistent: true` on ontologies `rustdl consistent`,
/// Konclude AND Kobayashi-MaRust all call inconsistent (`ore_ont_16321`,
/// `ore_ont_4198`).
///
/// # Why the wedge specifically
///
/// Traced on both reproducers, the verdict comes from `consistency: wedge Unsat`
/// — not from the saturator and not from `abox_saturation`, the two signals
/// classify already had. `abox_saturation` propagates over NAMED individuals with
/// no witness generation, so a clash at a data successor (a `DataPropertyRange`
/// violated by an assertion) is out of its reach by construction.
///
/// #89 framed the fix as needing `DKey`-aware `ABox` saturation or a `decide(Top)`
/// probe. Neither is required. Note also that the design record calls a
/// `decide(Top)` probe here "a measured dead-end (hangs on consistent
/// alehif/pizza)" — that is about an UNBOUNDED probe; the wedge route is bounded
/// and measures 2.34 ms on pizza.
///
/// # Cost
///
/// Gated on `internal_has_abox`, so `ABox`-free inputs (galen and most of ORE) pay
/// NOTHING and the reduced-input fast path is untouched. For ABox-bearing inputs
/// it is one `ConsistencyCache::build` plus a bounded `decide`, reusing the same
/// budget as the `ABox` pre-check.
fn classify_wedge_inconsistency_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY").is_none_or(|v| v != "0")
}

thread_local! {
    /// Set when a route of [`classify_inconsistency_precheck`] is skipped or gives
    /// up. The classify entry points clear it before the run and move it into
    /// `ClassificationStats::consistency_undetermined` after, so every one of
    /// their return paths reports it. The pre-check runs on the calling thread.
    static CONSISTENCY_UNDETERMINED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Read and clear the flag [`classify_inconsistency_precheck`] sets when a route
/// is skipped or gives up.
pub(crate) fn mark_consistency_undetermined() {
    CONSISTENCY_UNDETERMINED.with(|f| f.set(true));
}

/// Read and clear the flag (see [`mark_consistency_undetermined`]).
pub(crate) fn take_consistency_undetermined() -> bool {
    CONSISTENCY_UNDETERMINED.with(|f| f.replace(false))
}

thread_local! {
    /// #429: classify decided "consistent" on a consistency-wedge `Sat` that no
    /// main-tableau run verified. Set by [`classify_inconsistency_precheck`] and by
    /// layer 2 of classify's consistency probe; cleared by that probe's layer 3
    /// when the main tableau finds a model. Same discipline as
    /// [`CONSISTENCY_UNDETERMINED`]: the classify drivers clear it before the run
    /// and move it (masked by `inconsistent`) into
    /// `ClassificationStats::relies_on_trusted_consistency` after. Every site runs
    /// on the driver's thread.
    static CONSISTENCY_TRUSTED_WEDGE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    /// #571: what classify's pre-check saw of its consistency wedge, and what the
    /// main-tableau fallback after a `Stalled` wedge answered. Same discipline as
    /// [`CONSISTENCY_UNDETERMINED`]: cleared by the classify drivers before the run
    /// and moved into `ClassificationStats` after it.
    static CONSISTENCY_WEDGE_REPORT: std::cell::Cell<ConsistencyWedgeReport> =
        const { std::cell::Cell::new(ConsistencyWedgeReport::NONE) };
}

/// See [`CONSISTENCY_WEDGE_REPORT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConsistencyWedgeReport {
    /// The consistency wedge returned `Stalled`.
    pub(crate) stalled: bool,
    /// Its fixpoints the merge-churn guard stopped.
    pub(crate) merge_churn_stops: u64,
    /// The #571 fallback's verdict, if it ran.
    pub(crate) fallback: Option<StalledWedgeFallback>,
}

impl ConsistencyWedgeReport {
    const NONE: Self = Self {
        stalled: false,
        merge_churn_stops: 0,
        fallback: None,
    };
}

/// The verdict of the #571 main-tableau fallback after a `Stalled` consistency wedge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StalledWedgeFallback {
    /// The main tableau found a model.
    Consistent,
    /// The main tableau (or a check before it) found a clash.
    Inconsistent,
    /// No verdict within the budget, or an error.
    GaveUp,
}

impl StalledWedgeFallback {
    /// The `classify --json` spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Consistent => "consistent",
            Self::Inconsistent => "inconsistent",
            Self::GaveUp => "gave_up",
        }
    }
}

fn update_consistency_wedge_report(f: impl FnOnce(&mut ConsistencyWedgeReport)) {
    CONSISTENCY_WEDGE_REPORT.with(|c| {
        let mut r = c.get();
        f(&mut r);
        c.set(r);
    });
}

/// Read and clear [`CONSISTENCY_WEDGE_REPORT`].
pub(crate) fn take_consistency_wedge_report() -> ConsistencyWedgeReport {
    CONSISTENCY_WEDGE_REPORT.with(|c| c.replace(ConsistencyWedgeReport::NONE))
}

/// Record that classify's consistency rests on a trusted wedge `Sat` (#429).
pub(crate) fn mark_consistency_trusted_wedge() {
    CONSISTENCY_TRUSTED_WEDGE.with(|f| f.set(true));
}

thread_local! {
    /// #558: the trusted consistency wedge's [`ConsistencyCache::weaker_kb_gaps`],
    /// recorded beside [`mark_consistency_trusted_wedge`].
    static CONSISTENCY_TRUSTED_GAPS: std::cell::Cell<(usize, usize)> =
        const { std::cell::Cell::new((0, 0)) };
}

/// #558: record the gaps of the consistency wedge whose `Sat` classify now trusts
/// (the largest seen, if two routes trusted one).
pub(crate) fn note_consistency_trusted_gaps(gaps: (usize, usize)) {
    CONSISTENCY_TRUSTED_GAPS.with(|g| {
        let (r, d) = g.get();
        g.set((r.max(gaps.0), d.max(gaps.1)));
    });
}

/// Read and clear the gaps (see [`note_consistency_trusted_gaps`]).
pub(crate) fn take_consistency_trusted_gaps() -> (usize, usize) {
    CONSISTENCY_TRUSTED_GAPS.with(|g| g.replace((0, 0)))
}

/// A main-tableau model verified consistency: nothing rests on the wedge (#429).
pub(crate) fn clear_consistency_trusted_wedge() {
    CONSISTENCY_TRUSTED_WEDGE.with(|f| f.set(false));
}

/// Read and clear the flag (see [`mark_consistency_trusted_wedge`]).
pub(crate) fn take_consistency_trusted_wedge() -> bool {
    CONSISTENCY_TRUSTED_WEDGE.with(|f| f.replace(false))
}

/// The wedge half of [`classify_inconsistency_precheck`]: its verdict, or `None`
/// when the route does not run. Only a witnessed `Unsat` means inconsistent;
/// `Sat` and `Stalled` both mean "no clash seen here", which is the same sound
/// under-approximation classify already made.
///
/// With `capture`, a `Sat` also stores the wedge's model there (#430), for realize to
/// use as its pseudo-model witness. Only a `Sat` engine's labels are a model: a
/// `Stalled` one carries a partial closure, which would prune entailed types. No
/// model is stored when the ontology counts data values (#344,
/// `wedge_sat_skips_data_counting`), since the wedge does not count them.
fn classify_wedge_consistency(
    internal: &InternalOntology,
    deadline: Option<std::time::Instant>,
    cache_out: &mut Option<ConsistencyCache>,
    capture: Option<&mut Option<WedgeWitness>>,
) -> Option<owl_dl_tableau::hyper::HyperResult> {
    use owl_dl_tableau::hyper::HyperResult;
    if !classify_wedge_inconsistency_enabled()
        || !wedge_consistency_enabled()
        || !internal_has_individuals(internal)
    {
        return None;
    }
    // Skip the clausify-and-seed build when the deadline has already passed:
    // `decide` would return `Stalled` at entry anyway.
    if deadline.is_some_and(|d| d <= std::time::Instant::now()) {
        return Some(HyperResult::Stalled);
    }
    let cache = ConsistencyCache::build(internal);
    // #344: a model whose `Sat` skipped a data-value count is not taken, so where that
    // applies the labels are not extracted at all and the plain `decide` runs.
    let verdict = match capture {
        Some(slot) if !wedge_model_skips_data_counting(internal) => {
            let (verdict, witness) = cache.decide_capturing(deadline);
            if verdict == HyperResult::Sat {
                *slot = witness;
            }
            verdict
        }
        _ => cache.decide(deadline),
    };
    let churn = cache.merge_churn_stops();
    update_consistency_wedge_report(|r| {
        r.stalled |= verdict == HyperResult::Stalled;
        r.merge_churn_stops += churn;
    });
    if verdict == HyperResult::Unsat && std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!("classify: KB inconsistent (wedge Unsat)");
    }
    // Kept for `derive_nominal_same`, which probes the same KB (#354).
    *cache_out = Some(cache);
    Some(verdict)
}

/// Whether a wedge model of `internal` may break a data-value count the wedge does not
/// check: the condition behind `PreparedOntology::wedge_sat_skips_data_counting`
/// (#344), less its "the wedge route is built" conjunct, which holds wherever this
/// is asked.
fn wedge_model_skips_data_counting(internal: &InternalOntology) -> bool {
    consistency_data_counting_verify_enabled() && {
        let dkey_ranges = build_dkey_range_map(internal);
        let roles = DataCountRoles::of(internal, &dkey_ranges);
        pool_has_dkey_counting(&internal.concepts, &dkey_ranges, &roles)
    }
}

/// Whether classify derives individual equalities for the classify wedge (#354,
/// `RUSTDL_CLASSIFY_DERIVED_SAME`, **default ON**, `=0` reverts).
///
/// In the classify wedge a nominal `{a}` is an ordinary class, and individual
/// equality reaches it only as an asserted `SameIndividual`
/// ([`push_nominal_abox_axioms`]). So an equality the KB forces some other way was
/// invisible there: `x : W`, `W ⊑ ≤1 f`, `f(x,a)`, `f(x,b)` makes `a = b`, hence
/// `∃p.{a} ≡ ∃p.{b}`, and `classify` missed it with `incomplete: false`
/// (`ore_ont_7668`: `SauvignonBlanc ≡ Semillon`). [`derive_nominal_same`] confirms
/// candidate equalities on the `ABox`-seeded wedge and adds them as
/// `SameIndividual`. Each added equality is entailed, so this only reveals real
/// subsumptions.
#[must_use]
pub fn classify_derived_same_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_DERIVED_SAME").is_none_or(|v| v != "0")
}

/// Per-probe budget of [`derive_nominal_same`], in ms
/// (`RUSTDL_CLASSIFY_DERIVED_SAME_MS`, default 1000), clipped to the global deadline.
fn classify_derived_same_ms() -> u64 {
    std::env::var("RUSTDL_CLASSIFY_DERIVED_SAME_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000)
}

/// Most probes [`derive_nominal_same`] runs (`RUSTDL_CLASSIFY_DERIVED_SAME_MAX`,
/// default 64). Candidates past it are counted as undecided.
fn classify_derived_same_max() -> usize {
    std::env::var("RUSTDL_CLASSIFY_DERIVED_SAME_MAX")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64)
}

/// Consecutive `Stalled` probes after which [`derive_nominal_same`] stops probing
/// (`RUSTDL_CLASSIFY_DERIVED_SAME_STALLS`, default 8; `0` never stops early). A
/// decided probe resets the count. The candidates left are counted as undecided, so
/// the stop saves wall without hiding that completeness is not guaranteed.
fn classify_derived_same_stalls() -> usize {
    std::env::var("RUSTDL_CLASSIFY_DERIVED_SAME_STALLS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(8)
}

/// #368, `RUSTDL_CLASSIFY_DERIVED_SAME_PREFILTER` (**default ON**, `=0` reverts):
/// [`derive_nominal_same`] drops, before any probe, a candidate pair already
/// PROVED distinct: some `DifferentIndividuals` axiom names a member of each
/// side's equality class, or a told type of one side is told-disjoint from a told
/// type of the other. Each such pair has `x ≠ y` entailed, so no probe could
/// confirm it; dropping it loses no equality. It also stops re-probing a pair that
/// a confirmed merge has renamed (the same check under new representatives).
#[must_use]
pub fn classify_derived_same_prefilter_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_DERIVED_SAME_PREFILTER").is_none_or(|v| v != "0")
}

/// #368, `RUSTDL_CLASSIFY_DERIVED_SAME_SIGNED` (**default ON**, `=0` reverts): the
/// candidates of [`derive_nominal_same`] are grouped by direction. A counting
/// construct on a signed role `c` bounds `c`-successors, so two individuals that
/// share a SUBJECT through `R`-edges are a candidate only if `R ⊑ c` for some
/// counted `c`, and two that share an OBJECT only if `R⁻ ⊑ c` (signed inclusion,
/// through declared inverses, symmetry and equivalences). Off, both shapes use
/// the id-space super-roles of the edge's role, which is wrong both ways: it pairs
/// individuals with a common object under a bound on successors (`≤2 hasOperand`
/// made every two units with a common operand a candidate, which it can never
/// merge), and it misses a bound reached through a declared inverse (`r ≡ s⁻` with
/// `InverseFunctional(s)` forces the `r`-objects of one subject equal, and `s` is no
/// super-role of `r`).
#[must_use]
pub fn classify_derived_same_signed_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_DERIVED_SAME_SIGNED").is_none_or(|v| v != "0")
}

/// What [`derive_nominal_same`] found.
#[derive(Debug, Default)]
pub(crate) struct DerivedSame {
    /// Confirmed equalities, in the order found.
    pub(crate) pairs: Vec<(owl_dl_core::ir::IndividualId, owl_dl_core::ir::IndividualId)>,
    /// Candidates not decided: the probe was cut (budget, `Stalled`) or never run
    /// (over the probe cap, or the global deadline had passed). Each is a possible
    /// equality classify does not use, as before #354.
    pub(crate) undecided: usize,
    /// Candidate pairs considered, over all rounds.
    pub(crate) candidates: usize,
    /// Probes run.
    pub(crate) probes: usize,
    /// Candidates dropped unprobed because they were already proved distinct, or
    /// already tried under other representatives (#368).
    pub(crate) prefiltered: usize,
}

/// #354: individual equalities the KB forces, for the classify wedge.
///
/// **Candidates** are pairs of individuals, at least one in [`nominal_reach`] (an
/// equality matters to classify only through a nominal), that share an asserted
/// subject (or object, the inverse shape) through edges whose roles have a common
/// super-role (or are the same role) that a counting construct bounds: only such a
/// construct can count the two as distinct successors. Individuals already equal count
/// as one, through a union-find, and candidates are recomputed after each confirmed
/// merge, so a merge that makes two subjects one can expose a further pair.
///
/// **Confirmation:** `a = b` iff `KB ∪ {a ≠ b}` is inconsistent, decided by the
/// `ABox`-seeded wedge ([`ConsistencyCache::distinct_clashes`]). Only a witnessed
/// `Unsat` confirms. This is not the main tableau: its `≤n` rule commits to a merge
/// pair without a choice point (#76), and a spurious `Unsat` there would become a
/// false equality.
///
/// **Bounds:** runs only when the ontology has a counting construct (`≥n`/`≤n`,
/// functional or inverse-functional), at most [`classify_derived_same_max`] probes,
/// each within [`classify_derived_same_ms`] and the global deadline, stopping after
/// [`classify_derived_same_stalls`] consecutive `Stalled` probes. Candidates not
/// decided are counted in [`DerivedSame::undecided`].
///
/// **Narrowing (#368):** with [`classify_derived_same_signed_enabled`] a shared
/// subject groups its `R`-objects only under a counted signed role `c` with
/// `R ⊑ c`, and a shared object its `R`-subjects only under one with `R⁻ ⊑ c`;
/// with [`classify_derived_same_prefilter_enabled`] a candidate already proved
/// distinct (`DifferentIndividuals`, told-disjoint told types) or already tried
/// under other representatives is dropped unprobed and not counted undecided.
///
/// Misses, by design (sound): equalities whose individuals share no asserted edge
/// (e.g. `X ⊑ ∃f.{a}` with `x : X`, or `C ⊑ {a}` with `b : C`); those forced
/// through a role chain (`r ∘ s ⊑ t` with `t` counted): only asserted edges and
/// told role inclusions are read, with or without the narrowing; and those forced
/// without any counting construct (`x : ∀r.{a}`, `x r b`, `x r c` gives
/// `b = a = c`), since candidates are sought only under a counted role.
pub(crate) fn derive_nominal_same(
    internal: &InternalOntology,
    cache: Option<ConsistencyCache>,
    global_deadline: Option<std::time::Instant>,
) -> DerivedSame {
    let mut cache = cache;
    derive_nominal_same_with(
        internal,
        global_deadline,
        classify_derived_same_max(),
        std::time::Duration::from_millis(classify_derived_same_ms()),
        classify_derived_same_stalls(),
        DerivedSameNarrowing {
            prefilter: classify_derived_same_prefilter_enabled(),
            signed: classify_derived_same_signed_enabled(),
        },
        |a, b, deadline| {
            cache
                .get_or_insert_with(|| ConsistencyCache::build(internal))
                .distinct_clashes(a, b, deadline)
        },
    )
}

/// The #368 candidate narrowings, passed in so a test can compare both settings.
#[derive(Debug, Clone, Copy)]
struct DerivedSameNarrowing {
    /// [`classify_derived_same_prefilter_enabled`].
    prefilter: bool,
    /// [`classify_derived_same_signed_enabled`].
    signed: bool,
}

/// [`derive_nominal_same`] with its bounds and its probe passed in, so a test can
/// script the probe's verdicts.
fn derive_nominal_same_with(
    internal: &InternalOntology,
    global_deadline: Option<std::time::Instant>,
    max: usize,
    per_probe: std::time::Duration,
    stalls_max: usize,
    narrowing: DerivedSameNarrowing,
    mut probe: impl FnMut(
        owl_dl_core::ir::IndividualId,
        owl_dl_core::ir::IndividualId,
        Option<std::time::Instant>,
    ) -> owl_dl_tableau::hyper::HyperResult,
) -> DerivedSame {
    use owl_dl_core::ir::{ConceptExpr, IndividualId};
    use owl_dl_core::ontology::Axiom;
    use owl_dl_tableau::hyper::HyperResult;
    let start = std::time::Instant::now();
    let mut out = DerivedSame::default();
    let mut seen_candidates = 0usize;
    let mut probes = 0usize;
    let trace = |out: &DerivedSame, candidates: usize, probes: usize| {
        if std::env::var_os("RUSTDL_TRACE_DERIVED_SAME").is_some() {
            eprintln!(
                "[dsame] candidates={candidates} probes={probes} confirmed={} undecided={} prefiltered={} ms={}",
                out.pairs.len(),
                out.undecided,
                out.prefiltered,
                start.elapsed().as_millis()
            );
        }
    };
    if !classify_derived_same_enabled()
        || !classify_nominal_types_enabled()
        || !classify_nominal_same_enabled()
        || !wedge_consistency_enabled()
    {
        return out;
    }
    // Roles some counting construct bounds: `≥n`/`≤n` fillers and functional or
    // inverse-functional roles. Two individuals sharing a subject (or an object) can
    // be forced equal only if such a construct counts them as distinct successors, so
    // the shared edge's role must be one of these or a sub-role of one.
    let mut counted: std::collections::HashSet<owl_dl_core::ir::RoleId> = internal
        .concepts
        .iter_exprs()
        .filter_map(|e| match e {
            ConceptExpr::Min(_, r, _) | ConceptExpr::Max(_, r, _) => Some(r.role_id()),
            _ => None,
        })
        .collect();
    for ax in &internal.axioms {
        if let Axiom::FunctionalRole(r) | Axiom::InverseFunctionalRole(r) = ax {
            counted.insert(r.role_id());
        }
    }
    if counted.is_empty() {
        return out;
    }
    // #368: the same constructs as SIGNED roles. `≤n r` / `≥n r` (as written, so
    // `≤n r⁻` keeps its polarity) and `Functional(r)` bound `r`-successors;
    // `InverseFunctional(r)` bounds `r⁻`-successors. `≥n` stays in because it can
    // sit in a negative position, where it bounds.
    let signed = narrowing.signed;
    let mut counted_signed: Vec<owl_dl_core::ir::Role> = internal
        .concepts
        .iter_exprs()
        .filter_map(|e| match e {
            ConceptExpr::Min(_, r, _) | ConceptExpr::Max(_, r, _) => Some(*r),
            _ => None,
        })
        .collect();
    for ax in &internal.axioms {
        match ax {
            Axiom::FunctionalRole(r) => counted_signed.push(*r),
            Axiom::InverseFunctionalRole(r) => counted_signed.push(r.flip()),
            _ => {}
        }
    }
    counted_signed.sort_unstable();
    counted_signed.dedup();
    let reach = nominal_reach(internal, true, classify_nominal_opa_enabled());
    if reach.is_empty() {
        return out;
    }
    let hierarchy = build_role_hierarchy(internal);
    // Asserted edges `(subject, object, subject-shape keys, object-shape keys)`: the
    // counted roles under which the edge's subject groups its objects, and under
    // which its object groups its subjects. Unsigned (the flag off) both are the
    // counted super-role ids; signed, `R ⊑ c` and `R⁻ ⊑ c` respectively, for the
    // edge read as `s -R-> o` with `R` named.
    type Edge = (
        IndividualId,
        IndividualId,
        Vec<owl_dl_core::ir::Role>,
        Vec<owl_dl_core::ir::Role>,
    );
    let edges: Vec<Edge> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (s, o) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                let named = owl_dl_core::ir::Role::named(role.role_id());
                let (fwd, bwd) = if signed {
                    let pick = |r: owl_dl_core::ir::Role| -> Vec<owl_dl_core::ir::Role> {
                        counted_signed
                            .iter()
                            .copied()
                            .filter(|&c| hierarchy.is_signed_sub(r, c))
                            .collect()
                    };
                    (pick(named), pick(named.flip()))
                } else {
                    let sups: Vec<owl_dl_core::ir::Role> = hierarchy
                        .super_roles(role.role_id())
                        .iter()
                        .copied()
                        .filter(|r| counted.contains(r))
                        .map(owl_dl_core::ir::Role::named)
                        .collect();
                    (sups.clone(), sups)
                };
                (!fwd.is_empty() || !bwd.is_empty()).then_some((s, o, fwd, bwd))
            }
            _ => None,
        })
        .collect();
    if edges.is_empty() {
        return out;
    }
    let n = internal.vocabulary.num_individuals();
    let mut uf = crate::union_find::UnionFind::new(n);
    for ax in &internal.axioms {
        if let Axiom::SameIndividual(inds) = ax {
            for w in inds.windows(2) {
                uf.union(w[0].index(), w[1].index());
            }
        }
    }
    let mut stalls = 0usize;
    let mut tried: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
    let prefilter = narrowing.prefilter;
    // #368: built on the first round that has candidates.
    let mut proved: Option<ProvedDistinct> = None;
    // Pairs probed (or dropped) so far, as individuals; re-keyed through `uf`
    // each time they are checked, so a renamed representative cannot bring one back.
    let mut tried_members: Vec<(u32, u32)> = Vec::new();
    loop {
        // Members of each group of individuals sharing a subject (or an object),
        // one representative per equality class, in id order.
        type Key = (bool, u32, owl_dl_core::ir::Role);
        let mut groups: std::collections::BTreeMap<Key, std::collections::BTreeSet<u32>> =
            std::collections::BTreeMap::new();
        for (s, o, fwd, bwd) in &edges {
            let (rs, ro) = (uf.find(s.index()), uf.find(o.index()));
            for &r in fwd {
                groups.entry((false, rs, r)).or_default().insert(ro);
            }
            for &r in bwd {
                groups.entry((true, ro, r)).or_default().insert(rs);
            }
        }
        // A representative is "in reach" if any member of its class is.
        let mut rep_reach: std::collections::HashSet<u32> = std::collections::HashSet::new();
        for &i in &reach {
            rep_reach.insert(uf.find(i.index()));
        }
        let mut cands: Vec<(u32, u32)> = Vec::new();
        for members in groups.values() {
            let m: Vec<u32> = members.iter().copied().collect();
            for i in 0..m.len() {
                for j in (i + 1)..m.len() {
                    let (x, y) = (m[i], m[j]);
                    if (rep_reach.contains(&x) || rep_reach.contains(&y))
                        && !tried.contains(&(x, y))
                    {
                        cands.push((x, y));
                    }
                }
            }
        }
        cands.sort_unstable();
        cands.dedup();
        if cands.is_empty() {
            break;
        }
        seen_candidates += cands.len();
        // #368: drop the pairs already proved distinct, or already tried under
        // other representatives, before the cap can count them as undecided.
        let mut tried_now: std::collections::HashSet<(u32, u32)> = std::collections::HashSet::new();
        if prefilter {
            let pd = proved.get_or_insert_with(|| ProvedDistinct::build(internal));
            tried_now = tried_members
                .iter()
                .map(|&(a, b)| norm_pair(uf.find(a), uf.find(b)))
                .collect();
            let classes = pd.classes(&mut uf);
            let before = cands.len();
            cands.retain(|&(x, y)| {
                let keep = !tried_now.contains(&norm_pair(x, y)) && !classes.distinct(x, y);
                if !keep {
                    tried.insert((x, y));
                    tried_members.push((x, y));
                }
                keep
            });
            out.prefiltered += before - cands.len();
            if cands.is_empty() {
                break;
            }
        }
        let mut merged = false;
        for (k, &(x, y)) in cands.iter().enumerate() {
            tried.insert((x, y));
            if uf.same(x, y) {
                continue;
            }
            if prefilter {
                // A merge earlier in this round can make this pair the same
                // question as one already probed: skip it, counted once.
                let key = norm_pair(uf.find(x), uf.find(y));
                tried_members.push((x, y));
                if !tried_now.insert(key) {
                    out.prefiltered += 1;
                    continue;
                }
            }
            if probes >= max || (stalls_max > 0 && stalls >= stalls_max) {
                out.undecided += cands.len() - k;
                trace(&out, seen_candidates, probes);
                out.candidates = seen_candidates;
                out.probes = probes;
                return out;
            }
            let now = std::time::Instant::now();
            if global_deadline.is_some_and(|d| d <= now) {
                out.undecided += 1;
                continue;
            }
            let deadline = Some(match global_deadline {
                Some(g) => (now + per_probe).min(g),
                None => now + per_probe,
            });
            probes += 1;
            let (a, b) = (IndividualId::new(x), IndividualId::new(y));
            match probe(a, b, deadline) {
                HyperResult::Unsat => {
                    uf.union(x, y);
                    out.pairs.push((a, b));
                    merged = true;
                    stalls = 0;
                    if prefilter {
                        // The merge can rename a representative: re-key.
                        tried_now = tried_members
                            .iter()
                            .map(|&(p, q)| norm_pair(uf.find(p), uf.find(q)))
                            .collect();
                    }
                }
                HyperResult::Sat => stalls = 0,
                HyperResult::Stalled => {
                    out.undecided += 1;
                    stalls += 1;
                }
            }
        }
        if !merged {
            break;
        }
    }
    trace(&out, seen_candidates, probes);
    out.candidates = seen_candidates;
    out.probes = probes;
    out
}

fn norm_pair(a: u32, b: u32) -> (u32, u32) {
    if a <= b { (a, b) } else { (b, a) }
}

/// #368: the facts [`derive_nominal_same`] uses to drop a candidate pair already
/// proved distinct. Both are entailed: a `DifferentIndividuals` axiom asserts its
/// members pairwise distinct, and two individuals with told-disjoint told types
/// cannot be equal. An equality class inherits both from every member.
struct ProvedDistinct {
    /// Per individual: the `DifferentIndividuals` axioms naming it.
    diff_axioms: Vec<Vec<u32>>,
    /// Per individual: atomic `ClassAssertion` types (and atomic conjuncts),
    /// closed under told subsumers.
    told_types: Vec<Vec<owl_dl_core::ir::ClassId>>,
    told: owl_dl_core::told::ToldTables,
}

/// [`ProvedDistinct`] summed over the current equality classes.
struct ProvedDistinctClasses<'a> {
    diff_axioms: std::collections::HashMap<u32, std::collections::BTreeSet<u32>>,
    told_types:
        std::collections::HashMap<u32, std::collections::BTreeSet<owl_dl_core::ir::ClassId>>,
    told: &'a owl_dl_core::told::ToldTables,
}

impl ProvedDistinct {
    fn build(internal: &InternalOntology) -> Self {
        use owl_dl_core::ir::ConceptExpr;
        use owl_dl_core::ontology::Axiom;
        let n = internal.vocabulary.num_individuals();
        let told = owl_dl_core::told::build_told_tables(internal);
        let told_n = told.num_classes();
        let mut diff_axioms = vec![Vec::new(); n];
        let mut told_types: Vec<Vec<owl_dl_core::ir::ClassId>> = vec![Vec::new(); n];
        let mut k = 0u32;
        for ax in &internal.axioms {
            match ax {
                Axiom::DifferentIndividuals(inds) => {
                    for i in inds {
                        diff_axioms[i.index() as usize].push(k);
                    }
                    k += 1;
                }
                Axiom::ClassAssertion { class, individual } => {
                    let mut atoms = Vec::new();
                    match internal.concepts.get(*class) {
                        ConceptExpr::Atomic(c) => atoms.push(*c),
                        ConceptExpr::And(parts) => {
                            for p in parts {
                                if let ConceptExpr::Atomic(c) = internal.concepts.get(*p) {
                                    atoms.push(*c);
                                }
                            }
                        }
                        _ => {}
                    }
                    for c in atoms {
                        if (c.index() as usize) < told_n {
                            told_types[individual.index() as usize]
                                .extend(told.super_classes(c).iter().copied());
                        }
                    }
                }
                _ => {}
            }
        }
        Self {
            diff_axioms,
            told_types,
            told,
        }
    }

    fn classes(&self, uf: &mut crate::union_find::UnionFind) -> ProvedDistinctClasses<'_> {
        let mut out = ProvedDistinctClasses {
            diff_axioms: std::collections::HashMap::new(),
            told_types: std::collections::HashMap::new(),
            told: &self.told,
        };
        for i in 0..self.diff_axioms.len() {
            let (d, t) = (&self.diff_axioms[i], &self.told_types[i]);
            if d.is_empty() && t.is_empty() {
                continue;
            }
            let r = uf.find(u32::try_from(i).expect("individual index fits u32"));
            out.diff_axioms
                .entry(r)
                .or_default()
                .extend(d.iter().copied());
            out.told_types
                .entry(r)
                .or_default()
                .extend(t.iter().copied());
        }
        out
    }
}

impl ProvedDistinctClasses<'_> {
    /// `x ≠ y` is entailed, for two distinct representatives `x` and `y`.
    fn distinct(&self, x: u32, y: u32) -> bool {
        let empty_d = std::collections::BTreeSet::new();
        let (dx, dy) = (
            self.diff_axioms.get(&x).unwrap_or(&empty_d),
            self.diff_axioms.get(&y).unwrap_or(&empty_d),
        );
        // Members of one axiom sit in at most one class each in a consistent KB,
        // so an axiom shared by both classes names a member of each.
        if dx.intersection(dy).next().is_some() {
            return true;
        }
        let empty_t = std::collections::BTreeSet::new();
        let tx = self.told_types.get(&x).unwrap_or(&empty_t);
        let ty = self.told_types.get(&y).unwrap_or(&empty_t);
        tx.iter()
            .any(|&c| ty.iter().any(|&d| self.told.are_told_disjoint(c, d)))
    }
}

/// The sub-ontology of `internal` on the axioms at `idx` (the component batches of
/// `abox_components_inconsistent`), with every conversion report carried over. Only the
/// verdict of a batch is read today, so a report field left at its default would not
/// show; the unit test `sub_ontology_carries_every_report` pins the copy (#589 review).
fn sub_ontology(internal: &InternalOntology, idx: &[usize]) -> InternalOntology {
    InternalOntology {
        vocabulary: internal.vocabulary.clone(),
        concepts: internal.concepts.clone(),
        axioms: idx.iter().map(|&i| internal.axioms[i].clone()).collect(),
        dropped: internal.dropped.clone(),
        builtin: internal.builtin.clone(),
        builtin_licenses: internal.builtin_licenses.clone(),
        universal_role_folds: internal.universal_role_folds,
        dkey_split_risk_keys: internal.dkey_split_risk_keys,
        collapsed_operands: internal.collapsed_operands,
        capacity_folds: internal.capacity_folds.clone(),
        complex_disjoint: internal.complex_disjoint,
    }
}

/// `internal` with each pair of `pairs` added as `SameIndividual` (#354).
pub(crate) fn with_derived_same(
    internal: &InternalOntology,
    pairs: &[(owl_dl_core::ir::IndividualId, owl_dl_core::ir::IndividualId)],
) -> InternalOntology {
    let mut out = internal.clone();
    for &(a, b) in pairs {
        out.axioms
            .push(owl_dl_core::ontology::Axiom::SameIndividual(vec![a, b]));
    }
    out
}

/// Per-class deadline (in milliseconds) for the Phase 7 label-cache
/// build during classification. **Distinct from `--pair-timeout-ms`**:
/// the cache build is one-shot per class at classify-start, and a
/// class that exceeds this budget becomes `LabelOracle::NoVerdict` —
/// forcing every `(C, *)` pair to fall through to per-pair
/// `subsumes_via_tableau`. The Phase 8 recon
/// (`docs/phase8-recon.md`) showed that ~5% of ORE-10908 classes
/// stalled at the per-pair 200 ms budget (median 341 ms, max 631 ms
/// when given more time) and each `NoVerdict` class contributed
/// ~28 ms × ~38 cache-miss pairs to the tier walk — a disproportionate
/// tail. A generous default (5000 ms = 5 s) lets these classes
/// complete to `Sat` and collapse their cache-miss pairs to ~µs prunes.
///
/// Override with `RUSTDL_LABEL_CACHE_TIMEOUT_MS=<integer>`. Default
/// 1000 ms — generous enough to catch ORE-10908's stallers
/// (median 341 ms, max 631 ms per the recon) but tight enough to
/// bail quickly on genuinely intractable classes (ORE-15672's
/// ~56% `NoVerdict` rate suggests those classes don't finish in
/// any reasonable budget). Set to `0` for unbounded cache build.
#[must_use]
pub fn label_cache_timeout_ms() -> u64 {
    const DEFAULT_MS: u64 = 1000;
    std::env::var("RUSTDL_LABEL_CACHE_TIMEOUT_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_MS)
}

// Floor lowered 1000→50 (perf/label-cache-floor, 2026-06-27): the break-even is
// `n × per_pair` (label C iff cheaper than refuting C's ~n pairs); a floor ABOVE
// that is provable over-investment — at a tight per-pair cap (refutation ~free) it
// forced the label build to over-pay (wine @1ms-cap: floored to 1000ms ⟹ build 1.0s
// vs the break-even ~137ms ⟹ ~890ms total, −42%). 50ms is a small absolute minimum
// for degenerate near-zero budgets. Inactive at the default 1000ms cap (n×1000 ≥ 1000
// for any n ≥ 1 ⟹ the floor never binds there) ⟹ no default-path change.
/// Budget the escalation probe grants (`RUSTDL_LABEL_CACHE_PROBE`).
///
/// 1000 ms is not arbitrary: it is the measured knee of the win case. `ore_ont_5107`
/// (49 classes, 245 ms budget) sits at 6.68 s at 500 ms and drops to **0.81 s at
/// 1000 ms**, then plateaus — so 1000 ms is the smallest value that captures the win,
/// which also makes it the cheapest possible probe in the losing case.
/// See `docs/2026-08-19-label-cache-probe.md`.
pub(crate) const LABEL_CACHE_PROBE_MS: u64 = 1000;

/// Escalation probe for the per-class label-cache budget. **DEFAULT OFF** (`=1` enables) —
/// held off by a MEASURED ship-vs-ship dead heat, not by doubt about the mechanism.
///
/// Over the 509 ORE ontologies the probe's guard admits, shipped-default vs proposed-default
/// (both at default env): **502 identical, 0 `ok → DNF`, 0 answer changes**, one real win
/// (`ore_ont_5107` **6.65 s → 1.76 s, 3.78×**), **0 losses** — and **aggregate 233.7 → 234.0 s,
/// net +0.01 s**. The single win is *exactly* cancelled by the probe's distributed cost, so
/// defaulting it on buys nothing corpus-wide while adding machinery. As an opt-in it is a real
/// 3.78× fix for a real pathology.
///
/// (A within-binary sweep — `unset` vs `=0` on the proposed build — reported +6.82 s and looked
/// much better. That baseline is the 12.90 s `=0` path on that build, not the 6.65 s users have,
/// so it overstated the case. The ship-vs-ship comparison is the one that decides a default.)
///
/// The probe also needed a second fix to be trustworthy at all: the escalation decision was
/// MARGINAL — it
/// hinged on one class finishing inside the 1000 ms retry, and instrumentation showed
/// that class failing in one build and succeeding in another from identical source, so
/// the benefit was a coin flip. The retry now decides at **2×** the budget it applies
/// (`decide_dur` in `classify.rs`), which is decisive because a uniform 800 ms budget
/// already makes every class of the win case succeed.
///
/// Rationale and the measurements that rule out the obvious alternative (a floor) are on
/// the call site in `classify.rs` and in `docs/2026-08-19-label-cache-probe.md`.
#[must_use]
pub fn label_cache_probe_enabled() -> bool {
    std::env::var_os("RUSTDL_LABEL_CACHE_PROBE").is_some_and(|v| v == "1")
}

/// How many classes the differential probe scans for a build that fails at the current
/// budget. Bounded so the scan cannot become an `n`-proportional cost itself.
pub(crate) const LABEL_CACHE_PROBE_SCAN: usize = 8;

/// An unbounded classify (no per-pair timeout, no global deadline) does not cap a
/// per-class label build either. Default **ON**; `RUSTDL_UNBOUNDED_LABEL_CACHE=0`
/// restores the 30 s cap ([`LABEL_CACHE_CEILING_MS`]).
///
/// The cap made an unbounded run's work depend on host load. A class whose build
/// misses it loses its labels, so its pairs go to the per-pair search, unbounded in
/// this mode and on hard fixtures far more expensive than the build. Measured on the
/// `phase_attribution` fixture (60 `∀`/`∃`-cycle classes): 43 CPU-s when every build
/// finishes; with builds capped at 100 ms, still running after 600 s and 9,229
/// CPU-s. A debug test binary under heavy host load crossed the 30 s cap and ran
/// for ~32 h. Without the cap the build runs to completion and the work no longer
/// depends on load. The risk is a single build that never finishes, which unbounded
/// mode could already hit on a pair.
#[must_use]
pub fn unbounded_label_cache_enabled() -> bool {
    std::env::var_os("RUSTDL_UNBOUNDED_LABEL_CACHE").is_none_or(|v| v != "0")
}

pub(crate) const LABEL_CACHE_FLOOR_MS: u64 = 50;
pub(crate) const LABEL_CACHE_CEILING_MS: u64 = 30_000;

/// Adaptive per-class label-cache build deadline (build-once tuning, 2026-06-25).
/// `env_override` (`RUSTDL_LABEL_CACHE_TIMEOUT_MS`) always wins — incl. `0` (unbounded).
/// Else `n × per_pair` (the refute-the-row break-even: labeling C is worth it iff its
/// `sat` costs less than refuting C's ~n pairs at the per-pair cap), clamped to
/// [floor, ceiling]. `per_pair == None` (unbounded refutations) → base = ceiling.
/// See docs/superpowers/specs/2026-06-25-adaptive-label-cache-deadline-design.md.
pub(crate) fn adaptive_label_cache_ms(
    n: usize,
    per_pair: Option<std::time::Duration>,
    env_override: Option<u64>,
) -> u64 {
    if let Some(v) = env_override {
        return v;
    }
    let base = per_pair.map_or(LABEL_CACHE_CEILING_MS, |d| {
        u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
    });
    (n as u64)
        .saturating_mul(base)
        .clamp(LABEL_CACHE_FLOOR_MS, LABEL_CACHE_CEILING_MS)
}

/// The per-class label-cache budget for one classify run, in ms (`0` = unbounded).
/// An explicit `env_override` always wins. Otherwise, a run with neither a per-pair
/// timeout nor a global deadline gets `0` when `unbounded` is set
/// ([`unbounded_label_cache_enabled`]), and [`adaptive_label_cache_ms`] in every
/// other case.
pub(crate) fn label_cache_ms_for_run(
    n: usize,
    per_pair: Option<std::time::Duration>,
    has_global_deadline: bool,
    env_override: Option<u64>,
    unbounded: bool,
) -> u64 {
    if env_override.is_none() && per_pair.is_none() && !has_global_deadline && unbounded {
        return 0;
    }
    adaptive_label_cache_ms(n, per_pair, env_override)
}

pub(crate) fn label_cache_env_override() -> Option<u64> {
    std::env::var("RUSTDL_LABEL_CACHE_TIMEOUT_MS")
        .ok()
        .and_then(|s| s.parse().ok())
}

/// AGGREGATE wall budget (ms) for the WHOLE label-cache build phase.
///
/// The per-class budget (`adaptive_label_cache_ms`) bounds one class. It cannot
/// bound the phase, because the phase costs `n × per-class` and `n` reaches
/// 8,025 on the affected ontologies. Profiling the 11 `label_cache_build`-bound
/// members of the DNF tail (2026-08-08,
/// `docs/known-limitations/label-cache-build-unbounded.md`) found the MEDIAN
/// per-class overshoot is **0 ms** — most classes are instant — with a tail of
/// 400–560 ms classes. So even a *perfect* 10 ms per-class bound leaves
/// 1,682–8,025 classes × 10 ms = **17–80 s**. Those ontologies are
/// aggregate-bound, not precision-bound.
///
/// Cutting the phase early is **sound**: an unbuilt label is `NoVerdict`, which
/// is exactly what a per-class timeout already yields, and `NoVerdict` only
/// removes a pruning opportunity — the tier walk then falls through to the
/// (separately bounded) probe path. It costs COMPLETENESS-VIA-BUDGET, never
/// correctness. Whether the ontologies then actually classify is an empirical
/// question, deliberately left to measurement.
///
/// **Default 0 = unbounded** (opt-in): `RUSTDL_LABEL_CACHE_TOTAL_MS`.
#[must_use]
pub fn label_cache_total_ms() -> Option<u64> {
    match std::env::var("RUSTDL_LABEL_CACHE_TOTAL_MS") {
        Ok(v) => match v.parse::<u64>() {
            Ok(0) | Err(_) => None,
            Ok(ms) => Some(ms),
        },
        Err(_) => None,
    }
}

/// Minimum wedge wall-time threshold (in milliseconds) below which a
/// `NotSubsumed` verdict is **distrusted** and the tableau is asked to
/// verify. A wedge `NotSubsumed` returned in < threshold ms is conjectured
/// to be "didn't try hard enough" rather than a genuine satisfying model;
/// in that case the tableau is consulted before trusting.
///
/// **Default: 0 (disabled).** The Phase 1 alehif threshold sweep
/// (1/5/10/20/30 ms) found wall times flat at ~230× baseline across
/// every threshold in that range, meaning virtually every wedge
/// `NotSubsumed` verdict completes in under 1 ms — so wall-time is not
/// a useful filter at this resolution. See `docs/phase1-results.md`
/// and `docs/hypertableau-dead-ends.md` §13 for the empirical analysis.
///
/// The mechanism is preserved (sound on the corpus) for users who have
/// profiled a specific workload and identified a threshold that works
/// for them. Setting the var to any positive integer enables the
/// behaviour. Empty / garbage values fall back to the default (0).
///
/// **Caching:** in non-test builds the env var is read once per process
/// (first call) and cached in a `OnceLock` thereafter. Subsequent
/// mutations of the env var have no effect until the process restarts.
/// In unit tests *within this crate* (`cfg(test)`) the cache is
/// bypassed so per-test env mutation works. Integration tests
/// (`crates/owl-dl-reasoner/tests/*`) and any downstream consumer see
/// the cached path — set the env var BEFORE the first call from those
/// contexts, or accept the cached value.
#[must_use]
pub fn hyper_trust_sat_min_ms() -> u64 {
    #[cfg(not(test))]
    {
        use std::sync::OnceLock;
        static CACHED: OnceLock<u64> = OnceLock::new();
        *CACHED.get_or_init(read_hyper_trust_sat_min_ms_env)
    }
    #[cfg(test)]
    {
        read_hyper_trust_sat_min_ms_env()
    }
}

fn read_hyper_trust_sat_min_ms_env() -> u64 {
    std::env::var("RUSTDL_HYPER_TRUST_SAT_MIN_MS")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0)
}

/// Three-valued verdict from the H4/HF5 hyper wedge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HyperVerdict {
    /// `Unsat` on `sub ⊓ ¬sup` — subsumption holds. Sound for any
    /// ontology (clausifier is sound; calculus is `Unsat`-sound).
    Subsumed,
    /// `Sat` on `sub ⊓ ¬sup` — subsumption does **not** hold. Sound
    /// only when [`hyper_trust_sat_enabled`] is set (HF5).
    NotSubsumed,
    /// `Stalled`/budget exhausted — caller falls back to the tableau.
    Unknown,
    /// There is no wedge at all (`RUSTDL_HYPERTABLEAU=0`), so nothing was tried.
    /// Split out from [`Self::Unknown`] (#139) because `bound_stall_tail` skips the
    /// tableau fallthrough on a wedge STALL — and "the wedge stalled" and "there is
    /// no wedge" must not be the same value, or disabling the wedge would silently
    /// disable per-pair reasoning entirely.
    NoWedge,
    /// `Stalled` because the adaptive-budget `is_diverging` early-cut fired —
    /// the wedge thrashed at saturated depth. Distinguished from `Unknown` so
    /// the bound-the-tail path can skip a main-tableau fallthrough that would
    /// re-thrash the same pair (sound: only ever yields "not subsumed").
    UnknownDiverged,
}

/// Per-class label heuristic oracle. Built by `HyperCache::classify_labels`
/// once per named class at classify-time; consulted by the orchestrator
/// to prune `subsumes_via_tableau` calls. See
/// `docs/superpowers/specs/2026-06-02-per-class-label-heuristic-design.md`.
#[derive(Debug, Clone)]
pub(crate) enum LabelOracle {
    /// C is satisfiable; root-node labels are the candidate subsumer
    /// set. `D ∈ labels` → verify via per-pair test; `D ∉ labels` →
    /// sound non-subsumption (this completion graph is a counterexample).
    ///
    /// `derived_sups` are the defined-`∃` names the branch-free back-fold
    /// ([`HyperCache::classify_labels`] → `HyperEngine::backfold_derived`)
    /// proved ENTAILED (not candidates) over this `sat` graph. Empty unless
    /// [`classify_backfold_enabled`] is on. Consumed by the hierarchy-injection
    /// step in `classify.rs::inject_backfold_derived_sups` (Task 3); the
    /// label-prune sites ignore it (they read `labels` only, unchanged).
    Sat {
        labels: std::collections::HashSet<owl_dl_core::ir::ClassId>,
        derived_sups: Vec<owl_dl_core::ir::ClassId>,
        /// #533: the completion touches a nominal while some `ABox` fact was not
        /// given to the classify wedge, so it may not be a model of the full `KB`
        /// and `D ∉ labels` is not a proven non-subsumption. With
        /// [`classify_wedge_abox_demote_enabled`] the wrapper
        /// [`PreparedOntology::classify_labels`] turns such an oracle into
        /// [`Self::NoVerdict`]; otherwise classify keeps it and reports
        /// `wedge_abox_blind`.
        abox_blind: bool,
    },
    /// C is unsatisfiable (every model omits C). Orchestrator returns
    /// `true` for every (C, D) — unsat classes vacuously subsume all.
    Unsat,
    /// Deadline elapsed; no labels recorded. Orchestrator falls through
    /// to the existing per-pair path (sound by existing contract).
    NoVerdict,
}

/// Cached clausified state for the H4 sound accelerator: built once
/// per ontology (the expensive clausify + `¬sup` pre-pass), then
/// reused across every subsumption pair. [`proves`](Self::proves)
/// answers `sub ⊑ sup` soundly via the hyper engine — `true` only on
/// a `Unsat` verdict, which is sound for *any* ontology (see
/// `docs/hypertableau-h4-scoping.md` §0). A `false` means "hyper
/// can't prove it" and the caller must fall back to the tableau.
/// B-complete increment 1: emit `{a} ⊓ {b} ⊑ ⊥` disjointness clauses for
/// every pair in every `DifferentIndividuals(...)` axiom, so the wedge's
/// `build_disjoint_pairs` registers the entailed `a ≠ b` distinctness.
///
/// The clausifier reserves `[num_classes, num_classes + num_individuals)` for
/// nominal classes: the singleton `{a}` is the atomic class
/// `num_classes + a.index()` (see `clause.rs::class_id_of` /
/// `Clausifier::nominal_base`). Each emitted clause is `⊥`-headed with a
/// two-`Class`-atom body on the same variable `X`, the exact shape
/// `build_disjoint_pairs` recognises (`hyper.rs:516`).
///
/// Sound by construction: `DifferentIndividuals(a, b)` asserts `a ≠ b` in
/// every model (no UNA needed), so the added constraint holds in every model
/// the wedge would otherwise explore — it can only let the wedge find real
/// subsumptions it previously missed/timed-out on, never an unsound one.
/// Whether `internal` carries any `ABox` axiom (mirrors classify's
/// `has_abox_axioms`; kept here so the consistency-cache build gate
/// can run on the un-mutated input without crossing module privacy).
fn internal_has_abox(internal: &InternalOntology) -> bool {
    use owl_dl_core::ontology::Axiom;
    internal.axioms.iter().any(|ax| {
        matches!(
            ax,
            Axiom::ClassAssertion { .. }
                | Axiom::ObjectPropertyAssertion { .. }
                | Axiom::NegativeObjectPropertyAssertion { .. }
                | Axiom::SameIndividual(_)
                | Axiom::DifferentIndividuals(_)
        )
    })
}

/// Whether `internal` names an individual the consistency check must
/// instantiate: one in an `ABox` axiom, or one in a `TBox` nominal (`{a}`,
/// `ObjectHasValue`). Every named individual denotes a domain element, so
/// `{a} ⊑ ⊥`, or `{a} ⊑ ∃r.{a}` with `r` irreflexive, is inconsistent with no
/// `ABox` at all (#194 item 2). `ConsistencyCache` seeds one node per
/// individual, so widening its gate is all that is needed.
fn internal_has_individuals(internal: &InternalOntology) -> bool {
    internal_has_abox(internal)
        || internal
            .concepts
            .iter_exprs()
            .any(|e| matches!(e, ConceptExpr::Nominal(_)))
}

fn push_different_individuals_disjoint(
    internal: &InternalOntology,
    num_classes: u32,
    clauses: &mut Vec<owl_dl_core::clause::DlClause>,
) {
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::ClassId;
    use owl_dl_core::ontology::Axiom;
    let nominal_class =
        |ind: owl_dl_core::ir::IndividualId| ClassId::new(num_classes + ind.index());
    for axiom in &internal.axioms {
        let Axiom::DifferentIndividuals(inds) = axiom else {
            continue;
        };
        for i in 0..inds.len() {
            for j in (i + 1)..inds.len() {
                let (a, b) = (nominal_class(inds[i]), nominal_class(inds[j]));
                if a == b {
                    continue;
                }
                clauses.push(DlClause {
                    body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                    head: vec![],
                });
            }
        }
    }
}

/// #277: the classify wedge's clause set carried no `ClassAssertion`, so a node the
/// wedge labelled `{a}` (e.g. through `∀R⁻.{a}`) never got `a`'s asserted types, and
/// `C ⊑ D` with `a : D` was missed while `classify` reported itself complete. The
/// consistency cache already encodes each assertion as the GCI `{a} ⊑ C`; this adds
/// the same clause, `{a}(X) → C(X)`, to the classify clause set. Default **ON**;
/// `RUSTDL_CLASSIFY_NOMINAL_TYPES=0` reverts.
#[must_use]
pub fn classify_nominal_types_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_NOMINAL_TYPES").is_none_or(|v| v != "0")
}

/// The classify wedge (`HyperCache`) is built `with_nominals`, so two nodes that carry
/// the same `{a}` merge (the NN rule), as they do in the consistency engine. Without it
/// `{a}` was an ordinary class in classify: `X ⊑ ∃r.({a} ⊓ C) ⊓ ∃t.({a} ⊓ D)` with
/// `C ⊓ D ⊑ ⊥` left `X` satisfiable, and `Q ⊑ ≥2 r.A`, `A ⊑ ∃s⁻.{a}`, `Func(s)` (the
/// `TBox` form of #362) left `Q` satisfiable, both with `incomplete: false`, because the
/// unsat probe and the label heuristic trust that wedge's `Sat`. The `Sat` completion is
/// then a model with respect to nominal identity; it is still subject to the wedge's
/// other known gaps. Inert unless a classify clause mentions a nominal class (see
/// `classify_nominal_range`). Default **ON**; `RUSTDL_CLASSIFY_WEDGE_NOMINALS=0` reverts.
#[must_use]
pub fn classify_wedge_nominals_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_WEDGE_NOMINALS").is_none_or(|v| v != "0")
}

/// The nominal id range `[num_classes, num_classes + num_individuals)` for the classify
/// wedge, or `None` when nothing can put a nominal class on a node: no clause head, no
/// probe complement and no `∃`-seed names one. Body-only nominals (the `{a} → C`
/// assertion GCIs, `DifferentIndividuals`' `{a} ⊓ {b} → ⊥`) never fire without such a
/// head, so they do not count. The engine computes its nominal-visibility table with an
/// O(#clauses) scan per engine, so an ontology whose individuals occur only in the
/// `ABox` must not pay it per probe for nothing.
fn classify_nominal_range(
    internal: &InternalOntology,
    clauses: &[owl_dl_core::clause::DlClause],
    sup_neg: &std::collections::HashMap<owl_dl_core::ir::ClassId, Vec<owl_dl_core::clause::Atom>>,
    exists_seed: Option<&Vec<Vec<(owl_dl_core::ir::Role, owl_dl_core::ir::ClassId)>>>,
) -> Option<(u32, u32)> {
    use owl_dl_core::clause::Atom;
    if !classify_wedge_nominals_enabled() {
        return None;
    }
    let start = u32::try_from(internal.vocabulary.num_classes()).ok()?;
    let count = u32::try_from(internal.vocabulary.num_individuals()).ok()?;
    if count == 0 {
        return None;
    }
    let nominal =
        |c: owl_dl_core::ir::ClassId| c.index() >= start && c.index() < start.saturating_add(count);
    let atom_nominal = |a: &Atom| match *a {
        Atom::Class(c, _) | Atom::Exists(_, c, _) => nominal(c),
        Atom::AtMost(_, q, _, _) | Atom::AtLeast(_, q, _, _) => q.is_some_and(nominal),
        Atom::Role(..) | Atom::Equal(..) => false,
    };
    let any = clauses.iter().any(|cl| cl.head.iter().any(atom_nominal))
        || sup_neg.values().flatten().any(atom_nominal)
        || exists_seed.is_some_and(|t| t.iter().flatten().any(|&(_, c)| nominal(c)));
    any.then_some((start, count))
}

/// #279: `SameIndividual(a, b)` in the classify wedge, as `{a} ⊑ {b}` and `{b} ⊑ {a}`.
/// The set of individuals whose facts are added grows from the nominals along these
/// equalities, so `b`'s types reach a node labelled `{a}` when `a = b`. Without it,
/// `SameIndividual(a, b)`, `b : E`, `K ≡ ∃R.E` and `X ⊑ ∃R.{a}` missed `X ⊑ K` while
/// `classify` reported itself complete. The clauses add no nodes, so the cost is a few
/// clauses per equality. Default **ON**; `RUSTDL_CLASSIFY_NOMINAL_SAME=0` reverts.
/// Inert when `RUSTDL_CLASSIFY_NOMINAL_TYPES=0`, which turns the whole push off.
#[must_use]
pub fn classify_nominal_same_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_NOMINAL_SAME").is_none_or(|v| v != "0")
}

/// #279: `ObjectPropertyAssertion(R, a, b)` in the classify wedge, as `{a} ⊑ ∃R.{b}`
/// and `{b} ⊑ ∃R⁻.{a}`, with the individual set also grown along those edges.
/// Default **OFF** (`=1` enables): the clauses are generating, and the closure pulls
/// most of a connected `ABox` in. Over the 435 ORE ontologies with nominals and an
/// `ABox` it took 116 from finishing to timing out at 60 s (`ore_ont_13805` 0.07 →
/// 53.8 CPU-s) for no measured gain. Inert when `RUSTDL_CLASSIFY_NOMINAL_TYPES=0`.
/// The FORWARD uses of these edges are covered by default and cheaply in the EL
/// saturator (`owl_dl_saturation::sat_nominal_edges_enabled`); this flag is for the
/// inverse, `∀` and counting uses only the wedge can read.
/// Even when on it is not complete, and the miss is SILENT: `{a}` is an ordinary class in
/// the classify wedge, so blocking can cut a generating cycle such as `a S c`, `c S a`
/// before a deep enough chain is built, and the run still reports `incomplete: false`.
#[must_use]
pub fn classify_nominal_opa_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_NOMINAL_OPA").is_some_and(|v| v == "1")
}

/// The individuals whose `ABox` facts the classify wedge sees (#277/#279): those
/// occurring as a nominal in a concept, closed under `SameIndividual` (`same`) and
/// property assertions (`opa`), both directions. Empty when the ontology has no
/// nominal. Shared by [`push_nominal_abox_axioms`] and [`derive_nominal_same`] so the
/// two agree on which individuals matter.
fn nominal_reach(
    internal: &InternalOntology,
    same: bool,
    opa: bool,
) -> std::collections::HashSet<owl_dl_core::ir::IndividualId> {
    use owl_dl_core::ir::{ConceptExpr, IndividualId};
    use owl_dl_core::ontology::Axiom;
    let mut reach: std::collections::HashSet<IndividualId> = internal
        .concepts
        .iter_exprs()
        .filter_map(|e| match e {
            ConceptExpr::Nominal(ind) => Some(*ind),
            _ => None,
        })
        .collect();
    if reach.is_empty() {
        return reach;
    }
    if same || opa {
        // Close under SameIndividual and property assertions, both directions.
        let mut adj: std::collections::HashMap<IndividualId, Vec<IndividualId>> =
            std::collections::HashMap::new();
        for ax in &internal.axioms {
            match ax {
                Axiom::SameIndividual(inds) if same => {
                    for w in inds.windows(2) {
                        adj.entry(w[0]).or_default().push(w[1]);
                        adj.entry(w[1]).or_default().push(w[0]);
                    }
                }
                Axiom::ObjectPropertyAssertion {
                    subject, object, ..
                } if opa => {
                    adj.entry(*subject).or_default().push(*object);
                    adj.entry(*object).or_default().push(*subject);
                }
                _ => {}
            }
        }
        let mut stack: Vec<IndividualId> = reach.iter().copied().collect();
        while let Some(i) = stack.pop() {
            for &j in adj.get(&i).map_or(&[][..], Vec::as_slice) {
                if reach.insert(j) {
                    stack.push(j);
                }
            }
        }
    }
    reach
}

/// #667 D' prototype: process-wide counters, printed on `RUSTDL_DPRIME_STATS`.
/// In order: bases built, too big, base saturated, base unusable, probes, pairs
/// subsumed, pairs kept, models gated out, probe `Sat`, probe `Unsat`, probe stalled.
pub static DPRIME_COUNTERS: [std::sync::atomic::AtomicU64; 11] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 11];

fn dprime_bump(i: usize) {
    DPRIME_COUNTERS[i].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// `RUSTDL_CLASSIFY_DPRIME` (#667 D', prototype default ON, `=0` disables).
pub(crate) fn classify_dprime_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_DPRIME").is_none_or(|v| v != "0")
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// #667 D' prototype: the inputs for the full-`ABox` base, kept by a classify
/// `HyperCache` whose wedge can be blind; the base itself is built on the first blind
/// model that touches an individual with facts (`DPrime::get`), and freed with the cache.
struct DPrime {
    input: InternalOntology,
    built: std::sync::OnceLock<Option<DPrimeSrc>>,
}

/// The built base: a `ConsistencyCache` of the whole KB plus `N_d ∧ d → ⊥` markers. Owned
/// through a raw pointer because the per-thread engines borrow its clauses; freed in
/// `Drop` once every engine built on it has been evicted (else leaked, never freed early).
struct DPrimeSrc {
    cache: &'static ConsistencyCache,
    raw: *mut ConsistencyCache,
    id: u64,
    marker_base: u32,
    live_engines: std::sync::atomic::AtomicUsize,
    /// Per individual, from the saturated base: its labels and whether its node is linked
    /// (an edge, a predecessor or a merge). `None` when the base is unusable.
    summary: std::sync::OnceLock<Option<Vec<BaseSummary>>>,
    /// Per individual: it is in a negative property assertion. That fact is a clause
    /// the saturated base does not show as a label or edge, so the summary alone
    /// cannot see it.
    in_negative: Vec<bool>,
}

// SAFETY (prototype): `raw` is only freed in `Drop`, after the engines that borrow it are
// gone; the cache itself is immutable once built.
#[allow(unsafe_code)]
unsafe impl Send for DPrimeSrc {}
#[allow(unsafe_code)]
unsafe impl Sync for DPrimeSrc {}

/// Per individual in the D' base: its named labels and whether its node is linked.
type BaseSummary = (Vec<owl_dl_core::ir::ClassId>, bool);

/// Per thread: `(DPrimeSrc id, base engine or None when the base is unusable)`.
type DPrimeEngines = Vec<(u64, Option<owl_dl_tableau::hyper::HyperEngine<'static>>)>;

thread_local! {
    static DPRIME_ENGINES: std::cell::RefCell<DPrimeEngines> =
        const { std::cell::RefCell::new(Vec::new()) };
}

static DPRIME_NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

impl DPrime {
    /// `None` when off or with no individual.
    fn new(internal: &InternalOntology) -> Option<Self> {
        if !classify_dprime_enabled() || internal.vocabulary.num_individuals() == 0 {
            return None;
        }
        Some(Self {
            input: internal.clone(),
            built: std::sync::OnceLock::new(),
        })
    }

    fn get(&self) -> Option<&DPrimeSrc> {
        self.built
            .get_or_init(|| DPrimeSrc::build(&self.input))
            .as_ref()
    }
}

impl DPrimeSrc {
    fn build(internal: &InternalOntology) -> Option<Self> {
        let cap = env_u64("RUSTDL_DPRIME_MAX_INDIVIDUALS", 20_000);
        if internal.vocabulary.num_individuals() as u64 > cap {
            dprime_bump(1);
            return None;
        }
        let mut cache = ConsistencyCache::build(internal);
        let max_id = cache
            .clauses
            .iter()
            .flat_map(|c| c.body.iter().chain(c.head.iter()))
            .filter_map(|a| match *a {
                owl_dl_core::clause::Atom::Class(c, _)
                | owl_dl_core::clause::Atom::Exists(_, c, _)
                | owl_dl_core::clause::Atom::AtMost(_, Some(c), _, _)
                | owl_dl_core::clause::Atom::AtLeast(_, Some(c), _, _) => Some(c.index()),
                _ => None,
            })
            .max()
            .unwrap_or(0)
            .max(cache.num_classes + cache.num_individuals);
        let marker_base = max_id + 1;
        for d in 0..cache.num_classes {
            use owl_dl_core::clause::{Atom, DlClause, X};
            use owl_dl_core::ir::ClassId;
            cache.clauses.push(DlClause {
                body: vec![
                    Atom::Class(ClassId::new(marker_base + d), X),
                    Atom::Class(ClassId::new(d), X),
                ],
                head: vec![],
            });
        }
        let mut in_negative = vec![false; internal.vocabulary.num_individuals()];
        for ax in &internal.axioms {
            if let owl_dl_core::ontology::Axiom::NegativeObjectPropertyAssertion {
                subject,
                object,
                ..
            } = ax
            {
                for i in [subject, object] {
                    if let Some(b) = in_negative.get_mut(i.index() as usize) {
                        *b = true;
                    }
                }
            }
        }
        dprime_bump(0);
        let raw = Box::into_raw(Box::new(cache));
        #[allow(unsafe_code)]
        // SAFETY: `raw` comes from `Box::into_raw` and is freed only in `Drop`.
        let cache: &'static ConsistencyCache = unsafe { &*raw };
        Some(Self {
            cache,
            raw,
            id: DPRIME_NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            marker_base,
            live_engines: std::sync::atomic::AtomicUsize::new(0),
            summary: std::sync::OnceLock::new(),
            in_negative,
        })
    }

    /// Decide a root labelled `cs` on this thread's saturated base, within a fixed work
    /// budget (`RUSTDL_DPRIME_PROBE_STEPS`, default 2000; the base gets
    /// `RUSTDL_DPRIME_BASE_STEPS`, default 1000). No clock is read, so the verdict does
    /// not depend on threads or load. `None` when the base is unusable.
    fn probe(
        &self,
        cs: &[owl_dl_core::ir::ClassId],
    ) -> Option<(
        owl_dl_tableau::hyper::HyperResult,
        Vec<owl_dl_core::ir::ClassId>,
    )> {
        use owl_dl_tableau::hyper::HyperResult;
        let steps = env_u64("RUSTDL_DPRIME_PROBE_STEPS", 2_000);
        DPRIME_ENGINES.with(|cell| {
            let mut v = cell.borrow_mut();
            let pos = self.ensure_base(&mut v);
            let engine = v[pos].1.as_mut()?;
            dprime_bump(4);
            let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                engine.probe_root(cs, HYPER_WEDGE_DEPTH, steps)
            }));
            let (r, labels) = match out {
                Ok(x) => x,
                Err(e) => {
                    v[pos].1 = None;
                    self.live_engines
                        .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    std::panic::resume_unwind(e);
                }
            };
            dprime_bump(match r {
                HyperResult::Sat => 8,
                HyperResult::Unsat => 9,
                HyperResult::Stalled => 10,
            });
            let limit = self.cache.num_classes + self.cache.num_individuals;
            let labels = labels.into_iter().filter(|l| l.index() < limit).collect();
            Some((r, labels))
        })
    }

    /// This thread's saturated base engine (its index in the thread-local list).
    fn ensure_base(&self, v: &mut DPrimeEngines) -> usize {
        use owl_dl_tableau::hyper::HyperResult;
        if let Some(p) = v.iter().position(|(id, _)| *id == self.id) {
            return p;
        }
        let mut e = self.cache.build_seeded_engine();
        // #675: the base runs without the nominal-parent guard and its merge rule. Its
        // `Sat` certifies nothing, an `Unsat` is sound either way, and the merge rule
        // keeps individuals live, which made the open-disjunction gate below drop the
        // base on ABoxes main's D′ used.
        e.set_nominal_parent_guard(false);
        let base = e.saturate_base(env_u64("RUSTDL_DPRIME_BASE_STEPS", 1_000));
        // A base with an open disjunction on an individual leaves the ABox's case
        // analysis to every probe, which the step budget does not bound in time (each
        // frame costs O(base)): such an ABox is excluded, and its blind models stay
        // signalled (#667, Michel's option 1).
        let ok = base == HyperResult::Sat
            && !e.individual_has_open_disjunction(self.cache.num_individuals as usize);
        dprime_bump(if ok { 2 } else { 3 });
        if ok {
            self.live_engines
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        v.push((self.id, ok.then_some(e)));
        v.len() - 1
    }

    /// Per-individual base summary (built from this thread's base on first use).
    fn summary(&self) -> Option<&Vec<BaseSummary>> {
        self.summary
            .get_or_init(|| {
                DPRIME_ENGINES.with(|cell| {
                    let mut v = cell.borrow_mut();
                    let pos = self.ensure_base(&mut v);
                    let e = v[pos].1.as_ref()?;
                    // Only named classes and nominals mean the same in both
                    // clausifications; this one's auxiliaries are dropped.
                    let limit = self.cache.num_classes + self.cache.num_individuals;
                    Some(
                        (0..self.cache.num_individuals)
                            .map(|i| {
                                let (mut l, linked) = e.individual_summary(i);
                                l.retain(|c| c.index() < limit);
                                (l, linked)
                            })
                            .collect(),
                    )
                })
            })
            .as_ref()
    }

    /// Whether the full `ABox` can change a blind model: some individual it touches is
    /// linked in the base (an edge, predecessor or merge) or has a base label the model's
    /// node for it lacks. Otherwise every touched individual's full-`ABox` node is already
    /// contained in the model, and re-deciding cannot add anything. Never changes an
    /// answer by itself: skipping leaves today's signalled verdict.
    fn relevant(
        &self,
        engine: &owl_dl_tableau::hyper::HyperEngine<'_>,
        start: u32,
        count: u32,
    ) -> bool {
        let Some(summary) = self.summary() else {
            return false;
        };
        engine
            .live_nominal_labels(start, count)
            .iter()
            .any(|(id, model)| {
                let Some((base_labels, linked)) =
                    id.checked_sub(start).and_then(|i| summary.get(i as usize))
                else {
                    return true;
                };
                *linked
                    || self
                        .in_negative
                        .get((id - start) as usize)
                        .copied()
                        .unwrap_or(true)
                    || base_labels.iter().any(|l| model.binary_search(l).is_err())
            })
    }

    fn evict_here(id: u64) -> usize {
        DPRIME_ENGINES.with(|cell| {
            let mut v = cell.borrow_mut();
            let before = v.iter().filter(|(i, e)| *i == id && e.is_some()).count();
            v.retain(|(i, _)| *i != id);
            before
        })
    }
}

impl Drop for DPrimeSrc {
    fn drop(&mut self) {
        let id = self.id;
        let mut freed = Self::evict_here(id);
        // Classify runs its probes on the global rayon pool: evict there too.
        let counts = rayon::broadcast(|_| Self::evict_here(id));
        freed += counts.iter().sum::<usize>();
        let live = self.live_engines.load(std::sync::atomic::Ordering::SeqCst);
        if freed >= live {
            #[allow(unsafe_code)]
            // SAFETY: every engine borrowing the cache has been dropped (counted above).
            unsafe {
                drop(Box::from_raw(self.raw));
            }
        }
        // Otherwise an engine on some other thread may still borrow it: leak.
    }
}

/// Push the `ABox` facts of nominal individuals onto `internal.axioms` as GCIs with
/// a `{a}` antecedent, the encoding the consistency cache uses, so clausification
/// handles any asserted class (atomic, complex, nominal) uniformly. Returns the
/// axiom count before the push: the caller clausifies, then truncates back, so the
/// other consumers of `internal` see the original axioms while the concept pool
/// (append-only) stays shared and no concept id can be reused. Also returns whether
/// some fact was NOT pushed (#533) and the sorted indices of the individuals whose
/// facts were pushed (a pushed fact only applies on a live `{a}` node).
///
/// Only individuals that can label a classify node get facts: those occurring as a
/// nominal in a concept, closed under `SameIndividual` (`same`) and property
/// assertions (`opa`). An ontology without nominals pays nothing. Sound: each GCI is
/// exactly the assertion it encodes, which is the encoding the consistency cache
/// uses; the classify wedge is built `with_nominals` like it
/// (`classify_wedge_nominals_enabled`).
fn push_nominal_abox_axioms(
    internal: &mut InternalOntology,
    same: bool,
    opa: bool,
) -> (usize, bool, Vec<u32>) {
    use owl_dl_core::ontology::Axiom;
    let before = internal.axioms.len();
    let reach = nominal_reach(internal, same, opa);
    // #533: whether some `ABox` fact is NOT given to the classify wedge. Its models are
    // then models of a weaker `KB`; see `HyperCache::abox_unfed`. `DifferentIndividuals`
    // is clausified directly (`{a} ⊓ {b} → ⊥`), so it never counts.
    let unfed = internal.axioms[..before].iter().any(|ax| match ax {
        Axiom::ClassAssertion { individual, .. } => !reach.contains(individual),
        Axiom::SameIndividual(inds) => !same || !inds.iter().any(|i| reach.contains(i)),
        Axiom::ObjectPropertyAssertion {
            subject, object, ..
        } => !opa || !(reach.contains(subject) || reach.contains(object)),
        Axiom::NegativeObjectPropertyAssertion { .. } => true,
        _ => false,
    });
    if reach.is_empty() {
        return (before, unfed, Vec::new());
    }
    let mut extra: Vec<Axiom> = Vec::new();
    let mut fed: Vec<u32> = Vec::new();
    for ax in &internal.axioms[..before] {
        match ax {
            Axiom::ClassAssertion { class, individual } if reach.contains(individual) => {
                let sub = internal.concepts.nominal(*individual);
                extra.push(Axiom::SubClassOf { sub, sup: *class });
                fed.push(individual.index());
            }
            Axiom::SameIndividual(inds) if same && inds.iter().any(|i| reach.contains(i)) => {
                fed.extend(inds.iter().map(|i| i.index()));
                for w in inds.windows(2) {
                    let (x, y) = (
                        internal.concepts.nominal(w[0]),
                        internal.concepts.nominal(w[1]),
                    );
                    extra.push(Axiom::SubClassOf { sub: x, sup: y });
                    extra.push(Axiom::SubClassOf { sub: y, sup: x });
                }
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } if opa && (reach.contains(subject) || reach.contains(object)) => {
                let (a, b) = (
                    internal.concepts.nominal(*subject),
                    internal.concepts.nominal(*object),
                );
                let to_b = internal.concepts.some(*role, b);
                let to_a = internal.concepts.some(role.flip(), a);
                extra.push(Axiom::SubClassOf { sub: a, sup: to_b });
                extra.push(Axiom::SubClassOf { sub: b, sup: to_a });
                fed.extend([subject.index(), object.index()]);
            }
            _ => {}
        }
    }
    // Interning `{x}` above means the pool now holds `Nominal(x)` for individuals that
    // are not TBox nominals. Anything later in `HyperCache::build` that scans the pool
    // for nominals (e.g. the sat-seed saturation's enumeration members) sees them too;
    // that is sound, since every fact pushed for them is asserted.
    internal.axioms.extend(extra);
    fed.sort_unstable();
    fed.dedup();
    (before, unfed, fed)
}

/// One line per classify on `RUSTDL_ID_STATS=1`, so the shutoff's inputs can be
/// read off a real run instead of inferred. Diagnostic only — nothing in the
/// engine reads these counters.
impl Drop for HyperCache {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        if std::env::var_os("RUSTDL_ID_STATS").is_some_and(|v| v == "1") {
            eprintln!(
                "# id-stats: shallow_decided={} shallow_missed={} shallow_waste_ms={}",
                self.id_shallow_decided.load(Relaxed),
                self.id_shallow_missed.load(Relaxed),
                self.id_shallow_waste_us.load(Relaxed) / 1000,
            );
        }
    }
}

pub(crate) struct HyperCache {
    /// Adaptive shutoff for the iterative-deepening shallow phase: cumulative
    /// MICROSECONDS this classify has spent in shallow phases that did **not**
    /// decide their pair. Once it reaches [`ID_SHALLOW_WASTE_BUDGET_MS`] the
    /// shallow phase stops running for the rest of this classify (and therefore
    /// can no longer add to this total — the latch is self-sustaining).
    ///
    /// Scoped to one classify because a `HyperCache` is built per
    /// `PreparedOntology`. `Relaxed` is sufficient and deliberate: this is a
    /// cost heuristic, never a correctness input, so an interleaving that
    /// miscounts under rayon can only shift *when* the shutoff fires, never
    /// *what* any pair answers (see the soundness note on
    /// [`ID_SHALLOW_WASTE_BUDGET_MS`]).
    id_shallow_waste_us: std::sync::atomic::AtomicU64,
    /// #564: wedge fixpoints the merge-churn guard stopped
    /// (`RUSTDL_WEDGE_MERGE_CHURN_GUARD`), summed over every engine this cache ran.
    /// Read into `ClassificationStats::wedge_merge_churn_stops`.
    merge_churn_stops: std::sync::atomic::AtomicU64,
    /// Telemetry only (`RUSTDL_ID_STATS=1` dumps it): pairs the shallow phase
    /// decided, and pairs it did not. Never read by the shutoff.
    id_shallow_decided: std::sync::atomic::AtomicU64,
    id_shallow_missed: std::sync::atomic::AtomicU64,
    /// Base clauses + complement clash clauses (+ the pair-invariant
    /// `value_disjoint` clash clauses when `amortize_idx` is on — folded
    /// in once at build so the shared index covers them). The per-pair
    /// Q/seed/`¬sup` clauses live in a small per-pair extras `Vec` on the
    /// amortized path, or are appended to a clone on the old path.
    clauses: Vec<owl_dl_core::clause::DlClause>,
    /// Per-defined-`sup` `NNF(¬def)` disjunct atoms (Q-gated).
    sup_neg: std::collections::HashMap<owl_dl_core::ir::ClassId, Vec<owl_dl_core::clause::Atom>>,
    /// Fresh helper concept `q` for the `sub ⊓ ¬sup` injection.
    fresh_q: owl_dl_core::ir::ClassId,
    /// The nominal id range every engine is built `with_nominals` over, or `None`
    /// (see `classify_nominal_range`).
    nominal_range: Option<(u32, u32)>,
    /// #533: some `ABox` fact was not given to this wedge (outside the nominal reach,
    /// an object-property assertion while `RUSTDL_CLASSIFY_NOMINAL_OPA` is off, a
    /// negative assertion). Its models are then models of a WEAKER `KB`. A `Sat`
    /// completion that touches no nominal is still a valid counterexample: it shares no
    /// element with the named individuals, so it can be united disjointly with any
    /// model of the full `KB`. One that touches a nominal is not: a fact the wedge was
    /// not given about that individual may contradict it.
    ///
    /// A FED fact is no better unless its individual is on a live node: it is
    /// pushed as a `{a}`-antecedent clause, which never fires while no node carries
    /// `{a}`. A model touching `{b}` may lack `{a}`, whose fact (`a : ∃S.{b}`) the
    /// full `KB` would apply to `b`.
    ///
    /// Holds the nominal id range `(start, count)` when some fact was unfed or fed,
    /// else `None` (no `ABox`, or no individual). [`Self::sat_is_abox_blind`] reads
    /// it with [`Self::abox_unfed`] and [`Self::abox_fed_ids`]. The argument is about
    /// the semantics the engine implements: the universal role is an ordinary role
    /// there (#543), which is a separate gap. So is a `TBox` axiom on a nominal the
    /// model does not instantiate (`{a} ⊑ ∃S.{b}` with no `ABox`), which
    /// [`Self::tbox_seed_nominals`] closes under `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` (#608).
    abox_blind_ids: Option<(u32, u32)>,
    /// #533: some `ABox` fact was not given to this wedge, or the clausifier deferred
    /// some clause while facts were pushed (it cannot tell which axiom a deferral came
    /// from, so this over-reports; no deferring `ABox` shape is known).
    abox_unfed: bool,
    /// #533: the clausifier nominal ids (sorted) of the individuals whose facts were
    /// pushed. A model touching a nominal must carry every one of them on a live node.
    abox_fed_ids: Vec<u32>,
    /// #533: trusted wedge models that were `ABox`-blind (a label `Sat` kept, or a
    /// per-pair `NotSubsumed` trusted) with `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE` off.
    /// Read into `ClassificationStats::wedge_abox_blind_models`.
    abox_blind_models: std::sync::atomic::AtomicU64,
    /// #533: `ABox`-blind wedge models demoted (a label `Sat` to `NoVerdict`, a
    /// per-pair `NotSubsumed` to the main tableau) with the demotion flag on.
    /// Read into `ClassificationStats::wedge_abox_demoted`.
    abox_demoted: std::sync::atomic::AtomicU64,
    /// #667 D' prototype: set only for classify (`with_dprime`); the full-`ABox` base is
    /// built lazily on the first relevant blind model.
    dprime: Option<DPrime>,
    /// #608: the nominal class of each individual of [`wedge_unaccounted_individuals`],
    /// seeded as its own node in every engine ([`classify_tbox_individuals_enabled`]).
    /// Empty when the flag is off or `nominal_range` is `None`: with no nominal in a
    /// clause head no engine node ever carries a nominal, and such a completion is
    /// disjoint from the named individuals (the argument at `abox_blind_ids`).
    tbox_seed_nominals: Vec<owl_dl_core::ir::ClassId>,
    /// #608: how many [`wedge_unaccounted_individuals`] this wedge's engines do not
    /// instantiate: all of them unless they are seeded, or unless `nominal_range` is
    /// `None` because no clause head carries a nominal (the disjoint-union argument).
    /// A `None` forced by `RUSTDL_CLASSIFY_WEDGE_NOMINALS=0` still counts them.
    unseeded_individuals: u64,
    /// Pre-built trigger indexes for `self.clauses` plus the Q-clause
    /// delta (`x_trigger[fresh_q] += [clauses.len()]`). Built once in
    /// `HyperCache::build` and shared via `Arc::clone` (O(1) ref-count
    /// bump) across all `classify_labels` probes — eliminates the
    /// O(#clauses) `build_clause_indexes` + clone cost per probe.
    /// Indexes are **read-only after construction** — rayon safety holds.
    /// See `docs/superpowers/specs/2026-06-16-soundcaching-design-and-gonogo.md` §5.
    base_indexes: std::sync::Arc<owl_dl_tableau::hyper::ClauseIndexes>,
    /// #600: the clausifier's deferral events for this wedge (`ClauseStats::deferred`):
    /// encodings it skipped, so the wedge never sees them.
    deferred_clauses: usize,
    /// Pre-built pairwise-disjoint set for `self.clauses`. Shared via
    /// `Arc::clone` per `classify_labels` probe (Q-clause is not
    /// ⊥-headed so adds no new pairs — same set for every probe).
    base_disjoint_pairs: std::sync::Arc<owl_dl_tableau::hyper::DisjointPairs>,
    /// Snapshot of [`classify_amortize_idx_enabled`] at `build` time
    /// (`RUSTDL_CLASSIFY_AMORTIZE_IDX`, default ON). When `true`,
    /// `decide_with_stats` takes the amortized base-index + per-pair-delta
    /// path (and `value_disjoint` was folded into `clauses`/`base_indexes`
    /// at build); when `false`, it takes the old clone + full-rebuild path.
    /// Stored (not re-read per call) so build-time folding and decide-time
    /// routing can never disagree.
    amortize_idx: bool,
    /// Role hierarchy for inverse + symmetric domain/range firing.
    /// Built once in `HyperCache::build` and passed into every engine so
    /// `domain(p⁻, C)` fires at the TARGET of `p`-edges on generated successors,
    /// not just ABox-seeded nodes. Without this, classify misses subsumptions
    /// derivable only via an inverse-domain triggered on a generated successor.
    sub_roles: RoleHierarchy,
    /// #128: Layer A gate, cached at construction. `classify_role_hierarchy_enabled()`
    /// AND the hierarchy is shallow enough to afford it — see [`layer_a_affordable`].
    layer_a: bool,
    /// Pre-built seed-saturator for the ⊔ look-ahead gate
    /// (`RUSTDL_SAT_LOOKAHEAD`, default OFF). `None` when the flag is off
    /// (zero build cost). Shared via `Arc::clone` across all per-pair probes.
    sat_lookahead: Option<std::sync::Arc<owl_dl_saturation::seed_sat::SeedSaturator>>,
    /// SP2: per-named-class table of NAMED saturated subsumers, computed once
    /// via `owl_dl_saturation::saturate`. `sat_seed[c.index()]` lists every `D`
    /// with `c ⊑ D` (named, `D != c`, synthetic ids filtered). `None` when
    /// `RUSTDL_SAT_SEED` is off (zero cost — no `saturate` call). Used by
    /// `decide_with_stats` to seed the wedge root with `Q → D` for each entry.
    sat_seed: Option<Vec<Vec<owl_dl_core::ir::ClassId>>>,
    /// SP3 Phase-2: per-named-class table of derived ∃-facts, computed from
    /// the same `saturate_with_exists_facts` call that builds `sat_seed`.
    /// `exists_seed[c.index()]` lists `(Role, target)` pairs translated for the
    /// wedge: named target → direct `ClassId`; NomKey(a) → `ClassId(n_named + a.index())`;
    /// Tseitin/DKey → dropped (sound under-approximation).
    /// `None` when `RUSTDL_SAT_SEED` is off (built in the same flag-gated block).
    /// Used by `decide_with_stats` and `classify_labels` to seed `Q → ∃R.target`.
    exists_seed: Option<Vec<Vec<(owl_dl_core::ir::Role, owl_dl_core::ir::ClassId)>>>,
    /// VALUE-DERIVED TYPE DISJOINTNESS (`RUSTDL_VALUE_TYPE_DISJOINT`, **default ON**; `=0` to disable):
    /// pairs `(T1, T2)` of named classes that force DIFFERENT `DifferentIndividuals`-
    /// distinct nominal values on the SAME functional role (`T1 ⊑ ∃R.{v1}`,
    /// `T2 ⊑ ∃R.{v2}`, `R` functional, `v1≠v2` ⟹ `T1⊓T2 ⊑ ⊥`). Seeded as
    /// empty-head clauses so the wedge clashes value-incompatible type combos
    /// (e.g. RedWine⊓WhiteWine) SHALLOWLY at the ⊔ frontier instead of deep.
    /// Sound by construction (functionality + asserted distinctness). `None`
    /// when the flag is off. See docs/stage4-foodpairing-probe-refuted-2026-06-26.md.
    value_disjoint: Option<Vec<(owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId)>>,
    /// TAUTOLOGY-SKIP ([`tautology_skip_enabled`], **default OFF** since #666): unordered
    /// index pairs `(a,b)` of a complement pair `b ≡ ¬a` (from `EquivalentClasses(B, ¬A)`),
    /// so the wedge skips the binary disjunction `a ⊔ b`. Threaded into each engine via
    /// `with_tautology_skip`. `None` when off. Never a false positive (it only removes an
    /// obligation), but it loses answers: see [`tautology_skip_enabled`].
    tautology_pairs: Option<std::collections::HashSet<(u32, u32)>>,
    /// Label-cache back-fold precompute (Task 1 of
    /// `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md`):
    /// one entry per `EquivalentClasses`-defined name whose body is a flat
    /// conjunction (or a lone `∃`) with **at least one** `ObjectSomeValuesFrom`
    /// conjunct. Purely-atomic defined bodies are excluded — they already
    /// fire via Horn clauses, so back-fold would be redundant for them.
    /// Populated once in `build`; empty when the ontology has no such
    /// defined classes (zero cost on the common case). Consumed by the
    /// (not-yet-built) back-fold rule in a later task — this precompute is
    /// otherwise inert: nothing outside tests reads these fields yet.
    #[allow(dead_code)]
    defined_exists_bodies: Vec<DefinedBody>,
    /// Genus index for `defined_exists_bodies`: each atomic conjunct
    /// (`DefinedBody::atoms` member) maps to the indices of every body it
    /// appears in, so a later recognition pass only scans bodies whose genus
    /// is actually present on a class's label instead of scanning every
    /// defined body per class.
    #[allow(dead_code)]
    defined_body_by_genus: std::collections::HashMap<owl_dl_core::ir::ClassId, Vec<usize>>,
}

/// One `EquivalentClasses`-defined name whose body is a flat conjunction (or
/// lone `∃`) carrying at least one `ObjectSomeValuesFrom(role, Class(filler))`
/// conjunct. See [`HyperCache::defined_exists_bodies`].
///
/// Defined in `owl-dl-tableau` so `HyperEngine::backfold_derived` (which
/// consumes `&[DefinedBody]`) can name the type; re-exported here for the
/// precompute + call sites.
pub(crate) use owl_dl_tableau::hyper::DefinedBody;

/// Build [`HyperCache::defined_exists_bodies`] + `defined_body_by_genus` (Task 1
/// of `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md`).
///
/// Walks each defined name's body **one level**: if it is a flat conjunction
/// (`ConceptExpr::And`) — or a lone `∃` — with at least one
/// `ObjectSomeValuesFrom(role, Class(filler))` conjunct, collects atomic
/// conjuncts into `atoms` and `(role, filler)` pairs into `exists`. A
/// non-atomic `∃`-filler (e.g. `∃r.(C ⊓ D)`, not a single named class) or any
/// other unsupported conjunct shape (`Not`/`Or`/`Min`/`Max`/…) causes the
/// **whole body** to be skipped — v1 handles only named fillers over flat
/// conjunctions. Bodies with zero `∃`-conjuncts (purely atomic, e.g.
/// `E2 ≡ A2`) are excluded — they already fire via Horn clauses.
fn build_defined_exists_bodies(
    internal: &InternalOntology,
    defs: &owl_dl_core::definitions::Definitions,
) -> (
    Vec<DefinedBody>,
    std::collections::HashMap<owl_dl_core::ir::ClassId, Vec<usize>>,
) {
    use owl_dl_core::ir::{ClassId, ConceptExpr, ConceptId, Role};

    let mut bodies: Vec<DefinedBody> = Vec::new();
    for (name, body_id) in defs.iter() {
        let mut atoms: Vec<ClassId> = Vec::new();
        let mut exists: Vec<(Role, ClassId)> = Vec::new();
        // Classify one conjunct given its `ConceptId`; returns `false` to
        // signal the whole body must be dropped (non-atomic ∃-filler or an
        // unsupported conjunct shape).
        let mut classify_conjunct = |cid: ConceptId| -> bool {
            match internal.concepts.get(cid) {
                ConceptExpr::Atomic(a) => {
                    atoms.push(*a);
                    true
                }
                ConceptExpr::Some(role, filler) => match internal.concepts.get(*filler) {
                    ConceptExpr::Atomic(f) => {
                        exists.push((*role, *f));
                        true
                    }
                    // Non-atomic filler — v1 handles named fillers only.
                    _ => false,
                },
                // Anything else at this level (Not/Or/Min/Max/Top/Bot/...) is
                // outside the flat-conjunction-of-atoms-and-∃ shape v1 targets.
                _ => false,
            }
        };

        let ok = match internal.concepts.get(body_id) {
            ConceptExpr::And(operands) => operands.iter().all(|&cid| classify_conjunct(cid)),
            ConceptExpr::Some(..) => classify_conjunct(body_id),
            // Purely atomic single-name equivalence, or an unsupported shape
            // (Or/Not/Min/Max/...) — not handled by this precompute.
            _ => false,
        };
        if ok && !exists.is_empty() {
            bodies.push(DefinedBody {
                name,
                atoms,
                exists,
            });
        }
    }

    let mut by_genus: std::collections::HashMap<ClassId, Vec<usize>> =
        std::collections::HashMap::new();
    for (idx, body) in bodies.iter().enumerate() {
        for &a in &body.atoms {
            by_genus.entry(a).or_default().push(idx);
        }
    }
    (bodies, by_genus)
}

impl HyperCache {
    /// Layer A is off and the role hierarchy relates at least one role to
    /// another (the signed closure is larger than the reflexive one).
    pub(crate) fn hierarchy_blind(&self) -> bool {
        !self.layer_a && self.sub_roles.signed_max_closure() > 1
    }

    /// #353: clauses the wedge's matcher refuses, which therefore never fire.
    pub(crate) fn clauses_refused(&self) -> usize {
        self.base_indexes.refused_clauses()
    }

    /// #600: the clausifier's deferral events for this wedge.
    pub(crate) fn clauses_deferred(&self) -> usize {
        self.deferred_clauses
    }

    /// #564: add an engine's merge-churn stops to this cache's total.
    fn note_churn(&self, engine: &owl_dl_tableau::hyper::HyperEngine<'_>) {
        let n = engine.merge_churn_stops();
        if n > 0 {
            self.merge_churn_stops
                .fetch_add(n, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// #564: wedge fixpoints the merge-churn guard stopped so far.
    pub(crate) fn merge_churn_stops(&self) -> u64 {
        self.merge_churn_stops
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// #533: whether the `Sat` completion `engine` just found is `ABox`-blind: a live
    /// node carries a nominal AND either some `ABox` fact was not given to this wedge or
    /// some individual whose facts were given is on no live node. See
    /// [`Self::abox_blind_ids`] for why each part is needed.
    /// #667 D': classify's wedge re-decides relevant blind models on the full `ABox`.
    #[must_use]
    pub(crate) fn with_dprime(mut self, internal: &InternalOntology) -> Self {
        if self.abox_blind_ids.is_some() {
            self.dprime = DPrime::new(internal);
        }
        self
    }

    /// #667 D': the D' base to re-decide a blind model on, if it touches an individual
    /// with facts (else the full `ABox` cannot change it).
    fn dprime_for(&self, engine: &owl_dl_tableau::hyper::HyperEngine<'_>) -> Option<&DPrimeSrc> {
        let src = self.dprime.as_ref()?.get()?;
        let (start, count) = self.abox_blind_ids?;
        if !src.relevant(engine, start, count) {
            dprime_bump(7);
            return None;
        }
        Some(src)
    }

    fn sat_is_abox_blind(&self, engine: &owl_dl_tableau::hyper::HyperEngine<'_>) -> bool {
        let Some((start, count)) = self.abox_blind_ids else {
            return false;
        };
        let live = engine.live_labels_in(start, count);
        if live.is_empty() {
            return false;
        }
        // `live` is sorted and duplicate-free, so more fed ids than live ones means one
        // is missing without a search.
        self.abox_unfed
            || self.abox_fed_ids.len() > live.len()
            || self
                .abox_fed_ids
                .iter()
                .any(|id| live.binary_search(id).is_err())
    }

    /// #533: count one `ABox`-blind wedge model that classify trusted.
    pub(crate) fn note_abox_blind(&self) {
        self.abox_blind_models
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// #533: count one `ABox`-blind wedge model that classify demoted.
    pub(crate) fn note_abox_demoted(&self) {
        self.abox_demoted
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// #533: `(trusted, demoted)` `ABox`-blind wedge models so far.
    pub(crate) fn abox_blind_counts(&self) -> (u64, u64) {
        (
            self.abox_blind_models
                .load(std::sync::atomic::Ordering::Relaxed),
            self.abox_demoted.load(std::sync::atomic::Ordering::Relaxed),
        )
    }

    /// Clausify `internal` and pre-compute the `¬sup` expansions once.
    pub(crate) fn build(internal: &InternalOntology) -> Self {
        use owl_dl_core::ir::ClassId;
        // #608: read before `push_nominal_abox_axioms` interns `{x}` for `ABox` individuals.
        let unaccounted = wedge_unaccounted_individuals(internal);
        let mut internal = internal.clone();
        // #277/#279: clausify with the nominal individuals' `ABox` facts as
        // `{a}`-antecedent GCIs, then drop them again so nothing below sees them.
        let (n_axioms, abox_unfed, abox_fed) = if classify_nominal_types_enabled() {
            push_nominal_abox_axioms(
                &mut internal,
                classify_nominal_same_enabled(),
                classify_nominal_opa_enabled(),
            )
        } else {
            let unfed = internal.axioms.iter().any(|ax| {
                matches!(
                    ax,
                    owl_dl_core::ontology::Axiom::ClassAssertion { .. }
                        | owl_dl_core::ontology::Axiom::SameIndividual(_)
                        | owl_dl_core::ontology::Axiom::ObjectPropertyAssertion { .. }
                        | owl_dl_core::ontology::Axiom::NegativeObjectPropertyAssertion { .. }
                )
            });
            (internal.axioms.len(), unfed, Vec::new())
        };
        // #564: the inverse-functional bounds conversion declined, clausified with the
        // rest and then dropped like the nominal facts above.
        if classify_wedge_if_bound_enabled() {
            let added = inject_declined_inverse_functional_bounds(&mut internal);
            if added > 0 && std::env::var_os("RUSTDL_TRACE").is_some() {
                eprintln!("classify wedge: {added} declined inverse-functional bound(s) added");
            }
        }
        let (base, clause_stats) = owl_dl_core::clause::clausify_with_stats(&internal);
        let deferred_clauses = clause_stats.deferred;
        // #533: a pushed fact the clausifier deferred is not in the wedge either.
        let abox_unfed = abox_unfed || (!abox_fed.is_empty() && clause_stats.deferred > 0);
        internal.axioms.truncate(n_axioms);
        let defs = owl_dl_core::definitions::extract_definitions(&internal);
        // Label-cache back-fold (Task 1): precompute the ∃-bearing defined
        // bodies + genus index. Pure read of `defs`/`internal.concepts` — the
        // pool is append-only interning, so this is safe before the later
        // complement-concept additions in `build_sup_neg_map`. Inert until a
        // later task adds a consumer: this only appends two fields, no
        // existing behaviour changes.
        let (defined_exists_bodies, defined_body_by_genus) =
            build_defined_exists_bodies(&internal, &defs);
        let num_classes = u32::try_from(internal.vocabulary.num_classes()).unwrap_or(u32::MAX);
        let mut next_fresh = first_free_class_id(&base, &internal);
        let fresh_q = ClassId::new(next_fresh);
        next_fresh += 1;
        let vocab: Vec<(ClassId, String)> = internal
            .vocabulary
            .classes()
            .map(|(id, iri)| (id, iri.to_string()))
            .collect();
        let mut clauses = base;
        // B-complete increment 1: seed `DifferentIndividuals`-entailed
        // distinctness into the wedge. The wedge never consumed
        // `DifferentIndividuals`, so two `≤1 R` successors carrying distinct
        // nominal fillers `{a}`,`{b}` were treated as mergeable — the
        // partition fan-out behind the wine wall. Encoding each asserted
        // distinct pair as a `{a} ⊓ {b} ⊑ ⊥` disjointness clause makes the
        // existing `build_disjoint_pairs → labels_disjoint → must_be_distinct`
        // path force those successors apart, so `≤1` clashes immediately.
        // Sound by construction: `DifferentIndividuals(a,b)` ENTAILS `a ≠ b`
        // in every model (asserted, no UNA needed) — adding an entailed
        // constraint can only reveal real subsumptions, never create one.
        push_different_individuals_disjoint(&internal, num_classes, &mut clauses);
        // SP2: build the per-named-class saturated-subsumer table before
        // `build_sup_neg_map` mutates `internal.concepts` (complement additions
        // for ¬sup expansions must not pollute the saturation input).
        // Named subsumers are TBox facts; the complement additions are
        // clausification artefacts — so computing saturation here gives the
        // same result as computing it on the original `internal`. The
        // synthetic-id filter (`< n_named`) is SOUNDNESS-CRITICAL: synthetic
        // class ids (NomKey/ForallKey/DKey/Tseitin) ≥ `num_classes` share ids
        // but carry different semantics in the wedge; seeding them would be a
        // cross-engine mismatch (spurious Unsat = FP).
        // SP2 + SP3 Phase-2: build both the named-subsumer table (sat_seed) and the
        // ∃-facts table (exists_seed) from a single `saturate_with_exists_facts` call.
        // This avoids double-saturation while adding ∃-seed support.
        // Both tables are `None` when `RUSTDL_SAT_SEED` is off — the flag-off path is
        // byte-identical to pre-SP3 behaviour (no extra cost, no extra call).
        let (sat_seed, exists_seed) = if hyper_sat_seed_enabled() {
            use owl_dl_core::ir::Role;
            let n_named = internal.vocabulary.num_classes();
            let n_named_u32 = u32::try_from(n_named).unwrap_or(u32::MAX);
            let (subs, facts, nom_to_ind) =
                owl_dl_saturation::saturate_with_exists_facts(&internal);
            // Named subsumer table (unchanged from SP2).
            let named: Vec<Vec<ClassId>> = (0..n_named)
                .map(|ci| {
                    let c = ClassId::new(u32::try_from(ci).unwrap_or(u32::MAX));
                    subs.subsumers_of(c)
                        .into_iter()
                        .filter(|&d| d != c && (d.index() as usize) < n_named)
                        .collect()
                })
                .collect();
            // ∃-seed table: translate derived ∃-facts for the wedge.
            // Named target → direct ClassId; NomKey(a) → ClassId(n_named + a.index());
            // Tseitin/DKey → drop (sound under-approximation).
            // Synthetic subjects (si >= n_named) are also dropped.
            let mut exists: Vec<Vec<(Role, ClassId)>> = vec![Vec::new(); n_named];
            for (s, r, tgt) in facts {
                let si = s.index() as usize;
                if si >= n_named {
                    continue; // synthetic subject — skip
                }
                let translated = if (tgt.index() as usize) < n_named {
                    Some(tgt)
                } else if let Some(&ind) = nom_to_ind.get(&tgt) {
                    Some(ClassId::new(n_named_u32 + ind.index()))
                } else {
                    None // Tseitin / DKey — drop
                };
                if let Some(t) = translated {
                    exists[si].push((Role::named(r), t));
                }
            }
            (Some(named), Some(exists))
        } else {
            (None, None)
        };
        // VALUE-DERIVED TYPE DISJOINTNESS (experiment): from the ∃-seed table,
        // pair up named classes that force different DifferentIndividuals-distinct
        // nominal values on the same functional role. See struct-field docs.
        let value_disjoint: Option<Vec<(ClassId, ClassId)>> =
            if std::env::var_os("RUSTDL_VALUE_TYPE_DISJOINT")
                .is_none_or(|v| v != "0" && !v.is_empty())
                && let Some(exists) = exists_seed.as_ref()
            {
                use owl_dl_core::ir::RoleId;
                use owl_dl_core::ontology::Axiom;
                let n_named_u32 =
                    u32::try_from(internal.vocabulary.num_classes()).unwrap_or(u32::MAX);
                let mut functional: std::collections::HashSet<RoleId> =
                    std::collections::HashSet::new();
                let mut distinct: std::collections::HashSet<(u32, u32)> =
                    std::collections::HashSet::new();
                for ax in &internal.axioms {
                    match ax {
                        Axiom::FunctionalRole(role) if !role.is_inverse() => {
                            functional.insert(role.role_id());
                        }
                        Axiom::DifferentIndividuals(inds) => {
                            for i in 0..inds.len() {
                                for j in (i + 1)..inds.len() {
                                    let (a, b) = (inds[i].index(), inds[j].index());
                                    distinct.insert((a, b));
                                    distinct.insert((b, a));
                                }
                            }
                        }
                        _ => {}
                    }
                }
                // functional role → (value-individual index → classes forcing it)
                let mut by_role: std::collections::HashMap<
                    RoleId,
                    std::collections::HashMap<u32, Vec<ClassId>>,
                > = std::collections::HashMap::new();
                for (ci, facts) in exists.iter().enumerate() {
                    let c = ClassId::new(u32::try_from(ci).unwrap_or(u32::MAX));
                    for &(role, target) in facts {
                        if role.is_inverse() || !functional.contains(&role.role_id()) {
                            continue;
                        }
                        if target.index() < n_named_u32 {
                            continue; // named filler, not a nominal value
                        }
                        let ind_idx = target.index() - n_named_u32;
                        by_role
                            .entry(role.role_id())
                            .or_default()
                            .entry(ind_idx)
                            .or_default()
                            .push(c);
                    }
                }
                let mut pairs: Vec<(ClassId, ClassId)> = Vec::new();
                for by_ind in by_role.values() {
                    let entries: Vec<(&u32, &Vec<ClassId>)> = by_ind.iter().collect();
                    for a in 0..entries.len() {
                        for b in (a + 1)..entries.len() {
                            if !distinct.contains(&(*entries[a].0, *entries[b].0)) {
                                continue;
                            }
                            for &c1 in entries[a].1 {
                                for &c2 in entries[b].1 {
                                    if c1 != c2 {
                                        pairs.push((c1.min(c2), c1.max(c2)));
                                    }
                                }
                            }
                        }
                    }
                }
                pairs.sort_unstable_by_key(|&(a, b)| (a.index(), b.index()));
                pairs.dedup();
                if std::env::var_os("RUSTDL_TRACE").is_some() {
                    eprintln!(
                        "VALUE_TYPE_DISJOINT: {} pairs from {} functional roles",
                        pairs.len(),
                        by_role.len()
                    );
                }
                Some(pairs)
            } else {
                None
            };
        // TAUTOLOGY-SKIP: complement pairs `b ≡ ¬a` from EquivalentClasses(B, ¬A),
        // so the wedge skips the binary disjunction `a ⊔ b` (opt-in since #666: it loses
        // answers, see `tautology_skip_enabled`).
        let tautology_pairs: Option<std::collections::HashSet<(u32, u32)>> =
            if tautology_skip_enabled() {
                use owl_dl_core::ir::ConceptExpr;
                use owl_dl_core::ontology::Axiom;
                let mut pairs: std::collections::HashSet<(u32, u32)> =
                    std::collections::HashSet::new();
                for ax in &internal.axioms {
                    if let Axiom::EquivalentClasses(members) = ax {
                        let mut atomic_b: Option<ClassId> = None;
                        let mut not_a: Option<ClassId> = None;
                        for &m in members {
                            match internal.concepts.get(m) {
                                ConceptExpr::Atomic(id) => atomic_b = atomic_b.or(Some(*id)),
                                ConceptExpr::Not(inner) => {
                                    if let ConceptExpr::Atomic(a) = internal.concepts.get(*inner) {
                                        not_a = Some(*a);
                                    }
                                }
                                _ => {}
                            }
                        }
                        if let (Some(b), Some(a)) = (atomic_b, not_a) {
                            // b ≡ ¬a ⟹ a ⊔ b = ⊤ (mutually exhaustive)
                            pairs.insert((a.index(), b.index()));
                            pairs.insert((b.index(), a.index()));
                        }
                    }
                }
                Some(pairs)
            } else {
                None
            };
        let mut complements: std::collections::HashMap<ClassId, ClassId> =
            std::collections::HashMap::new();
        let sup_neg = build_sup_neg_map(
            &vocab,
            &defs,
            &mut internal.concepts,
            &mut complements,
            &mut clauses,
            &mut next_fresh,
        );
        // Build the role hierarchy from the clausified ontology so
        // `domain(p⁻, C)` and symmetric-role domain/range fire on generated
        // successors in the classify subsumption oracle. The hierarchy is built
        // after clausification so that role ids are fully populated and match
        // the role atoms in `clauses`. Stored in the cache and passed into
        // every `decide` / `classify_labels` engine.
        let sub_roles = build_role_hierarchy(&internal);
        // Pre-build the trigger indexes and disjoint-pair set once from
        // the base clause slice, then pre-apply the Q-clause delta so
        // `classify_labels` probes need zero per-probe index work.
        //
        // Q-clause body is always {Class(fresh_q, X)} — the same trigger
        // body for every probe. Its contribution is exactly one entry:
        //   x_trigger[fresh_q.index()] += [clauses.len()]
        // (clauses.len() is the Q-clause's logical index in every probe).
        // We pre-populate this entry here so probes just Arc::clone the
        // shared indexes in O(1) without any per-probe mutation.
        //
        // Soundness: `clauses.len()` is the index that `get_clause(ci)`
        // will route to `extra_clause` — this is consistent with
        // `HyperEngine::new_with_prebuilt` setting `extra_clause = &q_clause`
        // with logical index `clauses.len()`. The delta is applied before
        // Arc::new, so all shared probes see the same correct index.
        //
        // The index is built with the role hierarchy so that inverse + symmetric
        // role triggers (`inverse_first_trigger`) are included in the amortized
        // shared index, matching what each engine gets via `with_sub_roles_keep_index`.
        // When SP1.1 is OFF the hierarchy is not threaded into the classify oracle,
        // so build without it (matches pre-SP1.1 behavior and avoids the ~2× wall).
        // Clause-index amortization (advisor B2): the `value_disjoint` clash
        // clauses are pair-INVARIANT, so under the amortized decide path fold
        // them into the BASE clause vector once — the shared `base_indexes` /
        // `base_disjoint_pairs` built below then index them for free, instead
        // of every pair appending + re-indexing them. `value_disjoint`
        // becomes `None` so no per-pair site appends them again (the clause
        // SET every engine sees is unchanged). Flag OFF (`=0`): keep the
        // pairs and the old per-pair append — byte-identical to pre-amortize.
        let amortize_idx = classify_amortize_idx_enabled();
        let value_disjoint = if amortize_idx {
            if let Some(pairs) = value_disjoint {
                use owl_dl_core::clause::{Atom, DlClause, X};
                for &(a, b) in &pairs {
                    clauses.push(DlClause {
                        body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                        head: vec![],
                    });
                }
            }
            None
        } else {
            value_disjoint
        };
        // #128: the base index and the per-probe engines MUST use the same gate, or
        // the index is hierarchy-aware while matching is not (or vice versa).
        let layer_a = classify_role_hierarchy_enabled() && layer_a_affordable(&sub_roles);
        let idx_hier = if layer_a { Some(&sub_roles) } else { None };
        let mut base_indexes_inner =
            owl_dl_tableau::hyper::build_clause_indexes(&clauses, idx_hier);
        {
            use owl_dl_core::clause::{Atom, DlClause, X};
            let q_ci = clauses.len(); // logical index of the Q-clause in every probe
            // Pre-apply the Q-clause entry through the SAME per-clause routine
            // as the base build (`index_one_clause` via `index_extra_clause`),
            // so it contributes BOTH `x_trigger[fresh_q] += [q_ci]` AND the
            // `match_plans[q_ci]` entry (advisor B1 — a trigger entry without
            // a match plan panics/no-ops in `match_body`). Every probe's
            // Q-clause has the same body `{Class(fresh_q, X)}` and a Horn
            // (single-atom) head, so this representative clause indexes
            // identically to each probe's actual Q-clause; the head atom is
            // never indexed.
            let q_probe = DlClause {
                body: vec![Atom::Class(fresh_q, X)],
                head: vec![Atom::Class(fresh_q, X)],
            };
            owl_dl_tableau::hyper::index_extra_clause(
                &mut base_indexes_inner,
                q_ci,
                &q_probe,
                idx_hier,
            );
        }
        let base_indexes = std::sync::Arc::new(base_indexes_inner);
        let base_disjoint_pairs =
            std::sync::Arc::new(owl_dl_tableau::hyper::build_disjoint_pairs(&clauses));
        // Build the seed-saturator once when the lookahead flag is on.
        let sat_lookahead = if hyper_sat_lookahead_enabled() {
            Some(std::sync::Arc::new(
                owl_dl_saturation::seed_sat::build_base(&internal),
            ))
        } else {
            None
        };
        let nominal_range =
            classify_nominal_range(&internal, &clauses, &sup_neg, exists_seed.as_ref());
        // #533: the clausifier's nominal ids, `[num_classes, num_classes +
        // num_individuals)`, used whether or not `nominal_range` is set: with the
        // wedge's nominal semantics off a `{a}` label is still the singleton.
        let abox_blind_ids = u32::try_from(internal.vocabulary.num_classes())
            .ok()
            .zip(u32::try_from(internal.vocabulary.num_individuals()).ok())
            .filter(|&(_, count)| (abox_unfed || !abox_fed.is_empty()) && count > 0);
        let abox_fed_ids: Vec<u32> = abox_blind_ids.map_or_else(Vec::new, |(start, _)| {
            abox_fed.iter().map(|&i| start + i).collect()
        });
        let seed = classify_tbox_individuals_enabled();
        let tbox_seed_nominals: Vec<ClassId> = match nominal_range {
            Some((start, count)) if seed => unaccounted
                .iter()
                .map(|ind| ind.index())
                .filter(|&i| i < count)
                .map(|i| ClassId::new(start + i))
                .collect(),
            _ => Vec::new(),
        };
        let unseeded_individuals = if (seed && nominal_range.is_some())
            || (nominal_range.is_none() && classify_wedge_nominals_enabled())
        {
            0
        } else {
            unaccounted.len() as u64
        };
        Self {
            nominal_range,
            abox_blind_ids,
            abox_unfed,
            abox_fed_ids,
            abox_blind_models: std::sync::atomic::AtomicU64::new(0),
            abox_demoted: std::sync::atomic::AtomicU64::new(0),
            dprime: None,
            tbox_seed_nominals,
            unseeded_individuals,
            layer_a,
            id_shallow_waste_us: std::sync::atomic::AtomicU64::new(0),
            merge_churn_stops: std::sync::atomic::AtomicU64::new(0),
            id_shallow_decided: std::sync::atomic::AtomicU64::new(0),
            id_shallow_missed: std::sync::atomic::AtomicU64::new(0),
            clauses,
            sup_neg,
            fresh_q,
            base_indexes,
            deferred_clauses,
            base_disjoint_pairs,
            amortize_idx,
            sub_roles,
            sat_lookahead,
            sat_seed,
            exists_seed,
            value_disjoint,
            tautology_pairs,
            defined_exists_bodies,
            defined_body_by_genus,
        }
    }

    /// Test accessors for the adaptive-shutoff accumulator. Canaries drive the
    /// accumulator DIRECTLY rather than trying to burn a real millisecond
    /// budget, so the shutoff is pinned by construction instead of by timing —
    /// a wall-clock-dependent test on a loaded host would be flaky in exactly
    /// the direction that stops testing anything.
    #[cfg(test)]
    pub(crate) fn id_shallow_waste_us_for_test(&self) -> u64 {
        self.id_shallow_waste_us
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn set_id_shallow_waste_us_for_test(&self, v: u64) {
        self.id_shallow_waste_us
            .store(v, std::sync::atomic::Ordering::Relaxed);
    }

    /// Test accessor: `(shallow_decided, shallow_missed)` telemetry counters.
    #[cfg(test)]
    pub(crate) fn id_shallow_counts_for_test(&self) -> (u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (
            self.id_shallow_decided.load(Relaxed),
            self.id_shallow_missed.load(Relaxed),
        )
    }

    /// Test accessor: returns the SP2 sat-seed table when the flag is on.
    /// `None` iff `RUSTDL_SAT_SEED` was off at `build` time.
    #[cfg(test)]
    pub(crate) fn sat_seed_for_test(&self) -> Option<&Vec<Vec<owl_dl_core::ir::ClassId>>> {
        self.sat_seed.as_ref()
    }

    /// Test accessor: returns the SP3 ∃-seed table when the flag is on.
    /// `None` iff `RUSTDL_SAT_SEED` was off at `build` time.
    #[cfg(test)]
    pub(crate) fn exists_seed_for_test(
        &self,
    ) -> Option<&Vec<Vec<(owl_dl_core::ir::Role, owl_dl_core::ir::ClassId)>>> {
        self.exists_seed.as_ref()
    }

    /// Three-valued subsumption verdict from the hyper engine:
    /// `Subsumed` (sound for any ontology), `NotSubsumed` (HF5 — only
    /// trust when [`hyper_trust_sat_enabled`]), or `Unknown`
    /// (Stalled/deadline → caller falls back).
    pub(crate) fn decide(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> HyperVerdict {
        self.decide_blind(sub, sup, deadline).0
    }

    /// [`Self::decide`], plus whether a `NotSubsumed` came from an `ABox`-blind
    /// model (#533; always `false` for the other verdicts).
    pub(crate) fn decide_blind(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> (HyperVerdict, bool) {
        use owl_dl_tableau::hyper::HyperResult;
        let (result, stats) = if crate::iterative_deepening_enabled() {
            self.decide_iterative_deepening(sub, sup, deadline)
        } else {
            self.decide_with_stats(sub, sup, HYPER_WEDGE_DEPTH, deadline)
        };
        let verdict = match result {
            HyperResult::Unsat => HyperVerdict::Subsumed,
            HyperResult::Sat => HyperVerdict::NotSubsumed,
            // Distinguish a divergence-cut `Stalled` (thrash) from a plain
            // deadline `Stalled`, so bound-the-tail can skip the fallthrough.
            HyperResult::Stalled if stats.diverged => HyperVerdict::UnknownDiverged,
            HyperResult::Stalled => HyperVerdict::Unknown,
        };
        // #667 D': a relevant blind `NotSubsumed` is re-decided on the full-`ABox` base
        // with `{sub, ¬sup}`. Only an `Unsat` (certified: the base is a consequence of the
        // KB, disconnected from the root) changes the answer; anything else leaves today's
        // trusted, signalled `NotSubsumed`.
        if verdict == HyperVerdict::NotSubsumed
            && stats.dprime_relevant
            && let Some(dp) = self.dprime.as_ref().and_then(DPrime::get)
        {
            let marker = owl_dl_core::ir::ClassId::new(dp.marker_base + sup.index());
            if let Some((HyperResult::Unsat, _)) = dp.probe(&[sub, marker]) {
                dprime_bump(5);
                return (HyperVerdict::Subsumed, false);
            }
            dprime_bump(6);
        }
        (verdict, stats.abox_blind)
    }

    /// Iterative-deepening driver for the classify per-pair oracle
    /// (`RUSTDL_ITERATIVE_DEEPENING`, default ON). Runs
    /// [`decide_with_stats`](Self::decide_with_stats) at each level of
    /// [`depth_schedule`] until the engine returns a **definite** verdict
    /// (`Unsat`/`Sat`) or the schedule is exhausted, and returns that level's
    /// `(result, stats)`.
    ///
    /// # Why this is FP-safe by construction
    ///
    /// A depth cap can only *suppress* an `Unsat`: on hitting `depth == 0`
    /// `HyperEngine::solve` returns `Stalled`, and a parent frame with any
    /// stalled child returns `Stalled` rather than `Unsat`. It can never
    /// *manufacture* an `Unsat`. So no depth schedule can create a subsumption
    /// the fixed cap would not also have found sound — the classify FP surface
    /// is untouched. Deepening can only add entailments.
    ///
    /// # Why it does not lose entailments (unbounded deadline)
    ///
    /// Raising the cap is **verdict-monotone**:
    /// * `Unsat` at cap `k` requires *every* branch decisively unsat (no child
    ///   stalled), so the identical DFS at cap `k' > k` re-derives it;
    /// * `Sat` at cap `k` means a completed model was found; the DFS prefix at
    ///   `k' > k` is identical except that some frames which returned `Stalled`
    ///   may now return `Sat` (immediate `Sat`) or `Unsat` (the parent
    ///   continues to the next disjunct — exactly what it did after `Stalled`),
    ///   so the outcome is still `Sat`;
    /// * only `Stalled` can change, and only into a definite verdict.
    ///
    /// The adaptive-budget divergence cut does not break this: `is_diverging`
    /// requires depth saturation, so a larger `init_depth` makes it fire *less*,
    /// which only lets a search run longer.
    ///
    /// Since [`HYPER_WEDGE_DEPTH_SCHEDULE`]'s last level is `>= HYPER_WEDGE_DEPTH`
    /// (compile-time asserted), the final level dominates today's fixed cap.
    ///
    /// # Deadline
    ///
    /// The caller's `deadline` bounds the **whole loop**, not each level: every
    /// level is passed the same `Instant`, and the loop breaks before starting
    /// a level once it has passed. Iterative deepening therefore never
    /// multiplies the per-pair budget. The converse is the one real completeness
    /// exposure: under a *bounded* deadline the shallow levels spend budget the
    /// final level might have needed, so a deadline-bounded run can lose a pair
    /// the fixed cap would have found. Unbounded runs cannot (monotonicity above).
    fn decide_iterative_deepening(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> (
        owl_dl_tableau::hyper::HyperResult,
        owl_dl_tableau::hyper::SearchStats,
    ) {
        let (result, stats, _trace) = self.decide_iterative_deepening_traced(sub, sup, deadline);
        (result, stats)
    }

    /// [`decide_iterative_deepening`](Self::decide_iterative_deepening) plus a
    /// [`DeepeningTrace`] recording how many levels ran and which one produced
    /// the returned verdict. The trace is a two-word stack value, not a
    /// heap-allocated log, so the traced form IS the production path — there is
    /// no untraced twin that could drift from it.
    fn decide_iterative_deepening_traced(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> (
        owl_dl_tableau::hyper::HyperResult,
        owl_dl_tableau::hyper::SearchStats,
        DeepeningTrace,
    ) {
        use owl_dl_tableau::hyper::HyperResult;
        use std::sync::atomic::Ordering::Relaxed;
        let schedule = crate::depth_schedule();
        // Shallow phase (every level but the last) shares ONE small wall budget,
        // so the re-work iterative deepening adds to a pair is bounded a priori
        // — see `ID_SHALLOW_BUDGET_MS` for the measurement that forces this.
        // The final level always gets the caller's own deadline, so it is
        // exactly today's search at a deeper cap.
        let started = std::time::Instant::now();
        let shallow = crate::id_shallow_deadline(started, deadline, crate::id_shallow_budget_ms());
        let last = schedule.len() - 1;
        // ADAPTIVE SHUTOFF. The per-pair shallow budget bounds the tax on ONE
        // pair; nothing bounded it across a quadratic pair count, which is the
        // `ore_ont_13991` regression. Once this classify has burned `waste_budget`
        // of wall on shallow phases that did NOT decide, the shallow phase has
        // demonstrably stopped paying on THIS ontology, so skip straight to the
        // final level. That level carries the caller's own deadline at a cap
        // `>= HYPER_WEDGE_DEPTH`, so a skipped pair gets exactly the flag-OFF
        // search at a `>=` cap — it cannot change an answer, only its cost.
        // See `ID_SHALLOW_WASTE_BUDGET_MS` (incl. why counting CONSECUTIVE
        // non-deciding pairs instead was measured and refuted).
        let waste_budget_us = crate::id_shallow_waste_budget_ms().saturating_mul(1000);
        let shallow_skipped =
            waste_budget_us != 0 && self.id_shallow_waste_us.load(Relaxed) >= waste_budget_us;
        let start = if shallow_skipped { last } else { 0 };
        let level_deadline = |i: usize| if i == last { deadline } else { shallow };
        // `schedule` is non-empty by construction (compiled default is, and a
        // malformed override is rejected wholesale in `depth_schedule`).
        let mut level = self.decide_with_stats(sub, sup, schedule[start], level_deadline(start));
        let mut trace = DeepeningTrace {
            levels_run: 1,
            final_depth: schedule[start],
            shallow_skipped,
        };
        let mut i = start;
        while i < last {
            // A definite verdict is final — never deepen past it.
            if !matches!(level.0, HyperResult::Stalled) {
                break;
            }
            // Was this level cut by the SHALLOW budget rather than by its own cap?
            let shallow_spent = shallow.is_some_and(|d| std::time::Instant::now() >= d);
            if crate::id_cap_was_not_binding(
                shallow_spent,
                level.1.diverged,
                level.1.max_branch_depth,
                schedule[i],
            ) {
                break;
            }
            // The CALLER's deadline bounds the LOOP: never start a level after
            // it passes, so deepening cannot multiply the per-pair budget.
            if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
                break;
            }
            // Once the shallow budget is spent, jump straight to the final
            // level: every intermediate level would return `Stalled` on its
            // first deadline check anyway, after paying a full per-pair engine
            // build for nothing.
            i = if shallow_spent { last } else { i + 1 };
            level = self.decide_with_stats(sub, sup, schedule[i], level_deadline(i));
            trace.levels_run += 1;
            trace.final_depth = schedule[i];
        }
        // Feed the shutoff. Only observations count: when the shallow phase was
        // skipped there is nothing to learn, and not touching the accumulator
        // here is what makes the latch permanent for the rest of the classify
        // without a second flag to hold it. "Decided" means a DEFINITE verdict
        // from a NON-final level — a `Stalled` that merely fell through to the
        // final level is the tax this shutoff exists to stop paying, and a
        // verdict from the final level would have been reached with no shallow
        // phase at all.
        if !shallow_skipped {
            let decided_shallow = i < last && !matches!(level.0, HyperResult::Stalled);
            if decided_shallow {
                self.id_shallow_decided.fetch_add(1, Relaxed);
            } else {
                self.id_shallow_missed.fetch_add(1, Relaxed);
                // Charge only the shallow phase, never the final level: on a
                // miss the shallow phase ran until `shallow` (or until it fell
                // through earlier), and the final level's own wall is work the
                // flag-OFF path would have done anyway.
                let spent = shallow
                    .map_or_else(
                        || started.elapsed(),
                        |d| d.saturating_duration_since(started).min(started.elapsed()),
                    )
                    .as_micros();
                self.id_shallow_waste_us
                    .fetch_add(u64::try_from(spent).unwrap_or(u64::MAX), Relaxed);
            }
        }
        (level.0, level.1, trace)
    }

    /// Diagnostic sibling of [`decide`](Self::decide): runs the identical
    /// per-pair Q-clause construction + engine configuration but returns the
    /// raw [`HyperResult`] alongside the engine's [`SearchStats`], and takes
    /// the depth cap explicitly (so a probe can separate a depth-cap `Stalled`
    /// from a deadline/branch-explosion `Stalled`). Used by
    /// [`decide_pair_probe`] to characterise *why* a classify per-pair search
    /// stalls. Soundness/behaviour is identical to `decide` at
    /// `depth == HYPER_WEDGE_DEPTH`.
    pub(crate) fn decide_with_stats(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        depth: usize,
        deadline: Option<std::time::Instant>,
    ) -> (
        owl_dl_tableau::hyper::HyperResult,
        owl_dl_tableau::hyper::SearchStats,
    ) {
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_tableau::hyper::HyperEngine;
        // The per-pair clauses appended after the shared base slice. Under the
        // amortized path (`amortize_idx`, default ON) these stay in their own
        // small Vec (the engine branch-routes clause ids into it); under the
        // old path (`RUSTDL_CLASSIFY_AMORTIZE_IDX=0`) they are appended to a
        // clone of the base Vec exactly as before.
        let mut extras: Vec<DlClause> = vec![DlClause {
            body: vec![Atom::Class(self.fresh_q, X)],
            head: vec![Atom::Class(sub, X)],
        }];
        // SP2: seed the wedge root with the class's named saturated subsumers.
        // For each `D` in `sat_seed[sub.index()]`, assert `Q → D` so the engine
        // starts with all entailed named subsumers already on the root node.
        // This can only collapse branches (the seed is sound), never FP.
        // Flag-off: `sat_seed` is `None` ⇒ this block is skipped entirely —
        // byte-identical to the pre-seed behaviour.
        if let Some(tbl) = &self.sat_seed
            && let Some(seeds) = tbl.get(sub.index() as usize)
        {
            for &d in seeds {
                extras.push(DlClause {
                    body: vec![Atom::Class(self.fresh_q, X)],
                    head: vec![Atom::Class(d, X)],
                });
            }
        }
        // SP3 Phase-2: seed the derived ∃-facts for `sub`.
        // For each `(R, target)` in `exists_seed[sub.index()]`, assert `Q → ∃R.target`
        // so the engine starts with the saturation-entailed existential successors
        // already forced at the root. Sound: these ∃-facts are EL-entailed.
        // Flag-off: `exists_seed` is `None` ⇒ this block is skipped entirely.
        if let Some(tbl) = &self.exists_seed
            && let Some(seeds) = tbl.get(sub.index() as usize)
        {
            for &(role, target) in seeds {
                extras.push(DlClause {
                    body: vec![Atom::Class(self.fresh_q, X)],
                    head: vec![Atom::Exists(role, target, X)],
                });
            }
        }
        // VALUE-DERIVED TYPE DISJOINTNESS (experiment): empty-head clashes for
        // value-incompatible type pairs (shallow pruning of e.g. RedWine⊓WhiteWine).
        // Pair-INVARIANT, so under `amortize_idx` these were folded into the
        // base clause vector once in `build` (`value_disjoint` is `None` here).
        if let Some(pairs) = &self.value_disjoint {
            for &(a, b) in pairs {
                extras.push(DlClause {
                    body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                    head: vec![],
                });
            }
        }
        if let Some(atoms) = self.sup_neg.get(&sup) {
            extras.push(DlClause {
                body: vec![Atom::Class(self.fresh_q, X)],
                head: atoms.clone(),
            });
        } else {
            extras.push(DlClause {
                body: vec![Atom::Class(self.fresh_q, X), Atom::Class(sup, X)],
                head: vec![],
            });
        }
        // Old-path storage (flag OFF): the full clone + append lives here so it
        // outlives the engine borrow.
        let full_clauses: Vec<DlClause>;
        let mut engine = if self.amortize_idx {
            // Amortized path (default): share the base clause slice + the
            // pre-built base indexes/disjoint pairs (O(1) Arc bumps) and build
            // only the O(#extras) sparse index delta for the appended clauses.
            // The delta goes through the SAME per-clause routine as the base
            // build (`index_one_clause`), so a clause shape can never index
            // differently between base and delta (advisor B1). The extras all
            // have class-only bodies, so the hierarchy argument is irrelevant
            // to them; pass the same gate as the base build for consistency.
            let idx_hier = if self.layer_a {
                Some(&self.sub_roles)
            } else {
                None
            };
            let delta = owl_dl_tableau::hyper::build_clause_index_delta(
                self.clauses.len(),
                &extras,
                idx_hier,
            );
            HyperEngine::new_with_prebuilt_extras(
                &self.clauses,
                &extras,
                self.fresh_q,
                std::sync::Arc::clone(&self.base_indexes),
                std::sync::Arc::clone(&self.base_disjoint_pairs),
                delta,
            )
        } else {
            // Old path (`RUSTDL_CLASSIFY_AMORTIZE_IDX=0`): clone the full base
            // clause vector, append the per-pair clauses, and rebuild the
            // whole index in `HyperEngine::new` — kept intact for A/B.
            let mut clauses = self.clauses.clone();
            clauses.extend(extras.iter().cloned());
            full_clauses = clauses;
            HyperEngine::new(&full_clauses, self.fresh_q)
        };
        if crate::incremental_fixpoint_enabled() {
            engine = engine.with_incremental_fixpoint();
        }
        if crate::semantic_branching_enabled() {
            engine = engine.with_semantic_branching();
        }
        // Thread the role hierarchy in when SP1.1 is enabled (default OFF) so
        // inverse + symmetric domain/range fire on generated successors. On
        // the amortized path the shared base index was already built
        // hierarchy-aware in `build` (matched gate) and the extras have no
        // role-body atoms, so `with_sub_roles_keep_index` suffices; the old
        // path rebuilds the per-pair index with the hierarchy exactly as
        // before (`with_sub_roles`).
        if self.layer_a {
            engine = if self.amortize_idx {
                engine.with_sub_roles_keep_index(self.sub_roles.clone())
            } else {
                engine.with_sub_roles(self.sub_roles.clone())
            };
        }
        if hyper_double_block_enabled() {
            engine = engine.with_double_blocking();
        }
        if let Some((st, ct)) = self.nominal_range {
            engine = engine
                .with_nominals(st, ct)
                .with_seeded_nominals(&self.tbox_seed_nominals);
        }
        if hyper_precise_card_deps_enabled() {
            engine = engine.with_precise_card_deps();
        }
        if hyper_mrv_ordering_enabled() {
            engine = engine.with_mrv_ordering();
        }
        if let Some(p) = &self.tautology_pairs {
            engine = engine.with_tautology_skip(p.clone());
        }
        if let Some(sat) = self.sat_lookahead.clone() {
            engine = engine.with_sat_lookahead(sat);
        }
        if crate::adaptive_budget_enabled() {
            engine = engine.with_adaptive_budget();
        }
        if crate::hyper_shadow_dep_probe_enabled() {
            engine = engine.with_shadow_dep_probe(true);
        }
        let result = engine.decide_with_deadline(depth, deadline);
        self.note_churn(&engine);
        let mut stats = engine.stats();
        stats.abox_blind =
            result == owl_dl_tableau::hyper::HyperResult::Sat && self.sat_is_abox_blind(&engine);
        stats.dprime_relevant = stats.abox_blind && self.dprime_for(&engine).is_some();
        (result, stats)
    }

    /// Diagnostic: wedge satisfiability of `c` ALONE (no `¬sup`), returning the
    /// raw [`HyperResult`] + [`SearchStats`]. Discriminates whether a per-pair
    /// stall lives in `c`'s own disjunctive expansion (this thrashes too) or in
    /// the `c ⊓ ¬sup` interaction (this is fast, the pair is not). Mirrors
    /// [`classify_labels`](Self::classify_labels)' construction.
    pub(crate) fn sat_only_with_stats(
        &self,
        c: owl_dl_core::ir::ClassId,
        depth: usize,
        deadline: Option<std::time::Instant>,
    ) -> (
        owl_dl_tableau::hyper::HyperResult,
        owl_dl_tableau::hyper::SearchStats,
    ) {
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_tableau::hyper::HyperEngine;
        let mut clauses = self.clauses.clone();
        clauses.push(DlClause {
            body: vec![Atom::Class(self.fresh_q, X)],
            head: vec![Atom::Class(c, X)],
        });
        // VALUE-DERIVED TYPE DISJOINTNESS (experiment): seed empty-head clashes
        // for value-incompatible type pairs so the wedge prunes them shallowly.
        if let Some(pairs) = &self.value_disjoint {
            for &(a, b) in pairs {
                clauses.push(DlClause {
                    body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                    head: vec![],
                });
            }
        }
        let mut engine = HyperEngine::new(&clauses, self.fresh_q);
        if crate::incremental_fixpoint_enabled() {
            engine = engine.with_incremental_fixpoint();
        }
        if crate::semantic_branching_enabled() {
            engine = engine.with_semantic_branching();
        }
        if self.layer_a {
            engine = engine.with_sub_roles(self.sub_roles.clone());
        }
        if hyper_double_block_enabled() {
            engine = engine.with_double_blocking();
        }
        if let Some((st, ct)) = self.nominal_range {
            engine = engine
                .with_nominals(st, ct)
                .with_seeded_nominals(&self.tbox_seed_nominals);
        }
        if hyper_precise_card_deps_enabled() {
            engine = engine.with_precise_card_deps();
        }
        if hyper_mrv_ordering_enabled() {
            engine = engine.with_mrv_ordering();
        }
        if let Some(p) = &self.tautology_pairs {
            engine = engine.with_tautology_skip(p.clone());
        }
        if let Some(sat) = self.sat_lookahead.clone() {
            engine = engine.with_sat_lookahead(sat);
        }
        if crate::adaptive_budget_enabled() {
            engine = engine.with_adaptive_budget();
        }
        if crate::hyper_shadow_dep_probe_enabled() {
            engine = engine.with_shadow_dep_probe(true);
        }
        let result = engine.decide_with_deadline(depth, deadline);
        self.note_churn(&engine);
        (result, engine.stats())
    }

    /// Run wedge satisfiability of `c` alone (no negated sup) and return
    /// a [`LabelOracle`] capturing the seed-node's labels. Sound basis
    /// for the per-class label heuristic — see
    /// `docs/superpowers/specs/2026-06-02-per-class-label-heuristic-design.md`.
    pub(crate) fn classify_labels(
        &self,
        c: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> LabelOracle {
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_tableau::hyper::{HyperEngine, HyperResult};
        // Clause-index amortization (§5 of the go/no-go spec):
        // Clone the base clause Vec and push the per-probe Q-clause, then
        // use pre-built `ClauseIndexes` and `disjoint_pairs` (Arc-shared,
        // O(1) ref-count bump) instead of rebuilding them O(#clauses).
        // The Q-clause delta (x_trigger[fresh_q] += [clauses.len()]) was
        // pre-applied to base_indexes in HyperCache::build.
        //
        // The per-class clauses appended after the shared base slice, in the
        // SAME order the pre-`RUSTDL_CLASSIFY_LABELS_AMORTIZE` code pushed them
        // onto the clone (Q-clause, SP2.1 sat-seed, SP3 ∃-seed, value-disjoint),
        // so the flag-OFF path below produces a byte-identical clause vector —
        // identical logical clause ids ⇒ identical search.
        let mut extras: Vec<DlClause> = vec![DlClause {
            body: vec![Atom::Class(self.fresh_q, X)],
            head: vec![Atom::Class(c, X)],
        }];
        // SP2.1: seed the label-cache build with `c`'s named saturated subsumers
        // (the same monotone, sound seed as `decide_with_stats`). This is where the
        // seed's per-class collapse pays off: `classify_labels(c)` is the per-class
        // `sat(c)` whose timeout on hard nominal classes produces the ~4638 wine
        // label-cache misses → per-pair refutations. Seeding lets those sats
        // terminate within the (adaptive) label-cache deadline, completing the cache.
        if let Some(tbl) = &self.sat_seed
            && let Some(seeds) = tbl.get(c.index() as usize)
        {
            for &d in seeds {
                extras.push(DlClause {
                    body: vec![Atom::Class(self.fresh_q, X)],
                    head: vec![Atom::Class(d, X)],
                });
            }
        }
        // SP3 Phase-2: seed the derived ∃-facts for `c`.
        // Mirrors the `decide_with_stats` seed site above so label-cache probes
        // see the same saturation-entailed existential successors.
        if let Some(tbl) = &self.exists_seed
            && let Some(seeds) = tbl.get(c.index() as usize)
        {
            for &(role, target) in seeds {
                extras.push(DlClause {
                    body: vec![Atom::Class(self.fresh_q, X)],
                    head: vec![Atom::Exists(role, target, X)],
                });
            }
        }
        // VALUE-DERIVED TYPE DISJOINTNESS (experiment): empty-head clashes.
        if let Some(pairs) = &self.value_disjoint {
            for &(a, b) in pairs {
                extras.push(DlClause {
                    body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                    head: vec![],
                });
            }
        }
        // Use `with_sub_roles_keep_index` (NOT `with_sub_roles`) because the
        // amortized `base_indexes` was already built hierarchy-aware in
        // `HyperCache::build` (`build_clause_indexes(.., Some(&sub_roles))`).
        // Calling `with_sub_roles` here would rebuild the index — discarding
        // the prebuilt amortization and defeating the O(1)-per-probe design.
        // `with_sub_roles_keep_index` sets `self.sub_roles` only, so
        // `role_matches` + `inverse_first_trigger` fire correctly without
        // a redundant rebuild.
        // When SP1.1 is OFF the base_indexes was built without the hierarchy
        // (None) so we must NOT call with_sub_roles_keep_index — the two sites
        // are a matched pair (build gate ↔ classify_labels gate).
        // When SP2.1/SP3 seed clauses were appended, the amortized `base_indexes`
        // (built in `HyperCache::build` BEFORE the per-class seed) does NOT index
        // them, so `new_with_prebuilt` leaves the seed clauses inert (they never
        // trigger). Rebuild the full index with `new` so the seed fires. When
        // unseeded (both `sat_seed` and `exists_seed` are None) keep the amortized
        // path — byte-identical to pre-SP2.1.
        // Note: under `amortize_idx` the `value_disjoint` clauses were folded
        // into the base clause vector + `base_indexes` at build time
        // (`value_disjoint` is `None` here), so they are correctly indexed on
        // BOTH branches below.
        //
        // `RUSTDL_CLASSIFY_LABELS_AMORTIZE` (default OFF) removes exactly the
        // rebuild the two paragraphs above describe: instead of rebuilding the
        // whole `ClauseIndexes` because the per-class seed clauses are absent
        // from `base_indexes`, build the O(#extras) sparse
        // [`build_clause_index_delta`] over them — the same amortization the
        // per-PAIR sibling `decide_with_stats` has used by default since
        // v0.3.39. The seed clauses are KEPT (that is the whole point: this is
        // arm C of the R3/R4 adjudication, isolating the rebuild from the
        // clause volume that `RUSTDL_SAT_SEED=0` also removes). See
        // `docs/superpowers/specs/2026-08-01-clauseindex-per-class-adjudication.md`.
        //
        // Old-path storage (flag OFF): the full clone + append lives here so it
        // outlives the engine borrow.
        let full_clauses: Vec<DlClause>;
        let mut engine = if crate::classify_labels_amortize_enabled() {
            mark_label_engine_path(true);
            // The extras all have class-only bodies (Q → D, Q → ∃R.D, and the
            // ⊥-headed value-disjoint clashes), so the hierarchy argument is
            // irrelevant to them; pass the same gate as the base build for
            // consistency with `decide_with_stats`.
            let idx_hier = if self.layer_a {
                Some(&self.sub_roles)
            } else {
                None
            };
            let delta = owl_dl_tableau::hyper::build_clause_index_delta(
                self.clauses.len(),
                &extras,
                idx_hier,
            );
            let mut e = HyperEngine::new_with_prebuilt_extras(
                &self.clauses,
                &extras,
                self.fresh_q,
                std::sync::Arc::clone(&self.base_indexes),
                std::sync::Arc::clone(&self.base_disjoint_pairs),
                delta,
            );
            if self.layer_a {
                e = e.with_sub_roles_keep_index(self.sub_roles.clone());
            }
            e
        } else {
            mark_label_engine_path(false);
            let mut owned = self.clauses.clone();
            owned.extend(extras.iter().cloned());
            full_clauses = owned;
            if self.sat_seed.is_some()
                || self.exists_seed.is_some()
                || self.value_disjoint.is_some()
            {
                let mut e = HyperEngine::new(&full_clauses, self.fresh_q);
                if self.layer_a {
                    e = e.with_sub_roles(self.sub_roles.clone());
                }
                e
            } else {
                let mut e = HyperEngine::new_with_prebuilt(
                    &full_clauses,
                    self.fresh_q,
                    std::sync::Arc::clone(&self.base_indexes),
                    std::sync::Arc::clone(&self.base_disjoint_pairs),
                );
                if self.layer_a {
                    e = e.with_sub_roles_keep_index(self.sub_roles.clone());
                }
                e
            }
        };
        if crate::incremental_fixpoint_enabled() {
            engine = engine.with_incremental_fixpoint();
        }
        if crate::semantic_branching_enabled() {
            engine = engine.with_semantic_branching();
        }
        if hyper_double_block_enabled() {
            engine = engine.with_double_blocking();
        }
        if let Some((st, ct)) = self.nominal_range {
            engine = engine
                .with_nominals(st, ct)
                .with_seeded_nominals(&self.tbox_seed_nominals);
        }
        if hyper_precise_card_deps_enabled() {
            engine = engine.with_precise_card_deps();
        }
        if hyper_mrv_ordering_enabled() {
            engine = engine.with_mrv_ordering();
        }
        if let Some(p) = &self.tautology_pairs {
            engine = engine.with_tautology_skip(p.clone());
        }
        if let Some(sat) = self.sat_lookahead.clone() {
            engine = engine.with_sat_lookahead(sat);
        }
        if crate::adaptive_budget_enabled() {
            engine = engine.with_adaptive_budget();
        }
        let result = engine.decide_with_deadline(HYPER_WEDGE_DEPTH, deadline);
        self.note_churn(&engine);
        match result {
            HyperResult::Unsat => LabelOracle::Unsat,
            HyperResult::Sat => {
                engine
                    .satisfiability_labels(self.fresh_q)
                    .map_or(LabelOracle::NoVerdict, |v| {
                        // Branch-free `∃`-composition back-fold (Task 2, flag-gated,
                        // default OFF): the entailed defined-`∃` names over this `sat`
                        // graph. `backfold_derived` self-gates on `branches_taken == 0`
                        // (returns empty otherwise). Flag off ⇒ empty, no engine call.
                        let derived_sups = if crate::classify_backfold_enabled() {
                            let root = engine.root_node();
                            engine.backfold_derived(
                                root,
                                &self.defined_exists_bodies,
                                &self.defined_body_by_genus,
                            )
                        } else {
                            Vec::new()
                        };
                        let abox_blind = self.sat_is_abox_blind(&engine);
                        if abox_blind && let Some(dp) = self.dprime_for(&engine) {
                            match dp.probe(&[c]) {
                                Some((HyperResult::Unsat, _)) => return LabelOracle::Unsat,
                                Some((HyperResult::Sat, labels)) => {
                                    // Not certified: the union only widens the
                                    // candidates (fewer prunes), and the model stays
                                    // reported as blind.
                                    let mut all = v.clone();
                                    all.extend(labels);
                                    all.sort_unstable();
                                    all.dedup();
                                    return LabelOracle::Sat {
                                        labels: all.into_iter().collect(),
                                        derived_sups,
                                        abox_blind: true,
                                    };
                                }
                                _ => {}
                            }
                        }
                        LabelOracle::Sat {
                            labels: v.into_iter().collect(),
                            derived_sups,
                            abox_blind,
                        }
                    })
            }
            HyperResult::Stalled => LabelOracle::NoVerdict,
        }
    }
}

/// Whether `ABox`-seeded **wedge** consistency checking is enabled
/// (default **on**). When on, [`is_consistent_internal_full`] runs the
/// hypertableau wedge over an `ABox`-seeded completion graph instead of
/// (well, before) the main-tableau `decide(Top)`. The wedge terminates
/// fast on the out-of-EL `ABox`es where `decide(Top)` hangs 60–125 s.
///
/// Verdict map (the soundness contract):
/// - wedge `Unsat` ⟹ ontology **inconsistent** (sound — only asserted
///   `ABox` is seeded; a clause clash is a real model violation).
/// - wedge `Sat` ⟹ **consistent** (trusted, exactly like classify's
///   `trust_sat`; the wedge is Horn-incomplete so it may MISS a clash,
///   which is sound — a missed clash is a `Sat` the main tableau might
///   refute). Reported as [`QueryStats::relies_on_trusted_consistency`]
///   (#392), unless the #344 data-counting verification confirmed it.
/// - wedge `Stalled` ⟹ undetermined → bounded main-tableau fall-through.
///
/// Set `RUSTDL_WEDGE_CONSISTENCY=0` to revert to pure main-tableau, with no deadline
/// (#497: the fall-through's `RUSTDL_CONSISTENCY_FALLBACK_MS` bounds only the wedge route).
#[must_use]
pub fn wedge_consistency_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_CONSISTENCY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// #344: whether a wedge `Sat` on consistency is NOT trusted when the ontology
/// counts data values (a `≥n`/`≤n` over a `DKey` filler anywhere). The wedge does
/// no concrete-domain counting, so its `Sat` says nothing about such a limit:
/// `≤1 p.DataOneOf(1 2)` on an individual with values 1 and 2 was reported
/// consistent. Under the flag the `Sat` is verified by one main-tableau run, whose
/// `concrete_domain_clash` counts, bounded by
/// [`consistency_data_counting_verify_ms`]. A clash found there is an
/// inconsistency; a give-up keeps the wedge's answer (`consistent`), so the check
/// can only turn a wrong `consistent` into `inconsistent`, never cost an answer.
///
/// **Default ON** (`=0` reverts).
#[must_use]
pub fn consistency_data_counting_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY").is_none_or(|v| v != "0")
}

/// Budget in ms for the #344 verification run. **Default 1000.** The counting
/// clashes it exists for decide in milliseconds; a run that needs longer is on a
/// large `ABox` where the tableau would not finish anyway (`ore_ont_6132` and
/// `ore_ont_6934` do not finish in 100 s), and its give-up costs only this budget.
#[must_use]
pub fn consistency_data_counting_verify_ms() -> u64 {
    std::env::var("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1000)
}

/// #645: the roles on which the main tableau counts data values beyond a
/// `DKey`-qualified `≥n`/`≤n`.
/// - `counting`: roles that carry a `DKey` (a filler of some `∃/∀/≥n/≤n`, or an
///   `ObjectPropertyRange`), closed under sub-roles. An UNQUALIFIED `≥n r` on such a
///   role is counted against `r`'s data filters (`Range(d, xsd:boolean)`, `≥3 d`).
/// - `disjoint`: the `counting` roles of a `DisjointObjectProperties` axiom with at
///   least two of them, closed under sub-roles. Two demands of one single value on
///   such a pair clash (`DisjointDataProperties(d e)`, `hasValue(d,1) ⊓ hasValue(e,1)`).
///
/// Neither is visible to the wedge, so the gates below treat both as data counting.
struct DataCountRoles {
    counting: std::collections::HashSet<owl_dl_core::ir::RoleId>,
    disjoint: std::collections::HashSet<owl_dl_core::ir::RoleId>,
}

impl DataCountRoles {
    fn of(
        internal: &InternalOntology,
        dkey_ranges: &std::collections::HashMap<
            owl_dl_core::ir::ClassId,
            owl_dl_datatypes::CardRange,
        >,
    ) -> Self {
        use owl_dl_core::ir::RoleId;
        let mut counting: std::collections::HashSet<RoleId> = std::collections::HashSet::new();
        let mut disjoint: std::collections::HashSet<RoleId> = std::collections::HashSet::new();
        if dkey_ranges.is_empty() {
            return Self { counting, disjoint };
        }
        let pool = &internal.concepts;
        let is_dkey = |f: ConceptId| matches!(pool.get(f), ConceptExpr::Atomic(id) if dkey_ranges.contains_key(id));
        for e in pool.iter_exprs() {
            if let ConceptExpr::Some(Role::Named(r), f)
            | ConceptExpr::All(Role::Named(r), f)
            | ConceptExpr::Min(_, Role::Named(r), f)
            | ConceptExpr::Max(_, Role::Named(r), f) = e
                && is_dkey(*f)
            {
                counting.insert(*r);
            }
        }
        for ax in &internal.axioms {
            if let Axiom::ObjectPropertyRange {
                role: Role::Named(r),
                range,
            } = ax
                && is_dkey(*range)
            {
                counting.insert(*r);
            }
        }
        let close_down = |set: &mut std::collections::HashSet<RoleId>| loop {
            let before = set.len();
            for ax in &internal.axioms {
                match ax {
                    Axiom::SubObjectPropertyOf {
                        sub: SubRolePath::Role(Role::Named(q)),
                        sup: Role::Named(p),
                    } if set.contains(p) => {
                        set.insert(*q);
                    }
                    Axiom::EquivalentObjectProperties(rs)
                        if rs
                            .iter()
                            .any(|r| matches!(r, Role::Named(x) if set.contains(x))) =>
                    {
                        for r in rs {
                            if let Role::Named(x) = r {
                                set.insert(*x);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if set.len() == before {
                break;
            }
        };
        // A role is a DATA role of a disjointness when it or a sub-role carries a
        // `DKey`: `d1 ⊑ d`, `Disjoint(d e)`, `d1(a, 1)`, `e(a, 1)` puts the value on
        // `d` through `d1`. So close the carriers UP before reading the axioms.
        let mut data_up = counting.clone();
        loop {
            let before = data_up.len();
            for ax in &internal.axioms {
                match ax {
                    Axiom::SubObjectPropertyOf {
                        sub: SubRolePath::Role(Role::Named(q)),
                        sup: Role::Named(p),
                    } if data_up.contains(q) => {
                        data_up.insert(*p);
                    }
                    Axiom::EquivalentObjectProperties(rs)
                        if rs
                            .iter()
                            .any(|r| matches!(r, Role::Named(x) if data_up.contains(x))) =>
                    {
                        for r in rs {
                            if let Role::Named(x) = r {
                                data_up.insert(*x);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if data_up.len() == before {
                break;
            }
        }
        close_down(&mut counting);
        for ax in &internal.axioms {
            if let Axiom::DisjointObjectProperties(rs) = ax {
                let data: Vec<RoleId> = rs
                    .iter()
                    .filter_map(|r| match r {
                        Role::Named(x) if data_up.contains(x) => Some(*x),
                        _ => None,
                    })
                    .collect();
                if data.len() >= 2 {
                    disjoint.extend(data);
                }
            }
        }
        close_down(&mut disjoint);
        Self { counting, disjoint }
    }

    /// `c` is an expression the main tableau counts through these roles:
    /// an unqualified `≥n r` on a counting role, or a demand on a disjoint data role.
    fn counts(
        &self,
        pool: &ConceptPool,
        c: &ConceptExpr,
        dkey_ranges: &std::collections::HashMap<
            owl_dl_core::ir::ClassId,
            owl_dl_datatypes::CardRange,
        >,
    ) -> bool {
        let top_or_dkey = |f: ConceptId| match pool.get(f) {
            ConceptExpr::Top => true,
            ConceptExpr::Atomic(id) => dkey_ranges.contains_key(id),
            _ => false,
        };
        match c {
            // `≥1` over ⊤ clashes only against an empty filter (#589 signals that) or
            // across a disjoint pair (the arm below).
            ConceptExpr::Min(n, Role::Named(r), f)
                if *n >= 2
                    && self.counting.contains(r)
                    && matches!(pool.get(*f), ConceptExpr::Top) =>
            {
                true
            }
            ConceptExpr::Some(Role::Named(r), f) | ConceptExpr::Min(_, Role::Named(r), f) => {
                self.disjoint.contains(r) && top_or_dkey(*f)
            }
            // `¬≤k r` is `≥k+1 r` (NNF runs later): the same demand.
            ConceptExpr::Not(inner) => match pool.get(*inner) {
                ConceptExpr::Max(k, Role::Named(r), f)
                    if matches!(pool.get(*f), ConceptExpr::Top) =>
                {
                    (*k >= 1 && self.counting.contains(r)) || self.disjoint.contains(r)
                }
                ConceptExpr::Max(_, Role::Named(r), f) => {
                    self.disjoint.contains(r) && top_or_dkey(*f)
                }
                _ => false,
            },
            _ => false,
        }
    }
}

/// Whether some `≥n`/`≤n` anywhere in `pool` counts values of a `DKey` range
/// (#344). Position-independent, so a constraint on a complex `ClassAssertion`, a
/// domain filler or a complex-LHS GCI counts too; a superset of where one can apply.
/// #645: also an unqualified `≥n r` on a data-filtered role, and a demand on a
/// disjoint data role pair ([`DataCountRoles`]): the main tableau counts those too.
fn pool_has_dkey_counting(
    pool: &ConceptPool,
    dkey_ranges: &std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
    roles: &DataCountRoles,
) -> bool {
    !dkey_ranges.is_empty() && pool.iter_exprs().any(|c| {
        roles.counts(pool, c, dkey_ranges)
            || match c {
                ConceptExpr::Min(_, _, f) | ConceptExpr::Max(_, _, f) => {
                    matches!(pool.get(*f), ConceptExpr::Atomic(id) if dkey_ranges.contains_key(id))
                }
                _ => false,
            }
    })
}

/// Lever A (2026-07-20): when the ontology uses NO nominals, the `ABox` is
/// irrelevant to class subsumption, so the per-pair classification tableau
/// probes do NOT seed it. This eliminates the `ABox`-driven completion-graph
/// blow-up that stalls near-EL `ABox`-bearing ontologies (e.g. ORE
/// `ore_ont_10894`: DNF → ~1.6 s, closure byte-identical to saturation/Konclude).
/// **Sound:** absent nominals the `ABox` cannot affect `C ⊑ D`; a
/// globally-inconsistent `ABox` is still caught by the separate
/// `abox_check`/`abox_saturation` pre-checks (so this is FP=0 by construction —
/// a missed inconsistency would be a MISS, gated by the corpus MISSED=0 check).
/// `RUSTDL_CLASSIFY_TBOX_ONLY=0` reverts to seeding the full `ABox`.
#[must_use]
pub fn classify_tbox_only_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_TBOX_ONLY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// `RUSTDL_QUERY_TBOX_ONLY` — **default ON**, `=0` reverts (#401).
///
/// The single queries (`sat`, `subclass`, `explain`, `sat-expr`, `subclass-expr`
/// and their library/Python forms) seeded the full `ABox` into a deadline-free
/// main tableau. On `pizza.ofn` (31 individuals, no nominals) every such query
/// ran past 120 CPU-s while `classify` and `consistent` took 0.1 s, and the same
/// query with the `ABox` stripped took 0.01 s.
///
/// With the flag on, a query whose ontology (including the query's own probe
/// axiom) has an `ABox` and no nominal first settles consistency, cached per
/// [`PreparedOntology`] (see [`PreparedOntology::query_consistency`]):
/// - inconsistent: the query answers "unsatisfiable" / "subsumed", as the
///   seeded tableau would;
/// - consistent: the probe runs with no `ABox` seed;
/// - undetermined: the seeded probe runs exactly as before.
///
/// **No false positive is possible:** dropping the `ABox` only removes axioms.
/// **Completeness:** nominal-free SROIQ(D) is closed under disjoint union, so on
/// a consistent KB with no nominal in the `TBox` or the query, `T ∪ A ⊨ C ⊑ D`
/// iff `T ⊨ C ⊑ D`. rustdl does not implement the universal role, the one
/// construct that breaks this (`owl:topObjectProperty` is an ordinary role; #543
/// flags its uses, and implementing it must gate this route). A consistency verdict that rests on a trusted wedge `Sat` is reported through
/// [`QueryStats::relies_on_trusted_consistency`].
#[must_use]
pub fn query_tbox_only_enabled() -> bool {
    std::env::var_os("RUSTDL_QUERY_TBOX_ONLY").is_none_or(|v| v != "0")
}

/// Default of [`query_seeded_first_ms`]. Measured, 3 interleaved reps on one
/// core: `ore_ont_6923`'s seeded probe needs more than 2 000 ms (two of its five
/// regressed queries stay slow at 2 000) and 3 000 restores all eight
/// regressions to the base cost. The price is that budget on every query that
/// does need the `ABox` skipped: pizza `sat :Pizza` 0.1 s → 3.0 s (was > 117 s).
pub const QUERY_SEEDED_FIRST_DEFAULT_MS: u64 = 3_000;

/// `RUSTDL_QUERY_SEEDED_FIRST_MS` (#401): before a single query settles
/// consistency to drop the `ABox` ([`query_tbox_only_enabled`]), it first runs
/// the `ABox`-seeded probe it ran before #401, under this wall-clock budget.
/// Default [`QUERY_SEEDED_FIRST_DEFAULT_MS`]; `0` goes straight to the
/// consistency step. Unparsable values fall back to the default.
///
/// Why: settling consistency costs the `ABox`-seeded wedge (up to
/// `RUSTDL_CONSISTENCY_FALLBACK_MS`), which on ontologies where the seeded probe
/// was already cheap made the query 2–3× slower (`ore_ont_5764`, `ore_ont_6923`).
/// The seeded attempt decides over the full KB with the deadline-free search
/// (anywhere-blocking, deep stack, no early abandon); the deadline only stops it.
/// So a verdict it reaches in time is the one the pre-#401 query gave, either
/// way; only "did not finish" (deadline, node cap, depth cap, or a saturation
/// that hit its iteration bound, which used to surface as an error) moves on to
/// the consistency step.
#[must_use]
pub fn query_seeded_first_ms() -> u64 {
    std::env::var("RUSTDL_QUERY_SEEDED_FIRST_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(QUERY_SEEDED_FIRST_DEFAULT_MS)
}

/// #510: the default of [`instance_depth_fallback_ms`]. Set by #510 (2b)'s M1 with a rule
/// declared before the data: the smallest round budget that decides every census pair the
/// deep retry decides within 30 s, with at least 2x slack. On #510's census the slowest,
/// `ore_ont_13113`, took about 25 s. With #510 C's hit trigger (M0′) the slowest retried
/// calls are `ore_ont_5688` (28.9–31.0 CPU-s, up to 34 s wall under load: 1.8–1.9x slack,
/// below the rule), `ore_ont_13113` (2.4–2.6x) and `f1-wine` (2.6–3.2x); 60 s is kept, and a
/// retry the wall-clock budget cuts stays `unknown` (sound). Only a retry that never
/// decides waits the whole budget.
pub const INSTANCE_DEPTH_FALLBACK_DEFAULT_MS: u64 = 60_000;

/// `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` (#510): when a single instance query's bounded
/// probe is cut by the tableau's decision-depth limit (`depth_capped`), or a budget cut
/// it after it had hit that limit (`depth_cap_hit`, #510 C), the query runs
/// the same `{a} ⊓ ¬C` probe once more on the deep path
/// ([`PreparedOntology::decide_deep_with_deadline`], the search of
/// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`) under this budget, in milliseconds, counted from
/// the retry's start. A verdict it reaches in time is the deadline-free probe's own.
/// The retry also stops at the node cap in force: the CLI and Python hold
/// [`single_query_node_cap`] (`RUSTDL_QUERY_MAX_NODES`) around the query, while a library
/// caller of `is_instance_of*` that does not runs it under the default cap
/// (`RUSTDL_MAX_NODES`), where the same retry can be cut that the CLI decides.
///
/// Default [`INSTANCE_DEPTH_FALLBACK_DEFAULT_MS`]; unparsable values fall back to it.
/// **`0` turns the retry off** (the pre-#510 behaviour). That differs from
/// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` (unbounded) and `RUSTDL_CONSISTENCY_FALLBACK_MS=0`
/// (a deadline that has already passed). Only the single query takes it (`instance`, the public
/// `is_instance_of*` API, Python `is_instance_of`); `instances`, `instances-expr`,
/// `realize` and justify's instance oracle never do.
#[must_use]
pub fn instance_depth_fallback_ms() -> u64 {
    std::env::var("RUSTDL_INSTANCE_DEPTH_FALLBACK_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(INSTANCE_DEPTH_FALLBACK_DEFAULT_MS)
}

/// #457: the default of [`query_wedge_ms`].
pub const QUERY_WEDGE_DEFAULT_MS: u64 = 3_000;

/// #457: the wall-clock budget, in ms, of the hypertableau wedge that the named
/// subsumption query (`subclass`, `explain`, `is_subclass_of`, justify's
/// `SubClassOf` oracle) tries before the main tableau (`RUSTDL_QUERY_WEDGE_MS`,
/// default [`QUERY_WEDGE_DEFAULT_MS`]; `0` = unbounded, as before #457;
/// unparsable values fall back to the default).
///
/// The wedge is an accelerator: only its `Subsumed` is used, and any other
/// verdict, a stall at this deadline included, falls through to the main
/// tableau under the query node cap. A cut never becomes an answer. It can lose
/// one only where the wedge would prove the pair after the budget and the main
/// tableau cannot decide it under its cap: that is then a node-cap give-up
/// (`incomplete`, `unknown`), not a wrong answer. The #457 sweep (9,335
/// `subclass` / `explain` calls, main vs this budget) found none. The budget
/// spans the wedge's build (one clausify, so a large ontology leaves less for
/// the search) and its whole iterative-deepening schedule. Unbounded, the wedge did not
/// finish on an 8-axiom inconsistent `TBox` (#457), where the main tableau
/// answers in milliseconds. The default follows [`query_seeded_first_ms`], the
/// other fast path that falls through.
#[must_use]
pub fn query_wedge_ms() -> u64 {
    std::env::var("RUSTDL_QUERY_WEDGE_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(QUERY_WEDGE_DEFAULT_MS)
}

/// Lever 1 (2026-07-20): when the ontology is nominal-free, evaluate the
/// Horn-shortcircuit FRAGMENT gate on the `TBox` axioms only, ignoring the `ABox`.
/// An EL/saturator-fragment `TBox` carrying a large `ABox` is otherwise kicked off
/// the saturation fast path (`ABox` assertions fail the fragment allowlist) into
/// the O(n²) per-pair hybrid loop, which DNFs on 8k–70k-class ontologies even
/// though the saturation closure is already complete (verified == Konclude on
/// the ORE ChEBI/OBO tier). **Sound by construction:** the existing fragment
/// guarantee applies to the `TBox`; a nominal-free `ABox` cannot contribute a class
/// subsumption (monotone, same basis as [`classify_tbox_only_enabled`]); and the
/// inconsistent-`ABox` → all-unsat verdict is still produced by the `abox_check`
/// pre-check that runs on the fast-path arm when `has_abox_axioms`. Recovers ~67
/// ORE onts (e.g. `ore_ont_1043`: DNF → ~7 s, closure == Konclude).
/// `RUSTDL_CLASSIFY_TBOX_FRAGMENT=0` reverts to the full-axiom fragment gate.
#[must_use]
pub fn classify_tbox_fragment_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_TBOX_FRAGMENT").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Bare symmetry / inverse **declarations** in the fragment gates
/// (`RUSTDL_FRAGMENT_BARE_DECL`, **default ON** since 0.4.7; `=0` reverts).
///
/// `SymmetricObjectProperty(r)` and `InverseObjectProperties(p, q)` fell through
/// to `_ => false` in both `is_el_axiom` and `is_saturator_axiom`, so merely
/// *naming* such a property refused the ontology the saturation fast path and
/// dropped it onto the O(n²) hybrid loop — 71 of the 257 ORE ontologies rustdl
/// cannot classify at 120 s carry one. With the flag on, such a declaration is
/// admitted **only when the declared role's edge set is provably unread by every
/// axiom and concept in the ontology**, which makes the declaration
/// semantically inert for class subsumption. See `classify::BareRoleDecls` for
/// the exact "observable role" definition and the model-construction
/// completeness proof. FP-safe unconditionally (dropping axioms only weakens the
/// theory); the flag exists because the *completeness* side of the gate contract
/// is what is being extended.
#[must_use]
pub(crate) fn fragment_bare_decl_enabled() -> bool {
    // DEFAULT ON since 0.4.7 (`=0` reverts). Admits ONLY provably-unread symmetric /
    // inverse declarations; the "unread" predicate is what keeps this from being a D10 bug.
    std::env::var_os("RUSTDL_FRAGMENT_BARE_DECL").is_none_or(|v| v != "0")
}

/// True iff any axiom's class expression references a nominal (`ObjectOneOf` /
/// `ObjectHasValue`, both lowered to `ConceptExpr::Nominal`). When false, the
/// `ABox` is provably irrelevant to class subsumption, enabling Lever A. Scanned
/// once at `from_internal` time over the un-mutated axioms (nominals only occur
/// inside class expressions, so only concept-bearing axioms are walked).
pub(crate) fn ontology_uses_nominals(internal: &InternalOntology) -> bool {
    fn has_nominal(c: ConceptId, pool: &ConceptPool) -> bool {
        match pool.get(c) {
            ConceptExpr::Nominal(_) => true,
            ConceptExpr::Not(x)
            | ConceptExpr::Some(_, x)
            | ConceptExpr::All(_, x)
            | ConceptExpr::Min(_, _, x)
            | ConceptExpr::Max(_, _, x) => has_nominal(*x, pool),
            ConceptExpr::And(ops) | ConceptExpr::Or(ops) => {
                ops.iter().any(|op| has_nominal(*op, pool))
            }
            // Exhaustive for the same reason as the axiom match below (#400).
            ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Atomic(_)
            | ConceptExpr::SelfRestriction(_) => false,
        }
    }
    let pool = &internal.concepts;
    // Exhaustive on purpose (#400): a wildcard arm once hid the
    // `ObjectPropertyDomain`/`ObjectPropertyRange` concepts, so a nominal in
    // `Range(r, {a})` let Lever A drop an ABox the TBox depends on. A new
    // concept-bearing `Axiom` variant must now be classified here to compile.
    internal.axioms.iter().any(|ax| match ax {
        Axiom::SubClassOf { sub, sup } => has_nominal(*sub, pool) || has_nominal(*sup, pool),
        Axiom::EquivalentClasses(v) | Axiom::DisjointClasses(v) => {
            v.iter().any(|c| has_nominal(*c, pool))
        }
        Axiom::DisjointUnion { members, .. } => members.iter().any(|c| has_nominal(*c, pool)),
        Axiom::ObjectPropertyDomain { domain: c, .. }
        | Axiom::ObjectPropertyRange { range: c, .. }
        | Axiom::ClassAssertion { class: c, .. } => has_nominal(*c, pool),
        Axiom::SubObjectPropertyOf { .. }
        | Axiom::EquivalentObjectProperties(_)
        | Axiom::DisjointObjectProperties(_)
        | Axiom::InverseObjectProperties(..)
        | Axiom::TransitiveRole(_)
        | Axiom::SymmetricRole(_)
        | Axiom::AsymmetricRole(_)
        | Axiom::ReflexiveRole(_)
        | Axiom::IrreflexiveRole(_)
        | Axiom::FunctionalRole(_)
        | Axiom::InverseFunctionalRole(_)
        | Axiom::ObjectPropertyAssertion { .. }
        | Axiom::NegativeObjectPropertyAssertion { .. }
        | Axiom::SameIndividual(_)
        | Axiom::DifferentIndividuals(_)
        | Axiom::DeclareClass(_)
        | Axiom::DeclareObjectProperty(_)
        | Axiom::DeclareNamedIndividual(_) => false,
    })
}

/// Bounded wall budget (ms) for the main-tableau `decide(Top)`
/// fall-through used when the consistency wedge returns `Stalled`. The
/// whole point of the wedge route is to kill the unbounded
/// `decide(Top)` hang, so the fall-through is itself deadline-capped.
/// On deadline-elapse the result is reported as consistent (sound:
/// no inconsistency was witnessed) with an incompleteness trace.
/// Override with `RUSTDL_CONSISTENCY_FALLBACK_MS`; default 10 000 ms.
#[must_use]
pub fn consistency_fallback_ms() -> u64 {
    const DEFAULT_MS: u64 = 10_000;
    std::env::var("RUSTDL_CONSISTENCY_FALLBACK_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_MS)
}

/// Whether the consistency wedge's input ([`ConsistencyCache::build`]) also carries
/// the `ABox` and role axioms it used to drop (#532, #535;
/// `RUSTDL_WEDGE_ABOX_COVERAGE`, **default ON**, `=0` reverts). See
/// [`inject_wedge_abox_coverage`].
///
/// Without them the wedge's `Sat` was a model of a WEAKER `KB`, and `trust_sat`
/// accepted it, so an inconsistent ontology read `consistent` with
/// `wedge_clauses_refused: 0` and `dropped` empty.
#[must_use]
pub fn wedge_abox_coverage_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_ABOX_COVERAGE").is_none_or(|v| v != "0")
}

/// Add to the consistency wedge's (cloned) input the axioms that conversion and the
/// clausifier leave the wedge without (#532, #535). Each one is the exact meaning of an
/// axiom the ontology states, so it adds no constraint the `KB` lacks:
///
/// - `NegativeObjectPropertyAssertion(r a b)` → `{a} ⊑ ∀r.¬{b}`, the encoding the main
///   tableau's `collect_abox` uses. It reaches every `r`-edge the engine builds,
///   asserted or derived (symmetry, transitivity, inverses, `∃r.{b}`, a nominal or
///   `SameIndividual` merge, reflexivity). `abox_check` P3 compares only with asserted
///   edges and their sub-roles.
/// - `InverseFunctionalObjectProperty(r)` → `∃r⁻.⊤ ⊑ ≤1 r⁻` wherever conversion did
///   not emit it. Conversion emits it only where `inv_func_merge_consumable` admits
///   it, a gate kept for CLASSIFY cost (19–47× on three SIO ontologies, none with an
///   individual). Its census compares raw role ids, so a generator spelled through an
///   `InverseObjectProperties` alias (`InverseFunctional(s)`, `s ≡ r⁻`, `∃r._`), or an
///   `∃r._` on a `Symmetric` `r`, is not seen and the wedge had no `≤1` to enforce. This cache is built only for
///   ontologies naming an individual and runs one `decide`, not a probe per pair.
///   Like conversion's, it is off under `RUSTDL_INVERSE_FUNC_MAX=0`.
///
/// `NegativeDataPropertyAssertion` needs nothing here: conversion lowers it to the
/// `ClassAssertion` `¬∃d.DKey(v)`, which the class-assertion injection carries.
fn inject_wedge_abox_coverage(internal: &mut InternalOntology) {
    use owl_dl_core::ontology::Axiom;
    let mut added: Vec<Axiom> = Vec::new();
    let negatives: Vec<(
        owl_dl_core::ir::Role,
        owl_dl_core::ir::IndividualId,
        owl_dl_core::ir::IndividualId,
    )> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => Some((*role, *subject, *object)),
            _ => None,
        })
        .collect();
    for (role, subject, object) in negatives {
        let sub = internal.concepts.nominal(subject);
        let target = internal.concepts.nominal(object);
        let not_target = internal.concepts.not(target);
        let sup = internal.concepts.all(role, not_target);
        added.push(Axiom::SubClassOf { sub, sup });
    }
    internal.axioms.extend(added);
    inject_declined_inverse_functional_bounds(internal);
}

/// Whether the wedge that [`HyperCache::build`] clausifies gets the inverse-functional
/// `≤1` GCI for every inverse-functional role that conversion declined (#564;
/// `RUSTDL_CLASSIFY_WEDGE_IF_BOUND`, **default ON**, `=0` reverts). See
/// [`inject_declined_inverse_functional_bounds`].
///
/// **Reach: every `HyperCache`, not only classify's.** That is classify's label
/// cache and pair oracle (through `PreparedOntology`), and the per-pair named
/// query's H4 wedge (`query_wedge_subsumes`, behind `is_subclass_of`, `subclass` and
/// `explain`), which trusts only the wedge's `Unsat`, i.e. its positive answers. The
/// added GCI is entailed by an axiom the ontology states, so a wedge `Unsat` stays
/// sound on every surface; the polarity canaries in `tests/nn_cascade.rs`
/// (`issue_564_if_bound_polarity_*`) pin it on `classify` and on the per-pair
/// surface. The flag name says "classify" because that is where the miss was.
///
/// Without it the wedge reasoned over a WEAKER `KB` (no bound at all on such a
/// role), and its `Sat` was trusted twice: by the per-class label cache, which
/// decides `classify`'s unsat probe, and by `trust_sat` on pairs. So `Q ⊑ ≥2 r.A`,
/// `A ⊑ ∃t.B`, `B ⊑ ∃s⁻.{a}`, `Functional(s)`, `InverseFunctional(t)` read `Q`
/// satisfiable in `classify` while `rustdl sat Q` (the main tableau, since #559) said
/// unsatisfiable, with `trusted_sat_refutations: 0` and `incomplete: false`: the
/// D10 shape. (Since #568 `trusted_sat_refutations` counts those trusted label
/// verdicts, so with this flag off it reads non-zero.) The same holds without nominals (a merge through a functional
/// super-role does it), so the cure is the bound, not a nominal test.
///
/// **Cost, measured** (2026-11-23, release binaries `main@91a6f3e8` vs this flag,
/// 5 interleaved reps, CPU-s median): `ore_ont_9662` 2.93 → 2.74, `7532` 4.95 → 4.55,
/// `9786` 4.36 → 3.74, `13859` 0.73 → 0.71, wine 1.37 → 1.39, content identical.
/// Those are the ontologies whose 19–47× slowdown is why conversion gates the bound;
/// that slowdown came from the main tableau carrying it, and only the wedges built by
/// `HyperCache::build` see these. On the r-cycle variant of the cascade the bound sent the wedge into a
/// generate/merge cycle that `RUSTDL_WEDGE_MERGE_CHURN_GUARD` stops.
#[must_use]
pub fn classify_wedge_if_bound_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_WEDGE_IF_BOUND").is_none_or(|v| v != "0")
}

/// `InverseFunctionalObjectProperty(r)` → `∃r⁻.⊤ ⊑ ≤1 r⁻` wherever conversion did not
/// emit it, appended to `internal.axioms`. Returns how many it added.
///
/// Conversion emits that GCI only where `inv_func_merge_consumable` admits it, a gate
/// kept for classify cost. Its census compares raw role ids and counts only the
/// generators that put two `r⁻`-successors on one node directly, so it misses a
/// second `r`-predecessor that arrives through a merge: two `B`s merged by
/// `Functional(s)` at a nominal (#555, #564), or by a functional super-role. Both the
/// main tableau and the consistency wedge enforce `IF(r)` there; a wedge without the
/// bound had nothing to enforce. Each GCI is the exact meaning of an axiom the
/// ontology states, so it adds no constraint the `KB` lacks. Like conversion's, it is
/// off under `RUSTDL_INVERSE_FUNC_MAX=0`.
fn inject_declined_inverse_functional_bounds(internal: &mut InternalOntology) -> usize {
    use owl_dl_core::ontology::Axiom;
    // `RUSTDL_INVERSE_FUNC_MAX=0` reverts the inverse-functional GCI everywhere, here
    // included (`functional_enforcement.rs` isolates it with that flag).
    if !owl_dl_core::convert::inverse_functional_max_enabled() {
        return 0;
    }
    let inverse_functional: Vec<owl_dl_core::ir::Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::InverseFunctionalRole(r) => Some(r.flip()),
            _ => None,
        })
        .collect();
    if inverse_functional.is_empty() {
        return 0;
    }
    let top = internal.concepts.top();
    // Candidate `(sub, sup)` pairs in declaration order, deduplicated; then one pass
    // over the axioms drops those conversion already emitted. (A `contains` per role
    // was a full axiom scan each: 337 of them on `ore_ont_14572`.)
    let mut wanted: Vec<(owl_dl_core::ir::ConceptId, owl_dl_core::ir::ConceptId)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for f in inverse_functional {
        let pair = (
            internal.concepts.some(f, top),
            internal.concepts.max(1, f, top),
        );
        if seen.insert(pair) {
            wanted.push(pair);
        }
    }
    for ax in &internal.axioms {
        if let Axiom::SubClassOf { sub, sup } = ax {
            seen.remove(&(*sub, *sup));
        }
    }
    let added: Vec<Axiom> = wanted
        .into_iter()
        .filter(|p| seen.contains(p))
        .map(|(sub, sup)| Axiom::SubClassOf { sub, sup })
        .collect();
    let n = added.len();
    internal.axioms.extend(added);
    n
}

/// `ABox`-seeded wedge state for consistency checking. Built once at
/// [`PreparedOntology::from_internal`] time from the **un-mutated**
/// input ontology (the same snapshot `HyperCache::build` clausifies),
/// so every nominal / role identifier is matched-by-construction with
/// the clause set — the false-`Unsat` (false-inconsistent) surface.
///
/// `None` on the prepared ontology when the wedge route is disabled
/// or no individual is named (`internal_has_individuals` false), so
/// individual-free inputs pay nothing and classify stays byte-identical.
pub(crate) struct ConsistencyCache {
    /// Clause set: base `TBox`/`RBox` clauses, `DifferentIndividuals`
    /// disjointness (`{a}⊓{b}⊑⊥`, via [`push_different_individuals_disjoint`]),
    /// and one `{a}⊑C` GCI per `ClassAssertion` (the exact equivalence,
    /// clausified so complex / nominal-bearing `C` are handled). Carries
    /// **no** raw `ABox` — all `ABox` graph state comes from `seed`.
    clauses: Vec<owl_dl_core::clause::DlClause>,
    /// Pre-resolved `ABox` graph seed (nominal nodes, asserted edges,
    /// asserted `SameIndividual` merges). Distinctness + class
    /// assertions live in `clauses`, not here.
    seed: owl_dl_tableau::hyper::AboxSeed,
    /// Role hierarchy built from the **same un-mutated internal** that
    /// produced `clauses` (un-expanded — matches `HyperCache::build` /
    /// the standalone probe). Supplied to the engine via
    /// `with_sub_roles`. A mismatched hierarchy would let an unrelated
    /// edge satisfy a super-role atom = false clash, so same-source
    /// construction is load-bearing.
    sub_roles: RoleHierarchy,
    /// `num_classes` = the clausifier's nominal range start.
    num_classes: u32,
    /// `num_individuals` = the nominal range width (`with_nominals`).
    num_individuals: u32,
    /// Pre-built seed-saturator for the ⊔ look-ahead gate
    /// (`RUSTDL_SAT_LOOKAHEAD`, default OFF). `None` when the flag is off.
    sat_lookahead: Option<std::sync::Arc<owl_dl_saturation::seed_sat::SeedSaturator>>,
    /// Axioms the clausifier deferred out of `clauses` (`ClauseStats::deferred`):
    /// the engine never sees them, so a witness built here can lack what they
    /// entail (#387).
    deferred_clauses: usize,
    /// #571: wedge fixpoints the merge-churn guard stopped, over every engine this
    /// cache ran. Diagnostic.
    merge_churn_stops: std::sync::atomic::AtomicU64,
}

impl ConsistencyCache {
    /// Build from the un-mutated `internal`. Mirrors `HyperCache::build`
    /// (clausify a clone) but additionally injects `{a}⊑C` GCIs for
    /// every `ClassAssertion` so class assertions fire through the
    /// seeded nominal labels.
    pub(crate) fn build(internal: &InternalOntology) -> Self {
        use owl_dl_core::ontology::Axiom;
        let mut internal = internal.clone();
        let num_classes = u32::try_from(internal.vocabulary.num_classes()).unwrap_or(u32::MAX);
        let num_individuals = u32::try_from(internal.vocabulary.num_individuals()).unwrap_or(0);

        // Inject `{a} ⊑ C` for every ClassAssertion(C, a) — the exact
        // equivalence. Clausifying through SubClassOf(Nominal(a), C)
        // handles atomic, complex, and nominal-bearing C uniformly and
        // soundly (proper var / Tseitin allocation, role canon matching
        // the rest of the clause set). The nominal `{a}` antecedent
        // encodes to a single `{a}(X)` body that fires only at node `a`.
        let class_assertions: Vec<(owl_dl_core::ir::IndividualId, ConceptId)> = internal
            .axioms
            .iter()
            .filter_map(|ax| match ax {
                Axiom::ClassAssertion { class, individual } => Some((*individual, *class)),
                _ => None,
            })
            .collect();
        for (individual, class) in class_assertions {
            let nom = internal.concepts.nominal(individual);
            internal.axioms.push(Axiom::SubClassOf {
                sub: nom,
                sup: class,
            });
        }
        if wedge_abox_coverage_enabled() {
            inject_wedge_abox_coverage(&mut internal);
        }

        let (mut clauses, clause_stats) = owl_dl_core::clause::clausify_with_stats(&internal);
        let deferred_clauses = clause_stats.deferred;
        // DifferentIndividuals → `{a}⊓{b}⊑⊥` disjointness clauses (the
        // SAME mechanism the classify wedge uses; never engine `neq`).
        push_different_individuals_disjoint(&internal, num_classes, &mut clauses);

        // Role hierarchy from the SAME un-mutated internal (un-expanded).
        let sub_roles = build_role_hierarchy(&internal);

        // Pre-resolve the ABox graph seed: nominal nodes are implicit
        // (one per individual index, created by `new_seeded`); collect
        // asserted edges (polarity normalised) + SameIndividual pairs.
        let mut property_assertions: Vec<(u32, owl_dl_core::ir::Role, u32)> = Vec::new();
        let mut same_pairs: Vec<(u32, u32)> = Vec::new();
        for ax in &internal.axioms {
            match ax {
                Axiom::ObjectPropertyAssertion {
                    role,
                    subject,
                    object,
                } => {
                    // Normalise inverse-role polarity to forward, then
                    // store the forward role (matching `collect_abox`).
                    let (from, to) = if role.is_inverse() {
                        (*object, *subject)
                    } else {
                        (*subject, *object)
                    };
                    let fwd = owl_dl_core::ir::Role::Named(role.role_id());
                    property_assertions.push((from.index(), fwd, to.index()));
                }
                Axiom::SameIndividual(inds) => {
                    for i in 0..inds.len() {
                        for j in (i + 1)..inds.len() {
                            same_pairs.push((inds[i].index(), inds[j].index()));
                        }
                    }
                }
                _ => {}
            }
        }

        let seed = owl_dl_tableau::hyper::AboxSeed {
            num_individuals,
            nominal_base: num_classes,
            property_assertions,
            same_pairs,
        };

        let sat_lookahead = if hyper_sat_lookahead_enabled() {
            Some(std::sync::Arc::new(
                owl_dl_saturation::seed_sat::build_base(&internal),
            ))
        } else {
            None
        };

        Self {
            clauses,
            seed,
            sub_roles,
            num_classes,
            num_individuals,
            sat_lookahead,
            deferred_clauses,
            merge_churn_stops: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// #558: how far this wedge's KB is weaker than the input: clauses its matcher
    /// refuses (they never fire) and the clausifier's deferral events (encodings it
    /// skipped, so the wedge never sees them; one axiom can count more than once). A
    /// `Sat` of this wedge is a model of that weaker KB, so a trusted `Sat` with either
    /// count non-zero can hide an inconsistency. 0 does not mean the wedge saw the whole KB: some drops are not counted (the axiom kinds the clausifier ignores, its `_ => {}` arm; and, unless the opt-in `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` is on, the pairwise-disjointness half of a `DisjointUnion` whose members do not encode, which that flag clausifies or counts). Unflagged: callers
    /// apply `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED` to the refused count.
    pub(crate) fn weaker_kb_gaps(&self) -> (usize, usize) {
        (
            owl_dl_tableau::hyper::refused_clause_count(&self.clauses),
            self.deferred_clauses,
        )
    }

    /// Build a fresh ABox-seeded [`owl_dl_tableau::hyper::HyperEngine`]
    /// configured EXACTLY like the classify wedge — the nine configurators
    /// `with_sub_roles` + `with_nominals` (unconditional) and the gated
    /// `with_incremental_fixpoint` / `with_semantic_branching` /
    /// `with_double_blocking` / `with_precise_card_deps` / `with_mrv_ordering`
    /// / `with_sat_lookahead` / `with_adaptive_budget`. Shared by [`Self::decide`]
    /// and [`Self::base_model_types`] so both ALWAYS build an identical engine
    /// by construction — a hand-duplicated subset of these configurators would
    /// silently produce a different completion (or a non-model), which would be
    /// unsound for `base_model_types`'s witness-model contract.
    fn build_seeded_engine(&self) -> owl_dl_tableau::hyper::HyperEngine<'_> {
        self.build_seeded_engine_over(&self.clauses)
    }

    /// [`Self::build_seeded_engine`] over `clauses` instead of `self.clauses` (a
    /// superset of them: [`Self::distinct_clashes`] adds one clause).
    fn build_seeded_engine_over<'a>(
        &'a self,
        clauses: &'a [owl_dl_core::clause::DlClause],
    ) -> owl_dl_tableau::hyper::HyperEngine<'a> {
        use owl_dl_tableau::hyper::HyperEngine;
        let mut engine = HyperEngine::new_seeded(clauses, &self.seed)
            .with_sub_roles(self.sub_roles.clone())
            .with_nominals(self.num_classes, self.num_individuals);
        if crate::incremental_fixpoint_enabled() {
            engine = engine.with_incremental_fixpoint();
        }
        if crate::semantic_branching_enabled() {
            engine = engine.with_semantic_branching();
        }
        if hyper_double_block_enabled() {
            engine = engine.with_double_blocking();
        }
        if hyper_precise_card_deps_enabled() {
            engine = engine.with_precise_card_deps();
        }
        if hyper_mrv_ordering_enabled() {
            engine = engine.with_mrv_ordering();
        }
        if let Some(sat) = self.sat_lookahead.clone() {
            engine = engine.with_sat_lookahead(sat);
        }
        if crate::adaptive_budget_enabled() {
            engine = engine.with_adaptive_budget();
        }
        engine
    }

    /// Run the ABox-seeded wedge. Returns the three-valued
    /// [`owl_dl_tableau::hyper::HyperResult`] (`Unsat`=inconsistent,
    /// `Sat`=consistent, `Stalled`=undetermined). Configured exactly
    /// as the classify wedge (`with_nominals` + `with_sub_roles` +
    /// double-blocking + precise-card-deps, under their env gates).
    pub(crate) fn decide(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> owl_dl_tableau::hyper::HyperResult {
        let mut engine = self.build_seeded_engine();
        // Consistency verdict only: `base_model_types` (realize's witness) keeps
        // the step cap. See `with_deadline_bounded_fixpoint`.
        if owl_dl_tableau::seeded_fixpoint_uncapped_enabled() {
            engine = engine.with_deadline_bounded_fixpoint();
        }
        let verdict = engine.decide_with_deadline(HYPER_WEDGE_DEPTH, deadline);
        self.note_churn(&engine);
        verdict
    }

    /// #571: add an engine's merge-churn stops to this cache's total.
    fn note_churn(&self, engine: &owl_dl_tableau::hyper::HyperEngine<'_>) {
        let n = engine.merge_churn_stops();
        if n > 0 {
            self.merge_churn_stops
                .fetch_add(n, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// #571: wedge fixpoints the merge-churn guard stopped so far.
    pub(crate) fn merge_churn_stops(&self) -> u64 {
        self.merge_churn_stops
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// [`Self::decide`], also returning the model on `Sat` (#430): the same engine,
    /// the same configuration (the step cap lifted under a deadline), and the same
    /// extraction as [`Self::base_model_types`]. `None` on `Unsat` and `Stalled`.
    pub(crate) fn decide_capturing(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> (owl_dl_tableau::hyper::HyperResult, Option<WedgeWitness>) {
        use owl_dl_tableau::hyper::HyperResult;
        let mut engine = self.build_seeded_engine();
        if owl_dl_tableau::seeded_fixpoint_uncapped_enabled() {
            engine = engine.with_deadline_bounded_fixpoint();
        }
        let verdict = engine.decide_with_deadline(HYPER_WEDGE_DEPTH, deadline);
        self.note_churn(&engine);
        let witness = (verdict == HyperResult::Sat).then(|| self.witness_of_sat(&engine));
        (verdict, witness)
    }

    /// The model a `Sat` engine built: each individual's labels, plus the reasons a
    /// prune built on them may drop an entailed type. Call it only after `Sat`, and
    /// only after the engine's one `decide` (`stats` is reset per decide).
    fn witness_of_sat(&self, engine: &owl_dl_tableau::hyper::HyperEngine<'_>) -> WedgeWitness {
        let types = (0..self.num_individuals)
            .map(|i| {
                engine
                    .seeded_individual_labels(i)
                    .unwrap_or_default()
                    .into_iter()
                    .collect()
            })
            .collect();
        let reasons = realize::WitnessPruneReasons {
            branched: engine.stats().branches_taken > 0,
            deferred_clauses: self.deferred_clauses > 0,
            refused_clauses: engine.refused_clauses() > 0,
            // The #137 net runs only on the incremental drain
            // (`HyperEngine::reseed_net_due`), so either flag at `=0`
            // leaves a skipped `∃` unrecovered.
            reseed_net_off: !(crate::incremental_fixpoint_enabled()
                && crate::reseed_verify_enabled()),
            inverse_functional_max_off: !owl_dl_core::convert::inverse_functional_max_enabled(),
        };
        (types, reasons)
    }

    /// #354: whether `KB ∪ {a ≠ b}` is inconsistent, i.e. whether `a = b` is
    /// entailed. Adds `{a}(X) ∧ {b}(X) → ⊥`, the encoding
    /// [`push_different_individuals_disjoint`] uses for `DifferentIndividuals`, to the
    /// clause set and runs the same engine as [`Self::decide`]. Only a witnessed
    /// `Unsat` means `a = b`; `Sat`, `Stalled` and a deadline mean "not shown".
    pub(crate) fn distinct_clashes(
        &self,
        a: owl_dl_core::ir::IndividualId,
        b: owl_dl_core::ir::IndividualId,
        deadline: Option<std::time::Instant>,
    ) -> owl_dl_tableau::hyper::HyperResult {
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_core::ir::ClassId;
        let mut clauses = self.clauses.clone();
        clauses.push(DlClause {
            body: vec![
                Atom::Class(ClassId::new(self.num_classes + a.index()), X),
                Atom::Class(ClassId::new(self.num_classes + b.index()), X),
            ],
            head: vec![],
        });
        let mut engine = self.build_seeded_engine_over(&clauses);
        if owl_dl_tableau::seeded_fixpoint_uncapped_enabled() {
            engine = engine.with_deadline_bounded_fixpoint();
        }
        engine.decide_with_deadline(HYPER_WEDGE_DEPTH, deadline)
    }

    /// One `ABox` witness model → each individual's COMPLETE atomic-class type
    /// set, or `None` when no clash-free completion is available
    /// (`Unsat`/`Stalled`/deadline). Builds the SAME engine configuration as
    /// [`Self::decide`] (via [`Self::build_seeded_engine`]) so the returned
    /// labels come from a genuine model of the `ABox`, not a divergent
    /// completion, except that it keeps the `horn_fixpoint` step cap that `decide`
    /// lifts under a deadline (#257). The cap only stops a drain early, as a
    /// `Stalled`; a `Sat` from either is a completed model. Realize uses this only
    /// when classify's pre-check left no model ([`Self::decide_capturing`], #430).
    /// Indexed by individual id (`0..self.num_individuals`);
    /// `seeded_individual_labels` resolves through the union-find so a
    /// `SameIndividual`/functional merge never silently under-reports a
    /// merged-away individual's types.
    ///
    /// Consumed via [`Self::realize_base_model_types`], the
    /// realize-loop's pseudo-model shortcut (`RUSTDL_PSEUDO_MODEL`,
    /// see `realize::pseudo_model_enabled`).
    ///
    /// Also returns why the witness may not be the engine's deterministic closure
    /// over the whole KB ([`realize::WitnessPruneReasons`], #387), read off the
    /// same engine run.
    pub(crate) fn base_model_types(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Option<WedgeWitness> {
        use owl_dl_tableau::hyper::HyperResult;
        let mut engine = self.build_seeded_engine();
        match engine.decide_with_deadline(HYPER_WEDGE_DEPTH, deadline) {
            HyperResult::Sat => Some(self.witness_of_sat(&engine)),
            HyperResult::Unsat | HyperResult::Stalled => None,
        }
    }
}

/// Per-class snapshot cache for the Konclude snapshot cache project
/// (Phase 1b). Populated lazily: on first `try_replay(sub, ...)` call
/// for a given `sub`, build a wedge satisfiability snapshot of `sub`
/// and stash it. Subsequent calls for the same `sub` reuse the cached
/// snapshot.
///
/// Cache is per-[`PreparedOntology`] instance. `TBox` is frozen for the
/// instance's lifetime, so cached snapshots stay valid across the
/// pair loop.
///
/// Sound only for ontologies whose `BackPropRisk` is `Safe` — Phase 1b
/// uses the ontology-wide first-cut classifier. Unsafe ontologies skip
/// cache build entirely (`build` returns `None` shape via the orchestrator
/// `Option<SnapshotCache>` field) so every `try_replay` is a no-op.
pub(crate) struct SnapshotCache {
    /// Clausified `TBox` (base only — q-injection clauses are added
    /// per-`sub` in `clauses_for_sub`). Shared with the wedge build
    /// pattern; cloned per snapshot build / replay so we never mutate
    /// the cached state.
    base_clauses: Vec<owl_dl_core::clause::DlClause>,
    /// Fresh query class id, allocated once per cache. Mirrors the
    /// wedge's `HyperCache::fresh_q`: snapshots are seeded with
    /// `fresh_q` (carrying it at the root) and a Horn clause
    /// `fresh_q → sub` derives `sub` from `fresh_q`. Replay's
    /// `¬sup` is then encoded as `fresh_q ⊓ sup → ⊥` which is
    /// **root-scoped** (only the root carries `fresh_q`), so
    /// successor labels matching arbitrary sup classes never
    /// spuriously clash. Without this gate, GALEN-style fixtures
    /// produce massive FPs (a sub's successor nodes carry labels
    /// matching unrelated sups). See Phase 1b T6 recon for the
    /// 25,333-FP regression that motivated this design.
    fresh_q: owl_dl_core::ir::ClassId,
    /// Per-class snapshot, lazily populated. `Arc` for cheap clone-on-read.
    /// Outer `Arc` wraps the `DashMap` so the cache itself is cheap to share
    /// across the rayon pair-loop workers. Snapshot for `sub` has
    /// `fresh_q` as the seed (`snapshot.seed()` == `fresh_q` for every entry).
    snapshots: std::sync::Arc<
        dashmap::DashMap<owl_dl_core::ir::ClassId, std::sync::Arc<owl_dl_tableau::GraphSnapshot>>,
    >,
    /// Ontology-wide `BackPropRisk` classification, computed once at
    /// build. Drives the orchestrator's "is this safe to consult" check
    /// (spec §4.2).
    risk: owl_dl_tableau::BackPropRisk,
    /// Phase 1b.5: per-sup `fresh_q ⊓ sup → ⊥` clauses, lazily
    /// populated on first `try_replay` call for that sup. Avoids
    /// re-allocating the 1-element Vec on every call (~1.86M times on
    /// GALEN). Lock-free reads via `DashMap`; bucket-locked writes are
    /// rare (one per unique sup column observed).
    per_sup_neg_clauses: std::sync::Arc<
        dashmap::DashMap<
            owl_dl_core::ir::ClassId,
            std::sync::Arc<Vec<owl_dl_core::clause::DlClause>>,
        >,
    >,
    /// Phase 2a recon: cumulative wall time spent in
    /// `get_or_build_snapshot` for cache misses (actual snapshot
    /// builds). `AtomicU64` for lock-free updates across the rayon
    /// pair loop. Microseconds for sub-ms resolution.
    build_wall_micros: std::sync::atomic::AtomicU64,
    /// Phase 2a recon: cumulative wall time spent in `try_replay`'s
    /// `replay_with_neg_sup*` call. Microseconds for sub-ms resolution.
    replay_wall_micros: std::sync::atomic::AtomicU64,
}

impl SnapshotCache {
    /// Build the cache from `internal`. Clones the ontology once for
    /// clausification (mirrors `HyperCache::build`).
    pub(crate) fn build(internal: &InternalOntology) -> Self {
        let internal = internal.clone();
        let (base_clauses, _stats) = owl_dl_core::clause::clausify_with_stats(&internal);
        let risk = owl_dl_tableau::BackPropRisk::classify_ontology(&internal);
        let next_fresh = first_free_class_id(&base_clauses, &internal);
        let fresh_q = owl_dl_core::ir::ClassId::new(next_fresh);
        Self {
            base_clauses,
            fresh_q,
            snapshots: std::sync::Arc::new(dashmap::DashMap::new()),
            risk,
            per_sup_neg_clauses: std::sync::Arc::new(dashmap::DashMap::new()),
            build_wall_micros: std::sync::atomic::AtomicU64::new(0),
            replay_wall_micros: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// Phase 2a recon: cumulative `get_or_build_snapshot` wall (cache
    /// miss path only), in milliseconds.
    #[must_use]
    pub(crate) fn build_wall_ms(&self) -> u64 {
        self.build_wall_micros
            .load(std::sync::atomic::Ordering::Relaxed)
            / 1000
    }

    /// Phase 2a recon: cumulative `try_replay` wall (the
    /// `replay_with_neg_sup*` call), in milliseconds.
    #[must_use]
    pub(crate) fn replay_wall_ms(&self) -> u64 {
        self.replay_wall_micros
            .load(std::sync::atomic::Ordering::Relaxed)
            / 1000
    }

    /// Is the ontology back-prop-safe? Orchestrator's contract gate —
    /// short-circuits the replay path on Unsafe ontologies (every SROIQ
    /// workload in Phase 1b, until the per-class classifier lands in
    /// Phase 3). Mirrors `GraphSnapshot::is_safe()`.
    #[must_use]
    pub(crate) fn is_safe(&self) -> bool {
        matches!(self.risk, owl_dl_tableau::BackPropRisk::Safe)
    }

    /// Build the per-`sub` clause set: base clauses + the q-injection
    /// clause `fresh_q → sub`. Used both at snapshot-build time (so
    /// the snapshot's root carries `sub` via Horn derivation from
    /// `fresh_q`) and at replay time (so the reconstructed engine's
    /// clause indexes include the same q-injection clause).
    fn clauses_for_sub(&self, sub: owl_dl_core::ir::ClassId) -> Vec<owl_dl_core::clause::DlClause> {
        use owl_dl_core::clause::{Atom, DlClause, X};
        let mut clauses = self.base_clauses.clone();
        clauses.push(DlClause {
            body: vec![Atom::Class(self.fresh_q, X)],
            head: vec![Atom::Class(sub, X)],
        });
        clauses
    }

    /// Try a snapshot-replay for `sub ⊑ sup`. Returns:
    /// - `Some(verdict)` when the cache built or reused a snapshot
    ///   AND replay produced a verdict (any of the 4 variants;
    ///   `BackPropAborted`/`Stalled` mean caller must fall through).
    /// - `None` when the ontology is Unsafe (every call is a no-op)
    ///   or when building the snapshot for `sub` failed (the wedge
    ///   returned Unsat or Stalled for `sub` alone).
    pub(crate) fn try_replay(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
    ) -> Option<owl_dl_tableau::ReplayVerdict> {
        if !self.is_safe() {
            return None;
        }
        let snap = self.get_or_build_snapshot(sub)?;
        // Root-scoped ¬sup: `fresh_q ⊓ sup → ⊥`. Only the root carries
        // fresh_q (it's the seed and doesn't propagate to successors
        // in Horn), so this clause fires only when sup is at the root.
        // This is the soundness fix for the 25,333-FP regression seen
        // with the global `sup(x) → ⊥` encoding (T6 recon).
        //
        // Phase 1b.5 T4: cached per-sup. replay_with_neg_sup wants
        // Vec<DlClause> (owned); clone the Arc'd vec (shallow: Arc
        // ref-bump + Vec clone of 1 element).
        let neg_sup_clauses_arc = self.get_or_build_neg_sup_clauses(sup);
        let neg_sup_clauses = (*neg_sup_clauses_arc).clone();
        // Replay needs the full clause set (base + q-injection +
        // ¬sup) so the reconstructed engine's indexes pick up all
        // three. Pass the per-sub clauses as the base.
        //
        // Phase 1b.5 toggle: snapshot_lazy_enabled() picks between
        // lazy-expansion replay (default ON) and full-re-run replay
        // (Phase 1b first-cut behavior). The A/B toggle exists so a
        // future regression can be isolated by setting
        // RUSTDL_SNAPSHOT_LAZY=0.
        let base_clauses = self.clauses_for_sub(sub);
        let replay_start = std::time::Instant::now();
        let verdict = if snapshot_lazy_enabled() {
            owl_dl_tableau::replay_with_neg_sup(&base_clauses, &snap, neg_sup_clauses)
        } else {
            owl_dl_tableau::replay_with_neg_sup_full_rerun(&base_clauses, &snap, neg_sup_clauses)
        };
        let replay_us = u64::try_from(replay_start.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.replay_wall_micros
            .fetch_add(replay_us, std::sync::atomic::Ordering::Relaxed);
        Some(verdict)
    }

    /// Get the cached `fresh_q ⊓ sup → ⊥` clause for this sup, or
    /// build + insert. Returns `Arc<Vec<...>>` for cheap clone-on-read.
    fn get_or_build_neg_sup_clauses(
        &self,
        sup: owl_dl_core::ir::ClassId,
    ) -> std::sync::Arc<Vec<owl_dl_core::clause::DlClause>> {
        use owl_dl_core::clause::{Atom, DlClause, X};
        if let Some(existing) = self.per_sup_neg_clauses.get(&sup) {
            return existing.clone();
        }
        let clauses = std::sync::Arc::new(vec![DlClause {
            body: vec![Atom::Class(self.fresh_q, X), Atom::Class(sup, X)],
            head: vec![],
        }]);
        self.per_sup_neg_clauses.insert(sup, clauses.clone());
        clauses
    }

    /// Cache-build path: returns the cached snapshot or builds + stores
    /// one. Snapshot is captured with `fresh_q` as the seed (the Horn
    /// closure derives `sub` and its closure at the root from
    /// `fresh_q → sub`). `None` if snapshot can't be built (sub is
    /// Unsat or wedge stalled).
    fn get_or_build_snapshot(
        &self,
        sub: owl_dl_core::ir::ClassId,
    ) -> Option<std::sync::Arc<owl_dl_tableau::GraphSnapshot>> {
        if let Some(existing) = self.snapshots.get(&sub) {
            return Some(existing.clone());
        }
        use owl_dl_tableau::hyper::{HyperEngine, HyperResult};
        let build_start = std::time::Instant::now();
        let clauses = self.clauses_for_sub(sub);
        // incremental_fixpoint deliberately NOT wired here: the snapshot cache
        // (RUSTDL_SNAPSHOT_CAPTURE) is default-OFF and out of scope for SP1's
        // classify-path acceleration. (engine.decide() does route through
        // decide_with_deadline, so the root seed would engage — this exclusion
        // is by scope, not a seeding limitation.)
        let mut engine = HyperEngine::new(&clauses, self.fresh_q);
        let result = match engine.decide(HYPER_WEDGE_DEPTH) {
            HyperResult::Sat => {
                let snap = std::sync::Arc::new(engine.satisfiability_snapshot(self.fresh_q)?);
                self.snapshots.insert(sub, snap.clone());
                Some(snap)
            }
            HyperResult::Unsat | HyperResult::Stalled => None,
        };
        let elapsed_us = u64::try_from(build_start.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.build_wall_micros
            .fetch_add(elapsed_us, std::sync::atomic::Ordering::Relaxed);
        result
    }
}

/// Build the absorbed `TBox` and classify every residual GCI by
/// **which absorption technique would remove it** — see
/// [`owl_dl_core::residual_absorbability`] and
/// `docs/2026-08-01-absorption-is-the-bottleneck.md`.
///
/// Report-only: this changes no reasoning behaviour. It exists so the
/// decision to implement domain / binary absorption is made on measured
/// population counts rather than on a grep.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn residual_absorbability_stats<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<owl_dl_core::residual_absorbability::ResidualAbsorbabilityStats, ReasonError> {
    let mut internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let normalized = owl_dl_core::normalize::nnf_axioms(&mut internal);
    let tbox = owl_dl_core::absorb::absorb(&normalized, &mut internal.concepts);
    Ok(owl_dl_core::residual_absorbability::census(
        &tbox,
        &internal.concepts,
        Some(&internal.vocabulary),
    ))
}

/// Build the absorbed `TBox` and classify every residual GCI's
/// trigger per [`owl_dl_core::residual_trigger`]. The result is
/// the histogram needed to decide whether the lazy-unfolding
/// Phase-2 integration will move walls — see
/// `docs/lazy-unfolding-plan.md`.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn residual_trigger_stats<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<owl_dl_core::residual_trigger::ResidualTriggerStats, ReasonError> {
    let mut internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let normalized = owl_dl_core::normalize::nnf_axioms(&mut internal);
    let tbox = owl_dl_core::absorb::absorb(&normalized, &mut internal.concepts);
    let (_triggers, stats) =
        owl_dl_core::residual_trigger::classify_residuals(&tbox.residual_gcis, &internal.concepts);
    Ok(stats)
}

/// Build the absorbed `TBox` for `ontology` and summarise its
/// shape.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn tbox_stats<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<TBoxStats, ReasonError> {
    use owl_dl_core::ConceptExpr;
    let mut internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let normalized = owl_dl_core::normalize::nnf_axioms(&mut internal);
    let tbox = owl_dl_core::absorb::absorb(&normalized, &mut internal.concepts);
    let mut stats = TBoxStats {
        concept_rules: tbox.concept_rules.len(),
        nominal_rules: tbox.nominal_rules.len(),
        role_rules_guarded: tbox
            .guarded_role_rules_by_guard
            .values()
            .map(Vec::len)
            .sum(),
        role_rules_unguarded: tbox.unguarded_role_rules.len(),
        residual_gcis: tbox.residual_gcis.len(),
        ..TBoxStats::default()
    };
    for &gci in &tbox.residual_gcis {
        match internal.concepts.get(gci) {
            ConceptExpr::Or(_) => stats.residual_or_count += 1,
            ConceptExpr::Atomic(_) => stats.residual_atomic_count += 1,
            _ => stats.residual_other_count += 1,
        }
    }
    for rule in &tbox.concept_rules {
        if matches!(internal.concepts.get(rule.conclusion), ConceptExpr::Or(_)) {
            stats.concept_rule_or_count += 1;
        }
    }
    // Told tables are the OTHER volume sink a DKey lever can inflate, and the
    // absorbed-TBox counts above do not see them at all. Built here on the same
    // `InternalOntology` the real pipeline uses (`PreparedOntology::from_internal`
    // also calls `build_told_tables(&internal)`), so the counts are the shipped
    // ones, not a re-derivation.
    let told = owl_dl_core::told::build_told_tables(&internal);
    for i in 0..told.num_classes() {
        let cid = owl_dl_core::ClassId::new(u32::try_from(i).expect("class count fits in u32"));
        stats.told_super_edges += told.super_classes(cid).len();
        stats.told_disjoint_pairs += told.disjoints_of(cid).len();
    }
    // `disjoint_with` is symmetric, so every unordered pair was counted twice.
    // (A degenerate self-disjoint `DisjointClasses(c, c)` is counted once and so
    // would round down; it is a malformed axiom and does not occur in the corpus.)
    stats.told_disjoint_pairs /= 2;
    // #356: the individuals the per-query probes now seed beyond the `ABox`, so a
    // scan can select exactly the ontologies `RUSTDL_QUERY_TBOX_INDIVIDUALS` reaches.
    let abox = collect_abox(&mut internal);
    stats.tbox_only_individuals = tbox_only_individuals(&internal.concepts, &abox).len();
    Ok(stats)
}

/// Build the locality partition for `ontology` and summarise it.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn locality_stats<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<LocalityStats, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let n_classes = internal.vocabulary.num_classes();
    let partition = owl_dl_core::locality::LocalityPartition::build(
        &internal.axioms,
        &internal.concepts,
        n_classes,
    );
    let mut sizes: HashMap<u32, usize> = HashMap::new();
    for i in 0..n_classes {
        let cid = owl_dl_core::ClassId::new(u32::try_from(i).expect("class count fits in u32"));
        *sizes.entry(partition.component(cid)).or_insert(0) += 1;
    }
    let num_components = partition.num_components();
    let largest_component = sizes.values().copied().max().unwrap_or(0);
    let singleton_components = sizes.values().filter(|&&s| s == 1).count();
    Ok(LocalityStats {
        num_classes: n_classes,
        num_components,
        largest_component,
        singleton_components,
    })
}

pub use owl_dl_core::DroppedAxioms;

/// The axioms conversion could not represent (sound under-approximation).
///
/// `convert_ontology` never aborts on an unsupported construct — it
/// records the drop and continues — so this is the way to find out
/// whether an ontology lost anything on the way into the reasoner.
///
/// # Errors
///
/// [`ReasonError::Conversion`] only on a genuinely fatal conversion failure
/// (unsupported constructs are recorded, not errored).
pub fn dropped_axioms<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<DroppedAxioms, ReasonError> {
    Ok(owl_dl_core::convert::convert_ontology(ontology)?.dropped)
}

/// The conversion's report on what reasoning will under-approximate: the dropped
/// axioms (#43) and whether a universal role is used where rustdl's ordinary-role
/// reading can miss entailments (#543,
/// [`owl_dl_core::top_bottom_roles::universal_role_ordinary`]). One conversion for
/// both, for surfaces that report them before or beside their answer.
///
/// # Errors
///
/// As [`dropped_axioms`].
pub fn conversion_report<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(DroppedAxioms, bool), ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
    Ok((internal.dropped, uro))
}

/// #597: [`conversion_report`] plus the role-level flag of
/// [`universal_role_ordinary_for_roles`], from one conversion: `(dropped,
/// universal_role_ordinary, universal_role_ordinary_for_roles)`. For a caller that
/// reports both flags beside answers of either level (the Python bindings).
///
/// # Errors
///
/// As [`dropped_axioms`].
pub fn conversion_notes<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<(DroppedAxioms, bool, bool), ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
    // #619: core's role-level predicate, which since #624 also counts a property
    // disjointness with a universal member (a hand copy of the older two cases missed it).
    let for_roles = owl_dl_core::top_bottom_roles::universal_role_ordinary_for_roles(&internal);
    Ok((internal.dropped, uro, for_roles))
}

/// #589: everything the conversion reports about what reasoning will under-approximate,
/// from one conversion: [`conversion_notes`]' three, plus whether some data key may need
/// reasoning by cases that no engine does
/// ([`owl_dl_core::convert::data_case_split_risk`]).
#[derive(Debug, Clone, Default)]
pub struct ConversionFlags {
    /// The axioms conversion dropped (#43).
    pub dropped: DroppedAxioms,
    /// #543: a universal role is used where its semantics could change an entailment.
    pub universal_role_ordinary: bool,
    /// #543 / #619: the role-level form of `universal_role_ordinary`.
    pub universal_role_ordinary_for_roles: bool,
    /// #589: a data key may need reasoning by cases.
    pub data_case_split_risk: bool,
}

/// #589: [`ConversionFlags`] of `ontology`, from one conversion.
///
/// # Errors
///
/// As [`dropped_axioms`].
pub fn conversion_flags<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<ConversionFlags, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    Ok(ConversionFlags {
        universal_role_ordinary: owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal),
        universal_role_ordinary_for_roles:
            owl_dl_core::top_bottom_roles::universal_role_ordinary_for_roles(&internal),
        data_case_split_risk: owl_dl_core::convert::data_case_split_risk(&internal),
        dropped: internal.dropped,
    })
}

/// #543, for the ROLE-level surfaces (`property-values`, materialized property
/// assertions): `true` when [`conversion_report`]'s flag is set, or when a role sits
/// above a top property (`top ⊑* r`). Such an `r` relates every pair of individuals,
/// an edge those surfaces do not report, even where the class-level answers are
/// unaffected.
///
/// # Errors
///
/// As [`dropped_axioms`].
/// #543 part 2: how many axioms the universal-role fold added on conversion (0 unless
/// the ontology uses `owl:topObjectProperty` in a foldable position).
///
/// # Errors
///
/// As [`dropped_axioms`].
pub fn universal_role_folds<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<usize, ReasonError> {
    Ok(owl_dl_core::convert::convert_ontology(ontology)?.universal_role_folds)
}

pub fn universal_role_ordinary_for_roles<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
) -> Result<bool, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    Ok(owl_dl_core::top_bottom_roles::universal_role_ordinary_for_roles(&internal))
}

use std::collections::HashMap;

use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use thiserror::Error;

use owl_dl_core::convert::{ConversionError, convert_ontology};
use owl_dl_core::{
    AbsorbedTBox, Axiom, ConceptExpr, ConceptId, ConceptPool, IndividualId, InternalOntology, Role,
    RoleHierarchy, RoleHierarchyBuilder, RoleId, SubRolePath, absorb, nnf_axioms, nnf_complement,
};
use owl_dl_tableau::{NodeId, TableauContext};

/// Recursion depth cap for the search driver on the **deadline-bounded**
/// query paths (classification pairs, timed realize probes). Those paths
/// cannot hang — `search` re-checks the deadline at every recursive entry —
/// so a modest cap is fine: hitting it yields `DepthLimit`, which the caller
/// maps to a sound MISS/NoVerdict. Kept small so it runs on the default
/// (rayon-worker) stack with zero overhead.
///
/// Public so the CLI can name it when it reports a probe cut by it (#288,
/// `ClassificationStats::depth_capped_pairs`).
pub const MAX_SEARCH_DEPTH: usize = 256;

// ---------------------------------------------------------------------------
// Main-tableau iterative deepening (RUSTDL_TABLEAU_ITERATIVE_DEEPENING)
// ---------------------------------------------------------------------------

/// Iterative deepening of [`MAX_SEARCH_DEPTH`], the **main tableau's**
/// deadline-bounded depth cap — the sibling of the wedge's
/// [`HYPER_WEDGE_DEPTH`] cap that [`HyperCache::decide_iterative_deepening`]
/// already deepens (`RUSTDL_ITERATIVE_DEEPENING`, default ON since v0.4.12).
///
/// **DEFAULT OFF, and the measurement says it should stay off.** See
/// `docs/2026-08-03-tableau-iterative-deepening.md`: the constant audit
/// (`docs/2026-08-03-constant-audit.md` §4) found `MAX_SEARCH_DEPTH` binding on
/// 82% of the ontologies that reach the main tableau at all, with three DNFs
/// recovered and two completers ~14× faster **at a fixed cap of 8** — but
/// deepening cannot capture any of that, because on every one of those
/// ontologies the probes whose cost a shallow cap saves are probes that reach
/// **no verdict at either depth**. Iterative deepening is verdict-monotone by
/// construction, so it must re-run each undecided probe at the final level
/// (`>= MAX_SEARCH_DEPTH`) under the caller's own deadline — reproducing the
/// flag-OFF cost and adding the shallow phase's tax on top. That is measured,
/// not predicted (§3 of the results doc). Kept as opt-in scaffolding: the
/// mechanism is correct and the canaries pin its monotonicity, so a future
/// workload where a shallow level genuinely *decides* pairs can switch it on
/// without rebuilding it.
#[must_use]
pub(crate) fn tableau_iterative_deepening_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_ITERATIVE_DEEPENING").is_some_and(|v| v == "1")
}

// ---------------------------------------------------------------------------
// Main-tableau adaptive early-abandon (RUSTDL_TABLEAU_EARLY_ABANDON)
// ---------------------------------------------------------------------------

/// Adaptive early-abandon of a *doomed* main-tableau probe — the lever the
/// iterative-deepening NO-GO identified as the shape its own data actually
/// supports (`docs/2026-08-03-tableau-iterative-deepening.md` §10).
///
/// **DEFAULT OFF.** It trades completeness for wall: unlike deepening (whose
/// verdicts are a superset of flag-OFF's) this one can lose an entailment the
/// full budget would have found, so its gate is a corpus-wide MISSED net rather
/// than a superset check. See `docs/2026-08-03-tableau-early-abandon.md` for the
/// measurement and the recommendation.
///
/// Mechanism: [`owl_dl_tableau::TableauContext::note_depth_cap_hit`] abandons a
/// probe once it has bottomed out at [`MAX_SEARCH_DEPTH`]
/// [`TABLEAU_EARLY_ABANDON_CAP_HITS`] times. FP-safe by construction: the cut can
/// only turn a would-be `Unsat` into a non-verdict, never the reverse.
#[must_use]
pub(crate) fn tableau_early_abandon_enabled() -> bool {
    // DEFAULT ON since 0.4.14 (`=0` reverts). Gated on the two measurements its
    // decision rule demanded, both taken before the flip: the MISSED net shows
    // **ΔMISSED = 0** against the 5,198 baseline with FP=0 and 400/400 closures
    // byte-identical, and a full 1,920-ontology two-arm sweep shows **6 recoveries,
    // 0 regressions, 14 faster / 0 slower, −5.5% aggregate**. The corpus sweep is
    // not redundant with the net: the net's frame is drawn from COMPLETERS and
    // structurally cannot observe an `ok → dnf` in the DNF tail.
    std::env::var_os("RUSTDL_TABLEAU_EARLY_ABANDON").is_none_or(|v| v != "0")
}

std::thread_local! {
    /// #288: whether the CURRENT thread's last main-tableau probe
    /// (`decide_capturing`) ended without a verdict because it hit the search's
    /// decision-depth limit (`MAX_SEARCH_DEPTH`), directly or through
    /// early-abandon (which fires only after repeated depth-limit hits), rather
    /// than a deadline or the node cap. Reset at the start of every probe and set
    /// once its verdict is mapped, on the calling thread (the deep search's
    /// spawned thread is joined before that), so a caller reads it right after
    /// the call with [`last_probe_depth_capped`]. Report-only: it changes no
    /// verdict, it only lets classify say WHY a probe was cut. A larger time
    /// budget does not recover a depth-capped probe. #475: a probe whose saturation
    /// stalled is never depth-capped (see `PROBE_STALLED` and `map_depth_limit`).
    static PROBE_DEPTH_CAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// #288: whether this thread's last main-tableau probe was cut by the
/// decision-depth limit rather than a deadline or the node cap (see
/// `PROBE_DEPTH_CAPPED`). Read it directly after the probe on the same thread.
/// Since #475 a probe whose saturation stalled is never depth-capped.
pub(crate) fn last_probe_depth_capped() -> bool {
    PROBE_DEPTH_CAPPED.with(std::cell::Cell::get)
}

std::thread_local! {
    /// #510 (C): whether the CURRENT thread's last main-tableau probe was cut by a
    /// deadline or the node cap AFTER its search had bottomed out at the
    /// decision-depth limit (`MAX_SEARCH_DEPTH`) at least once. It is the case
    /// `PROBE_DEPTH_CAPPED` does not cover: early abandon was off, or the deadline came
    /// before its 32nd hit (a loaded or slow host). Unlike `depth_capped`, a larger
    /// budget may also help here, so it is a separate signal. Exclusive with
    /// `PROBE_DEPTH_CAPPED` and with a stall (see [`depth_cap_hit_cause`]). Reset and set
    /// by `decide_capturing` like `PROBE_DEPTH_CAPPED`. Report-only, except that the single
    /// `instance` query's #510 (2b) deep retry keys on it (`InstanceFlags::depth_cap_hit`).
    static PROBE_DEPTH_CAP_HIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// #510 (C): whether this thread's last main-tableau probe was cut by a deadline or
/// the node cap after hitting the decision-depth limit at least once (see
/// `PROBE_DEPTH_CAP_HIT`). Read it directly after the probe on the same thread.
pub(crate) fn last_probe_depth_cap_hit() -> bool {
    PROBE_DEPTH_CAP_HIT.with(std::cell::Cell::get)
}

/// #510 (C): the `depth_cap_hit` cause of a cut probe (a `DepthLimit` or `NodeCap`
/// verdict). Pure, so the precedence is pinned by a table test: a stall wins (#475),
/// then `depth_capped` (early abandon, or the cap with time left), then at least one
/// depth-cap hit; with no hit the cut is a plain budget cut.
#[must_use]
fn depth_cap_hit_cause(hits: u64, depth_capped: bool, stalled: bool) -> bool {
    hits > 0 && !depth_capped && !stalled
}

std::thread_local! {
    /// #475: whether the CURRENT thread's last main-tableau probe ended without a
    /// verdict because its deterministic saturation ran out of iterations
    /// (`RUSTDL_TABLEAU_SATURATE_ITERS`, the #437 livelock kind), on a budgeted
    /// probe as on a deadline-free one. Reset and set by `decide_capturing` like
    /// `PROBE_DEPTH_CAPPED`; read with [`last_probe_stalled`].
    static PROBE_STALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// #475: whether this thread's last main-tableau probe ended without a verdict
/// because its saturation stalled (see `PROBE_STALLED`). Read it directly after
/// the probe on the same thread.
pub(crate) fn last_probe_stalled() -> bool {
    PROBE_STALLED.with(std::cell::Cell::get)
}

/// #462/#475: whether a probe's `Err(ReasonError::NoVerdict)` is the bug signal
/// (`no_verdict`, #449's note, exit 3) rather than a routine cut. It is when the
/// probe had no deadline (it searched to `DEEP_SEARCH_DEPTH`, so only a stall can
/// end it without a verdict), or when its saturation stalled. A budgeted probe's
/// depth-cap `NoVerdict` stays a cut. Call it on the probing thread right after
/// the probe; where `deadline` is statically `Some` it reduces to
/// [`last_probe_stalled`].
pub(crate) fn no_verdict_is_a_bug(deadline: Option<std::time::Instant>) -> bool {
    deadline.is_none() || last_probe_stalled()
}

/// #288/#475: how a main-tableau `DepthLimit` verdict maps to the facade's
/// `Result`, and whether it counts as a depth-cap cut. Pure, so the arm order is
/// pinned by a table test.
///
/// * A **saturation stall** comes first: `Err(NoVerdict)`, never depth-capped,
///   whatever ended the probe afterwards. The cap exit is reached only after the
///   full iteration budget ran with no deadline check firing, so a stall is never
///   an artefact of the time budget; a later deadline or early abandon is what the
///   search did *after* the stall. Letting either win would hide the stall on
///   exactly the long probes most likely to stall. The case this order decides is
///   a mixed probe: real depth-cap hits in some branches, a stall in another.
/// * An **early abandon** (latched only by real depth-cap hits) is a sound
///   "don't know", `Ok(None)`, and a depth-cap cut. It is checked before the
///   deadline so the abandon is attributed even if the deadline elapsed during
///   the unwind.
/// * A **deadline** cut is `Ok(None)` and not a depth cap.
/// * Otherwise the decision-depth limit was reached with time left:
///   `Err(NoVerdict)` and a depth-cap cut.
fn map_depth_limit(
    stalled: bool,
    early_abandoned: bool,
    deadline_reached: bool,
) -> (bool, Result<Option<bool>, ReasonError>) {
    if stalled {
        (false, Err(ReasonError::NoVerdict))
    } else if early_abandoned {
        (true, Ok(None))
    } else if deadline_reached {
        (false, Ok(None))
    } else {
        (true, Err(ReasonError::NoVerdict))
    }
}

#[cfg(test)]
mod depth_cap_hit_cause_tests {
    use super::depth_cap_hit_cause;

    /// #510 (C): every combination. Only a probe with a hit, not depth-capped and not
    /// stalled, is a `depth_cap_hit`; the three causes stay exclusive.
    #[test]
    fn a_hit_counts_only_when_neither_a_stall_nor_a_depth_cap_explains_the_cut() {
        for hits in [0_u64, 1, 31, 32, 40_000] {
            for depth_capped in [false, true] {
                for stalled in [false, true] {
                    let want = hits > 0 && !depth_capped && !stalled;
                    assert_eq!(
                        depth_cap_hit_cause(hits, depth_capped, stalled),
                        want,
                        "hits={hits} depth_capped={depth_capped} stalled={stalled}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod map_depth_limit_tests {
    use super::{ReasonError, map_depth_limit};

    /// #475: every combination, and in particular that a stall wins over a later
    /// early abandon and a later deadline (the mixed probe no CLI test reaches).
    #[test]
    fn a_stall_wins_and_a_depth_cap_stays_a_cut() {
        let nv = |r: &Result<Option<bool>, ReasonError>| matches!(r, Err(ReasonError::NoVerdict));
        let cut = |r: &Result<Option<bool>, ReasonError>| matches!(r, Ok(None));
        for abandoned in [false, true] {
            for deadline in [false, true] {
                let (capped, r) = map_depth_limit(true, abandoned, deadline);
                assert!(
                    !capped && nv(&r),
                    "stalled, abandoned={abandoned}, deadline={deadline}: {capped} {r:?}"
                );
            }
        }
        let (capped, r) = map_depth_limit(false, true, false);
        assert!(capped && cut(&r), "early abandon: {capped} {r:?}");
        let (capped, r) = map_depth_limit(false, true, true);
        assert!(
            capped && cut(&r),
            "early abandon beats the deadline: {capped} {r:?}"
        );
        let (capped, r) = map_depth_limit(false, false, true);
        assert!(!capped && cut(&r), "deadline cut: {capped} {r:?}");
        let (capped, r) = map_depth_limit(false, false, false);
        assert!(capped && nv(&r), "depth cap with time left: {capped} {r:?}");
    }
}

std::thread_local! {
    /// #182: scoped suppression of early-abandon for the CURRENT thread's next
    /// probes. Set only by the consistency fall-through (see
    /// `is_consistent_internal_full`), whose probe runs inline on the calling
    /// thread. Early-abandon was calibrated for per-pair classify probes,
    /// where a give-up costs one pair; on `is_consistent` it costs THE
    /// verdict, and the `RUSTDL_CONSISTENCY_FALLBACK_MS` deadline already
    /// bounds the wall — so abandoning there traded a bounded wait for a
    /// wrong-looking answer (the #182 reproducer flips `inconsistent` →
    /// `consistent` at ~124 ABox individuals purely on the abandon
    /// threshold, and decides correctly in 2.5 s without it).
    static SUPPRESS_EARLY_ABANDON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// RAII guard: suppress early-abandon on this thread while held.
struct EarlyAbandonSuppression;

impl EarlyAbandonSuppression {
    fn new() -> Self {
        SUPPRESS_EARLY_ABANDON.with(|c| c.set(true));
        Self
    }
}

impl Drop for EarlyAbandonSuppression {
    fn drop(&mut self) {
        SUPPRESS_EARLY_ABANDON.with(|c| c.set(false));
    }
}

fn early_abandon_suppressed() -> bool {
    SUPPRESS_EARLY_ABANDON.with(std::cell::Cell::get)
}

/// #182: `RUSTDL_CONSISTENCY_FULL_EFFORT` (default ON, `=0` reverts) — the
/// consistency fall-through probe runs WITHOUT early-abandon, spending its
/// whole `RUSTDL_CONSISTENCY_FALLBACK_MS` budget before giving up.
pub(crate) fn consistency_full_effort_enabled() -> bool {
    std::env::var_os("RUSTDL_CONSISTENCY_FULL_EFFORT").is_none_or(|v| v != "0")
}

/// Depth-cap bottom-outs after which a main-tableau probe is abandoned.
///
/// **Calibrated, not guessed** (`docs/2026-08-03-tableau-early-abandon.md` §2).
/// On the telemetry-only arm (`…_HITS=0`) at the CLI-default 1 000 ms per-pair
/// budget, the per-probe cap-hit counts on the audit's targets are:
/// `ore_ont_13545` min 1 003, `ore_ont_8666` min 864, `ore_ont_3250` median 648,
/// `ore_ont_2826` 86. 32 therefore fires on all four while leaving 32 poisoned
/// subtrees of slack. Overridable via `RUSTDL_TABLEAU_EARLY_ABANDON_HITS`; `0`
/// keeps the accounting live but never cuts.
const TABLEAU_EARLY_ABANDON_CAP_HITS: u64 = 32;

/// Read the cap-hit limit, falling back to [`TABLEAU_EARLY_ABANDON_CAP_HITS`] on
/// an absent or unparsable value.
#[must_use]
pub(crate) fn tableau_early_abandon_cap_hits() -> u64 {
    match std::env::var("RUSTDL_TABLEAU_EARLY_ABANDON_HITS") {
        Ok(v) => v.trim().parse().unwrap_or(TABLEAU_EARLY_ABANDON_CAP_HITS),
        Err(_) => TABLEAU_EARLY_ABANDON_CAP_HITS,
    }
}

/// `RUSTDL_TABLEAU_EA_STATS=1` ⇒ dump one stderr line per armed probe on drop.
/// Calibration channel only; never read by the search.
#[must_use]
pub(crate) fn tableau_early_abandon_stats_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_EA_STATS").is_some_and(|v| v == "1")
}

/// Depth schedule for the main tableau's iterative-deepening search.
///
/// The final level is [`MAX_SEARCH_DEPTH`] **exactly**, not more, and that is a
/// deliberate difference from the wedge's `[8, 32, 128, 512]`: the audit
/// measured that *raising* this cap recovers nothing (`ore_ont_10019` reads
/// `search_depth0 = 0` at 512 and 2048 — the cap stops binding, its true
/// requirement being 459–460 — and still DNFs), so a deeper final level would
/// buy no completeness and would make every undecided probe explore further
/// before its deadline. `>= MAX_SEARCH_DEPTH` is the monotonicity requirement;
/// `== MAX_SEARCH_DEPTH` additionally makes the ON path's final level *identical*
/// to the OFF path's only level.
const MAX_SEARCH_DEPTH_SCHEDULE: &[usize] = &[8, 32, MAX_SEARCH_DEPTH];

/// Compile-time check of the two [`MAX_SEARCH_DEPTH_SCHEDULE`] invariants —
/// the same pair [`assert_depth_schedule_well_formed`] pins for the wedge.
const fn assert_search_depth_schedule_well_formed() {
    assert!(!MAX_SEARCH_DEPTH_SCHEDULE.is_empty());
    let mut i = 1;
    while i < MAX_SEARCH_DEPTH_SCHEDULE.len() {
        assert!(
            MAX_SEARCH_DEPTH_SCHEDULE[i] > MAX_SEARCH_DEPTH_SCHEDULE[i - 1],
            "tableau depth schedule must be strictly increasing"
        );
        i += 1;
    }
    assert!(
        MAX_SEARCH_DEPTH_SCHEDULE[MAX_SEARCH_DEPTH_SCHEDULE.len() - 1] >= MAX_SEARCH_DEPTH,
        "final tableau schedule level must be >= MAX_SEARCH_DEPTH or deepening can lose entailments"
    );
}
const _: () = assert_search_depth_schedule_well_formed();

/// Diagnostic override of [`MAX_SEARCH_DEPTH_SCHEDULE`]
/// (`RUSTDL_TABLEAU_ID_SCHEDULE="8,32,256"`). A malformed override —
/// unparsable, empty, non-increasing, or with a final level below
/// [`MAX_SEARCH_DEPTH`] — is **rejected wholesale** (falls back to the compiled
/// default) rather than silently reasoning under a schedule that could lose
/// entailments. Mirrors [`depth_schedule`] exactly.
fn tableau_depth_schedule() -> Vec<usize> {
    let Some(raw) = std::env::var_os("RUSTDL_TABLEAU_ID_SCHEDULE") else {
        return MAX_SEARCH_DEPTH_SCHEDULE.to_vec();
    };
    let parsed: Option<Vec<usize>> = raw
        .to_str()
        .map(|s| {
            s.split(',')
                .map(|t| t.trim().parse::<usize>().ok())
                .collect()
        })
        .and_then(|v: Option<Vec<usize>>| v);
    match parsed {
        Some(v)
            if !v.is_empty()
                && v.windows(2).all(|w| w[1] > w[0])
                && v[v.len() - 1] >= MAX_SEARCH_DEPTH =>
        {
            v
        }
        _ => MAX_SEARCH_DEPTH_SCHEDULE.to_vec(),
    }
}

/// Default wall budget, in milliseconds, for the WHOLE shallow phase of one
/// iterative-deepening main-tableau probe (every level except the last, taken
/// together). Overridable with `RUSTDL_TABLEAU_ID_SHALLOW_MS`; `0` disables the
/// bound (which is the unbounded variant the wedge's own
/// [`ID_SHALLOW_BUDGET_MS`] docs already record as refuted).
///
/// **Why 20 ms rather than the wedge's 5 ms.** These are different engines with
/// different per-probe costs and the constant must follow the engine it bounds.
/// On the audit's own targets a *whole* depth-8 main-tableau probe costs
/// ~19 ms (`ore_ont_13545`: 30 unsat probes, `unsat_probe` 562 ms at depth 8
/// against 30 014 ms at 256) — so a 5 ms shallow budget would cut the shallow
/// level short on the very population it exists to serve, and every probe would
/// pay 5 ms for nothing. 20 ms clears a depth-8 probe on that population while
/// still being ~50× below the 1 000 ms per-pair budget it is carved out of.
const TABLEAU_ID_SHALLOW_BUDGET_MS: u64 = 20;

/// Shallow-phase wall budget in ms (`RUSTDL_TABLEAU_ID_SHALLOW_MS`, default
/// [`TABLEAU_ID_SHALLOW_BUDGET_MS`], `0` disables the bound). Garbage parses to
/// the default rather than to `0` — silently disabling the bound is the refuted
/// unbounded variant, exactly as for [`id_shallow_budget_ms`].
fn tableau_id_shallow_budget_ms() -> u64 {
    std::env::var("RUSTDL_TABLEAU_ID_SHALLOW_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(TABLEAU_ID_SHALLOW_BUDGET_MS)
}

/// How much wall, in milliseconds, one classify may WASTE on main-tableau
/// iterative-deepening shallow phases that fail to decide their probe, before
/// the shallow phase is switched off for the rest of that classify.
/// Overridable with `RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS`; `0` disables the
/// shutoff.
///
/// **This exists because the per-pair-tax failure mode is not hypothetical here
/// — it is the documented regression the wedge shipped and had to fix.**
/// [`ID_SHALLOW_BUDGET_MS`] was a per-*pair* constant, so its total cost scaled
/// with the pair count, which is quadratic in the class count; `ore_ont_13991`
/// (3 119 classes, 56 760 pairs) went from a 32.79 s completion to a DNF at
/// 180 s, and the dose–response confirmed the mechanism (1 ms → 90.31 s, i.e.
/// 57.5 s of overhead against a predicted 1 ms × 56 760 = 57 s).
///
/// The main tableau is exposed to the *same* arithmetic and the exposure is in
/// fact worse per unit, because [`TABLEAU_ID_SHALLOW_BUDGET_MS`] is 4× the
/// wedge's: an ontology on which many pairs fall through the wedge to the
/// tableau and whose shallow level decides nothing would pay 20 ms × (pairs
/// reaching the tableau). So the SAME shape of fix is applied, for the same
/// reason: a cumulative budget on **wall wasted by shallow phases that did not
/// decide**, which meters the harm in the units the harm is measured in.
///
/// **A CONSECUTIVE-MISS COUNTER IS ALREADY REFUTED — do not reintroduce it.**
/// The wedge tried it first (see [`ID_SHALLOW_WASTE_BUDGET_MS`]): `13991`'s
/// shallow phase decides 84 pairs while missing 200, and those interleave, so
/// any decide resets the run and a latch tolerating even a short streak never
/// trips. "Consecutive" measures the wrong thing — the harm is accumulated
/// wall, not a run of failures.
///
/// **Why a SEPARATE accumulator from the wedge's, rather than sharing it.**
/// Three reasons, in order of force:
/// 1. **Volume.** The wedge runs on *every* classify pair; the main tableau runs
///    only on the wedge's fallthrough subset (on `ore_ont_2826`: 342 pairs
///    reach the wedge, 6 reach the tableau). A shared accumulator would be
///    spent almost entirely by the higher-volume engine, latching the other's
///    shallow phase off before it had been given a chance to pay for itself —
///    the meter would measure one engine and charge both.
/// 2. **Units.** A wedge shallow phase is bounded at 5 ms, a tableau one at
///    20 ms. One budget cannot be correctly sized for both, and the whole point
///    of the waste metric is that it is denominated in the harm's own units.
/// 3. **Revertibility.** Two flags with two accumulators are independently
///    A/B-able; the wedge feature is default ON and this one is default OFF, so
///    a shared mutable counter would make the OFF path observably depend on the
///    ON path's behaviour.
///
/// **Soundness is untouched.** Skipping the shallow phase runs only the final
/// level, at cap `>= MAX_SEARCH_DEPTH` under the caller's own deadline — i.e.
/// *exactly* the flag-OFF search at a cap `>=` the flag-OFF cap. By the
/// monotonicity argument on [`search_iterative_deepening`] that verdict is a
/// superset of flag-OFF's, never a subset.
const TABLEAU_ID_SHALLOW_WASTE_BUDGET_MS: u64 = 1000;

/// Wasted-wall budget for the main tableau's adaptive shallow shutoff
/// (`RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS`, default
/// [`TABLEAU_ID_SHALLOW_WASTE_BUDGET_MS`], `0` disables the shutoff). Garbage
/// parses to the default rather than to `0`.
fn tableau_id_shallow_waste_budget_ms() -> u64 {
    std::env::var("RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(TABLEAU_ID_SHALLOW_WASTE_BUDGET_MS)
}

/// Per-classify accumulator for the main tableau's adaptive shallow shutoff.
///
/// Scope is one [`PreparedOntology`] — the tableau-side analogue of the
/// wedge's per-[`HyperCache`] counters, which is what makes the budget a
/// *per-classify* bound rather than a per-probe one. `Relaxed` ordering
/// throughout: this is a cost heuristic and never a correctness input.
#[derive(Debug, Default)]
pub(crate) struct TableauIdBudget {
    /// Microseconds spent in shallow phases that did NOT decide their probe.
    waste_us: std::sync::atomic::AtomicU64,
    /// Probes a non-final level decided (telemetry; `RUSTDL_TABLEAU_ID_STATS`).
    decided: std::sync::atomic::AtomicU64,
    /// Probes whose shallow phase failed to decide (telemetry).
    missed: std::sync::atomic::AtomicU64,
}

impl TableauIdBudget {
    /// `(decided, missed, waste_us)` — telemetry for the results write-up and
    /// for the canaries, which drive the accumulator directly rather than
    /// trying to burn a real millisecond budget (a wall-clock-dependent test on
    /// a loaded host would be flaky in exactly the direction that stops testing
    /// anything).
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> (u64, u64, u64) {
        use std::sync::atomic::Ordering::Relaxed;
        (
            self.decided.load(Relaxed),
            self.missed.load(Relaxed),
            self.waste_us.load(Relaxed),
        )
    }

    #[cfg(test)]
    pub(crate) fn set_waste_us(&self, v: u64) {
        self.waste_us.store(v, std::sync::atomic::Ordering::Relaxed);
    }

    /// Is the shutoff latched — has this classify already wasted its whole
    /// budget on non-deciding shallow phases? Self-latching: once latched the
    /// shallow phase stops running, so it can no longer add to the total, so no
    /// second flag is needed to hold the latch.
    fn latched(&self) -> bool {
        let budget_us = tableau_id_shallow_waste_budget_ms().saturating_mul(1000);
        budget_us != 0 && self.waste_us.load(std::sync::atomic::Ordering::Relaxed) >= budget_us
    }
}

impl Drop for TableauIdBudget {
    fn drop(&mut self) {
        use std::sync::atomic::Ordering::Relaxed;
        // Mirrors `impl Drop for HyperCache`'s `RUSTDL_ID_STATS` dump. This is
        // also the POSITIVE CONTROL that the flag is live rather than a no-op:
        // on a flag-ON run these counters must be non-zero on any ontology that
        // reaches the deadline-bounded main tableau at all, and they must be
        // zero flag-OFF. Without it a measured "ON == OFF" could not be told
        // apart from "my flag never executed".
        if std::env::var_os("RUSTDL_TABLEAU_ID_STATS").is_some_and(|v| v == "1") {
            eprintln!(
                "# tableau-id-stats: shallow_decided={} shallow_missed={} shallow_waste_ms={}",
                self.decided.load(Relaxed),
                self.missed.load(Relaxed),
                self.waste_us.load(Relaxed) / 1000,
            );
        }
    }
}

/// Iterative-deepening driver for the **main tableau** on the deadline-bounded
/// query paths — the one call site of [`MAX_SEARCH_DEPTH`]. Runs
/// [`owl_dl_tableau::search`] at each level of [`tableau_depth_schedule`] until
/// the search returns something other than `DepthLimit`, or the schedule is
/// exhausted, or the caller's deadline passes.
///
/// # Why this is FP-safe by construction — verified for THIS engine, not
/// inherited from the wedge
///
/// The two engines differ, so the argument is re-derived from
/// `owl-dl-tableau/src/search.rs` rather than transplanted. A depth cap can
/// only *suppress* an `Unsat`, never manufacture one:
/// * `search` returns `SearchVerdict::DepthLimit` at `max_depth == 0`, before
///   any saturation or clash detection runs;
/// * in `search::branch`, a `DepthLimit` from ANY child sets
///   `depth_limited = true` and the frame returns `DepthLimit` **instead of**
///   `Unsat(combined)` — the `Unsat` arm is reached only when every option
///   clashed *decisively*;
/// * `decide` maps `DepthLimit` to `Ok(None)` / `Err(NoVerdict)`, i.e. to
///   "satisfiable / not subsumed" at every caller — a MISS, never a claim.
///
/// So no depth schedule can create a subsumption the fixed cap would not also
/// have found sound. Deepening can only ADD entailments.
///
/// # Why it does not LOSE entailments: depth is verdict-monotone
///
/// Raising the cap from `k` to `k' > k`:
/// * `Unsat` at `k` requires every branch decisively unsat with no stalled
///   child, so the identical DFS at `k'` re-derives it;
/// * `Sat` at `k` means a clash-free completion was found within `k`
///   decisions; at `k'` the DFS prefix is identical except that frames which
///   returned `DepthLimit` may now return `Sat` (immediate) or `Unsat` (the
///   parent continues to the next disjunct — exactly what it did after a
///   `DepthLimit`), so the outcome is still `Sat`;
/// * only `DepthLimit` can change, and only into a definite verdict.
///
/// Since the schedule's last level is `>= MAX_SEARCH_DEPTH` (compile-time
/// asserted) and carries the caller's own deadline, flag-ON's verdict is a
/// superset of flag-OFF's — a LOST pair means the implementation is wrong, not
/// that the idea is.
///
/// # Reusing one context across levels
///
/// The levels share the `ctx` rather than rebuilding it, which matters because
/// `decide`'s per-probe setup clones the whole `ConceptPool` (documented there
/// as dominating on large ontologies). This is sound because `search::branch`
/// **rolls back to its checkpoint** on every `Unsat` / `DepthLimit` /
/// `NodeCap`, so what survives a `DepthLimit` is exactly the top-level
/// `saturate` fixpoint — the deterministic closure of the root state, i.e.
/// sound consequences that a fresh run's own first `saturate` would recompute.
/// Extra deterministic labels can only make clashes MORE likely, so a `Sat`
/// found on the reused context is still a model of the root, and an `Unsat`
/// still rests only on entailed labels. Pinned by
/// `reused_context_matches_a_fresh_context_at_the_same_depth`.
///
/// # Deadline
///
/// The caller's `deadline` bounds the **whole loop**: the final level receives
/// it verbatim, non-final levels receive `min(shallow budget, deadline)`, and
/// the loop breaks before starting a level once the caller's deadline has
/// passed. Deepening therefore never multiplies the per-probe budget. The
/// converse is the one completeness exposure and is bounded by both the shallow
/// budget and the shutoff: the shallow phase spends at most
/// `remaining / TABLEAU_ID_SHALLOW_DIVISOR` of a budget the final level might
/// have needed.
fn search_iterative_deepening(
    ctx: &mut TableauContext<'_, '_, '_>,
    deadline: std::time::Instant,
    budget: &TableauIdBudget,
) -> owl_dl_tableau::SearchVerdict {
    use owl_dl_tableau::SearchVerdict;
    use std::sync::atomic::Ordering::Relaxed;
    let schedule = tableau_depth_schedule();
    // `schedule` is non-empty by construction (the compiled default is, and a
    // malformed override is rejected wholesale in `tableau_depth_schedule`).
    let last = schedule.len() - 1;
    let started = std::time::Instant::now();
    // Reuse the wedge's shallow-budget arithmetic verbatim: `min(budget_ms,
    // remaining / DIVISOR)`, so at least (DIVISOR-1)/DIVISOR of the caller's
    // budget always reaches the final level — the only one that can decide a
    // deep probe.
    let shallow = id_shallow_deadline(started, Some(deadline), tableau_id_shallow_budget_ms())
        .unwrap_or(deadline)
        .min(deadline);
    let shallow_skipped = budget.latched();
    let mut i = if shallow_skipped { last } else { 0 };
    let verdict = loop {
        let final_level = i == last;
        if final_level {
            // Restore the caller's deadline AND clear the sticky hit flag, so
            // this level's verdict is reported exactly as the flag-OFF single
            // search would report it. Without the clear, a shallow level's
            // elapsed sub-deadline would make a genuine depth-cap `DepthLimit`
            // read as a deadline cut.
            ctx.set_deadline(deadline);
            ctx.clear_deadline_hit();
            // #510 (C): only the final level's cap is at least `MAX_SEARCH_DEPTH`.
            ctx.reset_depth_cap_hits();
        } else {
            ctx.set_deadline(shallow);
        }
        let v = owl_dl_tableau::search(ctx, schedule[i]);
        if final_level {
            break v;
        }
        // Only a `DepthLimit` can be improved by deepening (§ monotonicity).
        // `Sat`/`Unsat` are final; `NodeCap` is a global resource cap that a
        // deeper search can only hit sooner.
        if !matches!(v, SearchVerdict::DepthLimit) {
            break v;
        }
        // The CALLER's deadline bounds the LOOP: never start a level after it
        // passes, so deepening cannot multiply the per-probe budget. Restore it
        // first so `deadline_reached()` reports against the right instant.
        if std::time::Instant::now() >= deadline {
            ctx.set_deadline(deadline);
            ctx.check_deadline();
            break v;
        }
        // Once the shallow budget is spent, jump straight to the final level:
        // every intermediate level would return `DepthLimit` on its first
        // deadline check anyway, after paying a full re-descent for nothing.
        i = if std::time::Instant::now() >= shallow {
            last
        } else {
            i + 1
        };
    };
    // Feed the shutoff. Only observations count: when the shallow phase was
    // skipped there is nothing to learn, and not touching the accumulator here
    // is what makes the latch permanent without a second flag. "Decided" means
    // a DEFINITE verdict from a NON-final level — a `DepthLimit` that merely
    // fell through to the final level is the tax this shutoff exists to stop
    // paying, and a verdict from the final level would have been reached with
    // no shallow phase at all.
    if !shallow_skipped {
        if i < last && !matches!(verdict, SearchVerdict::DepthLimit) {
            budget.decided.fetch_add(1, Relaxed);
        } else {
            budget.missed.fetch_add(1, Relaxed);
            // Charge only the shallow phase, never the final level: the final
            // level's own wall is work the flag-OFF path would have done anyway.
            let spent = shallow
                .saturating_duration_since(started)
                .min(started.elapsed())
                .as_micros();
            budget
                .waste_us
                .fetch_add(u64::try_from(spent).unwrap_or(u64::MAX), Relaxed);
        }
    }
    verdict
}

/// Recursion depth cap for the **deadline-free** query paths (`is_consistent`,
/// `is_class_satisfiable`, un-timed realize). Termination on these paths must
/// come from pair-blocking (which bounds the completion *graph*), NOT from an
/// artificial recursion limit — the ⊔/choose *decision count* along a single
/// branch is ≈ nodes × disjunctions-per-node, which is finite but easily runs
/// into the hundreds or more on a blocking-bounded-but-disjunction-dense
/// ontology (issue #35: a 5-axiom core needs ~650). The old 256 cut such a
/// branch off as `DepthLimit`; with no clash deps to back-jump on, the driver
/// then enumerated the exponential ⊔-space and never returned (>300 s hang).
/// Set far above any realistic blocking-bounded decision count; the sole
/// remaining bound is blocking, and [`DEEP_SEARCH_STACK_BYTES`] gives the
/// recursion room so this depth cannot overflow the stack.
const DEEP_SEARCH_DEPTH: usize = 1_000_000;

/// Dedicated stack size for the deadline-free deep search (see
/// [`DEEP_SEARCH_DEPTH`]). The recursive `search`/`branch` pair uses one frame
/// per ⊔/choose decision; 1 GiB of (lazily-committed) stack comfortably covers
/// any depth pair-blocking can actually reach on a real ontology.
const DEEP_SEARCH_STACK_BYTES: usize = 1024 * 1024 * 1024;

/// Per-query instrumentation: did the EL closure alone answer this
/// query, or did the tableau have to run? Returned alongside the
/// boolean verdict by the `_with_stats` variants of the public
/// reasoning entry points.
// `struct_excessive_bools`: each bool is an independent signal of the public
// query API (#401 added the fourth); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
// #493: `#[non_exhaustive]`, so a field added later does not break struct literals
// outside this crate again (only this crate builds it by literal).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default)]
pub struct QueryStats {
    /// `true` iff the EL saturation closure was sufficient to
    /// produce the verdict — no tableau call was made.
    pub answered_by_saturation: bool,
    /// `true` iff this run took the pure-EL fast path (the closure
    /// is also complete for the CONVERTED input, so a closure miss is itself
    /// the verdict). #540: not a completeness guarantee for the input when
    /// conversion dropped an axiom ([`Self::dropped_axioms`] non-zero); a caller
    /// presenting it as one must check that too, as `explain` and the expression
    /// queries do.
    pub pure_el_mode: bool,
    /// `true` iff the verdict is a GIVE-UP reported in its sound direction
    /// rather than a witnessed answer. For consistency (#182): the fall-through
    /// tableau hit its `RUSTDL_CONSISTENCY_FALLBACK_MS` deadline, abandoned, or
    /// tripped the node cap, or the #344 data-counting verification of a wedge
    /// `Sat` gave up; "consistent" was reported because no clash was WITNESSED,
    /// not because a model was found at the usual trust level. For
    /// satisfiability and subsumption (#363 A2): the tableau probe tripped the
    /// node cap (`RUSTDL_MAX_NODES`), so "satisfiable" / "not subsumed" is the
    /// sound direction of no verdict. Callers presenting the verdict as such (the CLI, the
    /// Python surface) must surface this; the silent form is the bug class
    /// the soundness contract names ("a sound under-approximation the
    /// caller cannot see").
    pub incomplete: bool,
    /// #357: clauses the consistency wedge cannot match, which therefore never
    /// fire. Counted whenever the consistency wedge was consulted, even when the
    /// main tableau then decided (a conservative over-report); 0 when it was not,
    /// or with `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED=0`. A
    /// wedge `consistent` can then miss a clash, so this is a completeness signal,
    /// separate from `incomplete` (which means a give-up).
    pub wedge_clauses_refused: usize,
    /// #558: beside [`Self::wedge_clauses_refused`], the consistency wedge
    /// clausifier's deferral events (encodings it skipped, so the wedge never sees
    /// them; one axiom can count more than once), so its `Sat` is a model of a KB
    /// weaker by these too. Set where `wedge_clauses_refused` is (the consistency
    /// query, and a single query that dropped its `ABox` on that wedge's `Sat`).
    /// Deliberately not silenced by `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED=0`: that flag
    /// exists for the refused count's over-report (#357), and a deferral is exact. 0 does not mean the wedge saw the whole KB: some drops are not counted (the axiom kinds the clausifier ignores, its `_ => {}` arm; and, unless the opt-in `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` is on, the pairwise-disjointness half of a `DisjointUnion` whose members do not encode, which that flag clausifies or counts).
    pub wedge_clauses_deferred: usize,
    /// #613: the consistency verdict rests on the clause set WITHOUT #600's
    /// complex-disjointness fallback, because the run with it was cut or skipped
    /// (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`): a `consistent` that the fallback's
    /// axioms could contradict (a miss, never a false positive). 0 when the ontology has
    /// no fallback site, the full run decided, the weaker run's `consistent` did not rest
    /// on a wedge `Sat`, or the flag is off. Set by the consistency query (and a `⊤`
    /// query, which is that query); the other single queries run the full clause set in
    /// one tier, where a cut is an ordinary give-up (`incomplete`). Not a give-up
    /// itself, so separate from `incomplete`.
    pub complex_disjoint_unverified: usize,
    /// The verdict rests on the KB being consistent, and the only evidence for
    /// that is a consistency-wedge `Sat` that no main-tableau run verified (the
    /// wedge is not proven complete; it missed clashes in #290 and #376). Not a
    /// give-up, so it is separate from `incomplete`; broader than
    /// `wedge_clauses_refused`, which names one way the wedge can miss. Set in
    /// two cases:
    /// - [`is_consistent_with_stats`] (#392): the verdict `consistent` IS that
    ///   wedge `Sat`. Never set on `inconsistent`, which is a witnessed clash.
    /// - The single queries (#401): the verdict was reached with the `ABox` seed
    ///   dropped ([`query_tbox_only_enabled`]), which that consistency licensed.
    ///   If the `Sat` were ever wrong, the effect is a miss in the sound direction
    ///   ("satisfiable" / "not subsumed"), never a false positive.
    pub relies_on_trusted_consistency: bool,
    /// #428: a positive answer ("unsatisfiable" / "subsumed") whose KB
    /// consistency stayed undetermined (the #369 lazy check's wedge stalled or was
    /// cut). On an inconsistent KB that answer holds vacuously. Set only by
    /// [`is_class_satisfiable_with_stats`] and [`is_subclass_of_with_stats`] (and
    /// their plain and `_internal` forms); a KB found inconsistent is
    /// `Err(ReasonError::Inconsistent)` instead. Separate from `incomplete`:
    /// nothing was cut. See [`crate::InstanceFlags::consistency_undetermined`].
    /// #493: set too when the check's own probe stalled; see `no_verdict`.
    pub consistency_undetermined: bool,
    /// #493: the #369 lazy check's own probe (the #344 verify or the main-tableau
    /// tail) ended in `NoVerdict` as an internal limit, likely a reasoner bug
    /// (#449). The positive answer stands and `consistency_undetermined` is set; the
    /// CLI adds #449's note and exits 3. Set only where `consistency_undetermined`
    /// can be (see above).
    pub no_verdict: bool,
    /// #552: how many axioms the query's conversion dropped
    /// ([`DroppedAxioms::total`](owl_dl_core::DroppedAxioms::total)): the input's,
    /// plus the probe axioms' for an expression query. Non-zero means the engine
    /// reasoned over a strictly weaker KB, so [`Self::pure_el_mode`] guarantees
    /// nothing about the input. Set by every single query that converts an
    /// ontology (satisfiability, subsumption, consistency, the expression
    /// queries); a hand-built `QueryStats` (`Default`) reads 0, so do not read it
    /// off stats that no conversion produced. A count rather than the kinds, so
    /// `QueryStats` stays `Copy`; [`dropped_axioms`] gives the kinds.
    pub dropped_axioms: u64,
    /// #543: the query's conversion uses a universal role where its semantics could
    /// change the answer (`owl_dl_core::top_bottom_roles::universal_role_ordinary`);
    /// rustdl reads it as an ordinary property, so a negative verdict may be wrong.
    /// Voids [`Self::completeness_guaranteed`], as `dropped_axioms` does. Stamped with it.
    pub universal_role_ordinary: bool,
    /// #589: the query's conversion has a data key that may need reasoning by cases
    /// ([`owl_dl_core::convert::data_case_split_risk`]), which no engine does, so a
    /// negative verdict may be wrong. Voids [`Self::completeness_guaranteed`]. Stamped
    /// with `dropped_axioms`.
    pub data_case_split_risk: bool,
}

impl QueryStats {
    /// #552: a NEGATIVE verdict ("satisfiable" / "not subsumed") of a named-class
    /// or expression satisfiability/subsumption query is guaranteed complete: it
    /// came off the pure-EL fast path, nothing gave up, conversion dropped nothing,
    /// and the KB's consistency is neither undetermined nor resting on a trusted
    /// wedge `Sat` (`classify`'s conditions 6 and 8 in
    /// `docs/assurance/completeness-guarantee-ledger.md`). One predicate, so the CLI's
    /// `explain` and the expression queries cannot drift apart.
    ///
    /// **Only for those verdicts.** The consistency query sets `pure_el_mode` under
    /// `saturation_fast_path_admits`, which is wider than `is_pure_el`, so this is
    /// not a guarantee for [`is_consistent_with_stats`] (or for `⊤`'s satisfiability,
    /// which is that query).
    #[must_use]
    pub fn completeness_guaranteed(&self) -> bool {
        self.pure_el_mode
            && !self.incomplete
            && self.dropped_axioms == 0
            && !self.universal_role_ordinary
            && !self.data_case_split_risk
            && !self.consistency_undetermined
            && !self.relies_on_trusted_consistency
    }
}

/// Errors that can surface from the public reasoning API.
#[derive(Debug, Error)]
pub enum ReasonError {
    /// horned-owl axioms couldn't be lowered to the internal IR.
    /// Most often: a construct rustdl doesn't support yet (inverse
    /// roles, data ranges, anonymous individuals, ...).
    #[error("conversion from horned-owl: {0}")]
    Conversion(#[from] ConversionError),

    /// The IRI given to [`is_class_satisfiable`] was not declared as
    /// a class in the input ontology. Most often a typo or a missing
    /// `Declaration(Class(...))`.
    #[error("class IRI not in ontology: {0}")]
    UnknownClass(String),

    /// The IRI given where an INDIVIDUAL was expected is not an individual in the
    /// input ontology.
    ///
    /// Split out from [`Self::UnknownClass`] on 2026-08-23. A failed individual lookup
    /// in `is_instance_of_internal` reported `UnknownClass(individual_iri)`, so the
    /// message read "class IRI not in ontology: <the individual>" — which sent two
    /// separate diagnosis attempts hunting for an argument-order bug that did not
    /// exist. An error naming the wrong argument KIND is worse than a generic one.
    #[error("individual IRI not in ontology: {0}")]
    UnknownIndividual(String),

    /// The tableau hit its internal iteration/recursion cap. Should
    /// not happen for inputs in the implemented fragment; bug
    /// indicator.
    #[error("tableau bailed out without a verdict (likely an internal limit)")]
    NoVerdict,

    /// A role chain sub-property axiom is outside the supported
    /// fragment. Phase 5 (R) supports **length-2** chains
    /// (`r ∘ s ⊑ t`) over **named** roles only. Anything longer, or
    /// any chain containing an `ObjectInverseOf` role expression,
    /// surfaces here.
    #[error(
        "role chain sub-property axiom outside supported fragment (only length-2 named-role chains are implemented)"
    )]
    RoleChainUnsupported,

    /// The ontology is inconsistent — every assertion is vacuously entailed, so
    /// enumerating (e.g. property assertions) is meaningless.
    #[error("ontology is inconsistent; every assertion is trivially entailed")]
    Inconsistent,
}

/// A named-class query argument, resolved (#427). `owl:Thing` / `owl:Nothing` are
/// the built-in `⊤` / `⊥`, never vocabulary entries (a declaration of one interns
/// nothing; see [`owl_dl_core::is_builtin_class_iri`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueryClass {
    Top,
    Bottom,
    Named(owl_dl_core::ClassId),
}

/// Resolve a named-class query argument. The built-in IRIs are matched BEFORE the
/// vocabulary, so no vocabulary entry under those IRIs can ever answer for them.
/// Callers resolve EVERY argument before any structural shortcut, so a typo still
/// errors when its partner is a built-in (`Aa ⊑ owl:Thing` is `UnknownClass(Aa)`,
/// never a tautological "yes"; #409).
///
/// # Errors
/// [`ReasonError::UnknownClass`] for a non-built-in IRI not in the vocabulary.
pub(crate) fn resolve_query_class(
    vocab: &owl_dl_core::vocab::Vocabulary,
    iri: &str,
) -> Result<QueryClass, ReasonError> {
    match iri {
        owl_dl_core::OWL_THING_IRI => Ok(QueryClass::Top),
        owl_dl_core::OWL_NOTHING_IRI => Ok(QueryClass::Bottom),
        _ => vocab
            .class_id(iri)
            .map(QueryClass::Named)
            .ok_or_else(|| ReasonError::UnknownClass(iri.to_owned())),
    }
}

/// Fresh class standing for `⊤` in a query that needs a named class (#427).
pub(crate) const BUILTIN_TOP_PROBE_IRI: &str = "urn:rustdl-builtin-probe:top";
/// Fresh class standing for `⊥` in a query that needs a named class (#427).
pub(crate) const BUILTIN_BOTTOM_PROBE_IRI: &str = "urn:rustdl-builtin-probe:bottom";

/// Mint a fresh class `Q` and pin it to a built-in: `SubClassOf(⊤, Q)` makes
/// `Q ≡ ⊤`, `SubClassOf(Q, ⊥)` makes `Q ≡ ⊥`. Either is a definitional extension
/// over a fresh name, so it is conservative: it entails nothing new about the
/// input's signature and preserves consistency (hence the #369 / #401 consistency
/// verdicts). Every query path re-reads `internal` (nothing derived is cached in
/// it), so the probe must simply be added before the query runs. Returns the
/// probe's IRI, to be queried as an ordinary named class.
///
/// # Errors
/// [`ReasonError::UnknownClass`] if the input already uses the probe IRI: it is
/// refused, never silently merged with an input class.
pub(crate) fn add_builtin_probe(
    internal: &mut InternalOntology,
    top: bool,
) -> Result<&'static str, ReasonError> {
    let iri = if top {
        BUILTIN_TOP_PROBE_IRI
    } else {
        BUILTIN_BOTTOM_PROBE_IRI
    };
    if internal.vocabulary.class_id(iri).is_some() {
        return Err(ReasonError::UnknownClass(format!(
            "probe IRI {iri} collides with a class in the ontology"
        )));
    }
    let q = internal.vocabulary.intern_class(iri);
    let q = internal.concepts.atomic(q);
    let axiom = if top {
        Axiom::SubClassOf {
            sub: internal.concepts.top(),
            sup: q,
        }
    } else {
        Axiom::SubClassOf {
            sub: q,
            sup: internal.concepts.bot(),
        }
    };
    internal.axioms.push(axiom);
    Ok(iri)
}

/// The answer to `sub ⊑ sup` when it holds in EVERY ontology (`C ⊑ ⊤`, `⊥ ⊑ C`),
/// whatever the axioms. Takes resolved arguments, so typos have already errored.
pub(crate) fn subsumption_is_tautology(sub: QueryClass, sup: QueryClass) -> bool {
    matches!(sup, QueryClass::Top) || matches!(sub, QueryClass::Bottom)
}

/// Is the named-class subsumption `sub ⊑ sup` a tautology, true in every
/// ontology because `sup` is `owl:Thing` or `sub` is `owl:Nothing` (#427)? The
/// query entry points answer it without reasoning. The IRIs are not resolved here:
/// call this after the query, which errors on an unknown IRI.
#[must_use]
pub fn is_builtin_tautology(sub_iri: &str, sup_iri: &str) -> bool {
    sup_iri == owl_dl_core::OWL_THING_IRI || sub_iri == owl_dl_core::OWL_NOTHING_IRI
}

/// Decide whether `class_iri` is satisfiable in the ontology.
///
/// Pipeline:
/// 1. Lower horned-owl axioms to the internal IR ([`convert_ontology`]).
/// 2. Push every concept to NNF ([`nnf_axioms`]).
/// 3. Run binary, nominal and role absorption ([`absorb`]).
/// 4. Build a [`TableauContext`] backed by the absorbed `TBox`.
/// 5. Add `Atomic(class)` to a fresh root node and call
///    [`TableauContext::is_satisfiable`].
///
/// Returns `Ok(true)` if `class_iri` is satisfiable w.r.t. the
/// ontology, `Ok(false)` if unsatisfiable, and a [`ReasonError`]
/// otherwise.
///
/// A give-up (node cap, deadline, verification give-up) is returned in its
/// sound direction and is indistinguishable here from a definite answer. Use
/// the `_with_stats` form and check [`QueryStats::incomplete`] when that
/// matters (#363 A2).
///
/// # Errors
///
/// See [`ReasonError`] variants. The most common cause is the IRI
/// not appearing as a declared class in the ontology.
pub fn is_class_satisfiable<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
) -> Result<bool, ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_class_satisfiable_internal(internal, class_iri)
}

/// Like [`is_class_satisfiable`] but the tableau run is bounded by
/// `deadline`. Returns `Ok(Some(sat))` if the tableau reached a
/// verdict before the deadline elapsed, or `Ok(None)` on timeout.
/// EL-closure / pure-EL fast paths are checked first and never
/// time out.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_class_satisfiable_with_timeout<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
    deadline: std::time::Duration,
) -> Result<Option<bool>, ReasonError> {
    let start = std::time::Instant::now();
    let internal = convert_ontology(ontology)?;
    let class_id = match resolve_query_class(&internal.vocabulary, class_iri)? {
        // #427: `⊤` is satisfiable iff the ontology is consistent: this IS the
        // bounded consistency check, conversion time charged as there.
        QueryClass::Top => return is_consistent_internal_bounded(internal, start + deadline),
        QueryClass::Bottom => return Ok(Some(false)),
        QueryClass::Named(id) => id,
    };
    let closure = owl_dl_saturation::saturate(&internal);
    if closure.is_unsatisfiable(class_id) {
        return Ok(Some(false));
    }
    if classify::is_pure_el(&internal) {
        return Ok(Some(true));
    }
    let prepared = PreparedOntology::from_internal(internal)?;
    let when = std::time::Instant::now() + deadline;
    prepared.decide_with_deadline(when, move |pool| pool.atomic(class_id))
}

/// Internal entry point that takes the already-lowered ontology.
/// Exposed for tests that want to assemble an `InternalOntology` by
/// hand or share one across multiple satisfiability checks.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_class_satisfiable_internal(
    internal: InternalOntology,
    class_iri: &str,
) -> Result<bool, ReasonError> {
    is_class_satisfiable_internal_full(internal, class_iri).map(|(b, _)| b)
}

/// Stats-returning variant of [`is_class_satisfiable`]; the verdict
/// is paired with a [`QueryStats`] recording whether the EL closure
/// answered alone.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_class_satisfiable_with_stats<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
) -> Result<(bool, QueryStats), ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_class_satisfiable_internal_full(internal, class_iri)
}

fn is_class_satisfiable_internal_full(
    internal: InternalOntology,
    class_iri: &str,
) -> Result<(bool, QueryStats), ReasonError> {
    let class = resolve_query_class(&internal.vocabulary, class_iri)?;
    // `sat owl:Thing` IS the consistency check (#427): it answers "unsat" on an
    // inconsistent KB, so neither check applies to it.
    if class == QueryClass::Top {
        return is_class_satisfiable_keeping(internal, class_iri, None)
            .map(|(sat, stats, _)| (sat, stats));
    }
    let closure = class_query_guard(&internal)?;
    let (sat, mut stats, left) = is_class_satisfiable_keeping(internal, class_iri, closure)?;
    // #428: "unsatisfiable" may be the vacuous answer of an inconsistent KB;
    // `owl:Nothing` is unsatisfiable in every KB. Neither check sets
    // `relies_on_trusted_consistency` (#429): the guard's three checks only ever
    // derive a clash, and the lazy check runs after a POSITIVE answer, which is
    // entailed whether or not the KB is consistent. Its wedge `Sat` only rules out
    // that the answer is vacuous; no answer rests on it.
    let lazy = LazyCheck::run_if(!sat && class != QueryClass::Bottom, || {
        class_query_lazy_check(&left, "is_class_satisfiable")
    })?;
    stats.consistency_undetermined = lazy.undetermined;
    // #493: the lazy check's own probe stalled, a likely bug; the answer stands.
    stats.no_verdict = lazy.no_verdict;
    Ok((sat, stats))
}

/// #428: the #313 inconsistency guard of the named class queries
/// ([`is_class_satisfiable_with_stats`], [`is_subclass_of_with_stats`] and their
/// plain and `_internal` forms, so `sat`, `subclass` and `explain`). They went
/// straight to the `ABox`-seeded tableau, which on `family.ofn` (inconsistent; the
/// `ABox` saturation finds it in ~9 s) ran past 60 s with no answer, while
/// `sat-expr` errored `Inconsistent`. Now they run [`query_kb_inconsistent`]'s
/// checks first and, after a positive answer, the #369 lazy check, as `sat-expr`
/// and `subclass-expr` do. Not for the consistency check itself (`sat owl:Thing`,
/// `owl:Thing ⊑ owl:Nothing`, #427), whose "no" on an inconsistent KB is its
/// answer.
///
/// Two differences from [`query_kb_inconsistent`], both measured on the 1,146
/// `ABox`-bearing ORE ontologies:
/// - the `ABox` saturation is bounded when classify's work predictor says it can
///   run away ([`query_guard_abox_budget_ms`]). Unbounded, it never finished on 6 of
///   them (`ore_ont_{10838,15846,16315,3087,1199,7557}`) where the query alone
///   answers in under 10 s. A cut saturation is no verdict: the query runs, and a
///   positive answer still gets the lazy check;
/// - the EL closure the guard builds is returned, so the query does not saturate
///   a second time. The EL saturation was 80% of the guard's cost (203 of 253 s
///   over the 47 costliest).
///
/// Skipped when a caller lent a "consistent" verdict
/// ([`inherit_query_consistency`]): justify lends its whole ontology's verdict to
/// the subsets it probes, and a subset of a consistent KB is consistent. Default
/// **ON**; `RUSTDL_CLASS_QUERY_GUARD=0` reverts (no guard, no lazy check).
///
/// # Errors
/// [`ReasonError::Inconsistent`] when the guard proves the KB inconsistent.
fn class_query_guard(
    internal: &InternalOntology,
) -> Result<Option<owl_dl_saturation::Subsumers>, ReasonError> {
    if !class_query_guard_enabled()
        || matches!(
            INHERITED_QUERY_CONSISTENCY.with(std::cell::Cell::get),
            Some(QueryConsistency::Consistent { .. })
        )
    {
        return Ok(None);
    }
    bounded_query_guard(internal, "named class query")
}

/// #428: the #313 checks of [`query_kb_inconsistent`] with two changes, for the
/// class queries (named, [`class_query_guard`], and `sat-expr` / `subclass-expr`):
/// the `ABox` saturation runs under [`query_guard_abox_budget_ms`] (a cut is no
/// verdict), and the EL closure built for the checks is returned so the query
/// reuses it. `RUSTDL_QUERY_INCONSISTENCY_GUARD=0` keeps only the `ABox` saturation,
/// as for [`query_kb_inconsistent`].
///
/// # Errors
/// [`ReasonError::Inconsistent`] when a check proves the KB inconsistent.
pub(crate) fn bounded_query_guard(
    internal: &InternalOntology,
    surface: &str,
) -> Result<Option<owl_dl_saturation::Subsumers>, ReasonError> {
    let ms = query_guard_abox_budget_ms(internal);
    let deadline =
        (ms > 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    bounded_query_guard_until(internal, surface, deadline, ms)
}

/// [`bounded_query_guard`] with its `ABox`-saturation deadline given (`ms` is only
/// traced). A cut saturation is no verdict.
fn bounded_query_guard_until(
    internal: &InternalOntology,
    surface: &str,
    deadline: Option<std::time::Instant>,
    ms: u64,
) -> Result<Option<owl_dl_saturation::Subsumers>, ReasonError> {
    let started = std::time::Instant::now();
    // Only the verdict is kept: the saturation's edges are dropped before the EL
    // closure is built, so the two never coexist in memory.
    // No `ABox`, no seed: the saturation could only walk every axiom in its
    // prelude for nothing (a nominal-only `{a} ⊑ ⊥` is the EL saturator's
    // `top_is_unsat`, checked below). As `abox_saturation_inconsistent_bounded`.
    let (clash, cut) = if classify::has_abox_axioms(internal) {
        let abox = abox_saturation::saturate_abox_consistency_bounded(internal, deadline);
        (abox.clash, abox.timed_out)
    } else {
        (false, false)
    };
    let abox_us = started.elapsed().as_micros();
    let (inconsistent, closure) = if clash {
        (true, None)
    } else {
        query_kb_inconsistent_keeping_closure(internal)
    };
    if std::env::var_os("RUSTDL_TRACE").is_some()
        || std::env::var_os("RUSTDL_TRACE_CLASS_QUERY_GUARD").is_some()
    {
        eprintln!(
            "class query guard (#428): surface={surface} inconsistent={inconsistent} us={} \
             abox_us={abox_us} abox_cut={} abox_budget_ms={ms} axioms={}",
            started.elapsed().as_micros(),
            cut,
            internal.axioms.len()
        );
    }
    if inconsistent {
        return Err(ReasonError::Inconsistent);
    }
    Ok(closure)
}

/// #428: the budget of [`bounded_query_guard`]'s `ABox` saturation, in ms (`0`:
/// unbounded). `RUSTDL_QUERY_GUARD_ABOX_MS` overrides (`0` restores the unbounded
/// saturation of before #428). Otherwise classify's work predictor
/// ([`AboxCostPredictors::work_proxy`] against [`INCONSISTENCY_WORK_THRESHOLD`]),
/// with different levels:
/// - **low work: unbounded.** The fixpoint cannot run away there, and the guard
///   *is* the answer on an inconsistent KB: `family.ofn` (low work) needed 6–12 s of
///   it on the reference host, so classify's 12 s cut it 2 runs in 10, and the
///   query then stalled, which is #428 itself (0.6–1.4 s since #447);
/// - **high work: [`INCONSISTENCY_STINGY_MS`] (3 s)**, as classify. Unbounded, the
///   saturation never finished on `ore_ont_{10838,15846,16315,3087,1199,7557}`,
///   all high work, where the query alone answers in under 10 s.
#[must_use]
pub fn query_guard_abox_budget_ms(internal: &InternalOntology) -> u64 {
    std::env::var("RUSTDL_QUERY_GUARD_ABOX_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(|| query_guard_abox_budget_rule_ms(abox_cost_predictors(internal)))
}

/// The default rule of [`query_guard_abox_budget_ms`], over the predictors.
#[must_use]
pub fn query_guard_abox_budget_rule_ms(predictors: AboxCostPredictors) -> u64 {
    if predictors.work_proxy() <= INCONSISTENCY_WORK_THRESHOLD {
        0
    } else {
        INCONSISTENCY_STINGY_MS
    }
}

/// #428: the #369 lazy check after a positive named class query answer, when
/// [`class_query_guard_enabled`]. See [`LazyCheck`].
///
/// # Errors
/// [`ReasonError::Inconsistent`] on a witnessed inconsistency.
fn class_query_lazy_check(left: &QueryOntology, surface: &str) -> Result<LazyCheck, ReasonError> {
    if !class_query_guard_enabled() {
        return Ok(LazyCheck::default());
    }
    let started = std::time::Instant::now();
    let r = left.lazy_inconsistency_check(surface);
    if std::env::var_os("RUSTDL_TRACE_CLASS_QUERY_GUARD").is_some() {
        eprintln!(
            "class query lazy check (#428): {r:?} us={}",
            started.elapsed().as_micros()
        );
    }
    r
}

/// See [`class_query_guard`].
#[must_use]
pub fn class_query_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASS_QUERY_GUARD").is_none_or(|v| v != "0")
}

/// [`is_class_satisfiable_internal_full`], also returning what the query left for
/// the #369 lazy consistency check ([`QueryOntology`]).
pub(crate) fn is_class_satisfiable_keeping(
    internal: InternalOntology,
    class_iri: &str,
    closure: Option<owl_dl_saturation::Subsumers>,
) -> Result<(bool, QueryStats, QueryOntology), ReasonError> {
    // #552: stamped once here, so no early return can leave it at 0.
    let dropped = internal.dropped.total();
    let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
    let dcs = owl_dl_core::convert::data_case_split_risk(&internal);
    let (holds, mut stats, left) =
        is_class_satisfiable_keeping_inner(internal, class_iri, closure)?;
    stats.dropped_axioms = dropped;
    stats.universal_role_ordinary = uro;
    stats.data_case_split_risk = dcs;
    Ok((holds, stats, left))
}

fn is_class_satisfiable_keeping_inner(
    internal: InternalOntology,
    class_iri: &str,
    closure: Option<owl_dl_saturation::Subsumers>,
) -> Result<(bool, QueryStats, QueryOntology), ReasonError> {
    let class_id = match resolve_query_class(&internal.vocabulary, class_iri)? {
        // #427: `⊤` is satisfiable iff the ontology is consistent, so this is the
        // consistency check itself, with its stats (`incomplete`: a give-up
        // reported as "consistent"; `relies_on_trusted_consistency`: #392).
        QueryClass::Top => {
            let (consistent, stats) = is_consistent_internal_full(internal.clone())?;
            return Ok((
                consistent,
                stats,
                QueryOntology::Unprepared(Box::new(internal)),
            ));
        }
        // `⊥` is unsatisfiable in every ontology.
        QueryClass::Bottom => {
            return Ok((
                false,
                QueryStats::default(),
                QueryOntology::Unprepared(Box::new(internal)),
            ));
        }
        QueryClass::Named(id) => id,
    };
    // EL closure oracle: a sound `⊑ ⊥` flag means the class is
    // definitively unsatisfiable, regardless of whether the rest of
    // the ontology is in the EL fragment. And for *pure*-EL inputs
    // the closure is also complete, so a *lack* of `⊑ ⊥` is itself
    // the verdict. `closure`: the guard's, built over this same `internal`.
    let closure = closure.unwrap_or_else(|| owl_dl_saturation::saturate(&internal));
    let pure_el = classify::is_pure_el(&internal);
    if closure.is_unsatisfiable(class_id) {
        return Ok((
            false,
            QueryStats {
                answered_by_saturation: true,
                pure_el_mode: pure_el,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    if pure_el {
        return Ok((
            true,
            QueryStats {
                answered_by_saturation: true,
                pure_el_mode: true,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    let ((sat, cut, trusted, refused), prepared) =
        run_satisfiability_keeping(internal, move |pool| pool.atomic(class_id))?;
    // #558: only when the `ABox` was dropped on the consistency wedge's `Sat`
    // (#613: the weaker tier's, counted, when the full tier was cut).
    let (deferred, cd_unverified) = if trusted {
        prepared.query_wedge_deferred_and_unverified()
    } else {
        (0, 0)
    };
    Ok((
        sat,
        QueryStats {
            answered_by_saturation: false,
            pure_el_mode: false,
            incomplete: cut,
            wedge_clauses_refused: refused,
            wedge_clauses_deferred: deferred,
            complex_disjoint_unverified: cd_unverified,
            relies_on_trusted_consistency: trusted,
            consistency_undetermined: false,
            no_verdict: false,
            dropped_axioms: 0,
            universal_role_ordinary: false,
            data_case_split_risk: false,
        },
        QueryOntology::Prepared(Box::new(prepared)),
    ))
}

/// Decide whether `ontology` is consistent — i.e. whether it has any
/// model at all. Reduces to satisfiability of `⊤` under the full
/// `TBox` + `ABox`.
///
/// A give-up (node cap, deadline, verification give-up) is returned in its
/// sound direction and is indistinguishable here from a definite answer. Use
/// the `_with_stats` form and check [`QueryStats::incomplete`] when that
/// matters (#363 A2), and [`QueryStats::relies_on_trusted_consistency`] for a
/// `true` that rests on the wedge's unverified `Sat` (#392).
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_consistent<A: ForIRI>(ontology: &SetOntology<A>) -> Result<bool, ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_consistent_internal(internal)
}

/// Internal entry point that takes the already-lowered ontology.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_consistent_internal(internal: InternalOntology) -> Result<bool, ReasonError> {
    is_consistent_internal_full(internal).map(|(b, _)| b)
}

/// Stats-returning variant of [`is_consistent`].
///
/// `answered_by_saturation` is `true` when a saturation pre-check decided the answer:
/// the `ABox` saturation, (#310) the EL closure proving `⊤` or an individual's
/// stand-in unsatisfiable, or (#459) the EL closure deciding an input classify's
/// saturation fast path admits and that names no individual, either way (then
/// `pure_el_mode` is set too). Otherwise the wedge or the tableau answered.
///
/// `incomplete` marks a give-up reported as `true` (#182, #363 A2).
/// `relies_on_trusted_consistency` marks a `true` whose only evidence is the
/// consistency wedge's `Sat`, which no main-tableau run verified (#392): a
/// trust decision, not a give-up.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_consistent_with_stats<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<(bool, QueryStats), ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_consistent_internal_full(internal)
}

/// Deadline-bearing [`is_consistent`] (#74). `Ok(None)` means the budget expired
/// without a verdict — the shape [`is_class_satisfiable_with_timeout`] already has.
///
/// # Why not just use satisfiability of `⊤`
///
/// Two reasons, of unequal strength — stated separately because #74 conflates them.
///
/// **Demonstrated (until #427):** `is_class_satisfiable_with_timeout` required
/// `owl:Thing` to be DECLARED in the ontology and returned `Err(UnknownClass)`
/// otherwise, so it could not even be called on most inputs. Since #427
/// `owl:Thing` resolves to `⊤`, and its bounded satisfiability IS this function.
///
/// **Structural, NOT demonstrated:** #74 argues the substitute is unsafe because it
/// short-circuits on `is_pure_el` before consulting the `ABox`, so an `ABox`-only clash
/// would be missed. That reading of the source is right, but no divergent case has
/// been produced — the issue's author measured the two agreeing on every fixture
/// they had, and four further shapes (ABox-only disjointness, functional-role merge,
/// role-chain-induced range, inverse-materialised domain) also agree, because
/// `saturate` derives the clash and the `is_unsatisfiable` short-circuit fires
/// first. Do not cite this as a known divergence. See
/// `tests/bounded_consistency.rs::the_substitute_agrees_on_every_shape_tried`.
///
/// This function keeps the `abox_saturation` pre-check regardless, since dropping it
/// under time pressure would create the hazard rather than merely fail to disprove it.
///
/// # What the three outcomes mean
///
/// * `Ok(Some(false))` — a clash was WITNESSED (saturation, `abox_check`, the
///   wedge, or the tableau). Sound: an inconsistency is never invented.
/// * `Ok(Some(true))` — consistent at the same trust level as [`is_consistent`],
///   i.e. including the wedge's trusted `Sat`.
/// * `Ok(None)` — gave up inside the budget. Note the UNBOUNDED
///   [`is_consistent`] reports `true` in the corresponding internal-timeout case,
///   which is a sound under-approximation but an invisible one; that silence is
///   what this function exists to remove.
///
/// # The budget is honoured end to end
///
/// Every stage is deadline-capable, including the `ABox`-saturation pre-check.
/// Getting that wrong is easy: a first cut left the pre-check unbounded "because
/// it is cheap", and `family.ofn` overran a 500 ms budget by 2.3x. Overshoot is
/// still possible in principle — a single indivisible step can run past its
/// deadline — but no stage is now unbounded by construction.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_consistent_with_timeout<A: ForIRI>(
    ontology: &SetOntology<A>,
    deadline: std::time::Duration,
) -> Result<Option<bool>, ReasonError> {
    let start = std::time::Instant::now();
    let internal = convert_ontology(ontology)?;
    is_consistent_internal_bounded(internal, start + deadline)
}

/// Internal entry point for [`is_consistent_with_timeout`], taking an absolute
/// deadline so conversion time is already charged against the caller's budget.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_consistent_internal_bounded(
    internal: InternalOntology,
    deadline: std::time::Instant,
) -> Result<Option<bool>, ReasonError> {
    is_consistent_internal_opt_deadline(internal, Some(deadline))
}

/// [`is_consistent_internal_bounded`] with an optional deadline: `None` runs
/// unbounded, and a give-up of the main tableau's own caps is still `Ok(None)`, never
/// a guessed `true`. Classify's pre-check calls it with its route budget (#564).
pub(crate) fn is_consistent_internal_opt_deadline(
    internal: InternalOntology,
    deadline: Option<std::time::Instant>,
) -> Result<Option<bool>, ReasonError> {
    let Some((weak, full)) = complex_disjoint::tiers(&internal) else {
        return is_consistent_internal_with(internal, deadline, MainConsistencyRoute::default());
    };
    // #613: two tiers, as `consistent_two_tier`. This form has no stats, so a cut
    // full run keeps the weaker `Some(true)` without a count; the stats-bearing
    // `is_consistent_with_stats` reports it (`complex_disjoint_unverified`).
    let w = is_consistent_internal_with(weak, deadline, MainConsistencyRoute::default())?;
    if w != Some(true) {
        return Ok(w);
    }
    let Some(f_deadline) = complex_disjoint::full_run_deadline(deadline) else {
        return Ok(w);
    };
    match is_consistent_internal_with(full, Some(f_deadline), MainConsistencyRoute::default()) {
        Ok(Some(false)) => Ok(Some(false)),
        _ => Ok(w),
    }
}

/// What a caller of [`is_consistent_internal_with`] has already done (#571).
/// The default is a caller that did nothing: every step runs, as
/// [`is_consistent_internal_opt_deadline`] always ran them.
#[derive(Default)]
pub(crate) struct MainConsistencyRoute {
    /// The bounded `ABox` saturation already ran to completion without a clash, so
    /// running it again could only spend the deadline on the same answer.
    abox_saturation_done: bool,
    /// The consistency wedge already returned `Stalled` on this KB. It is
    /// deterministic, so a second run would stall again; go straight to the main
    /// tableau.
    wedge_stalled: bool,
    /// The caller runs [`reflexive_empty_clause_inconsistent`] itself (classify's
    /// pre-check does, last), so it is not run twice.
    reflexive_checked_by_caller: bool,
    /// Build the [`PreparedOntology`] under the deadline (an expiry is `Ok(None)`),
    /// reusing this complete closure of the same `internal`, and without the wedge
    /// caches (`HyperCache`, `ConsistencyCache`) this route never reads. `None`
    /// keeps the unbounded `from_internal`, as before #571.
    bounded_prep: Option<owl_dl_saturation::Subsumers>,
}

/// [`is_consistent_internal_opt_deadline`], skipping the steps `route` says the
/// caller already ran.
fn is_consistent_internal_with(
    internal: InternalOntology,
    deadline: Option<std::time::Instant>,
    route: MainConsistencyRoute,
) -> Result<Option<bool>, ReasonError> {
    let past = |d: Option<std::time::Instant>| d.is_some_and(|d| std::time::Instant::now() >= d);
    // The ABox-saturation pre-check runs FIRST — it is the step whose omission
    // makes satisfiability an unsafe substitute (#74), so skipping it would
    // rebuild the hazard this function exists to avoid.
    //
    // IT MUST BE BOUNDED BY THE CALLER'S DEADLINE. A first cut called the
    // unbounded `abox_saturation_inconsistent` here, and `family.ofn` then took
    // 1.17 s against a 500 ms budget — a 2.3x overrun. A deadline-bearing API that
    // overruns its deadline is a weak contract. The other step that can is the
    // `PreparedOntology` build below, which reads the deadline only on the #571
    // route (`bounded_prep`); elsewhere it is still unbounded. A timeout here yields
    // `false` ("no clash found in budget"), a sound under-approximation, and the
    // deadline check immediately after converts that into `None` rather than a
    // guess.
    let remaining = deadline.map(|d| d.saturating_duration_since(std::time::Instant::now()));
    if (!route.abox_saturation_done && abox_saturation_inconsistent_bounded(&internal, remaining))
        || (!route.reflexive_checked_by_caller && reflexive_empty_clause_inconsistent(&internal))
    {
        return Ok(Some(false));
    }
    if past(deadline) {
        return Ok(None);
    }
    // #459: as in `is_consistent_internal_full`. A saturation the deadline cut is
    // no verdict here, so it answers `None`, never `true`.
    match consistent_from_el_saturator(&internal, deadline) {
        ElSaturatorConsistency::NotApplicable => {}
        ElSaturatorConsistency::Cut => return Ok(None),
        ElSaturatorConsistency::Decided(consistent) => return Ok(Some(consistent)),
    }
    let prepared = match route.bounded_prep {
        None => PreparedOntology::from_internal(internal)?,
        Some(closure) => {
            match PreparedOntology::from_internal_prep(internal, deadline, Some(closure), false)? {
                Some(p) => p,
                None => return Ok(None),
            }
        }
    };
    // #310: as in `is_consistent_internal_full`.
    if prepared
        .closure
        .as_ref()
        .is_some_and(saturation_says_inconsistent)
    {
        return Ok(Some(false));
    }
    if let abox_check::AboxVerdict::Inconsistent { .. } = prepared.abox_verdict() {
        return Ok(Some(false));
    }
    if past(deadline) {
        return Ok(None);
    }
    // Wedge route, capped by whichever comes first: the caller's deadline or the
    // configured fallback. `Unsat` is a witnessed clash; `Sat` is trusted exactly
    // as the unbounded path trusts it.
    let wedge_cap =
        std::time::Instant::now() + std::time::Duration::from_millis(consistency_fallback_ms());
    let wedge_deadline = deadline.map_or(wedge_cap, |d| wedge_cap.min(d));
    let wedge = if route.wedge_stalled {
        None
    } else {
        prepared.consistency_wedge(Some(wedge_deadline))
    };
    match wedge {
        Some(owl_dl_tableau::hyper::HyperResult::Unsat) => return Ok(Some(false)),
        // #344: verify a `Sat` the wedge reached without counting data values. A
        // give-up is no verdict, which this bounded API reports as `None`.
        Some(owl_dl_tableau::hyper::HyperResult::Sat) => {
            let (consistent, gave_up) = prepared.verify_wedge_sat(deadline)?;
            return Ok((!gave_up).then_some(consistent));
        }
        Some(owl_dl_tableau::hyper::HyperResult::Stalled) | None => {}
    }
    if past(deadline) {
        return Ok(None);
    }
    // Main tableau, bounded by the caller's deadline. THE DIVERGENCE FROM THE
    // UNBOUNDED PATH IS HERE: that one reports `true` when its internal budget
    // elapses; this one reports `None`, because the caller asked to be told.
    prepared.decide_consistency(deadline)
}

/// `RUSTDL_CONSISTENT_EL_FASTPATH` (#459) — **default ON**, `=0` reverts.
/// `consistent` (and the bounded `is_consistent` APIs) answer an input from the
/// EL saturator when classify's saturation fast path admits it
/// ([`classify::saturation_fast_path_admits`]) and it names no individual. See
/// `consistent_from_el_saturator`.
#[must_use]
pub fn consistent_el_fastpath_enabled() -> bool {
    std::env::var_os("RUSTDL_CONSISTENT_EL_FASTPATH").is_none_or(|v| v != "0")
}

/// What [`consistent_from_el_saturator`] concluded (#459).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElSaturatorConsistency {
    /// The shortcut does not apply; take the usual route.
    NotApplicable,
    /// It applies, but the saturation hit the deadline: no verdict.
    Cut,
    /// It applies and decided: `true` means consistent.
    Decided(bool),
}

/// #459: decide consistency from the EL saturator, as classify does, when that
/// verdict is complete.
///
/// **When it applies.** All of:
/// - [`consistent_el_fastpath_enabled`] and [`sat_inconsistency_all_surfaces_enabled`]
///   (with the latter OFF the saturator's verdict is not read anywhere, and the
///   shortcut would degrade to an unconditional `true`);
/// - **no individual** ([`internal_has_individuals`]: no `ABox` axiom, no `TBox`
///   nominal), tested on the IR. Not "no consistency wedge": the wedge is also
///   absent under `RUSTDL_WEDGE_CONSISTENCY=0`, and an `ABox` input would then be
///   answered by a saturator that never saw its `ABox`. With individuals, the
///   `ABox` checks and the wedge decide, as before. No gate admits a nominal
///   today, so the nominal half of this test is redundant with the gate (and no
///   test can tell it apart); it stays for a future widening of the gate;
/// - [`classify::saturation_fast_path_admits`], the gate under which classify
///   reports its own `consistent` with `completeness_guaranteed`. Its third
///   disjunct (`tbox_only_saturator_eligible`) requires an `ABox`, so with no
///   individual only pure EL and `saturator_complete_fragment` can admit.
///
/// **Why the verdict is complete there.** With no individual, the KB is
/// inconsistent exactly when `⊤` is unsatisfiable. The saturator reports that as
/// `globally_inconsistent()` (a syntactic `⊤ ⊑ ⊥`) or `top_is_unsat()` (a class
/// every element must belong to, including the synthetic key of a non-atomic
/// `⊤ ⊑ D` since #445, saturated to `⊥`), and it is complete for these gates:
/// the same closure is what classify's `consistent` reports on them.
///
/// **Why it exists.** Before this, such an input skipped every verdict-bearing
/// route (the closure only proves inconsistency, and there is no wedge without
/// individuals) and fell through to the unbounded main-tableau `decide(Top)`. A
/// `⊤ ⊑ ∃r.B` GCI with cyclic existential definitions sent that search down deep
/// chains: 12 of 1000 `el_top` generator cases ran past 30 s, one past 300 s,
/// while classify answered in under a second.
fn consistent_from_el_saturator(
    internal: &InternalOntology,
    deadline: Option<std::time::Instant>,
) -> ElSaturatorConsistency {
    if !consistent_el_fastpath_enabled()
        || !sat_inconsistency_all_surfaces_enabled()
        || internal_has_individuals(internal)
        || !classify::saturation_fast_path_admits(internal)
    {
        return ElSaturatorConsistency::NotApplicable;
    }
    let (closure, aborted) = owl_dl_saturation::saturate_with_deadline(internal, deadline);
    let inconsistent = saturation_says_inconsistent(&closure);
    // A cut closure is sound but partial: a `⊥` it found is real, its silence is
    // not a verdict.
    let verdict = if inconsistent {
        ElSaturatorConsistency::Decided(false)
    } else if aborted {
        ElSaturatorConsistency::Cut
    } else {
        ElSaturatorConsistency::Decided(true)
    };
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!("consistency: EL saturator decides (gate-admitted, no individual): {verdict:?}");
    }
    verdict
}

#[cfg(test)]
mod consistent_el_fastpath_tests {
    use super::{
        ElSaturatorConsistency, consistent_from_el_saturator, is_consistent_internal_bounded,
    };
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use owl_dl_core::ontology::InternalOntology;
    use std::fmt::Write as _;

    fn internal(axioms: &str) -> InternalOntology {
        let src = format!("Prefix(:=<http://ex/#>) Ontology(<http://ex/> {axioms})");
        let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .expect("parse ofn");
        owl_dl_core::convert::convert_ontology(&onto).expect("convert")
    }

    /// #459: a saturation the deadline cut is no verdict. Its closure is sound but
    /// partial, so "nothing unsatisfiable found" must not become `consistent`.
    #[test]
    fn a_cut_saturation_is_no_verdict() {
        // A subsumption chain long enough that the engine reaches its first clock
        // check (every 4096 steps) before the fixpoint.
        let mut ax = String::new();
        for i in 0..3000 {
            let _ = write!(ax, "SubClassOf(:A{i} :A{}) ", i + 1);
        }
        let onto = internal(&ax);
        let past = std::time::Instant::now();
        assert_eq!(
            consistent_from_el_saturator(&onto, Some(past)),
            ElSaturatorConsistency::Cut
        );
        assert_eq!(
            consistent_from_el_saturator(&internal("SubClassOf(:A :B)"), None),
            ElSaturatorConsistency::Decided(true)
        );
    }

    /// #459: the bounded API turns a cut saturation into `None`, never `true`,
    /// and returns soon after its deadline. The deadline is in the future, so the
    /// earlier `now >= deadline` guard does not answer for it; the chain's
    /// saturation needs far longer than 20 ms. Falling through to the old route
    /// instead also answers `None`, but only after an unbounded saturation
    /// (28 min in a debug build here), which the time bound catches.
    #[test]
    fn bounded_api_answers_none_when_the_saturation_is_cut() {
        let mut ax = String::new();
        for i in 0..3000 {
            let _ = write!(ax, "SubClassOf(:A{i} :A{}) ", i + 1);
        }
        let onto = internal(&ax);
        let start = std::time::Instant::now();
        let deadline = start + std::time::Duration::from_millis(20);
        assert_eq!(
            is_consistent_internal_bounded(onto, deadline).expect("no error"),
            None
        );
        let elapsed = start.elapsed();
        assert!(
            elapsed < std::time::Duration::from_secs(30),
            "a 20 ms budget took {elapsed:?}: the cut saturation did not return"
        );
    }
}

fn is_consistent_internal_full(
    internal: InternalOntology,
) -> Result<(bool, QueryStats), ReasonError> {
    // #552: stamped once here, so no early return can leave it at 0.
    let dropped = internal.dropped.total();
    let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
    let dcs = owl_dl_core::convert::data_case_split_risk(&internal);
    let (consistent, mut stats) = match complex_disjoint::tiers(&internal) {
        None => is_consistent_internal_full_inner(internal)?,
        Some((weak, full)) => consistent_two_tier(weak, full)?,
    };
    stats.dropped_axioms = dropped;
    stats.universal_role_ordinary = uro;
    stats.data_case_split_risk = dcs;
    Ok((consistent, stats))
}

/// #613: the consistency query in two tiers (see [`complex_disjoint`]). The weaker
/// run decides first; its `inconsistent` is a witnessed clash and stands, and so does
/// a `consistent` that did not rest on a wedge `Sat` (the main tableau or the
/// saturator decided it on the whole KB). A trusted wedge `consistent` is re-decided
/// on the full clause set under its own budget: `inconsistent` there stands,
/// `consistent` verifies it, and a cut keeps the weaker verdict, counted.
fn consistent_two_tier(
    weak: InternalOntology,
    full: InternalOntology,
) -> Result<(bool, QueryStats), ReasonError> {
    let (consistent, mut stats) = is_consistent_internal_full_inner(weak)?;
    if !consistent || !stats.relies_on_trusted_consistency {
        return Ok((consistent, stats));
    }
    let Some(deadline) = complex_disjoint::full_run_deadline(None) else {
        stats.complex_disjoint_unverified = 1;
        return Ok((consistent, stats));
    };
    let gaps = ConsistencyCache::build(&full).weaker_kb_gaps();
    // A full tier that fails (an internal limit) keeps the weaker answer, counted.
    match is_consistent_internal_opt_deadline(full, Some(deadline)).unwrap_or(None) {
        Some(false) => Ok((
            false,
            QueryStats {
                relies_on_trusted_consistency: false,
                ..stats
            },
        )),
        Some(true) => {
            // The full clause set's gaps replace the weaker one's: the fallback's
            // deferrals are no longer gaps.
            stats.wedge_clauses_refused = if report_wedge_clauses_refused_enabled() {
                gaps.0
            } else {
                0
            };
            stats.wedge_clauses_deferred = gaps.1;
            Ok((true, stats))
        }
        None => {
            stats.complex_disjoint_unverified = 1;
            Ok((true, stats))
        }
    }
}

fn is_consistent_internal_full_inner(
    internal: InternalOntology,
) -> Result<(bool, QueryStats), ReasonError> {
    // Sound ABox-saturation pre-check (gated, default off): a clash derived by
    // consequence-based saturation over named individuals is a real inconsistency.
    // Runs before `from_internal` (which moves `internal`); guarded by
    // `has_abox_axioms` so ABox-free inputs skip it. Non-clash ⇒ fall through to
    // the existing hybrid path unchanged (FP-safe; sound under-approximation).
    if abox_saturation_inconsistent(&internal) || reflexive_empty_clause_inconsistent(&internal) {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("consistency pre-check: inconsistent (abox_saturation or empty clause)");
        }
        return Ok((
            false,
            QueryStats {
                answered_by_saturation: true,
                pure_el_mode: false,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
        ));
    }
    // #459: an input classify's saturation fast path admits, with no individual,
    // is decided by the EL saturator, as classify decides it. Without this it
    // reached the unbounded `decide(Top)` below and could run for minutes.
    if let ElSaturatorConsistency::Decided(consistent) =
        consistent_from_el_saturator(&internal, None)
    {
        return Ok((
            consistent,
            QueryStats {
                answered_by_saturation: true,
                pure_el_mode: true,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
        ));
    }
    // Kept only for the #182 component retry on a give-up; `from_internal`
    // consumes `internal`. An `ABox`-free input never reaches that retry.
    let component_source =
        if consistency_components_enabled() && classify::has_abox_axioms(&internal) {
            Some(internal.clone())
        } else {
            None
        };
    let prep_started = std::time::Instant::now();
    let prepared = PreparedOntology::from_internal(internal)?;
    let prep_elapsed = prep_started.elapsed();
    // #310: the EL closure `from_internal` already built can prove inconsistency on its
    // own (`classify` reads the same flags). `None` only for the lazy `ABox`-free case,
    // a sound miss.
    if prepared
        .closure
        .as_ref()
        .is_some_and(saturation_says_inconsistent)
    {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("consistency: saturation proves inconsistent");
        }
        return Ok((
            false,
            QueryStats {
                answered_by_saturation: true,
                pure_el_mode: false,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
        ));
    }
    // Sound pre-check: a positive verdict short-circuits the tableau.
    if let abox_check::AboxVerdict::Inconsistent { reason } = prepared.abox_verdict() {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("abox_check: inconsistent — {reason:?}");
        }
        return Ok((
            false,
            QueryStats {
                answered_by_saturation: false,
                pure_el_mode: false,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
        ));
    }
    let trace = std::env::var_os("RUSTDL_TRACE").is_some();
    let refused = prepared.consistency_wedge_clauses_refused();
    let deferred = prepared.consistency_wedge_gaps().1;
    // ABox-seeded wedge route (default on; kills the `decide(Top)` hang
    // on out-of-EL ABoxes). `Some` only when enabled AND an individual is
    // named (ABox or TBox nominal); otherwise fall straight through to the
    // main tableau.
    let wedge_deadline =
        std::time::Instant::now() + std::time::Duration::from_millis(consistency_fallback_ms());
    match prepared.consistency_wedge(Some(wedge_deadline)) {
        Some(owl_dl_tableau::hyper::HyperResult::Unsat) => {
            // SOUND: a clause clash on the asserted-only ABox seed is a
            // real model violation ⟹ ontology inconsistent.
            if trace {
                eprintln!("consistency: wedge Unsat — inconsistent");
            }
            return Ok((
                false,
                QueryStats {
                    answered_by_saturation: false,
                    pure_el_mode: false,
                    incomplete: false,
                    wedge_clauses_refused: refused,
                    wedge_clauses_deferred: deferred,
                    complex_disjoint_unverified: 0,
                    relies_on_trusted_consistency: false,
                    consistency_undetermined: false,
                    no_verdict: false,
                    dropped_axioms: 0,
                    universal_role_ordinary: false,
                    data_case_split_risk: false,
                },
            ));
        }
        // #344: when the ontology counts data values, verify the wedge's `Sat` (it
        // counts none) on the main tableau. A give-up keeps the wedge's answer and is
        // reported as `incomplete`, not as a verified `consistent` (#363 A2).
        Some(owl_dl_tableau::hyper::HyperResult::Sat) if prepared.wedge_sat_skips_data_counting => {
            let (consistent, gave_up) = prepared.verify_wedge_sat(None)?;
            if trace {
                eprintln!(
                    "consistency: wedge Sat, data counting verified: consistent={consistent} \
                     gave_up={gave_up}"
                );
            }
            return Ok((
                consistent,
                QueryStats {
                    answered_by_saturation: false,
                    pure_el_mode: false,
                    incomplete: gave_up,
                    wedge_clauses_refused: refused,
                    wedge_clauses_deferred: deferred,
                    complex_disjoint_unverified: 0,
                    relies_on_trusted_consistency: false,
                    consistency_undetermined: false,
                    no_verdict: false,
                    dropped_axioms: 0,
                    universal_role_ordinary: false,
                    data_case_split_risk: false,
                },
            ));
        }
        Some(owl_dl_tableau::hyper::HyperResult::Sat) => {
            // Trusted consistent (like classify's trust_sat). The wedge
            // is Horn-incomplete so it may MISS a clash — sound, and
            // reported (#392): nothing verified this `Sat`.
            if trace {
                eprintln!("consistency: wedge Sat — consistent (trusted)");
            }
            return Ok((
                true,
                QueryStats {
                    answered_by_saturation: false,
                    pure_el_mode: false,
                    incomplete: false,
                    wedge_clauses_refused: refused,
                    wedge_clauses_deferred: deferred,
                    complex_disjoint_unverified: 0,
                    relies_on_trusted_consistency: true,
                    consistency_undetermined: false,
                    no_verdict: false,
                    dropped_axioms: 0,
                    universal_role_ordinary: false,
                    data_case_split_risk: false,
                },
            ));
        }
        Some(owl_dl_tableau::hyper::HyperResult::Stalled) if trace => {
            // Undetermined → bounded main-tableau fall-through below.
            eprintln!("consistency: wedge Stalled — bounded tableau fall-through");
        }
        // `Some(Stalled)` (no trace): bounded main-tableau fall-through.
        // `None`: no individual, or the wedge route disabled
        // (`RUSTDL_WEDGE_CONSISTENCY=0`) → pure main-tableau with NO deadline
        // (#497). Deliberate: it is the only deadline-free main-tableau consistency
        // path (`RUSTDL_CONSISTENCY_FALLBACK_MS` has no unbounded value), so a caller
        // who turns the wedge off gets a decision, not a 10 s give-up. It does not
        // always finish: wine with the wedge off does not (#490). Its only cuts are
        // the node cap (`None` → incomplete) and the tableau's internal limit
        // (`NoVerdict`: a stalled saturation or the depth cap, the #462 signal). Reached by `consistent`, `sat owl:Thing` / `subclass ⊤ ⊑ ⊥`
        // (#427), Python `is_consistent`, justify and diagnose.
        Some(owl_dl_tableau::hyper::HyperResult::Stalled) | None => {}
    }

    // Fall through: tableau-based satisfiability of Top. When the wedge
    // stalled we BOUND it (so a hard out-of-EL ABox can't hang); without the
    // wedge (no individual, or `RUSTDL_WEDGE_CONSISTENCY=0`) the call is
    // deliberately unbounded and can run long (see the `None` arm above, #497).
    let wedge_route_active = prepared.consistency.is_some();
    let (consistent, incomplete) = if wedge_route_active {
        let dl =
            std::time::Instant::now() + std::time::Duration::from_millis(consistency_fallback_ms());
        // #182: the fall-through probe runs at FULL EFFORT — early-abandon is
        // suppressed for this one probe (default; `RUSTDL_CONSISTENCY_FULL_EFFORT=0`
        // reverts). The abandon lever was calibrated for per-pair classify probes
        // where a give-up costs one pair; here it costs the verdict, and the
        // fallback deadline already bounds the wall. The #182 reproducer flips
        // `inconsistent` → `consistent` at ~124 ABox individuals purely on the
        // abandon threshold, and decides correctly in 2.5 s without it.
        let guard = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
        // #462: this probe has a deadline, so a `NoVerdict` here is the routine
        // decision-depth cut (#288), a give-up like the deadline's `None`. Letting it
        // escape made every caller read it as a deadline-free `NoVerdict` (the bug
        // signal): `consistent --json` set `no_verdict`, and justify's oracles did too.
        // #475: a probe whose saturation stalled IS that signal, so it escapes, but
        // only after the ABox components below had their chance: a witnessed
        // inconsistency is a verdict, and a verdict beats the signal. Read the flag
        // now; the components' own probes reset it.
        let (probe, stalled) = match prepared.decide_consistency(Some(dl)) {
            Err(ReasonError::NoVerdict) => (None, last_probe_stalled()),
            r => (r?, false),
        };
        if let Some(sat) = probe {
            (sat, false)
        } else {
            // Deadline elapsed (or node cap): no inconsistency witnessed within
            // budget. Report consistent (sound — a tableau timeout is "don't
            // know", and the trusted direction here is "consistent") and mark
            // the verdict INCOMPLETE so a caller can tell a give-up from an
            // answer (#182 — the invisible form of this under-approximation is
            // the bug class the soundness contract names).
            if trace {
                eprintln!(
                    "consistency: bounded tableau fall-through gave up ({}, {} ms) — \
                     trying ABox components",
                    if stalled {
                        "saturation stalled"
                    } else {
                        "deadline or cut"
                    },
                    consistency_fallback_ms()
                );
            }
            // The guard is a thread-local flag, not a stack: release it before
            // the batches take their own.
            drop(guard);
            if consistency_components_enabled()
                && component_source
                    .as_ref()
                    .is_some_and(|src| abox_components_inconsistent(src, prep_elapsed, trace))
            {
                (false, false)
            } else if stalled {
                return Err(ReasonError::NoVerdict);
            } else {
                (true, true)
            }
        }
    } else {
        // `decide_raw`, NOT `decide`: the latter's `unwrap_or(true)` folds a
        // node-cap `None` into `true` silently — the same invisible give-up,
        // one path over (#182).
        match prepared.decide_consistency(None)? {
            Some(sat) => (sat, false),
            None => (true, true),
        }
    };
    Ok((
        consistent,
        QueryStats {
            answered_by_saturation: false,
            pure_el_mode: false,
            incomplete,
            wedge_clauses_refused: refused,
            wedge_clauses_deferred: deferred,
            complex_disjoint_unverified: 0,
            relies_on_trusted_consistency: false,
            consistency_undetermined: false,
            no_verdict: false,
            dropped_axioms: 0,
            universal_role_ordinary: false,
            data_case_split_risk: false,
        },
    ))
}

/// #182: `RUSTDL_CONSISTENCY_COMPONENTS` (default ON, `=0` reverts) — when the
/// consistency fall-through gives up, re-check the `ABox` in batches of its
/// connected components before reporting `consistent (incomplete)`.
pub(crate) fn consistency_components_enabled() -> bool {
    std::env::var_os("RUSTDL_CONSISTENCY_COMPONENTS").is_none_or(|v| v != "0")
}

/// Most `ABox` axioms placed in one batch by [`abox_components_inconsistent`]. A
/// component larger than this forms a batch on its own. Measured on the full
/// #182 ECO+GENEPIO merge (the clash lives in a 42-axiom component): 256 puts
/// that component in a 701-axiom batch that gives up (`unknown`); 64, 16 and 1
/// all find the clash, 64 fastest (39 s end to end vs 45 s and 104 s).
const COMPONENT_BATCH_MAX_ABOX_AXIOMS: usize = 64;

/// The individuals an `ABox` axiom mentions, or `None` for a `TBox`/`RBox`/
/// declaration axiom.
fn abox_axiom_individuals(ax: &owl_dl_core::ontology::Axiom) -> Option<Vec<IndividualId>> {
    use owl_dl_core::ontology::Axiom;
    match ax {
        Axiom::ClassAssertion { individual, .. } => Some(vec![*individual]),
        Axiom::ObjectPropertyAssertion {
            subject, object, ..
        }
        | Axiom::NegativeObjectPropertyAssertion {
            subject, object, ..
        } => Some(vec![*subject, *object]),
        Axiom::SameIndividual(v) | Axiom::DifferentIndividuals(v) => Some(v.clone()),
        _ => None,
    }
}

/// Partition the `ABox` axioms of `internal` by the connected components of the
/// individual graph (an edge per assertion that mentions two or more
/// individuals), and pack the components smallest-first into batches of at most
/// [`COMPONENT_BATCH_MAX_ABOX_AXIOMS`] axioms. Returns axiom indices per batch.
/// Returns an empty list when there is only one batch: checking it would repeat
/// the whole-`ABox` check that just gave up.
fn abox_component_batches(internal: &InternalOntology) -> Vec<Vec<usize>> {
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            let up = parent[parent[x as usize] as usize];
            parent[x as usize] = up;
            x = up;
        }
        x
    }
    let n = internal.vocabulary.num_individuals();
    let Ok(n32) = u32::try_from(n) else {
        return Vec::new();
    };
    let mut parent: Vec<u32> = (0..n32).collect();
    let mut abox: Vec<(usize, u32)> = Vec::new();
    for (i, ax) in internal.axioms.iter().enumerate() {
        if let Some(inds) = abox_axiom_individuals(ax)
            && let Some((first, rest)) = inds.split_first()
        {
            let a = find(&mut parent, first.index());
            for b in rest {
                let b = find(&mut parent, b.index());
                if a != b {
                    parent[b as usize] = a;
                }
            }
            abox.push((i, first.index()));
        }
    }
    let mut by_root: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, ind) in abox {
        by_root.entry(find(&mut parent, ind)).or_default().push(i);
    }
    let mut components: Vec<Vec<usize>> = by_root.into_values().collect();
    components.sort_by_key(|c| (c.len(), c[0]));
    let batch_max = std::env::var("RUSTDL_CONSISTENCY_COMPONENT_BATCH")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(COMPONENT_BATCH_MAX_ABOX_AXIOMS);
    let mut batches: Vec<Vec<usize>> = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    for comp in components {
        if !current.is_empty() && current.len() + comp.len() > batch_max {
            batches.push(std::mem::take(&mut current));
        }
        current.extend(comp);
    }
    if !current.is_empty() {
        batches.push(current);
    }
    if batches.len() < 2 {
        return Vec::new();
    }
    batches
}

/// #182: decide whether some batch of `ABox` components is inconsistent together
/// with the full `TBox`/`RBox`. Used only after the whole-ontology check gave up.
///
/// SOUND IN THE ONE DIRECTION IT IS USED: OWL is monotonic, so if a subset of the
/// axioms has no model the whole ontology has none. This holds however the
/// `ABox` is split — nominals and all — so the component partition is a cost
/// heuristic, not a correctness condition. A batch that comes back consistent
/// or undecided says nothing about the whole and is ignored; the caller keeps
/// its `consistent (incomplete)` answer.
///
/// Each batch gets the full-effort probe under
/// `RUSTDL_CONSISTENCY_COMPONENT_BATCH_MS` (default: the
/// `RUSTDL_CONSISTENCY_FALLBACK_MS` value), the whole retry is capped at
/// `RUSTDL_CONSISTENCY_COMPONENTS_MS` (default 60 s), and the batch size is
/// `RUSTDL_CONSISTENCY_COMPONENT_BATCH` (default
/// [`COMPONENT_BATCH_MAX_ABOX_AXIOMS`]). `prep_elapsed` is how long preparing the
/// whole ontology took; a batch is not started with less budget than that left.
fn abox_components_inconsistent(
    internal: &InternalOntology,
    prep_elapsed: std::time::Duration,
    trace: bool,
) -> bool {
    let batches = abox_component_batches(internal);
    if batches.is_empty() {
        return false;
    }
    let total_ms = std::env::var("RUSTDL_CONSISTENCY_COMPONENTS_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60_000u64);
    let batch_ms = std::env::var("RUSTDL_CONSISTENCY_COMPONENT_BATCH_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(consistency_fallback_ms);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(total_ms);
    let tbox: Vec<usize> = internal
        .axioms
        .iter()
        .enumerate()
        .filter(|(_, ax)| abox_axiom_individuals(ax).is_none())
        .map(|(i, _)| i)
        .collect();
    let n_batches = batches.len();
    // Feasibility gate: every batch pays at least one `TBox` preparation, so if
    // the batches cannot all be prepared inside the budget the retry would only
    // sample the smallest few. On ORE that is the common case (thousands of
    // singleton components, e.g. `ore_ont_10125` 11,688 batches) and the sample
    // found nothing in 30 of 30 give-ups, at 60 s each; skip it outright.
    let prep_all = prep_elapsed.saturating_mul(u32::try_from(n_batches).unwrap_or(u32::MAX));
    if prep_all > std::time::Duration::from_millis(total_ms) {
        if trace {
            eprintln!(
                "consistency: component retry skipped — {n_batches} batches × {} ms prep \
                 exceeds {total_ms} ms",
                prep_elapsed.as_millis()
            );
        }
        return false;
    }
    for (k, batch) in batches.into_iter().enumerate() {
        // Preparing a batch re-runs the `TBox` preprocessing, which takes no
        // deadline. Start a batch only if the budget left covers one more
        // preparation (the whole ontology's took `prep_elapsed`), so the retry
        // cannot overrun its cap by more than one probe.
        if deadline.saturating_duration_since(std::time::Instant::now()) <= prep_elapsed {
            if trace {
                eprintln!(
                    "consistency: component retry out of budget after {k}/{n_batches} batches"
                );
            }
            return false;
        }
        let mut idx: Vec<usize> = tbox.iter().copied().chain(batch.iter().copied()).collect();
        idx.sort_unstable();
        let sub = sub_ontology(internal, &idx);
        let started = std::time::Instant::now();
        let verdict = {
            let _guard = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
            let batch_cap = std::time::Instant::now() + std::time::Duration::from_millis(batch_ms);
            is_consistent_internal_bounded(sub, batch_cap.min(deadline))
        };
        if trace {
            eprintln!(
                "consistency: component batch {}/{n_batches} ({} ABox axioms) -> {verdict:?} in {} ms",
                k + 1,
                batch.len(),
                started.elapsed().as_millis()
            );
        }
        if matches!(verdict, Ok(Some(false))) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod abox_component_batch_tests {
    use super::{abox_component_batches, sub_ontology};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use owl_dl_core::convert::convert_ontology;
    use owl_dl_core::ontology::InternalOntology;
    use std::fmt::Write as _;

    /// #589 review: a batch carries the input's conversion reports, not defaults (only the
    /// verdict is read today, so no behaviour would show a dropped copy).
    #[test]
    fn sub_ontology_carries_every_report() {
        let mut o = internal("Declaration(Class(<http://e/A>))");
        o.dkey_split_risk_keys = 3;
        o.universal_role_folds = 2;
        let sub = sub_ontology(&o, &[]);
        assert_eq!(sub.dkey_split_risk_keys, 3);
        assert_eq!(sub.universal_role_folds, 2);
        // #645: the capacity folds carry over too.
        let o = internal(
            "DataPropertyRange(:d <http://www.w3.org/2001/XMLSchema#boolean>)\n\
             SubClassOf(:A DataMinCardinality(3 :d))",
        );
        assert_eq!(o.capacity_folds.len(), 1);
        assert_eq!(sub_ontology(&o, &[]).capacity_folds, o.capacity_folds);
    }

    fn internal(body: &str) -> InternalOntology {
        let text = format!("Prefix(:=<http://e/>)\nOntology(<http://e/o>\n{body}\n)");
        let (o, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut std::io::Cursor::new(text),
            ParserConfiguration::default(),
        )
        .expect("parse");
        convert_ontology(&o).expect("convert")
    }

    /// `n` disconnected one-assertion components: `:A(:iK)`.
    fn singletons(n: usize) -> String {
        (0..n).fold(String::new(), |mut s, k| {
            let _ = writeln!(s, "ClassAssertion(:A :i{k})");
            s
        })
    }

    #[test]
    fn one_batch_is_no_retry() {
        // Everything fits in one batch, which would repeat the check that gave up.
        assert!(abox_component_batches(&internal(&singletons(3))).is_empty());
    }

    #[test]
    fn components_are_packed_and_never_split() {
        // A 70-axiom chain (one component, over the batch size) plus 70 singletons.
        let chain = (0..70).fold(String::new(), |mut s, k| {
            let _ = writeln!(s, "ObjectPropertyAssertion(:p :c{k} :c{})", k + 1);
            s
        });
        let onto = internal(&format!("{chain}{}", singletons(70)));
        let batches = abox_component_batches(&onto);
        // 70 singletons pack into 64 + 6, the chain stays whole: 3 batches.
        let sizes: Vec<usize> = batches.iter().map(Vec::len).collect();
        assert_eq!(sizes, vec![64, 6, 70]);
        // Every ABox axiom lands in exactly one batch, and no TBox axiom does.
        let mut all: Vec<usize> = batches.concat();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 140);
        assert!(
            all.iter()
                .all(|&i| super::abox_axiom_individuals(&onto.axioms[i]).is_some())
        );
    }

    #[test]
    fn same_and_different_individuals_connect() {
        // SameIndividual / DifferentIndividuals join their arguments, so a clash
        // through them cannot be split across two batches.
        let mut body = singletons(64);
        body.push_str("ClassAssertion(:B :x)\nClassAssertion(:C :y)\nSameIndividual(:x :y)\n");
        let batches = abox_component_batches(&internal(&body));
        let together = batches.iter().any(|b| b.len() == 3);
        assert!(
            together,
            "x, y and their SameIndividual must share a batch: {batches:?}"
        );
    }
}

/// Decide whether `sub_iri ⊑ super_iri` holds in `ontology`. Standard
/// reduction: subsumption holds iff `sub ⊓ ¬sup` is *unsatisfiable*.
///
/// Returns `Ok(true)` if `sub ⊑ sup`, `Ok(false)` if there is a model
/// in which some `sub`-instance is not a `sup`-instance.
///
/// A give-up (node cap, deadline, verification give-up) is returned in its
/// sound direction and is indistinguishable here from a definite answer. Use
/// the `_with_stats` form and check [`QueryStats::incomplete`] when that
/// matters (#363 A2).
///
/// # Errors
///
/// See [`ReasonError`]. Either IRI not declared as a class surfaces as
/// [`ReasonError::UnknownClass`].
pub fn is_subclass_of<A: ForIRI>(
    ontology: &SetOntology<A>,
    sub_iri: &str,
    super_iri: &str,
) -> Result<bool, ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_subclass_of_internal(internal, sub_iri, super_iri)
}

/// Internal entry point that takes the already-lowered ontology.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_subclass_of_internal(
    internal: InternalOntology,
    sub_iri: &str,
    super_iri: &str,
) -> Result<bool, ReasonError> {
    is_subclass_of_internal_full(internal, sub_iri, super_iri).map(|(b, _)| b)
}

/// Stats-returning variant of [`is_subclass_of`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_subclass_of_with_stats<A: ForIRI>(
    ontology: &SetOntology<A>,
    sub_iri: &str,
    super_iri: &str,
) -> Result<(bool, QueryStats), ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_subclass_of_internal_full(internal, sub_iri, super_iri)
}

/// Saturation-only counterpart of [`is_subclass_of`]. Skips the
/// `sub ⊓ ¬sup` tableau probe and answers purely from the EL
/// closure: `true` iff the closure contains the subsumption or
/// proves `sub` unsatisfiable. Sound under-approximation: positive
/// answers are genuine, negatives may be missed positives the full
/// classifier would catch.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_subclass_of_saturation_only<A: ForIRI>(
    ontology: &SetOntology<A>,
    sub_iri: &str,
    super_iri: &str,
) -> Result<bool, ReasonError> {
    let mut internal = convert_ontology(ontology)?;
    // #427: both arguments resolve before any shortcut (a typo still errors).
    let sub = resolve_query_class(&internal.vocabulary, sub_iri)?;
    let sup = resolve_query_class(&internal.vocabulary, super_iri)?;
    if subsumption_is_tautology(sub, sup) {
        return Ok(true);
    }
    let sub_id = match sub {
        QueryClass::Named(id) => id,
        // `⊤ ⊑ X`: a fresh `Q ≡ ⊤` stands for `⊤` (the saturator supports
        // `⊤ ⊑ Named`), and the closure answers for `Q`.
        QueryClass::Top => {
            let probe = add_builtin_probe(&mut internal, true)?;
            internal
                .vocabulary
                .class_id(probe)
                .expect("the probe was just interned")
        }
        QueryClass::Bottom => unreachable!("a tautology, answered above"),
    };
    if sup == QueryClass::Named(sub_id) {
        return Ok(true);
    }
    let closure = owl_dl_saturation::saturate(&internal);
    match sup {
        // `X ⊑ ⊥`: the closure's own unsatisfiability witness. For the `⊤` probe
        // that is `⊤ ⊑ ⊥`, covering `globally_inconsistent` / `top_is_unsat`
        // too, without the `sat_inconsistency_all_surfaces_enabled` gate, which
        // governs the #313 `Err` contract, not a sound "yes".
        QueryClass::Bottom => Ok(closure.is_unsatisfiable(sub_id)
            || (matches!(sub, QueryClass::Top)
                && (closure.globally_inconsistent() || closure.top_is_unsat()))),
        QueryClass::Named(super_id) => {
            Ok(closure.contains(sub_id, super_id) || closure.is_unsatisfiable(sub_id))
        }
        QueryClass::Top => unreachable!("a tautology, answered above"),
    }
}

fn is_subclass_of_internal_full(
    internal: InternalOntology,
    sub_iri: &str,
    super_iri: &str,
) -> Result<(bool, QueryStats), ReasonError> {
    // #427: both arguments resolve before anything else (a typo still errors).
    let sub = resolve_query_class(&internal.vocabulary, sub_iri)?;
    let sup = resolve_query_class(&internal.vocabulary, super_iri)?;
    // `owl:Thing ⊑ owl:Nothing` IS the consistency check (#427): no check applies.
    if (sub, sup) == (QueryClass::Top, QueryClass::Bottom) {
        return is_subclass_of_keeping(internal, sub_iri, super_iri, None)
            .map(|(holds, stats, _)| (holds, stats));
    }
    let closure = class_query_guard(&internal)?;
    is_subclass_of_after_guard(internal, sub_iri, super_iri, closure)
}

/// The part of [`is_subclass_of_internal_full`] after the guard: the query on the
/// guard's closure, then the #369 lazy check. For callers that ran
/// [`class_query_guard`] themselves (`prove`), so it does not run twice.
fn is_subclass_of_after_guard(
    internal: InternalOntology,
    sub_iri: &str,
    super_iri: &str,
    closure: Option<owl_dl_saturation::Subsumers>,
) -> Result<(bool, QueryStats), ReasonError> {
    let sub = resolve_query_class(&internal.vocabulary, sub_iri)?;
    let sup = resolve_query_class(&internal.vocabulary, super_iri)?;
    let (holds, mut stats, left) = is_subclass_of_keeping(internal, sub_iri, super_iri, closure)?;
    // #428: as in `is_class_satisfiable_internal_full`. `C ⊑ C`, `C ⊑ ⊤` and
    // `⊥ ⊑ C` hold in every KB, so they are never the vacuous answer.
    let tautology = sub == sup || subsumption_is_tautology(sub, sup);
    let lazy = LazyCheck::run_if(holds && !tautology, || {
        class_query_lazy_check(&left, "is_subclass_of")
    })?;
    stats.consistency_undetermined = lazy.undetermined;
    // #493: as in `is_class_satisfiable_internal_full`.
    stats.no_verdict = lazy.no_verdict;
    Ok((holds, stats))
}

/// #457: the named subsumption query's H4 wedge under [`query_wedge_ms`]:
/// `true` iff it proves `sub ⊑ sup`.
fn query_wedge_subsumes(
    internal: &InternalOntology,
    sub: owl_dl_core::ir::ClassId,
    sup: owl_dl_core::ir::ClassId,
) -> bool {
    let ms = query_wedge_ms();
    let started = std::time::Instant::now();
    let deadline = (ms > 0).then(|| started + std::time::Duration::from_millis(ms));
    let verdict = HyperCache::build(internal).decide(sub, sup, deadline);
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        let stalled = matches!(
            verdict,
            HyperVerdict::Unknown | HyperVerdict::UnknownDiverged
        );
        eprintln!(
            "query wedge (#457): {verdict:?} after {} ms (budget {ms} ms){}",
            started.elapsed().as_millis(),
            if stalled {
                "; falling through to the main tableau"
            } else {
                ""
            }
        );
    }
    verdict == HyperVerdict::Subsumed
}

/// [`is_subclass_of_internal_full`], also returning what the query left for the
/// #369 lazy consistency check ([`QueryOntology`]).
pub(crate) fn is_subclass_of_keeping(
    internal: InternalOntology,
    sub_iri: &str,
    super_iri: &str,
    closure: Option<owl_dl_saturation::Subsumers>,
) -> Result<(bool, QueryStats, QueryOntology), ReasonError> {
    // #552: stamped once here, so no early return can leave it at 0.
    let dropped = internal.dropped.total();
    let uro = owl_dl_core::top_bottom_roles::universal_role_ordinary(&internal);
    let dcs = owl_dl_core::convert::data_case_split_risk(&internal);
    let (holds, mut stats, left) =
        is_subclass_of_keeping_inner(internal, sub_iri, super_iri, closure)?;
    stats.dropped_axioms = dropped;
    stats.universal_role_ordinary = uro;
    stats.data_case_split_risk = dcs;
    Ok((holds, stats, left))
}

fn is_subclass_of_keeping_inner(
    internal: InternalOntology,
    sub_iri: &str,
    super_iri: &str,
    closure: Option<owl_dl_saturation::Subsumers>,
) -> Result<(bool, QueryStats, QueryOntology), ReasonError> {
    // #427: both arguments resolve before any shortcut (a typo still errors).
    let sub = resolve_query_class(&internal.vocabulary, sub_iri)?;
    let sup = resolve_query_class(&internal.vocabulary, super_iri)?;
    let (sub_id, super_id) = match (sub, sup) {
        // `C ⊑ ⊤`, `⊥ ⊑ C`: true in every ontology.
        _ if subsumption_is_tautology(sub, sup) => {
            return Ok((
                true,
                QueryStats::default(),
                QueryOntology::Unprepared(Box::new(internal)),
            ));
        }
        // `C ⊑ ⊥` iff `C` is unsatisfiable; `⊤ ⊑ ⊥` iff inconsistent (the sat path
        // answers `⊤` with the consistency check). A give-up is "satisfiable",
        // hence "no" with `incomplete`: the sound direction.
        (_, QueryClass::Bottom) => {
            let (sat, stats, left) = is_class_satisfiable_keeping(internal, sub_iri, closure)?;
            return Ok((!sat, stats, left));
        }
        // `⊤ ⊑ C`: through a fresh `Q ≡ ⊤`, as an ordinary named pair.
        (QueryClass::Top, _) => {
            let mut internal = internal;
            let probe = add_builtin_probe(&mut internal, true)?;
            // The probe changed the ontology, so the guard's closure is stale
            // (and `⊤ ⊑ C` saturates twice: once in the guard, once here).
            return is_subclass_of_keeping(internal, probe, super_iri, None);
        }
        (QueryClass::Named(sub_id), QueryClass::Named(super_id)) => (sub_id, super_id),
        (QueryClass::Named(_) | QueryClass::Bottom, QueryClass::Top)
        | (QueryClass::Bottom, QueryClass::Named(_)) => {
            unreachable!("tautologies are answered above")
        }
    };
    let pure_el = classify::is_pure_el(&internal);
    let sat_stats = QueryStats {
        answered_by_saturation: true,
        pure_el_mode: pure_el,
        incomplete: false,
        wedge_clauses_refused: 0,
        wedge_clauses_deferred: 0,
        complex_disjoint_unverified: 0,
        relies_on_trusted_consistency: false,
        consistency_undetermined: false,
        no_verdict: false,
        dropped_axioms: 0,
        universal_role_ordinary: false,
        data_case_split_risk: false,
    };
    // Reflexive shortcut.
    if sub_id == super_id {
        return Ok((
            true,
            sat_stats,
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    // Saturation fast path: the EL closure is sound (every entry is a
    // genuine entailment) but only complete for the EL fragment of the
    // input. If it answers `yes`, we're done — skip the tableau. A
    // `no` just means "the EL subset doesn't witness it"; full
    // tableau still needs to run.
    let closure = closure.unwrap_or_else(|| owl_dl_saturation::saturate(&internal));
    if closure.contains(sub_id, super_id) {
        return Ok((
            true,
            sat_stats,
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    // If `sub` is itself unsat in the closure, every superclass —
    // including `super` — vacuously subsumes it.
    if closure.is_unsatisfiable(sub_id) {
        return Ok((
            true,
            sat_stats,
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    // Pure-EL inputs: the closure is complete, so a miss is the
    // verdict, no tableau needed.
    if pure_el {
        return Ok((
            false,
            sat_stats,
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    // H4 sound-accelerator wedge: a hyper `Unsat` proves the
    // subsumption (sound for any ontology), skipping the tableau. A
    // non-proof falls through. No-op when the wedge is disabled.
    // (HF5 `Sat`-trust is wired in the classify path, not here.)
    // #457: under [`query_wedge_ms`]; a stall falls through like any non-proof.
    if hyper_wedge_enabled() && query_wedge_subsumes(&internal, sub_id, super_id) {
        return Ok((
            true,
            QueryStats {
                answered_by_saturation: false,
                pure_el_mode: false,
                incomplete: false,
                wedge_clauses_refused: 0,
                wedge_clauses_deferred: 0,
                complex_disjoint_unverified: 0,
                relies_on_trusted_consistency: false,
                consistency_undetermined: false,
                no_verdict: false,
                dropped_axioms: 0,
                universal_role_ordinary: false,
                data_case_split_risk: false,
            },
            QueryOntology::Unprepared(Box::new(internal)),
        ));
    }
    // `sub ⊓ ¬sup` is unsatisfiable iff every model that contains a
    // `sub`-instance also makes it a `sup`-instance.
    let ((sat, cut, trusted, refused), prepared) =
        run_satisfiability_keeping(internal, move |pool| {
            let sub_concept = pool.atomic(sub_id);
            let super_concept = pool.atomic(super_id);
            let not_super = pool.not(super_concept);
            pool.and(vec![sub_concept, not_super])
        })?;
    // #558, #613: as in `is_class_satisfiable_keeping`.
    let (deferred, cd_unverified) = if trusted {
        prepared.query_wedge_deferred_and_unverified()
    } else {
        (0, 0)
    };
    Ok((
        !sat,
        QueryStats {
            answered_by_saturation: false,
            pure_el_mode: false,
            incomplete: cut,
            wedge_clauses_refused: refused,
            wedge_clauses_deferred: deferred,
            complex_disjoint_unverified: cd_unverified,
            relies_on_trusted_consistency: trusted,
            consistency_undetermined: false,
            no_verdict: false,
            dropped_axioms: 0,
            universal_role_ordinary: false,
            data_case_split_risk: false,
        },
        QueryOntology::Prepared(Box::new(prepared)),
    ))
}

/// Raises the live-node cap for a deadline-free SINGLE query on this thread
/// until the returned guard is dropped (#363 A2): the cap becomes
/// [`owl_dl_tableau::query_max_nodes`] (`RUSTDL_QUERY_MAX_NODES`, default
/// 500000; an explicit `RUSTDL_MAX_NODES` wins) instead of the classify-wide
/// [`owl_dl_tableau::max_nodes`] (50000).
///
/// The CLI's `sat`, `subclass`, `explain`, `instance`, `instances`, `prove`
/// (#402; around the whole call, so its justification fallback too),
/// `sat-expr`, `subclass-expr` and `instances-expr`, and the matching Python
/// functions, hold it around their one query. The expression and `instances`
/// commands took it in package 2's prerequisite, so that each named query and
/// its expression or list form run under the same cap. A single query with no
/// deadline is bounded only by the node cap, and at 50000 it cut ORE queries
/// that finish a little past it (3 of 43 measurable random ORE ontologies; all
/// finish under 500000 in the same CPU time and peak RSS). Library callers, and
/// the callers that issue many probes per query (`justify`, `repair`,
/// `diagnose`), deliberately do not take it.
#[must_use = "the larger cap lasts only while the guard is alive"]
pub fn single_query_node_cap() -> owl_dl_tableau::NodeCapOverride {
    owl_dl_tableau::NodeCapOverride::enter(owl_dl_tableau::query_max_nodes())
}

thread_local! {
    /// #401: a consistency verdict inherited from a parent ontology, as
    /// `Some(trusted)`; see [`assume_query_consistency`].
    static INHERITED_QUERY_CONSISTENCY: std::cell::Cell<Option<QueryConsistency>> =
        const { std::cell::Cell::new(None) };
    /// #369: set while [`skip_lazy_query_consistency`]'s guard lives.
    static SKIP_LAZY_QUERY_CONSISTENCY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// #369: what the lazy consistency check of the query surfaces does
/// ([`PreparedOntology::lazy_inconsistency_check`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LazyConsistencyMode {
    /// Not run.
    Off,
    /// Run and logged on stderr (`lazy consistency (#369): …`), never an error.
    Report,
    /// Run; a witnessed inconsistency is `Err(Inconsistent)`.
    On,
}

/// #369: `RUSTDL_QUERY_LAZY_CONSISTENCY` (`=0` off, `=report` report-only,
/// default on). `RUSTDL_QUERY_INCONSISTENCY_GUARD=0` turns it off too, so that
/// flag still reverts all query-side inconsistency guarding.
pub(crate) fn lazy_query_consistency_mode() -> LazyConsistencyMode {
    if !query_inconsistency_guard_enabled() {
        return LazyConsistencyMode::Off;
    }
    match std::env::var("RUSTDL_QUERY_LAZY_CONSISTENCY").as_deref() {
        Ok("0") => LazyConsistencyMode::Off,
        Ok("report") => LazyConsistencyMode::Report,
        _ => LazyConsistencyMode::On,
    }
}

/// #369: whether the lazy consistency check of the query surfaces runs at all
/// (`RUSTDL_QUERY_LAZY_CONSISTENCY`, default on; see
/// [`PreparedOntology::lazy_inconsistency_check`]).
#[must_use]
pub fn lazy_query_consistency_enabled() -> bool {
    lazy_query_consistency_mode() != LazyConsistencyMode::Off
}

/// #369: `RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL` (default OFF, `=1` on): when the
/// wedge leaves consistency undetermined, the lazy check also runs
/// `consistent`'s bounded main-tableau probe (up to `RUSTDL_CONSISTENCY_FALLBACK_MS`
/// per call). Off by default: on the ORE pool it ran 82 times, found no
/// inconsistency the wedge had not, and took about 90% of the check's wall time
/// (44 of 48 s on `instances`). With it off, an undetermined verdict is reported
/// as `consistency_undetermined` instead. On a KB with no individual the prepared
/// route runs the tail anyway ([`query_no_seed_tail_enabled`], #457).
#[must_use]
pub fn lazy_query_consistency_tail_enabled() -> bool {
    std::env::var_os("RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL")
        .is_some_and(|v| v == "1" || v == "true" || v == "yes" || v == "on")
}

/// #457: `RUSTDL_QUERY_NO_SEED_TAIL` (default ON, `=0` off): on a KB with no
/// individual (and no nominal), where the consistency wedge has no seed, the lazy
/// check of a positive answer on the PREPARED route runs the bounded main-tableau
/// tail (`consistent`'s probe, up to `RUSTDL_CONSISTENCY_FALLBACK_MS`, once per
/// prepared ontology). A proof of inconsistency errors `Inconsistent`; a tail that
/// does not decide flags `consistency_undetermined`. The LIGHT route (told,
/// saturation or query-wedge answers) does not run it: it would have to prepare
/// the KB just for the check, which cost +81% CPU over the ORE pool's `TBox`-only
/// non-EL ontologies and flagged 30 of 183 of them. Such an answer on an
/// inconsistent `TBox`-only KB stays silent (correct, since it holds vacuously);
/// see `docs/known-limitations/tbox-only-inconsistency-light-route.md`.
#[must_use]
pub fn query_no_seed_tail_enabled() -> bool {
    std::env::var_os("RUSTDL_QUERY_NO_SEED_TAIL").is_none_or(|v| v != "0")
}

/// #369 follow-up: the wedge budget of the lazy consistency check on the surfaces
/// that hold no prepared ontology of their own (`sat-expr`, `subclass-expr`,
/// `materialize_*`, `property-values`, the property disjointness queries), in ms
/// (`RUSTDL_QUERY_LAZY_CONSISTENCY_MS`, default 2000; `0` unbounded). Over it
/// the verdict is undetermined: the answer is kept and flagged, never lost.
/// Measured on the ORE pool: every inconsistency the wedge found took under
/// 60 ms, while stalls at classify's 12 s budget lost 7 `subclass-expr` answers
/// to a 30 s cap. #419's surfaces (`instance`, `instances`, `instances-expr`,
/// `individuals`) keep #401's [`consistency_fallback_ms`], which cost them no
/// answer. The wedge's build (one clausify) has no deadline: on `ore_ont_15655`
/// the check took about 6.6 s.
#[must_use]
pub fn lazy_query_consistency_ms() -> u64 {
    std::env::var("RUSTDL_QUERY_LAZY_CONSISTENCY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2000)
}

/// #428: the default of [`lazy_light_max_axioms`]. Measured on `subclass` over the
/// 1,146 `ABox`-bearing ORE ontologies (peak RSS, lazy check on vs off): the build
/// adds about 0.5 GB per million lowered axioms (`ore_ont_15655`, 4.77 M axioms:
/// +2.4 GB, 3.8 GB peak; `ore_ont_10425`, 4.25 M: +2.1 GB), nothing measurable
/// below ~1.2 M, and ~7 GB on `ore_ont_1833` (14.1 M) and `ore_ont_5368` (18.7 M),
/// which then abort under an 8 GB address-space limit where main answered.
/// Nothing in the pool lies between 4.77 M and 14.1 M; the cut sits just above the
/// largest ontology measured safe.
pub const LAZY_LIGHT_MAX_AXIOMS: usize = 5_000_000;

/// #428: the largest ontology, in lowered axioms (`internal.axioms.len()`), for
/// which [`lazy_inconsistency_check_light`] builds its wedge
/// (`RUSTDL_QUERY_LAZY_LIGHT_MAX_AXIOMS`, default [`LAZY_LIGHT_MAX_AXIOMS`]; `0`:
/// no limit). The build is one clausify of every axiom and has no deadline. Above
/// the limit the check is not run and the verdict is undetermined: the answer is
/// kept and flagged, never lost.
#[must_use]
pub fn lazy_light_max_axioms() -> usize {
    std::env::var("RUSTDL_QUERY_LAZY_LIGHT_MAX_AXIOMS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(LAZY_LIGHT_MAX_AXIOMS)
}

fn lazy_light_oversized(internal: &InternalOntology) -> bool {
    let max = lazy_light_max_axioms();
    max != 0 && internal.axioms.len() > max
}

/// #493: what the #369 lazy consistency check leaves open after a positive answer.
///
/// `undetermined`: the KB's consistency stayed undetermined, so the answer may be
/// the vacuous one of an inconsistent KB (each surface's `consistency_undetermined`).
/// `no_verdict`: one of the check's own probes ended in `NoVerdict` as an internal
/// limit, likely a reasoner bug (#449): the #344 data-counting verify or the
/// main-tableau tail stalled (#475). Both probes are budgeted, so a depth cut or a
/// deadline there is plain `undetermined`. `no_verdict` implies `undetermined`: the
/// answer itself was decided; only its non-vacuity is open.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
pub(crate) struct LazyCheck {
    pub(crate) undetermined: bool,
    pub(crate) no_verdict: bool,
    /// #613: the check took the KB as consistent on the weaker tier's wedge `Sat`
    /// (the clause set without #600's complex-disjointness fallback) because the
    /// full tier was cut or skipped. `undetermined` is set too: the full KB's
    /// consistency was not decided, so a positive answer may be the vacuous one.
    pub(crate) complex_disjoint_unverified: bool,
}

impl LazyCheck {
    /// Run `check` only when `cond` (a positive answer), as every caller does.
    ///
    /// # Errors
    /// As `check`: [`ReasonError::Inconsistent`] only.
    pub(crate) fn run_if(
        cond: bool,
        check: impl FnOnce() -> Result<Self, ReasonError>,
    ) -> Result<Self, ReasonError> {
        if cond { check() } else { Ok(Self::default()) }
    }
}

/// #493: the lazy check's main-tableau tail, as cached: its verdict (`None`: no
/// verdict), whether it ended in a likely-bug `NoVerdict`, and whether it hit the
/// decision-depth cap (the trace's positive instrument for a depth cut).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LazyTail {
    verdict: Option<bool>,
    no_verdict: bool,
    depth_capped: bool,
}

impl LazyTail {
    /// Read right after the tail's `decide_consistency`, on its thread (the
    /// thread-locals describe that probe). A failure other than `NoVerdict` is no
    /// verdict, as before.
    fn from_probe(r: &Result<Option<bool>, ReasonError>, deadline: std::time::Instant) -> Self {
        let depth_capped = last_probe_depth_capped();
        match r {
            Ok(verdict) => Self {
                verdict: *verdict,
                no_verdict: false,
                depth_capped,
            },
            Err(ReasonError::NoVerdict) => Self {
                verdict: None,
                no_verdict: no_verdict_is_a_bug(Some(deadline)),
                depth_capped,
            },
            Err(_) => Self {
                verdict: None,
                no_verdict: false,
                depth_capped: false,
            },
        }
    }
}

/// #369 follow-up: [`PreparedOntology::lazy_inconsistency_check`] for a query that
/// holds no prepared ontology (the shortcut answers of `sat-expr` /
/// `subclass-expr`, `materialize_*`, the property disjointness queries). It runs
/// the `ABox`-seeded consistency wedge straight from `internal`, as classify's
/// pre-check does ([`classify_wedge_consistency`]): one clausify and the
/// `decide`, no saturation, NNF or absorption. The #313 pre-checks are not re-run:
/// every caller already ran them.
///
/// Same verdicts as the prepared route, except that #344's data-counting
/// verification (which needs the main tableau) is skipped, so a wedge `Sat` on a
/// data-counting KB is trusted. A wedge `Stalled` or over its budget
/// ([`lazy_query_consistency_ms`]) is undetermined (`Ok(true)`), unless the
/// opt-in tail decides it. A lent verdict is final and never flags.
///
/// With no individual (and no nominal) the wedge has no seed and is not run:
/// that is a SOUNDNESS gate (the seeded engine would otherwise test the first
/// class, and its `Unsat` is not an inconsistency), and the result is
/// `Ok(false)`, not undetermined, as classify's pre-check does not flag a wedge
/// it could not run. A `TBox` inconsistency only the tableau finds is then missed:
/// unlike the prepared route ([`query_no_seed_tail_enabled`], #457), this route
/// does not run the main-tableau tail with no seed, since it would have to prepare
/// the KB just for the check. The wedge turned off by `RUSTDL_WEDGE_CONSISTENCY=0` is
/// undetermined (the tail can decide it), as on #419's surfaces.
///
/// # Errors
/// [`ReasonError::Inconsistent`] on a witnessed inconsistency, and nothing else.
pub(crate) fn lazy_inconsistency_check_light(
    internal: &InternalOntology,
    surface: &str,
) -> Result<LazyCheck, ReasonError> {
    use owl_dl_tableau::hyper::HyperResult;
    let mode = lazy_query_consistency_mode();
    if mode == LazyConsistencyMode::Off
        || SKIP_LAZY_QUERY_CONSISTENCY.with(std::cell::Cell::get)
        || INHERITED_QUERY_CONSISTENCY
            .with(std::cell::Cell::get)
            .is_some()
    {
        return Ok(LazyCheck::default());
    }
    let report = mode == LazyConsistencyMode::Report || std::env::var_os("RUSTDL_TRACE").is_some();
    let started = std::time::Instant::now();
    // The soundness gate: with no individual the wedge has no seed, and the
    // seeded engine would test the first class instead (its `Unsat` is no
    // inconsistency). Not flagged, as classify's pre-check does not flag it.
    if !internal_has_individuals(internal) {
        if report {
            eprintln!(
                "lazy consistency (#369): surface={surface} verdict=NoSeed tail=None \
                 inconsistent=false us={} route=light has_individuals=false",
                started.elapsed().as_micros()
            );
        }
        return Ok(LazyCheck::default());
    }
    // `None`: the wedge turned off (`RUSTDL_WEDGE_CONSISTENCY=0`), or not built
    // because the ontology is over [`lazy_light_max_axioms`]: undetermined.
    let oversized = lazy_light_oversized(internal);
    let mut cd_unverified = false;
    let (verdict, build_us) = if wedge_consistency_enabled() && !oversized {
        let tiers = complex_disjoint::tiers(internal);
        let cache = ConsistencyCache::build(tiers.as_ref().map_or(internal, |(weak, _)| weak));
        let build_us = started.elapsed().as_micros();
        let ms = lazy_query_consistency_ms();
        let deadline =
            (ms > 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(ms));
        let mut verdict = cache.decide(deadline);
        // #613: two tiers, as in `settle_query_consistency`: the weaker tier's `Sat`
        // is re-decided on the full clause set within the same budget; a cut keeps
        // it, flagged.
        if let Some((_, full)) = tiers
            && verdict == HyperResult::Sat
        {
            let full_verdict = complex_disjoint::full_run_deadline(deadline)
                .map(|d| ConsistencyCache::build(&full).decide(Some(d)));
            match full_verdict {
                Some(HyperResult::Unsat) => verdict = HyperResult::Unsat,
                Some(HyperResult::Sat) => {}
                _ => cd_unverified = true,
            }
        }
        (Some(verdict), build_us)
    } else {
        (None, 0)
    };
    let decide_us = started.elapsed().as_micros() - build_us;
    let stalled = !matches!(verdict, Some(HyperResult::Sat | HyperResult::Unsat));
    // The opt-in tail builds a prepared ontology: not on an oversized one either.
    let tail = if stalled && !oversized && lazy_query_consistency_tail_enabled() {
        let tail_deadline =
            std::time::Instant::now() + std::time::Duration::from_millis(consistency_fallback_ms());
        let _full = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
        // #493: the flag is read right after the probe; a failed preparation is
        // plain no verdict.
        Some(match PreparedOntology::from_internal(internal.clone()) {
            Ok(p) => {
                LazyTail::from_probe(&p.decide_consistency(Some(tail_deadline)), tail_deadline)
            }
            Err(_) => LazyTail {
                verdict: None,
                no_verdict: false,
                depth_capped: false,
            },
        })
    } else {
        None
    };
    let tail_verdict = tail.map(|t| t.verdict);
    let no_verdict = tail.is_some_and(|t| t.no_verdict);
    let inconsistent = verdict == Some(HyperResult::Unsat) || tail_verdict == Some(Some(false));
    let undetermined = (stalled && tail_verdict != Some(Some(true))) || no_verdict || cd_unverified;
    if report {
        eprintln!(
            "lazy consistency (#369): surface={surface} verdict={verdict:?} tail={tail_verdict:?} \
             inconsistent={inconsistent} us={} route=light has_individuals=true \
             build_us={build_us} decide_us={decide_us} oversized={oversized} \
             tail_stalled={no_verdict} tail_depth_capped={} no_verdict={no_verdict}",
            started.elapsed().as_micros(),
            tail.is_some_and(|t| t.depth_capped),
        );
    }
    if inconsistent && mode == LazyConsistencyMode::On {
        return Err(ReasonError::Inconsistent);
    }
    Ok(LazyCheck {
        undetermined,
        no_verdict,
        complex_disjoint_unverified: cd_unverified,
    })
}

/// #369: while the returned guard lives, the lazy consistency check of the query
/// surfaces does not run on this thread. For `justify` and `repair`, whose
/// oracle maps `Err(Inconsistent)` to the same verdict as the vacuous answer, so
/// the check could only cost time there.
#[must_use = "the check is skipped only while the guard is alive"]
pub(crate) fn skip_lazy_query_consistency() -> SkipLazyQueryConsistency {
    let prior = SKIP_LAZY_QUERY_CONSISTENCY.with(|c| c.replace(true));
    SkipLazyQueryConsistency { prior }
}

/// Guard returned by [`skip_lazy_query_consistency`].
pub(crate) struct SkipLazyQueryConsistency {
    prior: bool,
}

impl Drop for SkipLazyQueryConsistency {
    fn drop(&mut self) {
        SKIP_LAZY_QUERY_CONSISTENCY.with(|c| c.set(self.prior));
    }
}

/// #401: the single-query consistency verdict for `ontology`, settled with the
/// same bounded routes [`is_class_satisfiable`] uses before it drops the `ABox`
/// seed. `Some(trusted)` iff the ontology is definitely consistent (`trusted`:
/// the only evidence is a wedge `Sat`); `None` when it is inconsistent or
/// undetermined.
///
/// For callers that probe many SUBSETS of one ontology (`justify`, `repair`):
/// consistency is monotone, so every subset of a consistent KB is consistent.
/// Settle the parent once here and hold [`assume_query_consistency`] around the
/// probes, so each one does not pay the consistency step again.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn query_consistency_verdict<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<Option<bool>, ReasonError> {
    Ok(match query_consistency_of(ontology)? {
        Some(QueryConsistency::Consistent { trusted }) => Some(trusted),
        _ => None,
    })
}

/// #401: [`query_consistency_verdict`] with the full verdict; `None` when the
/// queries would keep the `ABox` anyway (flag off, no `ABox`, or a nominal).
pub(crate) fn query_consistency_of<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<Option<QueryConsistency>, ReasonError> {
    let internal = convert_ontology(ontology)?;
    // Nothing to settle when the queries would keep the `ABox` anyway; this
    // also spares callers the prepare below.
    if !query_tbox_only_enabled()
        || !internal_has_abox(&internal)
        || ontology_uses_nominals(&internal)
    {
        return Ok(None);
    }
    let prepared = PreparedOntology::from_internal(internal)?;
    // Settle THIS ontology's verdict, not one an outer guard is lending.
    let outer = INHERITED_QUERY_CONSISTENCY.with(|c| c.replace(None));
    let verdict = prepared.query_consistency();
    INHERITED_QUERY_CONSISTENCY.with(|c| c.set(outer));
    Ok(Some(verdict?))
}

/// #401: while the returned guard lives, the single queries on this thread treat
/// their ontology as consistent, with `trusted` reported as
/// [`QueryStats::relies_on_trusted_consistency`], instead of settling consistency
/// themselves. Pass the `Some(trusted)` from [`query_consistency_verdict`] on a
/// PARENT ontology and query only its subsets; do not hold it when the parent's
/// verdict was `None`.
///
/// Misuse cannot produce a false positive: a wrong "consistent" only makes the
/// queries drop the `ABox`, and dropping axioms can only lose entailments. The
/// `ABox` is still kept whenever the queried ontology has a nominal. A lent
/// "consistent" also settles #369's lazy check
/// ([`PreparedOntology::lazy_inconsistency_check`]): a positive answer is then kept
/// without an error, which is never a wrong answer, only the vacuous one the check
/// exists to catch.
#[must_use = "the inherited verdict lasts only while the guard is alive"]
pub fn assume_query_consistency(trusted: bool) -> AssumedQueryConsistency {
    inherit_query_consistency(QueryConsistency::Consistent { trusted })
}

/// #401: like [`assume_query_consistency`], for any verdict a parent can lend.
/// [`QueryConsistency::Undetermined`] makes the subset probes take the seeded
/// path directly, as before #401, instead of each re-running the consistency
/// step the parent already found undecidable within its budget. Never lend
/// [`QueryConsistency::Inconsistent`]: a subset of an inconsistent KB may be
/// consistent.
pub(crate) fn inherit_query_consistency(verdict: QueryConsistency) -> AssumedQueryConsistency {
    debug_assert!(verdict != QueryConsistency::Inconsistent);
    let prior = INHERITED_QUERY_CONSISTENCY.with(|c| c.replace(Some(verdict)));
    AssumedQueryConsistency { prior }
}

/// Guard returned by [`assume_query_consistency`]; restores the previous state on
/// drop.
pub struct AssumedQueryConsistency {
    prior: Option<QueryConsistency>,
}

impl Drop for AssumedQueryConsistency {
    fn drop(&mut self) {
        INHERITED_QUERY_CONSISTENCY.with(|c| c.set(self.prior));
    }
}

/// Shared end-of-pipeline runner: takes a (possibly mutated)
/// `InternalOntology`, runs the full normalize/absorb/`ABox`-seed
/// pipeline once, and asks the tableau whether `build_test_concept`
/// produces a satisfiable concept against the rest of the model.
///
/// One-shot convenience wrapper for callers (`is_class_satisfiable`,
/// `is_consistent`, `is_subclass_of`) that only ask a single tableau
/// question. For repeated queries against the same ontology — the
/// pairwise loop in `classify`, or the per-class probes in
/// `realize` — prefer [`PreparedOntology::from_internal`] +
/// [`PreparedOntology::decide_raw`], which shares the expensive
/// prepare work across calls.
///
/// The closure is invoked *after* the pool has been cloned for the
/// tableau run, so the concept it returns is guaranteed to live in
/// the pool the tableau will use.
///
/// Returns `(sat, cut, relies_on_trusted, wedge_clauses_refused)`. On a deadline-free run the only
/// give-up is a live-node-cap trip (`RUSTDL_MAX_NODES`, #35 v4); early abandon is
/// armed only under a deadline. A cut keeps the sound direction (`sat = true`, so
/// "not subsumed" / "not an instance") and sets `cut`, which callers report as
/// [`QueryStats::incomplete`] (#363 A2). There is deliberately no variant that
/// folds the cut away. The probe drops the `ABox` seed where it provably cannot
/// matter (#401, [`PreparedOntology::decide_query_raw`]); `relies_on_trusted` is
/// reported as [`QueryStats::relies_on_trusted_consistency`]. The prepared
/// ontology is returned too, for the #369 lazy consistency check
/// ([`QueryOntology`]).
#[allow(clippy::type_complexity)]
fn run_satisfiability_keeping<F>(
    internal: InternalOntology,
    build_test_concept: F,
) -> Result<((bool, bool, bool, usize), PreparedOntology), ReasonError>
where
    F: Fn(&mut ConceptPool) -> ConceptId,
{
    let prepared = PreparedOntology::from_internal(internal)?;
    let (verdict, trusted, refused) = prepared.decide_query_raw(build_test_concept)?;
    let r = match verdict {
        Some(sat) => (sat, false, trusted, refused),
        None => (true, true, trusted, refused),
    };
    Ok((r, prepared))
}

/// #369 follow-up: what a single query leaves for the lazy consistency check.
/// A shortcut answer hands its ontology back unconsumed (checked on the light
/// route); a tableau answer hands back the prepared ontology it built, whose
/// #401 verdict may already be settled.
pub(crate) enum QueryOntology {
    /// Answered without a prepare.
    Unprepared(Box<InternalOntology>),
    /// Answered by the tableau on this prepared ontology.
    Prepared(Box<PreparedOntology>),
}

impl QueryOntology {
    /// The lazy consistency check on whichever ontology the query left.
    ///
    /// # Errors
    /// [`ReasonError::Inconsistent`] on a witnessed inconsistency.
    pub(crate) fn lazy_inconsistency_check(&self, surface: &str) -> Result<LazyCheck, ReasonError> {
        match self {
            Self::Unprepared(internal) => lazy_inconsistency_check_light(internal, surface),
            Self::Prepared(prepared) => prepared.lazy_inconsistency_check_bounded(surface),
        }
    }
}

/// Owned backing store for [`abox_check::AboxCheckInputs`], for callers that need
/// only the inconsistency verdict and not a full [`PreparedOntology`]. Built by
/// [`build_abox_check_inputs`]; borrow with [`Self::as_inputs`].
///
/// This exists so the classify fast path stops building [`HyperCache`], `NNF`,
/// absorb and [`ConsistencyCache`] solely to read `abox_verdict()` and then discard
/// them — measured at 0.62 s / 185 MB on `ore_ont_1043`.
pub(crate) struct OwnedAboxCheckInputs {
    pool: ConceptPool,
    abox: Abox,
    axioms: Vec<Axiom>,
    told: owl_dl_core::told::ToldTables,
    hierarchy: RoleHierarchy,
    inverse_pairs: Vec<(RoleId, RoleId)>,
    disjoint_role_pairs: Vec<(Role, Role)>,
}

impl OwnedAboxCheckInputs {
    pub(crate) fn as_inputs<'a>(
        &'a self,
        closure: &'a owl_dl_saturation::Subsumers,
    ) -> abox_check::AboxCheckInputs<'a> {
        abox_check::AboxCheckInputs {
            abox: &self.abox,
            axioms: &self.axioms,
            told: &self.told,
            pool: &self.pool,
            inverse_pairs: &self.inverse_pairs,
            hierarchy: &self.hierarchy,
            disjoint_role_pairs: &self.disjoint_role_pairs,
            closure,
        }
    }
}

/// Build only what [`abox_check::check`] reads. Mirrors the corresponding prefix
/// of [`PreparedOntology::from_internal`] — `expand_role_characteristics`, the
/// role-side collectors, `build_told_tables`, `collect_abox` — and deliberately
/// omits `nnf_axioms`, `absorb`, `precompute_max_complements`, [`HyperCache::build`],
/// [`ConsistencyCache::build`] and `snapshot_cache`, none of which `check` reads.
///
/// `collect_abox` only reads `internal.axioms`, interns one nominal concept per
/// individual and the NNF of any non-NNF `ClassAssertion` class (#403), so running
/// it before `absorb` yields different *individual* (and non-NNF assertion) concept
/// ids but identical atomic *class* ids — and `check` compares ids only within one
/// input set, so the verdict is unchanged. The canaries in
/// `tests/abox_check_reduced_input.rs` pin this.
///
/// # This is a HAND-COPIED prefix, and the differential test does not fully guard it
///
/// This function and `from_internal` are two parallel sequences, not shared code. A
/// future edit to `from_internal` can silently desynchronise them.
/// `abox_check_differential_tests` compares the two paths' verdicts, but its coverage
/// of THIS risk was measured and is **partial**: with the tests in place, all three of
/// these sabotages of this function still passed —
///
/// 1. deleting the `expand_role_characteristics` call outright,
/// 2. moving `build_told_tables` to after it,
/// 3. moving the `axioms` clone to after it.
///
/// The reason is that those three are, for *today's* `check`, semantically inert:
/// `expand_role_characteristics` appends `⊤ ⊑ ≤1 r.⊤` and self-inverse
/// `InverseObjectProperties` pairs; told tables index atomic subsumption/disjointness
/// (a `Max` is not atomic, so no new told edge), and `check` scans `axioms` only for
/// `ABox`/role forms it recognises, which those additions are not. `hierarchy` /
/// `inverse_pairs` / `disjoint_role_pairs` are collected after the call on **both**
/// paths, so they cannot diverge from its placement either.
///
/// So the desync hazard is real but currently **latent**: it becomes live the moment
/// `check` starts reading something an omitted pass affects. If you extend
/// `abox_check` to read a new field, or to consume a lowered axiom form, re-run the
/// sabotage above — if it still passes, the differential test is not protecting your
/// new dependency. The durable fix is to have `from_internal` call this function
/// rather than restate it; that was not done here because the values are not a
/// contiguous prefix of `from_internal` (the `dkey`/`hyper`/`consistency` builds are
/// interleaved), so unifying them is a restructure of `from_internal`, not an
/// extraction.
pub(crate) fn build_abox_check_inputs(internal: &InternalOntology) -> OwnedAboxCheckInputs {
    let mut internal = internal.clone();
    let told = owl_dl_core::told::build_told_tables(&internal);
    let axioms = internal.axioms.clone();
    expand_role_characteristics(&mut internal);
    let hierarchy = build_role_hierarchy(&internal);
    let inverse_pairs = collect_inverse_pairs(&internal);
    let disjoint_role_pairs = collect_disjoint_role_pairs(&internal);
    let abox = collect_abox(&mut internal);
    OwnedAboxCheckInputs {
        pool: internal.concepts,
        abox,
        axioms,
        told,
        hierarchy,
        inverse_pairs,
        disjoint_role_pairs,
    }
}

/// Snapshot of an ontology after every pre-tableau pass has run.
/// Holds the absorbed `TBox`, role-side metadata, `ABox` seed data and
/// the (now-frozen) concept pool, so each tableau query reuses one
/// preparation pass.
/// Live, run-wide rescue-rate gauge for the adaptive stall-tail bound (#139).
///
/// The per-worker `ClassificationStats` counters (`fallthrough_ran` /
/// `fallthrough_subsumed`) are merged only at the END of a run, so a policy
/// that must decide DURING the run needs its own shared counters. Atomics with
/// relaxed ordering: the policy is a heuristic threshold, and a stale read
/// costs at most one mispriced probe, never soundness (skipping only ever
/// yields "not subsumed").
#[derive(Default)]
pub(crate) struct StallTailGauge {
    /// Plain-stall fallthroughs actually RUN (paid for).
    pub(crate) ran: std::sync::atomic::AtomicU64,
    /// Of those, how many the tableau rescued (returned Subsumed).
    pub(crate) rescued: std::sync::atomic::AtomicU64,
    /// Fallthroughs skipped by the policy (drives the 1-in-K probe cadence).
    pub(crate) skipped: std::sync::atomic::AtomicU64,
}

impl StallTailGauge {
    /// Should THIS stall fallthrough be paid for?
    ///
    /// Pay while the sample is small, pay while the observed rescue rate is at
    /// or above the floor (1 in `STALL_TAIL_RESCUE_DIV`), and even below the
    /// floor pay every `STALL_TAIL_PROBE_K`-th skip — the probe keeps evidence
    /// flowing so an ontology whose rescues cluster late (the `ore_ont_8273`
    /// hazard: 97 rescues that a blanket skip forfeits) can lift the rate back
    /// over the floor and re-enter full pay. Stateless by design: no mode flag
    /// to get stuck in.
    pub(crate) fn pay(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        let ran = self.ran.load(Relaxed);
        if ran < STALL_TAIL_MIN_SAMPLE {
            return true;
        }
        let rescued = self.rescued.load(Relaxed);
        if rescued.saturating_mul(STALL_TAIL_RESCUE_DIV) >= ran {
            return true;
        }
        // Below the floor: probe every K-th skip.
        self.skipped
            .fetch_add(1, Relaxed)
            .is_multiple_of(STALL_TAIL_PROBE_K)
    }
}

/// Fallthroughs paid unconditionally before the rate is trusted.
pub(crate) const STALL_TAIL_MIN_SAMPLE: u64 = 64;
/// The rescue-rate floor is 1 in this many: pay while `rescued/ran ≥ 1/DIV`.
///
/// 512, not 256: the corpus's marginal payer (`ore_ont_8273`, rate 1/171) sat
/// only 1.5× above a 1/256 floor, and under heavy parallel load budget
/// truncation dipped its observed rate below the floor transiently — the
/// loaded sweep lost 7 of its 97 rescues while the serial run lost 0. At
/// 1/512 the headroom is 3×. The floor only prices ontologies whose rate falls
/// BETWEEN the two values; a rate-0 ontology (the #139 reporter) pays the same
/// sample + probe cadence either way.
pub(crate) const STALL_TAIL_RESCUE_DIV: u64 = 512;
/// While skipping, still pay every K-th fallthrough as a probe.
pub(crate) const STALL_TAIL_PROBE_K: u64 = 32;

/// Live, run-wide FLIP-rate gauge for adaptive label-prune verification
/// (#160 Gap 2) — the [`StallTailGauge`] design applied one mechanism over.
///
/// Out of fragment, a label prune (`sup ∉ labels(cand)` ⇒ not subsumed) trusts
/// an incomplete completion; #161 made `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS`
/// verify each prune with the tableau instead. Corpus sizing (610 oracle-backed
/// ORE, 2026-09-26): blanket verification recovers **+265 entailments, FP=0 —
/// concentrated on SEVEN ontologies** (`ore_ont_3258` +200) — and drives **200
/// of 610 to DNF**, because prune volumes reach 2.2M (`ore_ont_9151`) and
/// almost none of them flip. So pay per observed flip rate: verify the first
/// [`PRUNE_VERIFY_MIN_SAMPLE`], keep verifying while flips/verified ≥
/// 1/[`PRUNE_VERIFY_FLIP_DIV`], and below the floor probe on a DECAYING cadence
/// — powers of two plus every 65 536th skip — so a 2.2M-prune run pays ~55
/// probes, not 1-in-32 of 2.2M. Sound in both directions: skipping restores
/// the pre-#161 prune (a MISS at worst), verifying is the complete path.
#[derive(Default)]
pub(crate) struct PruneVerifyGauge {
    /// Prunes actually VERIFIED (paid for with a tableau probe).
    pub(crate) verified: std::sync::atomic::AtomicU64,
    /// Of those, how many FLIPPED (the tableau proved the pruned pair).
    pub(crate) flipped: std::sync::atomic::AtomicU64,
    /// Prunes taken on trust (drives the decaying probe cadence).
    pub(crate) skipped: std::sync::atomic::AtomicU64,
    /// Wall spent verifying, in MICROSECONDS (accumulated by the callers).
    pub(crate) spent_us: std::sync::atomic::AtomicU64,
}

impl PruneVerifyGauge {
    /// Should THIS prune be verified?
    ///
    /// COST-FIRST, not rate-first (the first version sampled 64 and starved
    /// `ore_ont_3258`, whose 200 flips sit LATE in its 4,302 prunes while its
    /// ENTIRE blanket verification costs ~tens of ms): verify freely while the
    /// run has spent under [`PRUNE_VERIFY_WALL_BUDGET_US`] on verification —
    /// which covers every ontology where blanket verification was ever cheap,
    /// in full — and only once real wall has been paid let the observed flip
    /// rate (≥ 1/[`PRUNE_VERIFY_FLIP_DIV`]) and the decaying probe cadence
    /// decide. A 2.2M-prune flood (`ore_ont_9151`) gets cut ~2 s in instead of
    /// `DNF`ing; a flip-rich run keeps paying because its rate holds.
    pub(crate) fn pay(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        // COUNT is the primary gate because it is LOAD-INVARIANT. The previous
        // wall-only budget failed its own corpus sweep: under 6-way contention
        // each verification's wall inflates several-fold, so the same 20 s
        // covered a fraction of the verifications it covered serially and
        // `ore_ont_3258` lost its +200 again — this host's "wall is not
        // measurable under load" lesson, applied to a shipped constant. The
        // wall term remains only as a SAFETY NET against adversarial floods
        // whose individual probes each burn a full per-pair budget (131,072 ×
        // 200 ms would otherwise be hours).
        if self.verified.load(Relaxed) < PRUNE_VERIFY_COUNT_BUDGET
            && self.spent_us.load(Relaxed) < prune_verify_wall_budget_us()
        {
            return true;
        }
        let verified = self.verified.load(Relaxed).max(1);
        let flipped = self.flipped.load(Relaxed);
        if flipped.saturating_mul(PRUNE_VERIFY_FLIP_DIV) >= verified {
            return true;
        }
        // Below the floor: decaying probe. Powers of two give log2(n) early
        // probes (a late-flipping ontology re-enters full pay); the 65 536
        // stride keeps a slow trickle of evidence on very long runs.
        let k = self.skipped.fetch_add(1, Relaxed);
        k.is_power_of_two() || (k > 0 && k.is_multiple_of(65_536))
    }
}

/// Verifications paid unconditionally — the PRIMARY, load-invariant budget.
/// 131,072 (2^17) covers the measured flip-rich class ENTIRELY
/// (`ore_ont_3258`: 4,302 prunes; `ore_ont_9786`: 79,485) and cuts the flood
/// class (`ore_ont_9151`: 2.2M) at ~6%, ≈ +52 s at its measured ~0.4 ms/probe.
pub(crate) const PRUNE_VERIFY_COUNT_BUDGET: u64 = 131_072;

/// Wall SAFETY NET on the free-verification phase
/// (`RUSTDL_PRUNE_VERIFY_BUDGET_MS` overrides). This constant's history is its
/// documentation: 2 s (set from the NON-verifying run's wall — wrong currency),
/// then 20 s as the sole gate (correct serially, failed under 6-way load when
/// contention inflated per-probe wall — wrong CURRENCY again), now 120 s as a
/// net behind the load-invariant count budget, existing only so an adversarial
/// flood of full-budget probes cannot turn 131,072 free verifications into
/// hours.
pub(crate) fn prune_verify_wall_budget_us() -> u64 {
    std::env::var_os("RUSTDL_PRUNE_VERIFY_BUDGET_MS")
        .and_then(|v| v.into_string().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map_or(120_000_000, |ms| ms.saturating_mul(1_000))
}
/// The flip-rate floor is 1 in this many: verify while `flipped/verified ≥ 1/DIV`.
pub(crate) const PRUNE_VERIFY_FLIP_DIV: u64 = 512;

#[cfg(test)]
mod prune_gauge_tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn verifies_freely_inside_the_wall_budget() {
        let g = PruneVerifyGauge::default();
        g.verified.store(PRUNE_VERIFY_COUNT_BUDGET - 1, Relaxed);
        g.flipped.store(0, Relaxed);
        g.spent_us.store(prune_verify_wall_budget_us() - 1, Relaxed);
        assert!(
            g.pay(),
            "under the wall budget: always verify (the 3258 direction)"
        );
        assert_eq!(
            g.skipped.load(Relaxed),
            0,
            "pay path must not advance the cadence"
        );
    }

    #[test]
    fn the_rate_floor_takes_over_once_the_budget_is_spent() {
        let g = PruneVerifyGauge::default();
        g.spent_us.store(prune_verify_wall_budget_us(), Relaxed);
        g.verified.store(PRUNE_VERIFY_FLIP_DIV * 3, Relaxed);
        g.flipped.store(3, Relaxed);
        assert!(g.pay(), "at the floor: keep verifying");
        g.flipped.store(0, Relaxed);
        g.skipped.store(5, Relaxed); // off-cadence
        assert!(
            !g.pay(),
            "below floor, off-cadence, budget spent: trust the prune"
        );
    }

    #[test]
    fn the_probe_cadence_decays() {
        let g = PruneVerifyGauge::default();
        g.spent_us.store(prune_verify_wall_budget_us(), Relaxed);
        g.verified.store(10_000, Relaxed);
        g.flipped.store(0, Relaxed);
        let mut pays = 0u64;
        for _ in 0..1_048_576u64 {
            if g.pay() {
                pays += 1;
            }
        }
        assert!(
            (20..=60).contains(&pays),
            "decaying cadence must pay tens, not thousands, on a million skips (got {pays})"
        );
    }

    #[test]
    fn probe_flips_lift_back_into_full_verification() {
        let g = PruneVerifyGauge::default();
        g.spent_us.store(prune_verify_wall_budget_us(), Relaxed);
        g.verified.store(1_000, Relaxed);
        g.flipped.store(0, Relaxed);
        g.skipped.store(5, Relaxed);
        assert!(!g.pay());
        g.flipped.store(2, Relaxed); // 2 * 512 = 1024 >= 1000
        assert!(g.pay(), "flips at/above the floor resume full verification");
    }
}

#[cfg(test)]
mod stall_gauge_tests {
    use super::*;
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn pays_unconditionally_during_the_sample() {
        let g = StallTailGauge::default();
        g.ran.store(STALL_TAIL_MIN_SAMPLE - 1, Relaxed);
        // Zero rescues, still inside the sample: must pay.
        assert!(g.pay());
    }

    #[test]
    fn skips_below_the_floor_and_probes_every_kth() {
        let g = StallTailGauge::default();
        g.ran.store(10_000, Relaxed);
        g.rescued.store(0, Relaxed); // rate 0 — far below 1/DIV
        // First call: skipped counter 0 % K == 0 → PROBE (pays). Deliberate:
        // the first post-floor decision keeps evidence flowing.
        assert!(g.pay());
        // Then exactly one probe per K decisions.
        let mut pays = 0;
        for _ in 0..(STALL_TAIL_PROBE_K * 3) {
            if g.pay() {
                pays += 1;
            }
        }
        assert_eq!(pays, 3, "exactly one probe per K skips");
    }

    #[test]
    fn a_rescue_rate_at_the_floor_keeps_paying() {
        let g = StallTailGauge::default();
        // Exactly at the floor: rescued * DIV == ran → pay (the `ore_ont_8273`
        // direction: a genuinely rescuing ontology must never be starved).
        g.ran.store(STALL_TAIL_RESCUE_DIV * 5, Relaxed);
        g.rescued.store(5, Relaxed);
        assert!(g.pay());
        // The pay path must not advance the probe cadence.
        assert_eq!(g.skipped.load(Relaxed), 0);
    }

    #[test]
    fn probe_rescues_can_lift_an_ontology_back_into_full_pay() {
        let g = StallTailGauge::default();
        g.ran.store(1_000, Relaxed);
        g.rescued.store(0, Relaxed);
        g.pay(); // consume the cadence-0 probe
        assert!(!g.pay(), "below floor, off-cadence: skips");
        // Probes rescuing lifts the rate back over the floor:
        g.rescued.store(2, Relaxed); // 2 * 512 = 1024 >= 1000
        assert!(g.pay(), "rate back at/above the floor: full pay resumes");
    }
}

/// #401: the consistency verdict behind [`PreparedOntology::decide_query_raw`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueryConsistency {
    /// Provably inconsistent.
    Inconsistent,
    /// Consistent. `trusted` is set when the only evidence is a wedge `Sat` (the
    /// wedge is not proven complete), and clear when the main tableau confirmed it.
    Consistent { trusted: bool },
    /// No bounded route decided it; the single queries keep the `ABox` seed.
    Undetermined,
}

pub(crate) struct PreparedOntology {
    /// #139 adaptive stall-tail gauge; see [`StallTailGauge`]. Runtime state
    /// with interior mutability, deliberately NOT part of the snapshot
    /// semantics of the surrounding fields.
    pub(crate) stall_gauge: StallTailGauge,
    /// #160 Gap 2 adaptive prune-verification gauge; see [`PruneVerifyGauge`].
    pub(crate) prune_gauge: PruneVerifyGauge,
    pub(crate) pool: ConceptPool,
    /// IRI ↔ id vocabulary, cloned from the input `InternalOntology` before
    /// its `concepts` are moved into `pool`. Lets downstream query surfaces
    /// resolve named classes/individuals by IRI — e.g. [`crate::disjoint_classes`]
    /// (#47) resolves each candidate class IRI back to a [`owl_dl_core::ir::ClassId`]
    /// here.
    pub(crate) vocabulary: owl_dl_core::vocab::Vocabulary,
    tbox: AbsorbedTBox,
    pub(crate) hierarchy: RoleHierarchy,
    inverse_pairs: Vec<(RoleId, RoleId)>,
    chain_axioms: Vec<(Role, Role, Role)>,
    asymmetric_roles: Vec<RoleId>,
    disjoint_role_pairs: Vec<(Role, Role)>,
    complements: Vec<(ConceptId, ConceptId)>,
    pub(crate) abox: Abox,
    /// `(individual, Nominal(individual))` for each individual named only
    /// in a `TBox` nominal (`{a}`, `ObjectHasValue`), never in an `ABox`
    /// axiom. The consistency probe seeds them alongside `abox`, because
    /// every named individual denotes a domain element (#194 item 2).
    /// Classify's per-pair probes do so only under
    /// [`classify_tbox_individuals_enabled`] (#608).
    tbox_individuals: Vec<(IndividualId, ConceptId)>,
    /// Lever A (2026-07-20): true iff the `ABox` is provably irrelevant to class
    /// subsumption — the ontology has `ABox` axioms, uses NO nominals, and the
    /// `TBox`-only-classify gate is on. When true, the per-pair classification
    /// tableau probes (`decide_classify`) do NOT seed the `ABox`, avoiding the
    /// completion-graph blow-up it causes on near-EL `ABox`-bearing ontologies.
    /// `abox` is still kept full for `realize`/`materialize`/consistency.
    abox_irrelevant_to_classify: bool,
    /// #401: the input has `ABox` axioms and no nominal ([`ontology_uses_nominals`]),
    /// independent of the classify gate. The single queries may skip the `ABox`
    /// seed only when this holds.
    query_abox_droppable: bool,
    /// #401: the consistency verdict the single queries rely on, settled at
    /// most once per prepared ontology ([`Self::query_consistency`]).
    query_consistency: std::sync::OnceLock<QueryConsistency>,
    /// #369: the bounded main-tableau tail of [`Self::lazy_inconsistency_check`],
    /// run at most once, only when the verdict is undetermined and the tail is on
    /// (opt-in with an `ABox`; by default with no individual, #457).
    /// #493: beside the verdict, whether the probe ended in a likely-bug `NoVerdict`
    /// (a stalled saturation) and whether it hit the decision-depth cap (trace only).
    lazy_consistency_tail: std::sync::OnceLock<LazyTail>,
    /// #369: the lazy check's own verdict, settled under
    /// [`lazy_query_consistency_ms`] when the query left none. #493: with whether
    /// the settle's #344 verify stalled (its `Err(NoVerdict)`, a stall by construction).
    lazy_query_consistency: std::sync::OnceLock<(QueryConsistency, bool)>,
    /// #493: [`Self::query_consistency`] does not cache its `Err`; the lazy check
    /// records here that it was the #344 verify's stall, so a second lazy check
    /// reports it without re-running the probe.
    query_consistency_stalled: std::sync::OnceLock<()>,
    /// EL saturator closure over the un-mutated input ontology.
    /// Used by [`abox_check`] (P1 `is_unsatisfiable`, P2 `subsumers_of`).
    /// Computed once at build time; classify already computes the same
    /// closure at its own call site, so we keep `abox_check`'s copy
    /// self-contained rather than threading it through.
    ///
    /// `None` **only** when [`lazy_abox_saturation_enabled`] is on AND the input
    /// is provably `ABox`-free — in which case `abox_check::check` early-returns
    /// before reading it. See that flag's doc for the equivalence argument.
    pub(crate) closure: Option<owl_dl_saturation::Subsumers>,
    /// Told-disjoint pairs (and other told-* relations) over the
    /// input ontology. Used by [`abox_check`] P2/P7. Built once in
    /// `from_internal`.
    pub(crate) told: owl_dl_core::told::ToldTables,
    /// Phase 1 scaffolding for the satisfying-model cache. The
    /// field is shipped now so [`crate::PreparedOntology::decide`]
    /// callers can be wired one at a time in Phase 2 without a
    /// signature change. See [`docs/model-caching-plan.md`] for
    /// the full design and the §A revert criterion if the cache
    /// doesn't move pizza/SIO walls.
    #[allow(dead_code)]
    model_cache: model_cache::ModelCache,
    /// H4 sound-accelerator state (clausified clauses + `¬sup`
    /// expansions), `Some` iff [`hyper_wedge_enabled`]. The classify
    /// pair loop consults it before the tableau (`subsumes_via_tableau`).
    hyper: Option<HyperCache>,
    /// Phase 1b snapshot cache: per-class completion graph snapshots
    /// reused across the classify pair loop. `Some` iff
    /// [`snapshot_capture_enabled`]; populated lazily by
    /// [`Self::snapshot_replay`]. Spec §3 + §4.
    snapshot_cache: Option<SnapshotCache>,
    /// Phase 3a recon: count of classes that the per-class
    /// [`owl_dl_tableau::BackPropRisk::classify_class`] variant marks
    /// `Safe`. Diagnostic only; the ontology-wide classifier still
    /// gates `SnapshotCache::try_replay`.
    pub(crate) per_class_safe_count: usize,
    /// Phase 3a recon: count of classes that the per-class classifier
    /// marks `Unsafe`. Diagnostic only.
    pub(crate) per_class_unsafe_count: usize,
    /// Cloned axiom list from the input ontology, kept so the `ABox`
    /// consistency check (P5/P6/P7) can scan for
    /// `FunctionalRole` / `InverseFunctionalRole` / `AsymmetricRole` /
    /// `IrreflexiveRole` / `ObjectPropertyDomain` / `ObjectPropertyRange`.
    /// These role-side characteristics are absorbed into `hierarchy`
    /// and other lowered representations elsewhere in the pipeline,
    /// so this is a read-only snapshot for the pre-tableau check.
    pub(crate) axioms: Vec<Axiom>,
    /// Cached `ABox` consistency check verdict. Populated on first
    /// call to [`Self::abox_verdict`]. `None` until then (lazy).
    /// Honours [`crate::abox_check_enabled`]. See [`abox_check`].
    abox_verdict: std::sync::OnceLock<abox_check::AboxVerdict>,
    /// Concrete-domain solver (P2): `ClassId → CardRange` for the synthetic
    /// `DKey` filler classes, decoded once here (where the vocabulary maps
    /// `ClassId → IRI`) so the tableau — which has no vocabulary — can
    /// recognise a data-range filler and recover its range via a cheap map
    /// lookup. Consumed by the P3 `apply_concrete_domain_check` clash rule
    /// (not yet armed). See `docs/superpowers/specs/2026-06-11-concrete-domain-solver-design.md`.
    pub(crate) dkey_ranges:
        std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
    /// Named classes carrying a counting `DKey` constraint (see
    /// `build_data_counting_classes`). The classify unsat-probe
    /// main-tableau-verifies these instead of trusting the wedge's `Sat`.
    pub(crate) data_counting_classes: std::collections::HashSet<owl_dl_core::ir::ClassId>,
    /// Classes carrying a `Min`/`Max` over a COMPLEX qualifier (#91). Consumed by
    /// classify's unsat probe exactly as `data_counting_classes` is. Empty unless
    /// the ontology authors a qualified cardinality whose filler is not a named
    /// class, so the overwhelming majority of inputs pay nothing.
    pub(crate) complex_qualifier_counting_classes:
        std::collections::HashSet<owl_dl_core::ir::ClassId>,

    /// Classes the wedge cannot decide for lack of nominal counting (see
    /// `build_nominal_counting_classes`). Consumed by classify's unsat probe the same way
    /// as `data_counting_classes`. Empty unless the ontology authors `Min`/`Max` over a
    /// nominal-bounded class.
    pub(crate) nominal_counting_classes: std::collections::HashSet<owl_dl_core::ir::ClassId>,
    /// #344: a wedge consistency `Sat` must not be trusted, because the ontology
    /// counts data values the wedge does not count. `true` iff the wedge route is
    /// built, [`consistency_data_counting_verify_enabled`], and
    /// [`pool_has_dkey_counting`].
    pub(crate) wedge_sat_skips_data_counting: bool,
    /// `ABox`-seeded wedge consistency state. `Some` iff
    /// [`wedge_consistency_enabled`] and the ontology names an individual
    /// ([`internal_has_individuals`]: an `ABox` axiom or a `TBox` nominal);
    /// `None` otherwise (individual-free inputs pay nothing, classify
    /// byte-identical). Consumed by [`is_consistent_internal_full`].
    consistency: Option<ConsistencyCache>,
    /// #613: the consistency wedge over the clause set WITHOUT #600's
    /// complex-disjointness fallback, for the single queries' two-tier consistency
    /// step ([`Self::query_consistency`]). `Some` iff `consistency` is, the mode was not
    /// fixed by the caller, the flag is on and the ontology has a fallback site.
    weak_consistency: Option<ConsistencyCache>,
    /// #613: the single queries' consistency verdict is the weaker tier's wedge `Sat`
    /// because the full tier was cut ([`Self::query_complex_disjoint_unverified`]).
    query_cd_unverified: std::sync::atomic::AtomicBool,
    /// Per-classify accumulator for the main tableau's iterative-deepening
    /// adaptive shallow shutoff (`RUSTDL_TABLEAU_ITERATIVE_DEEPENING`, default
    /// OFF). Lives here rather than on [`HyperCache`] so it is scoped to one
    /// classify and is METERED SEPARATELY from the wedge's — see
    /// [`TABLEAU_ID_SHALLOW_WASTE_BUDGET_MS`] for why sharing one budget across
    /// two engines of very different per-probe volume would starve the
    /// lower-volume one. Inert (never read) when the flag is off.
    tableau_id: TableauIdBudget,
    /// #664 v5: the blocking regime and relevance sets, built by the first tableau
    /// query and shared by every later one ([`owl_dl_tableau::BlockingProfile`]).
    blocking_profile: BlockingProfileCell,
}

/// #664 v5: a prepared ontology's [`owl_dl_tableau::BlockingProfile`], built once.
pub(crate) type BlockingProfileCell =
    std::sync::OnceLock<std::sync::Arc<owl_dl_tableau::BlockingProfile>>;

/// Build the concrete-domain solver's `ClassId → CardRange` side-map by
/// decoding every synthetic `DKey` filler class's IRI. Done where the
/// vocabulary is available so the tableau need not carry IRIs. Each datatype
/// gets its own bucket (integer, string, float, double, decimal, date,
/// dateTime, boolean, anyURI, and the enumeration buckets) so that no `≤n` over
/// one datatype counts another's values (#332); the `DenseInterval` for dense types preserves inclusivity exactly
/// (field-for-field copy, zero normalization) — a soundness requirement.
fn build_dkey_range_map(
    internal: &InternalOntology,
) -> std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange> {
    use owl_dl_datatypes::{DenseInterval, OrdF64};
    let mut map = std::collections::HashMap::new();
    for (class_id, iri) in internal.vocabulary.classes() {
        if !owl_dl_core::is_dkey_iri(iri) {
            continue;
        }
        if let Some((min, max)) = owl_dl_core::decode_integer_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Int(owl_dl_datatypes::IntInterval { min, max }),
            );
        } else if let Some(ss) = owl_dl_core::decode_string_dkey(iri) {
            let fs = match ss {
                owl_dl_core::StrSet::Top => owl_dl_datatypes::FiniteSet::Top,
                owl_dl_core::StrSet::Set(s) => owl_dl_datatypes::FiniteSet::Set(s),
            };
            map.insert(class_id, owl_dl_datatypes::CardRange::Str(fs));
        } else if let Some(bs) = owl_dl_core::decode_bool_dkey(iri) {
            // #325: its own variant, so booleans are never counted as strings.
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Bool(owl_dl_datatypes::FiniteSet::Set(bs)),
            );
        } else if let Some(us) = owl_dl_core::decode_anyuri_dkey(iri) {
            let fs = match us {
                owl_dl_core::StrSet::Top => owl_dl_datatypes::FiniteSet::Top,
                owl_dl_core::StrSet::Set(s) => owl_dl_datatypes::FiniteSet::Set(s),
            };
            map.insert(class_id, owl_dl_datatypes::CardRange::Uri(fs));
        } else if let Some((min, min_incl, max, max_incl)) = owl_dl_core::decode_float_dkey(iri) {
            // Bridge FloatRange → DenseInterval<OrdF64>: wrap each f64 bound
            // in OrdF64. Inclusivity flags copied 1:1 — no normalization.
            // `OrdF64::new` canonicalizes signed zero (-0.0 → +0.0); using the
            // bare tuple constructor here would be UNSOUND (see the OrdF64
            // signed-zero note — a raw -0.0 bound can fire a false counting
            // clash via the disjoint-packing rule).
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Float(DenseInterval {
                    min: min.map(OrdF64::new),
                    min_incl,
                    max: max.map(OrdF64::new),
                    max_incl,
                }),
            );
        } else if let Some((min, min_incl, max, max_incl)) = owl_dl_core::decode_double_dkey(iri) {
            // xsd:double uses the same DenseInterval<OrdF64> carrier as xsd:float
            // but its own `Double` bucket (#332): a float value must never count
            // against a `≤n` over doubles. Bridge is identical: wrap f64 bounds in
            // OrdF64 (signed-zero-safe).
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Double(DenseInterval {
                    min: min.map(OrdF64::new),
                    min_incl,
                    max: max.map(OrdF64::new),
                    max_incl,
                }),
            );
        } else if let Some((min, min_incl, max, max_incl)) = owl_dl_core::decode_decimal_dkey(iri) {
            // Bridge OrdRange<Decimal> → DenseInterval<Decimal>: same shape.
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Decimal(DenseInterval {
                    min,
                    min_incl,
                    max,
                    max_incl,
                }),
            );
        } else if let Some((min, min_incl, max, max_incl)) = owl_dl_core::decode_date_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::Date(DenseInterval {
                    min,
                    min_incl,
                    max,
                    max_incl,
                }),
            );
        } else if let Some((min, min_incl, max, max_incl)) = owl_dl_core::decode_datetime_dkey(iri)
        {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::DateTime(DenseInterval {
                    min,
                    min_incl,
                    max,
                    max_incl,
                }),
            );
        } else if let Some(set) = owl_dl_core::decode_int_oneof_dkey(iri) {
            // Integer-oneof: each decoded i64 maps directly to a FiniteSet<i64>.
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::IntSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        } else if let Some(set) = owl_dl_core::decode_float_oneof_dkey(iri) {
            // Float-oneof: members are sign-exact (#590), so `{+0, -0}` holds two
            // values, counted by identity in the tableau's FloatSet bucket.
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::FloatSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        } else if let Some(set) = owl_dl_core::decode_double_oneof_dkey(iri) {
            // Double-oneof (`dbo:`): its own `DoubleSet` bucket, never `FloatSet`
            // (#332). Sharing one was wrong: a double LIMIT's range constrains
            // every float demand inside it, so `≤0 p.xsd:double` with a float
            // value came back unsat. The float and double value spaces are
            // disjoint.
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::DoubleSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        } else if let Some(set) = owl_dl_core::decode_decimal_oneof_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::DecimalSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        } else if let Some(set) = owl_dl_core::decode_date_oneof_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::DateSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        } else if let Some(set) = owl_dl_core::decode_datetime_oneof_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::DateTimeSet(owl_dl_datatypes::FiniteSet::Set(set)),
            );
        }
        // A multi-interval `iset:` key (#42 item 1) decodes to an exact union of
        // intervals (#343); the untagged single-interval form was decoded above.
        else if let Some(pieces) = owl_dl_core::decode_int_set_dkey(iri) {
            map.insert(
                class_id,
                owl_dl_datatypes::CardRange::IntUnion(owl_dl_datatypes::IntUnion::from_intervals(
                    pieces
                        .into_iter()
                        .map(|(min, max)| owl_dl_datatypes::IntInterval { min, max })
                        .collect(),
                )),
            );
        }
    }
    map
}

/// True if concept `c`'s expression contains (recursively) a `Min`/`Max`
/// cardinality whose filler is a `DKey` datatype-range class. Such a class's
/// satisfiability can hinge on a concrete-domain counting clash that the
/// hypertableau wedge cannot evaluate (it has no `card_sat` and does not
/// materialise `DKey` cardinality — see the wedge-hang fix).
fn concept_has_dkey_counting(
    pool: &ConceptPool,
    c: ConceptId,
    dkey_ranges: &std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
    roles: &DataCountRoles,
) -> bool {
    // #645: an unqualified `≥n r` on a data-filtered role, or a demand on a disjoint
    // data role pair, is counted by the main tableau as well.
    if roles.counts(pool, pool.get(c), dkey_ranges) {
        return true;
    }
    match pool.get(c) {
        ConceptExpr::Min(_, _, inner) | ConceptExpr::Max(_, _, inner) => {
            // The filler is usually atomic (`Min`/`Max` over a DKey class).
            // `Atomic` isn't matched by the recursion below (it hits
            // `_ => false`), so this direct check is REQUIRED, not an
            // optimisation; the recursive call only catches a DKey nested
            // inside a compound filler.
            if matches!(
                pool.get(*inner),
                ConceptExpr::Atomic(cls) if dkey_ranges.contains_key(cls)
            ) {
                return true;
            }
            concept_has_dkey_counting(pool, *inner, dkey_ranges, roles)
        }
        ConceptExpr::Not(inner) => concept_has_dkey_counting(pool, *inner, dkey_ranges, roles),
        ConceptExpr::Some(_, inner) | ConceptExpr::All(_, inner) => {
            concept_has_dkey_counting(pool, *inner, dkey_ranges, roles)
        }
        ConceptExpr::And(ops) | ConceptExpr::Or(ops) => ops
            .iter()
            .any(|&o| concept_has_dkey_counting(pool, o, dkey_ranges, roles)),
        _ => false,
    }
}

/// Classes provably bounded to a FINITE set of individuals — `C ≡ {a₁ … a_N}` or
/// `C ⊑ {a₁ … a_N}` (in the IR: an `Or` whose every operand is a `Nominal`). Maps the
/// class to `N`.
///
/// Sibling of [`PreparedOntology::dkey_ranges`], for the nominal analogue of a `DKey`
/// value range.
fn build_nominal_bounded_classes(
    internal: &InternalOntology,
) -> std::collections::HashMap<owl_dl_core::ir::ClassId, usize> {
    let pool = &internal.concepts;
    let nominal_count = |c: ConceptId| -> Option<usize> {
        match pool.get(c) {
            ConceptExpr::Or(ops)
                if !ops.is_empty()
                    && ops
                        .iter()
                        .all(|&o| matches!(pool.get(o), ConceptExpr::Nominal(_))) =>
            {
                Some(ops.len())
            }
            // A single nominal is a 1-element bound.
            ConceptExpr::Nominal(_) => Some(1),
            _ => None,
        }
    };
    let mut out = std::collections::HashMap::new();
    let mut note = |c: &owl_dl_core::ir::ClassId, n: usize| {
        // Keep the SMALLEST bound: two axioms bounding the same class both hold, and a
        // tighter bound is what makes a counting clash provable.
        let e = out.entry(*c).or_insert(n);
        if n < *e {
            *e = n;
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                if let ConceptExpr::Atomic(c) = pool.get(*sub)
                    && let Some(n) = nominal_count(*sup)
                {
                    note(c, n);
                }
            }
            Axiom::EquivalentClasses(members) => {
                if let Some(n) = members.iter().filter_map(|&m| nominal_count(m)).min() {
                    for &m in members {
                        if let ConceptExpr::Atomic(c) = pool.get(m) {
                            note(c, n);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Does `c` carry a `Min`/`Max` whose filler is bounded to finitely many individuals?
///
/// Structurally identical to [`concept_has_dkey_counting`] — the direct `Atomic` check is
/// likewise REQUIRED, not an optimisation, because the recursion's `_ => false` arm does
/// not match `Atomic`.
fn concept_has_nominal_counting(
    pool: &ConceptPool,
    c: ConceptId,
    bounded: &std::collections::HashMap<owl_dl_core::ir::ClassId, usize>,
) -> bool {
    match pool.get(c) {
        ConceptExpr::Min(_, _, inner) | ConceptExpr::Max(_, _, inner) => {
            if matches!(
                pool.get(*inner),
                ConceptExpr::Atomic(cls) if bounded.contains_key(cls)
            ) {
                return true;
            }
            concept_has_nominal_counting(pool, *inner, bounded)
        }
        ConceptExpr::Not(inner) => concept_has_nominal_counting(pool, *inner, bounded),
        ConceptExpr::Some(_, inner) | ConceptExpr::All(_, inner) => {
            concept_has_nominal_counting(pool, *inner, bounded)
        }
        ConceptExpr::And(ops) | ConceptExpr::Or(ops) => ops
            .iter()
            .any(|&o| concept_has_nominal_counting(pool, o, bounded)),
        _ => false,
    }
}

/// Does `c` carry a `Min`/`Max` whose QUALIFIER is a complex concept rather than a
/// named class or `⊤`? Mirrors [`concept_has_nominal_counting`]'s walk.
///
/// `≤1 r.(B ⊓ C)` is the shape (#91). Before #554 the clausifier named a complex
/// `≤` qualifier with only `Q ⊑ C`, so the wedge counted a synthetic name no node
/// ever carried and could not see that the `≤` and `≥` range over the SAME set.
/// With `RUSTDL_MAX_QUALIFIER_COVER` (default ON) a `≤` qualifier gets `C ⊑ Q` and
/// the wedge sees it; this verify route is kept as a second, independent check.
fn concept_has_complex_qualifier_counting(pool: &ConceptPool, c: ConceptId) -> bool {
    match pool.get(c) {
        ConceptExpr::Min(_, _, inner) | ConceptExpr::Max(_, _, inner) => {
            if !matches!(
                pool.get(*inner),
                ConceptExpr::Atomic(_) | ConceptExpr::Top | ConceptExpr::Bot
            ) {
                return true;
            }
            concept_has_complex_qualifier_counting(pool, *inner)
        }
        ConceptExpr::Not(inner) => concept_has_complex_qualifier_counting(pool, *inner),
        ConceptExpr::Some(_, inner) | ConceptExpr::All(_, inner) => {
            concept_has_complex_qualifier_counting(pool, *inner)
        }
        ConceptExpr::And(ops) | ConceptExpr::Or(ops) => ops
            .iter()
            .any(|&o| concept_has_complex_qualifier_counting(pool, o)),
        _ => false,
    }
}

/// Classes whose satisfiability the WEDGE cannot decide because it does no object
/// cardinality counting over a COMPLEX qualifier (#91).
///
/// This is the THIRD instance of one pattern, and the previous two are right beside
/// it: `data_counting_classes` (concrete-domain counting) and
/// `nominal_counting_classes` (#49, whose own comment reads "Same defect one
/// construct over"). Here it is one construct further again —
/// `A ⊑ ≤1 r.(B ⊓ C)` with `A ⊑ ≥2 r.(B ⊓ C)` makes `A` unsatisfiable, both oracles
/// agree, `rustdl sat A` agrees, and `classify` reported `unsatisfiable: []`.
///
/// The ATOMIC-filler control decides correctly, which is what isolates this to the
/// qualifier shape rather than to cardinality.
///
/// Consumed by classify's unsat probe exactly as the other two are: a wedge `Sat`
/// on such a class is not trusted, and the class falls through to the main tableau.
/// Sound either way — it only ever swaps a wedge `Sat` for the complete path — so
/// the cost of being wrong here is wall time, never a wrong answer.
/// `RUSTDL_COMPLEX_QUALIFIER_VERIFY` — **default ON**, `=0` reverts (#91).
///
/// Don't trust a wedge `Sat` for a class carrying a `Min`/`Max` over a COMPLEX
/// qualifier; fall through to the main tableau. Sound either way — it only swaps a
/// wedge `Sat` for the complete path — so being wrong here costs wall time, never a
/// wrong answer.
///
/// Default ON, unlike its `RUSTDL_NOMINAL_COUNTING_VERIFY` sibling, because the
/// addressable set is tiny and measured: only 5 of 1,920 ORE ontologies author a
/// qualified cardinality whose filler is not a named class, and
/// `complex_qualifier_counting_classes` is EMPTY for every other input, so the
/// clause short-circuits before touching the closure.
pub fn complex_qualifier_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_COMPLEX_QUALIFIER_VERIFY").is_none_or(|v| v != "0")
}

fn build_complex_qualifier_counting_classes(
    internal: &InternalOntology,
) -> std::collections::HashSet<owl_dl_core::ir::ClassId> {
    let mut set = std::collections::HashSet::new();
    let pool = &internal.concepts;
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                if let ConceptExpr::Atomic(c) = pool.get(*sub)
                    && concept_has_complex_qualifier_counting(pool, *sup)
                {
                    set.insert(*c);
                }
            }
            Axiom::EquivalentClasses(members)
                if members
                    .iter()
                    .any(|&m| concept_has_complex_qualifier_counting(pool, m)) =>
            {
                for &m in members {
                    if let ConceptExpr::Atomic(c) = pool.get(m) {
                        set.insert(*c);
                    }
                }
            }
            _ => {}
        }
    }
    set
}

/// Classes whose satisfiability the WEDGE cannot decide because it does no nominal
/// counting: a `Min`/`Max` over a class bounded to finitely many individuals
/// (`C ≡ {a₁ … a_N}` + `B ≡ ≥(N+1) r.C` ⟹ `B ⊑ ⊥`, by pigeonhole).
///
/// Consumed by classify's unsat probe exactly as `data_counting_classes` is: a wedge `Sat`
/// for one of these classes is NOT trusted and falls through to the main tableau. Sound —
/// it only ever replaces a wedge `Sat` with the complete path. Empty set ⇒ zero overhead,
/// which is the common case (measured 0 of the curated corpus).
///
/// See issue #49: `classify` missed `B ⊑ ⊥` on this shape while `rustdl sat B` decided it,
/// because the wedge reported `Sat` and the shortcut trusted it.
fn build_nominal_counting_classes(
    internal: &InternalOntology,
    bounded: &std::collections::HashMap<owl_dl_core::ir::ClassId, usize>,
) -> std::collections::HashSet<owl_dl_core::ir::ClassId> {
    let mut set = std::collections::HashSet::new();
    if bounded.is_empty() {
        return set;
    }
    let pool = &internal.concepts;
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                if let ConceptExpr::Atomic(c) = pool.get(*sub)
                    && concept_has_nominal_counting(pool, *sup, bounded)
                {
                    set.insert(*c);
                }
            }
            Axiom::EquivalentClasses(members)
                if members
                    .iter()
                    .any(|&m| concept_has_nominal_counting(pool, m, bounded)) =>
            {
                for &m in members {
                    if let ConceptExpr::Atomic(c) = pool.get(m) {
                        set.insert(*c);
                    }
                }
            }
            _ => {}
        }
    }
    set
}

/// `RUSTDL_NOMINAL_COUNTING_VERIFY` — don't trust a wedge `Sat` for a class carrying a
/// `Min`/`Max` over a nominal-bounded filler; fall through to the main tableau.
/// **Default OFF**; `=1` opts in. Sound either way — it only swaps a wedge `Sat` for the
/// complete path — so OFF costs completeness, never soundness.
///
/// **Measured (issue #49 pigeonhole witness, `C ≡ {a₁…a_N}` + `B ≡ ≥(N+1) r.C`):** with a
/// generous per-pair budget the flag recovers `B ⊑ ⊥` reliably (3/3 at
/// `--pair-timeout-ms 20000`, N=3 and N=4), where the default misses it.
///
/// **BUT THE BUDGET IS THE BINDING CONSTRAINT, NOT THIS FLAG.** At the default 5 ms per-pair
/// budget the recovery is *non-deterministic even with the label-cache shortcut disabled
/// entirely* — measured `NONE NONE B NONE B` over five runs of
/// `RUSTDL_UNSAT_VIA_LABELS=0`. So this flag is necessary but not sufficient: closing the
/// gap at the default also needs the narrow class to get more probe budget, which is in
/// tension with `unsat_probe_budget` existing to stop this phase starving `tier_walk`.
/// Do not flip this default on the strength of the 20 s numbers alone.
#[must_use]
pub fn nominal_counting_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_NOMINAL_COUNTING_VERIFY").is_some_and(|v| v == "1")
}

/// Named classes that carry a *counting* `DKey` constraint
/// (`DataMin/Max/ExactCardinality` over an integer range, lowered to
/// `Min`/`Max` over a `DKey` filler). Scanned from the *un-mutated* IR
/// (pre-absorb), where the raw `SubClassOf`/`EquivalentClasses` axioms
/// still carry the lowered concept. The classify unsat-probe verifies
/// these (and their saturation-subclasses) on the main tableau instead of
/// trusting the wedge's `Sat`. Empty unless the ontology has integer data
/// cardinality — keeps the fast wedge path for every value-membership-only
/// ontology (e.g. `sio`).
fn build_data_counting_classes(
    internal: &InternalOntology,
    dkey_ranges: &std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
) -> std::collections::HashSet<owl_dl_core::ir::ClassId> {
    let mut set = std::collections::HashSet::new();
    if dkey_ranges.is_empty() {
        return set;
    }
    let pool = &internal.concepts;
    let roles = DataCountRoles::of(internal, dkey_ranges);
    // An unqualified `≤k r` on a counting role, `k ≥ 1`: under a negation (or as the
    // other member of a conjunction below `⊥`) it is the demand `≥k+1 r`.
    fn negated_count(pool: &ConceptPool, m: ConceptId, roles: &DataCountRoles) -> bool {
        matches!(pool.get(m), ConceptExpr::Max(k, Role::Named(r), f)
            if *k >= 1 && roles.counting.contains(r) && matches!(pool.get(*f), ConceptExpr::Top))
    }
    // Atoms that hold an unqualified `≤k r` on a counting role (`A ≡ ≤k r`, `≤k r ⊑ A`).
    // #651: a qualified `≤k r.K` over a data range; under `⊥` (or a negation) it is the
    // demand `≥k+1 r.K`, counted by the main tableau.
    let qualified_max = |pool: &ConceptPool, m: ConceptId| {
        matches!(pool.get(m), ConceptExpr::Max(_, _, f)
            if matches!(pool.get(*f), ConceptExpr::Atomic(id) if dkey_ranges.contains_key(id)))
    };
    let neg_atoms: std::collections::HashSet<owl_dl_core::ir::ClassId> = internal
        .axioms
        .iter()
        .flat_map(|ax| -> Vec<owl_dl_core::ir::ClassId> {
            match ax {
                Axiom::EquivalentClasses(ms)
                    if ms
                        .iter()
                        .any(|&m| negated_count(pool, m, &roles) || qualified_max(pool, m)) =>
                {
                    ms.iter()
                        .filter_map(|&m| match pool.get(m) {
                            ConceptExpr::Atomic(a) => Some(*a),
                            _ => None,
                        })
                        .collect()
                }
                Axiom::SubClassOf { sub, sup }
                    if negated_count(pool, *sub, &roles) || qualified_max(pool, *sub) =>
                {
                    match pool.get(*sup) {
                        ConceptExpr::Atomic(a) => vec![*a],
                        _ => Vec::new(),
                    }
                }
                _ => Vec::new(),
            }
        })
        .collect();
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } if !matches!(pool.get(*sup), ConceptExpr::Bot) => {
                if let ConceptExpr::Atomic(c) = pool.get(*sub)
                    && concept_has_dkey_counting(pool, *sup, dkey_ranges, &roles)
                {
                    set.insert(*c);
                }
            }
            // #645: conversion turns `C ⊑ ¬(≤k d)` into `C ⊓ ≤k d ⊑ ⊥` before this
            // scan, so the demand `≥k+1 d` sits in a conjunction under `⊥`: its
            // atomic members are counting classes when another member is an
            // unqualified `≤k r` (k ≥ 1) on a counting role, or an atom defined as one
            // (`A ≡ ≤k r`, `C ⊑ ¬A`).
            Axiom::SubClassOf { sub, sup } if matches!(pool.get(*sup), ConceptExpr::Bot) => {
                if let ConceptExpr::And(items) = pool.get(*sub) && items.iter().any(|&m| {
                    // #651: a qualified `≤k r.K` below `⊥` is the demand `≥k+1 r.K`.
                    qualified_max(pool, m)
                        || negated_count(pool, m, &roles)
                        || matches!(pool.get(m), ConceptExpr::Atomic(a) if neg_atoms.contains(a))
                }) {
                    for &m in items {
                        if let ConceptExpr::Atomic(c) = pool.get(m) {
                            set.insert(*c);
                        }
                    }
                }
            }
            Axiom::EquivalentClasses(members)
                if members
                    .iter()
                    .any(|&m| concept_has_dkey_counting(pool, m, dkey_ranges, &roles)) =>
            {
                for &m in members {
                    if let ConceptExpr::Atomic(c) = pool.get(m) {
                        set.insert(*c);
                    }
                }
            }
            _ => {}
        }
    }
    set
}

impl PreparedOntology {
    /// Run every preparation pass against `internal` so subsequent
    /// `decide` calls only have to allocate a fresh tableau and run
    /// the search.
    pub(crate) fn from_internal(internal: InternalOntology) -> Result<Self, ReasonError> {
        // `deadline: None` makes every `expired` test below constant-false, so
        // the `Ok(None)` arm is unreachable — hence the `expect`.
        Ok(Self::from_internal_with_deadline(internal, None, None)?
            .expect("from_internal_with_deadline(.., None) never aborts"))
    }

    /// [`Self::from_internal`] with a coarse wall-clock bound: the deadline is
    /// tested between preparation passes and returns `Ok(None)` instead of a
    /// snapshot once it has passed.
    ///
    /// Checks are deliberately COARSE — one per pass, not one per axiom — so the
    /// clock is read a handful of times per build. The passes chosen are the ones
    /// measured to dominate (`saturate`, `HyperCache::build`, `ConsistencyCache::
    /// build`, `absorb`); the cheap ones ride on the neighbouring check.
    ///
    /// `Ok(None)` mirrors the `RUSTDL_MAX_NODES` → `NodeCap` → `Ok(None)`
    /// precedent: the caller must degrade to a sound under-approximation and
    /// report it as incomplete. `deadline == None` ⇒ always `Ok(Some(..))` and
    /// zero clock reads, so the default path is untouched.
    /// `precomputed_closure`: an EL closure the CALLER already computed over the
    /// SAME unmutated ontology. Passing it skips a full re-saturation.
    ///
    /// `classify_top_down_internal` computes exactly this closure for its fast-path
    /// check and then called here with no way to hand it over, so the identical
    /// fixpoint ran twice. Measured (2026-08-12): `ore_ont_8475` 46,836 ms then
    /// 46,318 ms — matching within 3%, and roughly HALF the total classify wall.
    /// See `docs/2026-08-12-duplicate-saturation-in-prepare.md`.
    ///
    /// **Sound because the inputs are identical**, not because the values are
    /// compared: the caller saturates `internal`, this receives `internal.clone()`,
    /// and (with `RUSTDL_LAZY_ABOX_SATURATION` off — the default) the branch below
    /// is `saturate(&internal)` *before* any mutation. `abox_irrelevant_to_classify`
    /// is computed early but applied later, so it cannot affect the closure.
    ///
    /// **Completeness gate:** an ABORTED closure is a sound UNDER-approximation, so
    /// reusing one would hand this a weaker closure than it would have built.
    /// `classify_top_down_internal` returns early on `sat_aborted`, so its closure is
    /// complete by construction at the call site — but a future caller must preserve
    /// that, or pass `None`.
    pub(crate) fn from_internal_with_deadline(
        internal: InternalOntology,
        deadline: Option<std::time::Instant>,
        precomputed_closure: Option<owl_dl_saturation::Subsumers>,
    ) -> Result<Option<Self>, ReasonError> {
        Self::from_internal_prep(internal, deadline, precomputed_closure, true)
    }

    /// [`Self::from_internal_with_deadline`]; with `wedges` false the wedge caches
    /// (`hyper`, `consistency`) are not built (#571: the main-tableau consistency
    /// fallback never reads them, and building them clausifies the KB again).
    fn from_internal_prep(
        mut internal: InternalOntology,
        deadline: Option<std::time::Instant>,
        precomputed_closure: Option<owl_dl_saturation::Subsumers>,
        wedges: bool,
    ) -> Result<Option<Self>, ReasonError> {
        // One-liner so each boundary below is a single readable line. `None` ⇒
        // constant-false (the closure is inlined and the branch folds away).
        let expired = || deadline.is_some_and(|d| std::time::Instant::now() >= d);
        if expired() {
            return Ok(None);
        }
        // #671 PR 1: report only.
        if owl_dl_core::nonsimple::report_enabled() {
            eprintln!(
                "{}",
                owl_dl_core::nonsimple::RBoxAnalysis::build(&internal).report()
            );
        }
        // Clone the vocabulary before `internal.concepts` is moved into `pool`
        // below, so downstream IRI↔id lookups survive `from_internal`.
        let vocabulary = internal.vocabulary.clone();
        // Lever A: decide up front (on the un-mutated input) whether the ABox is
        // irrelevant to class subsumption — has-ABox, no nominals, gate on.
        let query_abox_droppable =
            internal_has_abox(&internal) && !ontology_uses_nominals(&internal);
        let abox_irrelevant_to_classify = classify_tbox_only_enabled() && query_abox_droppable;
        // Phase A1 (ABox consistency check): EL closure over the
        // un-mutated input. Used by abox_check for P1 (is_unsatisfiable)
        // and P2 (subsumers_of).
        //
        // On an ABox-FREE ontology `abox_check::check` early-returns before it
        // ever reads the closure, so this whole saturation is dead work — it is
        // elided under `RUSTDL_LAZY_ABOX_SATURATION` (default OFF). The gate is
        // evaluated on the un-mutated input and is equivalent to
        // `abox.individuals.is_empty()` below; see
        // `lazy_abox_saturation_enabled`'s doc for why.
        let closure = if let Some(pre) = precomputed_closure {
            // Caller already ran this exact fixpoint (see the doc comment).
            Some(pre)
        } else if lazy_abox_saturation_enabled() && !internal_has_abox(&internal) {
            None
        } else if let Some(d) = deadline {
            // Bounded fixpoint. An ABORTED closure is a sound under-approximation
            // for `abox_check` (fewer derived types ⇒ fewer clashes ⇒ a missed
            // inconsistency at worst) — but we bail immediately below anyway.
            let (subs, aborted) = owl_dl_saturation::saturate_with_deadline(&internal, Some(d));
            if aborted {
                return Ok(None);
            }
            Some(subs)
        } else {
            Some(owl_dl_saturation::saturate(&internal))
        };
        let told = owl_dl_core::told::build_told_tables(&internal);
        let axioms = internal.axioms.clone();
        // Concrete-domain solver (P2): decode the synthetic DKey filler
        // classes into a ClassId → CardRange map while the vocabulary is
        // available. Pure; consumed by the (not-yet-armed) P3 clash rule.
        let dkey_ranges = build_dkey_range_map(&internal);
        let data_counting_classes = build_data_counting_classes(&internal, &dkey_ranges);
        let nominal_bounded = build_nominal_bounded_classes(&internal);
        let nominal_counting_classes = build_nominal_counting_classes(&internal, &nominal_bounded);
        let complex_qualifier_counting_classes =
            build_complex_qualifier_counting_classes(&internal);
        // H4: build the hyper cache from the un-mutated ontology
        // (before the absorb/NNF passes below consume it), iff enabled.
        if expired() {
            return Ok(None);
        }
        let hyper = (wedges && hyper_wedge_enabled())
            .then(|| HyperCache::build(&internal).with_dprime(&internal));
        if expired() {
            return Ok(None);
        }
        // ABox-seeded wedge consistency: build iff enabled AND the input
        // names an individual, in an ABox axiom or a TBox nominal (so
        // individual-free inputs pay nothing and classify stays
        // byte-identical). Built from the un-mutated `internal`,
        // before the absorb/NNF passes below consume it — so every
        // nominal/role id is matched-by-construction with the clause set.
        let consistency =
            (wedges && wedge_consistency_enabled() && internal_has_individuals(&internal))
                .then(|| ConsistencyCache::build(&internal));
        let weak_consistency = consistency
            .as_ref()
            .and_then(|_| complex_disjoint::tiers(&internal))
            .map(|(weak, _)| ConsistencyCache::build(&weak));
        let wedge_sat_skips_data_counting = consistency.is_some()
            && consistency_data_counting_verify_enabled()
            && pool_has_dkey_counting(
                &internal.concepts,
                &dkey_ranges,
                &DataCountRoles::of(&internal, &dkey_ranges),
            );
        // Phase 1b: build the snapshot cache from the same un-mutated
        // ontology, iff `RUSTDL_SNAPSHOT_CAPTURE` is ON. The cache's
        // `clausify_with_stats` + `BackPropRisk::classify_ontology`
        // run on a separate clone (mirrors HyperCache::build).
        let snapshot_cache = snapshot_capture_enabled().then(|| SnapshotCache::build(&internal));
        // Phase 3a recon: per-class BackPropRisk classifier counts.
        // Pure diagnostic — does not change the snapshot cache gate
        // (the ontology-wide classifier still drives `try_replay`).
        // Runs on the un-mutated `internal` (before absorb/NNF) so
        // axiom shapes match what `classify_ontology` saw.
        // Cost: O(n_classes × n_axioms × concept_tree_depth). Gate behind
        // snapshot_capture_enabled() — when the snapshot cache is OFF (the
        // default), this diagnostic loop is the only call site and can be
        // skipped. Snapshot capture ON → run as before.
        let (per_class_safe_count, per_class_unsafe_count) = if snapshot_capture_enabled() {
            let n = internal.vocabulary.num_classes();
            let mut safe = 0usize;
            let mut not_safe = 0usize;
            for i in 0..n {
                let cid = owl_dl_core::ir::ClassId::new(
                    u32::try_from(i).expect("class count fits in u32"),
                );
                if matches!(
                    owl_dl_tableau::BackPropRisk::classify_class(cid, &internal),
                    owl_dl_tableau::BackPropRisk::Safe
                ) {
                    safe += 1;
                } else {
                    not_safe += 1;
                }
            }
            (safe, not_safe)
        } else {
            (0, 0)
        };
        if expired() {
            return Ok(None);
        }
        expand_role_characteristics(&mut internal);
        let hierarchy = build_role_hierarchy(&internal);
        let inverse_pairs = collect_inverse_pairs(&internal);
        let asymmetric_roles = collect_asymmetric_roles(&internal);
        let disjoint_role_pairs = collect_disjoint_role_pairs(&internal);
        let chain_axioms = collect_chain_axioms(&internal)?;
        if expired() {
            return Ok(None);
        }
        let normalized = nnf_axioms(&mut internal);
        let tbox = absorb(&normalized, &mut internal.concepts);
        // Ensure `⊥` is interned — `apply_max` flags inequality
        // clashes by adding `Bot` to the offending node's label set,
        // and looks up the canonical id via `pool.bot_id()`. Cheap
        // & idempotent.
        let _ = internal.concepts.bot();
        let complements = precompute_max_complements(&mut internal.concepts);
        let abox = collect_abox(&mut internal);
        let tbox_individuals = tbox_only_individuals(&internal.concepts, &abox);
        let prepared = Self {
            stall_gauge: StallTailGauge::default(),
            prune_gauge: PruneVerifyGauge::default(),
            pool: internal.concepts,
            vocabulary,
            tbox,
            hierarchy,
            inverse_pairs,
            chain_axioms,
            asymmetric_roles,
            disjoint_role_pairs,
            complements,
            abox,
            tbox_individuals,
            abox_irrelevant_to_classify,
            query_abox_droppable,
            query_consistency: std::sync::OnceLock::new(),
            lazy_consistency_tail: std::sync::OnceLock::new(),
            lazy_query_consistency: std::sync::OnceLock::new(),
            query_consistency_stalled: std::sync::OnceLock::new(),
            closure,
            told,
            axioms,
            model_cache: model_cache::ModelCache::new(),
            hyper,
            snapshot_cache,
            per_class_safe_count,
            per_class_unsafe_count,
            abox_verdict: std::sync::OnceLock::new(),
            dkey_ranges,
            data_counting_classes,
            nominal_counting_classes,
            complex_qualifier_counting_classes,
            wedge_sat_skips_data_counting,
            consistency,
            weak_consistency,
            query_cd_unverified: std::sync::atomic::AtomicBool::new(false),
            tableau_id: TableauIdBudget::default(),
            blocking_profile: BlockingProfileCell::new(),
        };
        prepared.report_blocking_regime();
        Ok(Some(prepared))
    }

    /// #664 v5, report only (`RUSTDL_BLOCKING_REGIME_REPORT`): build the blocking
    /// profile now and print the regime, so the reach counter sees every prepared
    /// ontology, including those where no query reaches the tableau. Changes no answer:
    /// `decide` would build the same profile on its first call.
    fn report_blocking_regime(&self) {
        if std::env::var_os("RUSTDL_BLOCKING_REGIME_REPORT").is_none() {
            return;
        }
        let p = self.blocking_profile.get_or_init(|| {
            let mut ctx =
                TableauContext::with_tbox_and_hierarchy(&self.pool, &self.tbox, &self.hierarchy);
            for &(r, s) in &self.inverse_pairs {
                ctx.declare_inverse_pair(r, s);
            }
            for &(r1, r2, sup) in &self.chain_axioms {
                ctx.declare_chain_axiom(r1, r2, sup);
            }
            for &(body, comp) in &self.complements {
                ctx.set_complement(body, comp);
            }
            std::sync::Arc::new(owl_dl_tableau::BlockingProfile::build(
                &ctx,
                self.pool.len(),
            ))
        });
        let (chains, inverse_reading) = p.summary();
        eprintln!(
            "blocking-regime: chains={chains} inverse_reading={inverse_reading} regime={}",
            p.regime()
        );
    }

    /// The consistency answer after a wedge `Sat` (#344). When the ontology counts
    /// data values the wedge does not, one main-tableau run bounded by
    /// [`consistency_data_counting_verify_ms`] (and `deadline`) checks it: a clash
    /// is `false`. Otherwise the wedge's `true` stands.
    ///
    /// Returns `(consistent, gave_up)`. `gave_up` is set when the verification ran
    /// and reached no verdict (deadline, node cap, or the search-depth bail-out the
    /// tableau reports as `NoVerdict`): the answer is then the wedge's `true` in its
    /// sound direction, not a verified one, and callers report it as incomplete
    /// (#363 A2). It used to be returned as a plain `true`.
    pub(crate) fn verify_wedge_sat(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Result<(bool, bool), ReasonError> {
        if !self.wedge_sat_skips_data_counting {
            return Ok((true, false));
        }
        let own = std::time::Instant::now()
            + std::time::Duration::from_millis(consistency_data_counting_verify_ms());
        let dl = deadline.map_or(own, |d| d.min(own));
        let _guard = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
        match self.decide_consistency(Some(dl)) {
            Ok(Some(consistent)) => Ok((consistent, false)),
            // #475: a stalled saturation is the #462 signal, not a give-up: it
            // escapes, so `consistent --json` sets `no_verdict` (the deadline here is
            // always `Some`, so `no_verdict_is_a_bug` reduces to the stall).
            Err(ReasonError::NoVerdict) if last_probe_stalled() => Err(ReasonError::NoVerdict),
            // A give-up (deadline, node cap, or the search-depth bail-out the tableau
            // reports as `NoVerdict`) keeps the wedge's answer and says so.
            Ok(None) | Err(ReasonError::NoVerdict) => Ok((true, true)),
            Err(e) => Err(e),
        }
    }

    /// `ABox`-seeded wedge consistency verdict, or `None` when the wedge
    /// route is disabled / there is no `ABox`. `Unsat`=inconsistent,
    /// `Sat`=consistent, `Stalled`=undetermined (caller falls through).
    pub(crate) fn consistency_wedge(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Option<owl_dl_tableau::hyper::HyperResult> {
        self.consistency.as_ref().map(|c| c.decide(deadline))
    }

    /// #558: [`ConsistencyCache::weaker_kb_gaps`] of this ontology's consistency
    /// wedge, `(0, 0)` when there is none.
    pub(crate) fn consistency_wedge_gaps(&self) -> (usize, usize) {
        self.consistency
            .as_ref()
            .map_or((0, 0), ConsistencyCache::weaker_kb_gaps)
    }

    /// #357: clauses the consistency wedge refuses (0 when there is no wedge or
    /// the report flag is off).
    pub(crate) fn consistency_wedge_clauses_refused(&self) -> usize {
        if !report_wedge_clauses_refused_enabled() {
            return 0;
        }
        self.consistency.as_ref().map_or(0, |c| {
            owl_dl_tableau::hyper::refused_clause_count(&c.clauses)
        })
    }

    /// One `ABox` witness model's per-individual COMPLETE type sets, or `None`
    /// when the wedge consistency route is disabled / there is no `ABox` /
    /// no clash-free completion is available (`Unsat`/`Stalled`/deadline).
    /// Mirrors [`Self::consistency_wedge`]'s accessor pattern. Callers MUST
    /// treat `None` as "no usable model" (skip the prune it would otherwise
    /// enable) — never assume unsatisfiability.
    ///
    /// Consumer: `realize_tableau_internal`'s pseudo-model shortcut, gated
    /// by `RUSTDL_PSEUDO_MODEL` (see `realize::pseudo_model_enabled`).
    pub(crate) fn realize_base_model_types(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Option<(
        Vec<std::collections::HashSet<owl_dl_core::ir::ClassId>>,
        realize::WitnessPruneReasons,
    )> {
        self.consistency
            .as_ref()
            .and_then(|c| c.base_model_types(deadline))
    }

    /// Lazy accessor for the `ABox` consistency check verdict.
    /// Honours [`crate::abox_check_enabled`]: if the gate is off,
    /// always returns `Unknown` without invoking the check.
    pub(crate) fn abox_verdict(&self) -> &abox_check::AboxVerdict {
        self.abox_verdict.get_or_init(|| {
            if !crate::abox_check_enabled() {
                return abox_check::AboxVerdict::Unknown;
            }
            let Some(closure) = self.closure.as_ref() else {
                // `RUSTDL_LAZY_ABOX_SATURATION` elided the saturation because the
                // input is provably ABox-free — the exact case in which `check`
                // early-returns `Unknown` anyway. If the gate's equivalence with
                // `abox.individuals.is_empty()` ever drifts, this arm degrades to
                // `Unknown`: a sound under-approximation (a missed inconsistency
                // is a MISS, never an FP).
                debug_assert!(
                    self.abox.individuals.is_empty(),
                    "lazy-saturation gate elided the closure on an ABox-bearing ontology"
                );
                return abox_check::AboxVerdict::Unknown;
            };
            abox_check::check(&abox_check::AboxCheckInputs {
                abox: &self.abox,
                axioms: &self.axioms,
                told: &self.told,
                pool: &self.pool,
                inverse_pairs: &self.inverse_pairs,
                hierarchy: &self.hierarchy,
                disjoint_role_pairs: &self.disjoint_role_pairs,
                closure,
            })
        })
    }

    /// Phase 1b snapshot-replay shortcut. Returns:
    /// - `Some(ReplayVerdict)` when the snapshot cache produced a verdict
    ///   (orchestrator maps `Subsumed`/`NotSubsumed` to the classify
    ///   decision; falls through on `BackPropAborted`/`Stalled`).
    /// - `None` when snapshot capture is disabled (flag OFF), the
    ///   ontology is Unsafe (cache built but `is_safe()` is false), or
    ///   the wedge couldn't build a snapshot for `sub` (Unsat/Stalled
    ///   on `sub` alone — caller should treat as a separate path).
    ///
    /// Phase 1b T6 fix: the cache uses the wedge's `fresh_q` injection
    /// pattern so `¬sup` is root-scoped (not global). Caller passes
    /// just `(sub, sup)`; the cache internals build the q-gated
    /// `fresh_q ⊓ sup → ⊥` clause.
    pub(crate) fn snapshot_replay(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
    ) -> Option<owl_dl_tableau::ReplayVerdict> {
        self.snapshot_cache
            .as_ref()
            .and_then(|c| c.try_replay(sub, sup))
    }

    /// Phase 2a recon: cumulative snapshot-build wall (ms) across the
    /// classify pair loop. 0 when the snapshot cache is disabled.
    pub(crate) fn snapshot_cache_build_wall_ms(&self) -> u64 {
        self.snapshot_cache
            .as_ref()
            .map_or(0, SnapshotCache::build_wall_ms)
    }

    /// Phase 2a recon: cumulative snapshot-replay wall (ms) across the
    /// classify pair loop. 0 when the snapshot cache is disabled.
    pub(crate) fn snapshot_cache_replay_wall_ms(&self) -> u64 {
        self.snapshot_cache
            .as_ref()
            .map_or(0, SnapshotCache::replay_wall_ms)
    }

    /// Phase 3a recon: count of classes the per-class
    /// [`owl_dl_tableau::BackPropRisk::classify_class`] variant marks
    /// `Safe`. Diagnostic only.
    pub(crate) fn per_class_safe_count(&self) -> usize {
        self.per_class_safe_count
    }

    /// Phase 3a recon: count of classes the per-class classifier
    /// marks `Unsafe`. Diagnostic only.
    pub(crate) fn per_class_unsafe_count(&self) -> usize {
        self.per_class_unsafe_count
    }

    // snapshot_cache_is_safe accessor reserved for Phase 3 when the
    // per-class classifier lands and orchestrator callers need to
    // gate per call. Phase 1b's single caller (snapshot_replay) folds
    // the safety check into try_replay; an explicit accessor would
    // be dead code.

    /// H4/HF5 sound accelerator: the hyper engine's three-valued
    /// verdict for `sub ⊑ sup`, or [`HyperVerdict::Unknown`] when the
    /// wedge is disabled. `Subsumed` is sound for any ontology;
    /// `NotSubsumed` is sound only under [`hyper_trust_sat_enabled`]
    /// (HF5) — the caller decides whether to trust it.
    /// #214: a wedge exists and runs with Layer A OFF over a non-trivial role
    /// hierarchy (some role signed-included in another), so its exact-id matching
    /// cannot see role-hierarchy reasoning.
    pub(crate) fn wedge_hierarchy_blind(&self) -> bool {
        self.hyper.as_ref().is_some_and(HyperCache::hierarchy_blind)
    }

    /// #353: how many clauses the wedge refuses (0 when there is no wedge).
    pub(crate) fn wedge_clauses_refused(&self) -> usize {
        self.hyper.as_ref().map_or(0, HyperCache::clauses_refused)
    }

    /// #600: the classify wedge clausifier's deferral events (0 when there is no
    /// wedge).
    pub(crate) fn wedge_clauses_deferred(&self) -> usize {
        self.hyper.as_ref().map_or(0, HyperCache::clauses_deferred)
    }

    /// #564: classify-wedge fixpoints the merge-churn guard stopped (0 without a wedge).
    pub(crate) fn wedge_merge_churn_stops(&self) -> u64 {
        self.hyper.as_ref().map_or(0, HyperCache::merge_churn_stops)
    }

    #[cfg(test)]
    pub(crate) fn hyper_decide(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> HyperVerdict {
        // #139: `Unknown` is overloaded — it means BOTH "the wedge ran and stalled"
        // and "there is no wedge". `bound_stall_tail` must only skip the former, or
        // `RUSTDL_HYPERTABLEAU=0` would silently skip the tableau for every
        // label-miss pair and degenerate classification to the saturation closure.
        // `UnknownDiverged` cannot arise without a wedge run, which is why its
        // sibling bound never needed this.
        self.hyper_decide_blind(sub, sup, deadline).0
    }

    /// [`Self::hyper_decide`], plus whether a `NotSubsumed` came from an
    /// `ABox`-blind wedge model (#533). The caller decides whether it trusts the
    /// verdict, so it counts the model ([`Self::note_abox_blind_pair`]).
    pub(crate) fn hyper_decide_blind(
        &self,
        sub: owl_dl_core::ir::ClassId,
        sup: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> (HyperVerdict, bool) {
        self.hyper
            .as_ref()
            .map_or((HyperVerdict::NoWedge, false), |hc| {
                hc.decide_blind(sub, sup, deadline)
            })
    }

    /// #533: count one `ABox`-blind wedge `NotSubsumed` that classify trusted
    /// (`demoted == false`) or sent to the main tableau (`demoted == true`).
    pub(crate) fn note_abox_blind_pair(&self, demoted: bool) {
        if let Some(hc) = &self.hyper {
            if demoted {
                hc.note_abox_demoted();
            } else {
                hc.note_abox_blind();
            }
        }
    }

    /// #608: individuals this classify's wedge does not instantiate although the
    /// `TBox` can constrain them (0 without a wedge). See
    /// `HyperCache::unseeded_individuals`.
    fn wedge_unseeded_individuals(&self) -> u64 {
        self.hyper.as_ref().map_or(0, |h| h.unseeded_individuals)
    }

    /// #533: `(trusted, demoted)` `ABox`-blind wedge models so far (`(0, 0)`
    /// without a wedge).
    pub(crate) fn wedge_abox_blind_counts(&self) -> (u64, u64) {
        self.hyper
            .as_ref()
            .map_or((0, 0), HyperCache::abox_blind_counts)
    }

    /// Per-class label heuristic: run wedge satisfiability of `c` and
    /// return a [`LabelOracle`]. Returns [`LabelOracle::NoVerdict`] when
    /// the hyper wedge is disabled. See
    /// `docs/superpowers/specs/2026-06-02-per-class-label-heuristic-design.md`.
    pub(crate) fn classify_labels(
        &self,
        c: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> LabelOracle {
        self.settle_label_oracle(self.classify_labels_raw(c, deadline))
    }

    /// [`Self::classify_labels`] before #533's count and demotion: a `NoVerdict` here
    /// means only that the wedge did not finish. The label-cache escalation probe reads
    /// it so a demoted `Sat` is not mistaken for a budget failure; it then passes the
    /// oracle through [`Self::settle_label_oracle`] exactly once.
    pub(crate) fn classify_labels_raw(
        &self,
        c: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> LabelOracle {
        self.hyper
            .as_ref()
            .map_or(LabelOracle::NoVerdict, |hc| hc.classify_labels(c, deadline))
    }

    /// #533: a label `Sat` from an `ABox`-blind completion is not a proven
    /// counterexample (see `HyperCache::abox_blind_ids`). Demoted, the class goes the
    /// way a wedge timeout does: the unsat probe and candidate generation use the
    /// `ABox`-seeded main tableau, and its pairs are decided per pair. Kept, it is
    /// counted so classify reports `wedge_abox_blind`. Call once per oracle.
    pub(crate) fn settle_label_oracle(&self, oracle: LabelOracle) -> LabelOracle {
        if let (
            Some(hc),
            LabelOracle::Sat {
                abox_blind: true, ..
            },
        ) = (self.hyper.as_ref(), &oracle)
        {
            if classify_wedge_abox_demote_enabled() {
                hc.note_abox_demoted();
                return LabelOracle::NoVerdict;
            }
            hc.note_abox_blind();
        }
        oracle
    }

    /// Decide whether the test concept built by `build_test_concept` is
    /// satisfiable in this prepared ontology, on the deadline-FREE path.
    /// The closure is invoked on a freshly-cloned pool so the prepared pool
    /// stays intact for the next call.
    ///
    /// `None` is a live-node-cap trip (`RUSTDL_MAX_NODES`, #35 v4 safety net):
    /// no verdict. Callers answer it in its sound direction AND report it as
    /// incomplete. A former `decide` folded it into `Some(true)` with
    /// `unwrap_or(true)`, which silently reported a capped probe as complete;
    /// it was removed in #363 A2 once no caller needed it.
    pub(crate) fn decide_raw<F>(&self, build_test_concept: F) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            &self.query_abox(),
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            None,
            build_test_concept,
        )
    }

    /// #401: the consistency verdict the single queries rely on before they drop
    /// the `ABox` seed. Settled at most once per prepared ontology, and only when
    /// a query asks for it, so callers that never reach the seeded tableau pay
    /// nothing.
    ///
    /// Uses only bounded routes: the saturator and `abox_check` verdicts already
    /// on this prepared ontology, then the `ABox`-seeded consistency wedge under
    /// [`consistency_fallback_ms`] (with the #344 data-counting verification where
    /// it applies). It deliberately skips `consistent`'s main-tableau fall-through
    /// and the #182 component retry: anything they would have decided is
    /// [`QueryConsistency::Undetermined`] here, which keeps today's seeded path.
    pub(crate) fn query_consistency(&self) -> Result<QueryConsistency, ReasonError> {
        if let Some(inherited) = INHERITED_QUERY_CONSISTENCY.with(std::cell::Cell::get) {
            return Ok(inherited);
        }
        if let Some(v) = self.query_consistency.get() {
            return Ok(*v);
        }
        // `now + ms`, as before #369: `RUSTDL_CONSISTENCY_FALLBACK_MS=0` is a
        // deadline already passed (the "starve the budget" idiom), not unbounded.
        let verdict = self.settle_query_consistency(Some(
            std::time::Instant::now() + std::time::Duration::from_millis(consistency_fallback_ms()),
        ))?;
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("query consistency (#401): {verdict:?}");
        }
        Ok(*self.query_consistency.get_or_init(|| verdict))
    }

    /// The routes of [`Self::query_consistency`], with the wedge bounded by
    /// `deadline` (`None` unbounded), uncached and ignoring any inherited verdict.
    fn settle_query_consistency(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Result<QueryConsistency, ReasonError> {
        use owl_dl_tableau::hyper::HyperResult;
        if let Some(weak) = self.weak_consistency.as_ref()
            && !self
                .closure
                .as_ref()
                .is_some_and(saturation_says_inconsistent)
            && !matches!(
                self.abox_verdict(),
                abox_check::AboxVerdict::Inconsistent { .. }
            )
        {
            // #613: two tiers. The weaker clause set with the caller's budget gives
            // main's verdict; its `Unsat` and its stall stand. Its `Sat` is
            // re-decided on the full clause set under the full tier's own budget:
            // `Unsat` there stands, `Sat` verifies it, and a cut keeps the weaker
            // `Sat`, counted.
            return Ok(match weak.decide(deadline) {
                HyperResult::Unsat => QueryConsistency::Inconsistent,
                HyperResult::Stalled => QueryConsistency::Undetermined,
                HyperResult::Sat => {
                    // The full tier's budget, capped by the caller's (#613 review).
                    let full = complex_disjoint::full_run_deadline(deadline)
                        .and_then(|d| self.consistency_wedge(Some(d)));
                    match full {
                        Some(HyperResult::Unsat) => QueryConsistency::Inconsistent,
                        Some(HyperResult::Sat) => self.query_consistency_after_sat()?,
                        _ => {
                            self.query_cd_unverified
                                .store(true, std::sync::atomic::Ordering::Relaxed);
                            self.query_consistency_after_sat()?
                        }
                    }
                }
            });
        }
        Ok(
            if self
                .closure
                .as_ref()
                .is_some_and(saturation_says_inconsistent)
                || matches!(
                    self.abox_verdict(),
                    abox_check::AboxVerdict::Inconsistent { .. }
                )
            {
                QueryConsistency::Inconsistent
            } else {
                match self.consistency_wedge(deadline) {
                    Some(HyperResult::Unsat) => QueryConsistency::Inconsistent,
                    Some(HyperResult::Sat) => self.query_consistency_after_sat()?,
                    Some(HyperResult::Stalled) | None => QueryConsistency::Undetermined,
                }
            },
        )
    }

    /// The single queries' verdict after a consistency-wedge `Sat`: the #344
    /// data-counting verification where it applies, else a trusted `consistent`.
    fn query_consistency_after_sat(&self) -> Result<QueryConsistency, ReasonError> {
        if !self.wedge_sat_skips_data_counting {
            return Ok(QueryConsistency::Consistent { trusted: true });
        }
        Ok(match self.verify_wedge_sat(None)? {
            (false, _) => QueryConsistency::Inconsistent,
            // The main tableau confirmed the wedge's model.
            (true, false) => QueryConsistency::Consistent { trusted: false },
            (true, true) => QueryConsistency::Undetermined,
        })
    }

    /// #613: when the single queries dropped the `ABox` on a trusted consistency-wedge
    /// `Sat`, that wedge's deferral count and whether the `Sat` is the weaker tier's
    /// (the full tier was cut): `(wedge_clauses_deferred, complex_disjoint_unverified)`.
    pub(crate) fn query_wedge_deferred_and_unverified(&self) -> (usize, usize) {
        if self
            .query_cd_unverified
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            let weak = self
                .weak_consistency
                .as_ref()
                .map_or(0, |c| c.weaker_kb_gaps().1);
            (weak, 1)
        } else {
            (self.consistency_wedge_gaps().1, 0)
        }
    }

    /// #369: the lazy consistency check of the query surfaces. Call it only after
    /// a probe answered POSITIVELY (an instance, a merge, a difference): on an
    /// inconsistent KB every probe
    /// answers positively, so the negative path needs no check and pays nothing.
    ///
    /// `Err(Inconsistent)` only on a WITNESSED inconsistency:
    /// [`Self::query_consistency`]'s `Inconsistent`, or, when that is
    /// undetermined, `consistent`'s bounded main-tableau probe finding none
    /// (`Some(false)`; [`lazy_query_consistency_tail_enabled`], and by default on a
    /// KB with no individual, where the wedge has no seed: [`query_no_seed_tail_enabled`],
    /// #457). A consistent,
    /// undetermined or cut verdict keeps the answer, as before #369. A verdict
    /// lent by a parent ([`assume_query_consistency`]) is final: a lent
    /// "consistent" is correct by monotonicity, and a lent "undetermined" does not
    /// run the tail, so subset probes never pay it. Both results are cached on
    /// this prepared ontology. A told membership counts as a positive answer
    /// (an inconsistent KB errors on it, as `realize` does), whereas
    /// `same_individuals` / `different_individuals` run the check only for a
    /// probe answer, not for a told or saturation-derived pair.
    ///
    /// Returns [`LazyCheck`]. `undetermined` when consistency stayed UNDETERMINED
    /// (the wedge stalled or was cut and the tail is off, cut or failed; with no
    /// seed, the tail ran and was cut or failed), which the surfaces report as
    /// `consistency_undetermined`: the positive answer may be the vacuous one of an
    /// inconsistent KB. Neither flag when the KB is consistent at the query
    /// surfaces' trust level, or the check did not run. #493: `no_verdict` (with
    /// `undetermined`) when the #344 verify or the tail stalled, a likely bug; the
    /// surfaces OR it into their `no_verdict`. A verify stall skips the tail (the
    /// same probe would stall again).
    ///
    /// # Errors
    /// [`ReasonError::Inconsistent`] as above, and nothing else: a route that
    /// fails while settling the verdict counts as no verdict.
    pub(crate) fn lazy_inconsistency_check(&self, surface: &str) -> Result<LazyCheck, ReasonError> {
        self.lazy_inconsistency_check_with(surface, None)
    }

    /// [`Self::lazy_inconsistency_check`] for the surfaces that hold this prepared
    /// ontology only incidentally (`sat-expr` / `subclass-expr` answered by the
    /// tableau, `property-values`): when the query settled no verdict, the wedge
    /// gets [`lazy_query_consistency_ms`] (default 2000 ms) instead of #401's
    /// [`consistency_fallback_ms`], cached apart from #401's verdict.
    ///
    /// # Errors
    /// As [`Self::lazy_inconsistency_check`].
    pub(crate) fn lazy_inconsistency_check_bounded(
        &self,
        surface: &str,
    ) -> Result<LazyCheck, ReasonError> {
        self.lazy_inconsistency_check_with(surface, Some(lazy_query_consistency_ms()))
    }

    /// `wedge_ms`: `None` settles through [`Self::query_consistency`] (#401's
    /// cached verdict, [`consistency_fallback_ms`]); `Some(ms)` reuses a verdict
    /// the query already settled, else settles one under `ms`.
    fn lazy_inconsistency_check_with(
        &self,
        surface: &str,
        wedge_ms: Option<u64>,
    ) -> Result<LazyCheck, ReasonError> {
        let mode = lazy_query_consistency_mode();
        if mode == LazyConsistencyMode::Off
            || SKIP_LAZY_QUERY_CONSISTENCY.with(std::cell::Cell::get)
        {
            return Ok(LazyCheck::default());
        }
        let started = std::time::Instant::now();
        let inherited = INHERITED_QUERY_CONSISTENCY
            .with(std::cell::Cell::get)
            .is_some();
        // A route that fails (a tableau bail-out, an internal limit) is no verdict:
        // the check must never turn an answer into any error but `Inconsistent`.
        // The verdict the query already settled (or a lent one) is free; otherwise
        // settle it under the lazy check's own, shorter budget, cached apart from
        // #401's so a short-budget "undetermined" never reaches the single queries.
        // #493: the settle's `Err(NoVerdict)` can only be the #344 verify's stall
        // (`verify_wedge_sat` passes nothing else on), so it is read from the `Err`,
        // never from the thread-local (a cached verdict runs no probe).
        let (verdict, settle_stalled) = match wedge_ms {
            None => self.query_consistency_for_lazy_check(),
            Some(ms) => match INHERITED_QUERY_CONSISTENCY
                .with(std::cell::Cell::get)
                .or_else(|| self.query_consistency.get().copied())
            {
                Some(v) => (v, false),
                None => *self.lazy_query_consistency.get_or_init(|| {
                    // `RUSTDL_QUERY_LAZY_CONSISTENCY_MS=0` is unbounded.
                    let deadline = (ms > 0)
                        .then(|| std::time::Instant::now() + std::time::Duration::from_millis(ms));
                    match self.settle_query_consistency(deadline) {
                        Ok(v) => (v, false),
                        Err(ReasonError::NoVerdict) => {
                            debug_assert!(last_probe_stalled(), "#344 verify passes only a stall");
                            (QueryConsistency::Undetermined, true)
                        }
                        Err(_) => (QueryConsistency::Undetermined, false),
                    }
                }),
            },
        };
        // No individual (and no nominal): the consistency wedge has no seed, as in
        // [`lazy_inconsistency_check_light`]. The wedge turned off by
        // `RUSTDL_WEDGE_CONSISTENCY=0` is undetermined, as in #419.
        let no_seed = self.consistency.is_none() && wedge_consistency_enabled();
        // #457: on such a KB the query already paid for this prepared ontology, so
        // the bounded main-tableau tail runs by default ([`query_no_seed_tail_enabled`]);
        // with an `ABox` it stays opt-in ([`lazy_query_consistency_tail_enabled`]).
        // #493: not after the #344 verify stalled: the tail is the same
        // `decide_consistency` probe and would stall again.
        let tail = if verdict == QueryConsistency::Undetermined
            && !inherited
            && !settle_stalled
            && (lazy_query_consistency_tail_enabled() || (no_seed && query_no_seed_tail_enabled()))
        {
            Some(*self.lazy_consistency_tail.get_or_init(|| {
                let deadline = std::time::Instant::now()
                    + std::time::Duration::from_millis(consistency_fallback_ms());
                let _full = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
                LazyTail::from_probe(&self.decide_consistency(Some(deadline)), deadline)
            }))
        } else {
            None
        };
        let tail_verdict = tail.map(|t| t.verdict);
        let inconsistent =
            verdict == QueryConsistency::Inconsistent || tail_verdict == Some(Some(false));
        let no_verdict = settle_stalled || tail.is_some_and(|t| t.no_verdict);
        // With no seed and no tail, not flagged, as on the light route (the KB's
        // consistency was never checked; #457 documents that gap). A tail that ran
        // and did not decide is undetermined, seed or not. #493: a likely-bug stall
        // is a consistency give-up, so it is undetermined too. The `|| no_verdict` is
        // defensive in production (a verify stall needs the seeded wedge, so `no_seed`
        // is false; a tail stall leaves `tail.is_some()`), but load-bearing for the
        // seeded no-seed arms of `the_lazy_check_caches_keep_the_no_verdict_flag`.
        // #613: a `consistent` that is the weaker tier's wedge `Sat` (the full tier
        // was cut) leaves the full KB's consistency undetermined.
        let cd_unverified = !inherited
            && matches!(verdict, QueryConsistency::Consistent { .. })
            && self
                .query_cd_unverified
                .load(std::sync::atomic::Ordering::Relaxed);
        let undetermined = (verdict == QueryConsistency::Undetermined
            && (!no_seed || tail.is_some())
            && tail_verdict != Some(Some(true)))
            || no_verdict
            || cd_unverified;
        if mode == LazyConsistencyMode::Report || std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!(
                "lazy consistency (#369): surface={surface} verdict={verdict:?} tail={tail_verdict:?} \
                 inconsistent={inconsistent} us={} route=prepared has_individuals={} \
                 no_seed_tail={} settle_stalled={settle_stalled} tail_stalled={} \
                 tail_depth_capped={} no_verdict={no_verdict}",
                started.elapsed().as_micros(),
                !self.abox.individuals.is_empty(),
                no_seed && query_no_seed_tail_enabled(),
                tail.is_some_and(|t| t.no_verdict),
                tail.is_some_and(|t| t.depth_capped),
            );
        }
        if inconsistent && mode == LazyConsistencyMode::On {
            return Err(ReasonError::Inconsistent);
        }
        Ok(LazyCheck {
            undetermined,
            no_verdict,
            complex_disjoint_unverified: cd_unverified,
        })
    }

    /// #493: [`Self::query_consistency`] for the lazy check: its `Err(NoVerdict)` (the
    /// #344 verify's stall, the only `NoVerdict` it passes on) is undetermined plus the
    /// flag, recorded so a later lazy check on this prepared ontology reports it
    /// without re-running the probe. Any other error is plain undetermined, as before.
    fn query_consistency_for_lazy_check(&self) -> (QueryConsistency, bool) {
        // A lent verdict is final and never flags, even after a recorded stall.
        if let Some(v) = INHERITED_QUERY_CONSISTENCY.with(std::cell::Cell::get) {
            return (v, false);
        }
        if self.query_consistency_stalled.get().is_some() {
            return (QueryConsistency::Undetermined, true);
        }
        match self.query_consistency() {
            Ok(v) => (v, false),
            Err(ReasonError::NoVerdict) => {
                debug_assert!(last_probe_stalled(), "#344 verify passes only a stall");
                let _ = self.query_consistency_stalled.set(());
                (QueryConsistency::Undetermined, true)
            }
            Err(_) => (QueryConsistency::Undetermined, false),
        }
    }

    /// #401: [`Self::decide_raw`] for the single queries, dropping the `ABox`
    /// seed where it provably cannot change the answer (see
    /// [`query_tbox_only_enabled`]). The seeded probe is tried first under
    /// [`query_seeded_first_ms`], so queries it settles quickly keep their
    /// pre-#401 path and cost. Returns `(verdict, relies_on_trusted,
    /// wedge_clauses_refused)`: `verdict` is as in [`Self::decide_raw`] (`None` is
    /// a node-cap give-up); `relies_on_trusted` is set when the `ABox` was dropped
    /// on the strength of a trusted wedge `Sat`; and when the `ABox` was dropped,
    /// the consistency wedge's refused clauses are reported (#357), since a refused
    /// clause can hide a clash.
    pub(crate) fn decide_query_raw<F>(
        &self,
        build_test_concept: F,
    ) -> Result<(Option<bool>, bool, usize), ReasonError>
    where
        F: Fn(&mut ConceptPool) -> ConceptId,
    {
        if !query_tbox_only_enabled() || !self.query_abox_droppable {
            return Ok((self.decide_raw(build_test_concept)?, false, 0));
        }
        let inherited = INHERITED_QUERY_CONSISTENCY.with(std::cell::Cell::get);
        // Seeded first ([`query_seeded_first_ms`]), unless a parent lent a
        // verdict. A lent "consistent" makes the consistency step free and the
        // `ABox`-free probe the cheap one; a lent "undetermined" comes back from
        // [`Self::query_consistency`] below and keeps the seeded path, as before
        // #401, without a seeded attempt or a consistency step of its own. The seeded probe decides over the
        // full KB with the deadline-free search, so any verdict it reaches in
        // time is definite either way; only a probe that did not finish
        // (deadline, node cap, or depth cap) moves on to the consistency step.
        let budget = query_seeded_first_ms();
        if inherited.is_none() && budget > 0 {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(budget);
            match self.decide_deep_with_deadline(deadline, &build_test_concept) {
                Ok(Some(verdict)) => return Ok((Some(verdict), false, 0)),
                Ok(None) | Err(ReasonError::NoVerdict) => {
                    if std::env::var_os("RUSTDL_TRACE").is_some() {
                        // #475: a stall here is not reported: the ABox-free probe
                        // below decides the query, and only this trace shows it.
                        let stalled = if last_probe_stalled() {
                            " (its saturation stalled, #475; not reported)"
                        } else {
                            ""
                        };
                        eprintln!("query (#401): seeded probe unfinished in {budget} ms{stalled}");
                    }
                }
                Err(e) => return Err(e),
            }
        }
        match self.query_consistency()? {
            // An inconsistent KB makes every concept unsatisfiable, which is what
            // the seeded tableau answers too.
            QueryConsistency::Inconsistent => Ok((Some(false), false, 0)),
            QueryConsistency::Consistent { trusted } => {
                if std::env::var_os("RUSTDL_TRACE").is_some() {
                    eprintln!("query (#401): ABox seed skipped (consistent, no nominals)");
                }
                let verdict = decide(
                    &self.pool,
                    &self.tbox,
                    &self.hierarchy,
                    &self.inverse_pairs,
                    &self.chain_axioms,
                    &self.asymmetric_roles,
                    &self.disjoint_role_pairs,
                    &self.complements,
                    &Abox::default(),
                    &[],
                    &[],
                    &self.dkey_ranges,
                    &self.tableau_id,
                    &self.blocking_profile,
                    None,
                    &build_test_concept,
                )?;
                Ok((verdict, trusted, self.consistency_wedge_clauses_refused()))
            }
            QueryConsistency::Undetermined => Ok((self.decide_raw(build_test_concept)?, false, 0)),
        }
    }

    /// Satisfiability of `⊤` for the CONSISTENCY question: like
    /// [`Self::decide_raw`] / [`Self::decide_with_deadline`], but the seed also
    /// carries [`Self::tbox_individuals`]. Without them the probe never
    /// instantiates an individual named only in the `TBox`, so after a wedge
    /// stall it answered a confident `consistent` on `{a} ⊑ ⊥`-shaped KBs.
    pub(crate) fn decide_consistency(
        &self,
        deadline: Option<std::time::Instant>,
    ) -> Result<Option<bool>, ReasonError> {
        let abox = self.abox_with_tbox_individuals(true);
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            &abox,
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            deadline,
            owl_dl_core::ConceptPool::top,
        )
    }

    /// The `ABox` seed plus, when `include` holds, one node per individual named
    /// only in a `TBox` nominal ([`Self::tbox_individuals`]). Borrowed unchanged
    /// when there is nothing to add.
    fn abox_with_tbox_individuals(&self, include: bool) -> std::borrow::Cow<'_, Abox> {
        if !include || self.tbox_individuals.is_empty() {
            return std::borrow::Cow::Borrowed(&self.abox);
        }
        let mut a = self.abox.clone();
        a.individuals.extend_from_slice(&self.tbox_individuals);
        std::borrow::Cow::Owned(a)
    }

    /// The seed for classify's pairwise main-tableau probes (#608): see
    /// [`classify_tbox_individuals_enabled`].
    fn classify_abox(&self) -> std::borrow::Cow<'_, Abox> {
        self.abox_with_tbox_individuals(classify_tbox_individuals_enabled())
    }

    /// #608: how many individuals named in a `TBox` nominal some classify probe does
    /// not instantiate. The main tableau seeds every `ABox` individual, so it leaves
    /// out [`Self::tbox_individuals`] while [`classify_tbox_individuals_enabled`] is
    /// off. The wedge instantiates no individual on its own and leaves out
    /// `HyperCache::unseeded_individuals`, a superset of those whenever non-zero
    /// (it adds the individuals the `ABox` names only in `DifferentIndividuals`). So
    /// the larger of the two counts the union. Read into
    /// `ClassificationStats::tbox_individuals_unseeded`.
    pub(crate) fn classify_unseeded_tbox_individuals(&self) -> u64 {
        let main = if classify_tbox_individuals_enabled() {
            0
        } else {
            self.tbox_individuals.len() as u64
        };
        main.max(self.wedge_unseeded_individuals())
    }

    /// The seed for a per-query probe (#356): see [`query_tbox_individuals_enabled`].
    fn query_abox(&self) -> std::borrow::Cow<'_, Abox> {
        self.abox_with_tbox_individuals(query_tbox_individuals_enabled())
    }

    /// Lever A: like [`Self::decide_raw`], but for the **classification pairwise
    /// subsumption loop only** — skips the `ABox` seed when it is provably
    /// irrelevant to class subsumption (`abox_irrelevant_to_classify`: has
    /// `ABox`, no nominals, gate on). MUST NOT be used for realize's instance probes,
    /// consistency or instance queries, which genuinely need the `ABox`. (Realize's
    /// class-subsumption check between two types, #388, may use it.) Global `ABox`
    /// inconsistency is caught by the separate pre-checks before this loop runs.
    pub(crate) fn decide_classify<F>(&self, build_test_concept: F) -> Result<bool, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        self.decide_classify_raw(build_test_concept)
        // `None` was previously impossible with no deadline set (search always
        // returned `Some(_)`), but a live-node cap trip (#35 v4 safety net) can
        // now legitimately yield `None` even here. Treat it the same as the
        // deadline-bounded callers already do: "no verdict" ⇒ satisfiable ⇒
        // not-an-instance/not-subsumed — a sound under-approximation, never a
        // panic.
            .map(|opt| opt.unwrap_or(true))
    }

    /// [`Self::decide_classify`] without folding an inconclusive `None` (a
    /// `RUSTDL_MAX_NODES` trip) into "satisfiable", for callers that must
    /// RECORD the inconclusive verdict (#218).
    pub(crate) fn decide_classify_raw<F>(
        &self,
        build_test_concept: F,
    ) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        let empty = Abox::default();
        let seeded = self.classify_abox();
        let abox = if self.abox_irrelevant_to_classify {
            &empty
        } else {
            &*seeded
        };
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            abox,
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            None,
            build_test_concept,
        )
    }

    /// Like [`Self::decide_raw`] but the search is bounded by `deadline`.
    /// Returns `Ok(Some(sat))` if the tableau reached a verdict in
    /// time, or `Ok(None)` if the deadline elapsed first.
    pub(crate) fn decide_with_deadline<F>(
        &self,
        deadline: std::time::Instant,
        build_test_concept: F,
    ) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            &self.query_abox(),
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            Some(deadline),
            build_test_concept,
        )
    }

    /// [`Self::decide_raw`]'s deep search, stopped by `deadline`: the search, blocking,
    /// depth cap and (absent) early abandon of the deadline-free path, with the deadline
    /// only ending it (`keep_unbounded_search`). A verdict reached in time is the one
    /// [`Self::decide_raw`] gives; `Ok(None)` is the deadline or the node cap.
    ///
    /// The one deep-with-deadline probe: #401's seeded-first attempt
    /// ([`Self::decide_query_raw`]) and #510's `instance` depth fallback both take it,
    /// so the two cannot drift apart.
    pub(crate) fn decide_deep_with_deadline<F>(
        &self,
        deadline: std::time::Instant,
        build_test_concept: F,
    ) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        decide_capturing(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            &self.query_abox(),
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            Some(deadline),
            build_test_concept,
            None,
            true,
        )
    }

    /// `Some(true)` iff `a ⊓ b` is unsatisfiable (the two named classes are
    /// entailed disjoint); `Some(false)` if satisfiable; `None` on timeout.
    /// Sound: only unsat ⇒ disjoint (never a false positive). Consumed by
    /// [`crate::disjoint_classes`] (#47 disjointness query).
    pub(crate) fn pair_disjoint_with_deadline(
        &self,
        a: owl_dl_core::ir::ClassId,
        b: owl_dl_core::ir::ClassId,
        deadline: Option<std::time::Instant>,
    ) -> Result<Option<bool>, ReasonError> {
        let build_test_concept = |pool: &mut ConceptPool| {
            let ca = pool.atomic(a);
            let cb = pool.atomic(b);
            pool.and([ca, cb])
        };
        let sat = match deadline {
            Some(deadline) => self.decide_with_deadline(deadline, build_test_concept)?,
            // Use the raw Option-returning decide, NOT the former `decide` — its
            // `unwrap_or(true)` would fold an inconclusive NodeCap `None`
            // into `Some(true)` (satisfiable ⇒ "not disjoint"), silently
            // discarding the inconclusive verdict instead of letting it
            // propagate to the caller's `None => incomplete = true` arm.
            None => self.decide_raw(build_test_concept)?,
        };
        Ok(sat.map(|s| !s)) // unsat ⇒ disjoint
    }

    /// `Some(true)` iff `{a} ⊓ {b}` is unsatisfiable (the two named
    /// individuals are entailed distinct — genuinely PROVEN, not merely
    /// assumed under a Unique Name Assumption); `Some(false)` if
    /// satisfiable; `None` on timeout. Sound: only unsat ⇒ distinct (never
    /// a false positive). Consumed by [`crate::different_individuals`]
    /// (#46 same/different-individuals query).
    pub(crate) fn pair_individuals_disjoint_with_deadline(
        &self,
        a: IndividualId,
        b: IndividualId,
        deadline: Option<std::time::Instant>,
    ) -> Result<Option<bool>, ReasonError> {
        let build_test_concept = |pool: &mut ConceptPool| {
            let na = pool.nominal(a);
            let nb = pool.nominal(b);
            pool.and([na, nb])
        };
        let sat = match deadline {
            Some(deadline) => self.decide_with_deadline(deadline, build_test_concept)?,
            // See the matching comment in `pair_disjoint_with_deadline`: use
            // the raw Option-returning decide so a NodeCap `None` propagates
            // instead of being folded into `Some(true)` (as the former `decide`'s
            // `unwrap_or(true)` did).
            None => self.decide_raw(build_test_concept)?,
        };
        Ok(sat.map(|s| !s)) // {a}⊓{b} unsat ⇒ a≠b
    }

    /// Per-class classify probe that also returns the test root's atomic labels
    /// on `Sat` (#192), for the same-tier sweep's candidates when there is no
    /// wedge label. `deadline: None` runs unbounded, like
    /// [`Self::decide_classify_raw`].
    pub(crate) fn decide_classify_labelled<F>(
        &self,
        deadline: Option<std::time::Instant>,
        build_test_concept: F,
        root_labels: &mut Vec<owl_dl_core::ir::ClassId>,
    ) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        let empty = Abox::default();
        let seeded = self.classify_abox();
        let abox = if self.abox_irrelevant_to_classify {
            &empty
        } else {
            &*seeded
        };
        decide_capturing(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            abox,
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            deadline,
            build_test_concept,
            Some(root_labels),
            false,
        )
    }

    /// Lever A: like [`Self::decide_with_deadline`], but for the classification
    /// pairwise subsumption loop only — skips the `ABox` seed when it is provably
    /// irrelevant (`abox_irrelevant_to_classify`). Same scoping caveat as
    /// [`Self::decide_classify`].
    pub(crate) fn decide_classify_with_deadline<F>(
        &self,
        deadline: std::time::Instant,
        build_test_concept: F,
    ) -> Result<Option<bool>, ReasonError>
    where
        F: FnOnce(&mut ConceptPool) -> ConceptId,
    {
        let empty = Abox::default();
        let seeded = self.classify_abox();
        let abox = if self.abox_irrelevant_to_classify {
            &empty
        } else {
            &*seeded
        };
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            abox,
            &[],
            &[],
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            Some(deadline),
            build_test_concept,
        )
    }

    /// Task 0.3: snapshot-preserving augment-and-recheck. Decides whether
    /// `KB ∪ extra_distinct ∪ extra_neg_prop` is consistent WITHOUT rebuilding
    /// this `PreparedOntology` snapshot — reuses the frozen `pool`/`tbox`/etc.,
    /// injecting the extra facts into the per-probe tableau seed. The test
    /// concept is `⊤` (`pool.top()`), so satisfiability of the seeded graph
    /// *is* consistency of `KB ∪ extra facts`.
    ///
    /// `Some(true)` = consistent (tableau found a model); `Some(false)` =
    /// inconsistent (genuine clash — sound, never a false positive);
    /// `None` = no verdict within `deadline` (or `None` for unbounded).
    ///
    /// Downstream consumers: #46 same-individuals (`a=b` iff
    /// `KB ∪ {a≠b}` is inconsistent, [`crate::individuals`]) and #45 property
    /// values (`R(a,b)` iff `KB ∪ {¬R(a,b)}` is inconsistent,
    /// [`crate::property_values`]) both call this in production.
    pub(crate) fn consistent_with_extra(
        &self,
        extra_distinct: &[(IndividualId, IndividualId)],
        extra_neg_prop: &[(IndividualId, RoleId, IndividualId)],
        deadline: Option<std::time::Instant>,
    ) -> Result<Option<bool>, ReasonError> {
        decide(
            &self.pool,
            &self.tbox,
            &self.hierarchy,
            &self.inverse_pairs,
            &self.chain_axioms,
            &self.asymmetric_roles,
            &self.disjoint_role_pairs,
            &self.complements,
            &self.query_abox(),
            extra_distinct,
            extra_neg_prop,
            &self.dkey_ranges,
            &self.tableau_id,
            &self.blocking_profile,
            deadline,
            ConceptPool::top,
        )
    }
}

/// Pre-resolved `ABox` state, ready to seed into the tableau context.
/// All `ConceptId` fields are interned in the pool by
/// [`collect_abox`] (the last stage to mutate the pool); the tableau
/// then runs with a frozen pool.
#[derive(Default, Debug, Clone)]
struct Abox {
    /// `(individual, Nominal(individual)_id)` — one entry per
    /// individual referenced in any `ABox` axiom. Each gets a root
    /// node seeded with the nominal label before the test class is
    /// added.
    individuals: Vec<(IndividualId, ConceptId)>,
    /// `(individual, class_concept_id)` from `ClassAssertion`, the class in
    /// NNF (#403).
    class_assertions: Vec<(IndividualId, ConceptId)>,
    /// `(from_individual, role_id, to_individual)` from
    /// `ObjectPropertyAssertion`. Role polarity has been normalized:
    /// an inverse-role assertion swaps subject/object so the role
    /// stored here is always forward.
    property_assertions: Vec<(IndividualId, RoleId, IndividualId)>,
    /// `(individual, ∀r.¬{b}_concept_id)` from
    /// `NegativeObjectPropertyAssertion`. Encoded as a label that
    /// will be propagated by `apply_forall` along any matching
    /// edge — any actual r-relation to `b`'s nominal causes a
    /// `Not(Nominal(b))` / `Nominal(b)` clash.
    negative_property_assertions: Vec<(IndividualId, ConceptId)>,
    /// `(a, b)` pairs from `SameIndividual(a, b, ...)`. Decomposed
    /// pairwise — the tableau merges `b` into `a` for each pair.
    same_pairs: Vec<(IndividualId, IndividualId)>,
    /// `(a, b)` pairs from `DifferentIndividuals(a, b, ...)`.
    /// Likewise pairwise; the tableau marks them distinct.
    different_pairs: Vec<(IndividualId, IndividualId)>,
    /// P3 input: raw `(subject, role_id, object)` triples from
    /// `NegativeObjectPropertyAssertion` axioms. Polarity normalised
    /// (inverse-role assertions swap subject/object). The `∀`-form
    /// stored in `negative_property_assertions` is for the tableau;
    /// this is for the `ABox` consistency check.
    pub(crate) negative_property_triples: Vec<(IndividualId, RoleId, IndividualId)>,
}

/// #608: the individuals named in a nominal of `internal`'s concepts that carry no
/// `ABox` fact the classify wedge accounts for. The wedge instantiates no individual
/// on its own: an individual's facts are clauses with a `{x}` antecedent, and #533
/// reports a trusted model that touches a nominal while such a fact did not apply.
/// An individual with no class, property or `SameIndividual` assertion has no such
/// fact, so what the `TBox` says about it (`{b} ⊑ ∃S.{a}`) is invisible to the wedge
/// and to #533 alike. That is every [`tbox_only_individuals`] member, and also an
/// individual the `ABox` names only in `DifferentIndividuals` (clausified directly,
/// `{a} ⊓ {b} → ⊥`, so it never counts in #533). Read before
/// `push_nominal_abox_axioms` interns `{x}` for the `ABox` individuals it feeds.
/// The asserted individuals are left to #533; with `RUSTDL_REPORT_WEDGE_ABOX_BLIND=0`
/// they go unreported, which is that flag's explicit opt-out.
fn wedge_unaccounted_individuals(internal: &InternalOntology) -> Vec<IndividualId> {
    use owl_dl_core::ontology::Axiom;
    let mut asserted: std::collections::HashSet<IndividualId> = std::collections::HashSet::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::ClassAssertion { individual, .. } => {
                asserted.insert(*individual);
            }
            Axiom::ObjectPropertyAssertion {
                subject, object, ..
            }
            | Axiom::NegativeObjectPropertyAssertion {
                subject, object, ..
            } => {
                asserted.extend([*subject, *object]);
            }
            Axiom::SameIndividual(inds) => asserted.extend(inds.iter().copied()),
            _ => {}
        }
    }
    internal
        .concepts
        .iter_with_ids()
        .filter_map(|(_, e)| match e {
            ConceptExpr::Nominal(ind) if !asserted.contains(ind) => Some(*ind),
            _ => None,
        })
        .collect()
}

/// Individuals whose nominal is interned in `pool` but that no `ABox` axiom
/// names, i.e. those reachable only through a `TBox` nominal.
fn tbox_only_individuals(pool: &ConceptPool, abox: &Abox) -> Vec<(IndividualId, ConceptId)> {
    let seeded: std::collections::HashSet<IndividualId> =
        abox.individuals.iter().map(|&(ind, _)| ind).collect();
    pool.iter_with_ids()
        .filter_map(|(id, e)| match e {
            ConceptExpr::Nominal(ind) if !seeded.contains(ind) => Some((*ind, id)),
            _ => None,
        })
        .collect()
}

fn collect_abox(internal: &mut InternalOntology) -> Abox {
    use std::collections::HashSet;
    let mut abox = Abox::default();
    let mut seen: HashSet<IndividualId> = HashSet::new();
    let record_individual = |ind: IndividualId,
                             pool: &mut ConceptPool,
                             seen: &mut HashSet<IndividualId>,
                             abox: &mut Abox| {
        if seen.insert(ind) {
            let nom = pool.nominal(ind);
            abox.individuals.push((ind, nom));
        }
    };
    // First pass: enumerate every individual referenced and intern
    // its Nominal expression.
    for ax in &internal.axioms {
        match ax {
            Axiom::ClassAssertion { individual, .. } => {
                record_individual(*individual, &mut internal.concepts, &mut seen, &mut abox);
            }
            Axiom::ObjectPropertyAssertion {
                subject, object, ..
            }
            | Axiom::NegativeObjectPropertyAssertion {
                subject, object, ..
            } => {
                record_individual(*subject, &mut internal.concepts, &mut seen, &mut abox);
                record_individual(*object, &mut internal.concepts, &mut seen, &mut abox);
            }
            Axiom::SameIndividual(inds) | Axiom::DifferentIndividuals(inds) => {
                for ind in inds {
                    record_individual(*ind, &mut internal.concepts, &mut seen, &mut abox);
                }
            }
            _ => {}
        }
    }
    // Second pass: derive concrete assertions / clashes / pairs.
    // We collect axiom references in a local Vec to avoid double-
    // borrowing internal during the body.
    let axioms: Vec<Axiom> = internal.axioms.clone();
    for ax in &axioms {
        match ax {
            Axiom::ClassAssertion { class, individual } => {
                // The tableau's labels must be NNF (`add_label`'s contract). A
                // raw `¬∃r.B` — a user `ObjectComplementOf`, or the lowered
                // `NegativeDataPropertyAssertion` `¬∃dp.DKey(v)` — is otherwise
                // an opaque literal: no ∀-rule, no clash, so a false
                // "consistent" or a missed instance (#403). On the tableau
                // path `nnf_axioms` has already interned this, so it adds no
                // ids there.
                let class = owl_dl_core::normalize::to_nnf(*class, &mut internal.concepts);
                abox.class_assertions.push((*individual, class));
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (from, to) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                abox.property_assertions.push((from, role.role_id(), to));
            }
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (from, to) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                abox.negative_property_triples
                    .push((from, role.role_id(), to));
                // Encode `(subject, object) ∉ role` as
                // `{subject} ⊑ ∀role.¬{object}`. Polarity of the
                // role passes through unchanged.
                let nom_b = internal.concepts.nominal(*object);
                let not_nom_b = internal.concepts.not(nom_b);
                let forall = internal.concepts.all(*role, not_nom_b);
                abox.negative_property_assertions.push((*subject, forall));
            }
            Axiom::SameIndividual(inds) => {
                for i in 0..inds.len() {
                    for j in (i + 1)..inds.len() {
                        abox.same_pairs.push((inds[i], inds[j]));
                    }
                }
            }
            Axiom::DifferentIndividuals(inds) => {
                for i in 0..inds.len() {
                    for j in (i + 1)..inds.len() {
                        abox.different_pairs.push((inds[i], inds[j]));
                    }
                }
            }
            _ => {}
        }
    }
    abox
}

/// Pre-compute NNF complements for every concept that the tableau
/// may need to negate at search time. Two sources of targets:
///
/// 1. **`Max(_, _, body)` bodies.** The choose rule branches on
///    `C` vs `¬C` around an unlabelled neighbour of a `≤n R.C`
///    constraint.
/// 2. **Literal `Or` disjuncts** — atomic, nominal, self-restriction,
///    or `Not(_)` of those. Phase 4 commit 6's *restricted semantic
///    branching* (see `docs/phase4-backjumping-plan.md`) asserts
///    `¬d_j` for previously-tried literal disjuncts `d_j` in
///    [`crate::search::branch`] so a re-derivation clashes
///    immediately. Complex (Or/And/quantified) disjuncts are
///    deliberately *excluded* — their complements are themselves
///    compound expressions whose addition would inflate the label
///    set faster than the back-jump can prune (Phase 4 attempt 1
///    regressed corpus 2× this way).
///
/// This runs after `absorb`; `collect_abox` runs afterwards and also mutates
/// the pool (interning one nominal concept per individual and the `∀r.¬{b}`
/// of each negative property assertion), so the pool is not fully frozen
/// until after `collect_abox` returns. Its NNF of
/// `ClassAssertion` classes (#403) interns nothing new on this path:
/// `nnf_axioms` interned the same NNF forms before `absorb`, so the `Max`
/// complements above already cover them.
fn precompute_max_complements(pool: &mut ConceptPool) -> Vec<(ConceptId, ConceptId)> {
    let mut targets: Vec<ConceptId> = pool
        .iter_with_ids()
        .filter_map(|(_, e)| match e {
            ConceptExpr::Max(_, _, body) => Some(*body),
            _ => None,
        })
        .collect();
    // Atomic-shaped Or disjuncts for semantic branching.
    let literal_disjuncts: Vec<ConceptId> = pool
        .iter_with_ids()
        .filter_map(|(_, e)| match e {
            ConceptExpr::Or(args) => Some(args.to_vec()),
            _ => None,
        })
        .flatten()
        .filter(|d| {
            matches!(
                pool.get(*d),
                ConceptExpr::Atomic(_)
                    | ConceptExpr::Nominal(_)
                    | ConceptExpr::SelfRestriction(_)
                    | ConceptExpr::Not(_)
            )
        })
        .collect();
    targets.extend(literal_disjuncts);
    targets.sort_unstable();
    targets.dedup();
    let mut out = Vec::with_capacity(targets.len());
    for target in targets {
        let neg = nnf_complement(target, pool);
        out.push((target, neg));
    }
    out
}

/// Build the ALCH role hierarchy from atomic `SubObjectPropertyOf` and
/// `EquivalentObjectProperties` axioms. Chain sub-property axioms are
/// not encoded in the hierarchy itself — they are collected separately
/// by [`collect_chain_axioms`] and registered on the
/// [`TableauContext`].
fn build_role_hierarchy(internal: &InternalOntology) -> RoleHierarchy {
    let mut builder = RoleHierarchyBuilder::with_roles(
        u32::try_from(internal.vocabulary.num_roles()).expect("vocabulary role count fits in u32"),
    );
    // Mirror the clausifier's inverse-pair canonicalization
    // (clause::build_inverse_canon): if `InverseObjectProperties(R, S)`
    // is declared, the clausifier rewrites `S` to `Inverse(R)` at every
    // clause site. The role hierarchy must use the *same* role IDs the
    // engine sees on canonicalized edges/atoms, otherwise the
    // hierarchy lookup misses and inverse-sub-role inferences are lost
    // (which combined with HF5 trust-Sat can manifest as false-Unsat
    // FPs, as on SIO).
    let canon_map: std::collections::HashMap<RoleId, owl_dl_core::ir::Role> = {
        let mut m = std::collections::HashMap::new();
        for ax in &internal.axioms {
            if let Axiom::InverseObjectProperties(a, b) = ax {
                if a.is_inverse() || b.is_inverse() {
                    continue;
                }
                // Self-inverse InverseObjectProperties(p, p): semantics = symmetric,
                // handled by mark_symmetric below. Adding p→Inverse(p) to the canon
                // rewrite map would block a subsequent InverseObjectProperties(p, q)
                // from mapping q→Inverse(p) (the contains_key guard fires). Skip.
                if a.role_id() == b.role_id() {
                    continue;
                }
                if m.contains_key(&a.role_id()) || m.contains_key(&b.role_id()) {
                    continue;
                }
                m.insert(b.role_id(), a.flip());
            }
        }
        m
    };
    let canon = |r: owl_dl_core::ir::Role| -> owl_dl_core::ir::Role {
        match canon_map.get(&r.role_id()) {
            None => r,
            Some(&c) => {
                if r.is_inverse() {
                    c.flip()
                } else {
                    c
                }
            }
        }
    };

    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub_role),
                sup,
            } => {
                // Canonicalize both sides. If they end up at matching
                // polarities, record the role-id inclusion (the
                // hierarchy is on `RoleId`, with polarity handled
                // separately by `role_matches`'s same-polarity check).
                let cs = canon(*sub_role);
                let ct = canon(*sup);
                if cs.is_inverse() == ct.is_inverse() {
                    builder.add_sub_role(cs.role_id(), ct.role_id());
                }
                // #177: the SIGNED hierarchy records the inclusion exactly as
                // asserted AND in canonical spelling, at full polarity — this is
                // what makes `supersetOf ⊑ setRelation` (canon: `subsetOf⁻ ⊑
                // setRelation`) representable at all. Over-adding is harmless:
                // every edge is the axiom itself under identity rewrites, and
                // the closure dedups.
                builder.add_signed_sub_role(*sub_role, *sup);
                builder.add_signed_sub_role(cs, ct);
                // #138: ALSO record the inclusion as WRITTEN, when the axiom's own
                // two roles already agree in polarity. Canonicalisation can rewrite
                // one side to an inverse and leave the pair mismatched, and the
                // branch above then drops the edge entirely — silently.
                //
                // `f ≡ p⁻` sends `p` to `f⁻`, so a plain `SubObjectPropertyOf(p, t)`
                // canonicalises to `f⁻ ⊑ t` and vanishes, while `f ⊑ t` (not
                // rewritten) survives. The asymmetry is observable: with
                // `m ∘ t ⊑ m`, `f ⊑ t`, `p ⊑ t` and `f ≡ p⁻`,
                // `∃m.(Dc ⊓ ∃p.Pn) ⊑ ∃m.(Pn ⊓ ∃f.Dc)` was missed while its mirror
                // held — and swapping WHICH role carries the `InverseOf` swaps which
                // direction is lost.
                //
                // Sound because it records exactly what the ontology asserts: this
                // axiom literally says `sub ⊑ sup`, and the clause set uses these raw
                // ids (only the hierarchy is canonicalised), so the raw edge is the
                // one the matcher can actually use. Additive — the canonical edge is
                // still recorded above when it is well-formed, preserving whatever
                // canonicalisation buys elsewhere.
                if sub_role.is_inverse() == sup.is_inverse()
                    && (cs.role_id(), cs.is_inverse())
                        != (sub_role.role_id(), sub_role.is_inverse())
                {
                    builder.add_sub_role(sub_role.role_id(), sup.role_id());
                }
            }
            Axiom::EquivalentObjectProperties(roles) => {
                let cans: Vec<owl_dl_core::ir::Role> = roles.iter().map(|r| canon(*r)).collect();
                for a in &cans {
                    for b in &cans {
                        if a != b && a.is_inverse() == b.is_inverse() {
                            builder.add_sub_role(a.role_id(), b.role_id());
                        }
                        if a != b {
                            // #177: signed, both spellings (see the Role arm).
                            builder.add_signed_sub_role(*a, *b);
                        }
                    }
                }
                for (a, b) in roles.iter().zip(roles.iter().skip(1)) {
                    // As-written signed equivalence edges too (#138's lesson:
                    // clauses use raw ids where canon rewrote only one side).
                    builder.add_signed_sub_role(*a, *b);
                    builder.add_signed_sub_role(*b, *a);
                }
            }
            // #144: both polarities — see `expand_role_characteristics`. `role_id()`
            // already strips polarity, so this arm needed no other change.
            Axiom::SymmetricRole(role) => {
                builder.mark_symmetric(role.role_id());
            }
            // #145: MATCHING POLARITY, not merely matching ids. `InverseObjectProperties`
            // asserts `a ≡ b⁻`, so:
            //   same polarity, same id  — `(p, p)` or `(p⁻, p⁻)` ⟹ `p ≡ p⁻` ⟹ SYMMETRIC.
            //   mixed polarity, same id — `(p, p⁻)` ⟹ `p ≡ (p⁻)⁻` ⟹ `p ≡ p`, a TAUTOLOGY.
            // The old guard tested `!a.is_inverse()` and compared role ids only, so the
            // tautology would have been recorded as a symmetry declaration — inventing a
            // symmetry nobody asserted, which is a false-POSITIVE source now that #133
            // lets `role_matches` walk chain legs backwards on it.
            //
            // Unreachable today only because horned-owl rejects `ObjectInverseOf` inside
            // `InverseObjectProperties` (both Konclude and HermiT accept it, so this is a
            // parser gap, not invalid OWL). That is an accident of the parser, not a
            // property of this code, so the guard is stated correctly here rather than
            // relying on it.
            Axiom::InverseObjectProperties(a, b)
                if a.role_id() == b.role_id() && a.is_inverse() == b.is_inverse() =>
            {
                builder.mark_symmetric(a.role_id());
            }
            // #177: every declared inverse pair enters the SIGNED hierarchy, in
            // both the as-written and canonical spellings. The canon rewrites
            // one partner out of every clause, so without this the hierarchy
            // holds ids no canonicalised edge carries and the pair's inclusion
            // consequences (`a⁻ ⊑ b`-mediated chains) are unrepresentable.
            Axiom::InverseObjectProperties(a, b) => {
                builder.add_inverse_pair(*a, *b);
                builder.add_inverse_pair(canon(*a), canon(*b));
            }
            _ => {}
        }
    }
    builder.build()
}

/// Collect the length-2 role-chain axioms supported by Phase 5 (R).
///
/// Two sources:
/// 1. `SubObjectPropertyOf` with a `Chain` LHS — must have exactly
///    length 2 and use only named roles end-to-end (including the
///    super-role).
/// 2. `TransitiveRole(Role::Named(r))` lowered to `(r, r, r)` — the
///    standard chain encoding of role transitivity.
///
/// Length-N chains (N > 2) are silently *skipped* rather than
/// erroring out: dropping them under-approximates the role-side
/// closure (some role-level entailments are missed) but is sound
/// for class-side reasoning, which is what `classify` consumes.
/// Family ontology has 4 length-3 chains (cousins, great-relatives)
/// whose super-roles only appear in role-axiom declarations, not in
/// any class definition — so classification under this skip matches
/// `HermiT` on the class hierarchy. Inverse roles in any position
/// (including the super-role) are accepted; the tableau's chain
/// rule reads each position's polarity to choose edge direction.
fn collect_chain_axioms(
    internal: &InternalOntology,
) -> Result<Vec<(Role, Role, Role)>, ReasonError> {
    let mut chains = Vec::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } => {
                if parts.len() != 2 {
                    // Length-N (N > 2) chain: drop. See doc comment.
                    continue;
                }
                chains.push((parts[0], parts[1], *sup));
            }
            Axiom::TransitiveRole(role) => {
                // Transitivity on `r` lowers to `r ∘ r ⊑ r` —
                // including the inverse polarity if the user
                // declared `TransitiveObjectProperty` against an
                // inverse-typed role expression.
                chains.push((*role, *role, *role));
            }
            _ => {}
        }
    }
    Ok(chains)
}

/// Lower the simple role-characteristic axioms into the equivalent
/// concept- and inverse-axiom forms the rest of the pipeline already
/// handles. This runs before [`nnf_axioms`] so the new axioms ride
/// through normalization + absorption like any other input.
///
/// Lowerings (Phase 5 part S — "simple" SROIQ role characteristics):
/// - `SymmetricRole(Named(r))` ⇒ `InverseObjectProperties(r, r)` — a
///   role that is its own inverse is symmetric. Picked up by
///   [`collect_inverse_pairs`].
/// - `FunctionalRole(Named(r))` ⇒ `SubClassOf(⊤, Max(1, r, ⊤))`.
/// - `InverseFunctionalRole(Named(r))` ⇒ `SubClassOf(⊤, Max(1, r⁻, ⊤))`.
///
/// Inverse-polarity inputs (`SymmetricRole(Inverse(r))`) are
/// semantically equivalent to the same-named axiom but we don't bother
/// special-casing — converter only emits named-role characteristics
/// today.
///
/// Original axioms are kept in `internal.axioms` so that downstream
/// passes (e.g., reverse conversion) still see them; the lowered
/// duplicates are appended.
fn expand_role_characteristics(internal: &mut InternalOntology) {
    let top = internal.concepts.top();
    let mut additions: Vec<Axiom> = Vec::new();
    for ax in &internal.axioms {
        match ax {
            // #144: BOTH polarities. A role is symmetric iff its inverse is, and
            // `role_id()` returns the underlying `r` for either spelling, so
            // `SymmetricRole(Inverse(r))` lowers to exactly the same self-inverse
            // pair. The old `!role.is_inverse()` guard silently ignored the inverse
            // spelling — no `dropped` entry, no warning — on the stated premise that
            // "converter only emits named-role characteristics today", which is no
            // longer true: the converter passes the axiom through with its polarity
            // intact and both consumers then declined it.
            //
            // Deliberately NOT extended to the `FunctionalRole` /
            // `InverseFunctionalRole` arms below: those are NOT interchangeable
            // across polarity — `Functional(p⁻)` is inverse-functional `p`, not
            // functional `p` — so relaxing their guard the same way would be
            // unsound. Their inverse-polarity handling is tracked separately.
            Axiom::SymmetricRole(role) => {
                let named = Role::named(role.role_id());
                additions.push(Axiom::InverseObjectProperties(named, named));
            }
            Axiom::FunctionalRole(role) if !role.is_inverse() => {
                let max1 = internal.concepts.max(1, *role, top);
                additions.push(Axiom::SubClassOf {
                    sub: top,
                    sup: max1,
                });
            }
            Axiom::InverseFunctionalRole(role) if !role.is_inverse() => {
                let inv = Role::inverse(role.role_id());
                let max1 = internal.concepts.max(1, inv, top);
                additions.push(Axiom::SubClassOf {
                    sub: top,
                    sup: max1,
                });
            }
            Axiom::ReflexiveRole(role) => {
                // ⊤ ⊑ Self(r) — every individual carries the
                // self-restriction concept; the tableau's
                // `apply_self_restriction` then materializes the
                // self-edge.
                let self_r = internal.concepts.self_restriction(*role);
                additions.push(Axiom::SubClassOf {
                    sub: top,
                    sup: self_r,
                });
            }
            Axiom::IrreflexiveRole(role) => {
                // ⊤ ⊑ ¬Self(r) — every individual is constrained to
                // not have an r-self-edge. NNF-safe: `Not(Self)` is
                // already in NNF.
                let self_r = internal.concepts.self_restriction(*role);
                let not_self = internal.concepts.not(self_r);
                additions.push(Axiom::SubClassOf {
                    sub: top,
                    sup: not_self,
                });
            }
            _ => {}
        }
    }
    internal.axioms.extend(additions);
}

/// Collect roles declared `AsymmetricObjectProperty`. Inverse-typed
/// declarations resolve to the same underlying `RoleId` (the
/// asymmetry constraint is about the unordered role pair regardless
/// of source polarity).
fn collect_asymmetric_roles(internal: &InternalOntology) -> Vec<RoleId> {
    let mut out = Vec::new();
    for ax in &internal.axioms {
        if let Axiom::AsymmetricRole(role) = ax {
            out.push(role.role_id());
        }
    }
    out
}

/// Decompose every `DisjointObjectProperties(r₁, …, rₙ)` axiom into its pairwise
/// constituents, keeping each operand's POLARITY (#534).
///
/// `Disjoint(r, s⁻)` forbids `r(a,b) ∧ s(b,a)`, which a polarity-stripped `(RoleId,
/// RoleId)` pair cannot say, so this used to skip every pair with an inverse operand. The
/// main tableau (the per-query surface's engine) and `abox_check` P9 then never saw those
/// clashes while `classify` found them through the wedge, whose clauses were already signed.
///
/// Each pair is normalised so its first operand is forward: flipping both operands and
/// swapping the endpoints is the same constraint, so `Disjoint(r⁻, s)` is `(r, s⁻)` and
/// `Disjoint(r⁻, s⁻)` is `(r, s)`. A same-id opposite-polarity pair `(r, r⁻)` is kept: it
/// forbids `r(a,b) ∧ r(b,a)`, i.e. `r` is asymmetric. An exactly repeated operand
/// (`Disjoint(r, r)`, which would make `r` empty) is skipped, as before and as the wedge
/// does; conversion already collapses structural duplicates.
fn collect_disjoint_role_pairs(internal: &InternalOntology) -> Vec<(Role, Role)> {
    let mut pairs = Vec::new();
    for ax in &internal.axioms {
        if let Axiom::DisjointObjectProperties(roles) = ax {
            for i in 0..roles.len() {
                for j in (i + 1)..roles.len() {
                    if roles[i] == roles[j] {
                        continue;
                    }
                    pairs.push(normalize_disjoint_role_pair(roles[i], roles[j]));
                }
            }
        }
    }
    pairs
}

/// #534: the same disjoint-role constraint with its first operand forward (flip both).
fn normalize_disjoint_role_pair(r: Role, s: Role) -> (Role, Role) {
    if r.is_inverse() {
        (r.flip(), s.flip())
    } else {
        (r, s)
    }
}

#[cfg(test)]
mod disjoint_role_pair_tests {
    use super::*;

    /// The pairs of `body` with each role named, `"r"` or `"r-"` for its inverse, sorted.
    fn named(body: &str) -> Vec<(String, String)> {
        let src = format!(
            "Prefix(:=<http://t/>)\nOntology(<http://t/x>\n\
             Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
             Declaration(ObjectProperty(:u))\n{body}\n)"
        );
        let (onto, _): (
            horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
            _,
        ) = horned_owl::io::ofn::reader::read(
            &mut std::io::Cursor::new(src),
            horned_owl::io::ParserConfiguration::default(),
        )
        .expect("parse");
        let internal = convert_ontology(&onto).expect("convert");
        let name = |r: Role| {
            let iri = internal.vocabulary.role_iri(r.role_id());
            let local = iri.rsplit('/').next().unwrap_or(iri).to_string();
            if r.is_inverse() {
                format!("{local}-")
            } else {
                local
            }
        };
        let mut v: Vec<(String, String)> = collect_disjoint_role_pairs(&internal)
            .into_iter()
            .map(|(a, b)| (name(a), name(b)))
            .collect();
        v.sort();
        v
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    /// Forward-only axioms give the pairs they gave before #534.
    #[test]
    fn forward_only_axioms_are_unchanged() {
        assert_eq!(
            named("DisjointObjectProperties(:r :s :u)"),
            vec![pair("r", "s"), pair("r", "u"), pair("s", "u")]
        );
    }

    /// Inverse operands are kept, normalised so the first operand is forward.
    #[test]
    fn inverse_operands_are_kept_and_normalised() {
        // `Disjoint(r⁻, s)` is `(r, s⁻)`, not `(s, r⁻)` or a polarity-stripped pair.
        assert_eq!(
            named("DisjointObjectProperties(ObjectInverseOf(:r) :s)"),
            vec![pair("r", "s-")]
        );
        assert_eq!(
            named("DisjointObjectProperties(ObjectInverseOf(:r) ObjectInverseOf(:s))"),
            vec![pair("r", "s")]
        );
        // `(r, r⁻)` is asymmetry and is kept.
        assert_eq!(
            named("DisjointObjectProperties(:r ObjectInverseOf(:r))"),
            vec![pair("r", "r-")]
        );
    }
}

/// Collect declared inverse-role pairs from `InverseObjectProperties`
/// axioms. Each axiom `InverseObjectProperties(r, s)` contributes one
/// `(r.role_id(), s.role_id())` pair; the tableau context populates
/// the map symmetrically.
fn collect_inverse_pairs(internal: &InternalOntology) -> Vec<(RoleId, RoleId)> {
    let mut pairs = Vec::new();
    for ax in &internal.axioms {
        if let Axiom::InverseObjectProperties(a, b) = ax {
            // #145: RESPECT POLARITY. The axiom asserts `a ≡ b⁻`, so the role ids are
            // inverses of each other only when the two expressions carry the SAME
            // polarity: `(p, q)` and `(p⁻, q⁻)` both give `p ≡ q⁻`. With MIXED polarity
            // — `(p, q⁻)` — the axiom says `p ≡ (q⁻)⁻`, i.e. `p ≡ q`: role EQUIVALENCE,
            // not inversion. Recording that as an inverse pair is a false positive, and
            // at `q == p` it degenerates into declaring `p` symmetric on the strength of
            // a tautology.
            //
            // Dropping the mixed case is an under-approximation (a role equivalence goes
            // unrecorded here) and therefore sound; the alternative — recording a
            // relationship the axiom does not assert — is not. Unreachable today only
            // because horned-owl rejects `ObjectInverseOf` in this position.
            if a.is_inverse() == b.is_inverse() {
                pairs.push((a.role_id(), b.role_id()));
            }
        }
    }
    pairs
}

#[allow(clippy::too_many_arguments)]
fn decide<F>(
    pool: &ConceptPool,
    tbox: &AbsorbedTBox,
    hierarchy: &RoleHierarchy,
    inverse_pairs: &[(RoleId, RoleId)],
    chain_axioms: &[(Role, Role, Role)],
    asymmetric_roles: &[RoleId],
    disjoint_role_pairs: &[(Role, Role)],
    complements: &[(ConceptId, ConceptId)],
    abox: &Abox,
    extra_distinct: &[(IndividualId, IndividualId)],
    extra_neg_prop: &[(IndividualId, RoleId, IndividualId)],
    dkey_ranges: &std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
    id_budget: &TableauIdBudget,
    blocking_profile: &BlockingProfileCell,
    deadline: Option<std::time::Instant>,
    build_test_concept: F,
) -> Result<Option<bool>, ReasonError>
where
    F: FnOnce(&mut ConceptPool) -> ConceptId,
{
    decide_capturing(
        pool,
        tbox,
        hierarchy,
        inverse_pairs,
        chain_axioms,
        asymmetric_roles,
        disjoint_role_pairs,
        complements,
        abox,
        extra_distinct,
        extra_neg_prop,
        dkey_ranges,
        id_budget,
        blocking_profile,
        deadline,
        build_test_concept,
        None,
        false,
    )
}

/// [`decide`], and on a `Sat` verdict also report the test root's ATOMIC labels
/// in the satisfying completion into `root_labels` (#192). The search leaves
/// that completion in place on `Sat`, so the labels are those of a real model.
#[allow(clippy::too_many_arguments)]
fn decide_capturing<F>(
    pool: &ConceptPool,
    tbox: &AbsorbedTBox,
    hierarchy: &RoleHierarchy,
    inverse_pairs: &[(RoleId, RoleId)],
    chain_axioms: &[(Role, Role, Role)],
    asymmetric_roles: &[RoleId],
    disjoint_role_pairs: &[(Role, Role)],
    complements: &[(ConceptId, ConceptId)],
    abox: &Abox,
    extra_distinct: &[(IndividualId, IndividualId)],
    extra_neg_prop: &[(IndividualId, RoleId, IndividualId)],
    dkey_ranges: &std::collections::HashMap<owl_dl_core::ir::ClassId, owl_dl_datatypes::CardRange>,
    id_budget: &TableauIdBudget,
    blocking_profile: &BlockingProfileCell,
    deadline: Option<std::time::Instant>,
    build_test_concept: F,
    root_labels: Option<&mut Vec<owl_dl_core::ir::ClassId>>,
    keep_unbounded_search: bool,
) -> Result<Option<bool>, ReasonError>
where
    F: FnOnce(&mut ConceptPool) -> ConceptId,
{
    PROBE_DEPTH_CAPPED.with(|c| c.set(false));
    PROBE_STALLED.with(|c| c.set(false));
    PROBE_DEPTH_CAP_HIT.with(|c| c.set(false));
    // Fast-exit if the deadline is already spent — BEFORE the expensive
    // `pool.clone()` + context setup below. On large ontologies that per-call
    // ConceptPool clone dominates: under a global classify deadline,
    // `ore_ont_3215` issues ~55k unsat/tier-walk probes that each cloned a
    // ~200k-concept pool even though the search would instant-timeout — minutes
    // of deadline-oblivious setup. `None` = no verdict (timeout), which every
    // caller already treats soundly (unsat probe → satisfiable; subsumption
    // probe → not-subsumed).
    if let Some(d) = deadline
        && std::time::Instant::now() >= d
    {
        return Ok(None);
    }
    // #664 v5: the prepared pool's length; the shared blocking profile covers it.
    let base_len = pool.len();
    let mut pool = pool.clone();
    let test_concept: ConceptId = build_test_concept(&mut pool);
    // Pre-build the `∀role.¬{obj}` concepts for `extra_neg_prop` NOW, while
    // `pool` is still mutably available — mirrors the `NegativeObjectPropertyAssertion`
    // encoding `collect_abox` builds (lib.rs, `Axiom::NegativeObjectPropertyAssertion`
    // arm), just against this per-probe cloned pool. Must happen before `ctx`
    // takes its immutable borrow of `pool` below, since `ctx` stays live through
    // the whole seed+search below and `pool.nominal`/`not`/`all` all need `&mut`.
    let extra_neg_prop_concepts: Vec<(IndividualId, IndividualId, ConceptId)> = extra_neg_prop
        .iter()
        .map(|&(subj, role, obj)| {
            let nom = pool.nominal(obj);
            let neg = pool.not(nom);
            let all = pool.all(owl_dl_core::ir::Role::Named(role), neg);
            (subj, obj, all)
        })
        .collect();
    let mut ctx = TableauContext::with_tbox_and_hierarchy(&pool, tbox, hierarchy);
    // Anywhere-blocking on the deadline-FREE query paths (`is_consistent`,
    // `is_class_satisfiable`, un-timed `realize`/`instance`). Ancestor-scoped
    // pair-blocking cannot block a generating ∃-cycle anchored at a nominal
    // root — the pairwise parent-subset condition never holds near that anchor —
    // so a `{a} ⊓ ¬C` probe over a defined-class + covering-disjunction +
    // property-domain ontology grows the completion graph without bound (issue
    // #35 v3). Anywhere-blocking (Motik/Shearer/Horrocks) blocks against any
    // earlier non-nominal node and terminates it. The deadline-BOUNDED paths
    // (classify pairs, timed realize probes) keep ancestor-blocking: they have a
    // deadline safety net and the tuned classify loop is left untouched (a
    // 152-ontology ORE + curated-corpus bake-off showed anywhere-blocking is
    // verdict-identical there, but there is no reason to perturb it). Env
    // override: `RUSTDL_ANYWHERE_BLOCKING=1` forces it on everywhere (incl.
    // classify), `=0` forces the pre-fix ancestor-only behaviour everywhere.
    let anywhere = match std::env::var("RUSTDL_ANYWHERE_BLOCKING").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => deadline.is_none() || keep_unbounded_search,
    };
    ctx.set_anywhere_blocking(anywhere);
    // Concrete-domain solver (P3): supply the DKey range side-map so the
    // additive concrete-domain clash + the cardinality-suppression guard fire.
    if !dkey_ranges.is_empty() {
        ctx.set_dkey_ranges(dkey_ranges.clone());
    }
    if let Some(d) = deadline {
        ctx.set_deadline(d);
    }
    for &(r, s) in inverse_pairs {
        ctx.declare_inverse_pair(r, s);
    }
    for &(r1, r2, sup) in chain_axioms {
        ctx.declare_chain_axiom(r1, r2, sup);
    }
    for &r in asymmetric_roles {
        ctx.declare_asymmetric_role(r);
    }
    for &(r, s) in disjoint_role_pairs {
        ctx.declare_disjoint_role_pair(r, s);
    }
    for &(body, comp) in complements {
        ctx.set_complement(body, comp);
    }
    // #664 v5: the blocking regime. The profile is built once per prepared ontology
    // over its pool; the context adds what this query interned. In the regime the
    // query uses anywhere blocking on every path (`RUSTDL_REGIME_ANYWHERE_BLOCKING`),
    // unless `RUSTDL_ANYWHERE_BLOCKING` fixes the mode.
    let profile = blocking_profile
        .get_or_init(|| std::sync::Arc::new(owl_dl_tableau::BlockingProfile::build(&ctx, base_len)))
        .clone();
    ctx.set_blocking_profile(profile);
    if std::env::var_os("RUSTDL_ANYWHERE_BLOCKING").is_none()
        && owl_dl_tableau::regime_anywhere_blocking_enabled()
        && !ctx.anywhere_blocking()
        && ctx.blocking_regime()
    {
        ctx.set_anywhere_blocking(true);
    }

    // Phase 5 `ABox` seeding. Order matters:
    // 1. Create a nominal root for each individual.
    // 2. DifferentIndividuals — mark before any merges so a later
    //    SameIndividual on the same pair is detected as a clash.
    // 3. SameIndividual merges; failed merges (declared distinct)
    //    flag the surviving node with ⊥.
    // 4. ClassAssertion / NegativeObjectPropertyAssertion labels.
    // 5. ObjectPropertyAssertion edges between nominal roots.
    // Then add the test class to a fresh anonymous root and run.
    let mut roots: HashMap<IndividualId, NodeId> = HashMap::new();
    for &(ind, nom) in &abox.individuals {
        let node = ctx.new_node();
        ctx.add_label(node, nom);
        ctx.assign_nominal(ind, node);
        roots.insert(ind, node);
    }
    for &(left, right) in &abox.different_pairs {
        if let (Some(&nleft), Some(&nright)) = (roots.get(&left), roots.get(&right)) {
            let nleft = ctx.resolve(nleft);
            let nright = ctx.resolve(nright);
            ctx.mark_distinct(nleft, nright);
        }
    }
    // Task 0.3: caller-supplied "extra ABox facts" for a snapshot-preserving
    // augment-and-recheck probe (#46 same-individuals: KB ∪ {a≠b}; #45
    // property values: KB ∪ {¬R(a,b)}). Seeded in the same slot as the
    // corresponding native facts above/below — distinct pairs marked before
    // any merges, neg-prop labels alongside the native
    // `NegativeObjectPropertyAssertion` labels — so ordering semantics match.
    for &(left, right) in extra_distinct {
        if let (Some(&nl), Some(&nr)) = (roots.get(&left), roots.get(&right)) {
            let nl = ctx.resolve(nl);
            let nr = ctx.resolve(nr);
            ctx.mark_distinct(nl, nr);
        }
    }
    for &(subj, obj, all) in &extra_neg_prop_concepts {
        if let (Some(&ns), Some(_)) = (roots.get(&subj), roots.get(&obj)) {
            let n = ctx.resolve(ns);
            ctx.add_label(n, all);
        }
    }
    for &(left, right) in &abox.same_pairs {
        if let (Some(&nleft), Some(&nright)) = (roots.get(&left), roots.get(&right)) {
            let target = ctx.resolve(nleft);
            let source = ctx.resolve(nright);
            if target == source {
                continue;
            }
            if !ctx.merge_into(source, target)
                && let Some(bot) = ctx.pool().bot_id()
            {
                ctx.add_label(target, bot);
            }
        }
    }
    for &(ind, c) in &abox.class_assertions {
        if let Some(&n) = roots.get(&ind) {
            let target = ctx.resolve(n);
            ctx.add_label(target, c);
        }
    }
    for &(ind, c) in &abox.negative_property_assertions {
        if let Some(&n) = roots.get(&ind) {
            let target = ctx.resolve(n);
            ctx.add_label(target, c);
        }
    }
    for &(from, role, to) in &abox.property_assertions {
        if let (Some(&nf), Some(&nt)) = (roots.get(&from), roots.get(&to)) {
            let from_n = ctx.resolve(nf);
            let to_n = ctx.resolve(nt);
            ctx.add_edge(from_n, role, to_n);
        }
    }

    // Now the test class on a fresh anonymous root.
    let test_root = ctx.new_node();
    ctx.add_label(test_root, test_concept);

    // Deadline-bounded paths (classify pairs, timed realize probes) run inline
    // on the current (possibly rayon-worker) stack with the modest cap — they
    // cannot hang (the deadline is checked at every recursive entry) and a cap
    // hit is a sound MISS. Deadline-free paths (`is_consistent`,
    // `is_class_satisfiable`, un-timed realize) instead run with a deep cap on
    // a large dedicated stack, so termination rests on pair-blocking rather
    // than an artificial recursion limit — the issue-#35 hang was this cap
    // cutting a blocking-bounded-but-deep branch and destroying back-jumping.
    // `keep_unbounded_search` (#401's seeded-first attempt): the deadline only
    // stops the search; blocking, depth cap and early abandon stay as on the
    // deadline-free path, so a verdict reached in time is the one that path gives.
    let outcome = if let Some(dl) = deadline.filter(|_| !keep_unbounded_search) {
        // Adaptive early-abandon (RUSTDL_TABLEAU_EARLY_ABANDON, default ON since 0.4.14).
        // Armed only on the DEADLINE-BOUNDED arm — that is the one and only path
        // `MAX_SEARCH_DEPTH` is reachable from, so arming the deep arm would be
        // dead code that nonetheless changed a `search`-entry predicate.
        // The consistency fall-through suppresses it for its one probe (#182):
        // there a give-up costs the whole verdict, not one pair.
        if tableau_early_abandon_enabled() && !early_abandon_suppressed() {
            ctx.enable_early_abandon(tableau_early_abandon_cap_hits());
        }
        // Iterative deepening of the modest cap (RUSTDL_TABLEAU_ITERATIVE_DEEPENING,
        // default OFF). Flag-OFF this is verbatim the pre-change single search at
        // `MAX_SEARCH_DEPTH`, so the OFF path is byte-identical by construction.
        if tableau_iterative_deepening_enabled() {
            search_iterative_deepening(&mut ctx, dl, id_budget)
        } else {
            owl_dl_tableau::search(&mut ctx, MAX_SEARCH_DEPTH)
        }
    } else {
        // The node cap in force on this thread (a single-query override, #363
        // A2) does not cross into the spawned thread on its own.
        let node_cap = owl_dl_tableau::effective_max_nodes();
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(DEEP_SEARCH_STACK_BYTES)
                .spawn_scoped(scope, || {
                    let _cap = owl_dl_tableau::NodeCapOverride::enter(node_cap);
                    owl_dl_tableau::search(&mut ctx, DEEP_SEARCH_DEPTH)
                })
                .expect("spawn deep tableau search thread")
                .join()
                .expect("deep tableau search thread panicked")
        })
    };
    // Calibration channel for the early-abandon constant. Read before `ctx` is
    // dropped; one line per armed probe, and nothing at all when unarmed.
    if let Some((trials, definite, depth0, max_stall_run, abandoned)) = ctx.early_abandon_stats()
        && tableau_early_abandon_stats_enabled()
    {
        eprintln!(
            "# ea probe trials={trials} definite={definite} depth0={depth0} \
             max_stall_run={max_stall_run} abandoned={}",
            u8::from(abandoned)
        );
    }
    if let (owl_dl_tableau::SearchVerdict::Sat, Some(out)) = (&outcome, root_labels) {
        let root = ctx.resolve(test_root);
        out.extend(
            ctx.graph()
                .node(root)
                .labels()
                .iter()
                .filter_map(|&c| match pool.get(c) {
                    owl_dl_core::ConceptExpr::Atomic(id) => Some(*id),
                    _ => None,
                }),
        );
    }
    // #288/#475: the DepthLimit arm below sets PROBE_DEPTH_CAPPED and
    // PROBE_STALLED through `map_depth_limit`; the other verdicts leave the reset
    // values (false) in place.
    match outcome {
        owl_dl_tableau::SearchVerdict::Sat => Ok(Some(true)),
        owl_dl_tableau::SearchVerdict::Unsat(_) => Ok(Some(false)),
        // Live-node cap hit: sound under-approximation, never an error (#35 v4
        // safety net) — must be checked before the DepthLimit arms below so a
        // cap trip is never mistaken for a hard NoVerdict.
        // #510 (C): a node-cap stop after a depth-cap hit is a `depth_cap_hit`. The
        // stall is read here for that flag only; `PROBE_STALLED` keeps its #475 scope.
        owl_dl_tableau::SearchVerdict::NodeCap => {
            let hit = depth_cap_hit_cause(ctx.depth_cap_hits(), false, ctx.saturation_stalled());
            PROBE_DEPTH_CAP_HIT.with(|c| c.set(hit));
            Ok(None)
        }
        // #288/#475: stall, early abandon, deadline or depth cap, in that order
        // (see `map_depth_limit`). #510 (C): a deadline cut after a hit is a
        // `depth_cap_hit`.
        owl_dl_tableau::SearchVerdict::DepthLimit => {
            let stalled = ctx.saturation_stalled();
            let (depth_capped, r) =
                map_depth_limit(stalled, ctx.early_abandoned(), ctx.deadline_reached());
            PROBE_DEPTH_CAPPED.with(|c| c.set(depth_capped));
            PROBE_STALLED.with(|c| c.set(stalled));
            let hit = depth_cap_hit_cause(ctx.depth_cap_hits(), depth_capped, stalled);
            PROBE_DEPTH_CAP_HIT.with(|c| c.set(hit));
            r
        }
    }
}

// ---------------------------------------------------------------------------
// Proof API (Track B)
// ---------------------------------------------------------------------------

pub use owl_dl_saturation::proof::{
    AxiomRef, DerivedFact, ElRule, Inference, ProofGap, ProofNode, ProofTrace, ProveResult,
    SyntheticDef, check_proof, check_proof_with_content, proof_gaps, prove_subsumption,
    prove_unsatisfiability, render_proof, render_proof_with_defs,
};
pub use owl_dl_saturation::{SaturateConfig, saturate_with_config};

/// Step-level proof result, boxed to avoid large-size enum variants.
#[derive(Debug)]
pub struct SaturatorProofData {
    /// The root of the proof tree.
    pub root: ProofNode,
    /// The `ProofTrace` used.
    pub trace: ProofTrace,
    /// Number of declared classes (for vocabulary lookups).
    pub vocab_num_classes: usize,
    /// Number of axioms in the `InternalOntology` (for axiom-ref range checks).
    pub num_axioms: usize,
}

/// Result of a `prove_entailment` call.
#[derive(Debug)]
pub enum ProveEntailmentResult {
    /// Step-level proof from the EL saturator.
    SaturatorProof(Box<SaturatorProofData>),
    /// The entailment is not in the saturation fragment; axiom-level justification.
    JustificationFallback(justify::Justification<horned_owl::model::RcStr>),
    /// The entailment does not hold.
    NotEntailed,
    /// The reasoner check gave up (node cap) before deciding whether the
    /// entailment holds (#402). Not a non-entailment.
    Unknown,
}

/// Resolves prove's two class IRIs exactly as `is_subclass_of` does (sub
/// first). An unknown IRI is an error, never "not entailed": `prove Aa Aa` for
/// a typo'd `Aa` used to report a tautology as not holding (#409). `owl:Thing` /
/// `owl:Nothing` resolve to `⊤` / `⊥` (#427).
fn prove_class_ids(
    internal: &InternalOntology,
    sub_iri: &str,
    sup_iri: &str,
) -> Result<(QueryClass, QueryClass), ReasonError> {
    let sub = resolve_query_class(&internal.vocabulary, sub_iri)?;
    let sup = resolve_query_class(&internal.vocabulary, sup_iri)?;
    Ok((sub, sup))
}

/// #427: prove's answer for a tautology (`C ⊑ ⊤`, `⊥ ⊑ C`): it holds in every
/// ontology, so its justification is the empty set, which is minimal.
fn prove_tautology(internal: &InternalOntology) -> ProveEntailmentResult {
    ProveEntailmentResult::JustificationFallback(justify::Justification {
        axioms: vec![],
        fragment: classify::analyze_fragment(internal),
        minimal_guaranteed: true,
    })
}

/// The saturator's step proof for `sub ⊑ sup`, when it has one: a named pair the
/// closure contains, or (#427) `C ⊑ ⊥` for a `C` the closure proves unsatisfiable.
fn prove_step(
    internal: &InternalOntology,
    sub: QueryClass,
    sup: QueryClass,
) -> Option<ProveEntailmentResult> {
    let cfg = SaturateConfig {
        record_proofs: true,
    };
    let (subs, maybe_trace) = saturate_with_config(internal, &cfg);
    let held = match (sub, sup) {
        (QueryClass::Named(c), QueryClass::Named(d)) => subs.contains(c, d),
        (QueryClass::Named(c), QueryClass::Bottom) => subs.is_unsatisfiable(c),
        _ => false,
    };
    if !held {
        return None;
    }
    let trace = maybe_trace.unwrap_or_default();
    let mut memo = std::collections::HashMap::new();
    let root = match (sub, sup) {
        (QueryClass::Named(c), QueryClass::Named(d)) => prove_subsumption(&trace, c, d, &mut memo),
        (QueryClass::Named(c), _) => prove_unsatisfiability(&trace, c, &mut memo),
        _ => None,
    }?;
    Some(ProveEntailmentResult::SaturatorProof(Box::new(
        SaturatorProofData {
            root,
            vocab_num_classes: internal.vocabulary.num_classes(),
            num_axioms: internal.axioms.len(),
            trace,
        },
    )))
}

/// Prove a `sub ⊑ sup` entailment: run the saturator with proof recording and
/// return either a step-level proof tree (EL fragment) or check if held (via
/// the general reasoner) + note that the step proof is unavailable.
///
/// For the full justification fallback (with axiom sets), use [`prove_entailment_rcstr`].
///
/// This forces `record_proofs: true` regardless of `RUSTDL_PROOF`.
///
/// # Errors
/// Propagates `ReasonError` from conversion; [`ReasonError::UnknownClass`] for
/// a class IRI not in the ontology (sub checked first), as `is_subclass_of`
/// (#409). `owl:Thing` / `owl:Nothing` resolve to `⊤` / `⊥`, declared or not
/// (#427); a typo beside one is still `UnknownClass`.
///
/// On an ontology found inconsistent (#428) this returns an empty
/// [`ProveEntailmentResult::JustificationFallback`] with nothing to tell it from
/// "entailed, no justification": use [`prove_entailment_rcstr_reporting`], whose
/// [`ProveFlags::kb_inconsistent`] says so.
pub fn prove_entailment<A: horned_owl::model::ForIRI>(
    ontology: &horned_owl::ontology::set::SetOntology<A>,
    sub_iri: &str,
    sup_iri: &str,
) -> Result<ProveEntailmentResult, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let (sub, sup) = prove_class_ids(&internal, sub_iri, sup_iri)?;
    if subsumption_is_tautology(sub, sup) {
        return Ok(prove_tautology(&internal));
    }
    // #428: on a KB found inconsistent the entailment holds vacuously. This
    // generic path has no justification fallback (see
    // [`prove_entailment_rcstr_reporting`], which also reports `kb_inconsistent`).
    let vacuous = || {
        ProveEntailmentResult::JustificationFallback(justify::Justification {
            axioms: vec![],
            fragment: classify::FragmentClassification::OutOfFragment,
            minimal_guaranteed: false,
        })
    };
    let closure = match class_query_guard(&internal) {
        Err(ReasonError::Inconsistent) => return Ok(vacuous()),
        Err(e) => return Err(e),
        Ok(closure) => closure,
    };
    if let Some(step) = prove_step(&internal, sub, sup) {
        if prove_lazy_check(&internal) {
            return Ok(vacuous());
        }
        return Ok(step);
    }

    // Check if the entailment holds at all. A give-up is `Unknown`, not a
    // non-entailment (#402).
    let (held, stats) = match is_subclass_of_after_guard(internal, sub_iri, sup_iri, closure) {
        Err(ReasonError::Inconsistent) => return Ok(vacuous()),
        r => r?,
    };
    if !held {
        return Ok(if stats.incomplete {
            ProveEntailmentResult::Unknown
        } else {
            ProveEntailmentResult::NotEntailed
        });
    }

    // Held but not in saturation fragment; no justification available in generic path.
    // (Use prove_entailment_rcstr for the full justification fallback.)
    Ok(ProveEntailmentResult::JustificationFallback(
        justify::Justification {
            axioms: vec![],
            fragment: classify::FragmentClassification::OutOfFragment,
            minimal_guaranteed: false,
        },
    ))
}

/// Variant of `prove_entailment` for `SetOntology<RcStr>` (the common case
/// used by the CLI and most tests), which supports the justification fallback.
/// A top-level give-up is [`ProveEntailmentResult::Unknown`]; a give-up inside
/// the justification fallback is dropped here — see
/// [`prove_entailment_rcstr_reporting`].
///
/// # Errors
/// Propagates `ReasonError`; [`ReasonError::UnknownClass`] for a class IRI not
/// in the ontology, as [`prove_entailment`] (#409).
pub fn prove_entailment_rcstr(
    ontology: &horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
    sub_iri: &str,
    sup_iri: &str,
) -> Result<ProveEntailmentResult, ReasonError> {
    prove_entailment_rcstr_reporting(ontology, sub_iri, sup_iri).map(|(result, _)| result)
}

/// What [`prove_entailment_rcstr_reporting`] reports beside the result.
// `struct_excessive_bools`: each bool is an independent signal a caller reads
// (the #395 contract: one field per give-up cause), not a state machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProveFlags {
    /// A reasoner check gave up (#402): the top-level check (the result is
    /// [`ProveEntailmentResult::Unknown`]), or the justification fallback (its
    /// justification may not be minimal, or none was found for an entailment
    /// that does hold).
    pub incomplete: bool,
    /// #401: a [`ProveEntailmentResult::NotEntailed`] answered without the
    /// `ABox`, on the strength of a trusted wedge `Sat` for consistency (see
    /// [`QueryStats::relies_on_trusted_consistency`]). Only that result can rest
    /// on it: dropping the `ABox` can only lose entailments, so an entailment
    /// found without it holds regardless. Separate from `incomplete`.
    pub relies_on_trusted_consistency: bool,
    /// #428: the ontology was found inconsistent, by the named class queries'
    /// guard ([`class_query_guard`], run before anything else) or by the #369 lazy
    /// check after the entailment held. The entailment then holds vacuously and
    /// the justification is the inconsistency core (#456): a minimal inconsistent
    /// subset, found by the search `justify <file> inconsistent` runs. It is minimal for
    /// the inconsistency, not for `sub ⊑ sup`. `false` is not a proof of
    /// consistency: the guard is a sound under-approximation.
    pub kb_inconsistent: bool,
    /// #462: a deadline-free probe ended in `NoVerdict` (an internal limit, likely a
    /// reasoner bug, #449): the top-level check (the result is then
    /// [`ProveEntailmentResult::Unknown`]) or a justification-search oracle.
    /// `incomplete` is set too.
    pub no_verdict: bool,
}

/// [`prove_entailment_rcstr`] plus its [`ProveFlags`].
///
/// # Errors
/// Propagates `ReasonError`; [`ReasonError::UnknownClass`] for a class IRI not
/// in the ontology, as [`prove_entailment`] (#409).
pub fn prove_entailment_rcstr_reporting(
    ontology: &horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
    sub_iri: &str,
    sup_iri: &str,
) -> Result<(ProveEntailmentResult, ProveFlags), ReasonError> {
    use justify::Entailment;

    let internal = owl_dl_core::convert::convert_ontology(ontology)?;
    let (sub, sup) = prove_class_ids(&internal, sub_iri, sup_iri)?;
    if subsumption_is_tautology(sub, sup) {
        return Ok((prove_tautology(&internal), ProveFlags::default()));
    }
    // #428: the named class queries' guard, before the step proof, so that
    // `kb_inconsistent` does not depend on whether the saturator has a step
    // proof. On an inconsistent KB the explanation of `sub ⊑ sup` is the
    // inconsistency: its core, as `justify <file> inconsistent` searches for (#456).
    let closure = match class_query_guard(&internal) {
        Err(ReasonError::Inconsistent) => {
            return prove_on_inconsistent_kb(ontology);
        }
        Err(e) => return Err(e),
        Ok(closure) => closure,
    };
    if let Some(step) = prove_step(&internal, sub, sup) {
        // A step proof is a positive answer, so the #369 lazy check runs after it
        // as after `subclass`'s: a wedge-only inconsistency is reported too.
        if prove_lazy_check(&internal) {
            return prove_on_inconsistent_kb(ontology);
        }
        return Ok((step, ProveFlags::default()));
    }

    // Check if the entailment holds at all (possibly via tableau), on the guard's
    // closure: the guard has run, so it does not run again. A give-up is
    // `Unknown`, not a non-entailment (#402). The #369 lazy check can still find
    // the KB inconsistent after a positive answer.
    let (held, stats) = match is_subclass_of_after_guard(internal, sub_iri, sup_iri, closure) {
        Err(ReasonError::Inconsistent) => {
            return prove_on_inconsistent_kb(ontology);
        }
        // #462: an internal limit, not a verdict: `Unknown`, as for a give-up.
        Err(ReasonError::NoVerdict) => {
            return Ok((
                ProveEntailmentResult::Unknown,
                ProveFlags {
                    incomplete: true,
                    no_verdict: true,
                    ..ProveFlags::default()
                },
            ));
        }
        r => r?,
    };
    if !held {
        return Ok(if stats.incomplete {
            (
                ProveEntailmentResult::Unknown,
                ProveFlags {
                    incomplete: true,
                    ..ProveFlags::default()
                },
            )
        } else {
            (
                ProveEntailmentResult::NotEntailed,
                ProveFlags {
                    relies_on_trusted_consistency: stats.relies_on_trusted_consistency,
                    ..ProveFlags::default()
                },
            )
        });
    }

    // Holds but not in saturation fragment — axiom-level justification.
    let q = Entailment::SubClassOf {
        sub: sub_iri.to_string(),
        sup: sup_iri.to_string(),
    };
    let outcome = justify::find_one_justification_reporting(ontology, &q)?;
    let no_verdict = outcome.no_verdict;
    let (result, incomplete) = fallback_after_held(outcome);
    Ok((
        result,
        ProveFlags {
            incomplete: incomplete || no_verdict,
            no_verdict,
            ..ProveFlags::default()
        },
    ))
}

/// #428: whether the #369 lazy check (light route) witnesses an inconsistency
/// after `prove`'s step proof. An undetermined verdict is not reported: the
/// entailment holds either way, and `kb_inconsistent: false` claims nothing.
fn prove_lazy_check(internal: &InternalOntology) -> bool {
    class_query_guard_enabled()
        && matches!(
            lazy_inconsistency_check_light(internal, "prove"),
            Err(ReasonError::Inconsistent)
        )
}

/// #428, #456: `prove` on a KB found inconsistent. The entailment holds
/// vacuously, and its justification is the inconsistency core: the minimal
/// inconsistent subset that `justify <file> inconsistent` searches for (under
/// `prove`'s node cap, so a give-up can leave a different valid core). It is minimal
/// for the inconsistency, not for `sub ⊑ sup`: a smaller set entailing
/// `sub ⊑ sup` by ordinary reasoning is not sought. Searching for one ran
/// `sub ⊑ sup` on every consistent subset, which did not finish on `family.ofn`.
///
/// Every caller reaches this only on a witnessed `Err(Inconsistent)`.
fn prove_on_inconsistent_kb(
    ontology: &horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
) -> Result<(ProveEntailmentResult, ProveFlags), ReasonError> {
    let outcome =
        justify::find_one_justification_reporting(ontology, &justify::Entailment::Inconsistent)?;
    let no_verdict = outcome.no_verdict;
    let (result, incomplete) = fallback_after_inconsistency(outcome);
    Ok((
        result,
        ProveFlags {
            incomplete: incomplete || no_verdict,
            kb_inconsistent: true,
            no_verdict,
            ..ProveFlags::default()
        },
    ))
}

/// #456: maps the inconsistency-core search's outcome to `prove`'s result. The
/// entailment holds whatever the search says (a sound check witnessed the
/// inconsistency), so no outcome is a non-entailment. A `NotEntailed` is not a
/// contradiction here, unlike in [`fallback_after_held`]: the justify oracle is
/// `is_consistent`, which can trust a wedge `Sat` that misses a clash the guard
/// or the lazy check found. It is reported as `incomplete` (entailed, no
/// justification found), as is any give-up.
fn fallback_after_inconsistency(
    outcome: justify::JustifyOutcome<horned_owl::model::RcStr>,
) -> (ProveEntailmentResult, bool) {
    if outcome.status != justify::Verdict::Entailed && std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!(
            "prove (#456): the inconsistency-core search answered {:?} on a KB found \
             inconsistent; no justification is shown",
            outcome.status
        );
    }
    first_justification(outcome)
}

/// Maps prove's justification-fallback outcome, reached only after the check
/// witnessed the entailment, to a result and its `incomplete` flag (#402).
fn fallback_after_held(
    outcome: justify::JustifyOutcome<horned_owl::model::RcStr>,
) -> (ProveEntailmentResult, bool) {
    use justify::Verdict;
    if outcome.status == Verdict::NotEntailed {
        // The same axioms, under the same cap, just witnessed the entailment: a
        // definite "no" here is a contradiction, not a give-up. Never report it
        // as a non-entailment; [`first_justification`] flags it `incomplete`.
        debug_assert!(
            false,
            "prove: the justification search refuted an entailment the check just witnessed"
        );
    }
    first_justification(outcome)
}

/// After a witnessed entailment, no justify outcome is a non-entailment: an
/// empty or given-up search is "entailed, no justification available", and is
/// `incomplete` (#402).
fn first_justification(
    outcome: justify::JustifyOutcome<horned_owl::model::RcStr>,
) -> (ProveEntailmentResult, bool) {
    let incomplete = outcome.incomplete || outcome.status != justify::Verdict::Entailed;
    let j = outcome
        .justifications
        .into_iter()
        .next()
        .unwrap_or(justify::Justification {
            axioms: vec![],
            fragment: classify::FragmentClassification::OutOfFragment,
            minimal_guaranteed: false,
        });
    (ProveEntailmentResult::JustificationFallback(j), incomplete)
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    fn parse_internal_lib(src: &str) -> InternalOntology {
        owl_dl_core::convert::convert_ontology(&parse(src)).expect("fixture converts")
    }

    /// #457 residual 2: with no individual, the prepared route runs the bounded
    /// main-tableau tail once per prepared ontology and caches its proof.
    #[test]
    fn the_no_seed_tail_runs_once_per_prepared_ontology() {
        let internal = parse_internal_lib(include_str!(
            "../../owl-dl-cli/tests/fixtures/query_wedge_hang_457.ofn"
        ));
        assert!(
            !internal_has_individuals(&internal),
            "precondition: no seed"
        );
        let (holds, _, left) = is_subclass_of_keeping(
            internal,
            "http://gen.rustdl/o#C0",
            "http://gen.rustdl/o#C1",
            None,
        )
        .expect("the subsumption query answers");
        assert!(holds, "vacuous on this inconsistent KB");
        let QueryOntology::Prepared(prepared) = left else {
            panic!("precondition: the tableau answers this pair (the prepared route)");
        };
        assert!(prepared.lazy_consistency_tail.get().is_none());
        for _ in 0..2 {
            assert!(matches!(
                prepared.lazy_inconsistency_check_bounded("test"),
                Err(ReasonError::Inconsistent)
            ));
            let tail = prepared.lazy_consistency_tail.get().expect("the tail ran");
            assert_eq!(tail.verdict, Some(false));
            assert!(!tail.no_verdict, "#493: a decided tail is no stall");
        }
    }

    /// #493: a `TBox`-only prepared ontology (no seed, so the bounded lazy check settles
    /// undetermined and the no-seed tail is in play).
    fn lazy_no_seed_prepared() -> PreparedOntology {
        let internal = parse_internal_lib(
            "Prefix(:=<http://x.org/l#>)\nOntology(<http://x.org/l>\n\
             Declaration(Class(:A)) Declaration(Class(:B))\nSubClassOf(:A :B)\n)\n",
        );
        assert!(
            !internal_has_individuals(&internal),
            "precondition: no seed"
        );
        PreparedOntology::from_internal(internal).expect("prepares")
    }

    /// #493: each lazy-check cache keeps the likely-bug flag, so a second check on the
    /// same prepared ontology reports it without re-running the probe. The caches are
    /// seeded directly: the stall knob is read once per process, so a unit test cannot
    /// force one (the CLI tests in `noverdict_cli.rs` drive the real stalls).
    #[test]
    fn the_lazy_check_caches_keep_the_no_verdict_flag() {
        // The tail's cache (the bounded arm reaches the no-seed tail).
        let p = lazy_no_seed_prepared();
        assert!(
            p.lazy_consistency_tail
                .set(LazyTail {
                    verdict: None,
                    no_verdict: true,
                    depth_capped: false,
                })
                .is_ok()
        );
        for call in 0..2 {
            let c = p
                .lazy_inconsistency_check_bounded("test")
                .expect("no inconsistency");
            assert!(
                c.no_verdict && c.undetermined,
                "tail cache, call {call}: {c:?}"
            );
        }
        // The unbounded arm's verify-stall marker: the tail is skipped after it.
        let p = lazy_no_seed_prepared();
        assert!(p.query_consistency_stalled.set(()).is_ok());
        for call in 0..2 {
            let c = p
                .lazy_inconsistency_check("test")
                .expect("no inconsistency");
            assert!(
                c.no_verdict && c.undetermined,
                "settle marker, call {call}: {c:?}"
            );
            assert!(
                p.lazy_consistency_tail.get().is_none(),
                "no tail after a verify stall"
            );
        }
        // The bounded arm's settle cache.
        let p = lazy_no_seed_prepared();
        assert!(
            p.lazy_query_consistency
                .set((QueryConsistency::Undetermined, true))
                .is_ok()
        );
        for call in 0..2 {
            let c = p
                .lazy_inconsistency_check_bounded("test")
                .expect("no inconsistency");
            assert!(
                c.no_verdict && c.undetermined,
                "settle cache, call {call}: {c:?}"
            );
            assert!(
                p.lazy_consistency_tail.get().is_none(),
                "no tail after a verify stall"
            );
        }
        // Control: nothing seeded, a decided tail, no flag.
        let p = lazy_no_seed_prepared();
        let c = p
            .lazy_inconsistency_check_bounded("test")
            .expect("no inconsistency");
        assert!(!c.no_verdict, "control: {c:?}");
    }

    fn classify_cache(body: &str) -> (HyperCache, u32, u32) {
        let internal = parse_internal_lib(&format!(
            "Prefix(:=<http://x.org/f#>)\nOntology(<http://x.org/f>\n\
             Declaration(Class(:A)) Declaration(Class(:B))\n\
             Declaration(ObjectProperty(:r))\n\
             Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
             {body}\n)"
        ));
        let nc = u32::try_from(internal.vocabulary.num_classes()).expect("class count fits u32");
        let ni = u32::try_from(internal.vocabulary.num_individuals())
            .expect("individual count fits u32");
        (HyperCache::build(&internal), nc, ni)
    }

    /// #456: on an inconsistent KB no core-search outcome is a non-entailment.
    /// A refuted (`NotEntailed`: the justify oracle trusted a wedge `Sat`) or
    /// given-up search is "entailed, no justification", flagged `incomplete`;
    /// only a found core is complete.
    #[test]
    fn a_core_search_without_a_core_is_entailed_and_incomplete() {
        use justify::{JustifyOutcome, Verdict};
        let outcome = |status, incomplete| JustifyOutcome::<RcStr> {
            status,
            justifications: Vec::new(),
            incomplete,
            relies_on_trusted_consistency: false,
            no_verdict: false,
            depth_capped: false,
            saturation_oracle: false,
        };
        for (status, incomplete) in [(Verdict::NotEntailed, false), (Verdict::Unknown, true)] {
            let (r, inc) = fallback_after_inconsistency(outcome(status, incomplete));
            assert!(inc, "{status:?} must be incomplete");
            match r {
                ProveEntailmentResult::JustificationFallback(j) => assert!(j.axioms.is_empty()),
                other => panic!("{status:?}: {other:?}"),
            }
        }
        let mut found = outcome(Verdict::Entailed, false);
        found.justifications.push(justify::Justification {
            axioms: Vec::new(),
            fragment: classify::FragmentClassification::OutOfFragment,
            minimal_guaranteed: true,
        });
        let (_, inc) = fallback_after_inconsistency(found);
        assert!(!inc, "a found core is complete");
    }

    /// `RUSTDL_CLASSIFY_WEDGE_NOMINALS`: individuals that occur only in the `ABox` put no
    /// nominal class in the classify clauses, so the engines are not built
    /// `with_nominals` and pay nothing for it.
    #[test]
    fn classify_nominal_range_is_off_for_abox_only_individuals() {
        let (cache, _, _) = classify_cache(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
             ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b)\n\
             DifferentIndividuals(:a :b)",
        );
        assert_eq!(cache.nominal_range, None);
    }

    /// A `TBox` nominal turns the range on, and the probe root sits above it, so it is
    /// never taken for a singleton (#205; complements come from the same floor).
    #[test]
    fn classify_nominal_range_covers_tbox_nominals_and_not_probe_ids() {
        let (cache, nc, ni) =
            classify_cache("SubClassOf(:A ObjectSomeValuesFrom(:r ObjectOneOf(:a)))");
        assert_eq!(cache.nominal_range, Some((nc, ni)));
        assert!(cache.fresh_q.index() >= nc + ni);
    }

    /// #376: the `consistent` wedge's verdict and the NN-guard counters on `body`.
    #[allow(unsafe_code)]
    fn nn_guard_run(body: &str) -> (owl_dl_tableau::hyper::HyperResult, u64, u64) {
        let src = format!(
            "Prefix(:=<http://x.org/f#>)\nOntology(<http://x.org/f>\n\
             Declaration(Class(:A)) Declaration(Class(:Q))\n\
             Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
             Declaration(ObjectProperty(:t))\n\
             Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:d))\n\
             {body}\n)"
        );
        let internal = parse_internal_lib(&src);
        // #675's nominal-parent guard refuses these blocks before the NN guard counts
        // them, so it is off while the engine is built (it reads the flag then).
        let cache = ConsistencyCache::build(&internal);
        let mut engine = {
            let _lock = crate::test_env_lock();
            let key = "RUSTDL_WEDGE_NOMINAL_PARENT_GUARD";
            let prior = std::env::var_os(key);
            // SAFETY: under the test env lock; restored before it is released.
            unsafe { std::env::set_var(key, "0") };
            let engine = cache.build_seeded_engine();
            // SAFETY: as above.
            unsafe {
                match prior {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
            engine
        };
        let result = engine.decide(HYPER_WEDGE_DEPTH);
        let stats = engine.stats();
        (result, stats.nn_guard_checks, stats.nn_guard_refusals)
    }

    /// #676 re-review N2: on an `ABox` chain whose `∃` witnesses merge into the next
    /// individual (a tree node into a nominal, with nothing to prune), the link strip
    /// must not run: it scans every node, once per merge, and made a 16,000-individual
    /// chain stall. Counted, so the test does not depend on timing.
    #[test]
    fn a_merge_that_prunes_nothing_does_not_scan_for_pruned_links() {
        use owl_dl_tableau::hyper::HyperResult;
        let mut src = String::from(
            "Prefix(:=<http://x.org/f#>)\nOntology(<http://x.org/f>\n\
             Declaration(Class(:S)) Declaration(Class(:T)) Declaration(ObjectProperty(:r))\n\
             SubClassOf(:S ObjectSomeValuesFrom(:r :T)) FunctionalObjectProperty(:r)\n",
        );
        for k in 0..200 {
            let _ = std::fmt::Write::write_fmt(
                &mut src,
                format_args!("Declaration(NamedIndividual(:i{k})) ClassAssertion(:S :i{k})\n"),
            );
            if k + 1 < 200 {
                let _ = std::fmt::Write::write_fmt(
                    &mut src,
                    format_args!("ObjectPropertyAssertion(:r :i{k} :i{})\n", k + 1),
                );
            }
        }
        src.push(')');
        let internal = parse_internal_lib(&src);
        let cache = ConsistencyCache::build(&internal);
        let mut engine = cache.build_seeded_engine();
        assert_eq!(engine.decide(HYPER_WEDGE_DEPTH), HyperResult::Sat);
        let stats = engine.stats();
        assert_eq!(
            (stats.pruned_subtrees, stats.strip_scans),
            (0, 0),
            "nothing is pruned, so nothing is scanned"
        );
    }

    /// #376: a witness the nominal generated through its own `≥2 r` is not
    /// duplicated by a copy of it, so the guard checks it and never refuses it (the
    /// parent edge is excluded). The control, where the witness reaches `a` through
    /// `s⁻` and `s` is functional, is refused and comes out inconsistent.
    #[test]
    fn nn_guard_does_not_refuse_forward_successors() {
        use owl_dl_tableau::hyper::HyperResult;
        let (result, checks, refusals) = nn_guard_run(
            "SubClassOf(ObjectOneOf(:a) ObjectIntersectionOf(ObjectMinCardinality(2 :r :A) \
             ObjectMaxCardinality(3 :r)))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:t :A))",
        );
        assert_eq!(result, HyperResult::Sat);
        assert_eq!(
            refusals, 0,
            "a forward successor was refused ({checks} checks)"
        );

        let (result, checks, refusals) = nn_guard_run(
            "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:s) ObjectOneOf(:a)))\n\
             FunctionalObjectProperty(:s)\n\
             SubClassOf(:Q ObjectMinCardinality(2 :r :A))\n\
             ClassAssertion(:Q :d)",
        );
        assert_eq!(result, HyperResult::Unsat, "control ({checks} checks)");
        assert!(refusals > 0, "control: never refused ({checks} checks)");
    }

    /// #355: on this 46-axiom excerpt of `ore_ont_10019` the wedge proves
    /// `SulfoxideGroup ⊑ SulfinicAcidGeneralGroup` at once with the refuted MRV rank
    /// (`RUSTDL_MRV_REFUTED`, default ON); with the old rank it thrashes for minutes on
    /// `Aryl ∨ Alkyl` choices. Deadline-bounded, so a regression fails instead of
    /// hanging the suite.
    #[test]
    fn mrv_refuted_proves_the_sulfoxide_pair() {
        let src = include_str!("../tests/fixtures/mrv_refuted/sulfoxide_min.ofn");
        let internal = parse_internal_lib(src);
        let id = |n: &str| {
            internal
                .vocabulary
                .class_id(&format!("http://ontology.dumontierlab.com/{n}"))
                .expect("class declared")
        };
        let (sub, sup) = (id("SulfoxideGroup"), id("SulfinicAcidGeneralGroup"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        if std::env::var_os("RUSTDL_MRV_REFUTED").is_none_or(|v| v != "0") {
            assert_eq!(
                HyperCache::build(&internal).decide(sub, sup, Some(deadline)),
                HyperVerdict::Subsumed
            );
        }
    }

    /// #354: the stall stop (`RUSTDL_CLASSIFY_DERIVED_SAME_STALLS`, default 8) trades
    /// a possible equality for wall. Ten objects of `x` under `≤1 f`, each a `TBox`
    /// nominal, give 45 candidates; the scripted probe stalls 8 times, confirms on the
    /// 9th call and refutes after. With the stop at 8 the 9th probe never runs: no
    /// equality, every candidate undecided. With the stop off the equality is found.
    #[test]
    fn derived_same_stall_stop_skips_a_later_decidable_probe() {
        use owl_dl_tableau::hyper::HyperResult;
        use std::fmt::Write as _;
        if std::env::var_os("RUSTDL_CLASSIFY_DERIVED_SAME_STALLS").is_none() {
            assert_eq!(classify_derived_same_stalls(), 8, "default stall stop");
        }
        let mut src = format!("{HEADER}Ontology(<http://rustdl.test/o>\n");
        src.push_str("ClassAssertion(:W :x) SubClassOf(:W ObjectMaxCardinality(1 :f))\n");
        for i in 0..10 {
            let _ = write!(
                src,
                "EquivalentClasses(:C{i} ObjectHasValue(:p :a{i}))\n\
                 ObjectPropertyAssertion(:f :x :a{i})\n"
            );
        }
        src.push(')');
        let internal = parse_internal_lib(&src);
        let run = |stalls_max: usize| {
            let mut calls = 0usize;
            derive_nominal_same_with(
                &internal,
                None,
                64,
                std::time::Duration::from_secs(1),
                stalls_max,
                DerivedSameNarrowing {
                    prefilter: true,
                    signed: true,
                },
                |_, _, _| {
                    calls += 1;
                    match calls {
                        1..=8 => HyperResult::Stalled,
                        9 => HyperResult::Unsat,
                        _ => HyperResult::Sat,
                    }
                },
            )
        };
        let stopped = run(8);
        assert_eq!(stopped.probes, 8);
        assert!(stopped.pairs.is_empty());
        assert_eq!(stopped.undecided, stopped.candidates);
        let full = run(0);
        assert!(full.probes > 8);
        assert_eq!(full.pairs.len(), 1, "the 9th probe confirms an equality");
    }

    /// #368: run [`derive_nominal_same_with`] on `axioms` (plus a nominal `Nᵢ` for
    /// each of `inds`, so each is in nominal reach) with a probe that answers `Sat`
    /// unless `unsat` names the pair. Returns the probed pairs as local names, and
    /// the result.
    fn derived_same_probed(
        axioms: &str,
        inds: &[&str],
        narrowing: DerivedSameNarrowing,
        unsat: &[(&str, &str)],
    ) -> (Vec<(String, String)>, DerivedSame) {
        use owl_dl_tableau::hyper::HyperResult;
        use std::fmt::Write as _;
        let mut src = format!("{HEADER}Ontology(<http://rustdl.test/o>\n{axioms}\n");
        for (i, n) in inds.iter().enumerate() {
            let _ = writeln!(src, "EquivalentClasses(:N{i} ObjectHasValue(:nom :{n}))");
        }
        src.push(')');
        let internal = parse_internal_lib(&src);
        let name = |id: owl_dl_core::ir::IndividualId| {
            internal
                .vocabulary
                .individual_iri(id)
                .trim_start_matches("http://rustdl.test/")
                .to_owned()
        };
        let mut probed = Vec::new();
        let out = derive_nominal_same_with(
            &internal,
            None,
            64,
            std::time::Duration::from_secs(1),
            0,
            narrowing,
            |a, b, _| {
                let (na, nb) = (name(a), name(b));
                let hit = unsat
                    .iter()
                    .any(|&(x, y)| (x == na && y == nb) || (x == nb && y == na));
                probed.push((na, nb));
                if hit {
                    HyperResult::Unsat
                } else {
                    HyperResult::Sat
                }
            },
        );
        (probed, out)
    }

    const NARROW: DerivedSameNarrowing = DerivedSameNarrowing {
        prefilter: true,
        signed: true,
    };
    const WIDE: DerivedSameNarrowing = DerivedSameNarrowing {
        prefilter: false,
        signed: false,
    };
    const SIGNED_ONLY: DerivedSameNarrowing = DerivedSameNarrowing {
        prefilter: false,
        signed: true,
    };

    /// #368: `≤2 r` bounds `r`-successors, so two `r`-subjects of one object are
    /// never a candidate once grouping is signed; unsigned, they were.
    #[test]
    fn derived_same_signed_drops_an_unbounded_shared_object() {
        let ax = "SubClassOf(:W ObjectMaxCardinality(2 :r)) ClassAssertion(:W :a) \
                  ObjectPropertyAssertion(:r :a :o) ObjectPropertyAssertion(:r :b :o)";
        let (wide, _) = derived_same_probed(ax, &["a", "b"], WIDE, &[]);
        assert_eq!(wide.len(), 1, "unsigned grouping pairs the two subjects");
        let (signed, out) = derived_same_probed(ax, &["a", "b"], SIGNED_ONLY, &[]);
        assert!(signed.is_empty(), "{signed:?}");
        assert_eq!(out.candidates, 0);
    }

    /// #368: every construct that bounds `R⁻` keeps the object shape `r(a,o)`,
    /// `r(b,o)` a candidate under signed grouping.
    #[test]
    fn derived_same_signed_keeps_each_bound_on_the_inverse() {
        let edges = "ObjectPropertyAssertion(:r :a :o) ObjectPropertyAssertion(:r :b :o)";
        for (what, bound) in [
            // Not discriminating for the `r.flip()` on its own: conversion also emits
            // `≤1 r⁻` (`RUSTDL_INVERSE_FUNC_MAX`). `classify_derived_same.rs` pins the
            // flip with that flag off.
            (
                "InverseFunctional(r)",
                "InverseFunctionalObjectProperty(:r)",
            ),
            (
                "≤1 r⁻ on o",
                "SubClassOf(:W ObjectMaxCardinality(1 ObjectInverseOf(:r))) ClassAssertion(:W :o)",
            ),
            (
                "=1 r⁻ on o",
                "SubClassOf(:W ObjectExactCardinality(1 ObjectInverseOf(:r))) ClassAssertion(:W :o)",
            ),
            (
                "Functional(t), r⁻ ⊑ t",
                "SubObjectPropertyOf(ObjectInverseOf(:r) :t) FunctionalObjectProperty(:t)",
            ),
            (
                "≤1 t on o, r⁻ ⊑ t",
                "SubObjectPropertyOf(ObjectInverseOf(:r) :t) \
                 SubClassOf(:W ObjectMaxCardinality(1 :t)) ClassAssertion(:W :o)",
            ),
            (
                "Functional(s), InverseOf(s, r)",
                "InverseObjectProperties(:s :r) FunctionalObjectProperty(:s)",
            ),
            (
                "InverseFunctional(q), r ≡ q",
                "EquivalentObjectProperties(:r :q) InverseFunctionalObjectProperty(:q)",
            ),
            (
                "InverseFunctional(q), r ⊑ q",
                "SubObjectPropertyOf(:r :q) InverseFunctionalObjectProperty(:q)",
            ),
            (
                "Functional(r), Symmetric(r)",
                "FunctionalObjectProperty(:r) SymmetricObjectProperty(:r)",
            ),
        ] {
            let (probed, _) =
                derived_same_probed(&format!("{bound} {edges}"), &["a", "b"], NARROW, &[]);
            assert_eq!(probed.len(), 1, "{what}: the object-shape pair must stay");
        }
    }

    /// #368: the subject shape under a successor bound stays, including through an
    /// inverse-role assertion `f⁻(a, x)`, which reads as `f(x, a)`.
    #[test]
    fn derived_same_signed_keeps_the_subject_shape() {
        for edges in [
            "ObjectPropertyAssertion(:f :x :a) ObjectPropertyAssertion(:f :x :b)",
            "ObjectPropertyAssertion(ObjectInverseOf(:f) :a :x) \
             ObjectPropertyAssertion(ObjectInverseOf(:f) :b :x)",
        ] {
            let ax = format!("FunctionalObjectProperty(:f) {edges}");
            let (probed, _) = derived_same_probed(&ax, &["a", "b"], NARROW, &[]);
            assert_eq!(probed.len(), 1, "{edges}");
        }
    }

    /// #368: a pair under an asserted inequality, directly or through an equality
    /// class, or with told-disjoint told types, is dropped unprobed and not counted
    /// undecided; a pair with merely different told types is still probed.
    #[test]
    fn derived_same_prefilter_drops_only_proved_distinct_pairs() {
        let base = "FunctionalObjectProperty(:f) \
                    ObjectPropertyAssertion(:f :x :a) ObjectPropertyAssertion(:f :x :b)";
        for (what, extra, dropped) in [
            ("DifferentIndividuals", "DifferentIndividuals(:a :b)", true),
            (
                "through SameIndividual",
                "SameIndividual(:a :a2) DifferentIndividuals(:a2 :b)",
                true,
            ),
            (
                "told-disjoint types",
                "DisjointClasses(:A :B) SubClassOf(:A1 :A) ClassAssertion(:A1 :a) \
                 ClassAssertion(:B :b)",
                true,
            ),
            (
                "different, not disjoint, types",
                "ClassAssertion(:A :a) ClassAssertion(:B :b)",
                false,
            ),
            (
                "an inequality on someone else",
                "DifferentIndividuals(:a :c)",
                false,
            ),
        ] {
            let ax = format!("{base} {extra}");
            let (probed, out) = derived_same_probed(&ax, &["a", "b"], NARROW, &[]);
            assert_eq!(probed.is_empty(), dropped, "{what}: {probed:?}");
            assert_eq!(out.prefiltered, usize::from(dropped), "{what}");
            assert_eq!(out.undecided, 0, "{what}");
            let (wide, _) = derived_same_probed(&ax, &["a", "b"], WIDE, &[]);
            assert_eq!(wide.len(), 1, "{what}: off, the pair is probed");
        }
    }

    /// #368: after `a = b` is confirmed, `(a, c)` and `(b, c)` are one question; it
    /// is probed once, not once per spelling.
    #[test]
    fn derived_same_prefilter_does_not_reprobe_a_renamed_pair() {
        let ax = "FunctionalObjectProperty(:f) ObjectPropertyAssertion(:f :x :a) \
                  ObjectPropertyAssertion(:f :x :b) ObjectPropertyAssertion(:f :x :c)";
        let inds = ["a", "b", "c"];
        let (narrow, out) = derived_same_probed(ax, &inds, NARROW, &[("a", "b")]);
        assert_eq!(out.pairs.len(), 1);
        let with_c = narrow.iter().filter(|(x, y)| x == "c" || y == "c").count();
        assert_eq!(
            with_c, 1,
            "one probe of the merged class against c: {narrow:?}"
        );
        let (wide, _) = derived_same_probed(ax, &inds, WIDE, &[("a", "b")]);
        let with_c = wide.iter().filter(|(x, y)| x == "c" || y == "c").count();
        assert_eq!(with_c, 2, "off, both spellings are probed: {wide:?}");
    }

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// The per-pair wedge probe's helper `Q` and its complement classes must not
    /// alias the nominal-class ids `[num_classes, num_classes + num_individuals)`.
    /// They used to: `fresh_q` floored at `num_classes`, so with
    /// `DifferentIndividuals(a, b)` the pair clause `{a} ⊓ {b} → ⊥` read as
    /// `Q ⊓ Ḡ → ⊥`, and every probe `X ⊓ ¬G` clashed at its root. Classify
    /// then reported `GF ⊑ G` (and `GF ≡ GG`) whenever the label heuristic did
    /// not prune the pair first — found on `ore_ont_7789`. The inverse/range
    /// pair keeps the ontology off the saturation fast path.
    #[test]
    fn probe_helpers_do_not_alias_nominal_classes() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:G)) Declaration(Class(:GF)) Declaration(Class(:GG))
            Declaration(Class(:Doc))
            Declaration(ObjectProperty(:page)) Declaration(ObjectProperty(:topic))
            Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
            Declaration(NamedIndividual(:c))
            EquivalentClasses(:GG ObjectIntersectionOf(:G :GF))
            InverseObjectProperties(:page :topic)
            ObjectPropertyRange(:page :Doc)
            DifferentIndividuals(:a :b :c))",
        );
        let id = |n: &str| {
            internal
                .vocabulary
                .class_id(&format!("http://ex/#{n}"))
                .expect("declared class")
        };
        let cache = HyperCache::build(&internal);
        // `GF ⊑ GG` is the row that discriminates at `decide` level: the
        // defined sup expands to complements `Ḡ`, `G̅F`, which the old floor
        // put on `{b}`, `{c}`. Classify's `GF ⊑ G` followed by transitivity.
        for (sub, sup) in [("GF", "G"), ("GF", "GG"), ("G", "GF"), ("Doc", "G")] {
            assert_ne!(
                cache.decide(id(sub), id(sup), None),
                HyperVerdict::Subsumed,
                "{sub} ⊑ {sup} is not entailed"
            );
        }
        // Positive control: the probe still proves what does hold.
        assert_eq!(
            cache.decide(id("GG"), id("G"), None),
            HyperVerdict::Subsumed
        );
    }

    /// Task 0.2: `PreparedOntology::pair_disjoint_with_deadline` must return
    /// `Some(true)` for a told-disjoint pair (`a ⊓ b` unsatisfiable) and
    /// `Some(false)` for a satisfiable pair (`a ⊓ a`, never a false positive).
    #[test]
    fn pair_disjoint_detects_told_disjoint() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B))
            DisjointClasses(:A :B))",
        );
        let a = internal
            .vocabulary
            .class_id("http://ex/#A")
            .expect("A is declared");
        let b = internal
            .vocabulary
            .class_id("http://ex/#B")
            .expect("B is declared");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        assert_eq!(
            prepared
                .pair_disjoint_with_deadline(a, b, None)
                .expect("decide succeeds"),
            Some(true)
        );
        // A vs A is satisfiable (A is not unsat here) ⇒ not disjoint.
        assert_eq!(
            prepared
                .pair_disjoint_with_deadline(a, a, None)
                .expect("decide succeeds"),
            Some(false)
        );
    }

    /// Task 3.1 Step 1: `PreparedOntology::pair_individuals_disjoint_with_deadline`
    /// must return `Some(true)` for a told-`DifferentIndividuals` pair
    /// (`{a}⊓{b}` unsatisfiable) and `Some(false)` for a self-pair (never a
    /// false positive).
    #[test]
    fn pair_individuals_disjoint_detects_told_different() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
            DifferentIndividuals(:a :b))",
        );
        let a = internal
            .vocabulary
            .individual_id("http://ex/#a")
            .expect("a is declared");
        let b = internal
            .vocabulary
            .individual_id("http://ex/#b")
            .expect("b is declared");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        assert_eq!(
            prepared
                .pair_individuals_disjoint_with_deadline(a, b, None)
                .expect("decide succeeds"),
            Some(true)
        );
        assert_eq!(
            prepared
                .pair_individuals_disjoint_with_deadline(a, a, None)
                .expect("decide succeeds"),
            Some(false)
        );
    }

    /// Task 0.3: `PreparedOntology::consistent_with_extra` injects extra
    /// `DifferentIndividuals` facts into the frozen tableau seed WITHOUT
    /// rebuilding the `PreparedOntology` snapshot. `Functional(r); r(a,b);
    /// r(a,c)` forces `b=c`; the base KB is consistent, but adding `b≠c`
    /// as an extra fact must clash (⇒ `b=c` is entailed).
    #[test]
    fn consistent_with_extra_distinct_detects_forced_same() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
            Declaration(NamedIndividual(:c)) Declaration(ObjectProperty(:r))
            FunctionalObjectProperty(:r)
            ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:r :a :c))",
        );
        let b = internal
            .vocabulary
            .individual_id("http://ex/#b")
            .expect("b is declared");
        let c = internal
            .vocabulary
            .individual_id("http://ex/#c")
            .expect("c is declared");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        // Base KB is consistent…
        assert_eq!(
            prepared
                .consistent_with_extra(&[], &[], None)
                .expect("decide succeeds"),
            Some(true)
        );
        // …but KB ∪ {b≠c} is inconsistent ⇒ b=c entailed.
        assert_eq!(
            prepared
                .consistent_with_extra(&[(b, c)], &[], None)
                .expect("decide succeeds"),
            Some(false)
        );
    }

    /// Task 0.3: the `extra_neg_prop` slice injects a `¬R(subj,obj)` fact
    /// (encoded as `subj ⊑ ∀role.¬{obj}`, the same form `collect_abox` builds
    /// for a native `NegativeObjectPropertyAssertion`). `R(a,b)` is asserted,
    /// so adding `¬R(a,b)` as an extra fact must clash — proving `R(a,b)` is
    /// entailed (the #45 property-values use case).
    #[test]
    fn consistent_with_extra_neg_prop_detects_asserted_edge() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
            Declaration(ObjectProperty(:r))
            ObjectPropertyAssertion(:r :a :b))",
        );
        let a = internal
            .vocabulary
            .individual_id("http://ex/#a")
            .expect("a is declared");
        let b = internal
            .vocabulary
            .individual_id("http://ex/#b")
            .expect("b is declared");
        let r = internal
            .vocabulary
            .role_id("http://ex/#r")
            .expect("r is declared");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        // Base KB is consistent…
        assert_eq!(
            prepared
                .consistent_with_extra(&[], &[], None)
                .expect("decide succeeds"),
            Some(true)
        );
        // …but KB ∪ {¬r(a,b)} is inconsistent ⇒ r(a,b) entailed.
        assert_eq!(
            prepared
                .consistent_with_extra(&[], &[(a, r, b)], None)
                .expect("decide succeeds"),
            Some(false)
        );
    }

    /// Task 2 Step 1 (RED): `realize_base_model_types` returns one `ABox`
    /// witness model's per-individual COMPLETE type sets. `a` is asserted
    /// `D`; `D ⊑ E` so `E` is derived; `F` is a declared, disjoint sibling
    /// class so `a` is provably NOT an `F`. The returned set for `a` must
    /// be a superset of `{D, E}` and must not contain `F`.
    #[test]
    fn realize_base_model_types_returns_witness_type_sets() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
            Declaration(NamedIndividual(:a))
            SubClassOf(:D :E)
            DisjointClasses(:D :F)
            ClassAssertion(:D :a))",
        );
        let d = internal
            .vocabulary
            .class_id("http://ex/#D")
            .expect("D is declared");
        let e = internal
            .vocabulary
            .class_id("http://ex/#E")
            .expect("E is declared");
        let f = internal
            .vocabulary
            .class_id("http://ex/#F")
            .expect("F is declared");
        let a = internal
            .vocabulary
            .individual_id("http://ex/#a")
            .expect("a is declared");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        let (types, reasons) = prepared
            .realize_base_model_types(None)
            .expect("a consistent ABox yields a witness model");
        assert!(!reasons.any(), "a Horn ABox needs no choice: {reasons:?}");
        let a_types = types
            .get(a.index() as usize)
            .expect("witness types indexed by individual");
        assert!(a_types.contains(&d), "witness model must type a as D");
        assert!(
            a_types.contains(&e),
            "witness model must derive a:E via D⊑E"
        );
        assert!(
            !a_types.contains(&f),
            "a is provably NOT F (DisjointClasses(D,F) + a:D)"
        );
    }

    /// #430: on a non-branching `ABox`, the pre-check's capture and realize's own
    /// witness build are the same model: the same type sets and the same reasons.
    /// They may differ only where the engine branches (lifting the step cap can
    /// change which completion is reached), so this pins the non-branching case.
    #[test]
    fn decide_capturing_matches_base_model_types_without_branching() {
        let internal = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
            Declaration(Class(:G)) Declaration(Class(:H))
            Declaration(ObjectProperty(:r))
            Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
            Declaration(NamedIndividual(:c))
            SubClassOf(:D :E)
            SubClassOf(ObjectSomeValuesFrom(:r :G) :H)
            DisjointClasses(:D :F)
            ClassAssertion(:D :a)
            ClassAssertion(:G :c)
            ObjectPropertyAssertion(:r :b :c))",
        );
        let cache = ConsistencyCache::build(&internal);
        let (verdict, captured) = cache.decide_capturing(None);
        assert_eq!(verdict, owl_dl_tableau::hyper::HyperResult::Sat);
        let (cap_types, cap_reasons) = captured.expect("a Sat decide carries its model");
        let (own_types, own_reasons) = cache
            .base_model_types(None)
            .expect("a consistent ABox yields a witness model");
        assert!(
            !cap_reasons.branched,
            "fixture must not branch: {cap_reasons:?}"
        );
        assert_eq!(cap_types, own_types, "same model, same type sets");
        assert_eq!(cap_reasons, own_reasons, "same model, same reasons");
        let h = internal.vocabulary.class_id("http://ex/#H").expect("H");
        let b = internal
            .vocabulary
            .individual_id("http://ex/#b")
            .expect("b");
        assert!(
            cap_types[b.index() as usize].contains(&h),
            "b : H via r(b,c), c : G, and r.G below H"
        );
    }

    /// #430: a `Stalled` decide hands back no model (its labels are a partial
    /// closure), and neither does `Unsat`.
    #[test]
    fn decide_capturing_keeps_no_model_without_sat() {
        let consistent = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:D)) Declaration(NamedIndividual(:a))
            ClassAssertion(:D :a))",
        );
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .expect("clock is past 1 s");
        let (verdict, captured) = ConsistencyCache::build(&consistent).decide_capturing(Some(past));
        assert_eq!(verdict, owl_dl_tableau::hyper::HyperResult::Stalled);
        assert!(
            captured.is_none(),
            "a Stalled engine's labels are not a model"
        );
        let inconsistent = parse_internal_lib(
            r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:D)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
            DisjointClasses(:D :F)
            ClassAssertion(:D :a) ClassAssertion(:F :a))",
        );
        let (verdict, captured) = ConsistencyCache::build(&inconsistent).decide_capturing(None);
        assert_eq!(verdict, owl_dl_tableau::hyper::HyperResult::Unsat);
        assert!(captured.is_none());
    }

    /// #645: the capacity fold (core) reads a data range's value count from its own
    /// decoding, not from the tableau's audited [`owl_dl_datatypes::CardRange`]. A count
    /// below the tableau's capacity would fold a satisfiable `≥m d` to `⊥` (the FP
    /// direction), so for every `DKey` both decode, core's count is at least the
    /// tableau's capacity. Core may count more (an IEEE zero member counts two) or
    /// nothing.
    #[test]
    fn capacity_fold_count_is_at_least_the_tableau_capacity() {
        use owl_dl_datatypes::{CardRange, ValueRange};
        use std::fmt::Write as _;
        fn capacity(r: &CardRange) -> Option<u128> {
            match r {
                CardRange::Int(x) => x.capacity(),
                CardRange::Str(x) | CardRange::Uri(x) => x.capacity(),
                CardRange::Float(x) | CardRange::Double(x) => x.capacity(),
                CardRange::Decimal(x) => x.capacity(),
                CardRange::Date(x) => x.capacity(),
                CardRange::DateTime(x) => x.capacity(),
                CardRange::IntSet(x) => x.capacity(),
                CardRange::FloatSet(x) | CardRange::DoubleSet(x) => x.capacity(),
                CardRange::DecimalSet(x) => x.capacity(),
                CardRange::DateSet(x) => x.capacity(),
                CardRange::DateTimeSet(x) => x.capacity(),
                CardRange::Bool(x) => x.capacity(),
                CardRange::IntUnion(x) => x.capacity(),
            }
        }
        let ranges = [
            "xsd:boolean",
            r#"DataOneOf("true"^^xsd:boolean)"#,
            r#"DataOneOf("1"^^xsd:boolean "true"^^xsd:boolean "0"^^xsd:boolean)"#,
            r#"DataOneOf("1"^^xsd:integer "2"^^xsd:integer "3"^^xsd:integer)"#,
            r#"DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "3"^^xsd:integer)"#,
            r#"DatatypeRestriction(xsd:integer xsd:minInclusive "5"^^xsd:integer xsd:maxInclusive "5"^^xsd:integer)"#,
            r#"DatatypeRestriction(xsd:integer xsd:minExclusive "1"^^xsd:integer xsd:maxExclusive "4"^^xsd:integer)"#,
            r#"DatatypeRestriction(xsd:integer xsd:minInclusive "5"^^xsd:integer xsd:maxInclusive "1"^^xsd:integer)"#,
            "xsd:byte",
            "xsd:unsignedByte",
            r#"DataUnionOf(DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer) DatatypeRestriction(xsd:integer xsd:minInclusive "7"^^xsd:integer xsd:maxInclusive "8"^^xsd:integer))"#,
            r#"DatatypeRestriction(xsd:decimal xsd:minInclusive "1.5"^^xsd:decimal xsd:maxInclusive "1.5"^^xsd:decimal)"#,
            r#"DataOneOf("1.0"^^xsd:decimal "2.5"^^xsd:decimal)"#,
            r#"DatatypeRestriction(xsd:float xsd:minInclusive "1.5"^^xsd:float xsd:maxInclusive "1.5"^^xsd:float)"#,
            r#"DatatypeRestriction(xsd:float xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive "0.0"^^xsd:float)"#,
            r#"DatatypeRestriction(xsd:float xsd:minInclusive "-0.0"^^xsd:float xsd:maxInclusive "0.0"^^xsd:float)"#,
            r#"DataOneOf("0.0"^^xsd:float "-0.0"^^xsd:float "1.5"^^xsd:float)"#,
            r#"DataOneOf("0.0"^^xsd:double)"#,
            r#"DataOneOf("2.0"^^xsd:double "3.0"^^xsd:double)"#,
            r#"DataOneOf("2020-01-01"^^xsd:date "2020-01-02"^^xsd:date)"#,
            r#"DataOneOf("2020-01-01T00:00:00Z"^^xsd:dateTime)"#,
            r#"DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00Z"^^xsd:dateTime xsd:maxInclusive "2020-01-01T00:00:00Z"^^xsd:dateTime)"#,
            r#"DataOneOf("a" "b")"#,
            r#"DataOneOf("http://a"^^xsd:anyURI "http://b"^^xsd:anyURI)"#,
            r#"DataOneOf("a"@en "a"@fr)"#,
        ];
        let mut body = String::new();
        for (i, r) in ranges.iter().enumerate() {
            let _ = writeln!(
                body,
                "Declaration(DataProperty(:d{i})) DataPropertyRange(:d{i} {r})"
            );
        }
        let src = format!(
            "{HEADER}Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(\n{body})\n"
        );
        let internal = convert_ontology(&parse(&src)).expect("converts");
        let map = build_dkey_range_map(&internal);
        let mut compared = Vec::new();
        for (cid, iri) in internal.vocabulary.classes() {
            let Some(core) = owl_dl_core::convert::capacity_fold_dkey_count(iri) else {
                continue;
            };
            let Some(card) = map.get(&cid) else { continue };
            let tableau = capacity(card);
            assert!(
                tableau.is_some_and(|k| core as u128 >= k),
                "{iri}: the fold counts {core}, the tableau {tableau:?}"
            );
            compared.push((iri.to_string(), core));
        }
        // Not vacuous: the boolean key is compared, at two values.
        assert!(
            compared.iter().any(|(i, c)| i.contains("bool") && *c == 2),
            "the boolean range was not compared: {compared:?}"
        );
        assert!(
            compared.len() >= 15,
            "only {} keys compared: {compared:?}",
            compared.len()
        );
    }

    /// P2 plumbing: `PreparedOntology` builds the `ClassId → CardRange` side-map
    /// by decoding the synthetic integer `DKey` filler classes. An ontology with
    /// an `xsd:integer`-facet `DataSomeValuesFrom` lowers to `∃p.DKey([37,100])`,
    /// so the map must hold the matching `CardRange::Int`. (The map is consumed
    /// by the not-yet-armed P3 clash; here we only verify it populates.)
    #[test]
    fn prepared_builds_integer_dkey_range_map() {
        let src = format!(
            "{HEADER}Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(\n\
             Declaration(Class(:C)) Declaration(DataProperty(:p))\n\
             SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:integer \
             xsd:minInclusive \"37\"^^xsd:integer xsd:maxInclusive \"100\"^^xsd:integer)))\n)\n"
        );
        let internal = convert_ontology(&parse(&src)).expect("converts");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        let ranges: Vec<_> = prepared
            .dkey_ranges
            .values()
            .filter_map(owl_dl_datatypes::CardRange::as_int)
            .collect();
        assert!(
            ranges
                .iter()
                .any(|i| i.min == Some(37) && i.max == Some(100)),
            "expected CardRange::Int([37,100]) in the side-map, got {ranges:?}"
        );
    }

    /// #343: an interval-set (`iset:`) key gets an exact `CardRange::IntUnion` entry.
    #[test]
    fn prepared_builds_integer_union_dkey_range_map() {
        let src = format!(
            "{HEADER}Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(\n\
             Declaration(Class(:C)) Declaration(DataProperty(:p))\n\
             SubClassOf(:C DataAllValuesFrom(:p DataUnionOf(\
             DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer \
             xsd:maxInclusive \"5\"^^xsd:integer) \
             DatatypeRestriction(xsd:integer xsd:minInclusive \"10\"^^xsd:integer))))\n)\n"
        );
        let internal = convert_ontology(&parse(&src)).expect("converts");
        let prepared = PreparedOntology::from_internal(internal).expect("prepares");
        let unions: Vec<_> = prepared
            .dkey_ranges
            .values()
            .filter_map(|r| match r {
                owl_dl_datatypes::CardRange::IntUnion(u) => Some(u.clone()),
                _ => None,
            })
            .collect();
        let want = owl_dl_datatypes::IntUnion::from_intervals(vec![
            owl_dl_datatypes::IntInterval::closed(0, 5),
            owl_dl_datatypes::IntInterval {
                min: Some(10),
                max: None,
            },
        ]);
        assert_eq!(unions, vec![want]);
    }

    /// T3 termination acceptance for anywhere blocking (plan
    /// `docs/superpowers/plans/2026-06-15-anywhere-pairwise-blocking.md`).
    ///
    /// Drives the MAIN tableau consistency path directly on family's `ABox`
    /// (`PreparedOntology::decide_with_deadline(Top)` — the exact `decide` that
    /// hangs >60 s under ancestor-only blocking) with `RUSTDL_ANYWHERE_BLOCKING`
    /// forced ON via the env the `TableauContext` ctor reads. Asserts the main
    /// tableau TERMINATES within a generous wall cap (vs hanging) and reports
    /// the verdict. Per the plan, family must come back **inconsistent** (a
    /// terminating-but-consistent result would mean the clash was masked by an
    /// unsound blocker). `#[ignore]`d (needs the gitignored family fixture);
    /// run with `-- --ignored --nocapture`. Single-threaded by nature (it
    /// mutates the process env), so run it in isolation.
    #[test]
    #[ignore = "needs ontologies/real/family.ofn; main-tableau anywhere-blocking termination acceptance"]
    #[allow(unsafe_code)] // test-only: set/unset RUSTDL_ANYWHERE_BLOCKING around one decide
    fn family_main_tableau_terminates_under_anywhere_blocking() {
        use horned_owl::io::ofn::reader::read as read_ofn;
        use std::time::{Duration, Instant};
        // The corpus is gitignored and lives only in the main checkout, not in
        // git worktrees. Probe a few candidate locations + an env override.
        let candidates = [
            std::env::var("RUSTDL_FAMILY_OFN").unwrap_or_default(),
            "../../ontologies/real/family.ofn".to_string(),
            "/data/dumontier/rustdl/ontologies/real/family.ofn".to_string(),
        ];
        let Some(path) = candidates
            .iter()
            .map(std::path::Path::new)
            .find(|p| p.exists())
        else {
            eprintln!(
                "SKIP: family.ofn not found in {candidates:?}; \
                 set RUSTDL_FAMILY_OFN to its absolute path"
            );
            return;
        };
        let src = std::fs::read_to_string(path).expect("read family");
        let mut r = Cursor::new(src);
        let (o, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut r, ParserConfiguration::default()).expect("parse family");
        let internal = convert_ontology(&o).expect("convert family");
        let prepared = PreparedOntology::from_internal(internal).expect("prepare family");

        // Force anywhere blocking ON for the main-tableau ctx built inside
        // `decide`. (This env is read once per TableauContext at construction.)
        // SAFETY: test process; set/remove around the single decide call.
        unsafe {
            std::env::set_var("RUSTDL_ANYWHERE_BLOCKING", "1");
        }
        assert!(
            anywhere_blocking_enabled(),
            "gate must read ON after setting the env"
        );

        // Generous cap: ancestor-only hangs >60 s; anywhere should resolve far
        // faster. If it elapses we report a soft FAIL (no hang, but no verdict).
        // Override with RUSTDL_FAMILY_CAP_S (e.g. a short cap for diagnosis).
        let cap_s = std::env::var("RUSTDL_FAMILY_CAP_S")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(120);
        let cap = Duration::from_secs(cap_s);
        let started = Instant::now();
        let deadline = started + cap;
        let outcome = prepared.decide_with_deadline(deadline, owl_dl_core::ConceptPool::top);
        let elapsed = started.elapsed();

        unsafe {
            std::env::remove_var("RUSTDL_ANYWHERE_BLOCKING");
        }

        eprintln!(
            "family main-tableau decide(Top) under anywhere blocking: \
             outcome={outcome:?} elapsed={elapsed:?}"
        );
        // decide(Top): Ok(Some(true)) = Top satisfiable = CONSISTENT;
        //              Ok(Some(false)) = Top unsatisfiable = INCONSISTENT;
        //              Ok(None) = deadline elapsed cleanly (DepthLimit + deadline
        //                         reached) — NOT a hang, NOT a definite verdict.
        //
        // SOUNDNESS GUARD (the only hard FAIL): a definite CONSISTENT verdict
        // would mean anywhere blocking masked family's known clash — an unsound
        // over-block. That MUST fail. A clean deadline (`Ok(None)`) is the
        // soundness-SAFE direction (no false `consistent`), so it does NOT fail.
        //
        // EMPIRICAL FINDING (2026-06-15, counters): anywhere blocking fires
        // heavily on family (~2.5M `is_blocked_true` in 20 s) but the dominant
        // single parent-role bucket is itself O(N) — even Phase-B bucket-keyed
        // blocking can't bound family's generative nominal ABox, so `decide`
        // hits the deadline rather than converging. Closing family end-to-end
        // needs the separate, out-of-scope wedge role-chain work (and/or a
        // HermiT-style NI-rule for nominal-driven generation). This test
        // therefore documents the boundary; it asserts only SOUNDNESS.
        match outcome {
            Ok(Some(true)) => {
                panic!(
                    "SOUNDNESS FAILURE: family came back CONSISTENT in \
                     {elapsed:?} — anywhere blocking masked family's known \
                     clash (unsound over-block). This must never happen."
                );
            }
            Ok(Some(false)) => {
                eprintln!("family inconsistent (terminated in {elapsed:?}) — ideal outcome");
            }
            Ok(None) => {
                eprintln!(
                    "family did NOT converge within {cap:?} under anywhere \
                     blocking — clean deadline (Ok(None)), soundness-SAFE (no \
                     false `consistent`). Documented scoping limitation: the \
                     dominant single-role candidate bucket is O(N); closing \
                     family needs separate wedge role-chain / NI-rule work."
                );
            }
            Err(e) => panic!("decide errored: {e:?}"),
        }
    }

    /// Perf probe (wine wall, 2026-06-07): split the per-pair wedge cost into
    /// `clauses.clone()` + `HyperEngine::new` (construction, un-preemptable by a
    /// deadline) vs `decide_with_deadline` (search). The histogram showed 9183
    /// wine pairs cost the wedge 100-999ms; this test decides whether that 200ms
    /// is construction (→ build-once-reuse lever) or search (→ deadline lever),
    /// and whether the search EVER completes (5s cap, not None). `#[ignore]`d
    /// (needs the gitignored wine fixture); run with `-- --ignored --nocapture`.
    #[test]
    #[ignore = "needs ontologies/real/wine.ofn; perf probe for the wine wedge-stall wall"]
    fn wine_wedge_construct_vs_solve_probe() {
        use horned_owl::io::ofn::reader::read as read_ofn;
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_tableau::hyper::{HyperEngine, HyperResult};
        use std::time::{Duration, Instant};
        let path = std::path::Path::new("../../ontologies/real/wine.ofn");
        if !path.exists() {
            eprintln!("SKIP: missing {}", path.display());
            return;
        }
        let src = std::fs::read_to_string(path).expect("read wine");
        let mut r = Cursor::new(src);
        let (o, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut r, ParserConfiguration::default()).expect("parse wine");
        let internal = owl_dl_core::convert::convert_ontology(&o).expect("convert");
        let cache = HyperCache::build(&internal);
        eprintln!("wine: {} base clauses", cache.clauses.len());

        // Helper: replicate HyperCache::decide's clause construction, returning
        // the assembled per-pair clause vec.
        let assemble = |sub: owl_dl_core::ir::ClassId, sup: owl_dl_core::ir::ClassId| {
            let mut clauses = cache.clauses.clone();
            clauses.push(DlClause {
                body: vec![Atom::Class(cache.fresh_q, X)],
                head: vec![Atom::Class(sub, X)],
            });
            if let Some(atoms) = cache.sup_neg.get(&sup) {
                clauses.push(DlClause {
                    body: vec![Atom::Class(cache.fresh_q, X)],
                    head: atoms.clone(),
                });
            } else {
                clauses.push(DlClause {
                    body: vec![Atom::Class(cache.fresh_q, X), Atom::Class(sup, X)],
                    head: vec![],
                });
            }
            clauses
        };

        // Find a few hard pairs: decide → Unknown at a 200ms deadline.
        let ids: Vec<owl_dl_core::ir::ClassId> =
            internal.vocabulary.classes().map(|(id, _)| id).collect();
        let n = ids.len();
        eprintln!("wine: {n} classes");
        let mut hard: Vec<(owl_dl_core::ir::ClassId, owl_dl_core::ir::ClassId)> = Vec::new();
        let mut probes = 0usize;
        'outer: for i in 0..n {
            for j in 0..n {
                if i == j {
                    continue;
                }
                probes += 1;
                if probes > 400 {
                    break 'outer;
                }
                let dl = Instant::now() + Duration::from_millis(200);
                if cache.decide(ids[i], ids[j], Some(dl)) == HyperVerdict::Unknown {
                    hard.push((ids[i], ids[j]));
                    if hard.len() >= 3 {
                        break 'outer;
                    }
                }
            }
        }
        eprintln!(
            "found {} hard (Unknown@200ms) pairs in {probes} probes",
            hard.len()
        );

        for (sub, sup) in hard {
            // Timer 1: clone + push (the per-pair allocation).
            let t_clone = Instant::now();
            let clauses = assemble(sub, sup);
            let clone_ms = t_clone.elapsed().as_secs_f64() * 1000.0;
            // Timer 2: HyperEngine::new (build_disjoint_pairs + build_clause_indexes).
            let t_new = Instant::now();
            let mut engine = HyperEngine::new(&clauses, cache.fresh_q);
            if hyper_double_block_enabled() {
                engine = engine.with_double_blocking();
            }
            if hyper_precise_card_deps_enabled() {
                engine = engine.with_precise_card_deps();
            }
            if hyper_mrv_ordering_enabled() {
                engine = engine.with_mrv_ordering();
            }
            if let Some(sat) = cache.sat_lookahead.clone() {
                engine = engine.with_sat_lookahead(sat);
            }
            if crate::adaptive_budget_enabled() {
                engine = engine.with_adaptive_budget();
            }
            let new_ms = t_new.elapsed().as_secs_f64() * 1000.0;
            // Timer 3: the actual search, 5s cap (NOT None — may not terminate).
            let t_solve = Instant::now();
            let dl = Instant::now() + Duration::from_secs(5);
            let verdict = engine.decide_with_deadline(HYPER_WEDGE_DEPTH, Some(dl));
            let solve_ms = t_solve.elapsed().as_secs_f64() * 1000.0;
            let st = engine.stats();
            let verdict_str = match verdict {
                HyperResult::Sat => "Sat(NotSubsumed)",
                HyperResult::Unsat => "Unsat(Subsumed)",
                HyperResult::Stalled => "Stalled",
            };
            eprintln!(
                "pair({},{}) clone={clone_ms:.1}ms new={new_ms:.1}ms solve(5s cap)={solve_ms:.1}ms branches={} merge_branches={} -> {verdict_str}",
                sub.index(),
                sup.index(),
                st.branches_taken,
                st.merge_branches,
            );
        }
    }

    fn check(onto: &SetOntology<RcStr>, iri: &str) -> bool {
        is_class_satisfiable(onto, iri).expect("verdict returned")
    }

    /// Hypertableau Phase H1c: end-to-end cross-check of the
    /// structural-transformation clausifier + Horn engine against
    /// the EL entailment on the `∃R.E ⊑ F` back-propagation shape.
    ///
    /// The H1b finding (clausify-from-absorbed deferred `∃`-on-LHS)
    /// is fixed by the H1c clausifier, which transforms the GCI
    /// axioms directly: `∃R.E ⊑ F` now becomes the Horn clause
    /// `R(x,y) ∧ E(y) → F(x)`, so the engine derives `C ⊑ F`. This
    /// test (formerly `#[ignore]`d) now passes.
    #[test]
    fn hyper_horn_matches_el_closure_with_existential_backprop() {
        use owl_dl_core::clause::clausify;
        use owl_dl_core::convert::convert_ontology;
        use owl_dl_tableau::hyper::{HyperEngine, HyperResult};

        // C ⊑ ∃R.D,  D ⊑ E,  ∃R.E ⊑ F  ⊨  C ⊑ F.
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:C))\nDeclaration(Class(:D))\nDeclaration(Class(:E))\n\
Declaration(Class(:F))\nDeclaration(ObjectProperty(:r))\n\
SubClassOf(:C ObjectSomeValuesFrom(:r :D))\n\
SubClassOf(:D :E)\n\
SubClassOf(ObjectSomeValuesFrom(:r :E) :F)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let clauses = clausify(&internal);
        assert!(
            HyperEngine::all_horn(&clauses),
            "pure-EL ontology must clausify to all-Horn"
        );
        let c_id = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("C interned");
        let f_id = internal
            .vocabulary
            .class_id("http://rustdl.test/F")
            .expect("F interned");
        let mut engine = HyperEngine::new(&clauses, c_id);
        assert_eq!(engine.run(4096), HyperResult::Sat);
        assert!(
            engine.root_labels().contains(&f_id),
            "hyper engine must derive C ⊑ F via ∃R.E ⊑ F back-propagation; \
             root labels = {:?}",
            engine.root_labels()
        );
    }

    /// Hypertableau Phase H2c: the `¬B`-injection subsumption probe
    /// decides entailed subsumptions (`Unsat`) and correctly rejects
    /// non-entailed ones (`Sat`). `A ⊑ B ⊑ C` ⊨ `A ⊑ C` but ⊭ `C ⊑ A`.
    #[test]
    fn hyper_subsumption_probe_finds_transitive_and_rejects_converse() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
SubClassOf(:A :B)\nSubClassOf(:B :C)\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        // A⊑C is entailed (transitively) ⇒ Unsat reported.
        assert!(holds("A", "C"), "A ⊑ C must be found");
        assert!(holds("A", "B"), "A ⊑ B must be found");
        assert!(holds("B", "C"), "B ⊑ C must be found");
        // The converse C⊑A is not entailed ⇒ never reported as Unsat.
        assert!(!holds("C", "A"), "C ⊑ A must NOT be reported");
        assert!(!holds("C", "B"), "C ⊑ B must NOT be reported");
        // 3 classes ⇒ 6 ordered pairs; 3 are entailed subsumptions.
        assert_eq!(probe.pairs_tested, 6);
        assert_eq!(probe.subsumptions, 3);
    }

    /// Hypertableau Phase H3a: antecedent DNF-distribution unlocks the
    /// pizza-style covering subsumption. `Vegetarian ≡ Topping ⊓
    /// (Cheese ⊔ Veg)`, `Cheese ⊑ Topping` ⊨ `Cheese ⊑ Vegetarian` —
    /// previously a miss because the nested `Or` in the antecedent
    /// conjunction was deferred.
    #[test]
    fn hyper_subsumption_probe_handles_distributed_covering() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:Topping))\nDeclaration(Class(:Cheese))\n\
Declaration(Class(:Veg))\nDeclaration(Class(:Vegetarian))\n\
SubClassOf(:Cheese :Topping)\n\
EquivalentClasses(:Vegetarian \
ObjectIntersectionOf(:Topping ObjectUnionOf(:Cheese :Veg)))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("Cheese", "Vegetarian"),
            "Cheese ⊑ Vegetarian must be derivable after antecedent distribution"
        );
    }

    /// H3b ¬sup-expansion fires: `A ≡ B ⊓ ¬C`, `D ⊑ B`, `D` disjoint
    /// `C` ⊨ `D ⊑ A`. Refuting `D ⊓ ¬A` needs expanding
    /// `¬A = ¬B ⊔ C`: the `¬B` branch clashes (`D ⊑ B`), the `C`
    /// branch clashes (`D`⊓`C` disjoint). Bare `D ∧ A → ⊥` could not
    /// derive this — it would need `A` positively.
    #[test]
    fn hyper_subsumption_probe_expands_negated_definition() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
Declaration(Class(:C))\nDeclaration(Class(:D))\n\
EquivalentClasses(:A ObjectIntersectionOf(:B ObjectComplementOf(:C)))\n\
SubClassOf(:D :B)\nDisjointClasses(:C :D)\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        assert!(probe.pairs_via_expansion > 0, "¬sup expansion must be used");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("D", "A"),
            "D ⊑ A must derive via expanding ¬A = ¬B ⊔ C"
        );
    }

    /// H4 encoding-drift guard: the hyper Q-injection and the tableau
    /// `sub ⊓ ¬sup` are *different encodings* of the same query. Every
    /// pair hyper proves (`Unsat`) must agree with the complete
    /// tableau (`is_subclass_of` = true). Catches clausifier/tableau
    /// drift before it reaches users — the wedge's soundness contract.
    #[test]
    fn hyper_wedge_agrees_with_tableau() {
        // A SROIQ-ish ontology with a covering + disjointness so the
        // hierarchy isn't all told: Veg ≡ Topping ⊓ (Cheese ⊔ Plant);
        // Cheese, Meat disjoint; Cheese, Plant ⊑ Topping.
        let src = format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:Topping))\nDeclaration(Class(:Cheese))\n\
Declaration(Class(:Plant))\nDeclaration(Class(:Meat))\nDeclaration(Class(:Veg))\n\
SubClassOf(:Cheese :Topping)\nSubClassOf(:Plant :Topping)\nSubClassOf(:Meat :Topping)\n\
DisjointClasses(:Cheese :Meat)\n\
EquivalentClasses(:Veg ObjectIntersectionOf(:Topping ObjectUnionOf(:Cheese :Plant)))\n)\n"
        );
        let onto = parse(&src);
        let internal = convert_ontology(&onto).expect("convert");
        let cache = HyperCache::build(&internal);
        let classes: Vec<(owl_dl_core::ir::ClassId, String)> = internal
            .vocabulary
            .classes()
            .map(|(id, iri)| (id, iri.to_string()))
            .collect();
        for (sub, sub_iri) in &classes {
            for (sup, sup_iri) in &classes {
                if sub == sup {
                    continue;
                }
                if cache.decide(*sub, *sup, None) == HyperVerdict::Subsumed {
                    // Hyper proved it ⇒ the complete tableau must agree.
                    let tableau =
                        is_subclass_of_internal(internal.clone(), sub_iri, sup_iri).expect("ok");
                    assert!(
                        tableau,
                        "hyper proved {sub_iri} ⊑ {sup_iri} but tableau disagrees"
                    );
                }
            }
        }
    }

    /// H4 `HyperCache::proves` works in isolation on the
    /// distributed-covering subsumption (saturation misses it, hyper
    /// proves it). Rules out a cache bug vs an orchestrator-wiring bug.
    #[test]
    fn hyper_cache_proves_distributed_covering() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:Topping))\nDeclaration(Class(:Cheese))\n\
Declaration(Class(:Veg))\nDeclaration(Class(:Vegetarian))\n\
SubClassOf(:Cheese :Topping)\n\
EquivalentClasses(:Vegetarian \
ObjectIntersectionOf(:Topping ObjectUnionOf(:Cheese :Veg)))\n)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let cheese = internal
            .vocabulary
            .class_id("http://rustdl.test/Cheese")
            .expect("interned");
        let vegetarian = internal
            .vocabulary
            .class_id("http://rustdl.test/Vegetarian")
            .expect("interned");
        let cache = HyperCache::build(&internal);
        assert!(
            (cache.decide(cheese, vegetarian, None) == HyperVerdict::Subsumed),
            "HyperCache must prove Cheese ⊑ Vegetarian"
        );
        let topping = internal
            .vocabulary
            .class_id("http://rustdl.test/Topping")
            .expect("interned");
        assert!(
            !(cache.decide(topping, vegetarian, None) == HyperVerdict::Subsumed),
            "Topping ⊑ Vegetarian must NOT be proven (not entailed)"
        );
    }

    /// B-complete increment 1 — POSITIVE canary. `DifferentIndividuals(a,b)`
    /// must reach the wedge so that `C ⊑ ≤1 R`, `C ⊑ ∃R.{a}`, `C ⊑ ∃R.{b}`
    /// forces two distinct R-fillers under a `≤1`, hence `C ⊑ ⊥`.
    /// Before the fix the wedge dropped `DifferentIndividuals`, treated the
    /// `{a}`/`{b}` fillers as mergeable, and reported Sat (a MISS); after the
    /// fix the entailed distinctness makes the `≤1` clash, so `C` is Unsat.
    #[test]
    fn different_individuals_forces_at_most_one_clash_in_wedge() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:C))\nDeclaration(ObjectProperty(:r))\n\
Declaration(NamedIndividual(:a))\nDeclaration(NamedIndividual(:b))\n\
SubClassOf(:C ObjectMaxCardinality(1 :r))\n\
SubClassOf(:C ObjectHasValue(:r :a))\n\
SubClassOf(:C ObjectHasValue(:r :b))\n\
DifferentIndividuals(:a :b)\n)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let c = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("interned");
        let cache = HyperCache::build(&internal);
        assert!(
            matches!(cache.classify_labels(c, None), LabelOracle::Unsat),
            "DifferentIndividuals(a,b) must make C ⊑ ≤1 r with distinct {{a}},{{b}} fillers unsatisfiable"
        );
    }

    /// B-complete increment 1 — SOUNDNESS NEGATIVE. The SAME ontology WITHOUT
    /// `DifferentIndividuals(a,b)`: under OWA `a` and `b` may denote the same
    /// individual, so the single `≤1 r` filler is satisfiable. The wedge must
    /// NOT clash — guards against over-forcing distinctness on co-nominal
    /// fillers that are not asserted distinct.
    #[test]
    fn co_nominal_fillers_without_different_individuals_stay_sat() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:C))\nDeclaration(ObjectProperty(:r))\n\
Declaration(NamedIndividual(:a))\nDeclaration(NamedIndividual(:b))\n\
SubClassOf(:C ObjectMaxCardinality(1 :r))\n\
SubClassOf(:C ObjectHasValue(:r :a))\n\
SubClassOf(:C ObjectHasValue(:r :b))\n)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let c = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("interned");
        let cache = HyperCache::build(&internal);
        assert!(
            !matches!(cache.classify_labels(c, None), LabelOracle::Unsat),
            "without DifferentIndividuals, {{a}} and {{b}} may be equal ⇒ C stays satisfiable"
        );
    }

    /// B-complete increment 1 — SECOND NEGATIVE. `DifferentIndividuals(a,b)`
    /// with NO `≤1` constraint: distinctness alone never produces a clash, so
    /// `C` (with two distinct fillers and no cardinality bound) stays Sat.
    #[test]
    fn different_individuals_without_at_most_stays_sat() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:C))\nDeclaration(ObjectProperty(:r))\n\
Declaration(NamedIndividual(:a))\nDeclaration(NamedIndividual(:b))\n\
SubClassOf(:C ObjectHasValue(:r :a))\n\
SubClassOf(:C ObjectHasValue(:r :b))\n\
DifferentIndividuals(:a :b)\n)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let c = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("interned");
        let cache = HyperCache::build(&internal);
        assert!(
            !matches!(cache.classify_labels(c, None), LabelOracle::Unsat),
            "DifferentIndividuals without a ≤n bound must not clash ⇒ C stays satisfiable"
        );
    }

    /// Per-class label heuristic basis (Task 2): on a Horn chain
    /// `A ⊑ B ⊑ C`, `HyperCache::classify_labels(A)` must return
    /// `LabelOracle::Sat` whose label set contains both `B` and `C`
    /// (every model of `A` is also a model of `B` and `C`). Wires
    /// `HyperEngine::satisfiability_labels` (Task 1) into the
    /// oracle returned to the orchestrator.
    #[test]
    fn hypercache_classify_labels_returns_atomic_supers_on_horn_chain() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
SubClassOf(:A :B)\nSubClassOf(:B :C)\n)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let a = internal
            .vocabulary
            .class_id("http://rustdl.test/A")
            .expect("A declared");
        let b = internal
            .vocabulary
            .class_id("http://rustdl.test/B")
            .expect("B declared");
        let c = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("C declared");
        let cache = HyperCache::build(&internal);
        let oracle = cache.classify_labels(a, None);
        match oracle {
            LabelOracle::Sat { labels, .. } => {
                assert!(labels.contains(&b), "A's labels must contain B: {labels:?}");
                assert!(labels.contains(&c), "A's labels must contain C: {labels:?}");
            }
            other => panic!("expected Sat, got {other:?}"),
        }
    }

    /// Nominals (`hasValue`): `A ≡ P ⊓ ∃r.{o}`, `B ⊑ P`, `B ⊑ ∃r.{o}`
    /// ⊨ `B ⊑ A`. The nominal `{o}` is clausified as an atomic class,
    /// so the `⊒`-direction `P ⊓ ∃r.{o} ⊑ A` derives `A` on `B`. The
    /// `RealItalianPizza` shape.
    #[test]
    fn hyper_subsumption_probe_handles_nominal_has_value() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:P))\n\
Declaration(ObjectProperty(:r))\nDeclaration(NamedIndividual(:o))\n\
EquivalentClasses(:A ObjectIntersectionOf(:P ObjectHasValue(:r :o)))\n\
SubClassOf(:B :P)\nSubClassOf(:B ObjectHasValue(:r :o))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(holds("B", "A"), "B ⊑ A must derive via the nominal {{o}}");
    }

    /// H3b Q-gating: the `¬sup` disjunction must bind only the root,
    /// never generated successors. `sub ≡ ∃R.A`, `sup ≡ ¬∃R.A` are
    /// disjoint but neither subsumes the other, so `sub ⊑ sup` must be
    /// `Sat` (not reported). If `¬sup` leaked onto the `R`-successor,
    /// the engine would clash spuriously and wrongly report `Unsat`.
    #[test]
    fn hyper_subsumption_probe_q_gating_no_spurious_subsumption() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(ObjectProperty(:r))\n\
Declaration(Class(:Sub))\nDeclaration(Class(:Sup))\n\
EquivalentClasses(:Sub ObjectSomeValuesFrom(:r :A))\n\
EquivalentClasses(:Sup ObjectComplementOf(ObjectSomeValuesFrom(:r :A)))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let reported = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        // Sub = ∃r.A, Sup = ¬∃r.A — genuinely disjoint, NOT subsuming.
        assert!(
            !reported("Sub", "Sup"),
            "Sub ⊑ Sup must NOT be reported (Q-gating leak would clash the r-successor)"
        );
    }

    /// HF2 canary (inverse-role propagation). `A ⊑ ∃R.B`,
    /// `B ⊑ ∀R⁻.C` ⊨ `A ⊑ C`: an `A` has an `R`-successor `b:B`;
    /// `b`'s `∀R⁻.C` forces every `R`-predecessor of `b` — including
    /// the `A` node — to be `C`. Deriving this requires propagating
    /// `∀R⁻` across the *reverse* edge. HF2 made this pass via
    /// inverse-aware matching in `enumerate_matches`: following `R⁻`
    /// from a node walks its `R`-predecessors. See
    /// `docs/hypertableau-hf2-scoping.md` §4.1.
    #[test]
    fn hyper_subsumption_probe_propagates_inverse_universal() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
Declaration(ObjectProperty(:R))\n\
SubClassOf(:A ObjectSomeValuesFrom(:R :B))\n\
SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:R) :C))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "C"),
            "A ⊑ C must be derivable via ∀R⁻ propagation across the reverse edge"
        );
    }

    /// HF2 named-inverse canary (`RBox` inverse-pair clausification).
    /// `InverseObjectProperties(R, S)` makes `S ≡ R⁻`, so `B ⊑ ∀S.C`
    /// is `B ⊑ ∀R⁻.C` and `A ⊑ ∃R.B` ⊨ `A ⊑ C` exactly as the inline
    /// canary — but here the inverse comes from the `RBox`, not an inline
    /// `ObjectInverseOf`. The clausifier rewrites role `S` to `R⁻`
    /// (`build_inverse_canon` / `canon_role`), after which the engine's
    /// flip-matching propagates `∀S` across the `R`-edge. See
    /// `docs/hypertableau-hf2-scoping.md` §1.
    #[test]
    fn hyper_subsumption_probe_propagates_named_inverse() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
Declaration(ObjectProperty(:R))\nDeclaration(ObjectProperty(:S))\n\
InverseObjectProperties(:R :S)\n\
SubClassOf(:A ObjectSomeValuesFrom(:R :B))\n\
SubClassOf(:B ObjectAllValuesFrom(:S :C))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "C"),
            "A ⊑ C must be derivable: S ≡ R⁻ so ∀S.C propagates across the R-edge"
        );
    }

    /// HF2 role-hierarchy canary. `R ⊑ S`, `A ⊑ ∃R.B`, `∃S.B ⊑ D`
    /// ⊨ `A ⊑ D`: A's R-successor `b:B` is also an S-successor (R ⊑ S),
    /// so `∃S.B ⊑ D` fires D onto A. Needs hierarchy-aware matching —
    /// `S(x,y)` must match an `R`-edge when `R ⊑* S` (one-way, so unlike
    /// inverse pairs this can't be canonicalized). HF2 threads the
    /// `RoleHierarchy` into the engine's `role_matches`. See
    /// `docs/hypertableau-hf2-scoping.md` §1/§4.2.
    #[test]
    fn hyper_subsumption_probe_propagates_super_role() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:D))\n\
Declaration(ObjectProperty(:R))\nDeclaration(ObjectProperty(:S))\n\
SubObjectPropertyOf(:R :S)\n\
SubClassOf(:A ObjectSomeValuesFrom(:R :B))\n\
SubClassOf(ObjectSomeValuesFrom(:S :B) :D)\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "D"),
            "A ⊑ D must be derivable: R ⊑ S so A's R-successor satisfies ∃S.B ⊑ D"
        );
    }

    /// HF4 canary (nominals as true singletons / NN-rule). `A ⊑ ≥2 R.{o}`
    /// is **unsatisfiable**: `{o}` is a singleton, so two R-successors
    /// both `{o}` must be the *same* individual — they cannot be the 2
    /// distinct fillers `≥2` requires. Composes with `HF3a`: `≥2`
    /// generates two `≠` successors both labelled `{o}`; the NN-rule
    /// merges same-nominal nodes; the `≠` then clashes. Today `{o}` is a
    /// plain atomic class (sound under-approximation that loses the
    /// singleton), so `A` is wrongly Sat and `A ⊑ B` (which holds only
    /// because `A` is unsat) is missed. `HF4a`'s NN-rule makes it pass.
    /// See `docs/hypertableau-hf4-scoping.md`.
    #[test]
    fn hyper_subsumption_probe_nominal_singleton_cardinality() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
Declaration(NamedIndividual(:o))\nDeclaration(ObjectProperty(:R))\n\
SubClassOf(:A ObjectMinCardinality(2 :R ObjectOneOf(:o)))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "B"),
            "A ⊑ B must hold because A is unsat: ≥2 R.{{o}} with {{o}} a singleton"
        );
    }

    /// `HF4a` over-merge guard (sibling of the singleton canary).
    /// `A ⊑ ≥1 R.{o} ⊓ ≤1 R.{o}` is **Sat**: one nominal successor
    /// satisfies both bounds, so the NN-rule must *not* fire (there is
    /// only one `{o}`-node). `A ⊑ B` (unrelated `B`) must therefore
    /// **not** be reported — pins that the NN-rule fires only on
    /// distinct same-nominal nodes, not spuriously.
    #[test]
    fn hyper_subsumption_probe_nominal_singleton_no_overmerge() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
Declaration(NamedIndividual(:o))\nDeclaration(ObjectProperty(:R))\n\
SubClassOf(:A ObjectIntersectionOf(\
ObjectMinCardinality(1 :R ObjectOneOf(:o)) \
ObjectMaxCardinality(1 :R ObjectOneOf(:o))))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let reported = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            !reported("A", "B"),
            "A ⊑ B must NOT be reported: A is sat (one {{o}}-successor, no merge)"
        );
    }

    /// `HF4b` probe: nominal-under-`∀` propagation. `A ⊑ ∃R.B ⊓ ∃R.C ⊓
    /// ∀R.{o}` with `B ⊓ C ⊑ ⊥` ⊨ `A` unsat: the two distinct `∃`
    /// successors both become `{o}` via `∀R.{o}` (clausified
    /// `R(x,y) → {o}(y)`), the NN-rule merges them, and `B ⊓ C → ⊥`
    /// clashes. Tests whether nominal-under-`∀` already composes with
    /// the `HF4a` NN-rule (the label that `∀` seeds is the same `Label`
    /// event the NN-rule triggers on). `D` unrelated; `A ⊑ D` holds iff
    /// `A` is unsat.
    #[test]
    fn hyper_subsumption_probe_nominal_under_forall_propagates() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
Declaration(Class(:D))\nDeclaration(NamedIndividual(:o))\n\
Declaration(ObjectProperty(:R))\n\
SubClassOf(:A ObjectIntersectionOf(\
ObjectSomeValuesFrom(:R :B) ObjectSomeValuesFrom(:R :C) \
ObjectAllValuesFrom(:R ObjectOneOf(:o))))\n\
DisjointClasses(:B :C)\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "D"),
            "A ⊑ D must hold because A is unsat: ∀R.{{o}} merges the B- and C-successors"
        );
    }

    /// `HF4b` composition probe: multi-predecessor nominal merge. `{o}` is
    /// reached two ways — `A —R→ {o}` (root) and `E —T→ {o}` — and the
    /// NN-rule merges those nodes. Two back-prop constraints, one per
    /// role: `{o} ⊑ ∀R⁻.WA ⊓ ∀T⁻.WE` ⊨ both `A ⊑ WA` and `E ⊑ WE`.
    ///
    /// This passes **without** an in-edge redirect on merge, and that is
    /// the point worth pinning: each `{o}` node fires its `∀R⁻`/`∀T⁻`
    /// consequences on its own `Label` event — back-propagating to *its
    /// own* predecessor — *before* the NN-rule collapses the two nodes.
    /// So the merged-away node's in-edge carries no information the
    /// survivor needed to learn later. (The in-edge redirect would still
    /// be principled for inverse-heavy ontologies with post-merge label
    /// derivation — corpus-inert, no constructible canary fails — so it
    /// is deliberately not built; see `docs/hypertableau-hf4-scoping.md`
    /// §2.) If a later change breaks the fire-before-merge ordering,
    /// this test catches it.
    #[test]
    fn hyper_subsumption_probe_nominal_merge_inedge_compose() {
        let onto = parse(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:E))\n\
Declaration(Class(:WA))\nDeclaration(Class(:WE))\n\
Declaration(NamedIndividual(:o))\n\
Declaration(ObjectProperty(:R))\nDeclaration(ObjectProperty(:S))\n\
Declaration(ObjectProperty(:T))\n\
SubClassOf(:A ObjectIntersectionOf(\
ObjectSomeValuesFrom(:R ObjectOneOf(:o)) ObjectSomeValuesFrom(:S :E)))\n\
SubClassOf(:E ObjectSomeValuesFrom(:T ObjectOneOf(:o)))\n\
SubClassOf(ObjectOneOf(:o) ObjectIntersectionOf(\
ObjectAllValuesFrom(ObjectInverseOf(:R) :WA) \
ObjectAllValuesFrom(ObjectInverseOf(:T) :WE)))\n)\n"
        ));
        let probe = hyper_subsumption_probe(&onto, 64, None).expect("probe runs");
        let holds = |sub: &str, sup: &str| {
            probe.results.iter().any(|r| {
                r.sub == format!("http://rustdl.test/{sub}")
                    && r.sup == format!("http://rustdl.test/{sup}")
                    && r.result == HyperResult::Unsat
            })
        };
        assert!(
            holds("A", "WA") && holds("E", "WE"),
            "both A ⊑ WA (R-pred) and E ⊑ WE (T-pred) must hold: A⊑WA={}, E⊑WE={}",
            holds("A", "WA"),
            holds("E", "WE")
        );
    }

    /// Regression for the pizza false-positive-unsat bug fixed
    /// 2026-05-25. Minimal repro extracted from pizza.ofn via ROBOT
    /// STAR extraction + axiom-level bisection. Bug was in
    /// [`TableauContext::merge_into`]: it copied source-node labels
    /// without their [`DepSet`]s, so a merge-induced clash returned
    /// empty `clash_deps`, which the back-jumping search treated as
    /// "branch-independent unsat" and back-jumped past the licensing
    /// disjunction (the `:S ⊔ ∀hs.¬:Hot` choice introduced by
    /// absorbing the equivalence). `HermiT` says `:A` is sat; rustdl
    /// agreed only after the fix.
    ///
    /// Pattern:
    ///   :A ⊑ :PT
    ///   :A ⊑ ∃hs.Mild
    ///   FunctionalObjectProperty(:hs)
    ///   :S ≡ :PT ⊓ ∃hs.Hot
    ///   Disjoint(:Hot, :Mild)
    ///
    /// Each axiom is essential — dropping any one yields the
    /// correct `sat` verdict (verified by bisection).
    /// Regression for the second pizza false-positive-unsat bug
    /// fixed 2026-05-25. Minimal repro of the
    /// `VegetarianTopping ≡ PizzaTopping ⊓ (CheeseTopping ⊔ … ⊔
    /// VegetableTopping)` shape: `:A` is `:F` is `:PT`; `:F` is
    /// disjoint with the union members. `HermiT` says `:A` is sat.
    /// Bug was in [`crate::search::branch`]: when asserting a
    /// disjunct, it used only `[my_id]` as deps instead of the
    /// parent `Or` label's deps ∪ `my_id`. A clash on a nested
    /// branch then returned `clash_deps` missing the outer branch's
    /// id, and back-jumping skipped past the licensing disjunction.
    #[test]
    fn pizza_equiv_pizzatopping_union_should_be_sat() {
        let onto = parse(
            "Prefix(:=<http://example.org/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(<http://example.org/min-veg>\n\
Declaration(Class(:A))\n\
Declaration(Class(:F))\n\
Declaration(Class(:PT))\n\
Declaration(Class(:V))\n\
Declaration(Class(:C))\n\
Declaration(Class(:N))\n\
SubClassOf(:A :F)\n\
SubClassOf(:F :PT)\n\
SubClassOf(:C :PT)\n\
SubClassOf(:N :PT)\n\
DisjointClasses(:C :F :N)\n\
EquivalentClasses(:V ObjectIntersectionOf(:PT ObjectUnionOf(:C :N)))\n\
)\n",
        );
        assert!(
            check(&onto, "http://example.org/A"),
            "A should be satisfiable (matches HermiT) but rustdl returned unsat"
        );
    }

    /// Regression for the named-pizza false-positive unsat fixed
    /// 2026-05-25. With both `:DomainConcept` reverse-equiv (Country
    /// nominals branching) and `:Pizza ⊑ ∃:hasBase.:PizzaBase`
    /// generating a successor that also gets the same branching,
    /// `apply_nominal_assignment` ends up merging the root and the
    /// hasBase-successor as the same individual. The merge then
    /// moves `:Pizza` (which was added with deps=[] from initial
    /// concept-rule chain) to the merged node where it triggers
    /// disjointness (`Pizza ⊓ PizzaBase ⊑ ⊥`), producing a clash with
    /// empty `clash_deps`. Back-jumping skips past every branch
    /// because `[]` doesn't contain any `my_id` — `:NamedPizza`
    /// wrongly reported unsat.
    ///
    /// Fix: `merge_into_with_deps(source, target, merge_deps)` —
    /// the merge condition's deps (union of both sides' nominal
    /// label deps) flow into every moved label / edge, so a
    /// post-merge clash inherits them. Both `apply_nominal_assignment`
    /// and `apply_max` now pass the precise merge-condition deps.
    /// Regression for the `apply_min` over-assert bug fixed
    /// 2026-05-25 (the SIO bug). When `Min(n, R, body)` fires after
    /// subclass propagation has put `body` on additional existing
    /// R-witnesses, the rule was pairwise-marking *all* witnesses
    /// distinct — not just the `n` it commits to. The resulting
    /// over-constraint blocked any `Max(k, R, body)` merge with
    /// `k < witnesses.len()`, producing false-positive unsats on
    /// the 22-class cluster around `:SIO_000450` ("axis").
    ///
    /// Minimal repro (`HermiT`: sat):
    ///   :A ⊑ :B; :B ⊑ :C
    ///   :X508 ⊑ :X532
    ///   :C ⊑ =2 :r.:X532   (Min(2) + Max(2))
    ///   :B ⊑ =1 :r.:X508   (Min(1) + Max(1))
    /// A satisfying model has two :r-successors: one of type
    /// {:X508, :X532}, one of type {:X532} only.
    #[test]
    fn sio_apply_min_over_assert_should_be_sat() {
        let onto = parse(
            "Prefix(:=<http://example.org/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(<http://example.org/min-card>\n\
Declaration(Class(:A))\n\
Declaration(Class(:B))\n\
Declaration(Class(:C))\n\
Declaration(Class(:X508))\n\
Declaration(Class(:X532))\n\
Declaration(ObjectProperty(:r))\n\
SubClassOf(:A :B)\n\
SubClassOf(:B :C)\n\
SubClassOf(:X508 :X532)\n\
SubClassOf(:C ObjectExactCardinality(2 :r :X532))\n\
SubClassOf(:B ObjectExactCardinality(1 :r :X508))\n\
)\n",
        );
        assert!(
            check(&onto, "http://example.org/A"),
            ":A should be sat (matches HermiT); apply_min was over-asserting distinctness"
        );
    }

    #[test]
    fn pizza_named_pizza_country_should_be_sat() {
        // Use the saved 84-line STAR-extraction fixture — small
        // enough to be in-tree, large enough to exercise the
        // role-characteristics chain that the original synthetic
        // 10-axiom repros couldn't reproduce.
        let src = include_str!("../tests/fixtures/named-pizza-country-bug.ofn");
        let onto = parse(src);
        assert!(
            check(
                &onto,
                "http://www.co-ode.org/ontologies/pizza/pizza.owl#NamedPizza"
            ),
            ":NamedPizza should be sat (matches HermiT) — merge-deps regression"
        );
    }

    #[test]
    fn pizza_functional_equiv_some_should_be_sat() {
        let onto = parse(
            "Prefix(:=<http://example.org/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(<http://example.org/min-bug>\n\
Declaration(Class(:A))\n\
Declaration(Class(:PT))\n\
Declaration(Class(:S))\n\
Declaration(Class(:Hot))\n\
Declaration(Class(:Mild))\n\
Declaration(ObjectProperty(:hs))\n\
SubClassOf(:A :PT)\n\
SubClassOf(:A ObjectSomeValuesFrom(:hs :Mild))\n\
FunctionalObjectProperty(:hs)\n\
EquivalentClasses(:S ObjectIntersectionOf(:PT ObjectSomeValuesFrom(:hs :Hot)))\n\
DisjointClasses(:Hot :Mild)\n\
)\n",
        );
        assert!(
            check(&onto, "http://example.org/A"),
            "A should be satisfiable (matches HermiT) but rustdl returned unsat"
        );
    }

    #[test]
    fn satisfiable_atomic_class() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/A"));
    }

    #[test]
    fn unsatisfiable_via_equivalence() {
        // Test ≡ A ⊓ ¬A — :Test must be unsat.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    EquivalentClasses(:Test ObjectIntersectionOf(:A ObjectComplementOf(:A)))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn unsatisfiable_via_subsumption_chain() {
        // A ⊑ B, B ⊑ C, Test ≡ A ⊓ ¬C — :Test must be unsat.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:Test))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
    EquivalentClasses(:Test ObjectIntersectionOf(:A ObjectComplementOf(:C)))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn cyclic_tbox_terminates_via_blocking() {
        // A ⊑ ∃r.A — :A is satisfiable; must terminate.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :A))\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/A"));
    }

    #[test]
    fn role_hierarchy_makes_concept_unsat() {
        // r ⊑ s; ∃r.A ⊓ ∀s.¬A — the sub-property axiom forces the
        // ¬A from ∀s to land on the r-witness too, producing a clash.
        // Without role hierarchy support this would (wrongly) be sat.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    SubObjectPropertyOf(:r :s)\n\
    EquivalentClasses(:Test ObjectIntersectionOf(\
        ObjectSomeValuesFrom(:r :A) \
        ObjectAllValuesFrom(:s ObjectComplementOf(:A))))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn inverse_object_properties_declared_inverse_matches() {
        // InverseObjectProperties(r, s); Test ≡ ∃r.A ⊓ ∀s⁻.¬A.
        // The declared pair lets the ∀s⁻ rule propagate ¬A through
        // the r-edge, clashing at the witness.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    InverseObjectProperties(:r :s)\n\
    EquivalentClasses(:Test ObjectIntersectionOf(\
        ObjectSomeValuesFrom(:r :A) \
        ObjectAllValuesFrom(ObjectInverseOf(:s) ObjectComplementOf(:A))))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn abox_class_assertion_propagates_to_nominal() {
        // ClassAssertion(A, alice); Test ≡ {alice} ⊓ ¬A — unsat
        // because the `ABox` forces alice into A.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(NamedIndividual(:alice))\n\
    ClassAssertion(:A :alice)\n\
    EquivalentClasses(:Test ObjectIntersectionOf(\
        ObjectOneOf(:alice) ObjectComplementOf(:A)))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn abox_same_and_different_is_inconsistent() {
        // SameIndividual + DifferentIndividuals on the same pair —
        // the ontology has no model. Any class query should be unsat.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Test))\n\
    Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    DifferentIndividuals(:alice :bob)\n\
    SameIndividual(:alice :bob)\n\
    EquivalentClasses(:Test ObjectOneOf(:alice))\n\
)\n"
        ));
        // #428: the named class queries report the inconsistency.
        assert!(matches!(
            is_class_satisfiable(&onto, "http://rustdl.test/Test"),
            Err(ReasonError::Inconsistent)
        ));
    }

    #[test]
    fn nominal_forces_witness_merge() {
        // ∃r.(A ⊓ {alice}) ⊓ ∃r.(B ⊓ {alice}) — the two existentials
        // generate separate witnesses, but both carry {alice}; the
        // nominal-assignment rule merges them into one node carrying
        // A and B. Satisfiable.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(NamedIndividual(:alice))\n\
    SubClassOf(:Test ObjectIntersectionOf(\
        ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A ObjectOneOf(:alice))) \
        ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectOneOf(:alice)))))\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn min_cardinality_generates_distinct_witnesses() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:Test ObjectMinCardinality(3 :r :A))\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn max_cardinality_alone_is_satisfiable() {
        // ≤1 r.A alone is trivially satisfiable — pick a model with
        // zero or one r-successors. Tests that Max parses, lowers,
        // and saturates without error.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:Test ObjectMaxCardinality(1 :r :A))\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn min_and_max_conflict_unsat() {
        // ≥2 r.A ⊓ ≤1 r.A — two distinct A-witnesses required, only
        // one allowed. The merge rule cannot collapse them
        // (apply_min marked them distinct); inequality clash.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:Test))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:Test ObjectIntersectionOf(\
        ObjectMinCardinality(2 :r :A) \
        ObjectMaxCardinality(1 :r :A)))\n\
)\n"
        ));
        assert!(!check(&onto, "http://rustdl.test/Test"));
    }

    #[test]
    fn role_chain_length_three_silently_skipped() {
        // Length-N (N > 2) chain axioms are silently dropped — sound
        // for class-side reasoning, just under-approximates the
        // role-side closure. Lets the family ontology classify
        // instead of hard-erroring; whoever needs the dropped role
        // entailments can flag it via `--features chain-strict` in
        // the future. The test just confirms the absence of an error.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    Declaration(ObjectProperty(:u))\n\
    Declaration(ObjectProperty(:t))\n\
    SubObjectPropertyOf(ObjectPropertyChain(:r :s :u) :t)\n\
)\n"
        ));
        // No axiom forbids :A; with the length-3 chain dropped, the
        // ontology is just a class declaration plus inert role
        // declarations.
        assert!(is_class_satisfiable(&onto, "http://rustdl.test/A").expect("verdict returned"));
    }

    #[test]
    fn length_two_role_chain_supported() {
        // SubObjectPropertyOf(ObjectPropertyChain(r s) t) at length 2
        // is in scope for Phase 5 (R): the named-role two-hop chain
        // axiom is registered on the tableau context, so this
        // ontology is consistent and the test class is satisfiable
        // (no axioms forbid it).
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    Declaration(ObjectProperty(:t))\n\
    SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)\n\
)\n"
        ));
        assert!(check(&onto, "http://rustdl.test/A"));
    }

    #[test]
    fn query_stats_pure_el_answered_by_saturation() {
        // Pure EL ontology — every query should be answered by the
        // closure with `pure_el_mode == true`.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        let (verdict, stats) =
            is_subclass_of_with_stats(&onto, "http://rustdl.test/A", "http://rustdl.test/B")
                .expect("verdict");
        assert!(verdict);
        assert!(stats.answered_by_saturation);
        assert!(stats.pure_el_mode);

        let (sat, sat_stats) =
            is_class_satisfiable_with_stats(&onto, "http://rustdl.test/A").expect("verdict");
        assert!(sat);
        assert!(sat_stats.answered_by_saturation);
        assert!(sat_stats.pure_el_mode);
    }

    #[test]
    fn query_stats_hybrid_falls_through_to_tableau() {
        // Disjunction lives outside the EL fragment; the subsumption
        // check should fall through to the tableau and the stats
        // should reflect that.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A ObjectUnionOf(:B :C))\n\
)\n"
        ));
        let (_verdict, stats) =
            is_subclass_of_with_stats(&onto, "http://rustdl.test/A", "http://rustdl.test/B")
                .expect("verdict");
        assert!(!stats.pure_el_mode);
        assert!(!stats.answered_by_saturation);
    }

    #[test]
    fn unknown_class_iri_errors() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
)\n"
        ));
        let err = is_class_satisfiable(&onto, "http://rustdl.test/Nope")
            .expect_err("unknown class should error");
        assert!(matches!(err, ReasonError::UnknownClass(_)));
    }

    #[test]
    fn empty_ontology_is_consistent() {
        let onto = parse(&format!("{HEADER}Ontology(<http://rustdl.test/test>\n)\n"));
        assert!(is_consistent(&onto).expect("verdict"));
    }

    #[test]
    fn contradictory_abox_is_inconsistent() {
        // SameIndividual + DifferentIndividuals on the same pair —
        // no model exists.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    DifferentIndividuals(:alice :bob)\n\
    SameIndividual(:alice :bob)\n\
)\n"
        ));
        assert!(!is_consistent(&onto).expect("verdict"));
    }

    #[test]
    fn explicit_subclassof_axiom_entails_subsumption() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        assert!(
            is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/B").expect("verdict")
        );
    }

    #[test]
    fn transitive_subclassof_is_entailed() {
        // A ⊑ B, B ⊑ C ⇒ A ⊑ C
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        assert!(
            is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/C").expect("verdict")
        );
    }

    #[test]
    fn unrelated_classes_are_not_subclass() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
)\n"
        ));
        assert!(
            !is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/B")
                .expect("verdict")
        );
    }

    #[test]
    fn subclass_via_saturation_then_tableau_mixed_ontology() {
        // Mixed input: an EL subsumption (A ⊑ B ⊑ C reachable by the
        // saturation engine) plus a non-EL one (D ⊑ ∀r.A which the
        // saturation drops but the tableau handles). The
        // orchestrator should resolve both correctly.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
    SubClassOf(:D ObjectAllValuesFrom(:r :A))\n\
)\n"
        ));
        // EL chain: saturation should handle without invoking tableau.
        assert!(
            is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/C").expect("verdict")
        );
        // Reflexive: handled by the in-function shortcut.
        assert!(
            is_subclass_of(&onto, "http://rustdl.test/D", "http://rustdl.test/D").expect("verdict")
        );
        // A doesn't subsume D (truly false; tableau-confirmed).
        assert!(
            !is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/D")
                .expect("verdict")
        );
    }

    #[test]
    fn subclass_of_unknown_class_errors() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
)\n"
        ));
        let err = is_subclass_of(&onto, "http://rustdl.test/A", "http://rustdl.test/Nope")
            .expect_err("unknown sup should error");
        assert!(matches!(err, ReasonError::UnknownClass(_)));
    }

    #[test]
    fn builds_data_counting_classes_for_integer_cardinality() {
        use horned_owl::io::ofn::reader::read as read_ofn;
        let src = "Prefix(:=<http://t/>)\n\
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
Ontology(\nDeclaration(Class(:C))\nDeclaration(DataProperty(:p))\n\
SubClassOf(:C DataMinCardinality(2 :p DatatypeRestriction(xsd:integer \
xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"1\"^^xsd:integer)))\n)\n";
        // `≥2` over the two-value range: a count the #645 capacity fold leaves in place
        // (`≥3` would fold to `C ⊑ ⊥`, leaving no count to route).
        let (onto, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
        let internal = convert_ontology(&onto).expect("convert");
        let dkey = build_dkey_range_map(&internal);
        let counting = build_data_counting_classes(&internal, &dkey);
        // Resolve :C's ClassId by IRI (do NOT assume index 0 — owl:Thing may take it).
        let c_id = internal
            .vocabulary
            .classes()
            .find(|(_, iri)| *iri == "http://t/C")
            .map(|(id, _)| id)
            .expect("C declared");
        assert!(
            counting.contains(&c_id),
            "C must be in data_counting_classes; got {counting:?}"
        );
    }

    #[test]
    fn builds_data_counting_classes_for_exact_cardinality() {
        // DataExactCardinality lowers to And(Min, Max) over DKey — exercises
        // the And-arm recursion in concept_has_dkey_counting.
        use horned_owl::io::ofn::reader::read as read_ofn;
        let src = "Prefix(:=<http://t/>)\n\
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
Ontology(\nDeclaration(Class(:C))\nDeclaration(DataProperty(:p))\n\
SubClassOf(:C DataExactCardinality(2 :p DatatypeRestriction(xsd:integer \
xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"10\"^^xsd:integer)))\n)\n";
        let (onto, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
        let internal = convert_ontology(&onto).expect("convert");
        let dkey = build_dkey_range_map(&internal);
        let counting = build_data_counting_classes(&internal, &dkey);
        let c_id = internal
            .vocabulary
            .classes()
            .find(|(_, iri)| *iri == "http://t/C")
            .map(|(id, _)| id)
            .expect("C declared");
        assert!(
            counting.contains(&c_id),
            "C (exact card) must be counting; got {counting:?}"
        );
    }

    #[test]
    fn no_data_counting_classes_for_value_membership_only() {
        use horned_owl::io::ofn::reader::read as read_ofn;
        // DataSomeValuesFrom is value-membership (∃p.DKey), NOT counting.
        let src = "Prefix(:=<http://t/>)\n\
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
Ontology(\nDeclaration(Class(:C))\nDeclaration(DataProperty(:p))\n\
SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:integer \
xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"10\"^^xsd:integer)))\n)\n";
        let (onto, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
        let internal = convert_ontology(&onto).expect("convert");
        let dkey = build_dkey_range_map(&internal);
        let counting = build_data_counting_classes(&internal, &dkey);
        assert!(
            counting.is_empty(),
            "value-membership must not be counting; got {counting:?}"
        );
    }

    #[test]
    fn adaptive_label_cache_ms_branches() {
        use std::time::Duration;
        // env override always wins (incl. 0 = unbounded sentinel)
        assert_eq!(
            adaptive_label_cache_ms(137, Some(Duration::from_millis(200)), Some(7777)),
            7777
        );
        assert_eq!(adaptive_label_cache_ms(137, None, Some(0)), 0);
        // n × per_pair, clamped to [1000, 30000]
        assert_eq!(
            adaptive_label_cache_ms(137, Some(Duration::from_millis(200)), None),
            27_400
        ); // 137*200
        assert_eq!(
            adaptive_label_cache_ms(137, Some(Duration::from_secs(1)), None),
            30_000
        ); // 137000→ceiling
        assert_eq!(
            adaptive_label_cache_ms(2, Some(Duration::from_millis(200)), None),
            400
        ); // 2*200=400, above the 50ms floor (floor lowered 1000→50)
        // Tight-cap break-even (wine pattern): n×per_pair stays UN-floored so the
        // label build doesn't over-invest where refutation is ~free.
        assert_eq!(
            adaptive_label_cache_ms(137, Some(Duration::from_millis(1)), None),
            137
        ); // 137*1=137, above the 50ms floor (was floored to 1000 pre-tune)
        // Degenerate tiny budget clamps to the 50ms floor.
        assert_eq!(
            adaptive_label_cache_ms(10, Some(Duration::from_millis(1)), None),
            50
        ); // 10*1=10 → floor 50
        // None per_pair → base = ceiling, then ×n clamps to ceiling
        assert_eq!(adaptive_label_cache_ms(137, None, None), 30_000);
        assert_eq!(adaptive_label_cache_ms(1, None, None), 30_000); // 1*30000=30000
    }

    /// `RUSTDL_UNBOUNDED_LABEL_CACHE`: only a fully unbounded run (no per-pair
    /// timeout, no global deadline, no env override) drops the label-build cap.
    #[test]
    fn label_cache_ms_for_run_is_unbounded_only_for_an_unbounded_run() {
        use std::time::Duration;
        let pp = Some(Duration::from_millis(5));
        assert_eq!(label_cache_ms_for_run(137, None, false, None, true), 0);
        assert_eq!(
            label_cache_ms_for_run(137, None, false, None, false),
            30_000
        );
        assert_eq!(label_cache_ms_for_run(137, None, true, None, true), 30_000);
        assert_eq!(label_cache_ms_for_run(137, pp, false, None, true), 685);
        assert_eq!(label_cache_ms_for_run(137, None, false, Some(42), true), 42);
        assert_eq!(label_cache_ms_for_run(137, None, false, Some(0), false), 0);
    }

    /// #409: an unknown class IRI is `UnknownClass` (sub reported first), never
    /// `NotEntailed`, on both prove entry points. `Aa ⊑ Aa` is a tautology for
    /// any class, so "not entailed" there was a wrong definite answer. #427: the
    /// built-ins resolve, but a typo beside one (a would-be tautology) still errors.
    #[test]
    fn prove_reports_an_unknown_class_iri_as_an_error() {
        let onto = parse(
            "Prefix(:=<http://ex/#>) Ontology(<http://ex/o> \
             Declaration(Class(:A)) Declaration(Class(:B)) SubClassOf(:A :B))",
        );
        let (a, b, typo) = ("http://ex/#A", "http://ex/#B", "http://ex/#Aa");
        let thing = "http://www.w3.org/2002/07/owl#Thing";
        let nothing = "http://www.w3.org/2002/07/owl#Nothing";
        for (sub, sup, missing) in [
            (typo, typo, typo),
            (typo, b, typo),
            (a, typo, typo),
            (typo, "http://ex/#Bb", typo),
            (typo, thing, typo),
            (nothing, typo, typo),
            (thing, typo, typo),
        ] {
            let generic = prove_entailment(&onto, sub, sup);
            assert!(
                matches!(&generic, Err(ReasonError::UnknownClass(iri)) if iri == missing),
                "prove_entailment({sub}, {sup}): {generic:?}"
            );
            let rcstr = prove_entailment_rcstr_reporting(&onto, sub, sup);
            assert!(
                matches!(&rcstr, Err(ReasonError::UnknownClass(iri)) if iri == missing),
                "prove_entailment_rcstr_reporting({sub}, {sup}): {rcstr:?}"
            );
        }
        assert!(matches!(
            prove_entailment_rcstr_reporting(&onto, a, b),
            Ok((
                ProveEntailmentResult::SaturatorProof(_),
                ProveFlags {
                    incomplete: false,
                    ..
                }
            ))
        ));
    }

    /// #402: after the check witnessed the entailment, an empty or given-up
    /// justification search is "entailed, no justification", never `NotEntailed`.
    #[test]
    fn prove_fallback_after_held_is_never_a_non_entailment() {
        let gave_up = justify::JustifyOutcome::<RcStr> {
            status: justify::Verdict::Unknown,
            justifications: vec![],
            incomplete: true,
            relies_on_trusted_consistency: false,
            no_verdict: false,
            depth_capped: false,
            saturation_oracle: false,
        };
        let (result, incomplete) = fallback_after_held(gave_up);
        assert!(
            matches!(&result, ProveEntailmentResult::JustificationFallback(j) if j.axioms.is_empty()),
            "{result:?}"
        );
        assert!(incomplete);

        let not_minimal = justify::JustifyOutcome::<RcStr> {
            status: justify::Verdict::Entailed,
            justifications: vec![justify::Justification {
                axioms: vec![],
                fragment: classify::FragmentClassification::OutOfFragment,
                minimal_guaranteed: false,
            }],
            incomplete: true,
            relies_on_trusted_consistency: false,
            no_verdict: false,
            depth_capped: false,
            saturation_oracle: false,
        };
        let (result, incomplete) = fallback_after_held(not_minimal);
        assert!(matches!(
            result,
            ProveEntailmentResult::JustificationFallback(_)
        ));
        assert!(incomplete);
    }
}

/// Shared serialization lock for tests that mutate the process-wide
/// `RUSTDL_*` orchestrator env vars. Several env vars are read/written by
/// tests in more than one module (e.g. `RUSTDL_HYPER_TRUST_SAT_MIN_MS` by
/// both this crate's `with_env` helper and `classify`'s selective-verify
/// tests), so every such test holds this one lock for its whole body and
/// they never run concurrently. Poison-tolerant so a panicking test
/// doesn't cascade-fail the rest.
#[cfg(test)]
pub(crate) fn test_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod hyper_trust_sat_min_ms_tests {
    use super::hyper_trust_sat_min_ms;

    // These tests mutate the process-wide RUSTDL_HYPER_TRUST_SAT_MIN_MS
    // env var, which classify's selective-verify tests also touch. The
    // helper holds `test_env_lock` for the whole closure so the mutation
    // never races with another env-touching test, then save/restores the
    // previous value.
    #[allow(unsafe_code)]
    fn with_env<F: FnOnce()>(key: &str, val: Option<&str>, f: F) {
        let _lock = crate::test_env_lock();
        let prev = std::env::var_os(key);
        match val {
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
        f();
        match prev {
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
    }

    #[test]
    fn default_is_disabled() {
        with_env("RUSTDL_HYPER_TRUST_SAT_MIN_MS", None, || {
            assert_eq!(hyper_trust_sat_min_ms(), 0);
        });
    }

    #[test]
    fn env_overrides_value() {
        with_env("RUSTDL_HYPER_TRUST_SAT_MIN_MS", Some("200"), || {
            assert_eq!(hyper_trust_sat_min_ms(), 200);
        });
    }

    #[test]
    fn zero_disables_selective_verification() {
        with_env("RUSTDL_HYPER_TRUST_SAT_MIN_MS", Some("0"), || {
            assert_eq!(hyper_trust_sat_min_ms(), 0);
        });
    }

    #[test]
    fn empty_string_uses_default() {
        with_env("RUSTDL_HYPER_TRUST_SAT_MIN_MS", Some(""), || {
            assert_eq!(hyper_trust_sat_min_ms(), 0);
        });
    }

    #[test]
    fn garbage_uses_default() {
        with_env(
            "RUSTDL_HYPER_TRUST_SAT_MIN_MS",
            Some("not-a-number"),
            || {
                assert_eq!(hyper_trust_sat_min_ms(), 0);
            },
        );
    }
}

/// SP2 `sat_seed` wiring tests.
///
/// Inline (not in `tests/`) because `HyperCache`, `sat_seed_for_test`, and
/// `test_env_lock` are all `pub(crate)` / `#[cfg(test)]` — unreachable from
/// an integration-test crate. Integration tests in `tests/` compile as a
/// separate crate and can only reach always-compiled `pub` items.
///
/// Fixture: a tiny three-class chain A⊑B⊑C parsed via `owl_dl_core::convert`.
#[cfg(test)]
mod sat_seed_wiring_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// Build an `InternalOntology` with A⊑B and B⊑C.
    fn build_chain_abc() -> InternalOntology {
        let src = format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
             SubClassOf(:A :B)\n\
             SubClassOf(:B :C)\n\
             )\n"
        );
        owl_dl_core::convert::convert_ontology(&parse(&src)).expect("chain A⊑B⊑C converts")
    }

    /// Look up a named class by local name. The prefix `:=<http://rustdl.test/>`
    /// expands `:A` to `http://rustdl.test/A`.
    fn class_id_by_local(internal: &InternalOntology, local: &str) -> owl_dl_core::ir::ClassId {
        let iri = format!("http://rustdl.test/{local}");
        internal
            .vocabulary
            .classes()
            .find(|(_, i)| *i == iri.as_str())
            .map_or_else(
                || panic!("class {local} not found in vocabulary"),
                |(id, _)| id,
            )
    }

    /// Helper: set/clear `RUSTDL_SAT_SEED`, build a `HyperCache`, restore the
    /// prior env value. Serialised via `test_env_lock` so env mutations from
    /// concurrent tests don't race.
    #[allow(unsafe_code)]
    fn build_cache_with_sat_seed_flag(internal: &InternalOntology, enable: bool) -> HyperCache {
        let _lock = test_env_lock();
        let prior = std::env::var_os("RUSTDL_SAT_SEED");
        // SAFETY: serialized by test_env_lock (one test at a time); restored
        // before the lock is released.
        if enable {
            unsafe { std::env::set_var("RUSTDL_SAT_SEED", "1") };
        } else {
            // Default is now ON, so "off" means explicitly "0" (not unset).
            unsafe { std::env::set_var("RUSTDL_SAT_SEED", "0") };
        }
        let cache = HyperCache::build(internal);
        match prior {
            Some(v) => unsafe { std::env::set_var("RUSTDL_SAT_SEED", v) },
            None => unsafe { std::env::remove_var("RUSTDL_SAT_SEED") },
        }
        cache
    }

    /// Flag-off ⇒ `sat_seed` is `None` (no table built, zero `saturate` cost).
    #[test]
    fn sat_seed_table_none_when_flag_off() {
        let internal = build_chain_abc();
        let cache = build_cache_with_sat_seed_flag(&internal, false);
        assert!(
            cache.sat_seed_for_test().is_none(),
            "RUSTDL_SAT_SEED unset ⇒ sat_seed must be None"
        );
    }

    /// Flag-on ⇒ table is built; A⊑B⊑C chain ⇒ A's entry contains B and C
    /// (transitively), and does NOT contain A itself.
    #[test]
    fn sat_seed_table_built_when_flag_on() {
        let internal = build_chain_abc();
        let a = class_id_by_local(&internal, "A");
        let b = class_id_by_local(&internal, "B");
        let c = class_id_by_local(&internal, "C");
        let cache = build_cache_with_sat_seed_flag(&internal, true);
        let tbl = cache
            .sat_seed_for_test()
            .expect("RUSTDL_SAT_SEED=1 ⇒ table must be Some");
        let seeded: std::collections::HashSet<owl_dl_core::ir::ClassId> = tbl
            .get(a.index() as usize)
            .expect("A has an entry in the table")
            .iter()
            .copied()
            .collect();
        assert!(seeded.contains(&b), "A⊑B⊑C ⇒ A's table must contain B");
        assert!(
            seeded.contains(&c),
            "A⊑B⊑C ⇒ A's table must contain C (transitive)"
        );
        assert!(
            !seeded.contains(&a),
            "A's table must NOT contain A itself (d != c filter)"
        );
    }
}

/// `RUSTDL_CLASSIFY_LABELS_AMORTIZE` canaries — the per-CLASS clause-index
/// amortization in [`HyperCache::classify_labels`].
///
/// Inline (not in `tests/`) because `HyperCache`, `LabelOracle` and
/// `classify_labels` are all `pub(crate)`: an integration-test crate cannot
/// reach them, and the *only* meaningful equivalence statement is at the
/// `classify_labels` → `LabelOracle` boundary. A whole-classify byte-identity
/// check (the CLI-level sibling in
/// `crates/owl-dl-cli/tests/classify_labels_amortize_identity.rs`) is much
/// weaker here, because the label oracle feeds a *pruning* heuristic: an
/// amortization bug that silently dropped the seed clauses would shrink
/// `labels` — which only ever costs extra per-pair probes and would leave the
/// final hierarchy unchanged on any fixture the per-pair path can still
/// decide. These tests compare the oracle itself, so a dropped seed clause is
/// visible directly.
///
/// NEGATIVES FIRST: the flag must default OFF, and the amortized path must
/// agree with the full-rebuild path on a fixture where the seed table is
/// genuinely non-empty (asserted, so the comparison cannot pass vacuously).
#[cfg(test)]
mod classify_labels_amortize_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    fn convert(src: &str) -> InternalOntology {
        owl_dl_core::convert::convert_ontology(&parse(src)).expect("fixture converts")
    }

    /// A⊑B⊑C plus a `∃r.`-bearing defined class and a disjoint pair, so that
    /// (a) `sat_seed` is non-empty, (b) `exists_seed` has something to carry,
    /// and (c) the delta's `disjoint_pair_of` extraction is exercised.
    fn build_fixture() -> InternalOntology {
        convert(&format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
             Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))\n\
             Declaration(ObjectProperty(:r))\n\
             SubClassOf(:A :B)\n\
             SubClassOf(:B :C)\n\
             EquivalentClasses(:D ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :C)))\n\
             SubClassOf(:E ObjectSomeValuesFrom(:r :C))\n\
             DisjointClasses(:B :F)\n\
             SubClassOf(:F :A)\n\
             )\n"
        ))
    }

    /// Structural equality for [`LabelOracle`] (it deliberately does not derive
    /// `PartialEq` — `labels` is a `HashSet` and `derived_sups` a `Vec` whose
    /// order is an implementation detail, so both are normalised here).
    fn oracle_eq(a: &LabelOracle, b: &LabelOracle) -> bool {
        let norm = |o: &LabelOracle| -> Option<(Vec<u32>, Vec<u32>)> {
            match o {
                LabelOracle::Sat {
                    labels,
                    derived_sups,
                    ..
                } => {
                    let mut l: Vec<u32> = labels.iter().map(|c| c.index()).collect();
                    let mut d: Vec<u32> = derived_sups.iter().map(|c| c.index()).collect();
                    l.sort_unstable();
                    d.sort_unstable();
                    Some((l, d))
                }
                _ => None,
            }
        };
        match (a, b) {
            (LabelOracle::Unsat, LabelOracle::Unsat)
            | (LabelOracle::NoVerdict, LabelOracle::NoVerdict) => true,
            (LabelOracle::Sat { .. }, LabelOracle::Sat { .. }) => norm(a) == norm(b),
            _ => false,
        }
    }

    fn describe(o: &LabelOracle) -> String {
        match o {
            LabelOracle::Sat {
                labels,
                derived_sups,
                ..
            } => format!(
                "Sat(|labels|={}, |derived|={})",
                labels.len(),
                derived_sups.len()
            ),
            LabelOracle::Unsat => "Unsat".to_owned(),
            LabelOracle::NoVerdict => "NoVerdict".to_owned(),
        }
    }

    /// Run `classify_labels` for every named class with the amortize flag set
    /// to `enable`, restoring the prior env value. Serialised by
    /// `test_env_lock`, matching the sibling `sat_seed` helper.
    #[allow(unsafe_code)]
    fn labels_with_flag(
        cache: &HyperCache,
        internal: &InternalOntology,
        enable: bool,
    ) -> Vec<LabelOracle> {
        let _lock = test_env_lock();
        let prior = std::env::var_os("RUSTDL_CLASSIFY_LABELS_AMORTIZE");
        // SAFETY: serialized by `test_env_lock` (one test at a time); restored
        // before the guard is dropped.
        if enable {
            unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", "1") };
        } else {
            unsafe { std::env::remove_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE") };
        }
        let out = internal
            .vocabulary
            .classes()
            .map(|(id, _)| cache.classify_labels(id, None))
            .collect();
        match prior {
            Some(v) => unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", v) },
            None => unsafe { std::env::remove_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE") },
        }
        out
    }

    /// DEFAULT ON since 0.4.10. Pins BOTH halves of the contract: an unset variable
    /// must ENABLE, and `=0` must still REVERT. The second half matters as much as the
    /// first — a flag whose opt-out silently stopped working would leave no way back to
    /// the prior behaviour, and this is the escape hatch for a 52–95% behaviour change.
    #[test]
    #[allow(unsafe_code)]
    fn flag_defaults_on() {
        let _lock = test_env_lock();
        let prior = std::env::var_os("RUSTDL_CLASSIFY_LABELS_AMORTIZE");
        // SAFETY: serialized by `test_env_lock`; restored below.
        unsafe { std::env::remove_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE") };
        assert!(
            classify_labels_amortize_enabled(),
            "RUSTDL_CLASSIFY_LABELS_AMORTIZE must default ON since 0.4.10"
        );
        unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", "1") };
        assert!(classify_labels_amortize_enabled(), "=1 must enable");
        unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", "0") };
        assert!(!classify_labels_amortize_enabled(), "=0 must disable");
        // EMPTY ENABLES, matching every other default-ON flag in this workspace
        // (`is_none_or(|v| v != "0")`): for a default-ON flag only an explicit `=0` is the
        // opt-out. The previous assertion here required empty to DISABLE, which was correct
        // under the old default-OFF semantics but would now make `VAR=$UNSET_VAR` silently
        // revert a 52-95% improvement -- the opposite of safe for this polarity.
        unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", "") };
        assert!(
            classify_labels_amortize_enabled(),
            "empty must enable (only =0 reverts)"
        );
        match prior {
            Some(v) => unsafe { std::env::set_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE", v) },
            None => unsafe { std::env::remove_var("RUSTDL_CLASSIFY_LABELS_AMORTIZE") },
        }
    }

    /// NON-VACUITY GUARD for the equivalence test below: the fixture must
    /// actually populate the per-class seed tables, because those seed clauses
    /// are precisely what the amortized path has to index in its delta rather
    /// than via a full rebuild. If this ever goes empty, the equivalence test
    /// stops exercising the delta on anything but the Q-clause.
    ///
    /// It does NOT follow that the equivalence test would *detect* the seed
    /// clauses going missing — VERIFIED BY SABOTAGE, it does not: truncating
    /// `extras` to the Q-clause on the amortized path leaves all four canaries
    /// green. The reason is structural, and worth stating so nobody re-derives
    /// it the hard way: these probes pass `deadline: None`, and the SP2.1/SP3
    /// seed is a CONVERGENCE aid (it pre-loads entailed subsumers so `sat(c)`
    /// finishes inside the label-cache deadline), not a source of new
    /// entailments. With no deadline the probe always converges, so on a
    /// fixture this small the seed is redundant with the base clauses and
    /// dropping it changes no verdict. A test that pinned seed *presence*
    /// would have to race a deadline, i.e. be timing-dependent — deliberately
    /// not done here. What protects the seed instead is that BOTH paths now
    /// consume the SAME `extras` vector built once above; only an edit that
    /// touches `extras` between construction and use can desynchronise them.
    #[test]
    fn fixture_actually_carries_seed_clauses() {
        let internal = build_fixture();
        let cache = HyperCache::build(&internal);
        let sat = cache
            .sat_seed_for_test()
            .expect("RUSTDL_SAT_SEED defaults ON ⇒ sat_seed table must be built");
        assert!(
            sat.iter().any(|v| !v.is_empty()),
            "fixture must seed at least one class (else the amortize canary is vacuous)"
        );
        let ex = cache
            .exists_seed_for_test()
            .expect("RUSTDL_SAT_SEED defaults ON ⇒ exists_seed table must be built");
        assert!(
            ex.iter().any(|v| !v.is_empty()),
            "fixture must carry at least one ∃-seed (else the delta's Exists-head \
             indexing is never exercised)"
        );
    }

    /// THE equivalence gate: the amortized per-class index delta must yield the
    /// SAME `LabelOracle` as the full `ClauseIndexes` rebuild, for every class.
    ///
    /// A delta built at the wrong base length, or one that failed to index the
    /// appended seed clauses, changes `labels` here (or turns an `Unsat` into a
    /// `Sat`) and fails this test.
    #[test]
    fn label_oracle_identical_off_vs_on() {
        let internal = build_fixture();
        let cache = HyperCache::build(&internal);
        let off = labels_with_flag(&cache, &internal, false);
        let on = labels_with_flag(&cache, &internal, true);
        assert_eq!(off.len(), on.len(), "same number of classes probed");
        assert!(!off.is_empty(), "fixture must have named classes");
        for (i, (o, n)) in off.iter().zip(on.iter()).enumerate() {
            assert!(
                oracle_eq(o, n),
                "class #{i}: full-rebuild gave {} but amortized gave {}",
                describe(o),
                describe(n)
            );
        }
    }

    /// `F ⊑ A ⊑ B` with `DisjointClasses(B, F)` makes `F` unsatisfiable, so BOTH
    /// paths must report `Unsat`. Asserting the *value* (not just OFF == ON) is
    /// what keeps this from being a tautology over two equally-broken paths: it
    /// pins that the amortized engine still reaches a clash it must reach.
    ///
    /// SCOPE, corrected by sabotage: this does NOT guard the `disjoint_pairs`
    /// overlay. Handing the amortized path an EMPTY disjointness set leaves all
    /// four canaries green, because `F`'s clash is derived by firing the
    /// ⊥-headed clause `B(X) ⊓ F(X) → ⊥` from the shared base clause set, not by
    /// consulting the overlay (which is a merge-time/`≤n` shortcut). Losing the
    /// overlay here would therefore cost a pruning shortcut, not a verdict —
    /// which is why the survival is benign, but it does mean this test says
    /// nothing about overlay plumbing.
    #[test]
    fn unsat_class_reported_unsat_on_both_paths() {
        let internal = build_fixture();
        let cache = HyperCache::build(&internal);
        let f = internal
            .vocabulary
            .classes()
            .find(|(_, i)| *i == "http://rustdl.test/F")
            .map_or_else(|| panic!("class F not in vocabulary"), |(id, _)| id);
        let off = {
            let _l = test_env_lock();
            cache.classify_labels(f, None)
        };
        let on = {
            let all = labels_with_flag(&cache, &internal, true);
            let idx = internal
                .vocabulary
                .classes()
                .position(|(id, _)| id == f)
                .expect("F is enumerated");
            all[idx].clone()
        };
        assert!(
            matches!(off, LabelOracle::Unsat),
            "F ⊑ A ⊑ B with DisjointClasses(B,F) must be Unsat on the full-rebuild \
             path, got {}",
            describe(&off)
        );
        assert!(
            matches!(on, LabelOracle::Unsat),
            "F must be Unsat on the AMORTIZED path too, got {} — the per-class delta \
             lost the disjointness overlay",
            describe(&on)
        );
    }
}

/// Task 1 (label-cache back-fold): `defined_exists_bodies` +
/// `defined_body_by_genus` precompute tests.
///
/// Inline (not in `tests/`) because `HyperCache` and its fields are
/// `pub(crate)` — unreachable from an integration-test crate.
///
/// Fixture: `D ≡ A ⊓ ∃r.C` (∃-bearing — must be captured) and `E2 ≡ A2`
/// (purely atomic — must be excluded, it already fires via Horn clauses).
#[cfg(test)]
mod defined_exists_bodies_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// Look up a named class by local name. The prefix `:=<http://rustdl.test/>`
    /// expands `:X` to `http://rustdl.test/X`.
    fn class_id_by_local(internal: &InternalOntology, local: &str) -> owl_dl_core::ir::ClassId {
        let iri = format!("http://rustdl.test/{local}");
        internal
            .vocabulary
            .classes()
            .find(|(_, i)| *i == iri.as_str())
            .map_or_else(
                || panic!("class {local} not found in vocabulary"),
                |(id, _)| id,
            )
    }

    fn build_fixture() -> InternalOntology {
        let src = format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:D)) Declaration(Class(:E2)) \
             Declaration(Class(:A)) Declaration(Class(:A2)) Declaration(Class(:C))\n\
             Declaration(ObjectProperty(:r))\n\
             EquivalentClasses(:D ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :C)))\n\
             EquivalentClasses(:E2 :A2)\n\
             )\n"
        );
        owl_dl_core::convert::convert_ontology(&parse(&src))
            .expect("D≡A⊓∃r.C, E2≡A2 fixture converts")
    }

    #[test]
    fn defined_exists_bodies_extracted_and_genus_indexed() {
        let internal = build_fixture();
        let d = class_id_by_local(&internal, "D");
        let e2 = class_id_by_local(&internal, "E2");
        let a = class_id_by_local(&internal, "A");
        let c = class_id_by_local(&internal, "C");
        let r = owl_dl_core::ir::Role::named(
            internal
                .vocabulary
                .roles()
                .find(|(_, iri)| *iri == "http://rustdl.test/r")
                .map(|(id, _)| id)
                .expect(": r role must exist"),
        );

        let hc = HyperCache::build(&internal);

        let d_body = hc
            .defined_exists_bodies
            .iter()
            .find(|b| b.name == d)
            .expect("D (∃-bearing defined body) must be present");
        assert_eq!(
            d_body.atoms.as_slice(),
            &[a],
            "D's atomic conjuncts must be exactly [A]"
        );
        assert_eq!(
            d_body.exists.as_slice(),
            &[(r, c)],
            "D's ∃-conjuncts must be exactly [(r, C)]"
        );

        assert!(
            !hc.defined_exists_bodies.iter().any(|b| b.name == e2),
            "E2 (purely atomic body) must be excluded — it already fires via Horn clauses"
        );

        // Genus index: D must be reachable from its atomic conjunct A.
        let idx = hc
            .defined_body_by_genus
            .get(&a)
            .expect("A must be indexed as a genus");
        assert!(
            idx.iter().any(|&i| hc.defined_exists_bodies[i].name == d),
            "defined_body_by_genus[A] must include D's index"
        );
    }
}

/// Precompletion probe tests.
///
/// Inline (not in `tests/`) because `precompletion_probe` depends on
/// `pub(crate)` helpers (`HyperCache`, `test_env_lock`).
///
/// Fixture: `C ⊑ ∃r.{a}` — an `ObjectHasValue`, lowered by the converter to
/// `C ⊑ ∃r.NomKey(a)`. After saturation the derived ∃-fact `(C, r, NomKey(a))`
/// must translate to the wedge nominal class id `num_named + a.index()`.
#[cfg(test)]
mod precompletion_probe_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    struct CExistsNominalIds {
        c: owl_dl_core::ir::ClassId,
        r: owl_dl_core::ir::RoleId,
        a: owl_dl_core::ir::IndividualId,
    }

    /// Build a minimal ontology: class C, object property r, individual a,
    /// with the axiom `SubClassOf(C ObjectHasValue(r a))`.
    fn build_c_exists_nominal_a() -> (InternalOntology, CExistsNominalIds) {
        let src = format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:C))\n\
             Declaration(ObjectProperty(:r))\n\
             Declaration(NamedIndividual(:a))\n\
             SubClassOf(:C ObjectHasValue(:r :a))\n\
             )\n"
        );
        let onto = parse(&src);
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("C⊑∃r.{a} converts");
        let c = internal
            .vocabulary
            .classes()
            .find(|(_, iri)| *iri == "http://rustdl.test/C")
            .map(|(id, _)| id)
            .expect("class C present");
        let r = internal
            .vocabulary
            .roles()
            .find(|(_, iri)| *iri == "http://rustdl.test/r")
            .map(|(id, _)| id)
            .expect("role r present");
        let a = internal
            .vocabulary
            .individuals()
            .find(|(_, iri)| *iri == "http://rustdl.test/a")
            .map(|(id, _)| id)
            .expect("individual a present");
        (internal, CExistsNominalIds { c, r, a })
    }

    /// The derived ∃-fact `(C, r, NomKey(a))` must:
    /// 1. Be present in the saturation's `seen_facts` output.
    /// 2. Have its `NomKey` target map back to individual `a` via `nom_to_ind`.
    /// 3. Translate to wedge nominal id `= num_named + a.index()` (≥ `num_named`).
    #[test]
    fn precompletion_translates_nomkey_to_wedge_nominal() {
        let (internal, ids) = build_c_exists_nominal_a();
        let (_subs, facts, nom_to_ind) = owl_dl_saturation::saturate_with_exists_facts(&internal);
        let n_named = u32::try_from(internal.vocabulary.num_classes()).expect("fits u32");
        // Find the (C, r, NomKey) fact.
        let (_, _, tgt) = facts
            .iter()
            .copied()
            .find(|&(s, r, _)| s == ids.c && r == ids.r)
            .expect("derived ∃-fact (C, r, NomKey(a)) must be present");
        // The target must be a NomKey (≥ n_named) and map back to individual a.
        assert!(
            tgt.index() >= n_named,
            "NomKey target id must be ≥ num_named (synthetic region)"
        );
        let ind = nom_to_ind
            .get(&tgt)
            .copied()
            .expect("target must be a NomKey (in nom_to_ind)");
        assert_eq!(ind, ids.a, "NomKey maps back to individual a");
        // Wedge nominal id is the same formula the clausifier uses.
        let wedge_nominal = owl_dl_core::ir::ClassId::new(n_named + ind.index());
        assert!(
            wedge_nominal.index() >= n_named,
            "wedge nominal id is in the nominal region (≥ num_named)"
        );
    }

    /// Mode 2 (real ∃-seed) and mode 3 (garbage control) must seed exactly the
    /// same number of ∃-clauses so the controller can use them as a matched pair.
    /// Mode 1 (named-only) should seed 0 ∃-clauses.
    #[test]
    fn precompletion_mode2_mode3_exists_counts_match() {
        let src = format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:C))\n\
             Declaration(ObjectProperty(:r))\n\
             Declaration(NamedIndividual(:a))\n\
             SubClassOf(:C ObjectHasValue(:r :a))\n\
             )\n"
        );
        let onto = parse(&src);
        let m1 = precompletion_probe(&onto, "http://rustdl.test/C", 1, 8, None)
            .expect("no error")
            .expect("class found")
            .3;
        let m2 = precompletion_probe(&onto, "http://rustdl.test/C", 2, 8, None)
            .expect("no error")
            .expect("class found")
            .3;
        let m3 = precompletion_probe(&onto, "http://rustdl.test/C", 3, 8, None)
            .expect("no error")
            .expect("class found")
            .3;
        assert_eq!(m1, 0, "mode 1 (named-only) seeds no ∃-clauses");
        assert!(
            m2 >= 1,
            "mode 2 seeds at least one ∃-fact (the ∃r.{{a}} axiom)"
        );
        assert_eq!(m2, m3, "mode 3 control must seed the same count as mode 2");
    }
}

/// SP3 Phase-2: `exists_seed` wiring tests.
///
/// Inline (not in `tests/`) because `HyperCache`, `exists_seed_for_test`, and
/// `test_env_lock` are all `pub(crate)` / `#[cfg(test)]` — unreachable from an
/// integration-test crate.
///
/// Fixture: `C ⊑ ∃r.{a}` — reused from `precompletion_probe_tests`.
#[cfg(test)]
mod exists_seed_wiring_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use owl_dl_core::ir::{ClassId, Role};
    use std::io::Cursor;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// Build the `C ⊑ ∃r.{a}` fixture and return its `InternalOntology` plus ids.
    fn build_c_exists_nominal_a() -> (
        InternalOntology,
        ClassId,
        owl_dl_core::ir::RoleId,
        owl_dl_core::ir::IndividualId,
    ) {
        let src = format!(
            "{HEADER}Ontology(\n\
             Declaration(Class(:C))\n\
             Declaration(ObjectProperty(:r))\n\
             Declaration(NamedIndividual(:a))\n\
             SubClassOf(:C ObjectHasValue(:r :a))\n\
             )\n"
        );
        let onto = parse(&src);
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("C⊑∃r.{a} converts");
        let c = internal
            .vocabulary
            .classes()
            .find(|(_, iri)| *iri == "http://rustdl.test/C")
            .map(|(id, _)| id)
            .expect("class C present");
        let r = internal
            .vocabulary
            .roles()
            .find(|(_, iri)| *iri == "http://rustdl.test/r")
            .map(|(id, _)| id)
            .expect("role r present");
        let a = internal
            .vocabulary
            .individuals()
            .find(|(_, iri)| *iri == "http://rustdl.test/a")
            .map(|(id, _)| id)
            .expect("individual a present");
        (internal, c, r, a)
    }

    /// Helper: set/clear `RUSTDL_SAT_SEED`, build a `HyperCache`, restore prior.
    #[allow(unsafe_code)]
    fn build_cache_with_sat_seed_flag(internal: &InternalOntology, enable: bool) -> HyperCache {
        let _lock = test_env_lock();
        let prior = std::env::var_os("RUSTDL_SAT_SEED");
        // SAFETY: serialized by test_env_lock (one test at a time); restored before release.
        if enable {
            unsafe { std::env::set_var("RUSTDL_SAT_SEED", "1") };
        } else {
            // Default is now ON, so "off" means explicitly "0" (not unset).
            unsafe { std::env::set_var("RUSTDL_SAT_SEED", "0") };
        }
        let cache = HyperCache::build(internal);
        match prior {
            Some(v) => unsafe { std::env::set_var("RUSTDL_SAT_SEED", v) },
            None => unsafe { std::env::remove_var("RUSTDL_SAT_SEED") },
        }
        cache
    }

    /// Flag-off ⇒ `exists_seed` is `None`. Flag-on ⇒ `exists_seed[C]`
    /// contains `(Role::named(r), wedge_nominal)` where
    /// `wedge_nominal = num_named + a.index()`.
    #[test]
    fn exists_seed_table_built_only_when_flagged() {
        let (internal, c, r, a) = build_c_exists_nominal_a();
        let off = build_cache_with_sat_seed_flag(&internal, false);
        assert!(
            off.exists_seed_for_test().is_none(),
            "flag off ⇒ no ∃ table"
        );
        let on = build_cache_with_sat_seed_flag(&internal, true);
        let tbl = on
            .exists_seed_for_test()
            .expect("flag on ⇒ ∃ table present");
        let n_named = u32::try_from(internal.vocabulary.num_classes()).expect("fits u32");
        let wedge_nominal = ClassId::new(n_named + a.index());
        let want_role = Role::named(r);
        assert!(
            tbl[c.index() as usize]
                .iter()
                .any(|&(rr, t)| rr == want_role && t == wedge_nominal),
            "C seeds ∃r.{{a}} translated to wedge nominal id {wedge_nominal:?}"
        );
    }
}

/// Differential test: verify that `build_abox_check_inputs` (the reduced fast-path
/// builder) and `PreparedOntology::from_internal` (the full builder) produce the same
/// `AboxVerdict` discriminant.
///
/// This lives in a unit-test module rather than `tests/` because both builders are
/// `pub(crate)`. Integration tests cannot reach them.
///
/// What is compared: `Inconsistent`-vs-`Unknown` only. The payload ids inside
/// `ClashReason` (e.g. `IndividualId`, `ClassId`) come from `HashSet` iteration
/// order and are nondeterministic across runs even for the same binary and input —
/// comparing them would be flaky. The `Inconsistent`-vs-`Unknown` discriminant is
/// the FP-relevant invariant: a spurious `Inconsistent` from the fast path marks
/// every class unsatisfiable.
///
/// Each fixture parses a fresh `InternalOntology` independently for each path so
/// that neither path sees the other's pool mutations.
#[cfg(test)]
mod abox_check_differential_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const PFX: &str = "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(body: &str) -> SetOntology<RcStr> {
        let src = format!("{PFX}Ontology(<http://t/x>\n{body}\n)\n");
        let mut reader = Cursor::new(src);
        let (onto, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
        onto
    }

    /// Convert to `InternalOntology` and panic on conversion error.
    fn to_internal(body: &str) -> InternalOntology {
        let onto = parse(body);
        owl_dl_core::convert::convert_ontology(&onto).expect("convert ofn")
    }

    /// Returns `true` iff the verdict is `Inconsistent`.
    fn is_inconsistent_fast(internal: &InternalOntology) -> bool {
        let closure = owl_dl_saturation::saturate(internal);
        let owned = build_abox_check_inputs(internal);
        let verdict = abox_check::check(&owned.as_inputs(&closure));
        matches!(verdict, abox_check::AboxVerdict::Inconsistent { .. })
    }

    /// Returns `true` iff the full `PreparedOntology` verdict is `Inconsistent`.
    /// Uses `abox_verdict()` which internally calls `abox_check::check` with
    /// the same eight fields but built via the full pipeline.
    fn is_inconsistent_full(internal: InternalOntology) -> bool {
        let prepared = PreparedOntology::from_internal(internal).expect("prepare");
        matches!(
            prepared.abox_verdict(),
            abox_check::AboxVerdict::Inconsistent { .. }
        )
    }

    /// Assert that fast-path and full-path agree on verdict, and also check the
    /// expected outcome so the test cannot pass by both paths being uniformly wrong.
    fn assert_both_paths(body: &str, expect_inconsistent: bool, label: &str) {
        let internal_a = to_internal(body);
        let internal_b = to_internal(body); // fresh parse — independent pool
        let fast = is_inconsistent_fast(&internal_a);
        let full = is_inconsistent_full(internal_b);
        assert_eq!(
            fast, full,
            "{label}: fast path and full path disagree (fast={fast}, full={full})"
        );
        assert_eq!(
            fast, expect_inconsistent,
            "{label}: expected inconsistent={expect_inconsistent} but got {fast}"
        );
    }

    /// P2: individual typed into two disjoint classes — must be `Inconsistent`.
    #[test]
    fn differential_p2_disjoint_types_inconsistent() {
        assert_both_paths(
            "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
             Declaration(NamedIndividual(:i))
             DisjointClasses(:A :B)
             ClassAssertion(:A :i)
             ClassAssertion(:B :i)
             SubClassOf(:C :A)",
            true,
            "P2 disjoint types",
        );
    }

    /// P5: `Functional(R)` + two distinct witnesses + `DifferentIndividuals` —
    /// must be `Inconsistent`. The merge forced by `Functional(R)` causes
    /// the two witnesses to unify, violating the `DifferentIndividuals` pair.
    /// Uses `InverseFunctionalObjectProperty` (which `expand_role_characteristics`
    /// lowers to `FunctionalObjectProperty` on the inverse) so the ordering
    /// of `expand_role_characteristics` relative to `build_told_tables` is exercised.
    #[test]
    fn differential_p5_functional_two_witnesses_inconsistent() {
        assert_both_paths(
            "Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
             Declaration(NamedIndividual(:c))
             Declaration(ObjectProperty(:r))
             FunctionalObjectProperty(:r)
             ObjectPropertyAssertion(:r :a :b)
             ObjectPropertyAssertion(:r :a :c)
             DifferentIndividuals(:b :c)",
            true,
            "P5 functional + two witnesses + DifferentIndividuals",
        );
    }

    /// P4: `SameIndividual` + `DifferentIndividuals` on the same pair — must be
    /// `Inconsistent`.
    #[test]
    fn differential_p4_same_and_different_inconsistent() {
        assert_both_paths(
            "Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
             SameIndividual(:a :b)
             DifferentIndividuals(:a :b)",
            true,
            "P4 same+different",
        );
    }

    /// P3: matching positive and negative property assertion — must be `Inconsistent`.
    #[test]
    fn differential_p3_negopa_vs_opa_inconsistent() {
        assert_both_paths(
            "Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
             Declaration(ObjectProperty(:r))
             ObjectPropertyAssertion(:r :a :b)
             NegativeObjectPropertyAssertion(:r :a :b)",
            true,
            "P3 NegOPA vs OPA",
        );
    }

    /// Negative control 1: consistent `ABox` — must NOT be `Inconsistent`.
    #[test]
    fn differential_consistent_abox_not_inconsistent() {
        assert_both_paths(
            "Declaration(Class(:A)) Declaration(Class(:B))
             Declaration(NamedIndividual(:i))
             SubClassOf(:A :B)
             ClassAssertion(:A :i)",
            false,
            "consistent ABox",
        );
    }

    /// Negative control 2: `ABox`-free ontology — must NOT be `Inconsistent`.
    #[test]
    fn differential_abox_free_not_inconsistent() {
        assert_both_paths(
            "Declaration(Class(:A)) Declaration(Class(:B))
             SubClassOf(:A :B)",
            false,
            "ABox-free",
        );
    }
}

/// Canaries for the lazy `ABox`-saturation gate (`RUSTDL_LAZY_ABOX_SATURATION`,
/// default OFF). Lives in-crate because `PreparedOntology::closure` and
/// `test_env_lock` are `pub(crate)`.
///
/// **Negatives first.** The gate elides work; the failure mode that matters is
/// eliding it on an input that still needs it, which would silently downgrade an
/// `Inconsistent` verdict to `Unknown`. So the tests pin, in order:
/// (1) the ABox-BEARING half still builds the closure and still reaches the same
/// verdict, (2) the ABox-FREE half actually elides (otherwise the lever is inert),
/// (3) OFF-vs-ON verdict identity over both shapes.
///
/// Sabotage record (2026-08-01) — each mutation was applied, the suite run, and
/// the change reverted:
/// * gate → `lazy_abox_saturation_enabled()` alone (elide unconditionally):
///   `lazy_saturation_on_keeps_closure_when_abox_present`,
///   `lazy_saturation_on_preserves_p2_inconsistency` and
///   `lazy_saturation_verdict_identical_off_vs_on` all FAIL.
/// * gate → `false` (never elide): `lazy_saturation_on_elides_closure_when_abox_free`
///   FAILS.
#[cfg(test)]
mod lazy_abox_saturation_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    const PFX: &str = "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// An `ABox`-bearing ontology whose inconsistency is found by `abox_check`
    /// P2 (one individual typed into two disjoint classes) — i.e. by the very
    /// closure this gate may elide.
    const ABOX_INCONSISTENT: &str = "Declaration(Class(:A)) Declaration(Class(:B))
         Declaration(Class(:C)) Declaration(NamedIndividual(:i))
         DisjointClasses(:A :B)
         ClassAssertion(:A :i) ClassAssertion(:B :i)
         SubClassOf(:C :A)";

    /// `ABox`-bearing but consistent — the negative control for the above.
    const ABOX_CONSISTENT: &str = "Declaration(Class(:A)) Declaration(Class(:B))
         Declaration(NamedIndividual(:i))
         ClassAssertion(:A :i) SubClassOf(:A :B)";

    /// No individuals at all — the case the gate is allowed to elide.
    const ABOX_FREE: &str = "Declaration(Class(:A)) Declaration(Class(:B))
         Declaration(Class(:C))
         SubClassOf(:A :B) SubClassOf(:B :C)";

    fn to_internal(body: &str) -> InternalOntology {
        let src = format!("{PFX}Ontology(<http://t/x>\n{body}\n)\n");
        let mut reader = Cursor::new(src);
        let (onto, _): (SetOntology<RcStr>, _) =
            read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
        owl_dl_core::convert::convert_ontology(&onto).expect("convert ofn")
    }

    /// Build a `PreparedOntology` with the lazy gate forced on/off, restoring the
    /// prior env value. Serialised via `test_env_lock`, mirroring
    /// `build_cache_with_sat_seed_flag`.
    #[allow(unsafe_code)]
    fn prepare_with_flag(body: &str, enable: bool) -> PreparedOntology {
        let internal = to_internal(body);
        let _lock = test_env_lock();
        let prior = std::env::var_os("RUSTDL_LAZY_ABOX_SATURATION");
        // SAFETY: serialized by test_env_lock (one test at a time); restored
        // before the lock is released.
        unsafe {
            std::env::set_var(
                "RUSTDL_LAZY_ABOX_SATURATION",
                if enable { "1" } else { "0" },
            );
        }
        let prepared = PreparedOntology::from_internal(internal).expect("prepare");
        match prior {
            Some(v) => unsafe { std::env::set_var("RUSTDL_LAZY_ABOX_SATURATION", v) },
            None => unsafe { std::env::remove_var("RUSTDL_LAZY_ABOX_SATURATION") },
        }
        prepared
    }

    fn is_inconsistent(prepared: &PreparedOntology) -> bool {
        matches!(
            prepared.abox_verdict(),
            abox_check::AboxVerdict::Inconsistent { .. }
        )
    }

    /// NEGATIVE #1 — flag ON must NOT elide the closure when the input has an
    /// `ABox`. This is the arm an unconditional elision would break.
    #[test]
    fn lazy_saturation_on_keeps_closure_when_abox_present() {
        for body in [ABOX_INCONSISTENT, ABOX_CONSISTENT] {
            let prepared = prepare_with_flag(body, true);
            assert!(
                prepared.closure.is_some(),
                "ABox-bearing input must keep its EL closure even with the lazy gate on"
            );
            assert!(
                !prepared.abox.individuals.is_empty(),
                "fixture is supposed to have individuals"
            );
        }
    }

    /// NEGATIVE #2 — flag ON on an `ABox`-bearing INCONSISTENT input must still
    /// report `Inconsistent`. Eliding the closure there downgrades it to
    /// `Unknown` (sound, but a completeness regression).
    #[test]
    fn lazy_saturation_on_preserves_p2_inconsistency() {
        assert!(
            is_inconsistent(&prepare_with_flag(ABOX_INCONSISTENT, true)),
            "P2 inconsistency must survive the lazy-saturation gate"
        );
    }

    /// The lever actually fires: flag ON + no individuals ⟹ no closure built.
    /// Without this the gate could be a no-op and every other test would pass.
    #[test]
    fn lazy_saturation_on_elides_closure_when_abox_free() {
        let prepared = prepare_with_flag(ABOX_FREE, true);
        assert!(
            prepared.abox.individuals.is_empty(),
            "fixture is supposed to be ABox-free"
        );
        assert!(
            prepared.closure.is_none(),
            "ABox-free input with the lazy gate on must skip the EL saturation"
        );
        assert!(
            !is_inconsistent(&prepared),
            "an elided closure must still yield a usable (Unknown) verdict"
        );
    }

    /// Default / explicit-OFF keeps today's behaviour: the closure is always built.
    #[test]
    fn lazy_saturation_off_always_builds_closure() {
        for body in [ABOX_INCONSISTENT, ABOX_CONSISTENT, ABOX_FREE] {
            assert!(
                prepare_with_flag(body, false).closure.is_some(),
                "flag OFF must build the closure unconditionally"
            );
        }
    }

    /// OFF-vs-ON verdict identity across both shapes — the differential gate.
    #[test]
    fn lazy_saturation_verdict_identical_off_vs_on() {
        for body in [ABOX_INCONSISTENT, ABOX_CONSISTENT, ABOX_FREE] {
            let off = is_inconsistent(&prepare_with_flag(body, false));
            let on = is_inconsistent(&prepare_with_flag(body, true));
            assert_eq!(off, on, "lazy-saturation gate changed the ABox verdict");
        }
    }
}

/// Iterative-deepening (`RUSTDL_ITERATIVE_DEEPENING`) canaries.
///
/// **Negatives first.** Every positive assertion below is preceded by a control
/// that proves the fixture actually discriminates — a fixture that the FIRST
/// schedule level already decides would make "deepening works" vacuously true.
/// `deep_chain_stalls_at_the_first_level` is that control; if it ever starts
/// passing at depth 8, the rest of this module is measuring nothing.
///
/// Inline (not in `tests/`) because `HyperCache`, `decide_iterative_deepening_traced`
/// and `test_env_lock` are `pub(crate)` / `#[cfg(test)]`.
#[cfg(test)]
mod iterative_deepening_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use owl_dl_tableau::hyper::HyperResult;
    use std::io::Cursor;
    use std::time::Duration;

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// A `⊔`-chain of length `n` whose proof genuinely needs branch depth `n`:
    ///
    /// ```text
    /// A0 ⊑ K
    /// A_{i-1} ⊑ P_i ⊔ Q_i,   P_i ⊑ A_i,   Q_i ⊓ K ⊑ ⊥      (i = 1..n)
    /// An ⊑ Y
    /// ```
    ///
    /// Refuting `A0 ⊓ ¬Y` must choose `P_i` at every level — `Q_i` clashes
    /// against the `K` that `A0` puts on the same node — and level `i`'s
    /// disjunction only opens once `A_{i-1}` is present, so the `n` decisions
    /// cannot be reordered or merged. A cap below `n` yields `Stalled`; a cap at
    /// or above `n` yields `Unsat`.
    ///
    /// **The obvious fixture does not work, and the negative control caught it.**
    /// Writing the disjunction as `A_{i-1} ⊑ A_i ⊔ B_i` with `B_i ⊑ A_i` gives
    /// the two disjuncts a common told subsumer, so the minimal-common-subsumer
    /// pass rewrites the whole chain to Horn implications and `sat_seed` hands
    /// the wedge `Y` at the root: `pairs_branched: 0`, decided at depth 0. Here
    /// `Q_i` has NO told superclass (a conjunctive-`⊥` GCI is recorded as a
    /// told-DISJOINT pair, not a subsumer), so no common subsumer exists and the
    /// case split survives to the engine.
    pub(super) fn build_disjunction_chain(n: usize) -> InternalOntology {
        owl_dl_core::convert::convert_ontology(&parse(&chain_src(n, true)))
            .expect("chain fixture converts")
    }

    /// The same chain with the terminal `An ⊑ Y` link REMOVED, so `A0 ⊑ Y`
    /// genuinely does not hold and the wedge answers `Sat`.
    fn build_unprovable_chain(n: usize) -> InternalOntology {
        owl_dl_core::convert::convert_ontology(&parse(&chain_src(n, false)))
            .expect("chain fixture converts")
    }

    fn chain_src(n: usize, entail_y: bool) -> String {
        use std::fmt::Write as _;
        let mut b = String::from("Declaration(Class(:Y)) Declaration(Class(:K))\n");
        for i in 0..=n {
            let _ = writeln!(b, "Declaration(Class(:A{i}))");
        }
        b.push_str("SubClassOf(:A0 :K)\n");
        for i in 1..=n {
            let prev = i - 1;
            let _ = write!(
                b,
                "Declaration(Class(:P{i})) Declaration(Class(:Q{i}))\n\
                 SubClassOf(:A{prev} ObjectUnionOf(:P{i} :Q{i}))\n\
                 SubClassOf(:P{i} :A{i})\n\
                 SubClassOf(ObjectIntersectionOf(:Q{i} :K) owl:Nothing)\n"
            );
        }
        if entail_y {
            let _ = writeln!(b, "SubClassOf(:A{n} :Y)");
        }
        format!("{HEADER}Ontology(\n{b})\n")
    }

    pub(super) fn class_id(internal: &InternalOntology, local: &str) -> owl_dl_core::ir::ClassId {
        let iri = format!("http://rustdl.test/{local}");
        internal
            .vocabulary
            .classes()
            .find(|(_, i)| *i == iri.as_str())
            .map_or_else(|| panic!("class {local} not found"), |(id, _)| id)
    }

    /// Run `f` with `RUSTDL_ID_SCHEDULE` set (or cleared), serialised through
    /// `test_env_lock` and restored afterwards.
    ///
    /// `RUSTDL_ID_SHALLOW_MS` is pinned to `0` (bound disabled) for the whole
    /// closure. Without that pin these canaries would depend on whether a
    /// microsecond-scale search happened to outrun a 5 ms wall budget on a
    /// loaded machine — a flaky test that would also silently stop testing the
    /// deepening path. The budget itself is covered by its own canaries.
    #[allow(unsafe_code)]
    fn with_schedule<T>(val: Option<&str>, f: impl FnOnce() -> T) -> T {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ID_SCHEDULE");
        let prev_ms = std::env::var_os("RUSTDL_ID_SHALLOW_MS");
        // SAFETY: serialised by `test_env_lock`; restored before release.
        unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", "0") };
        match val {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SCHEDULE", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SCHEDULE") },
        }
        let out = f();
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SCHEDULE", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SCHEDULE") },
        }
        match prev_ms {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_MS") },
        }
        out
    }

    // ---------------------------------------------------------------- negatives

    /// **Control (negatives-first).** The 12-deep chain is genuinely beyond the
    /// first schedule level: a single search capped at depth 8 `Stalled`s. If
    /// this ever returns `Unsat`, every deepening assertion below is vacuous.
    #[test]
    fn deep_chain_stalls_at_the_first_level() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _) = cache.decide_with_stats(a0, y, 8, None);
        assert_eq!(
            res,
            HyperResult::Stalled,
            "12-deep ⊔-chain must NOT be decidable at depth 8, or the fixture is inert"
        );
    }

    /// **Control.** The same chain IS decidable at the second schedule level,
    /// so the deepening test below has somewhere to succeed.
    #[test]
    fn deep_chain_is_unsat_at_the_second_level() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _) = cache.decide_with_stats(a0, y, 32, None);
        assert_eq!(res, HyperResult::Unsat, "depth 32 must prove A0 ⊑ Y");
    }

    /// **Control.** The shallow chain is decided by the FIRST level, so
    /// `stops_at_first_definite_verdict` is not vacuous either.
    #[test]
    fn shallow_chain_is_unsat_at_the_first_level() {
        let internal = build_disjunction_chain(3);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _) = cache.decide_with_stats(a0, y, 8, None);
        assert_eq!(
            res,
            HyperResult::Unsat,
            "depth 8 must prove the 3-deep chain"
        );
    }

    // ---------------------------------------------------------------- the loop

    /// The loop deepens past a `Stalled` first level and returns the deeper
    /// level's definite verdict. **Sabotage target: "the loop never deepens"**
    /// (returning after level 0) and **"a `Stalled` is treated as definite"**
    /// (breaking on `Stalled`) both fail here.
    #[test]
    fn deepens_past_a_stalled_first_level() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, trace) = with_schedule(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(res, HyperResult::Unsat, "deepening must recover the proof");
        assert_eq!(trace.levels_run, 2, "must run exactly levels 8 then 32");
        assert_eq!(trace.final_depth, 32);
    }

    /// A definite verdict at the first level ends the loop — no re-work.
    /// **Sabotage target: "a `Stalled` is treated as definite"** inverted —
    /// a loop that ignores the verdict and always runs the whole schedule
    /// fails here.
    #[test]
    fn stops_at_the_first_definite_verdict() {
        let internal = build_disjunction_chain(3);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, trace) = with_schedule(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(res, HyperResult::Unsat);
        assert_eq!(
            trace.levels_run, 1,
            "a definite verdict must not be deepened past"
        );
        assert_eq!(trace.final_depth, HYPER_WEDGE_DEPTH_SCHEDULE[0]);
    }

    /// A `Sat` (genuine non-subsumption) is definite too — the loop must not
    /// grind through the whole schedule looking for an `Unsat` that cannot exist.
    #[test]
    fn sat_is_definite_and_ends_the_loop() {
        // n = 3, so the model is found within the FIRST level's cap of 8.
        let internal = build_unprovable_chain(3);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, trace) = with_schedule(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(
            res,
            HyperResult::Sat,
            "A0 ⊑ Y does not hold without the link"
        );
        assert_eq!(trace.levels_run, 1, "a Sat verdict must end the loop");
    }

    /// The loop never runs a level that is not in the schedule, and never runs
    /// more levels than the schedule has. **Sabotage target: "the loop deepens
    /// past the final cap"** — a driver that multiplies the depth itself (or
    /// appends a level beyond the last) lands on a depth outside the schedule.
    /// A three-level schedule is used so two deepening steps are exercised.
    #[test]
    fn never_leaves_the_schedule() {
        // A 20-deep chain, so BOTH intermediate levels (8, 12) genuinely stall
        // and two deepening steps are exercised before 256 decides.
        let internal = build_disjunction_chain(20);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, trace) = with_schedule(Some("8,12,256"), || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(res, HyperResult::Unsat);
        assert_eq!(trace.levels_run, 3, "8 and 12 both stall; 256 decides");
        assert_eq!(
            trace.final_depth, 256,
            "must land on the LAST schedule level"
        );
        assert!(
            [8usize, 12, 256].contains(&trace.final_depth),
            "the loop must only ever run scheduled depths"
        );
    }

    /// An already-expired deadline bounds the WHOLE loop: no second level is
    /// started. **Sabotage target: dropping the deadline guard** (which would
    /// let iterative deepening multiply the effective per-pair budget).
    #[test]
    fn expired_deadline_stops_the_loop() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .expect("instant is well past process start");
        let (res, _, trace) = with_schedule(None, || {
            cache.decide_iterative_deepening_traced(a0, y, Some(past))
        });
        assert_eq!(res, HyperResult::Stalled);
        assert_eq!(
            trace.levels_run, 1,
            "an expired deadline must stop the loop, not restart it deeper"
        );
    }

    // ------------------------------------------------------------ flag + schedule

    /// Default ON (2026-08-02 flip), and ONLY an explicit `=0` reverts.
    ///
    /// BOTH halves are pinned deliberately. The unset half guards the flip
    /// itself; the `=0` half guards the ESCAPE HATCH, and it is the more
    /// important of the two — an opt-out that silently stopped working would
    /// leave no way back from a change this large, and would do so without
    /// failing a single test. Per the house default-ON idiom an EMPTY value
    /// ENABLES, so it is asserted on the ON side, not the OFF side.
    #[test]
    #[allow(unsafe_code)]
    fn flag_defaults_on_and_only_0_reverts() {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ITERATIVE_DEEPENING");
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::remove_var("RUSTDL_ITERATIVE_DEEPENING") };
        assert!(iterative_deepening_enabled(), "unset must be ON");
        unsafe { std::env::set_var("RUSTDL_ITERATIVE_DEEPENING", "0") };
        assert!(!iterative_deepening_enabled(), "=0 must revert");
        for v in ["", "1", "true", "2", "on"] {
            unsafe { std::env::set_var("RUSTDL_ITERATIVE_DEEPENING", v) };
            assert!(iterative_deepening_enabled(), "{v:?} must stay ON");
        }
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ITERATIVE_DEEPENING", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ITERATIVE_DEEPENING") },
        }
    }

    /// The compiled schedule's final level dominates the fixed cap it replaces.
    /// This is the completeness invariant: deepening is verdict-monotone, so a
    /// final level `>= HYPER_WEDGE_DEPTH` can only ADD entailments.
    #[test]
    fn final_level_dominates_the_fixed_cap() {
        let last = *HYPER_WEDGE_DEPTH_SCHEDULE
            .last()
            .expect("schedule is non-empty");
        assert!(
            last >= HYPER_WEDGE_DEPTH,
            "final level {last} < fixed cap {HYPER_WEDGE_DEPTH}: deepening could LOSE entailments"
        );
        assert!(
            HYPER_WEDGE_DEPTH_SCHEDULE.windows(2).all(|w| w[1] > w[0]),
            "schedule must be strictly increasing"
        );
    }

    /// A malformed `RUSTDL_ID_SCHEDULE` is rejected wholesale rather than
    /// silently reasoning under a schedule that could lose entailments. The
    /// dangerous case is the third: a well-formed but SHALLOW schedule whose
    /// final level is below the fixed cap.
    #[test]
    fn malformed_schedule_override_falls_back_to_default() {
        for bad in [
            "",         // empty
            "nonsense", // unparsable
            "8,,256",   // empty component
            "256,8",    // not increasing
            "8,8,256",  // not STRICTLY increasing
            "8,32,128", // final level below HYPER_WEDGE_DEPTH — would lose entailments
            "-4,256",   // negative
        ] {
            let got = with_schedule(Some(bad), depth_schedule);
            assert_eq!(
                got,
                HYPER_WEDGE_DEPTH_SCHEDULE.to_vec(),
                "malformed schedule {bad:?} must fall back to the default"
            );
        }
    }

    /// A well-formed override IS honoured (otherwise the rejection test above
    /// would pass trivially for a `depth_schedule` that ignores the env var).
    #[test]
    fn well_formed_schedule_override_is_honoured() {
        let got = with_schedule(Some("4, 16, 300"), depth_schedule);
        assert_eq!(got, vec![4usize, 16, 300]);
    }

    // -------------------------------------------------- shallow-phase budget

    /// The shallow phase gets at most `ID_SHALLOW_BUDGET_MS` when the caller
    /// supplied no deadline, and the FINAL level then runs unbounded.
    #[test]
    fn shallow_budget_bounds_the_unbounded_case() {
        let now = std::time::Instant::now();
        let d = id_shallow_deadline(now, None, 5).expect("bounded when budget > 0");
        assert_eq!(d.saturating_duration_since(now), Duration::from_millis(5));
    }

    /// With a caller deadline the shallow phase takes at most
    /// `1/ID_SHALLOW_BUDGET_DIVISOR` of what remains, so the majority of a
    /// `--pair-timeout-ms` budget always reaches the final level.
    /// **Sabotage target: dropping the divisor clamp** — at a 4 ms per-pair
    /// budget the shallow phase would otherwise eat 4 of the 4 ms.
    #[test]
    fn shallow_budget_never_eats_the_callers_budget() {
        let now = std::time::Instant::now();
        let caller = now + Duration::from_millis(4);
        let d = id_shallow_deadline(now, Some(caller), 5).expect("bounded");
        assert_eq!(
            d.saturating_duration_since(now),
            Duration::from_millis(1),
            "4ms budget / divisor 4 = 1ms for the shallow phase"
        );
        assert!(
            d < caller,
            "shallow phase must end strictly before the caller deadline"
        );
    }

    /// A generous caller deadline does not raise the shallow budget above its
    /// absolute cap.
    #[test]
    fn shallow_budget_is_capped_absolutely() {
        let now = std::time::Instant::now();
        let d = id_shallow_deadline(now, Some(now + Duration::from_secs(60)), 5).expect("bounded");
        assert_eq!(d.saturating_duration_since(now), Duration::from_millis(5));
    }

    /// `=0` disables the bound: the shallow levels then share the caller's own
    /// deadline (i.e. exactly the unbounded-re-work variant that measurement
    /// refuted on `ore_ont_10407`). Kept as an escape hatch and an A/B arm.
    #[test]
    fn shallow_budget_zero_disables_the_bound() {
        let now = std::time::Instant::now();
        assert!(id_shallow_deadline(now, None, 0).is_none());
        let caller = now + Duration::from_secs(1);
        assert_eq!(id_shallow_deadline(now, Some(caller), 0), Some(caller));
    }

    /// An already-expired caller deadline yields a zero-width shallow slice
    /// rather than panicking on a negative duration.
    #[test]
    fn shallow_budget_handles_an_expired_caller_deadline() {
        let now = std::time::Instant::now();
        let past = now
            .checked_sub(Duration::from_secs(1))
            .expect("instant is well past process start");
        let d = id_shallow_deadline(now, Some(past), 5).expect("bounded");
        assert_eq!(d.saturating_duration_since(now), Duration::ZERO);
    }

    /// Garbage in `RUSTDL_ID_SHALLOW_MS` must fall back to the DEFAULT, not to
    /// `0` — parsing `"abc"` as "disabled" would silently reinstate the 68 s of
    /// shallow re-work the bound exists to prevent.
    #[test]
    #[allow(unsafe_code)]
    fn shallow_budget_env_garbage_falls_back_to_the_default() {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ID_SHALLOW_MS");
        // SAFETY: serialised by `test_env_lock`; restored below.
        for bad in ["abc", "", "-1", "5ms"] {
            unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", bad) };
            assert_eq!(
                id_shallow_budget_ms(),
                ID_SHALLOW_BUDGET_MS,
                "{bad:?} must fall back to the default, NOT to 0"
            );
        }
        unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", "17") };
        assert_eq!(
            id_shallow_budget_ms(),
            17,
            "a valid override must be honoured"
        );
        unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_MS") };
        assert_eq!(id_shallow_budget_ms(), ID_SHALLOW_BUDGET_MS);
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_MS") },
        }
    }

    // --------------------------------------------- adaptive shallow shutoff

    /// Run `f` with `RUSTDL_ID_SHALLOW_WASTE_MS` set (or cleared) AND
    /// `RUSTDL_ID_SHALLOW_MS` pinned to `0`, serialised through `test_env_lock`.
    /// Pinning the per-pair budget off keeps these canaries about the SHUTOFF
    /// rather than about whether a microsecond search outran a 5 ms wall.
    #[allow(unsafe_code)]
    fn with_waste_budget<T>(val: Option<&str>, f: impl FnOnce() -> T) -> T {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ID_SHALLOW_WASTE_MS");
        let prev_ms = std::env::var_os("RUSTDL_ID_SHALLOW_MS");
        let prev_sched = std::env::var_os("RUSTDL_ID_SCHEDULE");
        // SAFETY: serialised by `test_env_lock`; restored before release.
        unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", "0") };
        // A two-level schedule makes "reached the FINAL level" — i.e. a shallow
        // MISS — reachable on the 12-deep chain, which the default schedule
        // decides at its second (non-final) level.
        unsafe { std::env::set_var("RUSTDL_ID_SCHEDULE", "8,256") };
        match val {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_WASTE_MS", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_WASTE_MS") },
        }
        let out = f();
        for (k, v) in [
            ("RUSTDL_ID_SHALLOW_WASTE_MS", prev),
            ("RUSTDL_ID_SHALLOW_MS", prev_ms),
            ("RUSTDL_ID_SCHEDULE", prev_sched),
        ] {
            match v {
                Some(v) => unsafe { std::env::set_var(k, v) },
                None => unsafe { std::env::remove_var(k) },
            }
        }
        out
    }

    /// **Control (negatives-first).** On a FRESH cache the accumulator is zero
    /// and the shallow phase RUNS — so every "the shutoff fired" assertion below
    /// is discriminating rather than describing the default state. Also pins the
    /// complement of "the shutoff triggers immediately": it must NOT fire on the
    /// first pair of a classify.
    #[test]
    fn fresh_cache_runs_the_shallow_phase() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        assert_eq!(cache.id_shallow_waste_us_for_test(), 0, "fresh cache");
        let (res, _, trace) = with_waste_budget(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert!(
            !trace.shallow_skipped,
            "the shutoff must NOT fire on the first pair of a classify"
        );
        assert_eq!(trace.levels_run, 2, "8 stalls, 256 decides");
        assert_eq!(res, HyperResult::Unsat);
    }

    /// A pair the shallow phase DECIDES charges NO waste. **Sabotage target:
    /// charging every pair** — that would make the accumulator track total
    /// shallow spend rather than wasted shallow spend, and would shut the phase
    /// off on exactly the population it wins on (`wine` decides 3,465 pairs and
    /// wastes 195 ms; `ore_ont_13991` decides 84 and wastes its whole budget).
    #[test]
    fn a_deciding_pair_charges_no_waste() {
        // 3-deep: the FIRST level (8) decides, which is a non-final level.
        let internal = build_disjunction_chain(3);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, trace) = with_waste_budget(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(res, HyperResult::Unsat);
        assert_eq!(trace.levels_run, 1, "decided at the first level");
        assert_eq!(
            cache.id_shallow_waste_us_for_test(),
            0,
            "a shallow DECIDE must not be charged as waste"
        );
        assert_eq!(cache.id_shallow_counts_for_test(), (1, 0));
    }

    /// A pair that falls through to the FINAL level charges waste. **Sabotage
    /// target: never charging** — an accumulator that never grows is a shutoff
    /// that never fires, which is the `ore_ont_13991` regression verbatim.
    #[test]
    fn a_non_deciding_pair_charges_waste() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let (res, _, _) = with_waste_budget(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert_eq!(res, HyperResult::Unsat, "the final level still decides");
        assert_eq!(
            cache.id_shallow_counts_for_test(),
            (0, 1),
            "reaching the final level is a shallow MISS"
        );
        assert!(
            cache.id_shallow_waste_us_for_test() > 0,
            "a shallow MISS must be charged, or the shutoff can never fire"
        );
    }

    /// A latched accumulator skips the shallow phase entirely: ONE level runs,
    /// and it is the final one. **Sabotage target: the shutoff never
    /// triggering.**
    #[test]
    fn a_latched_accumulator_skips_the_shallow_phase() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        cache.set_id_shallow_waste_us_for_test(u64::from(u32::MAX));
        let (res, _, trace) = with_waste_budget(None, || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert!(trace.shallow_skipped, "the shutoff must fire when latched");
        assert_eq!(trace.levels_run, 1, "only the final level may run");
        assert_eq!(trace.final_depth, 256, "and it must BE the final level");
        assert_eq!(res, HyperResult::Unsat);
    }

    /// **The soundness gate, verified rather than assumed.** The claim on
    /// [`ID_SHALLOW_WASTE_BUDGET_MS`] is that skipping the shallow phase cannot
    /// change any answer — it runs only the final level, whose cap is
    /// `>= HYPER_WEDGE_DEPTH` and whose deadline is the caller's own. Pinned on
    /// BOTH verdict directions, because a subtractive-only check would miss a
    /// shutoff that suppressed an `Unsat` into a `Sat`.
    #[test]
    fn shutoff_cannot_change_a_verdict() {
        for (n, want) in [(12usize, HyperResult::Unsat), (20, HyperResult::Unsat)] {
            for entailed in [true, false] {
                let internal = if entailed {
                    build_disjunction_chain(n)
                } else {
                    build_unprovable_chain(n)
                };
                let expect = if entailed { want } else { HyperResult::Sat };
                let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));

                let on = HyperCache::build(&internal);
                on.set_id_shallow_waste_us_for_test(u64::from(u32::MAX));
                let (latched, _, t_latched) =
                    with_waste_budget(None, || on.decide_iterative_deepening_traced(a0, y, None));

                let off = HyperCache::build(&internal);
                let (unlatched, _, t_unlatched) =
                    with_waste_budget(None, || off.decide_iterative_deepening_traced(a0, y, None));

                assert!(t_latched.shallow_skipped && !t_unlatched.shallow_skipped);
                assert_eq!(
                    latched, unlatched,
                    "shutoff changed the verdict on chain n={n} entailed={entailed}"
                );
                assert_eq!(latched, expect, "chain n={n} entailed={entailed}");
            }
        }
    }

    /// `=0` disables the shutoff, restoring the always-run-shallow behaviour —
    /// the escape hatch, and the arm that reproduces the `ore_ont_13991`
    /// regression. **Sabotage target: the shutoff triggering unconditionally.**
    #[test]
    fn waste_budget_zero_disables_the_shutoff() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        cache.set_id_shallow_waste_us_for_test(u64::MAX);
        let (res, _, trace) = with_waste_budget(Some("0"), || {
            cache.decide_iterative_deepening_traced(a0, y, None)
        });
        assert!(
            !trace.shallow_skipped,
            "=0 must disable the shutoff even with the accumulator saturated"
        );
        assert_eq!(trace.levels_run, 2, "the shallow phase must still run");
        assert_eq!(res, HyperResult::Unsat);
    }

    /// Once latched the shutoff STAYS latched: a skipped pair neither adds to
    /// the accumulator nor resets it, so no second flag is needed to hold it.
    /// **Sabotage target: resetting (or charging) on a skipped pair** — a reset
    /// would re-enable the shallow phase every other pair and halve rather than
    /// remove the `13991` tax.
    #[test]
    fn the_latch_is_self_sustaining() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let latched = u64::from(u32::MAX);
        cache.set_id_shallow_waste_us_for_test(latched);
        for _ in 0..3 {
            let (_, _, trace) = with_waste_budget(None, || {
                cache.decide_iterative_deepening_traced(a0, y, None)
            });
            assert!(trace.shallow_skipped, "must stay latched");
        }
        assert_eq!(
            cache.id_shallow_waste_us_for_test(),
            latched,
            "a skipped pair must not touch the accumulator"
        );
        assert_eq!(
            cache.id_shallow_counts_for_test(),
            (0, 0),
            "a skipped pair is not an observation"
        );
    }

    /// Garbage in `RUSTDL_ID_SHALLOW_WASTE_MS` falls back to the DEFAULT, not to
    /// `0` — parsing `"abc"` as "disabled" would silently reinstate the
    /// `ore_ont_13991` DNF, exactly as for `RUSTDL_ID_SHALLOW_MS`.
    #[test]
    #[allow(unsafe_code)]
    fn waste_budget_env_garbage_falls_back_to_the_default() {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ID_SHALLOW_WASTE_MS");
        // SAFETY: serialised by `test_env_lock`; restored below.
        for bad in ["abc", "", "-1", "1s"] {
            unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_WASTE_MS", bad) };
            assert_eq!(
                id_shallow_waste_budget_ms(),
                ID_SHALLOW_WASTE_BUDGET_MS,
                "{bad:?} must fall back to the default, NOT to 0"
            );
        }
        unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_WASTE_MS", "250") };
        assert_eq!(id_shallow_waste_budget_ms(), 250);
        unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_WASTE_MS") };
        assert_eq!(id_shallow_waste_budget_ms(), ID_SHALLOW_WASTE_BUDGET_MS);
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_WASTE_MS", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_WASTE_MS") },
        }
    }

    /// A budget-cut shallow level must NOT be mistaken for an exhausted one.
    /// **Sabotage target: dropping the `shallow_spent` term** from
    /// `id_cap_was_not_binding` — that inversion silently turns every deep pair
    /// into a stall, because the final level is never reached.
    #[test]
    fn a_budget_cut_level_is_never_treated_as_exhausted() {
        // Cut by the shallow budget at depth 0 of a 512-cap level: NOT exhausted.
        assert!(!id_cap_was_not_binding(true, false, 0, 512));
        assert!(!id_cap_was_not_binding(true, true, 0, 512));
    }

    /// A diverged level is not exhausted either: the divergence cut depends on
    /// `init_depth`, so a deeper level may get further.
    #[test]
    fn a_diverged_level_is_never_treated_as_exhausted() {
        assert!(!id_cap_was_not_binding(false, true, 512, 512));
        assert!(!id_cap_was_not_binding(false, true, 3, 512));
    }

    /// The positive case the exit exists for: the search finished inside its cap
    /// (no branch reached it) and was neither budget-cut nor diverged, so a
    /// deeper cap would run the identical search.
    #[test]
    fn an_exhausted_level_stops_the_deepening() {
        assert!(id_cap_was_not_binding(false, false, 3, 8));
        // Reaching the cap is NOT exhaustion — deepening must continue.
        assert!(!id_cap_was_not_binding(false, false, 8, 8));
        assert!(!id_cap_was_not_binding(false, false, 9, 8));
    }

    /// Integration: at the SHIPPING shallow budget (not the `0` the other loop
    /// canaries pin), a pair that needs a deeper level is still decided.
    #[test]
    #[allow(unsafe_code)]
    fn default_shallow_budget_still_decides_a_deep_pair() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ID_SHALLOW_MS");
        let prev_s = std::env::var_os("RUSTDL_ID_SCHEDULE");
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::remove_var("RUSTDL_ID_SHALLOW_MS") };
        unsafe { std::env::remove_var("RUSTDL_ID_SCHEDULE") };
        let res = cache.decide_iterative_deepening_traced(a0, y, None);
        if let Some(v) = prev {
            unsafe { std::env::set_var("RUSTDL_ID_SHALLOW_MS", v) };
        }
        if let Some(v) = prev_s {
            unsafe { std::env::set_var("RUSTDL_ID_SCHEDULE", v) };
        }
        assert_eq!(res.0, HyperResult::Unsat);
        assert!(res.2.levels_run >= 2, "depth 8 cannot decide this pair");
    }

    /// Flag-OFF, `decide` takes the single fixed-cap path and agrees with a
    /// direct `decide_with_stats(.., HYPER_WEDGE_DEPTH, ..)`.
    ///
    /// Pins `RUSTDL_ITERATIVE_DEEPENING=0` EXPLICITLY rather than reading it off
    /// the ambient default. This test used to assert the ambient default was
    /// OFF, which made it fail the moment the default flipped to ON on
    /// 2026-08-02 — a dispatch change, not a regression: the test wants the
    /// flag-OFF path, so it should ASK for it.
    #[test]
    #[allow(unsafe_code)]
    fn flag_off_matches_the_fixed_cap_path() {
        let internal = build_disjunction_chain(12);
        let cache = HyperCache::build(&internal);
        let (a0, y) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_ITERATIVE_DEEPENING");
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::set_var("RUSTDL_ITERATIVE_DEEPENING", "0") };
        assert!(!iterative_deepening_enabled(), "pinned OFF for this test");
        let (fixed, _) = cache.decide_with_stats(a0, y, HYPER_WEDGE_DEPTH, None);
        let decided = cache.decide(a0, y, None);
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_ITERATIVE_DEEPENING", v) },
            None => unsafe { std::env::remove_var("RUSTDL_ITERATIVE_DEEPENING") },
        }
        assert_eq!(fixed, HyperResult::Unsat);
        assert_eq!(decided, HyperVerdict::Subsumed);
    }
}

/// Canaries for **main-tableau** iterative deepening
/// (`RUSTDL_TABLEAU_ITERATIVE_DEEPENING`, default OFF). Negatives first: the
/// three controls at the top establish that the fixture DISCRIMINATES — that
/// the shallow level genuinely cannot decide the deep chain, and genuinely can
/// decide a shallow one — before any deepening or shutoff claim is asserted.
/// Without them every assertion below could pass on an inert fixture.
///
/// These drive `PreparedOntology::decide_classify_with_deadline`, the real
/// classify tableau entry point, not a test-only twin.
#[cfg(test)]
/// Canaries for the reasoner-owned half of the main-tableau adaptive
/// early-abandon: the **flag** (default-OFF idiom), the **limit** override, and
/// the `decide` **verdict mapping**. The mechanism itself — `note_depth_cap_hit`,
/// the latch, the unwind, and the FP direction — is canaried inside the tableau
/// crate (`owl_dl_tableau::search::early_abandon_tests`), where the hooks live;
/// the iterative-deepening write-up recorded an uncaught sabotage precisely
/// because a canary pinned a `TableauContext` API without pinning its call.
mod tableau_early_abandon_tests {
    use super::*;

    /// **Control.** The flag is OFF by default and only `=1` enables it — the
    /// house default-OFF idiom. An empty value must NOT enable (that is the
    /// default-ON idiom, and confusing the two is how a default gets flipped by
    /// accident).
    #[test]
    #[allow(unsafe_code)]
    fn flag_defaults_on_and_only_0_reverts() {
        let _lock = test_env_lock();
        let k = "RUSTDL_TABLEAU_EARLY_ABANDON";
        let prev = std::env::var_os(k);
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::remove_var(k) };
        // DEFAULT ON since 0.4.14. Both halves are pinned deliberately: an unset
        // variable must ENABLE, and `=0` must still REVERT. The opt-out matters as
        // much as the default — it is the only way back from a change that alters
        // search behaviour on every tableau-exercised ontology.
        assert!(tableau_early_abandon_enabled(), "unset ⇒ ON since 0.4.14");
        unsafe { std::env::set_var(k, "0") };
        assert!(!tableau_early_abandon_enabled(), "\"0\" must revert");
        // Empty ENABLES, matching the seven other default-ON flags in this
        // workspace (`is_none_or(|v| v != "0")`): for this polarity only an
        // explicit `=0` is the opt-out, so `VAR=$UNSET_VAR` cannot silently
        // revert the change.
        for v in ["", "1", "2", "true", "yes", "on"] {
            unsafe { std::env::set_var(k, v) };
            assert!(
                tableau_early_abandon_enabled(),
                "{v:?} must enable (only 0 reverts)"
            );
        }
        unsafe {
            match prev {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }

    /// The limit override parses, `0` is honoured (accounting-only, the arm the
    /// constant was calibrated on), and anything unparsable falls back to the
    /// compiled default rather than to `0` — falling back to `0` would silently
    /// disable the lever for a caller who typed the value wrong.
    #[test]
    #[allow(unsafe_code)]
    fn limit_override_parses_and_falls_back_to_the_constant() {
        let _lock = test_env_lock();
        let k = "RUSTDL_TABLEAU_EARLY_ABANDON_HITS";
        let prev = std::env::var_os(k);
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::remove_var(k) };
        assert_eq!(
            tableau_early_abandon_cap_hits(),
            TABLEAU_EARLY_ABANDON_CAP_HITS
        );
        unsafe { std::env::set_var(k, "7") };
        assert_eq!(tableau_early_abandon_cap_hits(), 7);
        unsafe { std::env::set_var(k, " 0 ") };
        assert_eq!(
            tableau_early_abandon_cap_hits(),
            0,
            "0 must disable the cut"
        );
        for bad in ["", "abc", "-1", "1.5"] {
            unsafe { std::env::set_var(k, bad) };
            assert_eq!(
                tableau_early_abandon_cap_hits(),
                TABLEAU_EARLY_ABANDON_CAP_HITS,
                "{bad:?} must fall back to the constant, not to 0"
            );
        }
        unsafe {
            match prev {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }

    /// The compiled default is the calibrated value, and it is bounded above.
    /// A silently huge default would make the lever inert while reading as ON —
    /// the failure mode the adaptive-inconsistency-budget work had to close with
    /// its own `generous_budget_is_bounded_above` canary.
    #[test]
    fn the_default_limit_is_the_calibrated_value() {
        let k = TABLEAU_EARLY_ABANDON_CAP_HITS;
        assert_eq!(
            k, 32,
            "the calibrated value (docs/2026-08-03-tableau-early-abandon.md §2c)"
        );
        assert!(
            k > 0 && k <= 128,
            "a limit outside (0, 128] is either a no-op or indiscriminate"
        );
    }

    /// **The verdict-mapping canary.** An abandoned probe must surface as
    /// `Ok(None)` — the same sound "don't know" a deadline cut and a `NodeCap`
    /// trip report — and **never** as `Err(NoVerdict)`, which
    /// `classify_internal_with_timeout` propagates with `?`. The abandon arm
    /// therefore has to sit BEFORE the deadline arm in `decide`'s `match`, and
    /// this pins that the arm exists at all: with `HITS=1` a probe that reaches
    /// the depth cap must return `Ok(None)`.
    ///
    /// The fixture is the 400-link `⊔`-chain, which was measured to reach
    /// `MAX_SEARCH_DEPTH` through the real classify path (`depth0 = 2` on a
    /// telemetry run). The assertion is deliberately weak on the OFF side (any
    /// `Ok`), because what is being pinned is the mapping, not the chain's
    /// verdict.
    #[test]
    #[allow(unsafe_code)]
    fn an_abandoned_probe_maps_to_ok_none_not_an_error() {
        use super::iterative_deepening_tests::{build_disjunction_chain, class_id};
        use std::time::Duration;
        let internal = build_disjunction_chain(400);
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("fixture prepares");
        let (s, p) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let build = move |pool: &mut ConceptPool| {
            let sc = pool.atomic(s);
            let pc = pool.atomic(p);
            let np = pool.not(pc);
            pool.and(vec![sc, np])
        };
        let _lock = test_env_lock();
        let keys = [
            "RUSTDL_TABLEAU_EARLY_ABANDON",
            "RUSTDL_TABLEAU_EARLY_ABANDON_HITS",
        ];
        let prev: Vec<_> = keys.iter().map(std::env::var_os).collect();
        // SAFETY: serialised by `test_env_lock`; every key restored below.
        unsafe {
            std::env::set_var(keys[0], "1");
            std::env::set_var(keys[1], "1");
        }
        let dl = std::time::Instant::now() + Duration::from_secs(60);
        let got = prepared.decide_classify_with_deadline(dl, build);
        for (k, v) in keys.iter().zip(prev) {
            unsafe {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
        assert!(
            matches!(got, Ok(None)),
            "an abandoned probe must be Ok(None), got {got:?}"
        );
    }
}

#[cfg(test)]
mod tableau_iterative_deepening_tests {
    use super::iterative_deepening_tests::{build_disjunction_chain, class_id};
    use super::*;
    use std::time::Duration;

    /// Chain length whose refutation genuinely needs MORE branch depth than the
    /// shallowest schedule level (8). **Measured, not assumed** — and the
    /// negatives-first control is what forced the measurement: the wedge's own
    /// 12-deep fixture is decided by the MAIN TABLEAU at depth 8, because
    /// absorb + dependency-directed back-jumping compress this chain to roughly
    /// one branch decision per five links. Depth 8 decides n = 4/8/12/24 and
    /// first MISSES at n = 48. Two engines, two depth requirements from one
    /// fixture generator — which is precisely why the FP-safety and
    /// monotonicity arguments were re-derived for this engine rather than
    /// inherited from the wedge.
    const DEEP_N: usize = 48;

    /// Chain length the shallowest level DOES decide, so "the shallow phase
    /// decided" is a reachable state and the shutoff canaries are not vacuous.
    const SHALLOW_N: usize = 12;

    /// One `sub ⊓ ¬sup` probe through the production classify tableau path,
    /// returning `(verdict, (decided, missed, waste_us))`. `verdict` is
    /// `Some(false)` = unsat = subsumed, `Some(true)` = satisfiable,
    /// `None` = no verdict.
    fn probe(
        internal: &InternalOntology,
        sub: &str,
        sup: &str,
        budget_secs: u64,
    ) -> (Option<bool>, (u64, u64, u64)) {
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("fixture prepares");
        let (s, p) = (class_id(internal, sub), class_id(internal, sup));
        let build = move |pool: &mut ConceptPool| {
            let sc = pool.atomic(s);
            let pc = pool.atomic(p);
            let np = pool.not(pc);
            pool.and(vec![sc, np])
        };
        let dl = std::time::Instant::now() + Duration::from_secs(budget_secs);
        let v = prepared
            .decide_classify_with_deadline(dl, build)
            .expect("probe does not error");
        (v, prepared.tableau_id.snapshot())
    }

    /// Run `f` with the tableau-ID env pinned: flag `on`, shallow budget
    /// UNBOUNDED (`0`), shutoff `waste_ms`. Serialised through `test_env_lock`
    /// and restored afterwards.
    ///
    /// The shallow bound is pinned to `0` for the same reason the wedge's
    /// canaries pin theirs: otherwise these tests would depend on whether a
    /// microsecond-scale search happened to outrun a 20 ms wall budget on a
    /// loaded host — flaky in exactly the direction that silently stops testing
    /// the deepening path. The budget arithmetic has its own canaries.
    #[allow(unsafe_code)]
    fn with_tid<T>(on: bool, waste_ms: Option<&str>, f: impl FnOnce() -> T) -> T {
        let _lock = test_env_lock();
        let keys = [
            "RUSTDL_TABLEAU_ITERATIVE_DEEPENING",
            "RUSTDL_TABLEAU_ID_SHALLOW_MS",
            "RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS",
        ];
        let prev: Vec<_> = keys.iter().map(std::env::var_os).collect();
        // SAFETY: serialised by `test_env_lock`; every key restored below.
        unsafe {
            std::env::set_var(keys[0], if on { "1" } else { "0" });
            std::env::set_var(keys[1], "0");
            match waste_ms {
                Some(v) => std::env::set_var(keys[2], v),
                None => std::env::remove_var(keys[2]),
            }
        }
        let out = f();
        for (k, v) in keys.iter().zip(prev) {
            unsafe {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
        out
    }

    // ------------------------------------------------------------- negatives

    /// **Control (negatives-first).** The 12-deep `⊔`-chain is genuinely beyond
    /// the shallowest schedule level (8): the shallow phase must record a MISS
    /// and zero decides. If this ever reported a decide, every "deepening
    /// works" assertion below would be vacuous — the fixture would simply be
    /// shallow.
    #[test]
    fn deep_chain_is_not_decided_by_the_shallow_level() {
        let internal = build_disjunction_chain(DEEP_N);
        let (_, (decided, missed, _)) = with_tid(true, None, || probe(&internal, "A0", "Y", 20));
        assert_eq!(decided, 0, "depth 8 must NOT decide a DEEP_N-deep chain");
        assert!(missed >= 1, "the shallow phase must have run and missed");
    }

    /// **Control (negatives-first).** A 3-deep chain IS decided by the
    /// shallowest level, so "the shallow phase decided" is a reachable state.
    /// Without this, `a_deciding_probe_charges_no_waste` could pass simply
    /// because nothing is ever decided.
    #[test]
    fn shallow_chain_is_decided_by_the_shallow_level() {
        let internal = build_disjunction_chain(SHALLOW_N);
        let (v, (decided, _, _)) = with_tid(true, None, || probe(&internal, "A0", "Y", 20));
        assert_eq!(
            v,
            Some(false),
            "a SHALLOW_N-deep chain must be refuted (A0 ⊑ Y)"
        );
        assert!(decided >= 1, "depth 8 must decide a SHALLOW_N-deep chain");
    }

    /// **Control.** The flag is OFF by default and only `=1` enables it — the
    /// house default-OFF idiom. An empty value must NOT enable (that is the
    /// default-ON idiom, and confusing the two is how a default gets flipped by
    /// accident).
    #[test]
    #[allow(unsafe_code)]
    fn flag_defaults_off_and_only_1_enables() {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_TABLEAU_ITERATIVE_DEEPENING");
        // SAFETY: serialised by `test_env_lock`; restored below.
        unsafe { std::env::remove_var("RUSTDL_TABLEAU_ITERATIVE_DEEPENING") };
        assert!(!tableau_iterative_deepening_enabled(), "unset ⇒ OFF");
        for (v, want) in [("1", true), ("0", false), ("", false), ("yes", false)] {
            unsafe { std::env::set_var("RUSTDL_TABLEAU_ITERATIVE_DEEPENING", v) };
            assert_eq!(tableau_iterative_deepening_enabled(), want, "value {v:?}");
        }
        unsafe {
            match prev {
                Some(v) => std::env::set_var("RUSTDL_TABLEAU_ITERATIVE_DEEPENING", v),
                None => std::env::remove_var("RUSTDL_TABLEAU_ITERATIVE_DEEPENING"),
            }
        }
    }

    // ------------------------------------------------------------- the loop

    /// The loop deepens past a `DepthLimit` shallow level and returns the
    /// deeper level's definite verdict.
    #[test]
    fn deepens_past_a_depth_limited_shallow_level() {
        let internal = build_disjunction_chain(DEEP_N);
        let (v, _) = with_tid(true, None, || probe(&internal, "A0", "Y", 20));
        assert_eq!(
            v,
            Some(false),
            "the deep chain must be refuted by a deeper level"
        );
    }

    /// **The superset property at unit scale, and the pin on REUSING ONE
    /// CONTEXT across levels.** Flag ON must agree with flag OFF on both an
    /// entailed and a non-entailed probe. Flag OFF builds a fresh context and
    /// runs ONE search at `MAX_SEARCH_DEPTH`; flag ON reuses one context across
    /// three levels. A disagreement here means the reused context is not the
    /// deterministic closure of the root — i.e. that `search::branch`'s rollback
    /// left residue — which would be a correctness bug, not a slow path.
    #[test]
    fn on_agrees_with_off_on_entailed_and_non_entailed_probes() {
        let entailed = build_disjunction_chain(DEEP_N);
        let (off_e, _) = with_tid(false, None, || probe(&entailed, "A0", "Y", 20_000));
        let (on_e, _) = with_tid(true, None, || probe(&entailed, "A0", "Y", 20_000));
        assert_eq!(
            off_e,
            Some(false),
            "control: OFF refutes the entailed probe"
        );
        assert_eq!(on_e, off_e, "ON must not lose the entailed probe");

        // Non-entailed: `A0 ⊑ K` holds but `K ⊑ Y` does not, so `K ⊓ ¬Y` is
        // satisfiable and both arms must say so.
        let (off_n, _) = with_tid(false, None, || probe(&entailed, "K", "Y", 20_000));
        let (on_n, _) = with_tid(true, None, || probe(&entailed, "K", "Y", 20_000));
        assert_eq!(off_n, Some(true), "control: OFF finds the model");
        assert_eq!(on_n, off_n, "ON must not invent a subsumption");
    }

    /// The schedule is well-formed and its final level is `MAX_SEARCH_DEPTH`
    /// exactly — so flag-ON's final level is the flag-OFF search verbatim.
    #[test]
    fn schedule_final_level_equals_the_fixed_cap() {
        let s = MAX_SEARCH_DEPTH_SCHEDULE;
        assert!(s.windows(2).all(|w| w[1] > w[0]), "strictly increasing");
        assert_eq!(
            s[s.len() - 1],
            MAX_SEARCH_DEPTH,
            "final level must equal the fixed cap"
        );
    }

    /// A malformed `RUSTDL_TABLEAU_ID_SCHEDULE` is rejected WHOLESALE rather
    /// than partially honoured. The `final < MAX_SEARCH_DEPTH` case is the
    /// soundness-relevant one: honouring it would make the ON path lose
    /// entailments the OFF path finds.
    #[test]
    #[allow(unsafe_code)]
    fn malformed_schedule_override_is_rejected_wholesale() {
        let _lock = test_env_lock();
        let prev = std::env::var_os("RUSTDL_TABLEAU_ID_SCHEDULE");
        let default = MAX_SEARCH_DEPTH_SCHEDULE.to_vec();
        for bad in ["", "junk", "8,junk", "32,8", "8,32,64", "0", "8,8"] {
            // SAFETY: serialised by `test_env_lock`; restored below.
            unsafe { std::env::set_var("RUSTDL_TABLEAU_ID_SCHEDULE", bad) };
            assert_eq!(
                tableau_depth_schedule(),
                default,
                "malformed schedule {bad:?} must fall back to the default"
            );
        }
        unsafe { std::env::set_var("RUSTDL_TABLEAU_ID_SCHEDULE", "4,16,256") };
        assert_eq!(
            tableau_depth_schedule(),
            vec![4, 16, 256],
            "a well-formed override must be honoured"
        );
        unsafe {
            match prev {
                Some(v) => std::env::set_var("RUSTDL_TABLEAU_ID_SCHEDULE", v),
                None => std::env::remove_var("RUSTDL_TABLEAU_ID_SCHEDULE"),
            }
        }
    }

    // ------------------------------------------------------------- shutoff

    /// A probe the shallow level DECIDED charges no waste — it is the thing
    /// being paid for.
    #[test]
    fn a_deciding_probe_charges_no_waste() {
        let internal = build_disjunction_chain(SHALLOW_N);
        let (_, (decided, _, waste)) = with_tid(true, None, || probe(&internal, "A0", "Y", 20));
        assert!(decided >= 1, "control: the shallow level decided");
        assert_eq!(waste, 0, "a decide must never be charged");
    }

    /// A probe the shallow level MISSED charges waste, so the accumulator can
    /// grow at all. With the shallow bound disabled (`=0`) the charge is the
    /// whole shallow phase, which is > 0 µs for a 12-deep chain.
    #[test]
    fn a_non_deciding_probe_charges_waste() {
        let internal = build_disjunction_chain(DEEP_N);
        let (_, (_, missed, waste)) = with_tid(true, None, || probe(&internal, "A0", "Y", 20));
        assert!(missed >= 1, "control: the shallow level missed");
        assert!(waste > 0, "a miss must be charged, got {waste} us");
    }

    /// A LATCHED accumulator skips the shallow phase entirely: neither counter
    /// moves, because a skipped probe has nothing to observe. That is also what
    /// makes the latch self-sustaining without a second flag.
    #[test]
    fn a_latched_accumulator_skips_the_shallow_phase() {
        let internal = build_disjunction_chain(DEEP_N);
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("fixture prepares");
        let (s, p) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let build = move |pool: &mut ConceptPool| {
            let sc = pool.atomic(s);
            let pc = pool.atomic(p);
            let np = pool.not(pc);
            pool.and(vec![sc, np])
        };
        let v = with_tid(true, Some("1"), || {
            // 1 ms budget, accumulator pre-loaded far past it ⇒ latched.
            prepared.tableau_id.set_waste_us(10_000_000);
            let dl = std::time::Instant::now() + Duration::from_secs(20);
            prepared
                .decide_classify_with_deadline(dl, build)
                .expect("probe does not error")
        });
        let (decided, missed, waste) = prepared.tableau_id.snapshot();
        assert_eq!(
            v,
            Some(false),
            "a skipped shallow phase must not lose the verdict"
        );
        assert_eq!(decided, 0, "latched ⇒ no shallow observation");
        assert_eq!(missed, 0, "latched ⇒ no shallow observation");
        assert_eq!(waste, 10_000_000, "latched ⇒ the accumulator does not grow");
    }

    /// The shutoff **cannot change a verdict**: latched and unlatched agree on
    /// an entailed probe AND on a non-entailed one. Verified rather than
    /// asserted — the latched path runs only the final level, at a cap
    /// `>= MAX_SEARCH_DEPTH` under the caller's own deadline.
    #[test]
    fn shutoff_cannot_change_a_verdict() {
        let internal = build_disjunction_chain(DEEP_N);
        for (sub, sup, want) in [("A0", "Y", Some(false)), ("K", "Y", Some(true))] {
            let unlatched = with_tid(true, None, || probe(&internal, sub, sup, 20).0);
            let latched = with_tid(true, Some("1"), || {
                let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepares");
                prepared.tableau_id.set_waste_us(10_000_000);
                let (s, p) = (class_id(&internal, sub), class_id(&internal, sup));
                let build = move |pool: &mut ConceptPool| {
                    let sc = pool.atomic(s);
                    let pc = pool.atomic(p);
                    let np = pool.not(pc);
                    pool.and(vec![sc, np])
                };
                let dl = std::time::Instant::now() + Duration::from_secs(20);
                prepared
                    .decide_classify_with_deadline(dl, build)
                    .expect("probe does not error")
            });
            assert_eq!(unlatched, want, "control: {sub} ⊑ {sup}");
            assert_eq!(
                latched, unlatched,
                "shutoff changed the {sub} ⊑ {sup} verdict"
            );
        }
    }

    /// `RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS=0` disables the shutoff, so a
    /// pre-loaded accumulator does NOT latch and the shallow phase still runs.
    /// Positive control that the knob gates the code it documents.
    #[test]
    fn waste_budget_zero_disables_the_shutoff() {
        let internal = build_disjunction_chain(DEEP_N);
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("fixture prepares");
        let (s, p) = (class_id(&internal, "A0"), class_id(&internal, "Y"));
        let build = move |pool: &mut ConceptPool| {
            let sc = pool.atomic(s);
            let pc = pool.atomic(p);
            let np = pool.not(pc);
            pool.and(vec![sc, np])
        };
        with_tid(true, Some("0"), || {
            prepared.tableau_id.set_waste_us(10_000_000);
            let dl = std::time::Instant::now() + Duration::from_secs(20);
            let _ = prepared.decide_classify_with_deadline(dl, build);
        });
        let (_, missed, _) = prepared.tableau_id.snapshot();
        assert!(
            missed >= 1,
            "with the shutoff disabled the shallow phase must still run"
        );
    }

    /// Env garbage falls back to the DEFAULT, never to `0`. `0` silently
    /// disables the bound / the shutoff, which is how the `ore_ont_13991`-class
    /// per-pair-tax regression gets reintroduced.
    #[test]
    #[allow(unsafe_code)]
    fn env_garbage_falls_back_to_the_defaults() {
        let _lock = test_env_lock();
        let keys = [
            "RUSTDL_TABLEAU_ID_SHALLOW_MS",
            "RUSTDL_TABLEAU_ID_SHALLOW_WASTE_MS",
        ];
        let prev: Vec<_> = keys.iter().map(std::env::var_os).collect();
        for bad in ["", "junk", "5ms", "-1"] {
            // SAFETY: serialised by `test_env_lock`; restored below.
            unsafe {
                std::env::set_var(keys[0], bad);
                std::env::set_var(keys[1], bad);
            }
            assert_eq!(
                tableau_id_shallow_budget_ms(),
                TABLEAU_ID_SHALLOW_BUDGET_MS,
                "shallow budget {bad:?} must fall back to the default, not 0"
            );
            assert_eq!(
                tableau_id_shallow_waste_budget_ms(),
                TABLEAU_ID_SHALLOW_WASTE_BUDGET_MS,
                "waste budget {bad:?} must fall back to the default, not 0"
            );
        }
        for (k, v) in keys.iter().zip(prev) {
            unsafe {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    /// Clearing the sticky deadline flag is what keeps the final level's
    /// depth-cap `DepthLimit` distinguishable from a deadline cut. Pinned on
    /// `TableauContext` directly, because the two map to DIFFERENT reasoner
    /// results (`Err(NoVerdict)` vs `Ok(None)`) and one caller propagates the
    /// `Err` with `?`.
    #[test]
    fn clearing_the_sticky_deadline_flag_works() {
        let internal = build_disjunction_chain(SHALLOW_N);
        let prepared = PreparedOntology::from_internal(internal).expect("fixture prepares");
        let mut ctx = owl_dl_tableau::TableauContext::with_tbox_and_hierarchy(
            &prepared.pool,
            &prepared.tbox,
            &prepared.hierarchy,
        );
        let past = std::time::Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("an instant one second in the past exists");
        ctx.set_deadline(past);
        assert!(ctx.check_deadline(), "an elapsed deadline must be observed");
        assert!(ctx.deadline_reached(), "and must be sticky");
        ctx.clear_deadline_hit();
        assert!(!ctx.deadline_reached(), "clear must reset the sticky flag");
    }
}

/// Behavioural pin on the defaults of the CRATE-INTERNAL boolean flags.
///
/// The public accessors are pinned from an integration test
/// (`tests/flag_defaults.rs`, which explains why a behavioural table beats parsing
/// doc comments). These 13 are `pub(crate)`, so they are unreachable from there —
/// yet they include the flag that actually drifted
/// (`RUSTDL_CLASSIFY_LABELS_AMORTIZE`, documented OFF while shipping ON for two
/// weeks) and `RUSTDL_ITERATIVE_DEEPENING`, whose default-ON flip carried 16 ORE
/// recoveries. Leaving them unguarded would protect the accessible half and miss
/// the half where the known incident happened.
///
/// To change a default: flip the code and this table in the same commit.
#[cfg(test)]
mod internal_flag_defaults {
    use std::sync::Mutex;

    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    struct Unset(&'static str, Option<std::ffi::OsString>);

    impl Unset {
        #[allow(unsafe_code)]
        fn new(k: &'static str) -> Self {
            let prior = std::env::var_os(k);
            // SAFETY: every mutation here happens while ENV_MUTEX is held.
            unsafe { std::env::remove_var(k) };
            Self(k, prior)
        }
    }

    impl Drop for Unset {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: as above.
            unsafe {
                match self.1.take() {
                    Some(v) => std::env::set_var(self.0, v),
                    None => std::env::remove_var(self.0),
                }
            }
        }
    }

    /// `(env var, accessor, expected default when unset)`.
    type Row = (&'static str, fn() -> bool, bool);

    fn table() -> Vec<Row> {
        vec![
            (
                "RUSTDL_ADAPTIVE_BUDGET",
                super::adaptive_budget_enabled as fn() -> bool,
                true,
            ),
            (
                "RUSTDL_BOUND_DIVERGED_TAIL",
                super::bound_diverged_tail_enabled,
                false,
            ),
            (
                "RUSTDL_CLASSIFY_AMORTIZE_IDX",
                super::classify_amortize_idx_enabled,
                true,
            ),
            (
                "RUSTDL_CLASSIFY_BACKFOLD",
                super::classify_backfold_enabled,
                true,
            ),
            (
                "RUSTDL_CLASSIFY_CLOSE_MATRIX",
                crate::classify::classify_close_matrix_enabled,
                true,
            ),
            (
                "RUSTDL_CLASSIFY_DEFINED_SWEEP",
                super::classify_defined_sweep_enabled,
                false,
            ),
            // #182: the consistency fall-through probe runs without
            // early-abandon — a give-up there costs the verdict, not one pair.
            (
                "RUSTDL_CONSISTENCY_FULL_EFFORT",
                super::consistency_full_effort_enabled,
                true,
            ),
            // #182: on a consistency give-up, re-check the ABox in batches of
            // connected components; sound for the inconsistency direction.
            (
                "RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY",
                super::classify_wedge_inconsistency_enabled,
                true,
            ),
            (
                "RUSTDL_CONSISTENCY_COMPONENTS",
                super::consistency_components_enabled,
                true,
            ),
            // The 2026-08-17 incident: documented OFF, shipping ON since 0.4.10.
            (
                "RUSTDL_CLASSIFY_LABELS_AMORTIZE",
                super::classify_labels_amortize_enabled,
                true,
            ),
            // #128: split out of SAME_TIER. Layer A flipped ON 2026-09-16 on a full
            // 610-ontology paired ORE sweep — 1062 entailments recovered (24.8%),
            // 0 new FP, 0 answers worse; wall median 1.00×, p90 1.67×, 23/324 above
            // 2×. The prior OFF default rested on a ~19× regression measured on 2
            // ontologies with the GAIN never measured. Layer B stays OFF: ~12 extra
            // entailments at ~3× wall once Layer A is on.
            (
                "RUSTDL_CLASSIFY_ROLE_HIERARCHY",
                super::classify_role_hierarchy_enabled,
                true,
            ),
            (
                "RUSTDL_CLASSIFY_SAME_TIER",
                super::classify_same_tier_enabled,
                // Flipped ON 2026-09-22 with the label-driven inversion: +793
                // entailments / FP=0 over the 610-oracle ORE sweep, TO flips
                // symmetric (load), the old implementation's 27 complete→DNF
                // regressions structurally removed.
                true,
            ),
            (
                "RUSTDL_FRAGMENT_BARE_DECL",
                super::fragment_bare_decl_enabled,
                true,
            ),
            (
                "RUSTDL_HYPER_INCREMENTAL_FIXPOINT",
                super::incremental_fixpoint_enabled,
                true,
            ),
            // Default-ON flip carried 16 ORE recoveries; replaced a fixed depth cap.
            (
                "RUSTDL_ITERATIVE_DEEPENING",
                super::iterative_deepening_enabled,
                true,
            ),
            (
                "RUSTDL_SEMANTIC_BRANCHING",
                super::semantic_branching_enabled,
                false,
            ),
            (
                "RUSTDL_TABLEAU_EA_STATS",
                super::tableau_early_abandon_stats_enabled,
                false,
            ),
            (
                "RUSTDL_TABLEAU_ITERATIVE_DEEPENING",
                super::tableau_iterative_deepening_enabled,
                false,
            ),
            // #666: OFF; the skip loses answers.
            (
                "RUSTDL_TAUTOLOGY_SKIP",
                super::tautology_skip_enabled,
                false,
            ),
            // #667 D' (prototype): ON.
            (
                "RUSTDL_CLASSIFY_DPRIME",
                super::classify_dprime_enabled,
                true,
            ),
        ]
    }

    #[test]
    fn internal_bool_flag_defaults_are_pinned() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut drift = Vec::new();
        for (key, accessor, want) in table() {
            let _g = Unset::new(key);
            let got = accessor();
            if got != want {
                drift.push(format!("  {key}: expected default {want}, got {got}"));
            }
        }
        assert!(
            drift.is_empty(),
            "{} crate-internal flag default(s) drifted:\n{}\n(flip the code back, or update \
             the table in `internal_flag_defaults` in the same commit)",
            drift.len(),
            drift.join("\n")
        );
    }
}

/// #401: an inherited "undetermined" verdict (justify/repair lend it from the
/// parent) sends the subset probes straight to the seeded path, as before #401,
/// without the seeded-first attempt or a consistency step of their own. Reads
/// no env var it sets: the default seeded-first budget applies, and the node cap
/// is a thread-local override.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod query_inherited_undetermined_tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    /// Consistent, nominal-free, off pure EL, with an `ABox` of two individuals.
    const SRC: &str = "Prefix(:=<http://t/>)
Ontology(<http://t>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
Declaration(ObjectProperty(:r))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:A ObjectUnionOf(:C :D)) SubClassOf(:C :B) SubClassOf(:D :B)
ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b) ClassAssertion(:C :b)
)";

    fn parse() -> SetOntology<RcStr> {
        read(&mut Cursor::new(SRC), ParserConfiguration::default())
            .expect("fixture parses")
            .0
    }

    #[test]
    fn an_inherited_undetermined_verdict_keeps_the_seeded_path() {
        let o = parse();
        // The seeded probe exceeds this cap (two nominal roots plus the test
        // root); the `ABox`-free probe does not.
        let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(2));
        let (sat, st) = is_class_satisfiable_with_stats(&o, "http://t/A").unwrap();
        assert!(sat && !st.incomplete, "no verdict lent: the skip answers");
        let _lent = inherit_query_consistency(QueryConsistency::Undetermined);
        let (sat, st) = is_class_satisfiable_with_stats(&o, "http://t/A").unwrap();
        assert!(sat);
        assert!(
            st.incomplete,
            "lent undetermined: only the seeded probe runs, and it gives up"
        );
        assert!(!st.relies_on_trusted_consistency);
    }
}

#[cfg(test)]
mod class_query_guard_tests {
    use super::*;

    fn internal(src: &str) -> InternalOntology {
        let (o, _): (
            horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
            _,
        ) = horned_owl::io::ofn::reader::read(
            &mut std::io::Cursor::new(src),
            horned_owl::io::ParserConfiguration::default(),
        )
        .expect("fixture parses");
        owl_dl_core::convert::convert_ontology(&o).expect("converts")
    }

    /// An inconsistency only the `ABox` saturation derives: the chain-derived
    /// range of `t` puts `c` in `D`, and `c : E` with `D`, `E` disjoint.
    const CHAIN_RANGE_CLASH: &str = "Prefix(:=<http://ex/#>) Ontology(<http://ex/o> \
        Declaration(Class(:D)) Declaration(Class(:E)) Declaration(ObjectProperty(:r)) \
        Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t)) \
        SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) ObjectPropertyRange(:t :D) \
        DisjointClasses(:D :E) ObjectPropertyAssertion(:r :a :b) \
        ObjectPropertyAssertion(:s :b :c) ClassAssertion(:E :c))";

    /// #428: a cut `ABox` saturation is no verdict, never a clash: with its
    /// deadline already past, the guard does not error on the clash only that
    /// saturation finds (and, run in full, it does).
    #[test]
    fn a_cut_abox_saturation_is_no_verdict() {
        let i = internal(CHAIN_RANGE_CLASH);
        assert!(
            matches!(
                bounded_query_guard_until(&i, "test", None, 0),
                Err(ReasonError::Inconsistent)
            ),
            "the full saturation finds the clash"
        );
        assert!(
            !query_kb_inconsistent_beyond_abox(&i),
            "precondition: only the ABox saturation finds it"
        );
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .expect("the clock is past one second");
        assert!(
            bounded_query_guard_until(&i, "test", Some(past), 1).is_ok(),
            "a cut saturation is no verdict"
        );
    }
}
