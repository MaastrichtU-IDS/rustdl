//! Machine-readable JSON output for the CLI (`--json`). The stable bridge
//! contract consumed by the Protégé plugin. All arrays are sorted for
//! determinism; `schema_version` guards drift.
use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail};
use horned_owl::curie::PrefixMapping;
use horned_owl::io::ofn::writer::write as write_ofn;
use horned_owl::model::{
    Build, ClassExpression, Component, EquivalentClasses, Individual, MutableOntology,
    NamedIndividual, RcStr, SubClassOf,
};
use horned_owl::ontology::component_mapped::RcComponentMappedOntology;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::{ClassId, IndividualId, InternalOntology, RoleId, Vocabulary};
use owl_dl_reasoner::justify::{JustifyOutcome, Verdict};
use owl_dl_reasoner::{
    Classification, DataPropertyValues, DifferentIndividuals, Disjointness, ObjectPropertyValues,
    PropertyClassification, ProveEntailmentResult, Realization, SameIndividuals, SyntheticDef,
};
use serde::Serialize;

/// IRI of `owl:Nothing`, used to render a `DerivedFact::Unsat` conclusion as
/// a plain `SubClassOf(C owl:Nothing)`.
const OWL_NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

const SCHEMA_VERSION: u32 = 1;

/// The per-kind dropped-axiom counts for `ontology`, as a `--json` block.
///
/// NOTE: this re-runs `convert_ontology` (via `dropped_axioms`), which the
/// caller has typically already done once to reason over the ontology — one
/// extra conversion per CLI invocation, negligible next to actual reasoning.
/// Kept as a separate call (rather than threading it out of the existing
/// `Classification`/`Realization` results) because those types don't carry
/// the conversion's `DroppedAxioms` through their public API.
#[must_use]
pub(crate) fn dropped_block(onto: &SetOntology<RcStr>) -> BTreeMap<String, u64> {
    owl_dl_reasoner::dropped_axioms(onto)
        .map(|d| d.by_kind().clone())
        .unwrap_or_default()
}

/// `dropped_block` plus #543's `universal_role_ordinary` and #589's
/// `data_case_split_risk`, from ONE conversion: `(dropped, universal_role_ordinary,
/// data_case_split_risk)`, for the commands that report them. A failed conversion
/// reads as nothing dropped and no flag, as `dropped_block` does.
pub(crate) fn conversion_block(onto: &SetOntology<RcStr>) -> (BTreeMap<String, u64>, bool, bool) {
    owl_dl_reasoner::conversion_flags(onto)
        .map(|f| {
            (
                f.dropped.by_kind().clone(),
                f.universal_role_ordinary,
                f.data_case_split_risk,
            )
        })
        .unwrap_or_default()
}

/// #692: `nonsimple_out_of_profile` of `onto`'s conversion, for a path with no stats
/// (one more conversion). A failed conversion reads as 0, as `dropped_block` does.
pub(crate) fn nonsimple_out_of_profile(onto: &SetOntology<RcStr>) -> usize {
    owl_dl_reasoner::conversion_flags(onto).map_or(0, |f| f.nonsimple_out_of_profile)
}

/// #619: [`conversion_block`] with both universal-role flags, class level and role
/// level (`owl_dl_core::top_bottom_roles::universal_role_ordinary_for_roles`), from ONE
/// conversion, for the commands that report a role-level answer: `(dropped,
/// universal_role_ordinary, universal_role_ordinary_for_roles, data_case_split_risk)`.
/// A failed conversion reads as nothing dropped and no flag.
pub(crate) fn conversion_block_for_roles(
    onto: &SetOntology<RcStr>,
) -> (BTreeMap<String, u64>, bool, bool, bool) {
    owl_dl_reasoner::conversion_flags(onto)
        .map(|f| {
            (
                f.dropped.by_kind().clone(),
                f.universal_role_ordinary,
                f.universal_role_ordinary_for_roles,
                f.data_case_split_risk,
            )
        })
        .unwrap_or_default()
}

/// Decisions taken on the wedge's trusted `Sat` verdict, without the tableau
/// (issue #66; #568 widened it to every channel):
///
/// - `hyper_refuted_pairs`: a pair refuted by the per-pair wedge `Sat`;
/// - `label_cache_pruned`: a pair refuted because the super is absent from the
///   sub's wedge `Sat` labels (the tier walk and the defined-sup sweep);
/// - `snapshot_replay_not_subsumed`: a pair refuted by a replayed snapshot
///   (`RUSTDL_SNAPSHOT_CAPTURE`, default off);
/// - `wedge_sat_probe_hits`: a class taken as satisfiable (`C ⋢ ⊥`) from its
///   wedge `Sat` label.
///
/// Not counted: decisions read off a row that `RUSTDL_SKIP_PROVEN_SEARCHES=1` certified
/// (`proven_row_sat_hits`, `proven_row_pruned`) or off the checked model of
/// `RUSTDL_SHARED_MODEL` (`shared_model_sat_hits`, `shared_model_pruned`). No wedge ran for those classes. That
/// does not raise `completeness_guaranteed`, which stays `false` even when this reads 0
/// because every class was certified.
///
/// A count of DECISIONS, not of distinct pairs (a pair can be pruned in both the
/// walk and the sweep). Undecided pairs below a pruned super are not included: a
/// refutation of `C ⊑ D` also stops the walk below `D`, and those pairs are never
/// decided.
///
/// No fragment is exempt (#568). `Horn` was, on the premise that the Horn
/// fixpoint is complete; #124 refuted that, and the #564 shape with
/// `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0` read 0 here while `classify` called an
/// unsatisfiable class satisfiable. `PureEl` reads 0 by construction: every
/// driver answers it from the saturator before any wedge runs.
///
/// **This is an EXPOSURE count, not a defect count.** At the CLI's default budget
/// it reads 971 on `ro`, about 119,255 on `sio` and about 2,623 on `pizza`
/// (2026-11-25, three interleaved runs each; label prunes are most of it), and all
/// three are MISSED=0 against the Konclude oracle in the FP=0 net. Before #568 it
/// counted only the per-pair channel, which reads the same now: 164, 336-343 and
/// 102-103 on main `22a69b81`. A non-zero value says these verdicts
/// were reached WITHOUT the tableau, not that any is wrong, which is why it is a
/// diagnostic and not a stderr warning.
///
/// What it IS good for: a consumer that needs exactness (the issue-#66 reporter
/// was diffing two `classify` hierarchies) can see that the hierarchy rests on
/// unverified `Sat` verdicts, and re-run with one of:
/// - `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`: verification of these channels on the
///   main tableau. The unsat probe's verification runs at the pair budget (with none,
///   it may not finish); the prune verification is adaptive and, below its flip-rate
///   floor, verifies only on a decaying cadence, and a prune it does not verify stays
///   trusted and is counted here. So the claim is "flag on AND this reads 0", not
///   "flag on". It does not cover the
///   consistency wedge's `Sat` (`relies_on_trusted_consistency`) (#584).
/// - `RUSTDL_LABEL_HEURISTIC=0` with `RUSTDL_HYPERTABLEAU_TRUST_SAT=0`: no label
///   trust at all, unbudgeted and much slower.
///   `TRUST_SAT=0` alone is not enough: the label channels are not gated by it.
///
/// or ask `subclass` per pair.
pub(crate) fn trusted_sat_risk(stats: &owl_dl_reasoner::ClassificationStats) -> usize {
    stats.trusted_sat_refutations()
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema,
// so the shape is the wire format, not a design choice an enum could improve.
#[derive(Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct ClassifyJson {
    pub(crate) schema_version: u32,
    pub(crate) consistent: bool,
    /// A class pair or per-class unsat probe was CUT without a verdict and took its sound
    /// default (not subsumed; satisfiable), or a preparation / conversion cut left a
    /// partial closure, or a Sat followed a parent recheck cut. #574: not only a deadline (per-pair,
    /// preparation, conversion or the global one) but also the node cap, the tableau's
    /// decision-depth limit (`depth_capped_pairs`), a #462 `NoVerdict`
    /// (`no_verdict_pairs`) and the bound-the-tail skips (`RUSTDL_BOUND_DIVERGED_TAIL`,
    /// `RUSTDL_BOUND_STALL_TAIL`). Reports only that something was cut; it does NOT
    /// cover the `trust_sat` risk below, nor anything else that is not a pair or probe
    /// cut (e.g. `consistency_undetermined`, `derived_same_undecided`). With
    /// `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE=0` a cut per-class unsat probe is not counted.
    pub(crate) incomplete: bool,
    /// #162: the global deadline ran out during PREPARATION (EL saturation or
    /// building the prepared ontology; conversion too, but only with
    /// `RUSTDL_HARD_GLOBAL_DEADLINE=1`, see `conversion_timed_out`), so only a
    /// partial saturation closure is reported and consistency was not fully
    /// checked. Implies `incomplete`; a separate field because it says the whole
    /// answer is partial, not that some class pairs were cut. Set at the default
    /// whenever the budget is still meetable when prep bounding is decided. By
    /// default a budget already spent at that point leaves prep unbounded, and an
    /// empty partial closure is re-run unbounded; `RUSTDL_HARD_GLOBAL_DEADLINE=1`
    /// removes both fallbacks, so there the closure may be empty.
    pub(crate) prep_timed_out: bool,
    /// #162: with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the deadline ran out during
    /// CONVERSION, so only part of the ontology was read. Axioms past the cut
    /// were neither reasoned over nor counted in `dropped`, and classes they
    /// declare may be missing. Implies `prep_timed_out` (and so `incomplete`).
    pub(crate) conversion_timed_out: bool,
    /// #162: with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the deadline ran out while
    /// PARSING, so nothing was classified and every list below is empty. Implies
    /// `conversion_timed_out` and `consistency_undetermined`. Never set without
    /// hard mode, or with `RUSTDL_PARSE_DEADLINE=0`.
    pub(crate) parse_timed_out: bool,
    /// Issue #66, #568: verdicts taken on the wedge's own trusted `Sat`
    /// (pairs concluded NOT SUBSUMED, and classes taken as satisfiable) without
    /// the tableau — so this hierarchy CAN disagree with `rustdl subclass` on
    /// the same binary and the same pair while `incomplete` stays `false`. An
    /// EXPOSURE count of decisions, not of distinct pairs: see
    /// [`trusted_sat_risk`].
    ///
    /// Deliberately a SEPARATE field rather than folded into `incomplete`:
    /// that flag means "a pair or probe was cut", and overloading it would destroy a
    /// distinction callers already depend on. Same reasoning as
    /// `Realization::witness_prune_active`.
    ///
    /// #661: a trusted wedge `Sat` is NOT validated as a model. The wedge's pair blocking
    /// is a subset condition, and an unravelled block can violate a clause the graph never
    /// fired (`docs/known-limitations/wedge-trusted-sat-not-validated.md`). That includes
    /// *equality* blocks outside the guarded linear path check.
    /// A class counted here may be
    /// unsatisfiable and a pair counted here may be subsumed. Nothing in the output
    /// says which; only `completeness_guaranteed: false` covers them.
    pub(crate) trusted_sat_refutations: usize,
    /// The inconsistency pre-check reached no verdict: a route gave up (since
    /// #571 a `Stalled` consistency wedge counts only if the main-tableau
    /// fallback after it gave up too), or was
    /// skipped because the global deadline had already passed (#162), or
    /// classify's consistency probe was admitted (an unsatisfiable class, an
    /// incomplete `ABox` run, or counted data values) and gave up (#446), or the
    /// run was `--saturation-only` on an input that is not pure EL, where only the
    /// closure looked for a clash (#539). So
    /// `consistent: true` means "no clash found", not "proven consistent". On
    /// an inconsistent KB every class is unsatisfiable, so the hierarchy below
    /// may then be missing entailments (#204 review: a pigeonhole over
    /// `TBox`-only individuals read `consistent: true` with every flag clean).
    /// A SEPARATE field for the same reason as `trusted_sat_refutations`: the
    /// pre-check usually stops on its depth cap rather than a pair deadline, and
    /// folding it into `incomplete` would change that flag's meaning on about a
    /// fifth of `ABox`-bearing ORE ontologies.
    pub(crate) consistency_undetermined: bool,
    /// #429: `consistent: true` rests on a consistency-wedge `Sat` that no
    /// main-tableau run verified (the #392 name, as on `consistent --json`). Not a
    /// give-up, and never set with `consistent: false`. The wedge's model is not
    /// validated (#661): see the same field on `consistent --json`. #918: also set after a
    /// main-tableau model where `data_case_split_risk` is set and the ontology has individuals.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #661: consistency-wedge models this run did not trust because their graph held a
    /// non-equality block (subset pair-blocking can leave a graph that is not a model),
    /// or because the scan for one ran out of `RUSTDL_WEDGE_BLOCK_VERIFY_MS` (counted as
    /// holding one). Each was decided on the main tableau within the same budget: a
    /// clash makes the KB inconsistent, a model makes `consistent: true` verified (not where
    /// `data_case_split_risk` is set, #918), and a
    /// give-up keeps the wedge's `consistent: true` with `relies_on_trusted_consistency`
    /// set. Diagnostic; 0 when none, or with `RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS=0`.
    /// Added without a `schema_version` bump.
    pub(crate) consistency_wedge_blocks_reverified: u64,
    /// #754, #765: also present with `RUSTDL_WEDGE_RECHECK_FLAGGED=1` for label exits,
    /// with counts of the main tableau retries. A retry cut marks the result incomplete.
    /// #661, #896: the verdicts of the block check, which is on by default
    /// (`RUSTDL_WEDGE_DISTRUST_INVALID=0` turns it off, and this field with it), at every top-level
    /// hypertableau `Sat` of this run (classify's wedge and the consistency wedge). `invalid` exits
    /// held a block whose unravelling violates a clause, or a node of the unravelling that a clause
    /// fails at (a node the wedge never expanded, `late1`), so the graph the `Sat` came from is not
    /// a model; `unvalidatable` exits held a block or a clause the local check cannot decide
    /// (`truncated` of them ran out of the check's step budget). An `invalid` graph is not used as
    /// evidence, an `unvalidatable` one is. The counts are not part of `completeness_guaranteed`,
    /// and of `incomplete` only `distrusted.undecided` is; `validated` is only as
    /// good as the local check (`docs/known-limitations/wedge-trusted-sat-not-validated.md`).
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) wedge_block_validation: Option<WedgeBlockValidationJson>,
    /// What one checked finite model contributed. Absent with `RUSTDL_SHARED_MODEL=0` and with
    /// `--saturation-only`. See [`SharedModelJson`]. Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) shared_model: Option<SharedModelJson>,
    /// The axioms `A ⊑ ∃r.F` left out because nothing reads them
    /// (`RUSTDL_UNREAD_ROLES`). Absent with `RUSTDL_UNREAD_ROLES=0`, and with `--n2-classify`,
    /// `--saturation-only` and a parse cut, which leave nothing out. See
    /// [`UnreadExistentialsJson`]. Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) unread_existentials: Option<UnreadExistentialsJson>,
    /// #712: main-tableau `Sat`s in this run that rested on any pair block in a context
    /// whose role chains the #671 encoding does not cover (a fallback such as the state
    /// cap, a late reader, or `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to
    /// give a model there: a chain can carry a requirement past the parent pair (`late1`,
    /// `cap_lp3`, misses on main too), and where a strict run (main's rule, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`) gave up, the rerun's one-sided chain-`sup` edge
    /// comparison is a heuristic (`docs/known-limitations/tableau-blocking-outside-regime.md`).
    /// A `satisfiable` or "not entailed" may then be a miss, and a `consistent: true` is
    /// flagged `relies_on_trusted_consistency`. Conservative: a block on a branch the search
    /// left counts. 0 means no main-tableau `Sat` in such a context used a block; it says
    /// nothing about blocks in encoded contexts (#674's residual). Added without a
    /// `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    /// #124: the honest calibration signal — `Classification::
    /// completeness_guaranteed()`, i.e. **this hierarchy is provably free of
    /// missed subsumptions**. `true` only on a fragment where the engine that
    /// answered is complete and when none of the other signals in this struct
    /// reports a gap: no timed-out pair, no `wedge_hierarchy_blind`, no `wedge_abox_blind`, no
    /// `tbox_individuals_unseeded`, no `wedge_clauses_refused`, no `derived_same_undecided`, no
    /// `consistency_undetermined` and nothing in `dropped` (#246).
    /// `ClassificationStats::completeness_guaranteed` is the predicate, and
    /// `docs/assurance/completeness-guarantee-ledger.md` lists each condition.
    ///
    /// Added because on `X ⊑ ∃r.B`, `Domain(r, ∃s.Z)`, `∃s.Z ⊑ W` (⟹ `X ⊑ W`,
    /// derived by both Konclude and `HermiT`) every other field here reads
    /// clean: `consistent: true`, `incomplete: false` (correctly — no class pair
    /// was cut), `trusted_sat_refutations: 0` (before #568, which exempted Horn;
    /// it now reads 4 there, an exposure count that does not name the miss),
    /// `direct_subsumptions: []`. The miss was surfaced NOWHERE.
    ///
    /// A SEPARATE field rather than a change to `incomplete`, whose contract is
    /// "a pair or probe was cut" and which callers depend on: this reports a strictly
    /// broader thing, and `incomplete == false` implies nothing about
    /// completeness on its own.
    pub(crate) completeness_guaranteed: bool,
    /// #214: the wedge decided pairs with Layer A off (by flag, or above the
    /// role-closure cost cap) over a non-trivial role hierarchy, so entailments
    /// needing sub-role, inverse or symmetric reasoning may be missing.
    /// A SEPARATE field for the same reason as `consistency_undetermined`: no class
    /// pair was cut, and `incomplete` means exactly that.
    pub(crate) wedge_hierarchy_blind: bool,
    /// Pairs the main tableau decided after the wedge ran out of time.
    /// On such inputs the result can vary with timing. Diagnostic only.
    pub(crate) recovered_wedge_timeouts: usize,
    /// #722 stage 3b: distinct check-time string-language products (a pattern, length
    /// or derived-type key met with another key or counted) that the check budget
    /// `RUSTDL_STRING_CHECK_WORK` cut, each a datatype clash that may be missing (a miss,
    /// never a false positive). Non-zero voids `completeness_guaranteed`. A SEPARATE
    /// field for the same reason as `wedge_hierarchy_blind`: no class pair was cut.
    /// 0 on an ontology with no string-language key. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #533: classify trusted a wedge model that touches a nominal while some `ABox`
    /// fact did not apply in it (not given to the classify wedge, or given for an
    /// individual the model does not instantiate), so the model may not be a model of
    /// the full `KB`, and a subsumption or an unsatisfiable class may be missing.
    /// A SEPARATE field for the same reason as `wedge_hierarchy_blind`: no class pair
    /// was cut. `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` decides those cases on the main
    /// tableau instead, and this is then false. Near-universal on input with both a
    /// nominal and an `ABox`: set on 353 of the 374 consistent ORE ontologies of that
    /// kind that finish at 60 s, all of which already had `completeness_guaranteed: false`.
    pub(crate) wedge_abox_blind: bool,
    /// #533: wedge models demoted under `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` (see
    /// `wedge_abox_blind`). Diagnostic; 0 with the flag off.
    pub(crate) wedge_abox_demoted: u64,
    /// #608: some classify probe did not instantiate an individual named in a `TBox`
    /// nominal that has no `ABox` fact (no axiom, or only `DifferentIndividuals`):
    /// `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` is off, the default. Every named individual
    /// exists in every model, so what the `TBox` says about it can force a subsumption
    /// or an unsatisfiable class that classify then misses (`subclass` finds it). A
    /// SEPARATE field for the same reason as `wedge_hierarchy_blind`: no class pair
    /// was cut. The flag clears it, unless `RUSTDL_CLASSIFY_WEDGE_NOMINALS=0`.
    pub(crate) tbox_individuals_unseeded: bool,
    /// #353: clauses the wedge's matcher refuses, which therefore never fire, so
    /// entailments that need them may be missing. A SEPARATE field for the same
    /// reason as `wedge_hierarchy_blind`: no class pair was cut. 0 when there is none.
    pub(crate) wedge_clauses_refused: usize,
    /// #600: the classify wedge clausifier's deferral events (encodings of the
    /// input's axioms it skipped; one axiom can count more than once), so its trusted
    /// `Sat` can miss what they entail. A SEPARATE field, like `wedge_clauses_refused`.
    /// 0 when there is no wedge; 0 is not proof the wedge saw the whole KB.
    pub(crate) wedge_clauses_deferred: usize,
    /// #613: class pairs and per-class probes whose verdict rests on the clause set WITHOUT #600's complex-disjointness
    /// fallback, because the run with it was cut or skipped
    /// (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`). Such a verdict is main's: a subsumption,
    /// unsatisfiable class or inconsistency that only those axioms entail can be
    /// missing (a miss, never a false positive). A SEPARATE field from `incomplete`: no
    /// pair took a default beyond what the weaker run reports. 0 on an ontology with no
    /// fallback site or when the full run decided. Added without a `schema_version` bump.
    /// 0 does not mean every complex member was verified: past `TRIGGERLESS_FALLBACK_CAP`
    /// the full tier defers the rest too, and `wedge_clauses_deferred` counts them.
    pub(crate) complex_disjoint_unverified: usize,
    /// #558: when `relies_on_trusted_consistency`, the clauses the CONSISTENCY
    /// wedge refuses and the deferral events of its clausifier (encodings it skipped;
    /// one axiom can count more than once): its `Sat` is a model of a KB weaker by
    /// these, so it can hide an inconsistency. 0 does not mean the wedge saw the whole KB: some drops are not counted (axiom kinds the clausifier ignores, its `_ => {}` arm; and, unless the opt-in `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` is on, the pairwise-disjointness half of a `DisjointUnion` whose members do not encode, which that flag clausifies or counts). A different wedge from
    /// `wedge_clauses_refused` (classify's own). 0 when consistency does not rest on
    /// that wedge.
    pub(crate) consistency_wedge_clauses_refused: usize,
    pub(crate) consistency_wedge_clauses_deferred: usize,
    /// #354: candidate individual equalities classify did not decide (budget, the
    /// global deadline or the probe cap), so it may be missing entailments that need
    /// them. A SEPARATE field: no class pair was cut.
    pub(crate) derived_same_undecided: usize,
    /// #448: pairs the transitive closure of the recorded relation added
    /// (`RUSTDL_CLASSIFY_CLOSE_MATRIX`, default on; `=0` disables): pairs recorded
    /// "not subsumed" (a cut, or a trusted wedge `Sat`) that recorded subsumptions
    /// imply, and pairs that follow from an edge reversed between two singleton classes
    /// (#775). Each is sound, since every recorded pair is. Diagnostic only: it neither
    /// sets nor clears `incomplete` (a cut also prunes the walk below it). 0 when the
    /// closure is off.
    pub(crate) matrix_closure_added_pairs: usize,
    /// #564: classify-wedge fixpoints the merge-churn guard stopped
    /// (`RUSTDL_WEDGE_MERGE_CHURN_GUARD`): a fixpoint that built nodes only to merge
    /// them away, with every blocker refused by the NN guard, returned no verdict, and
    /// its probe went to the main tableau. NOT `incomplete`: no pair was cut and no
    /// answer was guessed. A fall-through the tableau could not finish is reported by
    /// the fields that cover that. Diagnostic; 0 when the guard never fired. Since
    /// #620 it also counts a #376 re-fire loop of a decide with no deadline that churned
    /// the same way across its passes (`RUSTDL_WEDGE_REFIRE_BOUND`); that loop's
    /// pass-cap stop is not counted here, and its `Stalled` shows only as the probe's
    /// fall-through.
    pub(crate) wedge_merge_churn_stops: u64,
    /// #571: classify's consistency wedge returned `Stalled` (no verdict). Since
    /// #571 the main tableau then runs in what is left of the wedge's budget, and
    /// `stalled_wedge_fallback` says what it answered. Diagnostic.
    pub(crate) consistency_wedge_stalled: bool,
    /// #571: that consistency wedge's fixpoints the merge-churn guard stopped (and, since
    /// #620, its deadline-free re-fire loops that churned): the cause of the `Stalled`
    /// when non-zero, its deadline or another cap when 0.
    /// Separate from `wedge_merge_churn_stops`, which counts the classify wedge.
    pub(crate) consistency_wedge_merge_churn_stops: u64,
    /// #571: what the main-tableau fallback after a `Stalled` consistency wedge
    /// answered: `"consistent"` (a model), `"inconsistent"` (a clash), `"gave_up"`
    /// (no verdict in budget; `consistency_undetermined` stays set, unless a checked
    /// model settles it where `unread_existentials` left axioms out), or `null` when
    /// it did not run (`RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK=0`, no budget left,
    /// or no `Stalled` wedge).
    pub(crate) stalled_wedge_fallback: Option<&'static str>,
    /// #462/#475: probes (per-class unsat probes and pair probes) that ended in
    /// `NoVerdict` as an internal limit, likely a reasoner bug (#449): any probe with NO
    /// deadline (e.g. under `--pair-timeout-ms 0`), and any probe whose deterministic
    /// saturation stalled, budgeted or not. The command also prints a "likely a reasoner
    /// bug" note on stderr and exits 3. Each took its sound default and is also a
    /// timed-out pair, so `incomplete` is set; it is not counted as a decision-depth cut.
    /// It does NOT count every `NoVerdict`: on a budgeted probe that did not stall, a
    /// `NoVerdict` is the routine decision-depth cut (#288). 0 when there is none.
    pub(crate) no_verdict_pairs: usize,
    /// #574: of the cut pairs and probes, those cut by the tableau's decision-depth limit
    /// (`ClassificationStats::depth_capped_pairs`, #288), directly or through early
    /// abandon, rather than by a deadline or the node cap. A larger `--pair-timeout-ms`
    /// or node cap does not recover these; the deadline-free search
    /// (`--pair-timeout-ms 0`), whose limit is far larger, may. Each also sets
    /// `incomplete`; a #462 `NoVerdict` is counted in `no_verdict_pairs`, not here. 0 when
    /// there is none. Added without a `schema_version` bump.
    pub(crate) depth_capped_pairs: usize,
    pub(crate) unsatisfiable: Vec<String>,
    pub(crate) equivalent_groups: Vec<Vec<String>>,
    pub(crate) direct_subsumptions: Vec<[String; 2]>,
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #538: n-ary axioms (`DisjointClasses`, `DifferentIndividuals`, `DisjointUnion`,
    /// `Disjoint`/`EquivalentObjectProperties`, …) that repeated an operand. Their operands
    /// are a SET (OWL 2 Structural Specification §2.1), so a repeat says nothing:
    /// `DisjointClasses(:C :C)` does not make `C` unsat, `DifferentIndividuals(:a :a :b)`
    /// says only `a ≠ b`. `vacuous` counts those left with one operand, which say nothing
    /// at all (a one-member `DisjointUnion(D C)` still says `D ≡ C` and is not counted).
    /// Not an under-approximation under the set reading, so a SEPARATE field from
    /// `dropped`. `class_disjointness` counts the `DisjointClasses` and `DisjointUnion`
    /// axioms among them: under a list reading (Konclude's, and `HermiT`'s when one
    /// operand is left) the repeated class is empty, so a non-zero count makes
    /// `completeness_guaranteed` false (#775). The other two counts never affect it.
    /// All three are 0 when no operand was repeated.
    pub(crate) collapsed_operands: CollapsedOperandsJson,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// #692: source axioms that restrict a non-simple property (transitive, the result
    /// of a property chain, or above one) outside OWL 2 DL: `Functional`,
    /// `InverseFunctional`, `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` on
    /// one, or `≤n` (`n ≥ 1`), `≥n` (`n ≥ 2`) or `Self` on one. `HermiT` refuses such an
    /// ontology; rustdl reasons with the axioms, but the saturator does not merge on such
    /// a functional property (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`), and
    /// `RUSTDL_NONSIMPLE_DROP=1` drops them (then they are also in `dropped`). Positive
    /// answers are sound; a negative answer or a missing entailment may be wrong.
    /// Non-zero voids `completeness_guaranteed` where the surface has one, even with
    /// nothing in `dropped`; not masked by a proved inconsistency. Not a give-up, so
    /// separate from `incomplete`; the command also prints a stderr note. Added without
    /// a `schema_version` bump.
    pub(crate) nonsimple_out_of_profile: usize,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

/// `unread_existentials` in `classify --json` (`RUSTDL_UNREAD_ROLES`).
#[derive(Serialize, Clone, Default)]
pub(crate) struct UnreadExistentialsJson {
    /// How many axioms were left out, annotations ignored.
    pub(crate) left_out: usize,
    /// How many others were put back, since a class that they refer to is empty.
    pub(crate) put_back: usize,
    /// The result did not stand, so the whole ontology was classified after all. The result and
    /// every other field are those of that run.
    pub(crate) full_run: bool,
    /// Why, `null` without a full run.
    pub(crate) full_run_reason: Option<String>,
    /// Why nothing was left out, `null` if something was.
    pub(crate) not_used: Option<String>,
    /// Time of the search for such axioms, and of the copy without them and its conversion.
    pub(crate) scan_ms: u64,
}

/// `shared_model` in `classify --json` (`RUSTDL_SHARED_MODEL`, on by default).
///
/// The model is checked against the axioms of the input, so what is decided from it is not
/// part of `trusted_sat_refutations`. It raises no guarantee either: with every class
/// certified and no open pair, `completeness_guaranteed` still follows its own rules. A
/// construction that was refused, cut by the deadline or stopped by one of its bounds does
/// not set `incomplete`: the classes it leaves are searched as without the flag, and only a
/// cut there does.
#[derive(Serialize, Clone, Default)]
pub(crate) struct SharedModelJson {
    /// Classes with an element in a checked model, so satisfiable; their wedge search was
    /// skipped (`RUSTDL_SKIP_PROVEN_SEARCHES` may have skipped it already).
    pub(crate) certified: usize,
    /// Pairs `C ⊑ D` of a certified `C` that the models leave open and saturation does not
    /// prove: the only ones of those classes that need a test. An upper bound of the tests
    /// (a pair with an empty `D`, or below a refuted superclass, is not tested).
    pub(crate) open_pairs: usize,
    /// Decisions "not subsumed" taken from the models. Like `trusted_sat_refutations`, a
    /// count of decisions, not of distinct pairs.
    pub(crate) refuted_pairs: usize,
    /// Classes found empty by a proof from few axioms: those that the construction used on the
    /// way to a clash.
    pub(crate) proved_empty: usize,
    /// The other classes for which the construction ran into a clash, and which were therefore
    /// searched first. Not a result: such a class can be satisfiable.
    pub(crate) clash_candidates: usize,
    /// Why nothing was certified, `null` if something was: an axiom or expression that the
    /// checker does not support (`refused: …`), an axiom conversion dropped, a bound or
    /// deadline that stopped the construction or the check (`no model: …`), or that it was
    /// not tried (`too few classes need a search`; `no class needed a search`: saturation
    /// answered, or the run ended before).
    pub(crate) not_used: Option<String>,
    /// The limit that stopped the construction or the check (time, contexts, memory…) when some
    /// classes were certified already, `null` if none did or no class was left. The others were
    /// searched. Without any certified class, `not_used` says why instead.
    pub(crate) cut: Option<String>,
    /// Wall time of construction, checks and these proofs. Part of the label phase's time.
    pub(crate) wall_ms: u64,
}

/// `wedge_block_validation` in `classify --json` and `consistent --json` (#661).
#[derive(Serialize, Clone, Default)]
pub(crate) struct WedgeBlockValidationJson {
    pub(crate) sat_exits: u64,
    pub(crate) validated: u64,
    pub(crate) invalid: u64,
    pub(crate) unvalidatable: u64,
    pub(crate) truncated: u64,
    /// Exits under a clause set with a body that reaches past a node's neighbours (or a
    /// clause with no match plan): any block there counts as unvalidatable. (An `∃`/`≥`/`≤`
    /// head on a variable other than the centre also makes a block unvalidatable, unless it
    /// is found invalid, without counting here.)
    pub(crate) not_star_exits: u64,
    /// Exits under a clause set with a clause that reads a neighbour's class or counts
    /// neighbours; with none and star bodies, no subset block can be invalid.
    pub(crate) back_readable_exits: u64,
    /// `classify` only, and only with `RUSTDL_WEDGE_BLOCK_VALIDATE=1`,
    /// `RUSTDL_WEDGE_RECHECK_FLAGGED=1`, `RUSTDL_WEDGE_DISTRUST_INVALID=2` or
    /// `RUSTDL_WEDGE_DISTRUST_GAPS`: the classes it answered satisfiable from a label-cache wedge
    /// `Sat` whose exit the check counted invalid or unvalidatable, so the answer for each class
    /// can be traced to its own exit (its unsat probe's `ProbeBy::WedgeSat`). A class answered
    /// another way is not listed, and neither is a pair: a non-subsumption refuted from a
    /// flagged label oracle (a label prune) is not traced here.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) flagged_sat_classes: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) rechecked: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) changed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) undecided: Option<usize>,
    /// #896, `classify` unless `RUSTDL_WEDGE_DISTRUST_INVALID=0`. The check behind it is on by
    /// default, and so is this whole object, for `classify` and `consistent`. An `invalid` exit is
    /// then not used as evidence. An `unvalidatable` one still is: that count is what remains
    /// trusted without a check, and it does not set `incomplete`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) distrusted: Option<DistrustedModelsJson>,
    /// #896, unless `RUSTDL_WEDGE_DISTRUST_INVALID=0`: of `invalid`, the searches that found an
    /// answer once the blocks at fault were refused. Those were used and are not in
    /// `distrusted`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) repaired: Option<u64>,
    /// #896, with `RUSTDL_WEDGE_DISTRUST_GAPS`: exits that did not count as `invalid` and
    /// were not trusted all the same, because the graph touches something the wedge's
    /// clauses leave out, or at `=3` because the check could not judge it. So each is in
    /// `validated` or `unvalidatable` too, and its class or pair in `distrusted`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) uncovered: Option<u64>,
    /// #892, with `RUSTDL_WEDGE_DEEP_BODIES=1`: of `validated`, the graphs that passed once
    /// labels had been added to them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) completed: Option<u64>,
    /// #892, with `RUSTDL_WEDGE_DEEP_BODIES=1`: of `unvalidatable`, the exits beside an axiom
    /// whose body reads two or more steps. They are trusted, so above 0 an answer can be
    /// missing although `incomplete` is false.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) deep_unjudged: Option<u64>,
}

/// #896: what `classify` did about wedge models that are not models.
#[derive(Serialize, Clone)]
pub(crate) struct DistrustedModelsJson {
    /// Classes whose label model was dropped.
    pub(crate) classes: usize,
    /// Pairs whose countermodel was dropped.
    pub(crate) pairs: usize,
    /// Of both, how many the main tableau left undecided, tried or not. Non-zero implies
    /// `incomplete`.
    pub(crate) undecided: usize,
}

/// [`WedgeBlockValidationJson`] for this process, `None` with the check and the diagnostics off.
pub(crate) fn wedge_block_validation_json(
    stats: Option<&owl_dl_reasoner::ClassificationStats>,
) -> Option<WedgeBlockValidationJson> {
    let recheck = stats.filter(|_| owl_dl_reasoner::wedge_recheck_flagged_enabled());
    let distrust = owl_dl_reasoner::wedge_distrust_invalid_enabled();
    // The list can have thousands of classes, so not by default.
    let list_flagged = recheck.is_some()
        || owl_dl_reasoner::wedge_block_validate_enabled()
        || owl_dl_reasoner::wedge_distrust_stricter_enabled();
    (distrust || list_flagged).then(|| {
        let v = owl_dl_reasoner::wedge_block_validation();
        WedgeBlockValidationJson {
            sat_exits: v.sat_exits,
            validated: v.validated,
            invalid: v.invalid,
            unvalidatable: v.unvalidatable,
            truncated: v.truncated,
            not_star_exits: v.not_star_exits,
            back_readable_exits: v.back_readable_exits,
            flagged_sat_classes: stats
                .filter(|_| list_flagged)
                .map(|s| s.wedge_block_flagged_sat_classes.clone()),
            rechecked: recheck.map(|s| s.wedge_rechecked),
            changed: recheck.map(|s| s.wedge_changed),
            undecided: recheck.map(|s| s.wedge_undecided),
            distrusted: stats.filter(|_| distrust).map(|s| DistrustedModelsJson {
                classes: s.wedge_invalid_classes,
                pairs: s.wedge_invalid_pairs,
                undecided: s.wedge_invalid_undecided,
            }),
            repaired: distrust.then_some(v.repaired),
            uncovered: (distrust && owl_dl_reasoner::wedge_distrust_gaps_enabled())
                .then_some(v.uncovered),
            completed: (distrust && owl_dl_reasoner::wedge_deep_bodies_enabled())
                .then_some(v.completed),
            deep_unjudged: (distrust && owl_dl_reasoner::wedge_deep_bodies_enabled())
                .then_some(v.deep_unjudged),
        }
    })
}

/// `collapsed_operands` in `classify --json` and `consistent --json` (#538).
#[derive(Serialize, Clone, Copy, Default)]
pub(crate) struct CollapsedOperandsJson {
    pub(crate) axioms: u64,
    pub(crate) vacuous: u64,
    pub(crate) class_disjointness: u64,
}

impl From<owl_dl_core::CollapsedOperands> for CollapsedOperandsJson {
    fn from(c: owl_dl_core::CollapsedOperands) -> Self {
        Self {
            axioms: c.axioms,
            vacuous: c.vacuous,
            class_disjointness: c.class_disjointness,
        }
    }
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct ConsistentJson {
    pub(crate) schema_version: u32,
    pub(crate) consistent: bool,
    /// #182: `true` when `consistent` is a GIVE-UP reported in its sound
    /// direction (fall-through deadline / node cap, or the #344 data-counting
    /// verification of a wedge `Sat` giving up), not a witnessed verdict.
    pub(crate) incomplete: bool,
    /// #392: `consistent: true` rests only on the consistency wedge's `Sat`, which
    /// no main-tableau run verified (the wedge is not proven complete). A trust
    /// decision, not a give-up, so it is SEPARATE from `incomplete`; broader than
    /// `wedge_clauses_refused`. The same flag as `sat-expr`/`subclass-expr`/`prove`
    /// `--json` (#401). Never set with `consistent: false`.
    ///
    /// #918: also set after a main-tableau model where `data_case_split_risk` is set and the
    /// ontology has individuals: the main tableau does not split data values by cases either.
    ///
    /// #661: the wedge's model is not validated. #708 re-decides it on the main
    /// tableau only when the graph holds a non-equality block
    /// (`consistency_wedge_blocks_reverified`). An *equality* block can still leave a
    /// graph that violates a clause outside the guarded linear path check. So
    /// with this flag set, `consistent: true` may be wrong
    /// (`docs/known-limitations/wedge-trusted-sat-not-validated.md`).
    pub(crate) relies_on_trusted_consistency: bool,
    /// #661: consistency-wedge models this run did not trust because their graph held a
    /// non-equality block (subset pair-blocking can leave a graph that is not a model),
    /// or because the scan for one ran out of `RUSTDL_WEDGE_BLOCK_VERIFY_MS` (counted as
    /// holding one). Each was decided on the main tableau within the same budget: a
    /// clash makes the KB inconsistent, a model makes `consistent: true` verified (not where
    /// `data_case_split_risk` is set, #918), and a
    /// give-up keeps the wedge's `consistent: true` with `relies_on_trusted_consistency`
    /// set. Diagnostic; 0 when none, or with `RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS=0`.
    /// Added without a `schema_version` bump.
    pub(crate) consistency_wedge_blocks_reverified: u64,
    /// #661, #896: the verdicts of the block check, which is on by default
    /// (`RUSTDL_WEDGE_DISTRUST_INVALID=0` turns it off, and this field with it), at every top-level
    /// hypertableau `Sat` of this run (classify's wedge and the consistency wedge). `invalid` exits
    /// held a block whose unravelling violates a clause, or a node of the unravelling that a clause
    /// fails at (a node the wedge never expanded, `late1`), so the graph the `Sat` came from is not
    /// a model; `unvalidatable` exits held a block or a clause the local check cannot decide
    /// (`truncated` of them ran out of the check's step budget). An `invalid` graph is not used as
    /// evidence, an `unvalidatable` one is. The counts are not part of `completeness_guaranteed`,
    /// and of `incomplete` only `distrusted.undecided` is; `validated` is only as
    /// good as the local check (`docs/known-limitations/wedge-trusted-sat-not-validated.md`).
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) wedge_block_validation: Option<WedgeBlockValidationJson>,
    /// #712: main-tableau `Sat`s in this run that rested on any pair block in a context
    /// whose role chains the #671 encoding does not cover (a fallback such as the state
    /// cap, a late reader, or `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to
    /// give a model there: a chain can carry a requirement past the parent pair (`late1`,
    /// `cap_lp3`, misses on main too), and where a strict run (main's rule, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`) gave up, the rerun's one-sided chain-`sup` edge
    /// comparison is a heuristic (`docs/known-limitations/tableau-blocking-outside-regime.md`).
    /// A `satisfiable` or "not entailed" may then be a miss, and a `consistent: true` is
    /// flagged `relies_on_trusted_consistency`. Conservative: a block on a branch the search
    /// left counts. 0 means no main-tableau `Sat` in such a context used a block; it says
    /// nothing about blocks in encoded contexts (#674's residual). Added without a
    /// `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    /// #357: clauses the consistency wedge cannot match, which therefore never fire,
    /// so a `consistent: true` from the wedge may miss a clash. A SEPARATE field from
    /// `incomplete` (a give-up), as in `classify --json`. Counted whenever the
    /// consistency wedge was consulted; 0 when it was not.
    pub(crate) wedge_clauses_refused: usize,
    /// #558: beside `wedge_clauses_refused`, the deferral events of the consistency
    /// wedge's clausifier (encodings it skipped; one axiom can count more than once),
    /// so a `consistent: true` from the wedge may miss a clash they cause. Counted
    /// whenever the wedge was consulted. 0 does not mean the wedge saw the whole KB: some drops are not counted (axiom kinds the clausifier ignores, its `_ => {}` arm; and, unless the opt-in `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` is on, the pairwise-disjointness half of a `DisjointUnion` whose members do not encode, which that flag clausifies or counts).
    pub(crate) wedge_clauses_deferred: usize,
    /// #613: 1 when `consistent: true` rests on the clause set WITHOUT #600's
    /// complex-disjointness fallback, because the run with it was cut or skipped
    /// (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`): a clash only those axioms cause can be
    /// missed. Not a give-up, so separate from `incomplete`. Added without a
    /// `schema_version` bump.
    pub(crate) complex_disjoint_unverified: usize,
    /// #722 stage 3b: distinct check-time string-language products the check budget
    /// `RUSTDL_STRING_CHECK_WORK` cut, each a datatype clash that may be missing (a miss,
    /// never a false positive). Not a give-up of the run, so separate from `incomplete`.
    /// 0 on an ontology with no string-language key. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    pub(crate) no_verdict: bool,
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #538: as in `classify --json`. A repeated operand of `DifferentIndividuals` or
    /// `DisjointClasses` no longer makes the ontology inconsistent.
    pub(crate) collapsed_operands: CollapsedOperandsJson,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// #692: source axioms that restrict a non-simple property (transitive, the result
    /// of a property chain, or above one) outside OWL 2 DL: `Functional`,
    /// `InverseFunctional`, `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` on
    /// one, or `≤n` (`n ≥ 1`), `≥n` (`n ≥ 2`) or `Self` on one. `HermiT` refuses such an
    /// ontology; rustdl reasons with the axioms, but the saturator does not merge on such
    /// a functional property (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`), and
    /// `RUSTDL_NONSIMPLE_DROP=1` drops them (then they are also in `dropped`). Positive
    /// answers are sound; a negative answer or a missing entailment may be wrong.
    /// Non-zero voids `completeness_guaranteed` of the run that reads it (`classify`), even with
    /// nothing in `dropped`; not masked by a proved inconsistency. Not a give-up, so
    /// separate from `incomplete`; the command also prints a stderr note. Added without
    /// a `schema_version` bump.
    pub(crate) nonsimple_out_of_profile: usize,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

/// One entry of `VerifyElJson::violations`.
#[derive(Serialize)]
pub(crate) struct VerifyElViolationJson {
    pub(crate) axiom_index: usize,
    pub(crate) note: String,
}

/// `--json` output for `verify-el`. `verdict` is one of `"verified"` /
/// `"violated"` / `"unresolved"` (never inferred from the other fields, to
/// keep a machine reader from having to reconstruct it) — see
/// `main.rs::verify_el_verdict_str`. `unresolved` carries the `Debug`
/// rendering of every [`owl_dl_verify::UnresolvedReason`], SORTED before this
/// struct is built (never in whatever order the model builder happened to
/// discover them in) — the CLI-level half of the byte-identity guarantee
/// `--json` run twice must satisfy; see `main.rs::sorted_debug_strings`.
#[derive(Serialize)]
pub(crate) struct VerifyElJson {
    pub(crate) schema_version: u32,
    pub(crate) verdict: &'static str,
    pub(crate) domain_size: usize,
    pub(crate) axioms_checked: usize,
    pub(crate) violations: Vec<VerifyElViolationJson>,
    pub(crate) unresolved: Vec<String>,
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
}

#[derive(Serialize)]
pub(crate) struct IndividualTypesJson {
    pub(crate) iri: String,
    pub(crate) types: Vec<String>,
    pub(crate) direct_types: Vec<String>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[derive(Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct RealizeJson {
    pub(crate) schema_version: u32,
    /// At least one instance probe was CUT rather than refuted, so a reported type
    /// set may be short. Mirrors `classify --json`'s field of the same name, which
    /// `realize` lacked entirely until 2026-08-18 — a consumer could not tell a
    /// complete type set from a truncated one. See `Realization::incomplete`.
    pub(crate) incomplete: bool,
    /// #574: at least one cut instance probe hit the tableau's decision-depth limit
    /// (`Realization::depth_capped`), where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or
    /// node cap does not help and the deadline-free probe (`=0`) may. Implies
    /// `incomplete`. It covers the instance probes only: a depth cut in realize's own
    /// classification step sets neither field.
    pub(crate) depth_capped: bool,
    /// The pseudo-model witness prune was ACTIVE, so some reported non-memberships were
    /// SKIPPED rather than refuted by a probe. Distinct from `incomplete` (which reports
    /// CUT probes) and NOT implied by it: the prune's loss is silent, leaving
    /// `incomplete: false`. See `Realization::witness_prune_active`.
    pub(crate) witness_prune_active: bool,
    /// The prune was active AND its witness may lack an entailed type (#387), so a
    /// type may be missing with `incomplete: false`. `false` with the prune active
    /// means no known reason for loss, NOT a guarantee that nothing was dropped. See
    /// `Realization::witness_prune_may_drop`.
    pub(crate) witness_prune_may_drop: bool,
    /// Why the witness may lack an entailed type, as stable names (`branched`,
    /// `deferred_clauses`, `refused_clauses`, `reseed_net_off`,
    /// `inverse_functional_max_off`, `wedge_model_non_equality_block`); empty when the
    /// prune was not active or none applies. `wedge_model_non_equality_block` (#661): the
    /// witness is a consistency-wedge graph whose pair-blocking held a non-equality
    /// (subset) block, so it need not be a model and may be a wrong one. See
    /// `WitnessPruneReasons`.
    pub(crate) witness_prune_reasons: Vec<&'static str>,
    /// Some individual has two `direct_types` whose subsumption was left undecided
    /// (#388), so a `direct_types` list may hold a strict superclass of another entry;
    /// every entry is still a genuine type. Distinct from `incomplete` (a type may be
    /// missing) and from `witness_prune_active`, not implied by either, and does not
    /// cover them. See `Realization::direct_types_unverified`.
    pub(crate) direct_types_unverified: bool,
    /// #583: with `direct_types_unverified`, at least one of the #388 checks was cut by
    /// the tableau's decision-depth limit, where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`
    /// does not help and the deadline-free check (`=0`) may. `false` with
    /// `direct_types_unverified`: a deadline or the node cap cut the checks (a larger
    /// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or `RUSTDL_MAX_NODES` may decide them), or they did
    /// not run. "At least one": other checks may have been cut otherwise. Implies `direct_types_unverified`.
    /// Added without a `schema_version` bump. See `Realization::direct_types_depth_capped`.
    pub(crate) direct_types_depth_capped: bool,
    /// #429: the classification under this realization took the ontology as
    /// consistent on a consistency-wedge `Sat` alone (the `consistent --json` /
    /// `classify --json` field). Not a give-up. See
    /// `Realization::relies_on_trusted_consistency`.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #661: consistency-wedge models this run did not trust because their graph held a
    /// non-equality block (subset pair-blocking can leave a graph that is not a model),
    /// or because the scan for one ran out of `RUSTDL_WEDGE_BLOCK_VERIFY_MS` (counted as
    /// holding one). Each was decided on the main tableau within the same budget: a
    /// clash makes the KB inconsistent, a model makes `consistent: true` verified (not where
    /// `data_case_split_risk` is set, #918), and a
    /// give-up keeps the wedge's `consistent: true` with `relies_on_trusted_consistency`
    /// set. Diagnostic; 0 when none, or with `RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS=0`.
    /// Added without a `schema_version` bump.
    pub(crate) consistency_wedge_blocks_reverified: u64,
    /// #712: main-tableau `Sat`s in this run that rested on any pair block in a context
    /// whose role chains the #671 encoding does not cover (a fallback such as the state
    /// cap, a late reader, or `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to
    /// give a model there: a chain can carry a requirement past the parent pair (`late1`,
    /// `cap_lp3`, misses on main too), and where a strict run (main's rule, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`) gave up, the rerun's one-sided chain-`sup` edge
    /// comparison is a heuristic (`docs/known-limitations/tableau-blocking-outside-regime.md`).
    /// A `satisfiable` or "not entailed" may then be a miss, and a `consistent: true` is
    /// flagged `relies_on_trusted_consistency`. Conservative: a block on a branch the search
    /// left counts. 0 means no main-tableau `Sat` in such a context used a block; it says
    /// nothing about blocks in encoded contexts (#674's residual). Added without a
    /// `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    /// #613: 1 when these types come from the run on the clause set WITHOUT #600's
    /// complex-disjointness fallback, because the run with it was cut (`incomplete`
    /// there) or skipped (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS=0`): a type, or the
    /// inconsistency, that only those axioms entail can be missing. Separate from
    /// `incomplete`, which describes the run reported. Added without a `schema_version`
    /// bump. See `Realization::complex_disjoint_unverified`.
    pub(crate) complex_disjoint_unverified: usize,
    /// #722 stage 3b: distinct check-time string-language products the check budget
    /// `RUSTDL_STRING_CHECK_WORK` cut, each a datatype clash that may be missing (a miss,
    /// never a false positive). Not a give-up of the run, so separate from `incomplete`.
    /// 0 on an ontology with no string-language key. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #493: a probe ended in `NoVerdict` as an internal limit, likely a reasoner bug
    /// (#449): a probe with no deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`), or one
    /// whose deterministic saturation stalled, budgeted or not (#475). The command also
    /// prints a "likely a reasoner bug" note on stderr and exits 3, after this JSON. It
    /// covers the realize classification, every instance probe (anonymous individuals'
    /// too) and #388's direct-types checks. Each took its sound default, so `incomplete`
    /// is set too. A plain depth cut, deadline or node cap does not set it. Not covered:
    /// the pseudo-model witness build. (Realize runs no #369 lazy consistency check.)
    pub(crate) no_verdict: bool,
    /// #539: the run was `realize --saturation-only`, which reads types off the EL
    /// saturation closure alone and runs no tableau probe and no consistency check.
    /// A sound under-approximation: every listed type is entailed, but a type may
    /// be MISSING with every other flag clean, and an inconsistent ontology (where
    /// every type is entailed) may go undetected. `false` on a plain `realize`.
    pub(crate) saturation_only: bool,
    pub(crate) individuals: Vec<IndividualTypesJson>,
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct DisjointJson {
    pub(crate) schema_version: u32,
    pub(crate) incomplete: bool,
    pub(crate) disjoint_classes: Vec<[String; 2]>,
    pub(crate) disjoint_object_properties: Vec<[String; 2]>,
    pub(crate) disjoint_data_properties: Vec<[String; 2]>,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    pub(crate) no_verdict: bool,
    /// #369/#739: the property half's consistency decision (the same bounded decision
    /// as `property-hierarchy`, run on an empty answer too) gave up, so its answer may be
    /// that of an inconsistent KB. The class half reports through classify's own
    /// inconsistency verdict.
    pub(crate) consistency_undetermined: bool,
    /// #739: the property half took the KB as consistent on the consistency wedge's model
    /// alone, or on a main-tableau model that rested on a pair block under unencoded role
    /// chains (#712), as `consistent --json` reports it. Added without a `schema_version`
    /// bump.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #722 stage 3b / #739: string-language checks the `RUSTDL_STRING_CHECK_WORK` budget
    /// cut during the property half's consistency decision, each a clash that may be
    /// missing (never a false one), so the KB may be inconsistent. The class half reports
    /// its own cuts through `incomplete`. 0 on the light route
    /// (`RUSTDL_PROPERTY_CONSISTENCY=0`). Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #389/#390: constructs present that the property half of this surface (the class half reports through `incomplete`) ignores and that
    /// can entail a relation it would report (see
    /// `owl_dl_reasoner::property_structural_gaps`). Empty means none of the known
    /// routes occurs, not that the answer is complete. Separate from `incomplete`,
    /// which means only that a deadline cut a probe.
    pub(crate) structural_gaps: Vec<String>,
    /// #579: the axioms conversion dropped, by kind (an unresolved `Import`, a
    /// rule, `HasKey`, …), as in `classify --json`. Non-empty means the answer was
    /// computed without them.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct SatExprJson {
    pub(crate) schema_version: u32,
    /// A probe gave up (node cap): the verdict is the sound direction of no
    /// verdict, and the command exits 3 (#363 A2). Give-up only, as on the other
    /// query JSONs (#395); an answer off the pure-EL fast path is reported by
    /// `completeness_guaranteed`. (Before package 2 this was also `true` whenever
    /// the ontology was not pure EL.)
    pub(crate) incomplete: bool,
    /// The verdict is guaranteed complete: answered on the pure-EL fast path,
    /// nothing gave up, and conversion dropped no axiom (#540): neither the
    /// input's nor the query expression's own. The stderr `warning:` names
    /// those drops (from the probed conversion, so query-side drops too). `false` means a "satisfiable" / "not entailed" is not
    /// proven complete, not that it is wrong (as `classify --json`).
    pub(crate) completeness_guaranteed: bool,
    /// #401: the verdict was reached with the `ABox` seed dropped (it cannot
    /// affect the answer: the ontology and the expression have no nominal), and
    /// the consistency that licensed dropping it rests on a trusted wedge `Sat`
    /// rather than a main-tableau model, as `consistent`'s own answer does. A
    /// wrong `Sat` there could only make the answer a miss, never a false
    /// positive. Separate from `incomplete`; not a give-up.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #613: the answer rests on the clause set without #600's complex-disjointness
    /// fallback, because the run with it was cut or skipped (the `ABox` was dropped
    /// on the weaker tier's consistency `Sat`, or the lazy consistency check took
    /// it). A miss signal, not a give-up. Added without a `schema_version` bump.
    pub(crate) complex_disjoint_unverified: usize,
    /// #722 stage 3b: string-language checks the `RUSTDL_STRING_CHECK_WORK` budget cut
    /// (summed over the query and its lazy consistency check), each a clash that may be
    /// missing, never a false one. Non-zero voids `completeness_guaranteed`; separate from
    /// `incomplete`. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #369: a positive answer whose KB consistency stayed undetermined (the
    /// consistency wedge stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`;
    /// on a KB with no individual, #457's bounded main-tableau check ran past
    /// `RUSTDL_CONSISTENCY_FALLBACK_MS`), so it may be the vacuous answer of an
    /// inconsistent KB. Separate from `incomplete`; not a give-up. A KB found
    /// inconsistent is an error instead.
    pub(crate) consistency_undetermined: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    /// #712: main-tableau `Sat`s in this run that rested on any pair block in a context
    /// whose role chains the #671 encoding does not cover (a fallback such as the state
    /// cap, a late reader, or `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to
    /// give a model there: a chain can carry a requirement past the parent pair (`late1`,
    /// `cap_lp3`, misses on main too), and where a strict run (main's rule, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`) gave up, the rerun's one-sided chain-`sup` edge
    /// comparison is a heuristic (`docs/known-limitations/tableau-blocking-outside-regime.md`).
    /// A `satisfiable` or "not entailed" may then be a miss, and a `consistent: true` is
    /// flagged `relies_on_trusted_consistency`. Conservative: a block on a branch the search
    /// left counts. 0 means no main-tableau `Sat` in such a context used a block; it says
    /// nothing about blocks in encoded contexts (#674's residual). Added without a
    /// `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    pub(crate) no_verdict: bool,
    pub(crate) satisfiable: bool,
    /// The axioms conversion dropped, by kind, the query expression's included
    /// (`CeVerdict::dropped`), as in the other outputs. Non-empty means the answer was computed
    /// without them, so `satisfiable: true` may be wrong; it voids `completeness_guaranteed`. Also a stderr
    /// warning. Added without a `schema_version` bump.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct SubclassExprJson {
    pub(crate) schema_version: u32,
    /// A probe gave up (node cap): the verdict is the sound direction of no
    /// verdict, and the command exits 3 (#363 A2). Give-up only, as on the other
    /// query JSONs (#395); an answer off the pure-EL fast path is reported by
    /// `completeness_guaranteed`. (Before package 2 this was also `true` whenever
    /// the ontology was not pure EL.)
    pub(crate) incomplete: bool,
    /// The verdict is guaranteed complete: answered on the pure-EL fast path,
    /// nothing gave up, and conversion dropped no axiom (#540): neither the
    /// input's nor the query expression's own. The stderr `warning:` names
    /// those drops (from the probed conversion, so query-side drops too). `false` means a "satisfiable" / "not entailed" is not
    /// proven complete, not that it is wrong (as `classify --json`).
    pub(crate) completeness_guaranteed: bool,
    /// #401: the verdict was reached with the `ABox` seed dropped (it cannot
    /// affect the answer: the ontology and the expression have no nominal), and
    /// the consistency that licensed dropping it rests on a trusted wedge `Sat`
    /// rather than a main-tableau model, as `consistent`'s own answer does. A
    /// wrong `Sat` there could only make the answer a miss, never a false
    /// positive. Separate from `incomplete`; not a give-up.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #613: the answer rests on the clause set without #600's complex-disjointness
    /// fallback, because the run with it was cut or skipped (the `ABox` was dropped
    /// on the weaker tier's consistency `Sat`, or the lazy consistency check took
    /// it). A miss signal, not a give-up. Added without a `schema_version` bump.
    pub(crate) complex_disjoint_unverified: usize,
    /// #722 stage 3b: string-language checks the `RUSTDL_STRING_CHECK_WORK` budget cut
    /// (summed over the query and its lazy consistency check), each a clash that may be
    /// missing, never a false one. Non-zero voids `completeness_guaranteed`; separate from
    /// `incomplete`. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #369: a positive answer whose KB consistency stayed undetermined (the
    /// consistency wedge stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`;
    /// on a KB with no individual, #457's bounded main-tableau check ran past
    /// `RUSTDL_CONSISTENCY_FALLBACK_MS`), so it may be the vacuous answer of an
    /// inconsistent KB. Separate from `incomplete`; not a give-up. A KB found
    /// inconsistent is an error instead.
    pub(crate) consistency_undetermined: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    /// #712: main-tableau `Sat`s in this run that rested on any pair block in a context
    /// whose role chains the #671 encoding does not cover (a fallback such as the state
    /// cap, a late reader, or `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to
    /// give a model there: a chain can carry a requirement past the parent pair (`late1`,
    /// `cap_lp3`, misses on main too), and where a strict run (main's rule, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`) gave up, the rerun's one-sided chain-`sup` edge
    /// comparison is a heuristic (`docs/known-limitations/tableau-blocking-outside-regime.md`).
    /// A `satisfiable` or "not entailed" may then be a miss, and a `consistent: true` is
    /// flagged `relies_on_trusted_consistency`. Conservative: a block on a branch the search
    /// left counts. 0 means no main-tableau `Sat` in such a context used a block; it says
    /// nothing about blocks in encoded contexts (#674's residual). Added without a
    /// `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    pub(crate) no_verdict: bool,
    pub(crate) entailed: bool,
    /// The axioms conversion dropped, by kind, the query expression's included
    /// (`CeVerdict::dropped`), as in the other outputs. Non-empty means the answer was computed
    /// without them, so `entailed: false` may be wrong; it voids `completeness_guaranteed`. Also a stderr
    /// warning. Added without a `schema_version` bump.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct InstancesExprJson {
    pub(crate) schema_version: u32,
    /// At least one instance probe was cut, so members may be missing; those
    /// listed are sound (#363 A2). Give-up only (#395); exit 0, as `instances`.
    /// (Before package 2 this was also `true` whenever the ontology was not pure
    /// EL.)
    pub(crate) incomplete: bool,
    /// #613: the answer rests on the clause set without #600's complex-disjointness
    /// fallback, because the run with it was cut or skipped (the `ABox` was dropped
    /// on the weaker tier's consistency `Sat`, or the lazy consistency check took
    /// it). A miss signal, not a give-up. Added without a `schema_version` bump.
    pub(crate) complex_disjoint_unverified: bool,
    /// #722 stage 3b: string-language checks the `RUSTDL_STRING_CHECK_WORK` budget cut
    /// (summed over the query and its lazy consistency check), each a clash that may be
    /// missing, never a false one. Non-zero voids `completeness_guaranteed`; separate from
    /// `incomplete`. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #574: at least one cut instance probe hit the tableau's decision-depth limit
    /// (`CeInstances::depth_capped`), where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or
    /// node cap does not help and the deadline-free probe (`=0`) may. Implies
    /// `incomplete`.
    pub(crate) depth_capped: bool,
    /// The list is guaranteed complete: the instance query ran on the realize
    /// saturation fast path and conversion dropped no axiom (#540). Off it the tableau path's pseudo-model prune is not
    /// proven complete, so this is `false` even when nothing was cut.
    pub(crate) completeness_guaranteed: bool,
    /// #369: the answer was positive and the KB's consistency stayed
    /// undetermined (the consistency wedge stalled or was cut), so it may be the
    /// vacuous answer of an inconsistent KB. Separate from `incomplete`; not a
    /// give-up. A KB found inconsistent is an error instead.
    pub(crate) consistency_undetermined: bool,
    /// #493: an instance probe ended in `NoVerdict` as an internal limit, likely a
    /// reasoner bug (#449): a probe with no deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`),
    /// or one whose deterministic saturation stalled, budgeted or not (#475). The command
    /// also prints a "likely a reasoner bug" note on stderr and exits 3, after this JSON.
    /// The probe took its sound default, so `incomplete` is set too. A plain depth cut,
    /// deadline or node cap does not set it. #493: a stall of the #369 lazy consistency
    /// check's own probe (after a positive answer) sets it with `consistency_undetermined`.
    pub(crate) no_verdict: bool,
    /// #712 (#674, Codex's review of #791): main-tableau `Sat`s during this query that rested
    /// on a pair block where the #671 encoding of role chains fell back
    /// (`CeInstances::unencoded_chain_block_sats`, a per-call delta). Non-zero: a member may be
    /// missing (the stderr note says the same); 0 excludes only that failure mode. Added
    /// without a `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    pub(crate) instances: Vec<String>,
    /// The axioms conversion dropped, by kind, the query expression's included
    /// (`CeInstances::dropped`), as in the other outputs. Non-empty means the answer was computed
    /// without them, so an instance may be missing; it voids `completeness_guaranteed`. Also a stderr
    /// warning. Added without a `schema_version` bump.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

#[must_use]
pub(crate) fn build_sat_expr_json(v: &owl_dl_reasoner::CeVerdict) -> SatExprJson {
    SatExprJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: v.universal_role_ordinary(),
        data_case_split_risk: v.data_case_split_risk(),
        incomplete: v.incomplete(),
        completeness_guaranteed: v.completeness_guaranteed(),
        relies_on_trusted_consistency: v.relies_on_trusted_consistency(),
        complex_disjoint_unverified: v.complex_disjoint_unverified(),
        string_check_incomplete: v.string_check_incomplete(),
        consistency_undetermined: v.consistency_undetermined(),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        no_verdict: v.no_verdict(),
        satisfiable: v.holds(),
        dropped: v.dropped().by_kind().clone(),
    }
}

#[must_use]
pub(crate) fn build_subclass_expr_json(v: &owl_dl_reasoner::CeVerdict) -> SubclassExprJson {
    SubclassExprJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: v.universal_role_ordinary(),
        data_case_split_risk: v.data_case_split_risk(),
        incomplete: v.incomplete(),
        completeness_guaranteed: v.completeness_guaranteed(),
        relies_on_trusted_consistency: v.relies_on_trusted_consistency(),
        complex_disjoint_unverified: v.complex_disjoint_unverified(),
        string_check_incomplete: v.string_check_incomplete(),
        consistency_undetermined: v.consistency_undetermined(),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        no_verdict: v.no_verdict(),
        entailed: v.holds(),
        dropped: v.dropped().by_kind().clone(),
    }
}

#[must_use]
pub(crate) fn build_instances_expr_json(r: &owl_dl_reasoner::CeInstances) -> InstancesExprJson {
    let mut instances = r.individuals().to_vec();
    instances.sort();
    InstancesExprJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: r.universal_role_ordinary(),
        data_case_split_risk: r.data_case_split_risk(),
        incomplete: r.incomplete(),
        complex_disjoint_unverified: r.complex_disjoint_unverified(),
        string_check_incomplete: r.string_check_incomplete(),
        depth_capped: r.depth_capped(),
        completeness_guaranteed: r.completeness_guaranteed(),
        consistency_undetermined: r.consistency_undetermined(),
        no_verdict: r.no_verdict(),
        unencoded_chain_block_sats: r.unencoded_chain_block_sats(),
        instances,
        dropped: r.dropped().by_kind().clone(),
    }
}

#[must_use]
pub(crate) fn build_classify_json(
    h: &Classification,
    dropped: BTreeMap<String, u64>,
) -> ClassifyJson {
    let stats = h.stats();

    let mut unsatisfiable: Vec<String> = h
        .unsatisfiable_classes()
        .into_iter()
        .map(str::to_owned)
        .collect();
    unsatisfiable.sort();

    // Equivalence groups: for each class, its equivalence peers; canonicalise
    // by sorting each group and deduping groups (a group is emitted once).
    // Unsatisfiable classes are EXCLUDED: they are all mutually equivalent
    // (≡ ⊥), so `equivalent_classes` returns the whole unsat set for any of
    // them — a spurious peer group. They belong in `unsatisfiable` (the
    // bottom node), not in `equivalent_groups`.
    let unsat_set: std::collections::HashSet<&str> =
        unsatisfiable.iter().map(String::as_str).collect();
    let mut groups: Vec<Vec<String>> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for c in h.classes() {
        if seen.contains(c) || unsat_set.contains(c.as_str()) {
            continue;
        }
        let mut group: Vec<String> = h
            .equivalent_classes(c)
            .into_iter()
            .filter(|e| !unsat_set.contains(e))
            .map(str::to_owned)
            .collect();
        if !group.iter().any(|g| g == c) {
            group.push(c.clone());
        }
        group.sort();
        group.dedup();
        for g in &group {
            seen.insert(g.clone());
        }
        if group.len() > 1 {
            groups.push(group);
        }
    }
    groups.sort();

    // Unsatisfiable subjects are excluded here for the same reason they are
    // excluded from `equivalent_groups` just above: `≡ ⊥` makes their parent
    // set spurious, and they belong in `unsatisfiable`. See
    // `Classification::taxonomy_direct_subsumers`.
    let mut direct_subsumptions: Vec<[String; 2]> = Vec::new();
    for c in h.classes() {
        for sup in h.taxonomy_direct_subsumers(c) {
            direct_subsumptions.push([c.clone(), sup.to_owned()]);
        }
    }
    direct_subsumptions.sort();
    direct_subsumptions.dedup();

    ClassifyJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: stats.universal_role_ordinary && !stats.inconsistent,
        data_case_split_risk: stats.data_case_split_risk && !stats.inconsistent,
        nonsimple_out_of_profile: stats.nonsimple_out_of_profile,
        consistent: !stats.inconsistent,
        incomplete: deadline_flags(&stats).0,
        prep_timed_out: deadline_flags(&stats).1,
        conversion_timed_out: deadline_flags(&stats).2,
        parse_timed_out: false,
        consistency_undetermined: stats.consistency_undetermined && !stats.inconsistent,
        relies_on_trusted_consistency: stats.relies_on_trusted_consistency,
        consistency_wedge_blocks_reverified: owl_dl_reasoner::consistency_wedge_blocks_reverified(),
        wedge_block_validation: wedge_block_validation_json(Some(&stats)),
        shared_model: stats.shared_model.as_ref().map(|m| SharedModelJson {
            certified: m.certified,
            open_pairs: m.open_pairs,
            refuted_pairs: stats.shared_model_pruned,
            proved_empty: m.proved_empty,
            clash_candidates: m.clash_candidates,
            not_used: m.not_used.clone(),
            cut: m.cut.clone(),
            wall_ms: m.wall_ms,
        }),
        unread_existentials: stats.unread.as_ref().map(|u| UnreadExistentialsJson {
            left_out: u.left_out,
            put_back: u.put_back,
            full_run: u.full_run,
            full_run_reason: u.full_run_reason.clone(),
            not_used: u.not_used.clone(),
            scan_ms: u.scan_ms,
        }),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        trusted_sat_refutations: trusted_sat_risk(&stats),
        completeness_guaranteed: h.completeness_guaranteed(),
        wedge_hierarchy_blind: stats.wedge_hierarchy_blind,
        recovered_wedge_timeouts: stats.recovered_wedge_timeouts,
        string_check_incomplete: stats.string_check_incomplete,
        wedge_abox_blind: stats.wedge_abox_blind,
        wedge_abox_demoted: stats.wedge_abox_demoted,
        tbox_individuals_unseeded: stats.tbox_individuals_unseeded,
        wedge_clauses_refused: stats.wedge_clauses_refused,
        wedge_clauses_deferred: stats.wedge_clauses_deferred,
        complex_disjoint_unverified: stats.complex_disjoint_unverified,
        consistency_wedge_clauses_refused: stats.consistency_wedge_clauses_refused,
        consistency_wedge_clauses_deferred: stats.consistency_wedge_clauses_deferred,
        derived_same_undecided: stats.derived_same_undecided,
        matrix_closure_added_pairs: stats.matrix_closure_added_pairs,
        wedge_merge_churn_stops: stats.wedge_merge_churn_stops,
        consistency_wedge_stalled: stats.consistency_wedge_stalled,
        consistency_wedge_merge_churn_stops: stats.consistency_wedge_merge_churn_stops,
        stalled_wedge_fallback: stats
            .stalled_wedge_fallback
            .map(owl_dl_reasoner::StalledWedgeFallback::as_str),
        no_verdict_pairs: stats.no_verdict_pairs,
        depth_capped_pairs: stats.depth_capped_pairs,
        unsatisfiable,
        equivalent_groups: groups,
        direct_subsumptions,
        dropped,
        collapsed_operands: stats.collapsed_operands.into(),
    }
}

/// `classify --json` when the global deadline ran out while parsing (#162,
/// `RUSTDL_PARSE_DEADLINE`). Nothing was read, so the answer is empty, which is
/// trivially sound, and every cut flag is set. `consistent: true` here means
/// "not checked", as `consistency_undetermined` says.
#[must_use]
pub(crate) fn parse_timed_out_classify_json() -> ClassifyJson {
    ClassifyJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: false,
        data_case_split_risk: false,
        nonsimple_out_of_profile: 0,
        consistent: true,
        incomplete: true,
        prep_timed_out: true,
        conversion_timed_out: true,
        parse_timed_out: true,
        consistency_undetermined: true,
        relies_on_trusted_consistency: false,
        consistency_wedge_blocks_reverified: 0,
        wedge_block_validation: wedge_block_validation_json(Some(
            &owl_dl_reasoner::ClassificationStats::default(),
        )),
        shared_model: None,
        unread_existentials: None,
        unencoded_chain_block_sats: 0,
        trusted_sat_refutations: 0,
        completeness_guaranteed: false,
        wedge_hierarchy_blind: false,
        recovered_wedge_timeouts: 0,
        string_check_incomplete: 0,
        wedge_abox_blind: false,
        wedge_abox_demoted: 0,
        tbox_individuals_unseeded: false,
        wedge_clauses_refused: 0,
        wedge_clauses_deferred: 0,
        complex_disjoint_unverified: 0,
        consistency_wedge_clauses_refused: 0,
        consistency_wedge_clauses_deferred: 0,
        derived_same_undecided: 0,
        matrix_closure_added_pairs: 0,
        wedge_merge_churn_stops: 0,
        consistency_wedge_stalled: false,
        consistency_wedge_merge_churn_stops: 0,
        stalled_wedge_fallback: None,
        no_verdict_pairs: 0,
        depth_capped_pairs: 0,
        unsatisfiable: Vec::new(),
        equivalent_groups: Vec::new(),
        direct_subsumptions: Vec::new(),
        dropped: BTreeMap::new(),
        collapsed_operands: CollapsedOperandsJson::default(),
    }
}

/// How many saturations of this run `RUSTDL_SAT_INVERSE` left early. What they derived holds,
/// but a subsumption, an unsatisfiable class or an inconsistency that needs an inverse role may
/// be missing, unless another engine found it.
#[derive(Serialize)]
pub(crate) struct InverseCutsJson {
    /// At a bound: its contexts (`RUSTDL_SAT_INVERSE_MAX`), what they store, or the size or
    /// nesting of the classes it compiles. Not part of `incomplete`: a longer run changes
    /// nothing.
    pub(crate) bound: u64,
    /// At a deadline. `classify` also sets `incomplete` if this was the saturation that its
    /// answer rests on.
    pub(crate) deadline: u64,
}

fn inverse_cuts_json() -> Option<InverseCutsJson> {
    owl_dl_reasoner::sat_contexts_used().then(|| {
        let (bound, deadline) = owl_dl_reasoner::saturation_inverse_cuts();
        InverseCutsJson { bound, deadline }
    })
}

/// How many saturations of this run did less with unions than `RUSTDL_SAT_UNION` can. What they
/// derived holds, but what needs a member of a union ruled out may be missing, unless another
/// engine found it.
#[derive(Serialize)]
pub(crate) struct UnionCutsJson {
    /// Stopped at a bound of [`InverseCutsJson::bound`]. The closure has at least what
    /// `RUSTDL_SAT_INVERSE` alone gives. Not part of `incomplete`.
    pub(crate) bound: u64,
    /// Stopped at a deadline, see [`InverseCutsJson::deadline`].
    pub(crate) deadline: u64,
    /// Too many contexts to split unions in those of successors too: it was done for classes
    /// only. Not part of `incomplete`.
    pub(crate) classes_only: u64,
}

fn union_cuts_json() -> Option<UnionCutsJson> {
    owl_dl_reasoner::sat_union_enabled().then(|| {
        let cuts = owl_dl_reasoner::saturation_union_cuts();
        UnionCutsJson {
            bound: cuts.bound,
            deadline: cuts.deadline,
            classes_only: cuts.classes_only,
        }
    })
}

/// How many saturations of this run stopped at a bound while they counted the successors of a
/// class that are provably distinct. What they derived holds, but what needs a `≥n`, or a `≤n`
/// that is broken, may be missing, unless another engine found it. Not part of `incomplete`.
fn count_cuts_json() -> Option<u64> {
    Some(owl_dl_reasoner::saturation_count_cuts()).filter(|&n| n > 0)
}

/// `(incomplete, prep_timed_out, conversion_timed_out)`: something was cut anywhere
/// (a deadline, the node cap, the decision-depth limit, a `NoVerdict` or a tail skip:
/// see `ClassifyJson::incomplete`), a deadline fired during preparation, and one fired
/// during conversion. A cut preparation counts as one timed-out pair and a cut
/// conversion is also a cut preparation, so each flag implies the one before but not
/// the converse.
fn deadline_flags(stats: &owl_dl_reasoner::ClassificationStats) -> (bool, bool, bool) {
    (
        stats.timed_out_pairs > 0 || stats.wedge_refire_cut || stats.saturation_inverse_late,
        stats.prep_timed_out,
        stats.conversion_timed_out,
    )
}

// `fn_params_excessive_bools`, `too_many_arguments`: one parameter per
// `ConsistentJson` schema field.
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
#[must_use]
pub(crate) fn build_consistent_json(
    consistent: bool,
    incomplete: bool,
    relies_on_trusted_consistency: bool,
    wedge_clauses_refused: usize,
    wedge_clauses_deferred: usize,
    complex_disjoint_unverified: usize,
    string_check_incomplete: u64,
    no_verdict: bool,
    dropped: BTreeMap<String, u64>,
    collapsed_operands: CollapsedOperandsJson,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
    nonsimple_out_of_profile: usize,
) -> ConsistentJson {
    ConsistentJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        nonsimple_out_of_profile,
        consistent,
        incomplete,
        relies_on_trusted_consistency,
        consistency_wedge_blocks_reverified: owl_dl_reasoner::consistency_wedge_blocks_reverified(),
        wedge_block_validation: wedge_block_validation_json(None),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        wedge_clauses_refused,
        wedge_clauses_deferred,
        complex_disjoint_unverified,
        string_check_incomplete,
        no_verdict,
        dropped,
        collapsed_operands,
    }
}

/// Builds `verify-el --json`'s output from already-computed, already-SORTED
/// pieces — this function does no sorting of its own; that discipline lives
/// with the caller (`main.rs`), which is where the raw, possibly
/// non-deterministically-ordered `owl_dl_verify::Verdict` is unpacked. Taking
/// plain primitives here (rather than the `Verdict` type itself) keeps this
/// module from needing to know that type's shape or its ordering hazards.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_verify_el_json(
    verdict: &'static str,
    domain_size: usize,
    axioms_checked: usize,
    violations: Vec<VerifyElViolationJson>,
    unresolved: Vec<String>,
    dropped: BTreeMap<String, u64>,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
) -> VerifyElJson {
    VerifyElJson {
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        verdict,
        domain_size,
        axioms_checked,
        violations,
        unresolved,
        dropped,
    }
}

#[must_use]
pub(crate) fn build_realize_json(
    r: &Realization,
    dropped: BTreeMap<String, u64>,
    saturation_only: bool,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
) -> RealizeJson {
    let mut individuals: Vec<IndividualTypesJson> = r
        .individuals()
        .iter()
        .map(|ind| {
            let mut types: Vec<String> = r.entailed_types(ind).to_vec();
            types.sort();
            let mut direct_types: Vec<String> = r.most_specific_types(ind).to_vec();
            direct_types.sort();
            IndividualTypesJson {
                iri: ind.clone(),
                types,
                direct_types,
            }
        })
        .collect();
    individuals.sort_by(|a, b| a.iri.cmp(&b.iri));
    RealizeJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        incomplete: r.incomplete(),
        depth_capped: r.depth_capped(),
        witness_prune_active: r.witness_prune_active(),
        witness_prune_may_drop: r.witness_prune_may_drop(),
        witness_prune_reasons: if r.witness_prune_active() {
            r.witness_prune_reasons().names()
        } else {
            Vec::new()
        },
        direct_types_unverified: r.direct_types_unverified(),
        direct_types_depth_capped: r.direct_types_depth_capped(),
        relies_on_trusted_consistency: r.relies_on_trusted_consistency(),
        consistency_wedge_blocks_reverified: owl_dl_reasoner::consistency_wedge_blocks_reverified(),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        complex_disjoint_unverified: r.complex_disjoint_unverified(),
        string_check_incomplete: r.string_check_incomplete(),
        no_verdict: r.no_verdict(),
        saturation_only,
        individuals,
        dropped,
    }
}

#[derive(Serialize)]
pub(crate) struct PropHierSide {
    pub(crate) equivalent_groups: Vec<Vec<String>>,
    pub(crate) direct_subsumptions: Vec<[String; 2]>,
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[derive(Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct PropHierJson {
    pub(crate) schema_version: u32,
    pub(crate) incomplete: bool,
    pub(crate) object_properties: PropHierSide,
    pub(crate) data_properties: PropHierSide,
    /// #732: the KB's consistency stayed undetermined: the bounded decision run after
    /// the cheap query guard (`RUSTDL_PROPERTY_CONSISTENCY_MS`, old name
    /// `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`, default 2000)
    /// gave up, so this hierarchy may be that of an inconsistent KB, where every
    /// property pair is entailed. Separate from `incomplete`; not a give-up of the
    /// hierarchy itself. A KB found inconsistent is an error instead. Added without a
    /// `schema_version` bump.
    pub(crate) consistency_undetermined: bool,
    /// #732: the KB was taken as consistent on the consistency wedge's model alone,
    /// which is not proven complete, as `consistent --json` reports it. If that model
    /// is wrong the KB is inconsistent and every property pair is entailed. Added
    /// without a `schema_version` bump.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #712 (#732): main-tableau `Sat`s of this run that rested on a pair block in a
    /// context with role chains the #671 encoding did not cover, as `consistent --json`
    /// reports it. Nonzero means the consistency decision may rest on an unproven model
    /// (then `relies_on_trusted_consistency` is set). Added without a `schema_version` bump.
    pub(crate) unencoded_chain_block_sats: u64,
    /// #722 stage 3b: distinct check-time string-language products the
    /// `RUSTDL_STRING_CHECK_WORK` budget cut in the consistency decision, each a clash
    /// that may be missing (never a false one), so the KB may be inconsistent. Separate
    /// from `incomplete`. Added without a `schema_version` bump.
    pub(crate) string_check_incomplete: u64,
    /// #389/#390: constructs present that this STRUCTURAL surface ignores and that
    /// can entail a relation it would report (see
    /// `owl_dl_reasoner::property_structural_gaps`). Empty means none of the known
    /// routes occurs, not that the answer is complete. Separate from `incomplete`,
    /// which means only that a deadline cut a probe.
    pub(crate) structural_gaps: Vec<String>,
    /// #579: the axioms conversion dropped, by kind (an unresolved `Import`, a
    /// rule, `HasKey`, …), as in `classify --json`. Non-empty means the answer was
    /// computed without them.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

fn side(c: &PropertyClassification) -> PropHierSide {
    let mut ds: Vec<[String; 2]> = c
        .direct_subsumptions()
        .iter()
        .map(|(a, b)| [a.clone(), b.clone()])
        .collect();
    ds.sort();
    let mut eg: Vec<Vec<String>> = c.equivalent_groups().to_vec();
    eg.sort();
    PropHierSide {
        equivalent_groups: eg,
        direct_subsumptions: ds,
    }
}

#[must_use]
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub(crate) fn build_prophier_json(
    obj: &PropertyClassification,
    data: &PropertyClassification,
    structural_gaps: Vec<String>,
    dropped: BTreeMap<String, u64>,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
    consistency_undetermined: bool,
    relies_on_trusted_consistency: bool,
) -> PropHierJson {
    PropHierJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        consistency_undetermined,
        relies_on_trusted_consistency,
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        string_check_incomplete: obj.string_check_incomplete(),
        incomplete: false,
        object_properties: side(obj),
        data_properties: side(data),
        structural_gaps,
        dropped,
    }
}

#[must_use]
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub(crate) fn build_disjoint_json(
    classes: &Disjointness,
    obj: Vec<(String, String)>,
    data: Vec<(String, String)>,
    consistency_undetermined: bool,
    relies_on_trusted_consistency: bool,
    string_check_incomplete: u64,
    structural_gaps: Vec<String>,
    dropped: BTreeMap<String, u64>,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
) -> DisjointJson {
    let to_arr = |v: Vec<(String, String)>| {
        let mut a: Vec<[String; 2]> = v.into_iter().map(|(x, y)| [x, y]).collect();
        a.sort();
        a
    };
    let mut dc: Vec<[String; 2]> = classes
        .pairs()
        .iter()
        .map(|(x, y)| [x.clone(), y.clone()])
        .collect();
    dc.sort();
    DisjointJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        incomplete: classes.incomplete(),
        disjoint_classes: dc,
        disjoint_object_properties: to_arr(obj),
        disjoint_data_properties: to_arr(data),
        no_verdict: classes.no_verdict(),
        consistency_undetermined,
        relies_on_trusted_consistency,
        string_check_incomplete,
        structural_gaps,
        dropped,
    }
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct IndividualsJson {
    pub(crate) schema_version: u32,
    pub(crate) incomplete: bool,
    /// #369: the KB's consistency stayed undetermined (the consistency wedge stalled or
    /// was cut), so this may be the answer of an inconsistent KB, where every pair is the
    /// same and different. Checked for an empty answer too. Separate from `incomplete`;
    /// not a give-up. A KB found inconsistent is an error instead.
    pub(crate) consistency_undetermined: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: a stall of the #369 consistency check's own probe sets
    /// this field with `consistency_undetermined` instead (the answer itself was decided).
    pub(crate) no_verdict: bool,
    pub(crate) same_groups: Vec<Vec<String>>,
    pub(crate) different_pairs: Vec<[String; 2]>,
    /// #579: the axioms conversion dropped, by kind (an unresolved `Import`, a
    /// rule, `HasKey`, …), as in `classify --json`. Non-empty means the answer was
    /// computed without them.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

#[must_use]
pub(crate) fn build_individuals_json(
    same: &SameIndividuals,
    different: &DifferentIndividuals,
    dropped: BTreeMap<String, u64>,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
) -> IndividualsJson {
    let mut same_groups: Vec<Vec<String>> = same
        .groups()
        .iter()
        .map(|g| {
            let mut g = g.clone();
            g.sort();
            g
        })
        .collect();
    same_groups.sort();

    let mut different_pairs: Vec<[String; 2]> = different
        .pairs()
        .iter()
        .map(|(a, b)| {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            [lo.clone(), hi.clone()]
        })
        .collect();
    different_pairs.sort();

    IndividualsJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        incomplete: same.incomplete() || different.incomplete(),
        consistency_undetermined: same.consistency_undetermined()
            || different.consistency_undetermined(),
        no_verdict: same.no_verdict() || different.no_verdict(),
        same_groups,
        different_pairs,
        dropped,
    }
}

// `struct_excessive_bools`: each bool is a field of the published JSON schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct PropertyValuesJson {
    pub(crate) schema_version: u32,
    pub(crate) incomplete: bool,
    pub(crate) object_property_values: Vec<[String; 3]>,
    pub(crate) data_property_values: Vec<[String; 5]>,
    /// #369: a non-empty answer whose KB consistency stayed undetermined (the
    /// consistency wedge stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS`),
    /// so it may be the vacuous answer of an inconsistent KB. Separate from
    /// `incomplete`; not a give-up. A KB found inconsistent is an error instead.
    pub(crate) consistency_undetermined: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    pub(crate) no_verdict: bool,
    /// #389/#390: constructs present that the data half of this surface ignores
    /// and that can entail a relation it would report (see
    /// `owl_dl_reasoner::property_structural_gaps`), `data-dropped-axioms` among
    /// them (#579). Empty means none of the known routes occurs, not that the answer
    /// is complete. The object half reports instead through `incomplete`, which for
    /// it also means an axiom outside its edge-complete whitelist, a dropped axiom
    /// (#579), or a bounded extension probe, not only a deadline cut.
    pub(crate) structural_gaps: Vec<String>,
    /// #579: the axioms conversion dropped, by kind (an unresolved `Import`, a
    /// rule, `HasKey`, …), as in `classify --json`. Non-empty means the answer was
    /// computed without them.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

#[must_use]
pub(crate) fn build_property_values_json(
    obj: &ObjectPropertyValues,
    data: &DataPropertyValues,
    structural_gaps: Vec<String>,
    dropped: BTreeMap<String, u64>,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
) -> PropertyValuesJson {
    let mut object_property_values: Vec<[String; 3]> = obj
        .triples()
        .iter()
        .map(|(s, p, o)| [s.clone(), p.clone(), o.clone()])
        .collect();
    object_property_values.sort();

    // 5 elements: the language tag is part of the literal's identity (issue
    // #72). Empty string for every non-`rdf:langString` value.
    let mut data_property_values: Vec<[String; 5]> = data
        .quints()
        .iter()
        .map(|(s, p, lex, dt, lang)| [s.clone(), p.clone(), lex.clone(), dt.clone(), lang.clone()])
        .collect();
    data_property_values.sort();

    PropertyValuesJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        incomplete: obj.incomplete() || data.incomplete(),
        object_property_values,
        consistency_undetermined: obj.consistency_undetermined() || data.consistency_undetermined(),
        no_verdict: obj.no_verdict(),
        data_property_values,
        structural_gaps,
        dropped,
    }
}

// `struct_excessive_bools`: as for `ClassifyJson`, the bools are the wire format.
#[derive(Serialize)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct JustifyJson {
    pub(crate) schema_version: u32,
    pub(crate) status: String, // "entailed" | "not-entailed" | "unknown"
    /// A probe gave up (#396): the top-level one (`status: "unknown"`), or one
    /// inside the search (the justifications still entail, but may be non-minimal
    /// or, under `--all`, incomplete). Give-up meaning, as in the other query JSONs.
    pub(crate) incomplete: bool,
    /// #574: a check gave up (`incomplete`) and at least one instance check hit the
    /// tableau's decision-depth limit (`JustifyOutcome::depth_capped`), where a larger
    /// `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not help and the deadline-free
    /// probe (`=0`) may. Implies `incomplete`, but not that the depth cut caused the
    /// give-up. Only instance checks set it; another check's depth limit is `no_verdict`.
    pub(crate) depth_capped: bool,
    /// #917: a data property query stayed open because its values may need reasoning by
    /// cases (`JustifyOutcome::data_values_undecided`); a larger budget does not help.
    /// #918: or a check whether some of the axioms are consistent did, within
    /// `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS`. Implies `incomplete`. Added without a
    /// `schema_version` bump.
    pub(crate) data_values_undecided: bool,
    pub(crate) enumeration_complete: bool,
    pub(crate) minimal: bool, // all justifications minimal_guaranteed
    pub(crate) laconic: bool,
    /// #429: an oracle call answered "not entailed" on a consistency-wedge `Sat`
    /// alone (the name `prove --json` and `consistent --json` use). With
    /// `status: "not-entailed"` that verdict rests on it; with `"entailed"` only
    /// minimality can. Not a give-up. See `JustifyOutcome::relies_on_trusted_consistency`.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    pub(crate) no_verdict: bool,
    pub(crate) justifications: Vec<JustificationJson>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// #619: axioms conversion could not represent and dropped (kind → count), as on the
    /// other surfaces. The search ran over the weaker ontology: a justification that
    /// needs a dropped axiom is missing and `"not-entailed"` may be wrong, so with a drop
    /// `enumeration_complete` is `false`. `minimal` is unaffected (a dropped axiom is in no
    /// justification found). Empty when nothing was dropped. Added without a
    /// `schema_version` bump.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

#[derive(Serialize)]
pub(crate) struct JustificationJson {
    pub(crate) ofn: String, // self-contained OFN ontology document
}

/// Render a set of axioms as a self-contained OFN ontology document: a fresh
/// `SetOntology` holding exactly those axioms (no more, no fewer —
/// anti-fabrication), written with the SOURCE ontology's `PrefixMapping` so
/// prefixes round-trip on reparse. Shared by `justify --json`'s
/// per-justification rendering and `prove --json`'s per-node/fallback
/// rendering. RDF can hold a `DisjointUnion(C D)` with the one member `D`. OFN cannot, and
/// the writer leaves it out, so it is written as what it says: `EquivalentClasses(C D)`.
fn axioms_to_ofn_doc(axioms: &[Component<RcStr>], pm: &PrefixMapping) -> String {
    let mut so: SetOntology<RcStr> = SetOntology::new();
    for ax in axioms {
        so.insert(match ax {
            Component::DisjointUnion(du) if du.1.len() == 1 => {
                Component::EquivalentClasses(EquivalentClasses(vec![
                    ClassExpression::Class(du.0.clone()),
                    du.1[0].clone(),
                ]))
            }
            _ => ax.clone(),
        });
    }
    let cmo: RcComponentMappedOntology = so.into();
    let mut buf: Vec<u8> = Vec::new();
    write_ofn(&mut buf, &cmo, Some(pm)).expect(
        "writing a justification's axioms (no OntologyID, single ontology) to an in-memory \
         buffer cannot fail",
    );
    String::from_utf8(buf).expect("horned-owl's OFN writer emits valid UTF-8")
}

/// Build the `justify --json` payload. `enumeration_complete` reflects
/// whether the outcome's justifications are the FULL set of minimal
/// justifications (always `true` for the default single-justification query;
/// for `--all`, `false` when the `--max` cap was hit or a probe gave up — see
/// the call site).
#[must_use]
#[allow(clippy::fn_params_excessive_bools)]
pub(crate) fn build_justify_json(
    outcome: &JustifyOutcome<RcStr>,
    pm: &PrefixMapping,
    laconic: bool,
    enumeration_complete: bool,
    universal_role_ordinary: bool,
    data_case_split_risk: bool,
    mut dropped: BTreeMap<String, u64>,
) -> JustifyJson {
    for (kind, count) in &outcome.probe_dropped {
        // Not the sum: `probe_dropped` has what is dropped from the input too.
        let n = dropped.entry(kind.clone()).or_default();
        *n = (*n).max(*count);
    }
    let justs = &outcome.justifications;
    let minimal = justs.iter().all(|j| j.minimal_guaranteed);
    let justifications = justs
        .iter()
        .map(|j| JustificationJson {
            ofn: axioms_to_ofn_doc(&j.axioms, pm),
        })
        .collect();
    JustifyJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary,
        data_case_split_risk,
        status: match outcome.status {
            Verdict::Entailed => "entailed",
            Verdict::NotEntailed => "not-entailed",
            Verdict::Unknown => "unknown",
        }
        .to_owned(),
        incomplete: outcome.incomplete,
        depth_capped: outcome.depth_capped,
        data_values_undecided: outcome.data_values_undecided,
        enumeration_complete,
        minimal,
        laconic,
        relies_on_trusted_consistency: outcome.relies_on_trusted_consistency,
        no_verdict: outcome.no_verdict,
        justifications,
        dropped,
    }
}

// ---------------------------------------------------------------------------
// `prove --json`
// ---------------------------------------------------------------------------

// Each bool is its own field of the `prove --json` contract (docs/json-schema.md),
// read by external consumers; folding them into an enum would change the schema.
#[allow(clippy::struct_excessive_bools)]
#[derive(Serialize)]
pub(crate) struct ProveJson {
    pub(crate) schema_version: u32,
    /// `true` iff the entailment holds. `false` is also the sound direction of a
    /// give-up: check `status` / `incomplete` (#402).
    pub(crate) entailed: bool,
    /// `"entailed" | "not-entailed" | "unknown"` (#402; justify's vocabulary).
    /// `"unknown"` (exit 3): the reasoner check gave up before deciding.
    pub(crate) status: String,
    /// A reasoner check gave up (#402): the top level (`status: "unknown"`), or
    /// the justification fallback (its justification may not be minimal, or
    /// none was found). Give-up meaning, as in the other query JSONs.
    pub(crate) incomplete: bool,
    /// #401: `status: "not-entailed"` was answered without the `ABox`, relying
    /// on a consistency verdict that rests on a trusted wedge `Sat` (not a
    /// main-tableau model). Not a give-up; separate from `incomplete`. Always
    /// `false` for the other statuses.
    pub(crate) relies_on_trusted_consistency: bool,
    /// #428: the ontology was found inconsistent, so the entailment holds
    /// vacuously and `justification_fallback` is the inconsistency core (#456),
    /// as `rustdl justify <file> inconsistent` searches for. `false` does not prove
    /// consistency.
    pub(crate) kb_inconsistent: bool,
    /// #462/#475: a probe ended in `NoVerdict` as an internal limit, likely a reasoner
    /// bug (#449): a probe with NO deadline, or one whose deterministic saturation
    /// stalled, budgeted or not. The command also prints a "likely a reasoner bug" note
    /// on stderr and exits 3. It does NOT mean "any `NoVerdict`": on a budgeted probe that
    /// did not stall, a `NoVerdict` is the routine decision-depth cut (#288) and sets
    /// only `incomplete`. A SEPARATE field from `incomplete` (#395), which is set too for
    /// a probe of the answer. #493: where the command runs the #369 lazy consistency
    /// check after a positive answer, a stall of that check's own probe sets this field
    /// with `consistency_undetermined` instead (the answer itself was decided); the
    /// light route's opt-in tail is not covered.
    pub(crate) no_verdict: bool,
    pub(crate) has_proof: bool,
    /// `true` when every proof step cites the axiom its rule applies (or needs none) and
    /// every premise has a sub-proof; `false` when some step cannot be completed from
    /// the cited axioms; `null` when there is no proof.
    pub(crate) proof_complete: Option<bool>,
    /// #594: `true` when some proof step uses an axiom that is not a source axiom
    /// (`builtin_axioms` or `derived_axioms`), so a consumer that shows only source
    /// axioms (the Protégé plugin) cannot show that step; `null` when there is no proof.
    pub(crate) proof_uses_non_source_axioms: Option<bool>,
    pub(crate) proof: Option<ProofNodeJson>,
    /// OFN ontology document. Present when `has_proof` is `false` and `entailed` is
    /// `true`; #594: with `prove --source-fallback`, also alongside a step proof that
    /// uses a non-source axiom, as a source-only justification of the same entailment
    /// that a consumer can show instead.
    pub(crate) justification_fallback: Option<String>,
    /// Present iff `justification_fallback` is: `true` when that justification is
    /// guaranteed minimal. An EMPTY fallback with `justification_minimal: true`
    /// is a tautology (#427: `C ⊑ owl:Thing`, `owl:Nothing ⊑ C`), which holds
    /// with no axioms at all, unlike an empty fallback with `incomplete: true`,
    /// where the search gave up (#402).
    pub(crate) justification_minimal: Option<bool>,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a property
    /// above it, or `owl:topDataProperty` outside the super-property position) where its
    /// semantics could change this answer. rustdl treats it as an ordinary property:
    /// positive answers are sound, but a negative answer or a missing entailment may be
    /// wrong. Not a give-up; the command also prints a stderr note. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`.
    pub(crate) universal_role_ordinary: bool,
    /// #589: some data range may need reasoning by cases that rustdl does not do (a
    /// range that is not a single value meets another of the same value space without
    /// a seeded `⊑` into it, on a property group where a split can matter: #589 D), so a
    /// missing entailment or a negative answer may be wrong even where the fragment is
    /// certified. Voids `completeness_guaranteed` where the
    /// surface has one. See `owl_dl_core::convert::data_case_split_risk`.
    pub(crate) data_case_split_risk: bool,
    /// #619: axioms conversion could not represent and dropped (kind → count), as on the
    /// other surfaces. A proof that needs a dropped axiom is missing and
    /// `"not-entailed"` may be wrong. Empty when nothing was dropped. Added without a
    /// `schema_version` bump.
    pub(crate) dropped: BTreeMap<String, u64>,
    /// #674: main-tableau models this run rested on a pair block in a context whose role
    /// chains the #671 encoding did not cover (#712): `entailed: false` may then be a miss.
    /// The process-global count, as in `sat-expr --json`; the stderr note says the same.
    pub(crate) unencoded_chain_block_sats: u64,
    /// Absent where `RUSTDL_SAT_INVERSE` is off (unless `RUSTDL_SAT_UNION=1`): how often the
    /// reasoning with inverse roles stopped before its end.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_inverse_cuts: Option<InverseCutsJson>,
    /// `RUSTDL_SAT_UNION=1` only, absent without it: how often it did less than it can.
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_union_cuts: Option<UnionCutsJson>,
    /// Absent unless it is above zero: see [`count_cuts_json`].
    /// Added without a `schema_version` bump.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saturation_count_cuts: Option<u64>,
}

#[derive(Serialize)]
pub(crate) struct ProofNodeJson {
    /// OFN ontology document containing the single derived axiom this node
    /// proves.
    pub(crate) conclusion: String,
    /// `ElRule` name (its `Display` impl — matches the text renderer).
    pub(crate) rule: String,
    /// Source axioms used at this step, each its own OFN ontology document. #586: each is
    /// a component of the source ontology as written (not conversion's normalised form),
    /// so a consumer can look it up literally.
    pub(crate) axioms: Vec<String>,
    /// #539: axioms used at this step that conversion added from the OWL semantics
    /// (e.g. `∃owl:bottomObjectProperty.⊤ ⊑ ⊥`), not taken from the source; each its
    /// own OFN ontology document. Kept apart from `axioms` so a consumer never reads
    /// them as the user's. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) builtin_axioms: Vec<String>,
    /// #586: axioms used at this step that a later conversion pass built (from one or
    /// several source axioms), so no source axiom is their written form;
    /// each rendered from rustdl's internal form, its own OFN ontology document. Never
    /// listed in `axioms`. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) derived_axioms: Vec<String>,
    /// The rule applies an axiom but none was recorded for this step.
    pub(crate) axiom_missing: bool,
    pub(crate) premises: Vec<ProofNodeJson>,
    /// Premises this step used that have no recorded derivation, each a one-axiom OFN
    /// document like `conclusion`.
    pub(crate) unproved_premises: Vec<String>,
}

/// Resolve a class id to a horned-owl `ClassExpression`: a named class if
/// `id` is within the source vocabulary, else its `SyntheticDef` expansion
/// (mirrors `owl_dl_saturation::proof::render_class_expanded`/
/// `render_synthetic_def`, but building real model objects instead of a
/// display string, so the result can be written as OFN).
///
/// # Errors
/// Returns an error if `id` is neither a named-vocabulary class nor has a
/// `SyntheticDef` record. This should never happen for a proof the saturator
/// itself produced (every synthetic `ClassId` it can mention is registered in
/// `synthetic_defs` at construction time), but if a future saturator change
/// ever broke that invariant, silently fabricating an opaque
/// `urn:rustdl-synthetic:<idx>` class into user-facing proof JSON would be
/// far worse than failing loudly — so this fails instead of fabricating.
fn class_id_to_class_expression(
    id: ClassId,
    vocab: &Vocabulary,
    defs: &HashMap<ClassId, SyntheticDef>,
    build: &Build<RcStr>,
) -> Result<ClassExpression<RcStr>> {
    owl_dl_core::nesting::deep(|| {
        let idx = id.index() as usize;
        if idx < vocab.num_classes() {
            // #722 PR2a: a string-language key shows its restriction, not its spec.
            let iri = owl_dl_core::display_class_iri(vocab.class_iri(id));
            return Ok(ClassExpression::Class(build.class(iri.as_ref())));
        }
        if let Some(def) = defs.get(&id) {
            return synthetic_def_to_class_expression(def, vocab, defs, build);
        }
        bail!(
            "internal error rendering proof JSON: class id {idx} has no vocabulary entry and no \
         synthetic_defs record (proof-rendering invariant violated — every synthetic ClassId a \
         saturator proof can mention should be registered in synthetic_defs at construction \
         time; refusing to fabricate an opaque class into the proof output)"
        );
    })
}

fn synthetic_def_to_class_expression(
    def: &SyntheticDef,
    vocab: &Vocabulary,
    defs: &HashMap<ClassId, SyntheticDef>,
    build: &Build<RcStr>,
) -> Result<ClassExpression<RcStr>> {
    owl_dl_core::nesting::deep(|| {
        Ok(match def {
            SyntheticDef::TseitinConj(bodies) => {
                let mut parts: Vec<ClassExpression<RcStr>> = bodies
                    .iter()
                    .map(|&b| class_id_to_class_expression(b, vocab, defs, build))
                    .collect::<Result<Vec<_>>>()?;
                if parts.len() == 1 {
                    parts.remove(0)
                } else {
                    ClassExpression::ObjectIntersectionOf(parts)
                }
            }
            SyntheticDef::ExistMarkerOneWay { role, body }
            | SyntheticDef::ExistMarkerEquiv { role, body } => {
                ClassExpression::ObjectSomeValuesFrom {
                    ope: role_id_to_ope(*role, vocab, build),
                    bce: Box::new(class_id_to_class_expression(*body, vocab, defs, build)?),
                }
            }
            SyntheticDef::NominalKey(ind) => ClassExpression::ObjectOneOf(vec![Individual::Named(
                individual_id_to_named(*ind, vocab, build),
            )]),
            SyntheticDef::MaxKey { n, role } => ClassExpression::ObjectMaxCardinality {
                n: *n,
                ope: role_id_to_ope(*role, vocab, build),
                bce: Box::new(ClassExpression::ObjectIntersectionOf(vec![])), // unqualified: ⊤
            },
            SyntheticDef::MinKey { n, role, body } => ClassExpression::ObjectMinCardinality {
                n: *n,
                ope: role_id_to_ope(*role, vocab, build),
                bce: Box::new(class_id_to_class_expression(*body, vocab, defs, build)?),
            },
            SyntheticDef::ForallKey { role, members } => {
                let mems: Vec<Individual<RcStr>> = members
                    .iter()
                    .map(|&ind| Individual::Named(individual_id_to_named(ind, vocab, build)))
                    .collect();
                ClassExpression::ObjectAllValuesFrom {
                    ope: role_id_to_ope(*role, vocab, build),
                    bce: Box::new(ClassExpression::ObjectOneOf(mems)),
                }
            }
            SyntheticDef::ForallAtomicKey { role, filler } => {
                ClassExpression::ObjectAllValuesFrom {
                    ope: role_id_to_ope(*role, vocab, build),
                    bce: Box::new(class_id_to_class_expression(*filler, vocab, defs, build)?),
                }
            }
            // #435: the ⊤-witness is the set of `R`-successors, `∃R⁻.⊤`.
            SyntheticDef::TopWitness { role } => ClassExpression::ObjectSomeValuesFrom {
                ope: horned_owl::model::ObjectPropertyExpression::InverseObjectProperty(
                    build.object_property(vocab.role_iri(*role)),
                ),
                bce: Box::new(ClassExpression::Class(
                    build.class(owl_dl_core::OWL_THING_IRI),
                )),
            },
            // #436: the trigger-position ⊤-marker `∃R.⊤`.
            SyntheticDef::TopMarker { role } => ClassExpression::ObjectSomeValuesFrom {
                ope: role_id_to_ope(*role, vocab, build),
                bce: Box::new(ClassExpression::Class(
                    build.class(owl_dl_core::OWL_THING_IRI),
                )),
            },
            // #444/#445: the shared ⊤ key `K⊤` is the whole domain.
            SyntheticDef::TopKey => ClassExpression::Class(build.class(owl_dl_core::OWL_THING_IRI)),
            // Not reached in practice: `DKey` classes are interned as real named
            // vocabulary entries at conversion time (`owl_dl_core::convert`'s
            // `urn:rustdl-dkey:` classes), so they resolve via the `vocab` branch
            // above, never via `synthetic_defs`. Kept for match exhaustiveness.
            // Unlike the fallback in `class_id_to_class_expression`, this arm
            // renders GENUINE content if it ever fires: `urn:rustdl-dkey:<suffix>`
            // is the exact IRI convention `owl_dl_core::convert`'s real DKey
            // vocabulary entries use (Phase D6), not a fabricated marker — so it
            // is deliberately left as-is rather than hardened into an error.
            SyntheticDef::DKey(iri_suffix) => ClassExpression::Class(
                build.class(
                    owl_dl_core::display_class_iri(&format!("urn:rustdl-dkey:{iri_suffix}"))
                        .into_owned(),
                ),
            ),
        })
    })
}

fn role_id_to_ope(
    role: RoleId,
    vocab: &Vocabulary,
    build: &Build<RcStr>,
) -> horned_owl::model::ObjectPropertyExpression<RcStr> {
    horned_owl::model::ObjectPropertyExpression::ObjectProperty(
        build.object_property(vocab.role_iri(role)),
    )
}

fn individual_id_to_named(
    id: IndividualId,
    vocab: &Vocabulary,
    build: &Build<RcStr>,
) -> NamedIndividual<RcStr> {
    build.named_individual(vocab.individual_iri(id))
}

/// Render a `DerivedFact` (a saturator proof-node conclusion) as the
/// horned-owl axiom it faithfully represents — always a `SubClassOf`
/// (`Exist` is `SubClassOf(sub, ObjectSomeValuesFrom(role, target))`,
/// `Unsat` is `SubClassOf(class, owl:Nothing)`).
fn derived_fact_to_component(
    fact: &owl_dl_reasoner::DerivedFact,
    vocab: &Vocabulary,
    defs: &HashMap<ClassId, SyntheticDef>,
    build: &Build<RcStr>,
) -> Result<Component<RcStr>> {
    Ok(match fact {
        owl_dl_reasoner::DerivedFact::Sub(s, p) => Component::SubClassOf(SubClassOf {
            sub: class_id_to_class_expression(*s, vocab, defs, build)?,
            sup: class_id_to_class_expression(*p, vocab, defs, build)?,
        }),
        owl_dl_reasoner::DerivedFact::Exist(s, r, t) => Component::SubClassOf(SubClassOf {
            sub: class_id_to_class_expression(*s, vocab, defs, build)?,
            sup: ClassExpression::ObjectSomeValuesFrom {
                ope: role_id_to_ope(*r, vocab, build),
                bce: Box::new(class_id_to_class_expression(*t, vocab, defs, build)?),
            },
        }),
        owl_dl_reasoner::DerivedFact::Unsat(c) => Component::SubClassOf(SubClassOf {
            sub: class_id_to_class_expression(*c, vocab, defs, build)?,
            sup: ClassExpression::Class(build.class(OWL_NOTHING)),
        }),
    })
}

/// #586: where a proof's cited IR axioms came from in the source: see
/// [`owl_dl_core::provenance`].
/// #603: the data replay's memo, `(A, D)` → its premises (or `None`).
type DataMemo<'a> = HashMap<(ClassId, ClassId), Option<Vec<&'a Component<RcStr>>>>;

pub(crate) struct Citations<'a> {
    literal:
        HashMap<owl_dl_core::ontology::Axiom, &'a horned_owl::model::AnnotatedComponent<RcStr>>,
    /// #603: the told-definition match index, built on first use (only a proof citing a
    /// non-literal atomic `SubClassOf` needs it).
    matches: std::cell::OnceCell<owl_dl_core::told_definition_match::MatchIndex>,
    /// #603: resolved axiom index → its source components (successes only).
    resolved: std::cell::RefCell<HashMap<usize, Vec<&'a Component<RcStr>>>>,
    /// #603: axioms being resolved, so a derived edge never explains itself.
    in_progress: std::cell::RefCell<std::collections::HashSet<usize>>,
    /// #603: the ontology the index and the memo are keyed to (axiom indices); every
    /// call must pass that same `InternalOntology`.
    internal_id: usize,
    /// #603: the source, for the data-axiom replay (`data_axioms` derives from source
    /// components, not from the internal axioms).
    src: &'a SetOntology<RcStr>,
    /// #603: the data-axiom replay, built on first use (one scan of the source).
    data_replay: std::cell::OnceCell<owl_dl_core::data_axioms::DomainReplay<'a, RcStr>>,
    /// #603: the data replay's answer per `(A, D)`, failures included: it is a pure
    /// function of the pair, so a `DKey` edge cited many times is looked up once.
    data_memo: std::cell::RefCell<DataMemo<'a>>,
    /// #645: the stored forms of the axioms the data-capacity fold rewrote, built on first
    /// use (only a proof citing a non-literal axiom needs it).
    capacity_folds: std::cell::OnceCell<HashMap<owl_dl_core::ontology::Axiom, usize>>,
}

impl<'a> Citations<'a> {
    pub(crate) fn new(src: &'a SetOntology<RcStr>, internal: &InternalOntology) -> Self {
        Self {
            literal: owl_dl_core::provenance::literal_sources(src, internal),
            matches: std::cell::OnceCell::new(),
            resolved: std::cell::RefCell::new(HashMap::new()),
            in_progress: std::cell::RefCell::new(std::collections::HashSet::new()),
            internal_id: std::ptr::from_ref(internal) as usize,
            src,
            data_replay: std::cell::OnceCell::new(),
            data_memo: std::cell::RefCell::new(HashMap::new()),
            capacity_folds: std::cell::OnceCell::new(),
        }
    }

    /// The source component `ax` is the stored form of, if one is: directly, or, for a
    /// piece of a decomposed chain, through the chain it came from.
    fn literal_of(
        &self,
        ax: &owl_dl_core::ontology::Axiom,
        internal: &InternalOntology,
    ) -> Option<&'a Component<RcStr>> {
        self.literal
            .get(ax)
            .or_else(|| {
                let chain = owl_dl_core::provenance::decomposed_chain_origin(internal, ax)?;
                self.literal.get(&chain)
            })
            .map(|ac| &ac.component)
    }

    /// The source components to cite for `internal.axioms[idx]`: its own source
    /// component, or (#603) for an atomic `A ⊑ D` the told-definition match emitted,
    /// the source components of its premises. `None`: no source form (it is listed as
    /// derived). All or nothing: a premise without a source form fails the whole set,
    /// so what is cited always entails the axiom.
    fn sources_of(
        &self,
        idx: usize,
        internal: &InternalOntology,
    ) -> Option<Vec<&'a Component<RcStr>>> {
        let ax = internal.axioms.get(idx)?;
        if let Some(c) = self.literal_of(ax, internal) {
            return Some(vec![c]);
        }
        if let Some(v) = self.capacity_fold_sources(ax, internal) {
            return Some(v);
        }
        // Only the told-definition replay below is keyed to one ontology.
        debug_assert_eq!(
            std::ptr::from_ref(internal) as usize,
            self.internal_id,
            "Citations used with another InternalOntology than it was built for"
        );
        if let Some(v) = self.resolved.borrow().get(&idx) {
            return Some(v.clone());
        }
        let owl_dl_core::ontology::Axiom::SubClassOf { sub, sup } = ax else {
            return None;
        };
        let pool = &internal.concepts;
        let (owl_dl_core::ir::ConceptExpr::Atomic(a), owl_dl_core::ir::ConceptExpr::Atomic(d)) =
            (pool.get(*sub), pool.get(*sup))
        else {
            return None;
        };
        if !self.in_progress.borrow_mut().insert(idx) {
            return None;
        }
        let ix = self
            .matches
            .get_or_init(|| owl_dl_core::told_definition_match::MatchIndex::build(internal));
        let is_literal = |i: usize| self.literal_of(&internal.axioms[i], internal).is_some();
        // Literal premises first (a first-round edge needs nothing else); then other
        // derived edges, never one being resolved (it would explain itself).
        let premises = ix.premises(internal, *a, *d, &is_literal).or_else(|| {
            let progress = self.in_progress.borrow().clone();
            ix.premises(internal, *a, *d, &|i| {
                i != idx && (is_literal(i) || !progress.contains(&i))
            })
        });
        let out = premises
            .and_then(|ps| {
                let mut out: Vec<&'a Component<RcStr>> = Vec::new();
                for p in ps {
                    for c in self.sources_of(p, internal)? {
                        if !out.contains(&c) {
                            out.push(c);
                        }
                    }
                }
                Some(out)
            })
            .or_else(|| self.data_premises(*a, *d, internal));
        self.in_progress.borrow_mut().remove(&idx);
        if let Some(v) = &out {
            self.resolved.borrow_mut().insert(idx, v.clone());
        }
        out
    }

    /// #645: for a stored form of an axiom the data-capacity fold rewrote, the original
    /// axiom's source component and its premises' (the range and the property inclusions
    /// it relied on). All or nothing, like every citation here.
    fn capacity_fold_sources(
        &self,
        ax: &owl_dl_core::ontology::Axiom,
        internal: &InternalOntology,
    ) -> Option<Vec<&'a Component<RcStr>>> {
        if internal.capacity_folds.is_empty() {
            return None;
        }
        let forms = self
            .capacity_folds
            .get_or_init(|| owl_dl_core::provenance::capacity_fold_forms(internal));
        let fold = internal.capacity_folds.get(*forms.get(ax)?)?;
        let mut out: Vec<&'a Component<RcStr>> = Vec::new();
        for a in std::iter::once(&fold.original).chain(&fold.premises) {
            let c = self.literal_of(a, internal)?;
            if !out.contains(&c) {
                out.push(c);
            }
        }
        Some(out)
    }

    /// #603: `data_axioms`' domain inference (Pattern 3 / 4), replayed on the source:
    /// literal components only, so nothing to resolve further. Memoised per pair.
    fn data_premises(
        &self,
        a: ClassId,
        d: ClassId,
        internal: &InternalOntology,
    ) -> Option<Vec<&'a Component<RcStr>>> {
        let vocab = &internal.vocabulary;
        // A synthetic class (outside the vocabulary) has no source IRI to match.
        if a.index() as usize >= vocab.num_classes() || d.index() as usize >= vocab.num_classes() {
            return None;
        }
        if let Some(hit) = self.data_memo.borrow().get(&(a, d)) {
            return hit.clone();
        }
        let replay = self
            .data_replay
            .get_or_init(|| owl_dl_core::data_axioms::DomainReplay::build(self.src));
        let out = replay
            .premises(vocab.class_iri(a), vocab.class_iri(d))
            .map(|cs| cs.into_iter().map(|ac| &ac.component).collect::<Vec<_>>());
        self.data_memo.borrow_mut().insert((a, d), out.clone());
        out
    }
}

/// Recursively build a `ProofNodeJson` from a `ProofNode`: the conclusion
/// and each cited source axiom are each rendered as their own self-contained
/// OFN ontology document.
fn build_proof_node_json(
    node: &owl_dl_reasoner::ProofNode,
    internal: &InternalOntology,
    cites: &Citations<'_>,
    defs: &HashMap<ClassId, SyntheticDef>,
    pm: &PrefixMapping,
    build: &Build<RcStr>,
) -> Result<ProofNodeJson> {
    let vocab = &internal.vocabulary;
    let conclusion_component = derived_fact_to_component(&node.conclusion, vocab, defs, build)?;
    let conclusion = axioms_to_ofn_doc(std::slice::from_ref(&conclusion_component), pm);

    // `node.axiom_refs` index into `internal.axioms` (the same
    // `InternalOntology` `prove_entailment_rcstr` converted the source
    // ontology into) — resolved via `owl_dl_core::axiom_to_component`, the
    // same reverse-conversion `owl_dl_core::convert_back` uses to reverse a
    // whole `InternalOntology`. An out-of-range ref is silently skipped
    // (mirrors the text renderer's `if let Some(ax) = ...` at the CLI's
    // axiom-provenance printout); it should not occur for a proof the
    // saturator itself produced.
    let render = |ax: &owl_dl_core::ontology::Axiom| {
        let component = owl_dl_core::axiom_to_component(ax, internal, build);
        axioms_to_ofn_doc(std::slice::from_ref(&component), pm)
    };
    let (builtin_refs, source_refs): (Vec<_>, Vec<_>) = node
        .axiom_refs
        .iter()
        .filter_map(|r| internal.axioms.get(r.0).map(|ax| (r.0, ax)))
        .partition(|(_, ax)| internal.builtin.contains(ax));
    // #586: a cited axiom is rendered as the source component it came from, as written,
    // never as conversion stored it (which Protégé's literal lookup rejects). One with no
    // single source (a later pass derived it) goes to `derived_axioms`.
    let mut axioms: Vec<String> = Vec::new();
    let mut derived_axioms: Vec<String> = Vec::new();
    for (idx, ax) in source_refs {
        match cites.sources_of(idx, internal) {
            Some(components) => {
                for component in components {
                    let doc = axioms_to_ofn_doc(std::slice::from_ref(component), pm);
                    if !axioms.contains(&doc) {
                        axioms.push(doc);
                    }
                }
            }
            None => derived_axioms.push(render(ax)),
        }
    }
    // #543 part 2: a built-in that holds only given a source axiom (a universal-role
    // fold) cites that axiom too, so the step is not credited to OWL semantics alone.
    for (_, ax) in &builtin_refs {
        let Some((_, lics)) = internal.builtin_licenses.iter().find(|(b, _)| b == *ax) else {
            continue;
        };
        for lic in lics {
            let sources = internal
                .axioms
                .iter()
                .position(|a| a == lic)
                .and_then(|i| cites.sources_of(i, internal));
            match sources {
                Some(components) => {
                    for component in components {
                        let doc = axioms_to_ofn_doc(std::slice::from_ref(component), pm);
                        if !axioms.contains(&doc) {
                            axioms.push(doc);
                        }
                    }
                }
                None => derived_axioms.push(render(lic)),
            }
        }
    }
    let builtin_axioms: Vec<String> = builtin_refs.into_iter().map(|(_, ax)| render(ax)).collect();

    let premises = node
        .premises
        .iter()
        .map(|p| build_proof_node_json(p, internal, cites, defs, pm, build))
        .collect::<Result<Vec<_>>>()?;
    let unproved_premises = node
        .unproved_premises
        .iter()
        .map(|f| {
            let c = derived_fact_to_component(f, vocab, defs, build)?;
            Ok(axioms_to_ofn_doc(std::slice::from_ref(&c), pm))
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(ProofNodeJson {
        conclusion,
        rule: node.rule.to_string(),
        axiom_missing: node.rule.needs_axiom()
            && axioms.is_empty()
            && builtin_axioms.is_empty()
            && derived_axioms.is_empty(),
        axioms,
        builtin_axioms,
        derived_axioms,
        premises,
        unproved_premises,
    })
}

/// Build the `prove --json` payload. `internal` must be the same ontology
/// `result` was derived from (re-converted by the caller — see
/// `prove_entailment_rcstr`'s own internal conversion).
///
/// # Errors
/// Returns an error if rendering the proof tree hits the
/// should-never-happen `ClassId`-resolution invariant violation described on
/// `class_id_to_class_expression` — propagated here instead of silently
/// emitting fabricated content, so `prove --json` exits with a real error in
/// that case.
/// No node is missing an axiom or a premise's sub-proof. Read off the rendered JSON
/// so `proof_complete` agrees with the per-node fields by construction (an axiom ref
/// that fails to resolve counts as missing there too).
/// #594: some step of the tree uses a builtin or derived axiom (the condition the
/// Protégé plugin refuses a step proof on).
fn proof_uses_non_source(node: &ProofNodeJson) -> bool {
    !node.builtin_axioms.is_empty()
        || !node.derived_axioms.is_empty()
        || node.premises.iter().any(proof_uses_non_source)
}

/// #594: a justification's axioms as one OFN document, as `justification_fallback`
/// renders them.
pub(crate) fn justification_doc(axioms: &[Component<RcStr>], pm: &PrefixMapping) -> String {
    axioms_to_ofn_doc(axioms, pm)
}

fn proof_is_complete(node: &ProofNodeJson) -> bool {
    !node.axiom_missing
        && node.unproved_premises.is_empty()
        && node.premises.iter().all(proof_is_complete)
}

pub(crate) fn build_prove_json(
    result: &ProveEntailmentResult,
    flags: owl_dl_reasoner::ProveFlags,
    src: &SetOntology<RcStr>,
    internal: &InternalOntology,
    pm: &PrefixMapping,
) -> Result<ProveJson> {
    let verdict = |entailed: bool, status: &str| ProveJson {
        saturation_inverse_cuts: inverse_cuts_json(),
        saturation_union_cuts: union_cuts_json(),
        saturation_count_cuts: count_cuts_json(),
        unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
        schema_version: SCHEMA_VERSION,
        universal_role_ordinary: owl_dl_core::top_bottom_roles::universal_role_ordinary(internal),
        data_case_split_risk: owl_dl_core::convert::data_case_split_risk(internal),
        dropped: internal.dropped.by_kind().clone(),
        entailed,
        status: status.to_owned(),
        incomplete: flags.incomplete,
        relies_on_trusted_consistency: flags.relies_on_trusted_consistency,
        kb_inconsistent: flags.kb_inconsistent,
        no_verdict: flags.no_verdict,
        has_proof: false,
        proof_complete: None,
        proof_uses_non_source_axioms: None,
        proof: None,
        justification_fallback: None,
        justification_minimal: None,
    };
    Ok(match result {
        ProveEntailmentResult::SaturatorProof(data) => {
            let build: Build<RcStr> = Build::new_rc();
            let cites = Citations::new(src, internal);
            let proof = build_proof_node_json(
                &data.root,
                internal,
                &cites,
                &data.trace.synthetic_defs,
                pm,
                &build,
            )?;
            ProveJson {
                saturation_inverse_cuts: inverse_cuts_json(),
                saturation_union_cuts: union_cuts_json(),
                saturation_count_cuts: count_cuts_json(),
                unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
                has_proof: true,
                proof_complete: Some(proof_is_complete(&proof)),
                proof_uses_non_source_axioms: Some(proof_uses_non_source(&proof)),
                proof: Some(proof),
                ..verdict(true, "entailed")
            }
        }
        ProveEntailmentResult::JustificationFallback(j) => ProveJson {
            saturation_inverse_cuts: inverse_cuts_json(),
            saturation_union_cuts: union_cuts_json(),
            saturation_count_cuts: count_cuts_json(),
            unencoded_chain_block_sats: owl_dl_reasoner::unencoded_chain_block_sats(),
            justification_fallback: Some(axioms_to_ofn_doc(&j.axioms, pm)),
            justification_minimal: Some(j.minimal_guaranteed),
            ..verdict(true, "entailed")
        },
        ProveEntailmentResult::NotEntailed => verdict(false, "not-entailed"),
        ProveEntailmentResult::Unknown => verdict(false, "unknown"),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    /// A pair cut, a preparation cut and a conversion cut all set `incomplete`;
    /// only the last two set `prep_timed_out`, and only the last sets
    /// `conversion_timed_out`. (The end-to-end test in `json_output.rs` cannot
    /// make a pair time out deterministically, so it sees the flags co-vary.)
    #[test]
    fn a_pair_cut_is_incomplete_without_prep_timed_out() {
        let refire_cut = owl_dl_reasoner::ClassificationStats {
            wedge_refire_cut: true,
            ..Default::default()
        };
        assert_eq!(deadline_flags(&refire_cut), (true, false, false));
        let pair_cut = owl_dl_reasoner::ClassificationStats {
            timed_out_pairs: 3,
            ..Default::default()
        };
        assert_eq!(deadline_flags(&pair_cut), (true, false, false));
        let recovered = owl_dl_reasoner::ClassificationStats {
            recovered_wedge_timeouts: 1,
            ..Default::default()
        };
        assert_eq!(deadline_flags(&recovered), (false, false, false));
        assert_eq!(parse_timed_out_classify_json().recovered_wedge_timeouts, 0);
        let prep_cut = owl_dl_reasoner::ClassificationStats {
            timed_out_pairs: 1,
            prep_timed_out: true,
            ..Default::default()
        };
        assert_eq!(deadline_flags(&prep_cut), (true, true, false));
        let conversion_cut = owl_dl_reasoner::ClassificationStats {
            timed_out_pairs: 1,
            prep_timed_out: true,
            conversion_timed_out: true,
            ..Default::default()
        };
        assert_eq!(deadline_flags(&conversion_cut), (true, true, true));
        assert_eq!(
            deadline_flags(&owl_dl_reasoner::ClassificationStats::default()),
            (false, false, false)
        );
    }

    fn classify_ofn(src: &str) -> owl_dl_reasoner::Classification {
        let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut Cursor::new(src.to_owned()),
            ParserConfiguration::default(),
        )
        .unwrap();
        owl_dl_reasoner::classify(&onto).unwrap()
    }

    #[test]
    fn classify_json_is_sorted_and_carries_verdict() {
        // B ⊑ A, C ⊑ B ⇒ direct B⊑A, C⊑B; consistent; nothing unsat.
        let h = classify_ofn(
            r"Prefix(:=<http://ex/#>)
              Ontology(<http://ex/>
                Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
                SubClassOf(:B :A) SubClassOf(:C :B))",
        );
        let j = build_classify_json(&h, BTreeMap::new());
        assert_eq!(j.schema_version, 1);
        assert!(j.consistent);
        assert!(!j.incomplete);
        assert_eq!(j.recovered_wedge_timeouts, 0);
        assert!(j.unsatisfiable.is_empty());
        // direct edges present, sorted by (sub, sup):
        assert!(
            j.direct_subsumptions
                .contains(&["http://ex/#B".to_owned(), "http://ex/#A".to_owned()])
        );
        assert!(
            j.direct_subsumptions
                .contains(&["http://ex/#C".to_owned(), "http://ex/#B".to_owned()])
        );
        // sorted invariant:
        let mut sorted = j.direct_subsumptions.clone();
        sorted.sort();
        assert_eq!(j.direct_subsumptions, sorted);
    }

    /// #539: a proof step that cites an axiom conversion added from the OWL semantics
    /// (`InternalOntology::builtin`) lists it under `builtin_axioms`, never under
    /// `axioms` (the source's), and the step does not read as `axiom_missing`. No
    /// saturator proof cites one today (it records no derivation for `∃r.X ⊑ ⊥` through
    /// the role hierarchy, with or without a user-written axiom), so the step is built
    /// by hand.
    #[test]
    fn a_proof_step_citing_a_builtin_axiom_keeps_it_out_of_the_source_axioms() {
        let src = "Prefix(:=<http://ex/#>)
            Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
            Ontology(<http://ex/>
              Declaration(Class(:C)) Declaration(Class(:D))
              SubClassOf(:C ObjectSomeValuesFrom(owl:bottomObjectProperty :D)))";
        let (onto, pm): (SetOntology<RcStr>, _) = read_ofn(
            &mut Cursor::new(src.to_owned()),
            ParserConfiguration::default(),
        )
        .unwrap();
        let internal = owl_dl_core::convert::convert_ontology(&onto).unwrap();
        assert_eq!(internal.builtin.len(), 1, "{:?}", internal.builtin);
        let builtin_idx = internal
            .axioms
            .iter()
            .position(|ax| internal.builtin.contains(ax))
            .unwrap();
        let user_idx = (0..internal.axioms.len())
            .find(|&i| {
                i != builtin_idx
                    && matches!(
                        internal.axioms[i],
                        owl_dl_core::ontology::Axiom::SubClassOf { .. }
                    )
            })
            .unwrap();
        let c = internal.vocabulary.class_id("http://ex/#C").unwrap();
        let node = owl_dl_reasoner::ProofNode {
            conclusion: owl_dl_reasoner::DerivedFact::Unsat(c),
            rule: owl_dl_reasoner::ElRule::ToldUnsat,
            axiom_refs: vec![
                owl_dl_reasoner::AxiomRef(builtin_idx),
                owl_dl_reasoner::AxiomRef(user_idx),
            ],
            premises: Vec::new(),
            unproved_premises: Vec::new(),
        };
        let build = Build::new();
        let cites = Citations::new(&onto, &internal);
        let j =
            build_proof_node_json(&node, &internal, &cites, &HashMap::new(), &pm, &build).unwrap();
        assert_eq!(j.axioms.len(), 1, "source axioms: {:?}", j.axioms);
        assert!(j.axioms[0].contains(":D"), "{}", j.axioms[0]);
        assert_eq!(j.builtin_axioms.len(), 1, "{:?}", j.builtin_axioms);
        // `axiom_to_component` writes ⊤ / ⊥ as `ObjectIntersectionOf()` /
        // `ObjectUnionOf()`; only the role is checked here.
        assert!(
            j.builtin_axioms[0].contains("ObjectSomeValuesFrom(owl:bottomObjectProperty"),
            "{}",
            j.builtin_axioms[0]
        );
        assert!(!j.axiom_missing);
        assert!(j.derived_axioms.is_empty(), "{:?}", j.derived_axioms);
        // Sabotage check of the partition itself: with the builtin record emptied, the
        // builtin axiom is no longer kept apart. #586: it still never reads as the
        // source's, since no source component converts to it: it is derived.
        let mut stripped = internal.clone();
        stripped.builtin.clear();
        // #603: `Citations` is keyed to the ontology it was built for.
        let stripped_cites = Citations::new(&onto, &stripped);
        let j2 = build_proof_node_json(
            &node,
            &stripped,
            &stripped_cites,
            &HashMap::new(),
            &pm,
            &build,
        )
        .unwrap();
        assert_eq!(j2.axioms.len(), 1, "{:?}", j2.axioms);
        assert!(j2.builtin_axioms.is_empty());
        assert_eq!(j2.derived_axioms.len(), 1, "{:?}", j2.derived_axioms);
    }
}
