//! Inferred property hierarchy (issue #44). Structural closure — complete for
//! the fragment the reasoner reasons about (told + equivalent + inverse for
//! object properties, told + equivalent for data). No entailment probe.
use crate::{
    EarlyAbandonSuppression, InternalOntology, LAST_CONSISTENCY_WEDGE_SAT_TRUSTED,
    LAST_MAIN_CONSISTENCY_SAT_IS_MODEL, MainConsistencyRoute, ReasonError, classify,
    consistency_full_effort_enabled, consistent_el_fastpath_enabled, internal_has_individuals,
    is_consistent_internal_with, lazy_query_consistency_ms, sat_inconsistency_all_surfaces_enabled,
};
use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct PropertyClassification {
    equivalent_groups: Vec<Vec<String>>,
    direct_subsumptions: Vec<(String, String)>,
}
impl PropertyClassification {
    #[must_use]
    pub fn equivalent_groups(&self) -> &[Vec<String>] {
        &self.equivalent_groups
    }
    #[must_use]
    pub fn direct_subsumptions(&self) -> &[(String, String)] {
        &self.direct_subsumptions
    }
}

/// Turn a transitive `(sub, sup)` closure into equivalence groups + Hasse edges.
fn from_closure(closure: Vec<(String, String)>) -> PropertyClassification {
    let sub_of: BTreeSet<(String, String)> = closure.into_iter().collect();
    // Equivalence: a≡b iff (a,b) and (b,a) both present.
    let mut nodes: BTreeSet<String> = BTreeSet::new();
    for (a, b) in &sub_of {
        nodes.insert(a.clone());
        nodes.insert(b.clone());
    }
    // Group by mutual reachability.
    let mut group_of: BTreeMap<String, usize> = BTreeMap::new();
    let mut groups: Vec<Vec<String>> = Vec::new();
    for n in &nodes {
        if group_of.contains_key(n) {
            continue;
        }
        let mut grp = vec![n.clone()];
        for m in &nodes {
            if m != n
                && sub_of.contains(&(n.clone(), m.clone()))
                && sub_of.contains(&(m.clone(), n.clone()))
            {
                grp.push(m.clone());
            }
        }
        grp.sort();
        grp.dedup();
        let idx = groups.len();
        for g in &grp {
            group_of.insert(g.clone(), idx);
        }
        groups.push(grp);
    }
    // Representative = lexicographically smallest member.
    let rep = |g: usize| groups[g][0].clone();
    // Direct subsumption between DISTINCT groups: rep_a ⊑ rep_b with no rep_c strictly between.
    let mut strict: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (a, b) in &sub_of {
        let (ga, gb) = (group_of[a], group_of[b]);
        if ga != gb {
            strict.insert((ga, gb));
        }
    }
    let mut direct: Vec<(String, String)> = Vec::new();
    for &(ga, gb) in &strict {
        let redundant = strict
            .iter()
            .any(|&(gx, gy)| gx == ga && gy != gb && strict.contains(&(gy, gb)));
        if !redundant {
            direct.push((rep(ga), rep(gb)));
        }
    }
    direct.sort();
    direct.dedup();
    let mut equivalent_groups: Vec<Vec<String>> =
        groups.into_iter().filter(|g| g.len() > 1).collect();
    equivalent_groups.sort();
    PropertyClassification {
        equivalent_groups,
        direct_subsumptions: direct,
    }
}

/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_object_property_hierarchy<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyClassification, ReasonError> {
    Ok(from_closure(crate::materialize_subobjectproperty_axioms(
        onto,
    )?))
}

/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_data_property_hierarchy<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyClassification, ReasonError> {
    Ok(from_closure(crate::materialize_subdataproperty_axioms(
        onto,
    )?))
}

/// Both property hierarchies and their structural gaps (#389), from ONE
/// conversion and ONE EL saturation: the inconsistency guard's closure also
/// answers the gaps' `empty-property` check. Calling
/// [`classify_object_property_hierarchy`], [`classify_data_property_hierarchy`] and
/// [`crate::property_structural_gaps`] separately converts and saturates three times.
#[derive(Debug, Clone)]
pub struct PropertyHierarchies {
    pub object: PropertyClassification,
    pub data: PropertyClassification,
    pub gaps: crate::PropertyStructuralGaps,
    /// #732: the KB's consistency stayed undetermined (the bounded decision of
    /// [`crate::property_hierarchy_consistency_enabled`] gave up), so this hierarchy
    /// may be that of an inconsistent KB, where every property pair is entailed. A KB
    /// found inconsistent is an error instead.
    pub consistency_undetermined: bool,
    /// #732: the KB was taken as consistent on the consistency wedge's model alone,
    /// which is not proven complete (what `consistent` reports as
    /// `relies_on_trusted_consistency`). If that model is wrong the KB is inconsistent.
    pub relies_on_trusted_consistency: bool,
}

/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_property_hierarchies<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyHierarchies, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    if crate::abox_saturation::saturate_abox_consistency(&internal).clash {
        return Err(ReasonError::Inconsistent);
    }
    let (inconsistent, closure) = crate::query_kb_inconsistent_keeping_closure(&internal);
    if inconsistent {
        return Err(ReasonError::Inconsistent);
    }
    let guard_ran = closure.is_some();
    let closure = closure.unwrap_or_else(|| owl_dl_saturation::saturate(&internal));
    // #732: the guard misses an inconsistency only the wedge or the main tableau finds.
    let (consistency_undetermined, relies_on_trusted_consistency) =
        match property_hierarchy_consistency(&internal, &closure, guard_ran) {
            Verdict::Inconsistent => return Err(ReasonError::Inconsistent),
            Verdict::Consistent => (false, false),
            Verdict::Trusted => (false, true),
            Verdict::Undetermined => (true, false),
        };
    let object = from_closure(crate::property_closure::object_named_pairs(
        &crate::property_closure::object_edges(onto),
    ));
    let data = from_closure(crate::property_closure::data_named_pairs(
        &crate::property_closure::data_edges(onto),
    ));
    let gaps = crate::property_gaps::gaps_with(onto, &internal, &closure);
    Ok(PropertyHierarchies {
        object,
        data,
        gaps,
        consistency_undetermined,
        relies_on_trusted_consistency,
    })
}

/// #732: whether `property-hierarchy` (and the Python `*_property_hierarchy`
/// functions) decide the KB's consistency beyond the cheap query guard
/// ([`crate::query_kb_inconsistent_keeping_closure`]). That guard does not see an
/// inconsistency only the wedge or the main tableau finds (a union, a `∀`, an
/// object or data count, a TBox-only clash), and the command then printed the
/// hierarchy of an inconsistent KB with exit 0 and no flag: `ore_ont_16321`, `16372`,
/// `4198` and `7610` (all inconsistent per `HermiT` and Konclude). Under the flag one
/// bounded decision ([`property_hierarchy_consistency`]) runs after the guard: a clash
/// is an error, as on every other surface; a give-up keeps the hierarchy and sets
/// `consistency_undetermined`; a consistency-wedge `Sat` nothing verified is taken as
/// consistent and sets `relies_on_trusted_consistency`, as `consistent` reports it.
///
/// **Default ON**; `=0` reverts; `=report` runs the decision and prints its verdict on
/// stderr without acting on it.
#[must_use]
pub fn property_hierarchy_consistency_enabled() -> bool {
    std::env::var_os("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY")
        .is_none_or(|v| v != "0" && v != "report")
}

/// `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY=report` (see
/// [`property_hierarchy_consistency_enabled`]).
#[must_use]
pub fn property_hierarchy_consistency_report() -> bool {
    std::env::var_os("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY").is_some_and(|v| v == "report")
}

/// #732: the budget of [`property_hierarchy_consistency`], in ms
/// (`RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`; default
/// [`lazy_query_consistency_ms`], 2000, the budget of the other property surfaces'
/// lazy check; `0` unbounded). Over it the verdict is undetermined: the hierarchy is
/// kept and flagged, never lost.
#[must_use]
pub fn property_hierarchy_consistency_ms() -> u64 {
    std::env::var("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(lazy_query_consistency_ms)
}

/// #732: decide the KB's consistency for `property-hierarchy` after the cheap guard,
/// reusing its complete closure (see [`property_hierarchy_consistency_enabled`]).
/// [`Verdict::Consistent`] also covers "not checked" (flag off, report mode);
/// [`Verdict::Undetermined`] is no verdict within [`property_hierarchy_consistency_ms`].
///
/// One [`is_consistent_internal_with`] under full effort, as `consistent` decides it:
/// the `ABox`-seeded wedge, #344's verify of a `Sat` on a data-counting KB, and the
/// main tableau (with no individual, the bounded tail). A main-tableau `Sat` that is
/// not a model outside the #664 regime decides nothing (as in classify's #661 arm).
/// With no individual on a gate-admitted input the guard's closure is already the
/// verdict ([`consistent_from_el_saturator`]'s case): `consistent` here, with no second
/// saturation, which a short deadline could cut into a spurious give-up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    Inconsistent,
    Consistent,
    /// Consistent on a consistency-wedge `Sat` nothing verified, or on a main-tableau model
    /// that rested on a pair block under unencoded role chains (#712), as `consistent`
    /// trusts both.
    Trusted,
    Undetermined,
}

fn property_hierarchy_consistency(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    guard_ran: bool,
) -> Verdict {
    let report = property_hierarchy_consistency_report();
    if !(property_hierarchy_consistency_enabled() || report) {
        return Verdict::Consistent;
    }
    let trace = report || std::env::var_os("RUSTDL_TRACE").is_some();
    let t0 = std::time::Instant::now();
    if guard_ran
        && consistent_el_fastpath_enabled()
        && sat_inconsistency_all_surfaces_enabled()
        && !internal_has_individuals(internal)
        && classify::saturation_fast_path_admits(internal)
    {
        if trace {
            eprintln!(
                "property-hierarchy: consistency decided by the closure in {} ms",
                t0.elapsed().as_millis()
            );
        }
        return Verdict::Consistent;
    }
    let ms = property_hierarchy_consistency_ms();
    let deadline =
        (ms > 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    // The guard ran the `ABox` saturation and, when enabled, the reflexive check, and
    // `closure` is an unbounded saturation of this same `internal`.
    let route = MainConsistencyRoute {
        abox_saturation_done: true,
        wedge_stalled: false,
        reflexive_checked_by_caller: guard_ran,
        bounded_prep: Some(closure.clone()),
    };
    // #712, as `consistent` applies it: a main-tableau model that rested on a pair block
    // in a context with unencoded role chains is not a proven model, so it is trusted. The
    // count is process-wide, so a concurrent query's such `Sat` flags this one too
    // (conservative).
    let chain_sats = owl_dl_tableau::unencoded_chain_block_sats();
    let verdict = {
        let _full = consistency_full_effort_enabled().then(EarlyAbandonSuppression::new);
        is_consistent_internal_with(internal.clone(), deadline, route)
    };
    let chain_block = owl_dl_tableau::unencoded_chain_block_sats() > chain_sats;
    let verdict = match verdict {
        Ok(Some(false)) => Verdict::Inconsistent,
        Ok(Some(true)) if LAST_CONSISTENCY_WEDGE_SAT_TRUSTED.with(std::cell::Cell::get) => {
            Verdict::Trusted
        }
        Ok(Some(true)) if LAST_MAIN_CONSISTENCY_SAT_IS_MODEL.with(std::cell::Cell::get) => {
            if chain_block {
                Verdict::Trusted
            } else {
                Verdict::Consistent
            }
        }
        Ok(Some(true) | None) | Err(_) => Verdict::Undetermined,
    };
    if trace {
        eprintln!(
            "property-hierarchy: consistency decided: consistent={} gave_up={} trusted={} \
             in {} ms",
            verdict != Verdict::Inconsistent,
            verdict == Verdict::Undetermined,
            verdict == Verdict::Trusted,
            t0.elapsed().as_millis()
        );
    }
    if report { Verdict::Consistent } else { verdict }
}
