//! Individual-level reasoning: instance checks and realization.
//!
//! All three entry points reduce to satisfiability via the standard
//! nominal trick: `KB ⊨ C(a)` iff `{a} ⊓ ¬C` is unsatisfiable in the
//! KB. The test concept seeds a fresh root node carrying both
//! `Nominal(a)` (which the tableau's nominal-assignment rule will
//! merge with the canonical witness for `a`) and `¬C`.
//!
//! Realization computes, for each declared individual, the *most
//! specific* named classes it must belong to in every model. Naive
//! implementation: for every (individual, class) pair, run an
//! instance check; then prune any class that has a strict subclass
//! also in the type set. Phase 6's saturation engine accelerates
//! the dense per-pair loop.

use std::collections::{HashMap, HashSet};

use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use rayon::prelude::*;

use owl_dl_core::convert::convert_ontology;
use owl_dl_core::{
    Axiom, ClassId, ConceptExpr, ConceptId, ConceptPool, IndividualId, InternalOntology,
};
use owl_dl_saturation::{Subsumers, saturate, saturate_for_realize};

use crate::PreparedOntology;
use crate::ReasonError;
use crate::classify::{
    classify_saturation_only_internal, classify_top_down_internal_capturing, is_pure_el,
    saturator_complete_fragment, tbox_only_saturator_eligible,
};
use crate::second_try::{PrecheckCut, Started, second_try};

/// `(entailed_types, hasse_leaves)` for one individual — returned
/// by the parallel realisation worker so the outer loop can stitch
/// the maps together.
type IndivResult = (Vec<String>, Vec<String>);

/// Same as [`IndivResult`] plus that individual's probe cuts ([`RowCuts`]): the input
/// to `Realization::incomplete`, `no_verdict` and `depth_capped`.
type IndivResultReporting = (Vec<String>, Vec<String>, RowCuts);

/// The cut signals of one individual's instance probes, and (folded with
/// [`RowCuts::merge`]) of a whole realization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
struct RowCuts {
    /// Some probe was cut (deadline, node cap or depth limit) rather than refuted.
    cut: bool,
    /// #493: some cut was the likely-bug `NoVerdict`.
    no_verdict: bool,
    /// #510: some cut was the decision-depth limit ([`InstanceProbe::depth_capped`]).
    depth_capped: bool,
}

impl RowCuts {
    /// Record one probe of this row.
    fn record(&mut self, probe: InstanceProbe) {
        self.cut |= probe.cut;
        self.no_verdict |= probe.no_verdict;
        self.depth_capped |= probe.depth_capped;
    }

    /// Fold one individual's row into the realization's signals. `no_verdict` counts
    /// every row, anonymous individuals' too: it is a bug signal, not a row (#493).
    /// `cut` and `depth_capped` count only the named rows, the ones published, so a
    /// realization's `depth_capped` implies its `incomplete` (#510), as a probe's does.
    fn merge(&mut self, row: Self, anonymous: bool) {
        self.no_verdict |= row.no_verdict;
        if !anonymous {
            self.cut |= row.cut;
            self.depth_capped |= row.depth_capped;
        }
    }
}

/// Default per-pair tableau probe deadline (milliseconds) used by the
/// `{a} ⊓ ¬C` instance-check reduction when `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`
/// is unset. Restores (with a sane out-of-the-box bound rather than an
/// opt-in one) the caller-side realize bound removed in 0.3.18: off the
/// saturation fast path, a defined-class + property-domain + nominal input
/// (issue #35 v4) can make a single pair's disjunctive search explode the
/// completion graph and never return. 750ms keeps the issue-#35-v4
/// reproducer's total realize wall to a couple of seconds while staying
/// generous enough not to prematurely cut ordinary pairs (measured: at
/// 500ms wall was ~0.5s; at 750ms wall was still sub-second; both were
/// tried against the reproducer — see `docs/superpowers/sdd/task-B-report.md`).
/// Set `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` to opt out (unbounded).
const DEFAULT_REALIZE_PAIR_TIMEOUT_MS: u64 = 750;

/// Default bounded deadline (milliseconds) for the ONE-OFF pseudo-model
/// witness build `realize_tableau_internal` performs when
/// [`pseudo_model_enabled`] is on, used when `RUSTDL_PSEUDO_MODEL_WITNESS_MS`
/// is unset. Deliberately bounded (never `None`/unbounded) — the witness is a
/// single extra wedge run per `realize` call, not per pair, but an unbounded
/// deadline on an off-fragment `ABox` reintroduces exactly the long-run risk
/// the #35-v4 per-pair timeout was built to bound.
///
/// Since #430 this budget governs only the fallback build: realize first takes the
/// model classify's inconsistency pre-check built
/// ([`crate::realize_witness_from_precheck_enabled`]) and builds its own only when
/// there is none. `=0` therefore means "no fallback witness", not "no witness".
const DEFAULT_PSEUDO_MODEL_WITNESS_MS: u64 = 1000;

/// Is the pseudo-model realize shortcut enabled?
///
/// When on, `realize_tableau_internal` computes one `ABox` witness model
/// (via [`crate::PreparedOntology::realize_base_model_types`]) ONCE per
/// `realize` call, under a bounded deadline
/// (`RUSTDL_PSEUDO_MODEL_WITNESS_MS`, default
/// [`DEFAULT_PSEUDO_MODEL_WITNESS_MS`]), and threads each individual's
/// witness type set into [`instance_check_reporting`] as a subtractive
/// prune: `class ∉ witness_types(individual) ⇒ Ok(false)`, skipping the
/// per-pair `{a} ⊓ ¬C` tableau probe entirely. The prune only ever returns
/// `Ok(false)` and only fires AFTER the told-closure `Ok(true)` fast path, so
/// it is verdict-identical to the flag being off (completeness-preserving) —
/// see the module's soundness note at the shortcut's call site.
///
/// **Default ON (Task 4, 2026-07-26 — assessment passed).** A custom
/// nominal-`ABox` fixture (`ObjectOneOf` + `ObjectPropertyDomain` + a defined
/// class + `DisjointClasses` + assertions,
/// `tests/fixtures/pseudo_model/nominal_abox.ofn`) and a 40-decoy-class scaled
/// variant (`nominal_abox_scaled.ofn`) both showed: (1) `realize --json`
/// byte-identical ON vs OFF (completeness-preserving); (2) the prune fires and
/// wins (5.45ms → 3.44ms median of 9, 1.59× on the scaled fixture — real
/// MIE-scale wins are PR #23's 110–630×); (3) a `HermiT` oracle
/// (`robot reason --reasoner hermit --axiom-generators ClassAssertion
/// --include-indirect true`, output committed as
/// `tests/fixtures/pseudo_model/nominal_abox-hermit.ofn`) matched rustdl ON on
/// every named type, FP=0 (the only diff was `owl:Thing`, which rustdl
/// conventionally omits — not a miss). See
/// `docs/2026-07-26-pseudo-model-assessment.md`. The ORE-tier
/// verdict-identity bake-off could not run in-sandbox (corpus fetch is
/// macOS-broken there) and remains the recommended CI/Linux confirmation;
/// default-ON additionally rests on the shortcut being sound by construction
/// (subtractive-only prune — an entailed type is in every model, hence in the
/// witness, hence never pruned) and on the same direction as the shipped
/// default-ON Phase-7 label heuristic.
///
/// # THAT SOUNDNESS-BY-CONSTRUCTION ARGUMENT IS FALSIFIED (2026-08-18)
///
/// The argument needs the witness to BE a model of the KB. It is not, on
/// inverse-functional `ABox`es — the witness applies FUNCTIONAL merges but not
/// INVERSE-functional ones, so an entailed type can be absent from it and therefore
/// pruned.
///
/// Reproducer (`tests/fixtures/realize_derived_same/inverse-functional.ofn`):
/// `InverseFunctional(r)`, `r(x,z)`, `r(y,z)` ⊨ `x = y`, with `x : A` and `y : B`.
///
/// | | result |
/// |---|---|
/// | `RUSTDL_PSEUDO_MODEL=1` (default) | `x : A`, `y : B` — **entailed types PRUNED** |
/// | `RUSTDL_PSEUDO_MODEL=0` | `x : A, B` and `y : A, B` — correct |
/// | `rustdl justify … instance x B` | proves it, 4-axiom minimal justification |
///
/// So the engine derives the entailment; this prune discards it. The FUNCTIONAL
/// analogue (`Functional(r)`, `r(x,y)`, `r(x,z)` ⊨ `y = z`) is CORRECT at the default,
/// which is what localises the gap to inverse-functional merging in the witness build.
///
/// **Direction of harm:** subtractive, so FP=0 is intact — this costs entailments, not
/// soundness. But the "sound by construction" clause above is the stated basis for
/// shipping this default-ON *without* the ORE verdict-identity bake-off that the same
/// paragraph calls "the recommended CI/Linux confirmation". That basis does not hold in
/// general, so the bake-off is now load-bearing rather than optional.
///
/// **Fix belongs in the witness build**, not here: the `ABox`-seeded wedge consistency
/// completion must apply inverse-functional merges, as it already does functional ones.
/// Until then `RUSTDL_PSEUDO_MODEL=0` is the workaround. Pinned by
/// `pseudo_model_prunes_entailed_type` in
/// `crates/owl-dl-reasoner/tests/realize_derived_same.rs`;
/// `docs/known-limitations/realize-drops-derived-individual-equality.md` carries the
/// full record.
///
/// **Coupling to [`crate::PreparedOntology::realize_base_model_types`]:** it
/// returns `None` whenever the `ABox`-seeded wedge consistency cache is
/// unavailable — i.e. when `RUSTDL_WEDGE_CONSISTENCY=0`, or the input has no
/// `ABox` at all. So this shortcut (on by default, or explicitly
/// `RUSTDL_PSEUDO_MODEL=1`) combined with either of those silently no-ops:
/// every pair falls through to the normal per-pair probe, which is safe (a
/// missing witness can only skip the prune, never change a verdict) but means
/// the flag has no effect in that configuration. Set `RUSTDL_PSEUDO_MODEL=0`
/// to revert to the pre-Task-3 per-pair-only behaviour.
fn pseudo_model_enabled() -> bool {
    std::env::var_os("RUSTDL_PSEUDO_MODEL").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Reads `RUSTDL_PSEUDO_MODEL_WITNESS_MS`, returning the bounded deadline to
/// use for the one-off pseudo-model witness build. Unset or unparsable ⟹
/// [`DEFAULT_PSEUDO_MODEL_WITNESS_MS`]. Note that (unlike
/// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`, where `0` means unbounded) `0` here yields
/// an immediate deadline ⟹ the witness build `Stalled`s ⟹ no witness ⟹ the
/// shortcut safely no-ops for that call; there is no "unbounded witness" option.
fn pseudo_model_witness_deadline_from_env() -> std::time::Instant {
    let ms = std::env::var("RUSTDL_PSEUDO_MODEL_WITNESS_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(DEFAULT_PSEUDO_MODEL_WITNESS_MS);
    std::time::Instant::now() + std::time::Duration::from_millis(ms)
}

/// Reads `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`, returning the per-pair deadline
/// in milliseconds to apply. Unset ⟹ [`DEFAULT_REALIZE_PAIR_TIMEOUT_MS`];
/// set to a positive integer ⟹ that value; set to `0` ⟹ `None` (explicit
/// opt-out — unbounded).
fn realize_pair_timeout_ms_from_env() -> Option<u64> {
    match std::env::var("RUSTDL_REALIZE_PAIR_TIMEOUT_MS") {
        Ok(v) => match v.parse::<u64>() {
            Ok(0) => None,
            Ok(ms) => Some(ms),
            Err(_) => Some(DEFAULT_REALIZE_PAIR_TIMEOUT_MS),
        },
        Err(_) => Some(DEFAULT_REALIZE_PAIR_TIMEOUT_MS),
    }
}

/// Decide whether `KB ⊨ class_iri(individual_iri)`. Returns `true`
/// iff `individual_iri` is provably an instance of `class_iri` in
/// every model of `ontology`.
///
/// Reduction: build the test concept `{individual_iri} ⊓ ¬class_iri`
/// and run satisfiability — instance-of holds iff *unsatisfiable*.
///
/// # Errors
///
/// See [`ReasonError`]. Unknown class or individual IRI surfaces as
/// [`ReasonError::UnknownClass`] (we reuse the same variant — a
/// dedicated `UnknownIndividual` would be a nice follow-up but
/// isn't load-bearing yet).
pub fn is_instance_of<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
    individual_iri: &str,
) -> Result<bool, ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_instance_of_internal(&internal, class_iri, individual_iri)
}

/// What a positive or negative instance answer leaves open, returned beside it by
/// [`is_instance_of_reporting`] and [`instances_of_reporting`].
// `struct_excessive_bools`: each bool is an independent signal a caller reads.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct InstanceFlags {
    /// A probe was CUT (#73): a "not an instance" may be a give-up, and an
    /// `instances` set may be missing members. The members present are sound.
    pub incomplete: bool,
    /// #369: a probe answered positively, and the KB's consistency stayed
    /// undetermined (the consistency wedge stalled or was cut; the main-tableau
    /// tail, `RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL`, is off by default). On an
    /// inconsistent KB every membership holds vacuously, so the positive answer
    /// is then not known to be more than that. Separate from `incomplete`: nothing
    /// in the answer was cut. A KB found inconsistent is
    /// `Err(ReasonError::Inconsistent)` instead.
    pub consistency_undetermined: bool,
    /// #613: with `consistency_undetermined`, the lazy check took the KB as consistent
    /// on the weaker tier's wedge `Sat` (the clause set without #600's
    /// complex-disjointness fallback) because the full tier was cut or skipped.
    pub complex_disjoint_unverified: bool,
    /// #493: a probe ended in `NoVerdict` as an internal limit, likely a reasoner bug
    /// (#449): a probe with no deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`), or one
    /// whose saturation stalled (#475). The probe took the sound default ("not an
    /// instance"), so `incomplete` is set too. A plain depth cut, deadline or node cap
    /// does not set it. Not covered: the #369 lazy consistency check.
    pub no_verdict: bool,
    /// #510: a cut probe hit the tableau's decision-depth limit, directly or through
    /// early abandon (#288's `last_probe_depth_capped`), rather than a deadline or the
    /// node cap. A larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not recover
    /// such a cut: the bounded probe searches to `MAX_SEARCH_DEPTH` whatever its budget.
    /// The deadline-free probe (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`) searches much deeper.
    /// Never set together with `no_verdict` on the same probe (as in classify's
    /// `record_cut_probe`): the deadline-free probe's own depth limit is #462's signal.
    /// Report-only: implies `incomplete`, changes no answer. On `instances` it is OR-ed
    /// over every individual's probe, anonymous individuals' too (as `incomplete` is
    /// there); [`Realization::depth_capped`] counts named individuals only.
    ///
    /// On the single query, a depth cut is retried on the deep path when
    /// `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` allows ([`Self::depth_fallback`]). This flag
    /// then reports the retry: it stays set only if the retry did not run.
    pub depth_capped: bool,
    /// #510 (C): a cut probe hit the decision-depth limit at least once, and then a
    /// deadline or the node cap ended it (`depth_capped` is the case where the limit
    /// itself ended it). This is what a depth-bound probe reports when early abandon
    /// is off (`RUSTDL_TABLEAU_EARLY_ABANDON=0`) or when the deadline comes before
    /// early abandon's 32nd hit, as on a loaded host. Both a larger budget and the
    /// deadline-free probe (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`) may recover the cut.
    /// Never set together with `depth_capped` or `no_verdict` on the same probe.
    /// It implies `incomplete`. On the single query (`instance`, `is_instance_of*`) it
    /// also triggers #510 (2b)'s deep retry, as `depth_capped` does (unless
    /// `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS=0`); elsewhere it is report-only. On
    /// `instances` it is OR-ed over every individual's probe, as `depth_capped` is, so a
    /// list can carry both. Not yet on `realize`, `instances-expr`, `justify` or `repair`
    /// (#510 C2).
    pub depth_cap_hit: bool,
    /// #510: what the single query's deep retry after a depth cut did
    /// ([`crate::instance_depth_fallback_ms`]). `NotRun` on every other path, and
    /// always on `instances`, which never retries.
    pub depth_fallback: InstanceDepthFallback,
    /// #722 stage 3b: the distinct check-time string-language products the work budget
    /// (`RUSTDL_STRING_CHECK_WORK`) cut. A cut loses a clash and never invents one, so a
    /// "not an instance" may be a miss. Not `incomplete` (#574).
    pub string_check_incomplete: u64,
    /// #674: main-tableau `Sat`s this query added to the process-global
    /// [`crate::unencoded_chain_block_sats`] (#712): models that rested on a pair block in a
    /// context whose role chains the #671 encoding did not cover, so a "not an instance" may
    /// be a miss. Set by [`is_instance_of_reporting_internal`] and
    /// [`instances_of_reporting_internal`] (so by their public `_reporting` forms and
    /// `class_expression_instances`) as a delta of the global counter around the call (a query
    /// running concurrently on another thread can add to it: an over-report). The other
    /// functions returning `InstanceFlags` (the saturation-only and justification paths) leave
    /// it 0, which there means "not measured".
    pub unencoded_chain_block_sats: u64,
}

/// #510: the single instance query's deep retry after a decision-depth cut
/// ([`crate::instance_depth_fallback_ms`], [`InstanceFlags::depth_fallback`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InstanceDepthFallback {
    /// No retry: the bounded probe was neither depth-capped nor cut after a depth-cap
    /// hit (`depth_cap_hit`), the retry is off
    /// (`RUSTDL_INSTANCE_DEPTH_FALLBACK_MS=0`), or the caller never retries.
    #[default]
    NotRun,
    /// The retry reached a verdict, which is the answer (`incomplete` is clear).
    Decided,
    /// The retry was cut too, by its budget or the node cap (or, with
    /// [`InstanceFlags::no_verdict`] set, by #462's likely-bug limit). The answer is
    /// the sound "not an instance" with `incomplete` set; a larger
    /// `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` or node cap may recover it.
    Cut,
}

/// #510: whether an instance query may retry a depth-capped probe on the deep path.
/// Only the single query does; justify's oracle calls it once per `QuickXplain` step,
/// so a retry there would multiply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DepthFallback {
    /// The single query (`instance`, the public `is_instance_of*` API, Python).
    On,
    /// justify's instance oracle.
    Off,
}

/// [`is_instance_of`] plus its [`InstanceFlags`] (#73, #369).
///
/// A bare [`is_instance_of`] returning `false` cannot be distinguished from a
/// probe that was CUT, so a slow query silently becomes a negative answer. See
/// [`is_instance_of_reporting_internal`] for what the flag does and does not
/// claim.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_instance_of_reporting<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
    individual_iri: &str,
) -> Result<(bool, InstanceFlags), ReasonError> {
    let internal = convert_ontology(ontology)?;
    let (r, sci) = crate::with_string_check_scope(|| {
        is_instance_of_reporting_internal(&internal, class_iri, individual_iri)
    });
    r.map(|(holds, flags)| {
        let flags = InstanceFlags {
            string_check_incomplete: sci,
            ..flags
        };
        (holds, flags)
    })
}

/// Internal entry point.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_instance_of_internal(
    internal: &InternalOntology,
    class_iri: &str,
    individual_iri: &str,
) -> Result<bool, ReasonError> {
    // #493: this API has no flag channel, so a likely-bug `NoVerdict` stays the error
    // it always was for a deadline-free probe (the reporting variant returns it as
    // `InstanceFlags::no_verdict` instead).
    match is_instance_of_reporting_internal(internal, class_iri, individual_iri)? {
        (false, flags) if flags.no_verdict => Err(ReasonError::NoVerdict),
        (is_inst, _) => Ok(is_inst),
    }
}

/// #427: the instance queries' class argument. A named class is its id. For a
/// built-in (`owl:Thing` / `owl:Nothing`) the caller re-runs itself on a copy of
/// the ontology extended with a fresh `Q ≡ ⊤` / `Q ≡ ⊥` ([`crate::add_builtin_probe`],
/// a conservative extension), querying `Q` as an ordinary named class.
///
/// Going through the ordinary path, not a structural answer, is deliberate. `a : ⊤`
/// holds in every ontology, so answering it is never vacuous; but on an
/// inconsistent ontology EVERY instance query errors [`ReasonError::Inconsistent`]
/// (#313, and #419 for a tableau-only inconsistency), and callers rely on that
/// contract to learn that the ontology is broken. `⊤` must not be the one
/// exception, so it pays for the same inconsistency guards as any other class.
/// `a : ⊥` holds only vacuously, so it needs those guards anyway.
enum InstanceClass {
    Named(owl_dl_core::ClassId),
    Probed(Box<InternalOntology>, &'static str),
}

fn resolve_instance_class(
    internal: &InternalOntology,
    class_iri: &str,
) -> Result<InstanceClass, ReasonError> {
    match crate::resolve_query_class(&internal.vocabulary, class_iri)? {
        crate::QueryClass::Named(id) => Ok(InstanceClass::Named(id)),
        builtin => {
            let mut probed = internal.clone();
            let probe = crate::add_builtin_probe(&mut probed, builtin == crate::QueryClass::Top)?;
            Ok(InstanceClass::Probed(Box::new(probed), probe))
        }
    }
}

/// Truncation-reporting form of [`is_instance_of`] (#73). Returns
/// `(is_instance, flags)`; see [`InstanceFlags`].
///
/// `incomplete == true` means the probe was CUT — a deadline expiry, a
/// `RUSTDL_MAX_NODES` trip or a depth bail — rather than refuted. Without it a
/// caller cannot distinguish "not an instance" from "gave up", and a slow query
/// silently becomes a negative answer.
///
/// Note `(true, true)` is possible and is still a sound positive: the membership
/// was proved even though some other part of the check was cut. Only a `false`
/// answer is called into question by the flag, which is why this returns a pair
/// rather than an `Option<bool>` — collapsing them would discard a verdict that
/// is known good.
///
/// The value has always been computed one call down in `instance_check_reporting`;
/// [`is_instance_of`] simply discarded it.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_instance_of_reporting_internal(
    internal: &InternalOntology,
    class_iri: &str,
    individual_iri: &str,
) -> Result<(bool, InstanceFlags), ReasonError> {
    let (r, n) = crate::with_chain_block_delta(|| {
        is_instance_of_reporting_internal_unwrapped(internal, class_iri, individual_iri)
    });
    r.map(|(v, flags)| {
        (
            v,
            InstanceFlags {
                unencoded_chain_block_sats: n,
                ..flags
            },
        )
    })
}

fn is_instance_of_reporting_internal_unwrapped(
    internal: &InternalOntology,
    class_iri: &str,
    individual_iri: &str,
) -> Result<(bool, InstanceFlags), ReasonError> {
    instance_reporting(internal, class_iri, individual_iri, DepthFallback::On)
}

/// #510: [`is_instance_of_reporting`] without the deep retry after a depth cut, for
/// justify's instance oracle, which calls it once per `QuickXplain` step.
pub(crate) fn is_instance_of_reporting_no_depth_fallback<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
    individual_iri: &str,
) -> Result<(bool, InstanceFlags), ReasonError> {
    let internal = convert_ontology(ontology)?;
    instance_reporting(&internal, class_iri, individual_iri, DepthFallback::Off)
}

/// The single instance query, with or without #510's deep retry ([`DepthFallback`]).
fn instance_reporting(
    internal: &InternalOntology,
    class_iri: &str,
    individual_iri: &str,
    fallback: DepthFallback,
) -> Result<(bool, InstanceFlags), ReasonError> {
    let class_id = match resolve_instance_class(internal, class_iri)? {
        InstanceClass::Named(id) => id,
        InstanceClass::Probed(probed, probe) => {
            return instance_reporting(&probed, probe, individual_iri, fallback);
        }
    };
    let individual_id = internal
        .vocabulary
        .individual_id(individual_iri)
        .ok_or_else(|| ReasonError::UnknownIndividual(individual_iri.to_owned()))?;
    // Fast path: on the saturator-complete fragment answer completely via
    // saturation — `a : C` iff `C` subsumes `a`'s nominal class. Avoids the
    // `{a} ⊓ ¬C` tableau probe that explodes on issue-#35-style inputs.
    if realize_saturation_eligible(internal) {
        // Complete and terminating on this fragment, with no tableau probe, so
        // nothing can be cut: `incomplete` is false by construction here.
        let (subsumers, nominal_by_ind) = saturate_for_realize(internal);
        // #313: on an inconsistent KB error like `realize`, not answer per pair.
        if instance_query_inconsistent_fast(internal, &subsumers, &nominal_by_ind) {
            return Err(ReasonError::Inconsistent);
        }
        return Ok((
            nominal_by_ind
                .get(&individual_id)
                .is_some_and(|&nom| subsumers.contains(nom, class_id)),
            InstanceFlags::default(),
        ));
    }
    let closure = saturate(internal);
    let prepared = PreparedOntology::from_internal(internal.clone())?;
    if instance_query_inconsistent_tableau(internal, &closure, &prepared) {
        return Err(ReasonError::Inconsistent);
    }
    let pair_deadline = realize_pair_timeout_ms_from_env()
        .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    // Single-pair path — the witness is a realize-loop optimization (one
    // witness amortized across the whole per-individual, per-class loop);
    // it isn't worth building for a lone instance check.
    let told_index = ToldIndex::build(internal);
    let first = instance_check_reporting(
        &closure,
        &prepared,
        class_id,
        individual_id,
        told_index.of(individual_id),
        pair_deadline,
        None,
    )?;
    // #510: a depth cut is not recovered by a larger budget, so the single query retries
    // it once on the deep path. #510 (C) wiring: so is a budget cut that came after a
    // depth-cap hit (`depth_cap_hit`: early abandon off, or the deadline before its 32nd
    // hit), which the deep probe may decide where a larger budget may not. Both flags
    // were captured right after the first probe (the retry resets the thread-locals), and
    // both exclude `no_verdict`; they are exclusive with each other.
    let retry_ms = crate::instance_depth_fallback_ms();
    let (probe, depth_fallback) = if fallback == DepthFallback::On
        && (first.depth_capped || first.depth_cap_hit)
        && pair_deadline.is_some()
        && retry_ms > 0
    {
        let trigger = if first.depth_capped {
            "depth-capped"
        } else {
            "cut after a depth-cap hit (#510 C)"
        };
        let retry = instance_depth_retry(&prepared, class_id, individual_id, retry_ms, trigger)?;
        let outcome = if retry.cut {
            InstanceDepthFallback::Cut
        } else {
            InstanceDepthFallback::Decided
        };
        (retry, outcome)
    } else {
        (first, InstanceDepthFallback::NotRun)
    };
    // The retry's answer, when it ran, is the one the lazy check keys on.
    let holds = probe.is_instance;
    // #369: a membership on a KB only the tableau finds inconsistent is vacuous.
    let lazy = crate::LazyCheck::run_if(holds, || prepared.lazy_inconsistency_check("instance"))?;
    Ok((
        holds,
        InstanceFlags {
            unencoded_chain_block_sats: 0,
            incomplete: probe.cut,
            consistency_undetermined: lazy.undetermined,
            complex_disjoint_unverified: lazy.complex_disjoint_unverified,
            // #493: the probe's likely-bug cut (a "no"), or the lazy check's own
            // stall after a "yes".
            no_verdict: probe.no_verdict || lazy.no_verdict,
            // After a retry, the retry's cut is a budget cut, never a depth cut.
            depth_capped: probe.depth_capped,
            depth_cap_hit: probe.depth_cap_hit,
            depth_fallback,
            // Stamped by the public entry points (#722 stage 3b).
            string_check_incomplete: 0,
        },
    ))
}

/// #510: the single instance query's deep retry of `{a} ⊓ ¬C` after a depth cut, under
/// `retry_ms` ([`crate::instance_depth_fallback_ms`]). The search is the deadline-free
/// probe's ([`PreparedOntology::decide_deep_with_deadline`]), so a verdict reached in
/// time is that probe's. A deadline or node-cap stop is a plain cut; a `NoVerdict` is
/// #462's likely-bug signal, as on the deadline-free probe (`instance_check_reporting`'s
/// `None` arm), whether or not the saturation stalled.
fn instance_depth_retry(
    prepared: &PreparedOntology,
    class_id: ClassId,
    individual_id: IndividualId,
    retry_ms: u64,
    trigger: &str,
) -> Result<InstanceProbe, ReasonError> {
    let started = std::time::Instant::now();
    let deadline = started + std::time::Duration::from_millis(retry_ms);
    let build = move |pool: &mut ConceptPool| {
        let cls = pool.atomic(class_id);
        let not_cls = pool.not(cls);
        let nom = pool.nominal(individual_id);
        pool.and(vec![nom, not_cls])
    };
    let probe = depth_retry_probe(prepared.decide_deep_with_deadline(deadline, build))?;
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        let what = match (probe.cut, probe.no_verdict, probe.is_instance) {
            (false, _, true) => "decided: an instance",
            (false, _, false) => "decided: not an instance",
            (true, true, _) => "cut: NoVerdict (#462)",
            (true, false, _) => "cut: budget or node cap",
        };
        eprintln!(
            "instance (#510): bounded probe {trigger}; deep retry ({retry_ms} ms budget) \
             {what} in {} ms",
            started.elapsed().as_millis()
        );
    }
    Ok(probe)
}

/// Saturation-only counterpart of [`is_instance_of`]. Reports
/// `true` iff the closure derived from told class assertions
/// already entails membership; the `{a} ⊓ ¬C` tableau probe is
/// skipped. Sound under-approximation: positive answers are
/// genuinely entailed, but memberships that need tableau
/// reasoning are missed.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_instance_of_saturation_only<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
    individual_iri: &str,
) -> Result<bool, ReasonError> {
    let internal = convert_ontology(ontology)?;
    is_instance_of_saturation_only_internal(&internal, class_iri, individual_iri)
}

/// Internal entry point for [`is_instance_of_saturation_only`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn is_instance_of_saturation_only_internal(
    internal: &InternalOntology,
    class_iri: &str,
    individual_iri: &str,
) -> Result<bool, ReasonError> {
    let class_id = match resolve_instance_class(internal, class_iri)? {
        InstanceClass::Named(id) => id,
        InstanceClass::Probed(probed, probe) => {
            return is_instance_of_saturation_only_internal(&probed, probe, individual_iri);
        }
    };
    let individual_id = internal
        .vocabulary
        .individual_id(individual_iri)
        .ok_or_else(|| ReasonError::UnknownIndividual(individual_iri.to_owned()))?;
    let closure = saturate(internal);
    // #313: the closure itself proves the KB inconsistent.
    if crate::query_inconsistency_guard_enabled() && crate::saturation_says_inconsistent(&closure) {
        return Err(ReasonError::Inconsistent);
    }
    Ok(instance_check_closure_only(
        &closure,
        class_id,
        ToldIndex::build(internal).of(individual_id),
    ))
}

/// Single instance check that consults the saturation closure first.
///
/// Three saturation fast paths, all of which short-circuit the
/// tableau. For each told class membership of `individual_id`
/// (described below), if its asserted class is a subsumer of
/// `class_id` in the EL closure, the answer is `yes`:
///
/// 1. **`ClassAssertion(D, a)`** — direct told membership.
/// 2. **`a` is the source of an `r`-edge, with `r`'s domain `Dom`**
///    — `a` is in `Dom` via the property domain axiom.
/// 3. **`a` is the target of an `r`-edge, with `r`'s range `Rng`**
///    — `a` is in `Rng` via the property range axiom.
///
/// The edge is the named role's: `ObjectPropertyAssertion(ObjectInverseOf(r) b a)`
/// makes `a` the source (#526). Only the exact role matches, with no role-hierarchy
/// matching; see `told_classes_of`.
///
/// The instance check, plus WHETHER a negative answer came from a real refutation or
/// from a cut probe, and whether that cut is #462/#475's likely-bug `NoVerdict`
/// ([`InstanceProbe`]).
///
/// This is now the ONLY instance-check entry point. It previously had a
/// `instance_check_with_closure` wrapper whose whole body was
/// `.map(|(is_instance, _truncated)| is_instance)`; both callers
/// (`is_instance_of_internal`, `instances_of_internal`) went through it and so
/// threw the flag away, which is precisely what #73 reported. The wrapper is gone
/// rather than left as a trap.
/// Falls through to the `{a} ⊓ ¬C` satisfiability reduction otherwise.
///
/// `base_types`, when `Some`, is one `ABox` witness model's COMPLETE type set
/// for `individual_id` (see [`crate::PreparedOntology::realize_base_model_types`]
/// / [`pseudo_model_enabled`]): a subtractive prune, checked AFTER the
/// told-closure `Ok(true)` loop and BEFORE the `{a} ⊓ ¬C` probe is built —
/// `class_id ∉ base_types ⇒ Ok(false)`, skipping the probe entirely. Sound
/// and verdict-identical to `base_types: None` PROVIDED `base_types` is a
/// genuine witness model's type set (every told/derived membership already
/// returned `true` above, so it is never pruned; a class the individual
/// genuinely has is always present in a real witness model's label). `None`
/// (no witness available) takes the unchanged normal path.
///
///
/// **Why this exists.** A deadline expiry, a `RUSTDL_MAX_NODES` trip and a
/// depth-limit bail all collapse to `Ok(false)` = "not an instance". That is a sound
/// under-approximation, and the comment below has always said so — but the
/// information was **discarded at the source**, so `Realization` had no way to tell a
/// consumer that a type set might be short. `realize --json` consequently shipped
/// with no `incomplete` field at all, unlike `classify --json`.
///
/// Same shape as `classify::prep_bounding_decision`: keep the reason, report it, change
/// no verdict. `truncated` is advisory only — every `false` it accompanies is still a
/// sound "not proven to be an instance".
fn instance_check_reporting(
    closure: &Subsumers,
    prepared: &PreparedOntology,
    class_id: ClassId,
    individual_id: IndividualId,
    told: &[ClassId],
    pair_deadline: Option<std::time::Instant>,
    base_types: Option<&HashSet<ClassId>>,
) -> Result<InstanceProbe, ReasonError> {
    // `told` is `individual_id`'s told classes, from the caller's [`ToldIndex`] (#525).
    if told.iter().any(|&t| closure.contains(t, class_id)) {
        return Ok(InstanceProbe::decided(true));
    }
    if let Some(bt) = base_types
        && !bt.contains(&class_id)
    {
        return Ok(InstanceProbe::decided(false));
    }
    // KB ⊨ C(a) iff `{a} ⊓ ¬C` is unsatisfiable.
    let build = move |pool: &mut ConceptPool| {
        let cls = pool.atomic(class_id);
        let not_cls = pool.not(cls);
        let nom = pool.nominal(individual_id);
        pool.and(vec![nom, not_cls])
    };
    match pair_deadline {
        // Bounded probe: ANY non-verdict within the budget — a deadline hit
        // (`Ok(None)`), a node-cap trip (`Ok(None)`), or a depth-limit bail
        // (`Err(NoVerdict)`) — is treated as "not an instance": a SOUND
        // under-approximation (a MISS at worst, never a false membership,
        // since we could not prove `{a} ⊓ ¬C` unsatisfiable). A per-pair
        // non-verdict must NOT fail the whole `realize` — it degrades to a
        // partial result, mirroring classify's `subsumes_via_tableau`
        // handling. The #57 pseudo-model shortcut avoids the tableau for
        // eligible pairs; this makes the tableau FALLBACK graceful for
        // shortcut-ineligible pairs (e.g. `ore_ont_7988`), which otherwise
        // errored the whole realize on a single depth-limit bail.
        Some(deadline) => match prepared.decide_with_deadline(deadline, build) {
            // `sat == None` is a deadline expiry or a node-cap trip: no verdict, so the
            // sound answer is "not an instance" AND the result is truncated.
            Ok(Some(sat)) => Ok(InstanceProbe::decided(!sat)),
            // #510: an early abandon is `Ok(None)` too; #288's flag tells it apart.
            Ok(None) => Ok(InstanceProbe::cut(
                false,
                crate::last_probe_depth_capped(),
                crate::last_probe_depth_cap_hit(),
            )),
            // A depth-limit bail — also no verdict, also truncated. #493: a stalled
            // probe's `NoVerdict` is #475's likely-bug signal; a depth cut is not.
            Err(ReasonError::NoVerdict) => Ok(InstanceProbe::cut(
                crate::no_verdict_is_a_bug(Some(deadline)),
                crate::last_probe_depth_capped(),
                crate::last_probe_depth_cap_hit(),
            )),
            Err(e) => Err(e),
        },
        // No deadline: a node-cap trip (`RUSTDL_MAX_NODES`) is `None`, a plain cut
        // (#363 A2). #493: a `NoVerdict` here is #462's likely-bug signal. It used to
        // propagate (`?`) and fail the whole command, losing its output; now the probe
        // takes the sound default ("not an instance", truncated) and reports the signal.
        None => match prepared.decide_raw(build) {
            Ok(Some(sat)) => Ok(InstanceProbe::decided(!sat)),
            Ok(None) => Ok(InstanceProbe::cut(
                false,
                crate::last_probe_depth_capped(),
                crate::last_probe_depth_cap_hit(),
            )),
            Err(ReasonError::NoVerdict) => Ok(InstanceProbe::cut(
                true,
                crate::last_probe_depth_capped(),
                crate::last_probe_depth_cap_hit(),
            )),
            Err(e) => Err(e),
        },
    }
}

/// #510: the deep retry's probe outcome from its `{a} ⊓ ¬C` satisfiability result. A
/// deadline or node-cap stop (`Ok(None)`) is a plain cut, never a depth cut. A
/// `NoVerdict` is #462's likely-bug signal **unconditionally**, as on the deadline-free
/// probe: the deep path has no routine depth cut, so this must not go through
/// `no_verdict_is_a_bug`, which would keep only a saturation stall.
fn depth_retry_probe(sat: Result<Option<bool>, ReasonError>) -> Result<InstanceProbe, ReasonError> {
    match sat {
        Ok(Some(sat)) => Ok(InstanceProbe::decided(!sat)),
        Ok(None) => Ok(InstanceProbe::cut(false, false, false)),
        Err(ReasonError::NoVerdict) => Ok(InstanceProbe::cut(true, false, false)),
        Err(e) => Err(e),
    }
}

/// One instance check's outcome ([`instance_check_reporting`]).
///
/// `is_instance` is the sound answer. `cut` means the probe gave up, so a `false` is
/// "not proven", not a refutation. `no_verdict` (#493) means the give-up was #462 /
/// #475's likely-bug `NoVerdict` (a probe with no deadline, or one whose saturation
/// stalled), never a plain depth cut, deadline or node cap. `no_verdict` implies `cut`.
/// `depth_capped` (#510) means the cut was the decision-depth limit, directly or through
/// early abandon (#288), read from `last_probe_depth_capped` right after the probe on
/// the same thread. It implies `cut` and excludes `no_verdict`. `depth_cap_hit`
/// (#510 C) means the probe hit that limit at least once before a deadline or the
/// node cap cut it (`last_probe_depth_cap_hit`); it implies `cut` and excludes both
/// `no_verdict` and `depth_capped`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
struct InstanceProbe {
    is_instance: bool,
    cut: bool,
    no_verdict: bool,
    depth_capped: bool,
    depth_cap_hit: bool,
}

impl InstanceProbe {
    fn decided(is_instance: bool) -> Self {
        Self {
            is_instance,
            cut: false,
            no_verdict: false,
            depth_capped: false,
            depth_cap_hit: false,
        }
    }

    fn cut(no_verdict: bool, depth_capped: bool, depth_cap_hit: bool) -> Self {
        Self {
            is_instance: false,
            cut: true,
            no_verdict,
            // A `NoVerdict` signal is reported as such, never as a depth cut: on the
            // deadline-free probe the depth cap is the signal, and advising that probe
            // again would be wrong.
            depth_capped: depth_capped && !no_verdict,
            // #510 (C): one cause per cut. `decide_capturing` already keeps the hit
            // apart from a depth cap and a stall; this keeps it apart from the
            // deadline-free probe's `NoVerdict` too.
            depth_cap_hit: depth_cap_hit && !no_verdict && !depth_capped,
        }
    }
}

/// Saturation-only counterpart to [`instance_check_reporting`].
/// Reports `true` iff a told class of `individual_id` already has
/// `class_id` in its EL-closure subsumer set. Skips the
/// `{a} ⊓ ¬C` tableau probe entirely — sound under-approximation
/// matching [`crate::classify_saturation_only`].
fn instance_check_closure_only(closure: &Subsumers, class_id: ClassId, told: &[ClassId]) -> bool {
    told.iter().any(|&t| closure.contains(t, class_id))
}

/// Every individual's told classes, built once per call (#525). `told_classes_of` used to
/// rescan every axiom per (individual, class) pair, plus one more full scan per matching
/// property assertion: O(I × C × A) for `realize`.
///
/// Two passes over the axioms: the per-role domain and range lists first, so a domain axiom
/// that follows its assertion still applies; then each individual's sequence, appending
/// exactly what `told_classes_of` appends, in axiom order and with duplicates. So
/// [`ToldIndex::of`] equals `told_classes_of` for every individual (pinned by a unit test
/// against the old function, kept under `#[cfg(test)]`).
struct ToldIndex {
    told: Vec<Vec<ClassId>>,
}

impl ToldIndex {
    fn build(internal: &InternalOntology) -> Self {
        fn slot<T: Clone + Default>(v: &mut Vec<T>, i: usize) -> &mut T {
            if i >= v.len() {
                v.resize(i + 1, T::default());
            }
            &mut v[i]
        }
        let mut domains: Vec<Vec<ClassId>> = Vec::new();
        let mut ranges: Vec<Vec<ClassId>> = Vec::new();
        for axiom in &internal.axioms {
            match axiom {
                Axiom::ObjectPropertyDomain { role, domain } if !role.is_inverse() => {
                    if let ConceptExpr::Atomic(id) = internal.concepts.get(*domain) {
                        slot(&mut domains, role.role_id().index() as usize).push(*id);
                    }
                }
                Axiom::ObjectPropertyRange { role, range } if !role.is_inverse() => {
                    if let ConceptExpr::Atomic(id) = internal.concepts.get(*range) {
                        slot(&mut ranges, role.role_id().index() as usize).push(*id);
                    }
                }
                _ => {}
            }
        }
        let mut told: Vec<Vec<ClassId>> = vec![Vec::new(); internal.vocabulary.num_individuals()];
        for axiom in &internal.axioms {
            match axiom {
                Axiom::ClassAssertion { class, individual } => {
                    if let ConceptExpr::Atomic(id) = internal.concepts.get(*class) {
                        slot(&mut told, individual.index() as usize).push(*id);
                    }
                }
                Axiom::ObjectPropertyAssertion {
                    role,
                    subject,
                    object,
                } => {
                    // #526: the edge of the named role.
                    let (source, target) = if role.is_inverse() {
                        (*object, *subject)
                    } else {
                        (*subject, *object)
                    };
                    let r = role.role_id().index() as usize;
                    if let Some(d) = domains.get(r) {
                        slot(&mut told, source.index() as usize).extend_from_slice(d);
                    }
                    if let Some(g) = ranges.get(r) {
                        slot(&mut told, target.index() as usize).extend_from_slice(g);
                    }
                }
                _ => {}
            }
        }
        Self { told }
    }

    /// `individual`'s told classes; empty for an id the index never saw.
    fn of(&self, individual: IndividualId) -> &[ClassId] {
        self.told
            .get(individual.index() as usize)
            .map_or(&[], Vec::as_slice)
    }
}

/// Collect every atomic class that `individual_id` is *told* to
/// belong to:
///
/// - Direct: every `ClassAssertion(D, individual)` with `D` atomic.
/// - Via domain: the source of every `r`-edge, for each named-role
///   `ObjectPropertyDomain(r, Dom)` with `Dom` atomic.
/// - Via range: the target of every `r`-edge, for each named-role
///   `ObjectPropertyRange(r, Rng)` with `Rng` atomic.
///
/// The edge is normalised to the named role first (#526): the converter
/// keeps `ObjectPropertyAssertion(ObjectInverseOf(r) a b)` as
/// `Role::inverse(r)` with subject `a`, which is the edge `r(b, a)`.
/// Only the exact role id matches: no sub-role (`r ⊑ r'`) domains or
/// ranges, and no inverse-role domain or range axioms. Both are sound
/// misses: [`instance_check_reporting`] falls back to its `{a} ⊓ ¬C`
/// tableau probe, and the saturation-only path just misses them.
#[cfg(test)]
fn told_classes_of(internal: &InternalOntology, individual_id: IndividualId) -> Vec<ClassId> {
    let mut out = Vec::new();
    for axiom in &internal.axioms {
        match axiom {
            Axiom::ClassAssertion { class, individual } if *individual == individual_id => {
                if let ConceptExpr::Atomic(id) = internal.concepts.get(*class) {
                    out.push(*id);
                }
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (source, target) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                let role_id = role.role_id();
                if source == individual_id {
                    out.extend(domains_for_role(internal, role_id));
                }
                if target == individual_id {
                    out.extend(ranges_for_role(internal, role_id));
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
fn domains_for_role(internal: &InternalOntology, role_id: owl_dl_core::RoleId) -> Vec<ClassId> {
    let mut out = Vec::new();
    for axiom in &internal.axioms {
        if let Axiom::ObjectPropertyDomain { role, domain } = axiom
            && !role.is_inverse()
            && role.role_id() == role_id
            && let ConceptExpr::Atomic(id) = internal.concepts.get(*domain)
        {
            out.push(*id);
        }
    }
    out
}

#[cfg(test)]
fn ranges_for_role(internal: &InternalOntology, role_id: owl_dl_core::RoleId) -> Vec<ClassId> {
    let mut out = Vec::new();
    for axiom in &internal.axioms {
        if let Axiom::ObjectPropertyRange { role, range } = axiom
            && !role.is_inverse()
            && role.role_id() == role_id
            && let ConceptExpr::Atomic(id) = internal.concepts.get(*range)
        {
            out.push(*id);
        }
    }
    out
}

/// All declared individuals that `KB` provably places in `class_iri`.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
) -> Result<Vec<String>, ReasonError> {
    let internal = convert_ontology(ontology)?;
    instances_of_internal(&internal, class_iri)
}

/// [`instances_of`] plus its [`InstanceFlags`] (#73, #369).
///
/// `incomplete == true` means at least one per-individual probe was cut, so the
/// set may be MISSING members. The members present are still sound.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of_reporting<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
) -> Result<(Vec<String>, InstanceFlags), ReasonError> {
    let internal = convert_ontology(ontology)?;
    let (r, sci) =
        crate::with_string_check_scope(|| instances_of_reporting_internal(&internal, class_iri));
    r.map(|(members, flags)| {
        let flags = InstanceFlags {
            string_check_incomplete: sci,
            ..flags
        };
        (members, flags)
    })
}

/// Internal entry point.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of_internal(
    internal: &InternalOntology,
    class_iri: &str,
) -> Result<Vec<String>, ReasonError> {
    // #493: no flag channel here either, so a likely-bug `NoVerdict` stays an error.
    match instances_of_reporting_internal(internal, class_iri)? {
        (_, flags) if flags.no_verdict => Err(ReasonError::NoVerdict),
        (members, _) => Ok(members),
    }
}

/// Truncation-reporting form of [`instances_of`] (#73). Returns
/// `(instances, flags)`; see [`InstanceFlags`].
///
/// `incomplete == true` means at least one per-individual probe was CUT, so the
/// returned set may be MISSING members. The set itself stays sound — every
/// individual in it was proved — so this is an under-approximation the caller can
/// now detect instead of mistaking for the complete answer.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of_reporting_internal(
    internal: &InternalOntology,
    class_iri: &str,
) -> Result<(Vec<String>, InstanceFlags), ReasonError> {
    let (r, n) = crate::with_chain_block_delta(|| {
        instances_of_reporting_internal_unwrapped(internal, class_iri)
    });
    r.map(|(v, flags)| {
        (
            v,
            InstanceFlags {
                unencoded_chain_block_sats: n,
                ..flags
            },
        )
    })
}

fn instances_of_reporting_internal_unwrapped(
    internal: &InternalOntology,
    class_iri: &str,
) -> Result<(Vec<String>, InstanceFlags), ReasonError> {
    let class_id = match resolve_instance_class(internal, class_iri)? {
        InstanceClass::Named(id) => id,
        InstanceClass::Probed(probed, probe) => {
            return instances_of_reporting_internal(&probed, probe);
        }
    };
    // Fast path: on the saturator-complete fragment, `a ∈ C` iff `C` subsumes
    // `a`'s nominal class (complete + terminating; no tableau).
    if realize_saturation_eligible(internal) {
        let (subsumers, nominal_by_ind) = saturate_for_realize(internal);
        // #313: on an inconsistent KB error like `realize`.
        if instance_query_inconsistent_fast(internal, &subsumers, &nominal_by_ind) {
            return Err(ReasonError::Inconsistent);
        }
        let mut out = Vec::new();
        for idx in 0..internal.vocabulary.num_individuals() {
            let ind = IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
            if nominal_by_ind
                .get(&ind)
                .is_some_and(|&nom| subsumers.contains(nom, class_id))
            {
                let iri = internal.vocabulary.individual_iri(ind);
                if !iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX) {
                    out.push(iri.to_owned());
                }
            }
        }
        // Complete and terminating on this fragment: nothing can be cut.
        return Ok((out, InstanceFlags::default()));
    }
    let closure = saturate(internal);
    let prepared = PreparedOntology::from_internal(internal.clone())?;
    if instance_query_inconsistent_tableau(internal, &closure, &prepared) {
        return Err(ReasonError::Inconsistent);
    }
    let pair_deadline_ms: Option<u64> = realize_pair_timeout_ms_from_env();
    let mut out = Vec::new();
    // Sticky across the loop: ANY cut probe means the returned SET may be short.
    let mut incomplete = false;
    // #493: sticky likewise; every probe counts, anonymous individuals' too (the
    // filter below is on the listed rows only).
    let mut no_verdict = false;
    // #510: sticky likewise: some cut probe hit the decision-depth limit.
    let mut depth_capped = false;
    // #510 (C): sticky likewise: some probe hit it, then a budget cut it.
    let mut depth_cap_hit = false;
    let mut any_member = false;
    let told_index = ToldIndex::build(internal);
    for idx in 0..internal.vocabulary.num_individuals() {
        let individual_id =
            IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
        let pair_deadline = pair_deadline_ms
            .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
        // Single-pair-per-individual path — same rationale as
        // `is_instance_of_internal`: no shared witness to amortize here.
        let probe = instance_check_reporting(
            &closure,
            &prepared,
            class_id,
            individual_id,
            told_index.of(individual_id),
            pair_deadline,
            None,
        )?;
        incomplete |= probe.cut;
        no_verdict |= probe.no_verdict;
        depth_capped |= probe.depth_capped;
        depth_cap_hit |= probe.depth_cap_hit;
        any_member |= probe.is_instance;
        if probe.is_instance {
            let iri = internal.vocabulary.individual_iri(individual_id);
            if !iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX) {
                out.push(iri.to_owned());
            }
        }
    }
    // #369: once, after the loop, if any probe answered positively (anonymous
    // members included, though they are not listed).
    let lazy = crate::LazyCheck::run_if(any_member, || {
        prepared.lazy_inconsistency_check("instances")
    })?;
    Ok((
        out,
        InstanceFlags {
            unencoded_chain_block_sats: 0,
            incomplete,
            consistency_undetermined: lazy.undetermined,
            complex_disjoint_unverified: lazy.complex_disjoint_unverified,
            no_verdict: no_verdict || lazy.no_verdict,
            depth_capped,
            depth_cap_hit,
            // #510: `instances` never retries a depth cut (one retry per individual
            // would multiply; a shared budget is a follow-up).
            depth_fallback: InstanceDepthFallback::NotRun,
            // Stamped by the public entry points (#722 stage 3b).
            string_check_incomplete: 0,
        },
    ))
}

/// Saturation-only counterpart of [`instances_of`]. Returns the
/// list of individuals provably in `class_iri` via the EL closure
/// alone — every tableau probe is skipped. Sound
/// under-approximation; large `ABox` queries that do not finish under the
/// default path remain tractable here.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of_saturation_only<A: ForIRI>(
    ontology: &SetOntology<A>,
    class_iri: &str,
) -> Result<Vec<String>, ReasonError> {
    let internal = convert_ontology(ontology)?;
    instances_of_saturation_only_internal(&internal, class_iri)
}

/// Internal entry point for [`instances_of_saturation_only`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn instances_of_saturation_only_internal(
    internal: &InternalOntology,
    class_iri: &str,
) -> Result<Vec<String>, ReasonError> {
    let class_id = match resolve_instance_class(internal, class_iri)? {
        InstanceClass::Named(id) => id,
        InstanceClass::Probed(probed, probe) => {
            return instances_of_saturation_only_internal(&probed, probe);
        }
    };
    let closure = saturate(internal);
    // #313: the closure itself proves the KB inconsistent.
    if crate::query_inconsistency_guard_enabled() && crate::saturation_says_inconsistent(&closure) {
        return Err(ReasonError::Inconsistent);
    }
    let mut out = Vec::new();
    let told_index = ToldIndex::build(internal);
    for idx in 0..internal.vocabulary.num_individuals() {
        let individual_id =
            IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
        if instance_check_closure_only(&closure, class_id, told_index.of(individual_id)) {
            let iri = internal.vocabulary.individual_iri(individual_id);
            if !iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX) {
                out.push(iri.to_owned());
            }
        }
    }
    Ok(out)
}

/// Why the pseudo-model witness may not be the engine's deterministic closure
/// over the whole KB, so that a class absent from it may still be entailed
/// (#387). Each is read off the witness build itself.
///
/// All `false` means **no known reason for loss**: the witness came from the
/// engine's deterministic closure over its full clause set, with no choice
/// taken, so absence from it is not the case-analysis loss the 2026-08-22
/// bake-off measured. It is **not a guarantee** that every pruned pair is a
/// non-instance. It rests on the wedge's Horn closure being complete as
/// implemented, the same trust `classify`'s `trust_sat` places in it, and that
/// has had gaps (#124, #137). The 2026-11-02 re-run of the bake-off found no
/// lost type in either bucket, so it has no positive control and cannot show
/// that this flag separates safe witnesses from unsafe ones.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct WitnessPruneReasons {
    /// The witness search chose a disjunct or a `≤n` merge partition
    /// (`SearchStats::branches_taken > 0`): its labels are one branch's pre-model.
    /// Every measured loss is of this kind.
    pub branched: bool,
    /// The clausifier deferred some axioms out of the witness engine's clause set.
    pub deferred_clauses: bool,
    /// The witness engine's matcher refuses some clauses, so they never fire.
    pub refused_clauses: bool,
    /// The #137 re-seed net is not running (`RUSTDL_RESEED_VERIFY=0`, or
    /// `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`, since the net exists only on the
    /// incremental drain): nothing re-fires an `∃` skipped at a node that is
    /// later unblocked.
    pub reseed_net_off: bool,
    /// `RUSTDL_INVERSE_FUNC_MAX=0`: the witness misses merges an
    /// inverse-functional role forces, with no choice involved.
    pub inverse_functional_max_off: bool,
    /// #661: the consistency-wedge witness may admit a non-equality block
    /// under the ordinary subset rule (`HyperEngine::needs_consistency_recheck`),
    /// or scoped generation encountered a backwards obligation and could
    /// not block. This conservative signal can outlive that obligation.
    /// The witness's unravelling
    /// need not be a model, so the witness may be a wrong model. Kept as the witness, as
    /// before #661's check, and reported here.
    pub wedge_model_non_equality_block: bool,
}

impl WitnessPruneReasons {
    /// Any reason set.
    #[must_use]
    pub fn any(&self) -> bool {
        self.branched
            || self.deferred_clauses
            || self.refused_clauses
            || self.reseed_net_off
            || self.inverse_functional_max_off
            || self.wedge_model_non_equality_block
    }

    /// The set reasons, as the stable names `realize --json` reports.
    #[must_use]
    pub fn names(&self) -> Vec<&'static str> {
        [
            (self.branched, "branched"),
            (self.deferred_clauses, "deferred_clauses"),
            (self.refused_clauses, "refused_clauses"),
            (self.reseed_net_off, "reseed_net_off"),
            (
                self.inverse_functional_max_off,
                "inverse_functional_max_off",
            ),
            (
                self.wedge_model_non_equality_block,
                "wedge_model_non_equality_block",
            ),
        ]
        .into_iter()
        .filter_map(|(set, name)| set.then_some(name))
        .collect()
    }
}

/// Per-individual realization: every entailed type plus the
/// most-specific named classes (the leaves of the subclass relation
/// restricted to the entailed types).
// `struct_excessive_bools`: each bool is an independent signal of the public
// result (#429 added the trust flag); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default)]
pub struct Realization {
    /// All declared individual IRIs that the realization examined.
    individuals: Vec<String>,
    /// individual → all named classes entailed at that individual
    /// (full set; not the Hasse leaves).
    entailed_types: HashMap<String, Vec<String>>,
    /// individual → the most-specific entailed classes (Hasse leaves
    /// of the entailed set under the KB's subclass relation).
    most_specific_types: HashMap<String, Vec<String>>,
    /// At least one instance probe was CUT — deadline expiry, `RUSTDL_MAX_NODES`
    /// trip, or depth-limit bail — rather than refuted, so a reported type set may be
    /// SHORT.
    ///
    /// **Why this field exists.** Those three outcomes all collapse to "not an
    /// instance", which is a sound under-approximation but was previously discarded at
    /// the source, so `realize --json` shipped with no completeness signal at all
    /// while `classify --json` has had one for months. A consumer could not
    /// distinguish "these are all the types" from "some were dropped" — and the
    /// per-pair budget defaults to 750 ms, so truncation is reachable on real inputs.
    ///
    /// Sound in one direction only, like classify's flag: `false` means nothing was
    /// cut on the path taken; it does NOT certify that no entailment is missed by
    /// other mechanisms (e.g. the derived-equality gap in
    /// `docs/known-limitations/realize-drops-derived-individual-equality.md`).
    incomplete: bool,
    /// The pseudo-model witness prune was ACTIVE for this realization.
    ///
    /// Distinct from [`Self::incomplete`], which reports probes that were CUT. This
    /// reports that a **sound but approximate** shortcut was applied: for each
    /// (individual, class) pair, `class ∉ witness_types(individual)` returned "not an
    /// instance" WITHOUT running the probe.
    ///
    /// **Why this field exists.** That shortcut's "sound by construction" argument is
    /// falsified — it conflates *true in the model* with *appearing in the completion's
    /// label set*, and a `Sat` completion is a pre-model whose labels hold only what the
    /// closing branch was forced to derive. So the prune can discard a genuinely entailed
    /// type, and it does so **silently**: `incomplete` stays `false`, because no probe was
    /// cut — the prune simply never asked. Measured on ORE: 5 of 259 comparable
    /// ABox-bearing ontologies lose types (10 pairs of 3.92M), all OAEI benchmark
    /// variants, deterministically. A 2026-11-02 re-run on the binary that added
    /// [`Self::witness_prune_may_drop`] found none of the 8 losers of the broader
    /// 2026-08-22 bake-off losing a type any more, and no loss among 154 measured
    /// prune-active ontologies (#387).
    ///
    /// A per-pair COUNT would be useless here: the prune fires on most non-types, which
    /// is why it is worth 2.4x more completions. This boolean says only that the
    /// approximation was in play, which is true on almost every off-fragment ontology
    /// with individuals; [`Self::witness_prune_may_drop`] says when it may actually
    /// have dropped a type (#387). `false` means every reported non-membership was
    /// actually refuted by a probe.
    ///
    /// See `docs/known-limitations/realize-drops-derived-individual-equality.md` and
    /// `docs/benchmarks/2026-08-22-pseudo-model-bakeoff.md`.
    witness_prune_active: bool,
    /// Why the prune's witness may lack an entailed type (#387); all `false` when
    /// the prune was not in play. See [`WitnessPruneReasons`].
    witness_prune_reasons: WitnessPruneReasons,
    /// Some individual has two most-specific types whose subsumption is left
    /// UNDECIDED (#388), so a most-specific set may list a type that is a strict
    /// superclass of another listed type. Every listed type is still a genuine type.
    ///
    /// On the tableau path each pair the hierarchy decided in neither direction is
    /// checked with the main tableau under the per-pair budget, and a proven strict
    /// superclass is dropped (`RUSTDL_REALIZE_VERIFY_DIRECT`, default ON). So the
    /// field is set only when such a check is cut, or when the check is off.
    /// `realize_saturation_only` runs no check, so there any undecided pair sets it.
    /// A drop relies on the main tableau's `Unsat` for `x ⊓ ¬y`, the same per-pair
    /// verdict `subclass` returns (gated by `per_pair_fp_gate`, not by the classify
    /// closure net).
    ///
    /// **Why this field exists.** Most-specific types are the entailed types minus
    /// every class with a strict subclass among them, read off a classification.
    /// On the tableau path that classification runs under realize's per-pair
    /// deadline and, off the EL fragment, trusts the wedge's `Sat`; a subsumption it
    /// misses leaves both classes listed. Python's `realize()` returns only these
    /// sets.
    ///
    /// Distinct from [`Self::incomplete`] (a type may be MISSING) and from
    /// [`Self::witness_prune_active`]; NOT implied by either, and it does not cover
    /// them: a type dropped by a cut probe or by the prune can also leave its
    /// superclass listed. `false` means each most-specific set is minimal RELATIVE
    /// TO the reported types. Two co-listed classes the hierarchy proves equivalent
    /// are decided, not undecided. Always `false` on the saturation fast path, where
    /// the types and the hierarchy come from one saturation closure on a fragment
    /// where it is complete.
    direct_types_unverified: bool,
    /// #583: with [`Self::direct_types_unverified`], at least one of #388's co-leaf
    /// checks was cut by the tableau's decision-depth limit (directly or through early
    /// abandon), where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not
    /// help and the deadline-free check (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`) may.
    /// `false` with `direct_types_unverified` set: the checks were cut by their deadline
    /// or the node cap (a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or `RUSTDL_MAX_NODES` may
    /// decide them), or did not run. "At least one": other checks may have been cut
    /// otherwise, or skipped after a cut
    /// (`RUSTDL_REALIZE_VERIFY_DIRECT=0`, the saturation-only realize). Report-only.
    direct_types_depth_capped: bool,
    /// #429: the classification this realization ran took the ontology as
    /// consistent on a consistency-wedge `Sat` that no main-tableau run verified
    /// (`ClassificationStats::relies_on_trusted_consistency`). If that `Sat` is
    /// wrong the ontology is inconsistent and realize should have errored. A trust
    /// decision, not a give-up: separate from [`Self::incomplete`]. Always `false`
    /// on the saturation paths, whose classification runs no wedge.
    relies_on_trusted_consistency: bool,
    no_verdict: bool,
    /// #510: see [`Self::depth_capped`].
    depth_capped: bool,
    /// #613: see [`Self::complex_disjoint_unverified`].
    complex_disjoint_unverified: usize,
    /// #722 stage 3b: see [`Self::string_check_incomplete`].
    string_check_incomplete: u64,
}

impl Realization {
    /// #613: 1 when this realization is the run on the clause set WITHOUT #600's
    /// complex-disjointness fallback, because the run with it was cut (an instance
    /// probe or its classification) or skipped (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS=0`):
    /// a type, or the inconsistency, that only the fallback's axioms entail can then be
    /// missing (a miss, never a false positive). 0 when the ontology has no fallback
    /// site, the full run finished uncut, or the flag is off. Realize has no global
    /// deadline: the full run is bounded by the same per-probe budgets as the weaker
    /// one. Separate from [`Self::incomplete`], which describes the run reported.
    #[must_use]
    pub fn complex_disjoint_unverified(&self) -> usize {
        self.complex_disjoint_unverified
    }

    /// #493: a probe ended in `NoVerdict` as an internal limit, likely a reasoner bug
    /// (#449): a probe with no deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`), or one
    /// whose saturation stalled (#475). It covers the realize classification (its
    /// `no_verdict_pairs`), every instance probe (anonymous individuals' too) and #388's
    /// direct-types checks. Each such probe took its sound default ("not an instance",
    /// or an unchecked pair), and [`Self::incomplete`] is set too. A plain depth cut,
    /// deadline or node cap does not set it. Not covered: the pseudo-model witness
    /// build (a stall there only disables the prune) and the #369 lazy consistency
    /// check. Always `false` on the saturation paths, which run no tableau.
    #[must_use]
    pub fn no_verdict(&self) -> bool {
        self.no_verdict
    }

    /// See [`Self::incomplete`] — `true` iff at least one instance probe was cut
    /// rather than refuted, so a type set may be short.
    #[must_use]
    pub fn incomplete(&self) -> bool {
        self.incomplete
    }

    /// #510: at least one cut instance probe of a named individual hit the tableau's
    /// decision-depth limit, directly or through early abandon
    /// ([`crate::InstanceFlags::depth_capped`]), rather than a deadline or the node
    /// cap. A larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not recover
    /// such a cut; the deadline-free probe (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`)
    /// searches much deeper, but that setting also takes the deadline off realize's
    /// classification step. Report-only: implies [`Self::incomplete`] and changes no
    /// answer. Never set by a probe that reports [`Self::no_verdict`], though a
    /// realization can carry both from different probes.
    ///
    /// It counts only the instance probes of named individuals, the rows that set
    /// [`Self::incomplete`]. `instances` and `instances-expr`
    /// ([`crate::InstanceFlags::depth_capped`]) count anonymous individuals' probes
    /// too. Not covered: the classification under `realize` and #388's direct-type
    /// checks, which don't feed `incomplete` either. Always `false` on the saturation
    /// paths, which run no tableau probe.
    #[must_use]
    pub fn depth_capped(&self) -> bool {
        self.depth_capped
    }

    /// See [`Self::witness_prune_active`] — `true` iff the pseudo-model witness prune
    /// was applied, so some reported non-memberships were skipped rather than refuted.
    #[must_use]
    pub fn witness_prune_active(&self) -> bool {
        self.witness_prune_active
    }

    /// `true` iff the prune was in play AND its witness may lack an entailed type
    /// (any of [`Self::witness_prune_reasons`]), so an entailed type may be missing
    /// with no probe cut (#387). Separate from [`Self::incomplete`]. `false` with
    /// the prune active means no known reason for loss, not a guarantee; see
    /// [`WitnessPruneReasons`].
    #[must_use]
    pub fn witness_prune_may_drop(&self) -> bool {
        self.witness_prune_active && self.witness_prune_reasons.any()
    }

    /// Why the prune's witness may lack an entailed type (#387).
    #[must_use]
    pub fn witness_prune_reasons(&self) -> WitnessPruneReasons {
        self.witness_prune_reasons
    }

    /// #722 stage 3b: the distinct check-time string-language products the work budget
    /// (`RUSTDL_STRING_CHECK_WORK`) cut, in the classification and the instance probes.
    /// A cut loses a clash and never invents one, so a type (or the inconsistency) may be
    /// missing. Not [`Self::incomplete`] (#574).
    #[must_use]
    pub fn string_check_incomplete(&self) -> u64 {
        self.string_check_incomplete
    }

    /// #429: the ontology was taken as consistent on a consistency-wedge `Sat`
    /// alone. See the field doc.
    #[must_use]
    pub fn relies_on_trusted_consistency(&self) -> bool {
        self.relies_on_trusted_consistency
    }

    /// See [`Self::direct_types_unverified`] — `true` iff some individual has two
    /// most-specific types whose subsumption was left undecided, so a most-specific
    /// set may be non-minimal.
    #[must_use]
    pub fn direct_types_unverified(&self) -> bool {
        self.direct_types_unverified
    }

    /// #583: see [`Self::direct_types_depth_capped`]'s field doc. Implies
    /// [`Self::direct_types_unverified`].
    #[must_use]
    pub fn direct_types_depth_capped(&self) -> bool {
        self.direct_types_depth_capped
    }

    #[must_use]
    pub fn individuals(&self) -> &[String] {
        &self.individuals
    }

    #[must_use]
    pub fn entailed_types(&self, individual_iri: &str) -> &[String] {
        static EMPTY: Vec<String> = Vec::new();
        self.entailed_types
            .get(individual_iri)
            .map_or(EMPTY.as_slice(), Vec::as_slice)
    }

    #[must_use]
    pub fn most_specific_types(&self, individual_iri: &str) -> &[String] {
        static EMPTY: Vec<String> = Vec::new();
        self.most_specific_types
            .get(individual_iri)
            .map_or(EMPTY.as_slice(), Vec::as_slice)
    }
}

/// Main-tableau verdict on `sub ⊑ sup` for two most-specific types (#388).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PairVerdict {
    Proven,
    Refuted,
    /// Deadline, node cap or depth bail-out: no verdict.
    Cut,
}

/// Ordered `(sub, sup)` verdicts for co-listed most-specific types.
type PairVerdicts = HashMap<(String, String), PairVerdict>;

/// One decided `(sub, sup)` pair of [`PairVerdicts`].
type DecidedPair = ((String, String), PairVerdict);

/// The hierarchy proves `x ≡ y`. Co-leaves are never strictly ordered by it, so a
/// co-leaf pair is either proven equivalent or decided in neither direction.
fn hierarchy_equivalent(hierarchy: &crate::Classification, x: &str, y: &str) -> bool {
    hierarchy.is_subclass(x, y) && hierarchy.is_subclass(y, x)
}

/// The most-specific set after the #388 check: drop `y` when some co-listed `x`
/// has `x ⊑ y` PROVEN and `y ⊑ x` REFUTED, i.e. `y` is a strict superclass of
/// another listed type. Two proven directions are an equivalence and both stay,
/// as under the hierarchy. Also returns whether a remaining pair the hierarchy
/// did not decide lacks a verdict in either direction (cut, or never checked).
fn verified_leaves(
    leaves: &[String],
    hierarchy: &crate::Classification,
    verdicts: &PairVerdicts,
) -> (Vec<String>, bool) {
    let v = |x: &String, y: &String| verdicts.get(&(x.clone(), y.clone())).copied();
    let kept: Vec<String> = leaves
        .iter()
        .filter(|y| {
            !leaves.iter().any(|x| {
                x != *y
                    && v(x, y) == Some(PairVerdict::Proven)
                    && v(y, x) == Some(PairVerdict::Refuted)
            })
        })
        .cloned()
        .collect();
    let decided =
        |d: Option<PairVerdict>| matches!(d, Some(PairVerdict::Proven | PairVerdict::Refuted));
    let unverified = kept.iter().enumerate().any(|(i, x)| {
        kept[i + 1..].iter().any(|y| {
            !(hierarchy_equivalent(hierarchy, x, y) || (decided(v(x, y)) && decided(v(y, x))))
        })
    });
    (kept, unverified)
}

/// Decide `sub ⊑ sup` (`sub ⊓ ¬sup` unsatisfiable) with the main tableau, under
/// realize's per-pair budget. No wedge `Sat` is trusted. Skips the `ABox` seed when
/// it is irrelevant to class subsumption, like classify's pair loop.
fn subsumption_verdict(
    internal: &InternalOntology,
    prepared: &PreparedOntology,
    sub_iri: &str,
    sup_iri: &str,
    pair_deadline_ms: Option<u64>,
) -> Result<(PairVerdict, bool, bool), ReasonError> {
    let (Some(sub), Some(sup)) = (
        internal.vocabulary.class_id(sub_iri),
        internal.vocabulary.class_id(sup_iri),
    ) else {
        return Ok((PairVerdict::Cut, false, false));
    };
    let build = move |pool: &mut ConceptPool| {
        let a = pool.atomic(sub);
        let b = pool.atomic(sup);
        let not_b = pool.not(b);
        pool.and(vec![a, not_b])
    };
    let deadline =
        pair_deadline_ms.map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
    let sat = match deadline {
        Some(d) => prepared.decide_classify_with_deadline(d, build),
        None => prepared.decide_classify_raw(build),
    };
    // #583: the third element says a cut was the decision-depth limit (#288's flag,
    // read on this thread right after the probe), as an instance probe's
    // `depth_capped` does.
    Ok(match sat {
        Ok(Some(false)) => (PairVerdict::Proven, false, false),
        Ok(Some(true)) => (PairVerdict::Refuted, false, false),
        // A deadline, node cap or depth bail-out is no verdict; like a cut instance
        // probe it must not fail the whole realization.
        Ok(None) => (PairVerdict::Cut, false, crate::last_probe_depth_capped()),
        // #493: a `NoVerdict` with no deadline, or from a stalled probe, is #462 /
        // #475's likely-bug signal. It is still a cut here (the sound default), and
        // the flag reports it. Read on this thread, right after the probe.
        Err(ReasonError::NoVerdict) => (
            PairVerdict::Cut,
            crate::no_verdict_is_a_bug(deadline),
            crate::last_probe_depth_capped(),
        ),
        Err(e) => return Err(e),
    })
}

/// #388: verdicts for every ordered pair of co-listed most-specific types the
/// hierarchy did not prove equivalent, over all named individuals. Deduplicated,
/// so a pair shared by many individuals is checked once.
fn verify_co_leaf_pairs(
    internal: &InternalOntology,
    prepared: &PreparedOntology,
    hierarchy: &crate::Classification,
    leaf_sets: &[&[String]],
    pair_deadline_ms: Option<u64>,
) -> Result<(PairVerdicts, bool, bool), ReasonError> {
    let mut pairs: std::collections::BTreeSet<(&str, &str)> = std::collections::BTreeSet::new();
    for leaves in leaf_sets {
        for x in *leaves {
            for y in *leaves {
                if x != y && !hierarchy_equivalent(hierarchy, x, y) {
                    pairs.insert((x.as_str(), y.as_str()));
                }
            }
        }
    }
    let pairs: Vec<(&str, &str)> = pairs.into_iter().collect();
    // #493: whether any check's cut was the likely-bug `NoVerdict`. Each check sets
    // it on its own rayon thread, right after its probe.
    let no_verdict = std::sync::atomic::AtomicBool::new(false);
    // #583: whether any check's cut was the decision-depth limit, set the same way.
    let depth_capped = std::sync::atomic::AtomicBool::new(false);
    let verdicts = decide_pairs_until_cut(&pairs, |x, y| {
        let (verdict, nv, depth) = subsumption_verdict(internal, prepared, x, y, pair_deadline_ms)?;
        if nv {
            no_verdict.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if depth {
            depth_capped.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(verdict)
    })?;
    Ok((verdicts, no_verdict.into_inner(), depth_capped.into_inner()))
}

/// Decide `pairs` in parallel, and stop starting new checks once one is cut.
///
/// After a cut, `direct_types_unverified` is true whatever the remaining checks
/// say: the cut pair stays undecided, and so does every pair skipped here (it gets
/// no entry, which [`verified_leaves`] reports as unverified). The remaining checks
/// could only drop a type, and the 2026-11 ORE sweep found no dropped type on any
/// of 648 ontologies. Meanwhile, a check that runs into its deadline costs the full
/// per-pair budget, and on the expensive rows most of the extra time went to those
/// checks (`ore_ont_7342` 11.7 → 116 CPU-s, with the field still set).
///
/// Checks already running when the cut lands still finish, so with several threads
/// the set of decided pairs after a cut can vary between runs. The sequential path (no
/// worker pool could be built, #775) decides exactly the pairs before the first cut, in
/// order, while the parallel one may also have decided later pairs. Either way that can
/// change the output only by a dropped type, and only when the field is set either way.
fn decide_pairs_until_cut<F>(pairs: &[(&str, &str)], decide: F) -> Result<PairVerdicts, ReasonError>
where
    F: Fn(&str, &str) -> Result<PairVerdict, ReasonError> + Sync,
{
    crate::in_reasoner_pool(|| decide_pairs_until_cut_here(pairs, &decide)).unwrap_or_else(|| {
        // No worker pool could be built (#775): the same loop, sequentially.
        let cut = std::sync::atomic::AtomicBool::new(false);
        pairs
            .iter()
            .filter_map(|&(x, y)| decide_one_pair(&cut, &decide, x, y))
            .collect()
    })
}

/// [`decide_pairs_until_cut`] on the current rayon pool (the unit test pins one thread).
fn decide_pairs_until_cut_here<F>(
    pairs: &[(&str, &str)],
    decide: F,
) -> Result<PairVerdicts, ReasonError>
where
    F: Fn(&str, &str) -> Result<PairVerdict, ReasonError> + Sync,
{
    let cut = std::sync::atomic::AtomicBool::new(false);
    let _aside = (
        crate::case_split_limit::aside(),
        crate::check_limit::enter(None),
    );
    pairs
        .par_iter()
        .filter_map(|&(x, y)| decide_one_pair(&cut, &decide, x, y))
        .collect()
}

/// One step of [`decide_pairs_until_cut`]: `None` once some check was cut.
fn decide_one_pair<F>(
    cut: &std::sync::atomic::AtomicBool,
    decide: &F,
    x: &str,
    y: &str,
) -> Option<Result<DecidedPair, ReasonError>>
where
    F: Fn(&str, &str) -> Result<PairVerdict, ReasonError>,
{
    if cut.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    let d = decide(x, y);
    if matches!(d, Ok(PairVerdict::Cut)) {
        cut.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    Some(d.map(|d| ((x.to_owned(), y.to_owned()), d)))
}

/// Realize every declared individual: compute entailed types and the
/// most-specific named classes per individual.
///
/// Algorithm (naive):
/// 1. Classify the ontology once to obtain the subclass matrix.
/// 2. For each individual, run an instance check against every
///    (satisfiable) class.
/// 3. From each individual's entailed-type set, prune classes that
///    have a strict subclass also in the set — leaving only the
///    Hasse leaves.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn realize<A: ForIRI>(ontology: &SetOntology<A>) -> Result<Realization, ReasonError> {
    let internal = convert_ontology(ontology)?;
    realize_internal(&internal)
}

/// Saturation-only realization. Skips every tableau probe (both
/// during classification and during per-individual type inference)
/// and reports only the type assignments derivable from the EL
/// closure and told class assertions.
///
/// Returns a sound under-approximation of [`realize`]: every
/// `(individual, class)` pair reported is genuinely entailed, but
/// memberships that need tableau reasoning to confirm
/// (cardinality, disjunction-with-clash, …) are missed. On large
/// mostly-EL workloads this is dramatically faster than [`realize`]
/// — symmetric to [`crate::classify_saturation_only`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn realize_saturation_only<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<Realization, ReasonError> {
    let internal = convert_ontology(ontology)?;
    realize_saturation_only_internal(&internal)
}

/// Internal entry point for [`realize_saturation_only`]. Skips
/// every tableau probe.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn realize_saturation_only_internal(
    internal: &InternalOntology,
) -> Result<Realization, ReasonError> {
    let hierarchy = classify_saturation_only_internal(internal)?;
    // #310: the classification proved the KB inconsistent.
    if crate::sat_inconsistency_all_surfaces_enabled() && hierarchy.stats().inconsistent {
        return Err(ReasonError::Inconsistent);
    }
    // Enumerated over the FULL class-id space, so `enumerate()` below yields a
    // genuine `ClassId` index (the DKey filter that makes `classify`'s report
    // vector shorter is deliberately NOT applied here — applying it before the
    // `enumerate` would alias the two spaces, which is the classify.rs bug).
    // Consequence: `class_iris` DOES contain `urn:rustdl-dkey:` entries and
    // `unsat` does not remove them, so a `DKey` can reach the candidate-type
    // probe. Unreproduced; see the note in `realize_via_saturation_internal`.
    let class_iris: Vec<String> = (0..internal.vocabulary.num_classes())
        .map(|i| {
            internal
                .vocabulary
                .class_iri(ClassId::new(
                    u32::try_from(i).expect("class count fits in u32"),
                ))
                .to_owned()
        })
        .collect();
    let unsat: HashSet<&str> = hierarchy.unsatisfiable_classes().into_iter().collect();
    let satisfiable: Vec<(usize, &str)> = class_iris
        .iter()
        .enumerate()
        // Drop the synthetic `DKey(range)` filler classes of the data lowering. They
        // live INSIDE the class vocabulary (see `ReportedClasses` in classify.rs), so
        // the `< num_user_classes` bound does not exclude them and `unsat` does not
        // either — `ore_ont_16372` reported `urn:rustdl-dkey:f:*:e:*:e` as an entailed
        // type for 23 individuals, i.e. 23 of 23 type pairs, in `types` AND
        // `direct_types`. Filtering HERE (after `enumerate`) keeps the index a genuine
        // `ClassId`, which is the aliasing bug #68 fixed; filtering `class_iris` itself
        // would reintroduce it.
        .filter(|(_, iri)| !owl_dl_core::is_hidden_class_iri(iri))
        .filter(|(_, iri)| !unsat.contains(iri.as_str()))
        .map(|(i, iri)| (i, iri.as_str()))
        .collect();

    let individual_iris: Vec<String> = (0..internal.vocabulary.num_individuals())
        .map(|i| {
            internal
                .vocabulary
                .individual_iri(IndividualId::new(
                    u32::try_from(i).expect("individual count fits in u32"),
                ))
                .to_owned()
        })
        .collect();

    let closure = saturate(internal);
    let told_index = ToldIndex::build(internal);

    let per_individual: Vec<IndivResult> =
        crate::par_map_collect(0..individual_iris.len(), |idx| {
            let individual_id =
                IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
            let mut types: Vec<&str> = Vec::new();
            for (class_idx, class_iri) in &satisfiable {
                let class_id = ClassId::new(u32::try_from(*class_idx).expect("class fits in u32"));
                if instance_check_closure_only(&closure, class_id, told_index.of(individual_id)) {
                    types.push(class_iri);
                }
            }
            let leaves: Vec<String> = types
                .iter()
                .filter(|&&cls| {
                    !types.iter().any(|&other| {
                        other != cls
                            && hierarchy.is_subclass(other, cls)
                            && !hierarchy.is_subclass(cls, other)
                    })
                })
                .map(|s| (*s).to_owned())
                .collect();
            let types_owned: Vec<String> = types.into_iter().map(str::to_owned).collect();
            (types_owned, leaves)
        });
    let mut entailed_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut most_specific_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut named_individual_iris: Vec<String> = Vec::new();
    let mut direct_types_unverified = false;
    for (iri, (types_owned, leaves)) in individual_iris.iter().zip(per_individual) {
        if iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX) {
            continue;
        }
        // No tableau here by contract: an undecided pair stays undecided.
        let (leaves, unverified) = verified_leaves(&leaves, &hierarchy, &PairVerdicts::new());
        direct_types_unverified |= unverified;
        named_individual_iris.push(iri.clone());
        entailed_types.insert(iri.clone(), types_owned);
        most_specific_types.insert(iri.clone(), leaves);
    }
    Ok(Realization {
        individuals: named_individual_iris,
        entailed_types,
        most_specific_types,
        // Saturation-only path: closure lookups only, no probe to cut.
        incomplete: false,
        witness_prune_active: false,
        witness_prune_reasons: WitnessPruneReasons::default(),
        // No tableau on this path by contract, so an undecided pair stays undecided.
        direct_types_unverified,
        // #583: the saturation-only realize runs no check.
        direct_types_depth_capped: false,
        relies_on_trusted_consistency: hierarchy.stats().relies_on_trusted_consistency,
        string_check_incomplete: 0,
        // No tableau probe runs on this path, so no likely-bug `NoVerdict` (#493).
        no_verdict: false,
        // Nor a depth cut (#510).
        depth_capped: false,
        complex_disjoint_unverified: 0,
    })
}

/// True iff `class` (a `ClassAssertion` body) is captured EXACTLY by
/// [`saturate_for_realize`]'s atomic-operand seeding — i.e. it is atomic,
/// `⊤`, or a conjunction thereof. A body carrying `∃`/`∀`/nominal/cardinality/
/// `¬` would be under-captured (the seeding drops the non-atomic operands), so
/// such inputs must fall back to the complete tableau path.
fn class_body_realize_safe(class: ConceptId, pool: &ConceptPool) -> bool {
    owl_dl_core::nesting::deep(|| match pool.get(class) {
        ConceptExpr::Atomic(_) | ConceptExpr::Top => true,
        ConceptExpr::And(ops) => ops.iter().all(|op| class_body_realize_safe(*op, pool)),
        _ => false,
    })
}

/// Is `internal` realized COMPLETELY (== the tableau) by the saturation fast
/// path? Two conditions:
///
/// 1. The `TBox` is in the saturator-complete fragment — reusing `classify`'s
///    proven gates (`is_pure_el` / `saturator_complete_fragment` for the no-`ABox`
///    case, or the `ABox`-admitting Lever-1 `tbox_only_saturator_eligible`, which
///    also excludes nominals).
/// 2. Every `ABox` axiom is a shape [`saturate_for_realize`] captures exactly:
///    atomic/⊓ `ClassAssertion` and non-inverse `ObjectPropertyAssertion`.
///    `NegativeObjectPropertyAssertion` is seeded by [`saturate_for_realize`] as
///    `{a} ⊓ ∃r.{b} ⊑ ⊥` (#536), so an inconsistency it causes makes a stand-in unsat.
///    `DifferentIndividuals` adds no type and cannot clash here: no equality between
///    named individuals is derivable on this fragment. `SameIndividual` (needs type-merge across
///    individuals) and inverse-role assertions are NOT captured ⟹ fall back.
///
/// Unlike `classify`, realize CANNOT admit arbitrary `ABox` shapes: the `ABox` is
/// load-bearing for individual types, whereas it is irrelevant to class
/// subsumption.
pub(crate) fn realize_saturation_eligible(internal: &InternalOntology) -> bool {
    // RUSTDL_REALIZE_SATURATION=0 forces the tableau path (A/B isolation).
    if std::env::var_os("RUSTDL_REALIZE_SATURATION").is_some_and(|v| v == "0") {
        return false;
    }
    let tbox_ok = is_pure_el(internal)
        || (crate::horn_shortcircuit_enabled() && saturator_complete_fragment(internal))
        || tbox_only_saturator_eligible(internal);
    if !tbox_ok {
        return false;
    }
    // A cardinality-style role characteristic can FORCE two named individuals to be
    // equal, and this fast path has no equality folding whatsoever — so it would
    // report each individual's own types and silently omit its twin's.
    //
    // Measured before this guard existed
    // (`docs/known-limitations/realize-drops-derived-individual-equality.md`):
    // `Functional(r) + r(x,y) + r(x,z) ⊨ y = z` gave `y : A` and `z : B` instead of
    // both types for both, while `rustdl individuals` on the SAME file derived
    // `same_groups: [["y","z"]]` — two surfaces of one binary disagreeing, with no
    // `incomplete` field in `realize --json` to signal it.
    //
    // Handled exactly as `SameIndividual` already is, three lines below: refuse the
    // ontology and let the tableau path realize it, since the tableau DOES fold
    // functional-forced equality (verified: it returns both types for both
    // individuals). This is the whole mechanism behind the working asserted case.
    //
    // RESIDUAL, deliberate: the tableau does NOT fold INVERSE-functional-forced
    // equality, so those ontologies stay incomplete — but now consistently on both
    // paths instead of differing between them. That is a separate gap in a different
    // engine (`RUSTDL_INVERSE_FUNC_MERGE` is default-ON in `owl-dl-tableau` yet does
    // not reach these probes) and is tracked in the limitation doc rather than
    // blocking this fix.
    //
    // Narrow by design: the characteristic alone is harmless without ground edges to
    // merge, so this only fires when the ontology ALSO has an
    // `ObjectPropertyAssertion`. Ontologies with a functional role and no ABox edges
    // keep the fast path.
    let has_merge_forcing_characteristic = internal.axioms.iter().any(|ax| {
        matches!(
            ax,
            Axiom::FunctionalRole(_) | Axiom::InverseFunctionalRole(_)
        )
    });
    if has_merge_forcing_characteristic
        && internal
            .axioms
            .iter()
            .any(|ax| matches!(ax, Axiom::ObjectPropertyAssertion { .. }))
    {
        return false;
    }
    internal.axioms.iter().all(|ax| match ax {
        Axiom::ClassAssertion { class, .. } => class_body_realize_safe(*class, &internal.concepts),
        Axiom::ObjectPropertyAssertion { role, .. } => !role.is_inverse(),
        Axiom::SameIndividual(_) => false,
        // Everything else is a TBox axiom already vetted by `tbox_ok`, a
        // NegativeObjectPropertyAssertion (seeded by `saturate_for_realize`, #536), or
        // a DifferentIndividuals (no named equality is derivable on this fragment).
        _ => true,
    })
}

/// Saturation fast-path realization — complete == the tableau on the
/// [`realize_saturation_eligible`] fragment, and TERMINATING (no tableau, no
/// disjunctive search). Materializes each named individual as a nominal class
/// via [`saturate_for_realize`] and reads its entailed named types off the
/// subsumer closure. This is the fix for the issue-#35 realize hang: the
/// exploding `{a} ⊓ ¬C` tableau probe is never invoked on the EL/Horn fragment.
///
/// # Errors
///
/// See [`ReasonError`].
pub(crate) fn realize_via_saturation_internal(
    internal: &InternalOntology,
) -> Result<Realization, ReasonError> {
    // Complete class hierarchy on this fragment (for Hasse-leaf pruning and the
    // unsatisfiable-class filter).
    let hierarchy = classify_saturation_only_internal(internal)?;
    let unsat: HashSet<&str> = hierarchy.unsatisfiable_classes().into_iter().collect();
    let num_user_classes = internal.vocabulary.num_classes();

    let (subsumers, nominal_by_ind) = saturate_for_realize(internal);
    // #310: the KB is inconsistent if the classification says so, or if an
    // individual's stand-in is unsatisfiable (`c : E`, `E ⊑ ⊥`): an individual exists
    // in every model. Without it such a KB realized to an empty answer.
    if crate::sat_inconsistency_all_surfaces_enabled()
        && (hierarchy.stats().inconsistent
            || crate::saturation_says_inconsistent(&subsumers)
            || nominal_by_ind
                .values()
                .any(|&n| subsumers.is_unsatisfiable(n)))
    {
        return Err(ReasonError::Inconsistent);
    }

    let mut entailed_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut most_specific_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut named_individual_iris: Vec<String> = Vec::new();

    for idx in 0..internal.vocabulary.num_individuals() {
        let ind = IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
        let iri = internal.vocabulary.individual_iri(ind).to_owned();
        if iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX) {
            continue;
        }
        // Entailed named types = subsumers of the individual's nominal class,
        // restricted to ids inside the class vocabulary (synthetic Tseitin /
        // nominal ids are ≥ num_user_classes) and to satisfiable classes.
        //
        // NOTE what this does NOT do: `num_user_classes` is
        // `vocabulary.num_classes()`, which COUNTS the synthetic `DKey(range)`
        // filler classes of the integer-facet data lowering — they live INSIDE
        // the class vocabulary, not above it (see `ReportedClasses` in
        // classify.rs). So the `< num_user_classes` bound excludes only
        // Tseitin/nominal synthetics; a `DKey` subsumer would pass straight
        // through and be reported as an entailed type with a
        // `urn:rustdl-dkey:` IRI. No reproducer is known — a `DKey` becomes a
        // subsumer of a VALUE node reached through a role, not of an
        // individual's nominal class — and `unsat` does not filter it either.
        // Left as-is deliberately rather than hardened blind; if you are here
        // because a `urn:rustdl-dkey:` IRI escaped into `realize` output, the
        // fix is a `!owl_dl_core::is_hidden_class_iri(iri)` guard here
        // and at the two `class_iris` builders below.
        let types: Vec<String> = nominal_by_ind
            .get(&ind)
            .map(|&nom| {
                subsumers
                    .subsumers_of(nom)
                    .into_iter()
                    .filter(|c| (c.index() as usize) < num_user_classes)
                    .map(|c| internal.vocabulary.class_iri(c).to_owned())
                    // Synthetic DKey filler classes are inside the class vocabulary,
                    // so the bound above does not exclude them — see the note at the
                    // `satisfiable` builders.
                    .filter(|iri| !owl_dl_core::is_hidden_class_iri(iri))
                    .filter(|iri| !unsat.contains(iri.as_str()))
                    .collect()
            })
            .unwrap_or_default();
        // Filter to Hasse leaves under the classification relation.
        let leaves: Vec<String> = types
            .iter()
            .filter(|cls| {
                !types.iter().any(|other| {
                    other != *cls
                        && hierarchy.is_subclass(other, cls)
                        && !hierarchy.is_subclass(cls, other)
                })
            })
            .cloned()
            .collect();
        named_individual_iris.push(iri.clone());
        entailed_types.insert(iri.clone(), types);
        most_specific_types.insert(iri, leaves);
    }

    Ok(Realization {
        individuals: named_individual_iris,
        entailed_types,
        most_specific_types,
        // Saturation path: no tableau probe runs, so nothing can be cut.
        incomplete: false,
        witness_prune_active: false,
        witness_prune_reasons: WitnessPruneReasons::default(),
        // Types and hierarchy come from one saturation closure on a fragment where
        // it is complete (see the field doc).
        direct_types_unverified: false,
        direct_types_depth_capped: false,
        relies_on_trusted_consistency: hierarchy.stats().relies_on_trusted_consistency,
        string_check_incomplete: 0,
        // No tableau probe runs on this path, so no likely-bug `NoVerdict` (#493).
        no_verdict: false,
        // Nor a depth cut (#510).
        depth_capped: false,
        complex_disjoint_unverified: 0,
    })
}

/// #313 for the instance queries, reusing what they compute anyway instead of the
/// separate [`crate::query_kb_inconsistent`]: the `ABox` saturation, plus the saturator's
/// signal and an unsat individual stand-in (fast path) or `abox_check` (tableau path).
fn instance_query_inconsistent_fast(
    internal: &InternalOntology,
    subsumers: &owl_dl_saturation::Subsumers,
    nominal_by_ind: &HashMap<IndividualId, ClassId>,
) -> bool {
    crate::query_inconsistency_guard_enabled()
        && (crate::abox_saturation::saturate_abox_consistency(internal).clash
            || crate::reflexive_empty_clause_inconsistent(internal)
            || crate::saturation_says_inconsistent(subsumers)
            || nominal_by_ind
                .values()
                .any(|&n| subsumers.is_unsatisfiable(n)))
}

/// See [`instance_query_inconsistent_fast`].
fn instance_query_inconsistent_tableau(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    prepared: &PreparedOntology,
) -> bool {
    crate::query_inconsistency_guard_enabled()
        && (crate::abox_saturation::saturate_abox_consistency(internal).clash
            || crate::reflexive_empty_clause_inconsistent(internal)
            || crate::saturation_says_inconsistent(closure)
            || matches!(
                prepared.abox_verdict(),
                crate::abox_check::AboxVerdict::Inconsistent { .. }
            ))
}

/// True iff the internal ontology contains the axiom `SubClassOf(owl:Thing,
/// owl:Nothing)` (`⊤ ⊑ ⊥`), which makes the entire domain empty and every
/// named class unsatisfiable. O(n) axiom scan; cheap in practice.
fn has_top_subclass_bot(internal: &InternalOntology) -> bool {
    let pool = &internal.concepts;
    internal.axioms.iter().any(|ax| {
        if let Axiom::SubClassOf { sub, sup } = ax {
            matches!(pool.get(*sub), ConceptExpr::Top) && matches!(pool.get(*sup), ConceptExpr::Bot)
        } else {
            false
        }
    })
}

/// Internal entry point.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn realize_internal(internal: &InternalOntology) -> Result<Realization, ReasonError> {
    // #896: the classification and what follows are one command.
    let _limit = crate::check_limit::one_check_limit();
    // #722 stage 3b: the string products this run's range maps cut (nesting-safe).
    let (r, sci) = crate::with_string_check_scope(|| realize_internal_tiers(internal));
    r.map(|r| Realization {
        string_check_incomplete: sci,
        ..r
    })
}

fn realize_internal_tiers(internal: &InternalOntology) -> Result<Realization, ReasonError> {
    let started = Started::now();
    let settled = |r, cut, internal: &InternalOntology| settled(r, cut, internal, &started);
    let Some((weak, full)) = crate::complex_disjoint::tiers(internal) else {
        let (r, cut) = realize_internal_one_tier(internal, None)?;
        return settled(r, cut, internal);
    };
    // #613: the weaker clause set first (main's realization). Its `Inconsistent` is a
    // witnessed clash, so it stands.
    let (w, w_cut) = realize_internal_one_tier(&weak, None)?;
    let unverified = Realization {
        complex_disjoint_unverified: 1,
        ..w.clone()
    };
    let Some(deadline) = crate::complex_disjoint::full_run_deadline(None) else {
        return settled(unverified, w_cut, &weak);
    };
    // Then the full one, under the full tier's budget as a whole-run deadline. Its
    // `Inconsistent` stands too; an uncut realization of it is the answer (its types
    // include every type the weaker KB entails); a cut one, or any other error,
    // keeps the weaker realization, counted.
    match realize_internal_one_tier(&full, Some(deadline)) {
        Err(ReasonError::Inconsistent) => Err(ReasonError::Inconsistent),
        Ok((f, cut)) if !f.incomplete => settled(f, cut, &full),
        // Only for the weaker one's: the full one may have been cut by its own deadline.
        Ok(_) | Err(_) => settled(unverified, w_cut, &weak),
    }
}

/// `r`, realized from `internal`, or what a second try of the classification's pre-check
/// makes of it ([`mod@crate::second_try`]): it runs after the instance probes, so that they
/// count in the time it may take and a tier's deadline does not.
fn settled(
    mut r: Realization,
    cut: Option<PrecheckCut>,
    internal: &InternalOntology,
    started: &Started,
) -> Result<Realization, ReasonError> {
    let Some(late) = second_try(internal, cut, started, None) else {
        return Ok(r);
    };
    let late = late.stats();
    if late.inconsistent {
        if crate::sat_inconsistency_all_surfaces_enabled() {
            return Err(ReasonError::Inconsistent);
        }
    } else {
        r.relies_on_trusted_consistency = late.trusted_after(
            r.relies_on_trusted_consistency,
            cut.is_some_and(|c| c.verified),
            internal,
        );
    }
    Ok(r)
}

/// [`realize_internal`] on one clause set (#613: one tier, or the only run when the
/// ontology has no complex-disjointness fallback site). `deadline` bounds the whole
/// run (the full tier's budget); a run it cuts is `incomplete`.
fn realize_internal_one_tier(
    internal: &InternalOntology,
    deadline: Option<std::time::Instant>,
) -> Result<(Realization, Option<PrecheckCut>), ReasonError> {
    // Inconsistency short-circuit. On an inconsistent ontology every individual
    // is vacuously an instance of every class, so the per-(individual, class)
    // `{a} ⊓ ¬C` probe loop below is both wrong to report as a meaningful
    // realization AND, on a *deep* inconsistency, a pathological stall: the
    // sound ABox-saturation pre-check catches such clashes cheaply (it is what
    // makes `is_consistent` fast on `family.ofn`), but classify's own pattern
    // checks do not, so realize would otherwise classify it as "consistent",
    // see a large satisfiable-class set, and grind slow probes over an ABox that
    // never cheaply clashes. Erroring here matches the sibling
    // `materialize_{object,data}_property_assertions` convention. The check is a
    // sound under-approximation — `clash` is only ever set when the ontology is
    // genuinely inconsistent — so a consistent ontology falls straight through
    // to the unchanged realization paths below.
    if crate::abox_saturation::saturate_abox_consistency(internal).clash {
        return Err(ReasonError::Inconsistent);
    }
    // TBox-level global inconsistency (`⊤ ⊑ ⊥`): the ABox-saturation check
    // above handles ABox-sourced clashes; this cheap O(n) scan catches the
    // pure-TBox empty-domain axiom that `abox_saturation` misses (it only
    // processes atomic-LHS SubClassOf). Without this, realize silently returns
    // an empty realization instead of the `Err(Inconsistent)` convention.
    if has_top_subclass_bot(internal) {
        return Err(ReasonError::Inconsistent);
    }
    // Fast path: on the saturator-complete fragment (EL/Horn TBox + simple
    // ABox) realize completely via saturation, never touching the tableau —
    // whose `{a} ⊓ ¬C` disjunctive search can explode on defined-class +
    // property-domain + property-assertion inputs (issue #35).
    if realize_saturation_eligible(internal) {
        return realize_via_saturation_internal(internal).map(|r| (r, None));
    }
    realize_tableau_internal_until(internal, deadline)
}

/// #430: where realize's pseudo-model witness came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WitnessSource {
    /// Classify's inconsistency pre-check (route 2) handed over its `Sat` model.
    Precheck,
    /// Realize built its own under `RUSTDL_PSEUDO_MODEL_WITNESS_MS`.
    Built,
    /// No witness: every pair takes the normal probe path.
    None,
}

/// #430: the witness realize prunes with, and where it came from.
struct WitnessChoice {
    witness: Option<crate::WedgeWitness>,
    source: WitnessSource,
    /// The pre-check's model was dropped for its length (see [`choose_witness`]).
    dropped_capture: bool,
}

/// #430: takes the pre-check's model when it has one type set per individual, else the
/// one `build` returns. A witness of any other length is indexed against another
/// individual numbering and would prune the wrong individual's types, so it is dropped:
/// a dropped capture falls back to `build`, and a wrong-length build leaves no witness.
fn choose_witness(
    precheck: Option<crate::WedgeWitness>,
    individuals: usize,
    build: impl FnOnce() -> Option<crate::WedgeWitness>,
) -> WitnessChoice {
    let fits = |w: &crate::WedgeWitness| w.0.len() == individuals;
    let dropped_capture = precheck.as_ref().is_some_and(|w| !fits(w));
    if let Some(w) = precheck.filter(|w| fits(w)) {
        return WitnessChoice {
            witness: Some(w),
            source: WitnessSource::Precheck,
            dropped_capture,
        };
    }
    match build().filter(|w| fits(w)) {
        Some(w) => WitnessChoice {
            witness: Some(w),
            source: WitnessSource::Built,
            dropped_capture,
        },
        None => WitnessChoice {
            witness: None,
            source: WitnessSource::None,
            dropped_capture,
        },
    }
}

/// The sound+complete tableau realization path — one `{a} ⊓ ¬C` satisfiability
/// probe per (individual, satisfiable-class) pair. Used off the saturation
/// fast-path fragment (and directly in the fast-path-vs-tableau identity test).
/// Bounds each per-pair probe via `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`
/// (default [`DEFAULT_REALIZE_PAIR_TIMEOUT_MS`]) so a genuinely-hard SROIQ
/// input degrades to a sound under-approximation instead of hanging (restores
/// the caller-side bound removed in 0.3.18). Set the env var to `0` to opt out
/// (unbounded).
///
/// # Errors
///
/// See [`ReasonError`].
#[cfg(test)]
pub(crate) fn realize_tableau_internal(
    internal: &InternalOntology,
) -> Result<Realization, ReasonError> {
    realize_tableau_internal_until(internal, None).map(|(r, _)| r)
}

/// #613: a realization the whole-run `deadline` cut: `incomplete`, and discarded by
/// [`realize_internal`] for the weaker tier's.
fn realize_cut() -> Realization {
    Realization {
        incomplete: true,
        ..Realization::default()
    }
}

/// [`realize_tableau_internal`] with a whole-run `deadline` (#613's full tier): the
/// classification and every probe are bounded by it, and once it passes the run
/// returns [`realize_cut`].
fn realize_tableau_internal_until(
    internal: &InternalOntology,
    deadline: Option<std::time::Instant>,
) -> Result<(Realization, Option<PrecheckCut>), ReasonError> {
    let _inverse = owl_dl_saturation::InverseDeadline::enter(deadline);
    let expired = || deadline.is_some_and(|d| std::time::Instant::now() >= d);
    let pair_deadline_ms: Option<u64> = realize_pair_timeout_ms_from_env();

    // Use the top-down classifier — the same default as the public
    // `classify` entry. The N² pair-sweep that this previously
    // called (`classify_internal`) DNFs on real ontologies and
    // forced any realize call on SIO-scale inputs to time out
    // before per-individual probing ever started.
    // Bound the classify step with the same per-pair budget that realize
    // already applies to its own probe loop.  An unbounded classify could hang
    // here on one hard class-subsumption pair before the per-individual loop
    // ever starts (verified: ore_ont_14379 DNF → completes with this bound).
    // A cut pair is a sound under-approximation (MISS, never a false
    // subsumption); at worst it makes `most_specific_types` less minimal, but
    // every reported type is still a genuine type. `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`
    // ⟹ `pair_deadline_ms = None` ⟹ unbounded (opt-out preserved).
    //
    // #430: classify's inconsistency pre-check hands back its wedge model, when it
    // has one, as the pseudo-model witness below.
    let mut precheck_witness = None;
    let (hierarchy, cut) = classify_top_down_internal_capturing(
        internal,
        None,
        pair_deadline_ms.map(std::time::Duration::from_millis),
        deadline,
        (pseudo_model_enabled() && crate::realize_witness_from_precheck_enabled())
            .then_some(&mut precheck_witness),
    )?;
    if expired() {
        return Ok((realize_cut(), cut));
    }
    // #310: classify's inconsistency pre-check (saturator signal, `ABox` saturation,
    // the `ABox`-seeded wedge) proved the KB inconsistent; it then marks every class
    // unsat, so the probe loop below would realize nothing and report it complete.
    if crate::sat_inconsistency_all_surfaces_enabled() && hierarchy.stats().inconsistent {
        return Err(ReasonError::Inconsistent);
    }
    // Full class-id space — see the note in `realize_saturation_only_internal`:
    // `enumerate()` must stay aligned with `ClassId`, so no DKey filter here,
    // and `class_iris` therefore includes `urn:rustdl-dkey:` entries.
    let class_iris: Vec<String> = (0..internal.vocabulary.num_classes())
        .map(|i| {
            internal
                .vocabulary
                .class_iri(ClassId::new(
                    u32::try_from(i).expect("class count fits in u32"),
                ))
                .to_owned()
        })
        .collect();
    // Unsatisfiable classes are entailed by every individual under
    // any inconsistent slice — skip the per-individual check there;
    // we test only satisfiable classes.
    let unsat: HashSet<&str> = hierarchy.unsatisfiable_classes().into_iter().collect();
    let satisfiable: Vec<(usize, &str)> = class_iris
        .iter()
        .enumerate()
        // Drop the synthetic `DKey(range)` filler classes of the data lowering. They
        // live INSIDE the class vocabulary (see `ReportedClasses` in classify.rs), so
        // the `< num_user_classes` bound does not exclude them and `unsat` does not
        // either — `ore_ont_16372` reported `urn:rustdl-dkey:f:*:e:*:e` as an entailed
        // type for 23 individuals, i.e. 23 of 23 type pairs, in `types` AND
        // `direct_types`. Filtering HERE (after `enumerate`) keeps the index a genuine
        // `ClassId`, which is the aliasing bug #68 fixed; filtering `class_iris` itself
        // would reintroduce it.
        .filter(|(_, iri)| !owl_dl_core::is_hidden_class_iri(iri))
        .filter(|(_, iri)| !unsat.contains(iri.as_str()))
        .map(|(i, iri)| (i, iri.as_str()))
        .collect();

    let individual_iris: Vec<String> = (0..internal.vocabulary.num_individuals())
        .map(|i| {
            internal
                .vocabulary
                .individual_iri(IndividualId::new(
                    u32::try_from(i).expect("individual count fits in u32"),
                ))
                .to_owned()
        })
        .collect();

    let closure = saturate(internal);
    let prepared = PreparedOntology::from_internal(internal.clone())?;

    // Pseudo-model shortcut (Task 3): ONE `ABox` witness model per call. #430: it
    // is the model classify's pre-check already built when there is one;
    // otherwise it is built here, once, under a bounded deadline (never
    // unbounded — see `pseudo_model_witness_deadline_from_env`'s doc). `None`
    // (flag off, `Stalled`/deadline hit, or no wedge-consistency cache — see
    // `pseudo_model_enabled`'s coupling note) ⇒ every pair below takes the
    // unchanged normal path, so this can only ever skip probes, never
    // change a verdict.
    let choice = if pseudo_model_enabled() {
        choose_witness(precheck_witness, individual_iris.len(), || {
            prepared.realize_base_model_types(Some(pseudo_model_witness_deadline_from_env()))
        })
    } else {
        WitnessChoice {
            witness: None,
            source: WitnessSource::None,
            dropped_capture: false,
        }
    };
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!(
            "realize: pseudo-model witness {}{}",
            match choice.source {
                WitnessSource::Precheck => "from the classify pre-check",
                WitnessSource::Built => "built here",
                WitnessSource::None => "none",
            },
            if choice.dropped_capture {
                " (the pre-check's model had the wrong length and was dropped)"
            } else {
                ""
            }
        );
    }
    let (base_model, witness_prune_reasons): (Option<Vec<HashSet<ClassId>>>, WitnessPruneReasons) =
        match choice.witness {
            Some((types, reasons)) => (Some(types), reasons),
            None => (None, WitnessPruneReasons::default()),
        };

    // Per-individual realization is independent across individuals
    // (each builds a fresh tableau context per class probe via
    // `prepared.decide_with_deadline` / `decide_raw`). Parallelise the outer loop with rayon; the
    // hierarchy / closure / prepared snapshot is shared read-only.
    let told_index = ToldIndex::build(internal);
    let per_individual: Result<Vec<IndivResultReporting>, ReasonError> =
        crate::par_map_collect(0..individual_iris.len(), |idx| {
            let individual_id =
                IndividualId::new(u32::try_from(idx).expect("individual count fits in u32"));
            let base_types = base_model.as_ref().and_then(|m| m.get(idx));
            let mut types: Vec<&str> = Vec::new();
            // Any cut probe for this individual makes its type set possibly short.
            let mut cuts = RowCuts::default();
            for (class_idx, class_iri) in &satisfiable {
                if expired() {
                    cuts.cut = true;
                    break;
                }
                let class_id = ClassId::new(u32::try_from(*class_idx).expect("class fits in u32"));
                let pair_deadline = pair_deadline_ms
                    .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
                let pair_deadline = match (pair_deadline, deadline) {
                    (Some(p), Some(d)) => Some(p.min(d)),
                    (p, d) => p.or(d),
                };
                let probe = instance_check_reporting(
                    &closure,
                    &prepared,
                    class_id,
                    individual_id,
                    told_index.of(individual_id),
                    pair_deadline,
                    base_types,
                )?;
                // #510: `probe.depth_capped` was read on this rayon worker right after
                // its own probe (`instance_check_reporting`), so it is this probe's.
                cuts.record(probe);
                if probe.is_instance {
                    types.push(class_iri);
                }
            }
            // Filter to Hasse leaves under the classification relation.
            let leaves: Vec<String> = types
                .iter()
                .filter(|&&cls| {
                    !types.iter().any(|&other| {
                        other != cls
                            && hierarchy.is_subclass(other, cls)
                            && !hierarchy.is_subclass(cls, other)
                    })
                })
                .map(|s| (*s).to_owned())
                .collect();
            let types_owned: Vec<String> = types.into_iter().map(str::to_owned).collect();
            Ok((types_owned, leaves, cuts))
        });
    let per_individual = per_individual?;
    if expired() {
        return Ok((realize_cut(), cut));
    }
    // #388: the hierarchy can cut a pair or trust a wedge `Sat`, so a most-specific
    // set can list a superclass of another listed type. Check those pairs.
    let verdicts = if crate::realize_verify_direct_enabled() {
        let leaf_sets: Vec<&[String]> = individual_iris
            .iter()
            .zip(&per_individual)
            .filter(|(iri, _)| !iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX))
            .map(|(_, (_, leaves, _))| leaves.as_slice())
            .collect();
        verify_co_leaf_pairs(
            internal,
            &prepared,
            &hierarchy,
            &leaf_sets,
            pair_deadline_ms,
        )?
    } else {
        (PairVerdicts::new(), false, false)
    };
    let (verdicts, pairs_no_verdict, pairs_depth_capped) = verdicts;
    // #493: the likely-bug `NoVerdict` from the realize classification (#471's
    // convention for surfaces that classify first), the instance probes and #388's
    // checks. Anonymous individuals' probes count: this is a bug signal, not a row.
    let no_verdict = hierarchy.stats().no_verdict_pairs > 0 || pairs_no_verdict;
    let mut entailed_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut most_specific_types: HashMap<String, Vec<String>> = HashMap::new();
    let mut named_individual_iris: Vec<String> = Vec::new();
    // Any cut probe on a named row makes the whole realization possibly short.
    let mut cuts = RowCuts::default();
    let mut direct_types_unverified = false;
    for (iri, (types_owned, leaves, row)) in individual_iris.iter().zip(per_individual) {
        let anonymous = iri.starts_with(owl_dl_core::convert::ANON_IRI_PREFIX);
        cuts.merge(row, anonymous);
        if anonymous {
            continue;
        }
        let (leaves, unverified) = verified_leaves(&leaves, &hierarchy, &verdicts);
        direct_types_unverified |= unverified;
        named_individual_iris.push(iri.clone());
        entailed_types.insert(iri.clone(), types_owned);
        most_specific_types.insert(iri.clone(), leaves);
    }

    let r = Realization {
        individuals: named_individual_iris,
        entailed_types,
        most_specific_types,
        // `base_model.is_some()` is exactly "the prune was in play": it is `None`
        // whenever the flag is off, the witness build stalled, or there is no
        // wedge-consistency cache, and in each of those cases every pair took the
        // unchanged probe path.
        witness_prune_active: base_model.is_some(),
        witness_prune_reasons,
        direct_types_unverified,
        // #583: only with the field it qualifies.
        direct_types_depth_capped: direct_types_unverified && pairs_depth_capped,
        relies_on_trusted_consistency: hierarchy.stats().relies_on_trusted_consistency,
        string_check_incomplete: 0,
        // #493: a likely-bug cut is a cut too, whatever row it hit (anonymous rows
        // are not published, so `incomplete` alone would miss them).
        incomplete: cuts.cut || cuts.no_verdict || no_verdict,
        no_verdict: cuts.no_verdict || no_verdict,
        depth_capped: cuts.depth_capped,
        complex_disjoint_unverified: 0,
    };
    Ok((r, cut))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use std::io::Cursor;

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// #525: `ToldIndex::of` equals the old per-pair scan (`told_classes_of`) for every
    /// individual, order and duplicates included, on the converted axiom order, the
    /// reversed order (every assertion before its domain/range: the build must be two
    /// passes) and a doubled axiom list. The fixtures cover direct assertions, domain and
    /// range, an inverse assertion, a self-loop, an inverse-role domain/range (the
    /// `is_inverse` filters), a sub-role (exact role id only) and an individual with none.
    #[test]
    fn told_index_equals_the_per_pair_scan() {
        let fixtures = [
            "ClassAssertion(:A :a) ClassAssertion(:B :a) ClassAssertion(:A :b)",
            "ObjectPropertyAssertion(:r :a :b) ObjectPropertyDomain(:r :D) \
             ObjectPropertyRange(:r :R) ObjectPropertyDomain(:r :A)",
            "ObjectPropertyDomain(:r :D) ObjectPropertyRange(:r :R) \
             ObjectPropertyAssertion(ObjectInverseOf(:r) :a :b) ObjectPropertyAssertion(:r :c :c)",
            "ObjectPropertyDomain(:r :D) ObjectPropertyAssertion(:r :a :b) \
             ObjectPropertyAssertion(:r :a :c) ClassAssertion(:D :a) ObjectPropertyAssertion(:r :a :b)",
            "ObjectPropertyDomain(ObjectInverseOf(:r) :D) ObjectPropertyRange(ObjectInverseOf(:r) :R) \
             ObjectPropertyAssertion(:r :a :b) ObjectPropertyDomain(:s :A) \
             SubObjectPropertyOf(:r :s) ObjectPropertyRange(:r :B)",
        ];
        for (k, body) in fixtures.iter().enumerate() {
            let src = format!(
                "Prefix(:=<http://ex/#>)\nOntology(<http://ex/o>\n\
                 Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))\n\
                 Declaration(Class(:R)) Declaration(ObjectProperty(:r)) \
                 Declaration(ObjectProperty(:s))\n\
                 Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
                 Declaration(NamedIndividual(:c)) Declaration(NamedIndividual(:d))\n{body}\n)\n"
            );
            let converted = owl_dl_core::convert::convert_ontology(&parse(&src)).expect("convert");
            // `convert_ontology` sorts the axioms (domain/range before assertions) and the
            // parser dedups, so the converted order alone cannot exercise "a domain after
            // its assertion" or true duplicates. Also check the reversed order (every
            // assertion before its domain: a single-pass build fails here) and a doubled
            // axiom list (genuine duplicates).
            let mut reversed = converted.clone();
            reversed.axioms.reverse();
            let mut doubled = converted.clone();
            doubled.axioms.extend(converted.axioms.clone());
            for (variant, internal) in [
                ("converted", &converted),
                ("reversed", &reversed),
                ("doubled", &doubled),
            ] {
                let index = ToldIndex::build(internal);
                let n = internal.vocabulary.num_individuals();
                assert!(n >= 4, "fixture {k}: individuals declared");
                for idx in 0..n {
                    let ind = IndividualId::new(u32::try_from(idx).expect("fits"));
                    assert_eq!(
                        index.of(ind),
                        told_classes_of(internal, ind).as_slice(),
                        "fixture {k} ({variant}), individual {}",
                        internal.vocabulary.individual_iri(ind)
                    );
                }
            }
        }
    }

    /// #510: a `NoVerdict` signal is never also reported as a depth cut (classify's
    /// `record_cut_probe` keeps the two apart the same way), and a plain cut keeps the cause.
    #[test]
    fn a_cut_probe_s_depth_flag_excludes_no_verdict() {
        let p = InstanceProbe::cut(true, true, false);
        assert!(p.cut && p.no_verdict && !p.depth_capped, "{p:?}");
        let p = InstanceProbe::cut(false, true, false);
        assert!(p.cut && !p.no_verdict && p.depth_capped, "{p:?}");
        let p = InstanceProbe::cut(false, false, false);
        assert!(p.cut && !p.no_verdict && !p.depth_capped, "{p:?}");
    }

    /// #510 (C): a cut has at most one cause among `no_verdict`, `depth_capped` and
    /// `depth_cap_hit`, and a hit alone is reported as one.
    #[test]
    fn a_cut_probe_s_depth_cap_hit_is_its_only_cause() {
        for no_verdict in [false, true] {
            for depth_capped in [false, true] {
                for hit in [false, true] {
                    let p = InstanceProbe::cut(no_verdict, depth_capped, hit);
                    let causes = [p.no_verdict, p.depth_capped, p.depth_cap_hit];
                    assert!(p.cut && causes.iter().filter(|&&c| c).count() <= 1, "{p:?}");
                    assert_eq!(
                        p.depth_cap_hit,
                        hit && !no_verdict && !depth_capped,
                        "{p:?}"
                    );
                }
            }
        }
        assert!(!InstanceProbe::decided(false).depth_cap_hit);
    }

    /// #510 (2b): the deep retry's outcomes. Its `NoVerdict` is #462's signal whatever
    /// the stall flag says (this test never sets it, so a mapping through
    /// `no_verdict_is_a_bug` fails here), and its stop is never a depth cut.
    #[test]
    fn the_deep_retry_maps_every_outcome() {
        let p = depth_retry_probe(Ok(Some(false))).expect("a retry outcome");
        assert_eq!(
            p,
            InstanceProbe::decided(true),
            "unsat {{a}} ⊓ ¬C: an instance"
        );
        let p = depth_retry_probe(Ok(Some(true))).expect("a retry outcome");
        assert_eq!(p, InstanceProbe::decided(false), "sat: not an instance");
        let p = depth_retry_probe(Ok(None)).expect("a retry outcome");
        assert!(
            p.cut && !p.no_verdict && !p.depth_capped && !p.is_instance,
            "{p:?}"
        );
        assert!(
            !crate::last_probe_stalled(),
            "precondition: no stall recorded"
        );
        let p = depth_retry_probe(Err(ReasonError::NoVerdict)).expect("a retry outcome");
        assert!(
            p.cut && p.no_verdict && !p.depth_capped && !p.is_instance,
            "{p:?}"
        );
        assert!(matches!(
            depth_retry_probe(Err(ReasonError::Inconsistent)),
            Err(ReasonError::Inconsistent)
        ));
    }

    /// #510: realize folds each individual's probe cuts so that `depth_capped` counts
    /// only named rows, as `incomplete` does, and so implies it; `no_verdict` counts
    /// anonymous rows too (#493). Every shape of row, named and anonymous.
    #[test]
    fn realize_s_row_fold_keeps_depth_capped_within_incomplete() {
        let row = |probes: &[InstanceProbe]| {
            let mut r = RowCuts::default();
            for p in probes {
                r.record(*p);
            }
            r
        };
        let decided = InstanceProbe::decided(false);
        let depth = InstanceProbe::cut(false, true, false);
        let deadline = InstanceProbe::cut(false, false, false);
        let bug = InstanceProbe::cut(true, true, false);
        let rows = [
            row(&[]),
            row(&[decided]),
            row(&[decided, depth]),
            row(&[deadline]),
            row(&[bug]),
            row(&[deadline, depth]),
            row(&[bug, depth]),
        ];
        let flags = |c: RowCuts| (c.cut, c.no_verdict, c.depth_capped);
        // One row folded in, named and anonymous: (cut, no_verdict, depth_capped).
        let named = [
            (false, false, false),
            (false, false, false),
            (true, false, true),
            (true, false, false),
            (true, true, false),
            (true, false, true),
            (true, true, true),
        ];
        for (r, want) in rows.iter().zip(named) {
            let mut acc = RowCuts::default();
            acc.merge(*r, false);
            assert_eq!(flags(acc), want, "named {r:?}");
            let mut acc = RowCuts::default();
            acc.merge(*r, true);
            assert_eq!(flags(acc), (false, want.1, false), "anonymous {r:?}");
        }
        // Every pair of rows, in every named/anonymous mix: depth implies a cut.
        for a in rows {
            for b in rows {
                for (an, bn) in [(false, false), (false, true), (true, false), (true, true)] {
                    let mut acc = RowCuts::default();
                    acc.merge(a, an);
                    acc.merge(b, bn);
                    assert!(
                        !acc.depth_capped || acc.cut,
                        "{a:?} {an} / {b:?} {bn}: {acc:?}"
                    );
                }
            }
        }
    }

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// #388 drop rule over a hierarchy that relates nothing (X, Y, Z declared only),
    /// so every verdict comes from the map.
    fn flat_hierarchy() -> crate::Classification {
        crate::classify(&parse(&format!(
            "{HEADER}Ontology(<http://rustdl.test/t>\n\
             Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:Z))\n)\n"
        )))
        .expect("classify")
    }

    fn iri(c: &str) -> String {
        format!("http://rustdl.test/{c}")
    }

    fn verdicts(rows: &[(&str, &str, PairVerdict)]) -> PairVerdicts {
        rows.iter()
            .map(|&(x, y, d)| ((iri(x), iri(y)), d))
            .collect()
    }

    fn leaves(cs: &[&str]) -> Vec<String> {
        cs.iter().map(|c| iri(c)).collect()
    }

    /// The verdict's direction through the real check: with a told `X ⊑ Y`, the
    /// pair `(X, Y)` is proven and `(Y, X)` refuted. Swapped, the drop rule would
    /// remove `X`, the more specific type.
    #[test]
    fn a_told_subclass_is_proven_one_way_and_refuted_the_other() {
        let internal = convert_ontology(&parse(&format!(
            "{HEADER}Ontology(<http://rustdl.test/t>\n\
             Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:C))\n\
             Declaration(Class(:D)) Declaration(ObjectProperty(:r))\n\
             SubClassOf(:C ObjectAllValuesFrom(:r :D))\n\
             SubClassOf(:X :Y)\n)\n"
        )))
        .expect("convert");
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
        let (x, y) = (iri("X"), iri("Y"));
        for deadline in [Some(750), None] {
            assert_eq!(
                subsumption_verdict(&internal, &prepared, &x, &y, deadline).expect("x ⊑ y"),
                (PairVerdict::Proven, false, false)
            );
            assert_eq!(
                subsumption_verdict(&internal, &prepared, &y, &x, deadline).expect("y ⊑ x"),
                (PairVerdict::Refuted, false, false)
            );
        }
    }

    /// #510 (C), Σ7: `decide_capturing` clears this thread's `depth_cap_hit` before its
    /// fast exit, so a probe whose deadline was already spent never reports the previous
    /// probe's hit. The stale value is planted directly: no fixture can order a hit probe
    /// and an expired-deadline probe on one rayon worker deterministically.
    #[test]
    fn an_expired_deadline_probe_does_not_report_the_previous_probe_s_hit() {
        let internal = convert_ontology(&parse(&format!(
            "{HEADER}Ontology(<http://rustdl.test/t>\n\
             Declaration(Class(:C)) Declaration(Class(:D))\n)\n"
        )))
        .expect("convert");
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
        let c = internal.vocabulary.class_id(&iri("C")).expect("C");
        crate::PROBE_DEPTH_CAP_HIT.with(|h| h.set(true));
        let now = std::time::Instant::now();
        let spent = now
            .checked_sub(std::time::Duration::from_secs(1))
            .unwrap_or(now);
        let r = prepared.decide_with_deadline(spent, move |pool| pool.atomic(c));
        assert!(matches!(r, Ok(None)), "the fast exit: {r:?}");
        assert!(
            !crate::last_probe_depth_cap_hit(),
            "a stale hit survived the probe"
        );
    }

    #[test]
    fn a_proven_strict_superclass_is_dropped() {
        use PairVerdict::{Proven, Refuted};
        let h = flat_hierarchy();
        let v = verdicts(&[("X", "Y", Proven), ("Y", "X", Refuted)]);
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y"]), &h, &v);
        assert_eq!(kept, leaves(&["X"]));
        assert!(!unverified);
    }

    #[test]
    fn a_proven_equivalence_keeps_both() {
        use PairVerdict::Proven;
        let h = flat_hierarchy();
        let v = verdicts(&[("X", "Y", Proven), ("Y", "X", Proven)]);
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y"]), &h, &v);
        assert_eq!(kept, leaves(&["X", "Y"]));
        assert!(!unverified);
    }

    #[test]
    fn a_cut_direction_keeps_both_and_is_reported() {
        use PairVerdict::{Cut, Proven, Refuted};
        let h = flat_hierarchy();
        // X ⊑ Y proven but the reverse cut: X ≡ Y is still possible, so keep both.
        let v = verdicts(&[("X", "Y", Proven), ("Y", "X", Cut)]);
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y"]), &h, &v);
        assert_eq!(kept, leaves(&["X", "Y"]));
        assert!(unverified);
        let v = verdicts(&[("X", "Y", Cut), ("Y", "X", Refuted)]);
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y"]), &h, &v);
        assert_eq!(kept, leaves(&["X", "Y"]));
        assert!(unverified);
    }

    #[test]
    fn an_unchecked_pair_is_reported_and_a_refuted_one_is_not() {
        use PairVerdict::Refuted;
        let h = flat_hierarchy();
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y"]), &h, &PairVerdicts::new());
        assert_eq!(kept, leaves(&["X", "Y"]));
        assert!(unverified);
        let v = verdicts(&[("X", "Y", Refuted), ("Y", "X", Refuted)]);
        assert!(!verified_leaves(&leaves(&["X", "Y"]), &h, &v).1);
    }

    /// A dropped type's own undecided pairs do not count: only the remaining set
    /// must be decided.
    #[test]
    fn only_pairs_among_the_kept_types_count() {
        use PairVerdict::{Cut, Proven, Refuted};
        let h = flat_hierarchy();
        let v = verdicts(&[
            ("X", "Y", Proven),
            ("Y", "X", Refuted),
            ("X", "Z", Refuted),
            ("Z", "X", Refuted),
            ("Y", "Z", Cut),
            ("Z", "Y", Cut),
        ]);
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y", "Z"]), &h, &v);
        assert_eq!(kept, leaves(&["X", "Z"]));
        assert!(!unverified);
    }

    /// After the first cut no new check starts, and the skipped pairs still leave
    /// the field set.
    #[test]
    fn checks_stop_at_the_first_cut_and_the_field_stays_set() {
        use PairVerdict::{Cut, Refuted};
        let hier = flat_hierarchy();
        let (x, y, z) = (iri("X"), iri("Y"), iri("Z"));
        let pairs = [
            (x.as_str(), y.as_str()),
            (y.as_str(), x.as_str()),
            (x.as_str(), z.as_str()),
            (z.as_str(), x.as_str()),
        ];
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .build()
            .expect("pool");
        let verdicts = pool
            .install(|| {
                decide_pairs_until_cut_here(&pairs, |_, _| {
                    let call = calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Ok(if call == 0 { Cut } else { Refuted })
                })
            })
            .expect("verdicts");
        let (kept, unverified) = verified_leaves(&leaves(&["X", "Y", "Z"]), &hier, &verdicts);
        assert!(unverified, "an early stop must leave the field set");
        // X/Z was never checked: an individual with only those two types is
        // unverified too, not cleared by the stop.
        assert!(
            verified_leaves(&leaves(&["X", "Z"]), &hier, &verdicts).1,
            "a pair skipped after the cut must stay unverified"
        );
        assert_eq!(kept, leaves(&["X", "Y", "Z"]));
        assert_eq!(calls.into_inner(), 1, "no check starts after the cut");
        assert_eq!(verdicts.len(), 1);
    }

    #[test]
    fn class_assertion_is_an_entailed_instance() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(NamedIndividual(:alice))\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        assert!(
            is_instance_of(&onto, "http://rustdl.test/A", "http://rustdl.test/alice")
                .expect("verdict")
        );
    }

    #[test]
    fn instance_via_subsumption_chain() {
        // A ⊑ B; ClassAssertion(:A :alice) ⇒ alice : B
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:alice))\n\
    SubClassOf(:A :B)\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        assert!(
            is_instance_of(&onto, "http://rustdl.test/B", "http://rustdl.test/alice")
                .expect("verdict")
        );
    }

    #[test]
    fn non_instance_is_rejected() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:alice))\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        assert!(
            !is_instance_of(&onto, "http://rustdl.test/B", "http://rustdl.test/alice")
                .expect("verdict")
        );
    }

    #[test]
    fn instances_of_returns_all_known_members() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    Declaration(NamedIndividual(:carol))\n\
    ClassAssertion(:A :alice)\n\
    ClassAssertion(:A :bob)\n\
)\n"
        ));
        let mut members = instances_of(&onto, "http://rustdl.test/A").expect("verdict");
        members.sort();
        assert_eq!(
            members,
            vec![
                "http://rustdl.test/alice".to_owned(),
                "http://rustdl.test/bob".to_owned(),
            ]
        );
    }

    #[test]
    fn instance_check_via_property_domain() {
        // ObjectPropertyDomain(hasParent, Person);
        // ObjectPropertyAssertion(hasParent, alice, bob) ⇒
        // alice is a Person (subject of an r-edge, r's domain is
        // Person). bob is also a Person via the *range* axiom in
        // the next test.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    ObjectPropertyDomain(:hasParent :Person)\n\
    ObjectPropertyAssertion(:hasParent :alice :bob)\n\
)\n"
        ));
        assert!(
            is_instance_of(
                &onto,
                "http://rustdl.test/Person",
                "http://rustdl.test/alice"
            )
            .expect("verdict")
        );
    }

    #[test]
    fn instance_check_via_property_range() {
        // ObjectPropertyRange(hasParent, Person);
        // hasParent(alice, bob) ⇒ bob is a Person.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    ObjectPropertyRange(:hasParent :Person)\n\
    ObjectPropertyAssertion(:hasParent :alice :bob)\n\
)\n"
        ));
        assert!(
            is_instance_of(&onto, "http://rustdl.test/Person", "http://rustdl.test/bob")
                .expect("verdict")
        );
    }

    /// White-box canary (Task 3, RED before `base_types` exists — this test
    /// only compiles once `instance_check_reporting` gains the param):
    /// the `base_types` prune is a genuine short-circuit that takes
    /// precedence over the `{a} ⊓ ¬C` tableau probe, not a no-op parameter.
    ///
    /// `a : (A ⊔ B)`, `A ⊑ E`, `B ⊑ E` ⇒ `a : E` is entailed by case-split
    /// tableau reasoning, but NOT by the told-closure fast path
    /// (`told_classes_of` only captures atomic `ClassAssertion` bodies, and
    /// here the asserted body is a disjunction). So with `base_types: None`
    /// the function must reach the tableau probe and correctly return
    /// `Ok(true)`. Feeding a deliberately-wrong `base_types` (empty, i.e.
    /// claiming `a` has no `ABox` witness type at all) that EXCLUDES `E`
    /// must flip the answer to `Ok(false)` — proving the prune is consulted
    /// and dominates. (Production callers only ever pass a genuine witness
    /// model's type set, which — per the soundness note on
    /// `instance_check_reporting` — never excludes a genuinely-entailed
    /// class; this test isolates the mechanism with a synthetic input.)
    #[test]
    fn pseudo_model_prune_short_circuits_before_tableau_probe() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:E))\n\
    Declaration(NamedIndividual(:a))\n\
    SubClassOf(:A :E)\n\
    SubClassOf(:B :E)\n\
    ClassAssertion(ObjectUnionOf(:A :B) :a)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let e_id = internal
            .vocabulary
            .class_id("http://rustdl.test/E")
            .expect("E declared");
        let a_id = internal
            .vocabulary
            .individual_id("http://rustdl.test/a")
            .expect("a declared");
        let closure = saturate(&internal);
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepares");

        // Baseline: no witness ⇒ the tableau probe alone correctly derives
        // a:E via the disjunctive case split.
        assert!(
            instance_check_reporting(
                &closure,
                &prepared,
                e_id,
                a_id,
                ToldIndex::build(&internal).of(a_id),
                None,
                None
            )
            .expect("verdict")
            .is_instance,
            "a:E must be entailed via case-split tableau reasoning",
        );

        // A witness claiming `a` has no types at all (E excluded) must
        // short-circuit to `Ok(false)`, overriding the (correct) tableau
        // answer — proof the prune actually fires.
        let empty: HashSet<ClassId> = HashSet::new();
        assert!(
            !instance_check_reporting(
                &closure,
                &prepared,
                e_id,
                a_id,
                ToldIndex::build(&internal).of(a_id),
                None,
                Some(&empty),
            )
            .expect("verdict")
            .is_instance,
            "base_types excluding E must short-circuit to Ok(false)",
        );

        // A witness that DOES carry E falls through normally and still
        // gives the correct answer.
        let with_e: HashSet<ClassId> = HashSet::from([e_id]);
        assert!(
            instance_check_reporting(
                &closure,
                &prepared,
                e_id,
                a_id,
                ToldIndex::build(&internal).of(a_id),
                None,
                Some(&with_e),
            )
            .expect("verdict")
            .is_instance,
            "base_types containing E must not block the correct Ok(true)",
        );
    }

    /// Soundness ordering invariant: the told-closure `Ok(true)` fast path
    /// runs BEFORE the `base_types` prune is even consulted, so a told/
    /// derived membership is never pruned — even a deliberately-wrong
    /// (empty) `base_types` cannot override it. `alice : A`, `A ⊑ C` ⇒
    /// `alice : C` is told-closure-derivable.
    #[test]
    fn pseudo_model_prune_never_overrides_told_closure() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A)) Declaration(Class(:C))\n\
    Declaration(NamedIndividual(:alice))\n\
    SubClassOf(:A :C)\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let c_id = internal
            .vocabulary
            .class_id("http://rustdl.test/C")
            .expect("C declared");
        let alice_id = internal
            .vocabulary
            .individual_id("http://rustdl.test/alice")
            .expect("alice declared");
        let closure = saturate(&internal);
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepares");

        let empty: HashSet<ClassId> = HashSet::new();
        assert!(
            instance_check_reporting(
                &closure,
                &prepared,
                c_id,
                alice_id,
                ToldIndex::build(&internal).of(alice_id),
                None,
                Some(&empty),
            )
            .expect("verdict")
            .is_instance,
            "told/derived membership must win before base_types is consulted",
        );
    }

    #[test]
    fn realize_filters_to_most_specific() {
        // alice : A; A ⊑ B; alice should realize as A (the leaf),
        // with B in entailed_types but not in most_specific.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:alice))\n\
    SubClassOf(:A :B)\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        let r = realize(&onto).expect("realization");
        let alice = "http://rustdl.test/alice";
        let entailed = r.entailed_types(alice);
        assert!(entailed.iter().any(|c| c == "http://rustdl.test/A"));
        assert!(entailed.iter().any(|c| c == "http://rustdl.test/B"));
        let leaves = r.most_specific_types(alice);
        assert_eq!(leaves, vec!["http://rustdl.test/A".to_owned()]);
    }

    /// `realize_saturation_only` is a sound under-approximation of
    /// `realize`: every reported `(individual, class)` pair must
    /// hold under the full realization. On a pure-told-types
    /// scenario (alice : A; A ⊑ B) both agree exactly.
    #[test]
    fn realize_saturation_only_matches_full_on_told_chain() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:alice))\n\
    SubClassOf(:A :B)\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        let full = realize(&onto).expect("full realization");
        let sat = realize_saturation_only(&onto).expect("saturation-only");
        let alice = "http://rustdl.test/alice";
        let full_types: HashSet<&str> = full
            .entailed_types(alice)
            .iter()
            .map(String::as_str)
            .collect();
        let sat_types: HashSet<&str> = sat
            .entailed_types(alice)
            .iter()
            .map(String::as_str)
            .collect();
        // Soundness: sat-only ⊆ full.
        for t in &sat_types {
            assert!(
                full_types.contains(t),
                "saturation-only reported {t} but full did not — soundness violated",
            );
        }
        // On a pure-told chain both modes should agree exactly.
        assert_eq!(full_types, sat_types);
        assert_eq!(
            sat.most_specific_types(alice),
            vec!["http://rustdl.test/A".to_owned()],
        );
    }

    /// Tier B fast-path realize must be COMPLETE on the EL fragment,
    /// including conjunctive-LHS instance entailments that the old
    /// closure-only `realize_saturation_only` drops:
    /// `x:D1, x:D2, D1 ⊓ D2 ⊑ E ⊨ x:E`.
    #[test]
    fn saturation_realize_derives_conjunctive_lhs() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:D1)) Declaration(Class(:D2)) Declaration(Class(:E))\n\
    Declaration(NamedIndividual(:x))\n\
    SubClassOf(ObjectIntersectionOf(:D1 :D2) :E)\n\
    ClassAssertion(:D1 :x)\n\
    ClassAssertion(:D2 :x)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let r = realize_via_saturation_internal(&internal).expect("realize");
        let x = "http://rustdl.test/x";
        let types: HashSet<&str> = r.entailed_types(x).iter().map(String::as_str).collect();
        assert!(types.contains("http://rustdl.test/D1"));
        assert!(types.contains("http://rustdl.test/D2"));
        assert!(
            types.contains("http://rustdl.test/E"),
            "conjunctive-LHS entailment x:E missed; got {types:?}",
        );
    }

    /// Tier B fast-path realize must handle existential-filler LHS
    /// (the family shape): `Person(a), hasSex(a,b), Male(b),
    /// Person ⊓ ∃hasSex.Male ⊑ Man ⊨ a:Man` — the pattern that makes
    /// the tableau path diverge on issue #35.
    #[test]
    fn saturation_realize_derives_existential_lhs() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Person)) Declaration(Class(:Man)) Declaration(Class(:Male))\n\
    Declaration(ObjectProperty(:hasSex))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    EquivalentClasses(:Man ObjectIntersectionOf(:Person ObjectSomeValuesFrom(:hasSex :Male)))\n\
    ClassAssertion(:Person :a)\n\
    ClassAssertion(:Male :b)\n\
    ObjectPropertyAssertion(:hasSex :a :b)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let r = realize_via_saturation_internal(&internal).expect("realize");
        let a = "http://rustdl.test/a";
        let types: HashSet<&str> = r.entailed_types(a).iter().map(String::as_str).collect();
        assert!(types.contains("http://rustdl.test/Person"));
        assert!(
            types.contains("http://rustdl.test/Man"),
            "existential-LHS entailment a:Man missed; got {types:?}",
        );
    }

    /// Tier B fast-path realize derives domain (subject) and range
    /// (object) types from a property assertion, matching the tableau.
    #[test]
    fn saturation_realize_domain_and_range() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Parent)) Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(NamedIndividual(:alice)) Declaration(NamedIndividual(:bob))\n\
    ObjectPropertyDomain(:hasParent :Parent)\n\
    ObjectPropertyRange(:hasParent :Person)\n\
    ObjectPropertyAssertion(:hasParent :alice :bob)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        let r = realize_via_saturation_internal(&internal).expect("realize");
        let alice: HashSet<&str> = r
            .entailed_types("http://rustdl.test/alice")
            .iter()
            .map(String::as_str)
            .collect();
        let bob: HashSet<&str> = r
            .entailed_types("http://rustdl.test/bob")
            .iter()
            .map(String::as_str)
            .collect();
        assert!(
            alice.contains("http://rustdl.test/Parent"),
            "domain type missed on subject; got {alice:?}",
        );
        assert!(
            bob.contains("http://rustdl.test/Person"),
            "range type missed on object; got {bob:?}",
        );
    }

    /// Correctness gate: on a fixture where BOTH paths terminate (no
    /// defined-class `∃` to explode the tableau), the saturation fast path
    /// must produce byte-identical entailed types to the sound+complete
    /// tableau path. Exercises conjunction, subsumption chain, domain and
    /// range across three individuals. Calls the two internals directly to
    /// avoid a global-env race with the parallel test runner.
    #[test]
    fn fast_path_matches_tableau_on_terminating_fixture() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:D1)) Declaration(Class(:D2)) Declaration(Class(:E)) Declaration(Class(:F))\n\
    Declaration(Class(:Parent)) Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(NamedIndividual(:x)) Declaration(NamedIndividual(:alice))\n\
    Declaration(NamedIndividual(:bob))\n\
    SubClassOf(ObjectIntersectionOf(:D1 :D2) :E)\n\
    SubClassOf(:E :F)\n\
    ObjectPropertyDomain(:hasParent :Parent)\n\
    ObjectPropertyRange(:hasParent :Person)\n\
    ClassAssertion(:D1 :x)\n\
    ClassAssertion(:D2 :x)\n\
    ObjectPropertyAssertion(:hasParent :alice :bob)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");
        assert!(
            realize_saturation_eligible(&internal),
            "fixture must be fast-path eligible for this A/B to be meaningful",
        );
        let fast = realize_via_saturation_internal(&internal).expect("fast");
        let slow = realize_tableau_internal(&internal).expect("tableau");
        for ind in ["x", "alice", "bob"] {
            let iri = format!("http://rustdl.test/{ind}");
            let f: HashSet<&str> = fast
                .entailed_types(&iri)
                .iter()
                .map(String::as_str)
                .collect();
            let s: HashSet<&str> = slow
                .entailed_types(&iri)
                .iter()
                .map(String::as_str)
                .collect();
            assert_eq!(
                f, s,
                "entailed types differ for {ind}: fast={f:?} tableau={s:?}"
            );
        }
    }

    /// Issue #35 regression (single-query path): `is_instance_of` must
    /// TERMINATE on the reproducer and answer `no` for `a:Male` (a is not
    /// entailed to be Male).
    #[test]
    fn is_instance_of_terminates_on_issue35_reproducer() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Person)) Declaration(Class(:Man)) Declaration(Class(:Woman))\n\
    Declaration(Class(:Male)) Declaration(Class(:Female))\n\
    Declaration(ObjectProperty(:hasSex)) Declaration(ObjectProperty(:hasParent))\n\
    Declaration(ObjectProperty(:isMotherOf))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    EquivalentClasses(:Man ObjectIntersectionOf(:Person ObjectSomeValuesFrom(:hasSex :Male)))\n\
    EquivalentClasses(:Woman ObjectIntersectionOf(:Person ObjectSomeValuesFrom(:hasSex :Female)))\n\
    ObjectPropertyDomain(:hasParent :Person)\n\
    ObjectPropertyAssertion(:isMotherOf :a :b)\n\
)\n"
        ));
        assert!(
            !is_instance_of(&onto, "http://rustdl.test/Male", "http://rustdl.test/a")
                .expect("verdict terminates")
        );
    }

    /// Issue #35 regression: `realize` must TERMINATE on the 4-axiom
    /// reproducer (previously a >300s hang via the exploding tableau).
    /// Neither individual has any entailed named type.
    #[test]
    fn realize_terminates_on_issue35_reproducer() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Person)) Declaration(Class(:Man)) Declaration(Class(:Woman))\n\
    Declaration(Class(:Male)) Declaration(Class(:Female))\n\
    Declaration(ObjectProperty(:hasSex)) Declaration(ObjectProperty(:hasParent))\n\
    Declaration(ObjectProperty(:isMotherOf))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    EquivalentClasses(:Man ObjectIntersectionOf(:Person ObjectSomeValuesFrom(:hasSex :Male)))\n\
    EquivalentClasses(:Woman ObjectIntersectionOf(:Person ObjectSomeValuesFrom(:hasSex :Female)))\n\
    ObjectPropertyDomain(:hasParent :Person)\n\
    ObjectPropertyAssertion(:isMotherOf :a :b)\n\
)\n"
        ));
        let r = realize(&onto).expect("realization terminates");
        assert!(r.entailed_types("http://rustdl.test/a").is_empty());
        assert!(r.entailed_types("http://rustdl.test/b").is_empty());
    }

    /// Verdict-preservation guard for the bounded-classify fix.
    ///
    /// `realize_tableau_internal` bounds its internal `classify_top_down_internal`
    /// call with `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` (default 750 ms).  On any
    /// fixture whose classify completes well within that budget the two modes
    /// (bounded default vs unbounded `=0`) must produce identical output.
    ///
    /// The fixture uses `EquivalentClasses(:Nom ObjectOneOf(:a))` to push the
    /// ontology out of the EL/saturation-eligible fragment so the call
    /// actually exercises `realize_tableau_internal` (not the saturation fast
    /// path).  It also includes `SubClassOf` + `ClassAssertion` axioms so
    /// individual `:alice` acquires ≥1 most-specific type (non-vacuity).
    #[test]
    fn bounded_classify_verdict_preserved() {
        // Fixture: Nom ≡ {a} (nominal), A ⊑ B ⊑ C, alice : A.
        // alice's most-specific type must be A (leaf under A ⊑ B ⊑ C).
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
    Declaration(Class(:Nom))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:alice))\n\
    EquivalentClasses(:Nom ObjectOneOf(:a))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
    ClassAssertion(:A :alice)\n\
)\n"
        ));
        let internal = convert_ontology(&onto).expect("convert");

        // The nominal makes the ontology off-fragment; verify so the A/B comparison
        // is exercising `realize_tableau_internal` in both branches.
        assert!(
            !realize_saturation_eligible(&internal),
            "fixture must NOT be saturation-eligible so realize_tableau_internal is the live path",
        );

        // Save/restore RUSTDL_REALIZE_PAIR_TIMEOUT_MS under the global env lock.
        // Bounded run: use default (unset env ⟹ 750 ms).
        // Unbounded run: set env to "0".
        let bounded = {
            let _lock = crate::test_env_lock();
            #[allow(unsafe_code)]
            unsafe {
                std::env::remove_var("RUSTDL_REALIZE_PAIR_TIMEOUT_MS");
            }
            realize_tableau_internal(&internal).expect("bounded realize")
        };
        let unbounded = {
            let _lock = crate::test_env_lock();
            #[allow(unsafe_code)]
            unsafe {
                std::env::set_var("RUSTDL_REALIZE_PAIR_TIMEOUT_MS", "0");
            }
            let r = realize_tableau_internal(&internal).expect("unbounded realize");
            #[allow(unsafe_code)]
            unsafe {
                std::env::remove_var("RUSTDL_REALIZE_PAIR_TIMEOUT_MS");
            }
            r
        };

        let alice = "http://rustdl.test/alice";
        let bounded_types: std::collections::HashSet<&str> = bounded
            .entailed_types(alice)
            .iter()
            .map(String::as_str)
            .collect();
        let unbounded_types: std::collections::HashSet<&str> = unbounded
            .entailed_types(alice)
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(
            bounded_types, unbounded_types,
            "entailed_types differ: bounded={bounded_types:?} unbounded={unbounded_types:?}",
        );
        // Clone into owned Vec so we can sort without holding a borrow.
        let mut bounded_leaves: Vec<String> = bounded.most_specific_types(alice).to_vec();
        let mut unbounded_leaves: Vec<String> = unbounded.most_specific_types(alice).to_vec();
        bounded_leaves.sort();
        unbounded_leaves.sort();
        assert_eq!(
            bounded_leaves, unbounded_leaves,
            "most_specific_types differ: bounded={bounded_leaves:?} unbounded={unbounded_leaves:?}",
        );

        // Non-vacuity: alice must appear as A (which is a leaf under A ⊑ B ⊑ C).
        assert!(
            bounded_types.contains("http://rustdl.test/A"),
            "alice must be typed as A; got {bounded_types:?}",
        );
        assert_eq!(
            bounded_leaves,
            vec!["http://rustdl.test/A".to_owned()],
            "A must be alice's sole most-specific type; got {bounded_leaves:?}",
        );
    }

    /// #430: one witness of `n` type sets, each holding class 0, with `branched` set so
    /// the reasons can be told apart from the default.
    fn witness_of_len(n: usize) -> crate::WedgeWitness {
        let types = vec![HashSet::from([ClassId::new(0)]); n];
        let reasons = WitnessPruneReasons {
            branched: true,
            ..WitnessPruneReasons::default()
        };
        (types, reasons)
    }

    /// The pre-check's model is used when its length fits, and the fallback build is
    /// then never run.
    #[test]
    fn choose_witness_takes_a_fitting_precheck_model_without_building() {
        let built = std::cell::Cell::new(false);
        let c = choose_witness(Some(witness_of_len(3)), 3, || {
            built.set(true);
            Some(witness_of_len(3))
        });
        assert_eq!(c.source, WitnessSource::Precheck);
        assert!(!c.dropped_capture);
        assert!(
            !built.get(),
            "the fallback must not run when the capture fits"
        );
        let (types, reasons) = c.witness.expect("witness");
        assert_eq!(types.len(), 3);
        assert!(reasons.branched, "the capture's own reasons travel with it");
    }

    /// A wrong-length capture is dropped and realize falls back to its own build,
    /// rather than ending up with no witness at all.
    #[test]
    fn choose_witness_falls_back_when_the_capture_has_the_wrong_length() {
        let c = choose_witness(Some(witness_of_len(2)), 3, || Some(witness_of_len(3)));
        assert_eq!(c.source, WitnessSource::Built);
        assert!(c.dropped_capture);
        assert_eq!(c.witness.expect("fallback witness").0.len(), 3);
    }

    /// A wrong-length build is dropped too; no capture means the build is used.
    #[test]
    fn choose_witness_drops_any_wrong_length_witness() {
        let c = choose_witness(Some(witness_of_len(4)), 3, || Some(witness_of_len(2)));
        assert_eq!(c.source, WitnessSource::None);
        assert!(c.witness.is_none());
        assert!(c.dropped_capture);
        let c = choose_witness(None, 3, || Some(witness_of_len(3)));
        assert_eq!(c.source, WitnessSource::Built);
        assert!(!c.dropped_capture);
        let c = choose_witness(None, 3, || None);
        assert_eq!(c.source, WitnessSource::None);
        assert!(c.witness.is_none());
    }
}
