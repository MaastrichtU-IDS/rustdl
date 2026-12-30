//! Inferred property hierarchy (issue #44). Structural closure — complete for
//! the fragment the reasoner reasons about (told + equivalent + inverse for
//! object properties, told + equivalent for data). No subsumption probe; the KB's
//! consistency is decided first (#732, #736).
use crate::{
    EarlyAbandonSuppression, InternalOntology, LAST_CONSISTENCY_WEDGE_SAT_TRUSTED,
    LAST_MAIN_CONSISTENCY_SAT_IS_MODEL, MainConsistencyRoute, ReasonError, classify,
    consistency_full_effort_enabled, consistent_el_fastpath_enabled, internal_has_individuals,
    is_consistent_internal_with, lazy_query_consistency_ms, sat_inconsistency_all_surfaces_enabled,
};
use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use std::collections::{BTreeMap, BTreeSet};

/// One property hierarchy (object or data), with the signals of the consistency
/// decision it rests on (#736; the same decision and signals as `property-hierarchy`,
/// #732).
#[derive(Debug, Clone)]
pub struct PropertyClassification {
    equivalent_groups: Vec<Vec<String>>,
    direct_subsumptions: Vec<(String, String)>,
    consistency: ConsistencySignals,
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
    /// #736: the KB's consistency stayed undetermined (the bounded decision of
    /// [`property_hierarchy_consistency_enabled`] gave up within
    /// [`property_hierarchy_consistency_ms`]), so this hierarchy may be that of an
    /// inconsistent KB, where every property pair is entailed. A KB found inconsistent
    /// is an error instead.
    #[must_use]
    pub fn consistency_undetermined(&self) -> bool {
        self.consistency.consistency_undetermined
    }
    /// #736: the KB was taken as consistent on the consistency wedge's model alone, or
    /// on a main-tableau model that rested on a pair block under unencoded role chains
    /// (#712), neither of them proven: what `consistent` reports as
    /// `relies_on_trusted_consistency`. If that model is wrong the KB is inconsistent.
    #[must_use]
    pub fn relies_on_trusted_consistency(&self) -> bool {
        self.consistency.relies_on_trusted_consistency
    }
    /// #736: main-tableau `Sat`s that rested on a pair block in a context with role
    /// chains the #671 encoding did not cover, counted during this call's consistency
    /// decision (#712). The count is process-wide, so a concurrent query's such `Sat`
    /// is counted too (conservative). Nonzero sets
    /// [`Self::relies_on_trusted_consistency`] when the decision was consistent.
    #[must_use]
    pub fn unencoded_chain_block_sats(&self) -> u64 {
        self.consistency.unencoded_chain_block_sats
    }

    /// #739: the three signals above, as one value.
    #[must_use]
    pub fn consistency(&self) -> ConsistencySignals {
        self.consistency
    }
    /// #722 stage 3b: the distinct check-time string-language products the
    /// `RUSTDL_STRING_CHECK_WORK` budget cut during this call's consistency decision. A
    /// cut loses a clash and never invents one, so the KB may be inconsistent (every
    /// property pair entailed) while this hierarchy reads as of a consistent KB. Always 0
    /// on the light route (`RUSTDL_PROPERTY_CONSISTENCY=0`), which runs no string check.
    #[must_use]
    pub fn string_check_incomplete(&self) -> u64 {
        self.consistency.string_check_incomplete
    }
}

/// The signals of the consistency decision a property surface's answer rests on
/// (#736, #739): the property hierarchies, the property disjointness queries and the
/// materialized property assertions and subsumptions. A KB found inconsistent is an
/// error instead.
///
/// `#[non_exhaustive]`: read the fields; it is built only by this crate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ConsistencySignals {
    /// The KB's consistency stayed undetermined (the bounded decision gave up within
    /// [`property_consistency_ms`], or with `RUSTDL_PROPERTY_CONSISTENCY=0` the light
    /// lazy check did), so the answer may be that of an inconsistent KB, where
    /// everything is entailed.
    pub consistency_undetermined: bool,
    /// The KB was taken as consistent on the consistency wedge's model alone, or on a
    /// main-tableau model that rested on a pair block under unencoded role chains
    /// (#712) or may need its data values split by cases (#918), neither of them proven: what `consistent` reports as
    /// `relies_on_trusted_consistency`.
    pub relies_on_trusted_consistency: bool,
    /// Main-tableau `Sat`s that rested on a pair block in a context with role chains the
    /// #671 encoding did not cover, counted during this call's decision (#712). The
    /// count is process-wide, so a concurrent query's such `Sat` is counted too
    /// (conservative).
    pub unencoded_chain_block_sats: u64,
    /// #722 stage 3b: the distinct check-time string-language products the
    /// `RUSTDL_STRING_CHECK_WORK` budget cut during this call's decision (see
    /// [`PropertyClassification::string_check_incomplete`]). A cut loses a clash and never
    /// invents one, so a non-zero count means the KB may be inconsistent. Always 0 on the
    /// light route, which runs no string check.
    pub string_check_incomplete: u64,
    /// SWRL rules were applied. The materialized property assertions close the asserted
    /// ones under the property axioms and do not read the rules, so an assertion that a
    /// rule derives may be missing. Set by those surfaces only.
    pub rule_values_may_be_missing: bool,
}

impl ConsistencySignals {
    /// The light lazy check's signal (`RUSTDL_PROPERTY_CONSISTENCY=0`).
    fn light(undetermined: bool) -> Self {
        Self {
            consistency_undetermined: undetermined,
            ..Self::default()
        }
    }
}

/// Turn a transitive `(sub, sup)` closure into equivalence groups + Hasse edges.
fn from_closure(
    closure: Vec<(String, String)>,
    consistency: ConsistencySignals,
) -> PropertyClassification {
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
        consistency,
    }
}

/// The object property hierarchy, after the same consistency decision as
/// `property-hierarchy` (#736): the cheap query guard, then one bounded decision
/// ([`property_hierarchy_consistency_enabled`]), under the per-query scope (#674). A KB
/// found inconsistent is an error; a give-up or a trusted answer is flagged on the
/// result ([`PropertyClassification::consistency_undetermined`],
/// [`PropertyClassification::relies_on_trusted_consistency`]).
///
/// Each call pays the decision (up to [`property_hierarchy_consistency_ms`], 2 s by
/// default). For both hierarchies, call [`classify_property_hierarchies`], which pays it
/// once.
///
/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_object_property_hierarchy<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyClassification, ReasonError> {
    if light_route() {
        let (pairs, signals) = crate::materialize_subobjectproperty_axioms_reporting(onto)?;
        return Ok(from_closure(pairs, signals));
    }
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let d = decide(onto)?;
    Ok(from_closure(
        crate::property_closure::object_named_pairs(&crate::property_closure::object_edges(onto)),
        d.signals,
    ))
}

/// The data property hierarchy, after the same consistency decision as
/// [`classify_object_property_hierarchy`] (#736), with the same cost: for both
/// hierarchies, call [`classify_property_hierarchies`].
///
/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_data_property_hierarchy<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyClassification, ReasonError> {
    if light_route() {
        let (pairs, signals) = crate::materialize_subdataproperty_axioms_reporting(onto)?;
        return Ok(from_closure(pairs, signals));
    }
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let d = decide(onto)?;
    Ok(from_closure(
        crate::property_closure::data_named_pairs(&crate::property_closure::data_edges(onto)),
        d.signals,
    ))
}

/// #736/#739: with `RUSTDL_PROPERTY_CONSISTENCY=0` or `=report` the property surfaces
/// other than [`classify_property_hierarchies`] keep 0.6's route: the cheap guard, then
/// the light lazy check ([`crate::lazy_inconsistency_check_light`], on a non-empty answer
/// only), with no per-query scope. That check already errs on an `ABox` union, a `∀` or
/// an object count, so `=0` is no weaker than 0.6; its give-up sets
/// [`ConsistencySignals::consistency_undetermined`]. Under `=report` the decision also
/// runs, on its own conversion, and is only traced ([`surface_decision`]), so report
/// mode never changes an answer (Fable's #740 review, F4).
pub(crate) fn light_route() -> bool {
    !property_consistency_enabled()
}

/// #739: the per-query scope a property surface holds (#674), unless it takes the light
/// route, which 0.6 ran without it. Take it before converting the ontology.
pub(crate) fn surface_scope() -> Option<owl_dl_core::nonsimple::PerQueryScope> {
    (!light_route()).then(owl_dl_core::nonsimple::per_query_scope)
}

/// #739: a property surface's consistency decision: its signals, and the guard's `ABox`
/// saturation for a caller that needs its edges.
pub(crate) struct SurfaceDecision {
    pub(crate) signals: ConsistencySignals,
    pub(crate) abox: crate::abox_saturation::SaturationResult,
}

/// #739: a property surface's consistency decision on `internal` (converted from `onto`):
/// the cheap guard, then [`property_hierarchy_consistency`]. `None` on the light route,
/// where the caller runs 0.6's guard and [`surface_signals`] runs the light check; under
/// `=report` the decision then runs on its own conversion of `onto` under the per-query
/// scope, and its verdict is traced as `surface`'s, never acted on.
///
/// # Errors
/// [`ReasonError::Inconsistent`] when the guard or the decision finds a clash.
pub(crate) fn surface_decision<A: ForIRI>(
    onto: &SetOntology<A>,
    internal: &InternalOntology,
    surface: &str,
) -> Result<Option<SurfaceDecision>, ReasonError> {
    if light_route() {
        if property_consistency_report() {
            report_decision(onto, surface);
        }
        return Ok(None);
    }
    decide_converted(internal, surface).map(|d| {
        Some(SurfaceDecision {
            signals: d.signals,
            abox: d.abox,
        })
    })
}

/// `=report` on a property surface: the decision on a separate conversion under the
/// per-query scope (which can change the conversion, so the answer's is left alone),
/// traced on stderr and dropped.
fn report_decision<A: ForIRI>(onto: &SetOntology<A>, surface: &str) {
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let outcome = owl_dl_core::convert::convert_ontology(onto)
        .map_err(ReasonError::from)
        .and_then(|internal| decide_converted(&internal, surface).map(|_| ()));
    if let Err(e) = outcome {
        eprintln!("{surface}: consistency decided (report, not acted on): {e}");
    }
}

/// #739: the signals of a property surface's answer: the decision's, or on the light
/// route 0.6's light lazy check, which runs on a non-empty answer only.
///
/// # Errors
/// [`ReasonError::Inconsistent`] when the light check finds a clash.
pub(crate) fn surface_signals(
    decided: Option<ConsistencySignals>,
    internal: &InternalOntology,
    surface: &str,
    empty: bool,
) -> Result<ConsistencySignals, ReasonError> {
    if let Some(signals) = decided {
        return Ok(signals);
    }
    if empty {
        return Ok(ConsistencySignals::default());
    }
    // #493: a likely-bug stall can come only from the light route's opt-in tail; not
    // reported here (documented in tbox-only-inconsistency-light-route).
    Ok(ConsistencySignals::light(
        crate::lazy_inconsistency_check_light(internal, surface)?.undetermined,
    ))
}

/// A KB the property hierarchies' consistency decision did not find inconsistent.
struct Decided {
    internal: InternalOntology,
    closure: owl_dl_saturation::Subsumers,
    signals: ConsistencySignals,
}

/// [`decide_converted`]'s result: the guard's closure and `ABox` saturation, and the
/// decision's signals.
struct ConvertedDecision {
    closure: owl_dl_saturation::Subsumers,
    abox: crate::abox_saturation::SaturationResult,
    signals: ConsistencySignals,
}

/// #732/#736: the cheap query guard, then [`property_hierarchy_consistency`]. Callers
/// hold [`owl_dl_core::nonsimple::per_query_scope`] across it, so the conversion's
/// analysis retries a state-cap fallback as `consistent`'s does (#674).
fn decide<A: ForIRI>(onto: &SetOntology<A>) -> Result<Decided, ReasonError> {
    let internal = owl_dl_core::convert::convert_ontology(onto)?;
    let ConvertedDecision {
        closure, signals, ..
    } = decide_converted(&internal, "property-hierarchy")?;
    Ok(Decided {
        internal,
        closure,
        signals,
    })
}

/// [`decide`] on a converted ontology, for `surface` (the trace's label).
fn decide_converted(
    internal: &InternalOntology,
    surface: &str,
) -> Result<ConvertedDecision, ReasonError> {
    let abox = crate::abox_saturation::saturate_abox_consistency(internal);
    if abox.clash {
        return Err(ReasonError::Inconsistent);
    }
    let (inconsistent, closure) = crate::query_kb_inconsistent_keeping_closure(internal);
    if inconsistent {
        return Err(ReasonError::Inconsistent);
    }
    let guard_ran = closure.is_some();
    let closure = closure.unwrap_or_else(|| owl_dl_saturation::saturate(internal));
    // #732: the guard misses an inconsistency only the wedge or the main tableau finds.
    let ((verdict, unencoded_chain_block_sats), string_check_incomplete) =
        crate::with_string_check_scope(|| {
            property_hierarchy_consistency(internal, &closure, guard_ran, surface)
        });
    let (consistency_undetermined, relies_on_trusted_consistency) = match verdict {
        Verdict::Inconsistent => return Err(ReasonError::Inconsistent),
        Verdict::Consistent => (false, false),
        Verdict::Trusted => (false, true),
        Verdict::Undetermined => (true, false),
    };
    Ok(ConvertedDecision {
        closure,
        abox,
        signals: ConsistencySignals {
            consistency_undetermined,
            relies_on_trusted_consistency,
            unencoded_chain_block_sats,
            rule_values_may_be_missing: false,
            string_check_incomplete,
        },
    })
}

/// Both property hierarchies and their structural gaps (#389), from ONE
/// conversion, ONE EL saturation and ONE consistency decision: the inconsistency
/// guard's closure also answers the gaps' `empty-property` check. Calling
/// [`classify_object_property_hierarchy`], [`classify_data_property_hierarchy`] and
/// [`crate::property_structural_gaps`] separately converts and saturates three times,
/// and the first two each pay the consistency decision. `object` and `data` carry the
/// same consistency signals as the fields below.
///
/// `#[non_exhaustive]` since 0.7.0 (#736): read its fields; it is built only here.
#[derive(Debug, Clone)]
#[non_exhaustive]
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
    /// #736: as [`PropertyClassification::unencoded_chain_block_sats`].
    pub unencoded_chain_block_sats: u64,
    /// #722 stage 3b: as [`PropertyClassification::string_check_incomplete`].
    pub string_check_incomplete: u64,
}

/// # Errors
/// [`ReasonError::Inconsistent`] / [`ReasonError::Conversion`].
pub fn classify_property_hierarchies<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<PropertyHierarchies, ReasonError> {
    // #736: the per-query scope, as `consistent` holds it (#674), for every caller.
    let _pq = owl_dl_core::nonsimple::per_query_scope();
    let Decided {
        internal,
        closure,
        signals,
    } = decide(onto)?;
    let object = from_closure(
        crate::property_closure::object_named_pairs(&crate::property_closure::object_edges(onto)),
        signals,
    );
    let data = from_closure(
        crate::property_closure::data_named_pairs(&crate::property_closure::data_edges(onto)),
        signals,
    );
    let gaps = crate::property_gaps::gaps_with(onto, &internal, &closure);
    Ok(PropertyHierarchies {
        object,
        data,
        gaps,
        consistency_undetermined: signals.consistency_undetermined,
        relies_on_trusted_consistency: signals.relies_on_trusted_consistency,
        unencoded_chain_block_sats: signals.unencoded_chain_block_sats,
        string_check_incomplete: signals.string_check_incomplete,
    })
}

/// #732/#736/#739 (`RUSTDL_PROPERTY_CONSISTENCY`; `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY` is
/// its #732 name, kept as an alias): whether the property surfaces decide the KB's
/// consistency beyond the cheap query guard: `property-hierarchy` and
/// [`classify_property_hierarchies`], [`classify_object_property_hierarchy`],
/// [`classify_data_property_hierarchy`] (#736), and the property disjointness queries and
/// materialized property assertions and subsumptions (`*_reporting`, #739; Python's
/// `disjoint_*_properties` and `materialize_inferred_*` property functions; the CLI's
/// `disjoint` and `realize --properties`). The guard
/// ([`crate::query_kb_inconsistent_keeping_closure`]) does not see an
/// inconsistency only the wedge or the main tableau finds (a union, a `∀`, an
/// object or data count, a TBox-only clash), and the command then printed the
/// hierarchy of an inconsistent KB with exit 0 and no flag: `ore_ont_16321`, `16372`,
/// `4198` and `7610` (all inconsistent per `HermiT` and Konclude). Under the flag one
/// bounded decision ([`property_hierarchy_consistency`]) runs after the guard: a clash
/// is an error, as on every other surface; a give-up keeps the hierarchy and sets
/// `consistency_undetermined`; a consistency-wedge `Sat` nothing verified is taken as
/// consistent and sets `relies_on_trusted_consistency`, as `consistent` reports it.
///
/// The decision runs on an empty answer too: on an inconsistent KB every pair is
/// entailed, so an empty answer is the same miss (#739).
///
/// **Default ON**; `=0` reverts (the pair to the guard alone, every other property surface
/// to 0.6's light lazy check); `=report` answers as `=0` and also runs the decision,
/// printing its verdict on stderr without acting on it.
#[must_use]
pub fn property_consistency_enabled() -> bool {
    property_consistency_flag().is_none_or(|v| v != "0" && v != "report")
}

/// #739: `RUSTDL_PROPERTY_CONSISTENCY`, or its #732 name
/// `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY` (an alias; the new name wins). A set new name
/// is the only one read, even when empty: `RUSTDL_PROPERTY_CONSISTENCY=` is ON whatever
/// the old name says.
fn property_consistency_flag() -> Option<std::ffi::OsString> {
    std::env::var_os("RUSTDL_PROPERTY_CONSISTENCY")
        .or_else(|| std::env::var_os("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY"))
}

/// #732's name for [`property_consistency_enabled`], kept as an alias.
#[must_use]
pub fn property_hierarchy_consistency_enabled() -> bool {
    property_consistency_enabled()
}

/// `RUSTDL_PROPERTY_CONSISTENCY=report` (or its old name
/// `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY=report`; see [`property_consistency_enabled`]).
#[must_use]
pub fn property_consistency_report() -> bool {
    property_consistency_flag().is_some_and(|v| v == "report")
}

/// #732's name for [`property_consistency_report`], kept as an alias.
#[must_use]
pub fn property_hierarchy_consistency_report() -> bool {
    property_consistency_report()
}

/// #732/#739: the budget of [`property_hierarchy_consistency`], in ms
/// (`RUSTDL_PROPERTY_CONSISTENCY_MS`, or its old name
/// `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`; default [`lazy_query_consistency_ms`],
/// 2000, the budget of the other query surfaces' lazy check; `0` unbounded). Over it the
/// verdict is undetermined: the answer is kept and flagged, never lost.
///
/// When the new name is set it is the only one read: an unparseable value there gives
/// the default, not the old name's value.
#[must_use]
pub fn property_consistency_ms() -> u64 {
    std::env::var("RUSTDL_PROPERTY_CONSISTENCY_MS")
        .or_else(|_| std::env::var("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS"))
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or_else(lazy_query_consistency_ms)
}

/// #732's name for [`property_consistency_ms`], kept as an alias.
#[must_use]
pub fn property_hierarchy_consistency_ms() -> u64 {
    property_consistency_ms()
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

/// The verdict and the #712 count during the decision.
fn property_hierarchy_consistency(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    guard_ran: bool,
    surface: &str,
) -> (Verdict, u64) {
    let report = property_consistency_report();
    if !(property_consistency_enabled() || report) {
        return (Verdict::Consistent, 0);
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
                "{surface}: consistency decided by the closure in {} ms",
                t0.elapsed().as_millis()
            );
        }
        return (Verdict::Consistent, 0);
    }
    let ms = property_consistency_ms();
    let deadline =
        (ms > 0).then(|| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    // The guard ran the `ABox` saturation and, when enabled, the reflexive check, and
    // `closure` is an unbounded saturation of this same `internal`.
    let route = MainConsistencyRoute {
        abox_saturation_done: true,
        wedge_stalled: false,
        reflexive_checked_by_caller: guard_ran,
        bounded_prep: Some(closure.clone()),
        hard_deadline: None,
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
    let chain_block_sats = owl_dl_tableau::unencoded_chain_block_sats().saturating_sub(chain_sats);
    let chain_block = chain_block_sats > 0;
    let verdict = match verdict {
        Ok(Some(false)) => Verdict::Inconsistent,
        Ok(Some(true)) if LAST_CONSISTENCY_WEDGE_SAT_TRUSTED.with(std::cell::Cell::get) => {
            Verdict::Trusted
        }
        Ok(Some(true)) if LAST_MAIN_CONSISTENCY_SAT_IS_MODEL.with(std::cell::Cell::get) => {
            // #918: no engine splits data values by cases.
            if chain_block || crate::consistent_needs_cases(internal) {
                Verdict::Trusted
            } else {
                Verdict::Consistent
            }
        }
        Ok(Some(true) | None) | Err(_) => Verdict::Undetermined,
    };
    if trace {
        eprintln!(
            "{surface}: consistency decided: consistent={} gave_up={} trusted={} in {} ms",
            verdict != Verdict::Inconsistent,
            verdict == Verdict::Undetermined,
            verdict == Verdict::Trusted,
            t0.elapsed().as_millis()
        );
    }
    if report {
        (Verdict::Consistent, chain_block_sats)
    } else {
        (verdict, chain_block_sats)
    }
}
