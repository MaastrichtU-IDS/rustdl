//! Behavioural guard on the DEFAULT of every public boolean `RUSTDL_*` flag.
//!
//! # Why this exists
//!
//! On 2026-08-17 `RUSTDL_CLASSIFY_LABELS_AMORTIZE` was found documented as
//! **"DEFAULT OFF"** in two places — its own doc header and `CLAUDE.md`, the
//! latter with a note that a corpus bake-off was "pending" — while the code had
//! used the default-**ON** idiom since 0.4.10. The comment *inside* the same
//! predicate said "DEFAULT ON since 0.4.10", so the file contradicted itself for
//! two weeks. Measured cost of that drift: `=0` is ~20× slower
//! (`ore_ont_12698` `label_cache_build` 2,028 ms → 104,237 ms), and the stale note
//! nearly caused a re-run of a bake-off whose flip had already shipped.
//!
//! Two sibling defects the same day: `label_cache_timeout_ms` was listed in
//! `CLAUDE.md`'s constant audit as **"dead code"** while being load-bearing at 18×,
//! and `RUSTDL_PREP_DEADLINE`'s stated rationale described behaviour a measurement
//! contradicted.
//!
//! # Why a behavioural table rather than doc parsing
//!
//! A doc-comment scanner was tried first. It does detect a real mismatch (verified
//! by injecting one), but it **false-positives on historical narrative**: the
//! `RUSTDL_SNAPSHOT_CAPTURE` header explains that the flag *used to be* default-ON
//! before the 2026-06-08 soundness flip, and a text scan reads that as the current
//! default. Calling the accessor cannot be fooled that way.
//!
//! # How to change a default
//!
//! Deliberately: flip the code, then flip the entry in `EXPECTED` below in the same
//! commit. That is the point — the table makes a default change a reviewable edit
//! instead of a silent one.
//!
//! Coverage is the public `fn() -> bool` accessors listed in `expected()` below, across
//! `owl-dl-core`, `owl-dl-saturation`, `owl-dl-tableau` and `owl-dl-reasoner`; a new
//! public flag adds its row there (`pub(crate)` ones go in `internal_flag_defaults` in
//! `owl-dl-reasoner/src/lib.rs`). No count is kept here: the old "61" went stale. Numeric knobs
//! (`RUSTDL_*_MS`, `RUSTDL_MAX_NODES`, …) are out of scope here; they are pinned by
//! their own tests where they are load-bearing (e.g.
//! `adaptive_inconsistency_budget.rs`, `pair_timeout_default.rs`).

use std::sync::Mutex;

/// Serialises env mutation within this test binary.
static ENV_MUTEX: Mutex<()> = Mutex::new(());

/// Restores a variable's prior value on drop.
struct EnvGuard(&'static str, Option<std::ffi::OsString>);

impl EnvGuard {
    #[allow(unsafe_code)]
    fn unset(key: &'static str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: all mutation in this file happens while ENV_MUTEX is held.
        unsafe { std::env::remove_var(key) };
        Self(key, prior)
    }
}

impl Drop for EnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: as above — the caller still holds ENV_MUTEX.
        unsafe {
            match self.1.take() {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }
}

/// `(env var, accessor, expected value when the var is UNSET)`.
///
/// `true` = the feature is ON by default. Sorted by crate then name so a diff of
/// this table reads as a list of default changes.
type FlagRow = (&'static str, fn() -> bool, bool);

fn expected() -> Vec<FlagRow> {
    vec![
        // #667 D' (prototype).
        (
            "RUSTDL_DPRIME_SCOPED_NET",
            owl_dl_tableau::dprime_scoped_net_enabled as fn() -> bool,
            true,
        ),
        // ── owl-dl-core ──────────────────────────────────────────────────
        // #671 PR 1, report only.
        (
            "RUSTDL_NONSIMPLE_REPORT",
            owl_dl_core::nonsimple::report_enabled as fn() -> bool,
            false,
        ),
        // #671 PR 3/4: the wedge and the tableau read the encoding; on since PR 5's sweep (s689).
        (
            "RUSTDL_NONSIMPLE_ENCODE",
            owl_dl_core::nonsimple::encode_enabled as fn() -> bool,
            true,
        ),
        // #671 PR 4: the blocking regime admits chains when encoded; on since #674.
        (
            "RUSTDL_NONSIMPLE_REGIME",
            owl_dl_core::nonsimple::regime_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_UNIVERSAL_ROLE_FOLD",
            owl_dl_core::top_bottom_roles::fold_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_STRING_FACET_WEAKENING",
            owl_dl_core::string_facets::string_facet_weakening_enabled as fn() -> bool,
            true,
        ),
        // #722 PR2a: facet-restricted `xsd:string` keyed as an exact language.
        (
            "RUSTDL_STRING_LANG_KEYS",
            owl_dl_core::string_lang::string_lang_keys_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_DOMAIN_ABSORPTION",
            owl_dl_core::absorb::domain_absorption_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_TOLD_DEFINITION_MATCH",
            owl_dl_core::told_definition_match::told_definition_match_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS",
            owl_dl_core::told_definition_match::told_match_conjunct_supers_enabled as fn() -> bool,
            true,
        ),
        // #674 (#791): the per-query state-cap retry; `=0` restores the pre-#719/#791 answers.
        (
            "RUSTDL_NONSIMPLE_STATE_CAP_RETRY",
            owl_dl_core::nonsimple::state_cap_retry_enabled as fn() -> bool,
            true,
        ),
        // #692: opt-in since the review of #705; the saturator lever below is the default.
        (
            "RUSTDL_NONSIMPLE_DROP",
            owl_dl_core::nonsimple::drop_enabled as fn() -> bool,
            false,
        ),
        (
            "RUSTDL_SALVAGE_DROPPED_CONJUNCTS",
            owl_dl_core::convert::salvage_dropped_conjuncts_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_DKEY_FAMILY_DISJOINT",
            owl_dl_core::convert::dkey_family_disjoint_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_DKEY_CAPACITY_FOLD",
            owl_dl_core::convert::dkey_capacity_fold_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_DKEY_INT_WITHIN_DECIMAL",
            owl_dl_core::convert::dkey_int_within_decimal_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_DKEY_INT_DECIMAL_CROSS",
            owl_dl_core::convert::dkey_int_decimal_cross_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_NOMINAL_EXISTS_ABSORPTION",
            owl_dl_core::absorb::nominal_exists_absorption_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_INCONSISTENCY",
            owl_dl_reasoner::classify_inconsistency_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_VERIFY_REFUTATIONS",
            owl_dl_reasoner::classify_verify_refutations_enabled as fn() -> bool,
            false,
        ),
        (
            "RUSTDL_INVERSE_PAIR_FUNC",
            owl_dl_core::convert::inverse_pair_functionality_enabled,
            false,
        ),
        (
            "RUSTDL_SUB_ROLE_FUNCTIONAL_MAX",
            owl_dl_core::convert::sub_role_functional_max_enabled,
            true,
        ),
        (
            "RUSTDL_FUNCTIONAL_FORALL_DEF",
            owl_dl_core::functional_forall::functional_forall_def_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_INCONSISTENCY_ALL_SURFACES",
            owl_dl_reasoner::sat_inconsistency_all_surfaces_enabled,
            true,
        ),
        (
            "RUSTDL_CONSISTENT_EL_FASTPATH",
            owl_dl_reasoner::consistent_el_fastpath_enabled,
            true,
        ),
        (
            "RUSTDL_QUERY_INCONSISTENCY_GUARD",
            owl_dl_reasoner::query_inconsistency_guard_enabled,
            true,
        ),
        // ── owl-dl-saturation ────────────────────────────────────────────
        (
            "RUSTDL_SAT_WORK_CLOCK",
            owl_dl_saturation::sat_work_clock_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_FORALL_KEYS",
            owl_dl_saturation::sat_forall_keys_enabled,
            true,
        ),
        // #688: default ON since the sweep-backed flip (PR 3).
        (
            "RUSTDL_SAT_ENQUEUE_DEDUP",
            owl_dl_saturation::enqueue_dedup_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_TRANS_DIFF",
            owl_dl_saturation::trans_diff_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_ET_LOCAL",
            owl_dl_saturation::et_local_enabled,
            true,
        ),
        // #692: no functional merge on a non-simple role.
        (
            "RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY",
            owl_dl_saturation::func_merge_simple_only_enabled,
            true,
        ),
        // Off for a query, on in classification and the consistency check.
        (
            "RUSTDL_SAT_INVERSE",
            owl_dl_saturation::sat_inverse_enabled,
            false,
        ),
        (
            "RUSTDL_SAT_INVERSE (classify, consistent)",
            || {
                let _on = owl_dl_saturation::InverseByDefault::enter(true);
                owl_dl_saturation::sat_inverse_enabled()
            },
            true,
        ),
        (
            "RUSTDL_SAT_UNION",
            owl_dl_saturation::sat_union_enabled,
            false,
        ),
        (
            "RUSTDL_SAT_INVERSE_FORALL_NOMINAL",
            owl_dl_saturation::sat_inverse_forall_nominal_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_DISTINCT_MIN",
            owl_dl_saturation::sat_distinct_min_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_NOMINAL_COMPLEX_TYPES",
            owl_dl_saturation::sat_nominal_complex_types_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_NOMINAL_EDGES",
            owl_dl_saturation::sat_nominal_edges_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_NOMINAL_COMPOSING_REVERSE",
            owl_dl_saturation::sat_nominal_composing_reverse_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_UNSAT_NOMINAL_INCONSISTENT",
            owl_dl_saturation::sat_unsat_nominal_inconsistent_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_NOMINAL_EQUIV",
            owl_dl_saturation::sat_nominal_equiv_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_NOMINAL_INVERSE_EXISTS",
            owl_dl_saturation::sat_nominal_inverse_exists_enabled,
            true,
        ),
        // ── owl-dl-tableau ───────────────────────────────────────────────
        (
            "RUSTDL_FIXPOINT_DEADLINE",
            owl_dl_tableau::hyper_fixpoint_deadline_enabled,
            true,
        ),
        (
            "RUSTDL_FIXPOINT_ADAPTIVE_STRIDE",
            owl_dl_tableau::hyper_fixpoint_adaptive_stride_enabled,
            true,
        ),
        (
            "RUSTDL_COW_NODES",
            owl_dl_tableau::hyper_cow_nodes_enabled,
            true,
        ),
        (
            "RUSTDL_MRV_REFUTED",
            owl_dl_tableau::hyper_mrv_refuted_enabled,
            true,
        ),
        (
            "RUSTDL_MRV_GEN_LOCAL",
            owl_dl_tableau::hyper_mrv_gen_local_enabled,
            true,
        ),
        (
            "RUSTDL_NOMINAL_BLOCK_GUARD",
            owl_dl_tableau::nominal_block_guard_enabled,
            true,
        ),
        (
            "RUSTDL_NN_CASCADE",
            owl_dl_tableau::nn_cascade_enabled,
            true,
        ),
        (
            "RUSTDL_NOMINAL_MERGE_FIRST",
            owl_dl_tableau::nominal_merge_first_enabled,
            true,
        ),
        (
            "RUSTDL_NOMINAL_DISJUNCTION_WAIT",
            owl_dl_tableau::nominal_disjunction_wait_enabled,
            true,
        ),
        (
            "RUSTDL_NOMINAL_MERGE_PRUNE",
            owl_dl_tableau::nominal_merge_prune_enabled,
            true,
        ),
        (
            "RUSTDL_MAX_ZERO_FORALL",
            owl_dl_tableau::max_zero_forall_enabled,
            true,
        ),
        // ON since #490: the refused nominal merge and the `≤n` merges back-jump on exact deps.
        (
            "RUSTDL_MERGE_EXACT_DEPS",
            owl_dl_tableau::merge_exact_deps_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_NOMINAL_BLOCK_GUARD",
            owl_dl_tableau::wedge_nominal_block_guard_enabled,
            true,
        ),
        // ON since #675: refuse a block under a nominal parent; prune on a nominal merge.
        (
            "RUSTDL_WEDGE_NOMINAL_PARENT_GUARD",
            owl_dl_tableau::wedge_nominal_parent_guard_enabled,
            true,
        ),
        // ON since the 01843433 two-arm sweep (#754): 1,768 ORE files identical, 0 MISSED, 0 FP.
        (
            "RUSTDL_WEDGE_EQUAL_PARENT_LABELS",
            owl_dl_tableau::wedge_equal_parent_labels_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_FOLDED_SIBLING",
            owl_dl_tableau::wedge_folded_sibling_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_NN_GUARD",
            owl_dl_tableau::wedge_nn_guard_enabled,
            true,
        ),
        // OFF: #661 stage 2, a diagnostic block check; default-on is a later decision.
        (
            "RUSTDL_WEDGE_BLOCK_VALIDATE",
            owl_dl_tableau::wedge_block_validate_enabled,
            false,
        ),
        // ON since 0.9.0: #896, a wedge model found invalid is not used.
        (
            "RUSTDL_WEDGE_DISTRUST_INVALID",
            owl_dl_tableau::wedge_distrust_invalid_enabled,
            true,
        ),
        // Under it only: look for a model before the main tableau is asked.
        (
            "RUSTDL_WEDGE_INVALID_REPAIR",
            owl_dl_tableau::wedge_invalid_repair_enabled,
            true,
        ),
        // OFF, and under it only: #892, judge a model beside a body of two or more steps, too.
        (
            "RUSTDL_WEDGE_DEEP_BODIES",
            owl_dl_tableau::wedge_deep_bodies_enabled,
            false,
        ),
        // Under it only: also drop a model that touches what the clauses leave out.
        (
            "RUSTDL_WEDGE_DISTRUST_GAPS",
            owl_dl_tableau::wedge_distrust_gaps_enabled,
            false,
        ),
        // OFF: its level 2.
        (
            "RUSTDL_WEDGE_DISTRUST_INVALID",
            owl_dl_tableau::wedge_check_unravelling_enabled,
            false,
        ),
        (
            "RUSTDL_WEDGE_RECHECK_FLAGGED",
            owl_dl_reasoner::wedge_recheck_flagged_enabled,
            false,
        ),
        // OFF: #754, re-fire blocked generation skips on every pool; the default flip waits
        // for the 1,920-file sweep and the MISSED net.
        (
            "RUSTDL_WEDGE_REFIRE_ALL",
            owl_dl_tableau::wedge_refire_all_enabled,
            false,
        ),
        (
            "RUSTDL_WEDGE_GENERATE_LAST",
            owl_dl_tableau::wedge_generate_last_enabled,
            true,
        ),
        // #613 part B: the wedge's blocking caches, verdict-identical, default ON.
        (
            "RUSTDL_WEDGE_LAZY_BLOCK_CHECK",
            owl_dl_tableau::wedge_lazy_block_check_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_BLOCK_WITNESS",
            owl_dl_tableau::wedge_block_witness_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_BLOCK_MEMO",
            owl_dl_tableau::wedge_block_memo_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_BLOCK_LABEL_INDEX",
            owl_dl_tableau::wedge_block_label_index_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_NOMINAL_DISJUNCTION_WAIT",
            owl_dl_tableau::wedge_nominal_disjunction_wait_enabled,
            true,
        ),
        // #564: a wedge Horn fixpoint that builds nodes only to merge them away, with
        // the NN guard refusing their blockers, stops with `Stalled`. `=0` reverts.
        (
            "RUSTDL_WEDGE_MERGE_CHURN_GUARD",
            owl_dl_tableau::wedge_merge_churn_guard_enabled,
            true,
        ),
        // #680: the #564 churn predicate also counts nodes pruned by a #675 merge into a
        // nominal, so a generate / merge / prune cycle stops with `Stalled`. `=0` reverts.
        (
            "RUSTDL_WEDGE_CHURN_COUNTS_PRUNES",
            owl_dl_tableau::wedge_churn_counts_prunes_enabled,
            true,
        ),
        // #570: deferred generators whose target is a nominal fire first. `=0` reverts.
        (
            "RUSTDL_WEDGE_NOMINAL_GEN_FIRST",
            owl_dl_tableau::wedge_nominal_gen_first_enabled,
            true,
        ),
        // #620: in a deadline-free wedge decide, the #376 re-fire loop stops with
        // `Stalled` on churn across its passes or after 1,024 passes. `=0` reverts.
        (
            "RUSTDL_WEDGE_REFIRE_BOUND",
            owl_dl_tableau::wedge_refire_bound_enabled,
            true,
        ),
        // #580: in a deadline-free wedge decide, a `≤n` partition enumeration stops
        // with `Stalled` at its first `Stalled` child. `=0` reverts.
        (
            "RUSTDL_WEDGE_PARTITION_STALL_STOP",
            owl_dl_tableau::wedge_partition_stall_stop_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_ASYMMETRIC_DISJOINT",
            owl_dl_reasoner::property_asymmetric_disjoint_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_DISJOINT_DOWN",
            owl_dl_reasoner::property_disjoint_down_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_TOP_BOTTOM",
            owl_dl_reasoner::property_top_bottom_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_UNIT_CHAIN",
            owl_dl_reasoner::property_unit_chain_enabled,
            true,
        ),
        (
            "RUSTDL_REALIZE_VERIFY_DIRECT",
            owl_dl_reasoner::realize_verify_direct_enabled,
            true,
        ),
        (
            "RUSTDL_REALIZE_WITNESS_FROM_PRECHECK",
            owl_dl_reasoner::realize_witness_from_precheck_enabled,
            true,
        ),
        (
            "RUSTDL_DATA_VALUES_ANONYMOUS",
            owl_dl_reasoner::data_values_anonymous_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_SYMMETRIC",
            owl_dl_reasoner::property_symmetric_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_WEDGE_NOMINALS",
            owl_dl_reasoner::classify_wedge_nominals_enabled,
            true,
        ),
        (
            "RUSTDL_NN_INDEX",
            owl_dl_tableau::hyper_nn_index_enabled,
            true,
        ),
        (
            "RUSTDL_NN_UNDO_LOG",
            owl_dl_tableau::hyper_nn_undo_log_enabled,
            true,
        ),
        (
            "RUSTDL_OPEN_SCAN_DEADLINE",
            owl_dl_tableau::hyper_open_scan_deadline_enabled,
            true,
        ),
        (
            "RUSTDL_SEEDED_FIXPOINT_UNCAPPED",
            owl_dl_tableau::seeded_fixpoint_uncapped_enabled,
            true,
        ),
        (
            "RUSTDL_MAX_TRIAL_MERGE",
            owl_dl_tableau::max_trial_merge_enabled as fn() -> bool,
            true,
        ),
        (
            "RUSTDL_TABLEAU_SIGNED_ROLES",
            owl_dl_tableau::signed_role_edges_enabled,
            true,
        ),
        (
            "RUSTDL_TABLEAU_CHAIN_MIDDLE",
            owl_dl_tableau::chain_middle_enabled,
            true,
        ),
        (
            "RUSTDL_DATA_COUNTING_ROLE_HIERARCHY",
            owl_dl_tableau::data_counting_role_hierarchy_enabled,
            true,
        ),
        (
            "RUSTDL_DATA_UNQUALIFIED_LIMIT",
            owl_dl_tableau::data_unqualified_limit_enabled,
            true,
        ),
        (
            "RUSTDL_TABLEAU_PARENT_EQ_BLOCK",
            owl_dl_tableau::tableau_parent_eq_block_enabled,
            true,
        ),
        (
            "RUSTDL_TABLEAU_GENERATE_LAST",
            owl_dl_tableau::tableau_generate_last_enabled,
            true,
        ),
        (
            "RUSTDL_REGIME_ANYWHERE_BLOCKING",
            owl_dl_tableau::regime_anywhere_blocking_enabled,
            true,
        ),
        (
            "RUSTDL_DISJOINT_VALUE_CROSS_BUCKET",
            owl_dl_tableau::disjoint_value_cross_bucket_enabled,
            true,
        ),
        (
            "RUSTDL_DKEY_INT_DECIMAL_COPY",
            owl_dl_tableau::dkey_int_decimal_copy_enabled,
            true,
        ),
        (
            "RUSTDL_FORALL_FIRST",
            owl_dl_tableau::forall_first_enabled,
            true,
        ),
        (
            "RUSTDL_TREE_STICKY_BRANCHING",
            owl_dl_tableau::tree_sticky_branching_enabled,
            false,
        ),
        ("RUSTDL_MAX_FIRST", owl_dl_tableau::max_first_enabled, true),
        (
            "RUSTDL_TOP_FILLER",
            owl_dl_tableau::top_filler_enabled,
            true,
        ),
        (
            "RUSTDL_MAX_CHOICE_POINT",
            owl_dl_tableau::max_choice_point_enabled,
            true,
        ),
        (
            "RUSTDL_MAX_MERGE_KEEP_OLDER",
            owl_dl_tableau::max_merge_keep_older_enabled,
            true,
        ),
        (
            "RUSTDL_MAX_PRECISE_BOT",
            owl_dl_tableau::max_precise_bot_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_LEAF_RESATURATE",
            owl_dl_tableau::sat_leaf_resaturate_enabled,
            true,
        ),
        (
            "RUSTDL_MIN_FRESH_WITNESSES",
            owl_dl_tableau::min_fresh_witnesses_enabled,
            true,
        ),
        (
            "RUSTDL_INCREMENTAL_SATURATE",
            owl_dl_tableau::incremental_saturate_enabled,
            true,
        ),
        (
            "RUSTDL_RESEED_VERIFY",
            owl_dl_tableau::reseed_verify_enabled,
            true,
        ),
        (
            "RUSTDL_RESEED_AT_LEAF",
            owl_dl_tableau::reseed_at_leaf_enabled,
            true,
        ),
        (
            "RUSTDL_HYPER_EDGE_PIN",
            owl_dl_tableau::hyper_edge_pin_enabled,
            true,
        ),
        (
            "RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE",
            owl_dl_reasoner::unsat_probe_cut_incomplete_enabled,
            true,
        ),
        (
            "RUSTDL_REPORT_WEDGE_HIERARCHY_BLIND",
            owl_dl_reasoner::report_wedge_hierarchy_blind_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_DERIVED_SAME",
            owl_dl_reasoner::classify_derived_same_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_DERIVED_SAME_PREFILTER",
            owl_dl_reasoner::classify_derived_same_prefilter_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_DERIVED_SAME_SIGNED",
            owl_dl_reasoner::classify_derived_same_signed_enabled,
            true,
        ),
        (
            "RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED",
            owl_dl_reasoner::report_wedge_clauses_refused_enabled,
            true,
        ),
        (
            "RUSTDL_QUERY_TBOX_INDIVIDUALS",
            owl_dl_reasoner::query_tbox_individuals_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_TBOX_INDIVIDUALS",
            owl_dl_reasoner::classify_tbox_individuals_enabled,
            false,
        ),
        (
            "RUSTDL_WEDGE_BODY_DECOMPOSE",
            owl_dl_core::clause::body_decompose_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_NOMINAL_OPA",
            owl_dl_reasoner::classify_nominal_opa_enabled,
            false,
        ),
        (
            "RUSTDL_REPORT_WEDGE_ABOX_BLIND",
            owl_dl_reasoner::report_wedge_abox_blind_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE",
            owl_dl_reasoner::classify_wedge_abox_demote_enabled,
            false,
        ),
        (
            "RUSTDL_CLASSIFY_NOMINAL_SAME",
            owl_dl_reasoner::classify_nominal_same_enabled,
            true,
        ),
        (
            "RUSTDL_UNBOUNDED_LABEL_CACHE",
            owl_dl_reasoner::unbounded_label_cache_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_NOMINAL_TYPES",
            owl_dl_reasoner::classify_nominal_types_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_TABLEAU_LABELS",
            owl_dl_reasoner::classify_tableau_labels_enabled,
            true,
        ),
        (
            "RUSTDL_HYPER_MATCH_DEADLINE",
            owl_dl_tableau::hyper_match_deadline_enabled,
            true,
        ),
        (
            "RUSTDL_INVERSE_FUNC_MERGE",
            owl_dl_tableau::inverse_func_merge_enabled,
            true,
        ),
        // ON since 2026-08-22. It emits an entailed `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤` GCI so realize stops
        // dropping inverse-functional-forced individual equality — but now only for roles
        // that occur in an `ObjectPropertyAssertion` (`inv_func_merge_consumable`), because
        // that is the only shape in which the merge it triggers can fire.
        //
        // The flip's two stated prerequisites are met. Two-arm ORE sweep over all 109
        // InverseFunctional-bearing ontologies: 99 IDENTICAL, 0 ok->DNF, 0 DNF->ok,
        // aggregate wall +0.5%; the single DIFFER (`ore_ont_12698`) adjudicated to
        // concurrency nondeterminism — four sequential runs byte-identical. ΔMISSED is
        // SUBSUMED rather than skipped: identical classify output cannot have changed
        // MISSED, and realize over the 73 ABox+InverseFunctional frame is 39 comparable
        // with 0 gains and 0 losses.
        //
        // Honest framing: a correctness fix with ZERO measured corpus benefit and zero
        // measured cost — the same basis on which its FUNCTIONAL sibling already ships
        // default-ON (recorded as firing on 0 of 64 qualifying ORE ontologies). Do not
        // cite it as a corpus win. The gate deliberately forgoes `ore_ont_13859`'s
        // classify gain, which had no ObjectPropertyAssertion.
        (
            "RUSTDL_INVERSE_FUNC_MAX",
            owl_dl_core::convert::inverse_functional_max_enabled,
            true,
        ),
        // OFF pending a full-corpus sweep. Measured on its addressable population (19
        // slow small-`n` completers): aggregate +1.5%, one 3.46x win (`ore_ont_5107`
        // 6.65s -> 1.92s), 0 losses <=0.8x, 0 row diffs; and on 20 fast completers
        // -2.3% (~50ms total), 0 at >=1.25x slower. Safe and net-positive, but it
        // changes the budget on every small-`n` ontology, and this repo's record has a
        // 12-ontology benchmark hiding four ok->DNF regressions.
        // Experimental: skip the wedge search of classes with a proven row.
        (
            "RUSTDL_SKIP_PROVEN_SEARCHES",
            owl_dl_reasoner::skip_proven_searches_enabled as fn() -> bool,
            false,
        ),
        // One checked model in place of the wedge searches.
        (
            "RUSTDL_SHARED_MODEL",
            owl_dl_reasoner::shared_model_enabled,
            true,
        ),
        // Leave out existentials that nothing reads.
        (
            "RUSTDL_UNREAD_ROLES",
            owl_dl_reasoner::unread_roles_enabled,
            true,
        ),
        (
            "RUSTDL_LABEL_CACHE_PROBE",
            owl_dl_reasoner::label_cache_probe_enabled,
            false,
        ),
        // ── owl-dl-reasoner ──────────────────────────────────────────────
        (
            "RUSTDL_ABOX_CHECK",
            owl_dl_reasoner::abox_check_enabled,
            true,
        ),
        (
            "RUSTDL_ABOX_SATURATION",
            owl_dl_reasoner::abox_saturation_enabled,
            true,
        ),
        (
            "RUSTDL_ANYWHERE_BLOCKING",
            owl_dl_reasoner::anywhere_blocking_enabled,
            false,
        ),
        (
            "RUSTDL_CLASSIFY_CONSISTENCY_PROBE",
            owl_dl_reasoner::classify_consistency_probe_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_TBOX_FRAGMENT",
            owl_dl_reasoner::classify_tbox_fragment_enabled,
            true,
        ),
        (
            "RUSTDL_CLASSIFY_TBOX_ONLY",
            owl_dl_reasoner::classify_tbox_only_enabled,
            true,
        ),
        (
            "RUSTDL_QUERY_TBOX_ONLY",
            owl_dl_reasoner::query_tbox_only_enabled,
            true,
        ),
        (
            "RUSTDL_QUERY_LAZY_CONSISTENCY",
            owl_dl_reasoner::lazy_query_consistency_enabled,
            true,
        ),
        // #428: the named class queries' inconsistency guard and lazy check.
        (
            "RUSTDL_CLASS_QUERY_GUARD",
            owl_dl_reasoner::class_query_guard_enabled,
            true,
        ),
        // #369: the main-tableau tail found no inconsistency in 82 runs on the ORE
        // pool and took about 90% of the check's wall time; an undetermined verdict
        // is reported as `consistency_undetermined` instead.
        (
            "RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL",
            owl_dl_reasoner::lazy_query_consistency_tail_enabled,
            false,
        ),
        // #457 (A″): with no individual the wedge has no seed, so the prepared
        // route runs the bounded tail by default; the light route never does.
        (
            "RUSTDL_QUERY_NO_SEED_TAIL",
            owl_dl_reasoner::query_no_seed_tail_enabled,
            true,
        ),
        (
            "RUSTDL_COUNTING_PAIR_VERIFY",
            owl_dl_reasoner::counting_pair_verify_enabled,
            true,
        ),
        (
            "RUSTDL_COMPLEX_QUALIFIER_VERIFY",
            owl_dl_reasoner::complex_qualifier_verify_enabled,
            true,
        ),
        (
            "RUSTDL_HORN_SHORTCIRCUIT",
            owl_dl_reasoner::horn_shortcircuit_enabled,
            true,
        ),
        (
            "RUSTDL_HYPER_DOUBLE_BLOCK",
            owl_dl_reasoner::hyper_double_block_enabled,
            true,
        ),
        (
            "RUSTDL_MRV_ORDERING",
            owl_dl_reasoner::hyper_mrv_ordering_enabled,
            true,
        ),
        (
            "RUSTDL_PRECISE_CARD_DEPS",
            owl_dl_reasoner::hyper_precise_card_deps_enabled,
            true,
        ),
        (
            "RUSTDL_SAT_LOOKAHEAD",
            owl_dl_reasoner::hyper_sat_lookahead_enabled,
            false,
        ),
        (
            "RUSTDL_SAT_SEED",
            owl_dl_reasoner::hyper_sat_seed_enabled,
            true,
        ),
        (
            "RUSTDL_SHADOW_DEP_PROBE",
            owl_dl_reasoner::hyper_shadow_dep_probe_enabled,
            false,
        ),
        (
            "RUSTDL_HYPERTABLEAU_TRUST_SAT",
            owl_dl_reasoner::hyper_trust_sat_enabled,
            true,
        ),
        (
            "RUSTDL_HYPERTABLEAU",
            owl_dl_reasoner::hyper_wedge_enabled,
            true,
        ),
        (
            "RUSTDL_LABEL_HEURISTIC",
            owl_dl_reasoner::label_heuristic_enabled,
            true,
        ),
        (
            "RUSTDL_LAZY_ABOX_SATURATION",
            owl_dl_reasoner::lazy_abox_saturation_enabled,
            false,
        ),
        // Flipped ON 2026-08-17 once `prep_bounding_active` removed the
        // blown-budget pathology; see that flag's doc comment.
        (
            "RUSTDL_PREP_DEADLINE",
            owl_dl_reasoner::prep_deadline_enabled,
            true,
        ),
        (
            "RUSTDL_HARD_GLOBAL_DEADLINE",
            owl_dl_reasoner::hard_global_deadline_enabled,
            false,
        ),
        (
            "RUSTDL_CONVERT_DEADLINE",
            owl_dl_reasoner::convert_deadline_enabled,
            true,
        ),
        (
            "RUSTDL_PARSE_DEADLINE",
            owl_dl_reasoner::parse_deadline_enabled,
            true,
        ),
        // OFF since 2026-06-08 — SOUNDNESS FIX (FP-unsound on non-Horn).
        // A default flip here would re-introduce false subsumptions.
        (
            "RUSTDL_SNAPSHOT_CAPTURE",
            owl_dl_reasoner::snapshot_capture_enabled,
            false,
        ),
        (
            "RUSTDL_SNAPSHOT_LAZY",
            owl_dl_reasoner::snapshot_lazy_enabled,
            true,
        ),
        (
            "RUSTDL_UNSAT_VIA_LABELS",
            owl_dl_reasoner::unsat_via_labels_enabled,
            true,
        ),
        (
            "RUSTDL_WEDGE_CONSISTENCY",
            owl_dl_reasoner::wedge_consistency_enabled,
            true,
        ),
        // #661: a consistency-wedge `Sat` whose graph holds a non-equality block is not
        // trusted; consistency is decided on the main tableau. `=0` reverts.
        (
            "RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS",
            owl_dl_reasoner::wedge_consistency_verify_blocks_enabled,
            true,
        ),
        // #532/#535: the consistency wedge's input carries negative object property
        // assertions (`{a} ⊑ ∀r.¬{b}`) and every inverse-functional `≤1` GCI that
        // conversion's classify-cost gate left out. Each is the meaning of a stated
        // axiom; `=0` reverts.
        (
            "RUSTDL_WEDGE_ABOX_COVERAGE",
            owl_dl_reasoner::wedge_abox_coverage_enabled,
            true,
        ),
        // #564: the classify wedge gets every inverse-functional `≤1` GCI that
        // conversion's classify-cost gate left out (its `Sat` was trusted over a
        // weaker KB). Reach: 78 of the 109 IF-bearing ORE ontologies; no cost on the
        // three SIO ontologies the conversion gate exists for. `=0` reverts.
        (
            "RUSTDL_CLASSIFY_WEDGE_IF_BOUND",
            owl_dl_reasoner::classify_wedge_if_bound_enabled,
            true,
        ),
        // #564: with the consistency wedge off, classify's pre-check runs the main
        // tableau's consistency check, as `rustdl consistent` does. `=0` reverts.
        (
            "RUSTDL_CLASSIFY_MAIN_CONSISTENCY_FALLBACK",
            owl_dl_reasoner::classify_main_consistency_fallback_enabled,
            true,
        ),
        // #571: a `Stalled` consistency wedge hands the rest of its deadline to the
        // main tableau instead of leaving `consistency_undetermined`. `=0` reverts.
        (
            "RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK",
            owl_dl_reasoner::classify_stalled_wedge_fallback_enabled,
            true,
        ),
        // #535: a `≤0` bound on a reflexive role gets its (entailed) self-loop
        // without waiting for an `R`-edge. `=0` reverts.
        (
            "RUSTDL_REFLEXIVE_MAX_ZERO_LOOP",
            owl_dl_core::clause::reflexive_max_zero_loop_enabled,
            true,
        ),
        // #554: a compound `≤n R.C` qualifier `Q` gets `C ⊑ Q` (Horn clauses, or a
        // choose rule anchored on the bound), not `Q ⊑ C`. `=0` reverts.
        (
            "RUSTDL_MAX_QUALIFIER_COVER",
            owl_dl_core::clause::max_qualifier_fix_enabled,
            true,
        ),
        // #600: a complex `DisjointClasses` / `DisjointUnion` member, and a
        // `DisjointUnion` covering with one, go through the GCI path instead of being
        // deferred. ON since #613, whose two-tier run guards the fallback's cost.
        (
            "RUSTDL_CLAUSIFY_COMPLEX_DISJOINT",
            owl_dl_core::clause::complex_disjoint_clausify_enabled,
            true,
        ),
        (
            "RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY",
            owl_dl_reasoner::consistency_data_counting_verify_enabled,
            true,
        ),
        // #767. The same switch controls routing and the per-node scan.
        (
            "RUSTDL_INTEGER_ENUM_CLASH",
            owl_dl_datatypes::integer_enum_clash_enabled,
            true,
        ),
        // #722 stage 3b: string-language keys enter the tableau's datatype check.
        (
            "RUSTDL_STRING_LANG_COUNT",
            owl_dl_reasoner::string_lang_count_enabled,
            true,
        ),
        // #730: classify's saturation fast path runs #344's check on a trusted wedge
        // `Sat` when the ontology counts data values.
        (
            "RUSTDL_CLASSIFY_FAST_PATH_DATA_VERIFY",
            owl_dl_reasoner::classify_fast_path_data_verify_enabled,
            true,
        ),
        // #732: `property-hierarchy` decides the KB's consistency past the cheap guard.
        // #739: renamed (the old name is an alias) and extended to the property
        // disjointness and materialization surfaces.
        (
            "RUSTDL_PROPERTY_CONSISTENCY",
            owl_dl_reasoner::property_consistency_enabled,
            true,
        ),
        (
            "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY",
            owl_dl_reasoner::property_hierarchy_consistency_enabled,
            true,
        ),
    ]
}

/// Every public boolean flag has the default this table records.
///
/// One test rather than N so the failure message lists **all** drifted flags at
/// once — a default flip usually comes in groups, and fixing them one
/// test-run at a time is slow.
#[test]
fn public_bool_flag_defaults_are_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut drift = Vec::new();
    for (key, accessor, want) in expected() {
        let _g = EnvGuard::unset(key);
        let got = accessor();
        if got != want {
            drift.push(format!(
                "  {key}: expected default {want}, got {got}  (flip the code back, or \
                 update this table in the same commit)"
            ));
        }
    }
    assert!(
        drift.is_empty(),
        "{} public flag default(s) drifted from the pinned table:\n{}",
        drift.len(),
        drift.join("\n")
    );
}

/// The two flags whose default is a SOUNDNESS decision, asserted separately so a
/// failure names the risk rather than appearing as one row in a list of 29.
///
/// `RUSTDL_SNAPSHOT_CAPTURE` was default-ON until 2026-06-08 and emitted spurious
/// subsumptions on disjunctive ontologies (ORE surfaced 30+ FPs each on
/// `ore_ont_13723` and others, silently, with no incompleteness signal). Turning it
/// back on by default would re-introduce that.
#[test]
fn soundness_critical_defaults_stay_off() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = EnvGuard::unset("RUSTDL_SNAPSHOT_CAPTURE");
    assert!(
        !owl_dl_reasoner::snapshot_capture_enabled(),
        "RUSTDL_SNAPSHOT_CAPTURE must stay OFF by default: it is FP-UNSOUND on the \
         non-Horn fragment (replay trusts ONE satisfying model, and its BackPropRisk \
         gate does not exclude disjunction). Flipping this on ships false subsumptions."
    );
}

/// An explicit `=0` must disable a default-ON flag, and `=1` must enable a
/// default-OFF one. Guards the *other* half of the contract: a flag whose default
/// is right but which ignores its override is equally broken, and the two idioms
/// in use (`is_none_or` / `is_some_and`) are easy to transpose.
#[test]
fn overrides_are_honoured_in_both_directions() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    #[allow(unsafe_code)]
    fn with(key: &str, val: &str, f: impl Fn() -> bool) -> bool {
        let prior = std::env::var_os(key);
        // SAFETY: the caller holds ENV_MUTEX.
        unsafe { std::env::set_var(key, val) };
        let got = f();
        unsafe {
            match prior {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        got
    }
    assert!(
        !with(
            "RUSTDL_LABEL_HEURISTIC",
            "0",
            owl_dl_reasoner::label_heuristic_enabled
        ),
        "`=0` must disable a default-ON flag"
    );
    assert!(
        with(
            "RUSTDL_ANYWHERE_BLOCKING",
            "1",
            owl_dl_reasoner::anywhere_blocking_enabled
        ),
        "`=1` must enable a default-OFF flag"
    );
}

/// #401: `RUSTDL_QUERY_SEEDED_FIRST_MS`, numeric, pinned here at rustdl-manager's
/// request although numeric knobs are otherwise out of this file's scope (see
/// the module doc): unset is the default, `0` disables the seeded-first attempt,
/// a number is honoured, and garbage falls back to the default.
#[test]
fn query_seeded_first_ms_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_QUERY_SEEDED_FIRST_MS";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_reasoner::QUERY_SEEDED_FIRST_DEFAULT_MS, 3_000);
    assert_eq!(owl_dl_reasoner::query_seeded_first_ms(), 3_000, "unset");
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_reasoner::query_seeded_first_ms()
    };
    assert_eq!(with("0"), 0, "`0` goes straight to the consistency step");
    assert_eq!(with("250"), 250);
    assert_eq!(with("soon"), 3_000, "unparsable falls back to the default");
}

/// #661: `RUSTDL_WEDGE_BLOCK_VERIFY_MS`, the main tableau's budget for a consistency-wedge
/// `Sat` whose graph held a non-equality block. Unset is 2,000 ms: every known case it
/// decides takes at most 0.54 s, and a give-up keeps the wedge's trusted answer, so a
/// shorter budget fails to verify but loses nothing. `0` skips the run; garbage falls back.
#[test]
fn wedge_block_verify_ms_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_WEDGE_BLOCK_VERIFY_MS";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_reasoner::WEDGE_BLOCK_VERIFY_DEFAULT_MS, 2_000);
    assert_eq!(owl_dl_reasoner::wedge_block_verify_ms(), 2_000, "unset");
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_reasoner::wedge_block_verify_ms()
    };
    assert_eq!(with("0"), 0, "`0` skips the main-tableau run");
    assert_eq!(with("500"), 500);
    assert_eq!(with("soon"), 2_000, "unparsable falls back to the default");
}

/// #712: `RUSTDL_UNENCODED_CHAIN_STRICT_MS`, the strict run's budget in a main-tableau query
/// with unencoded role chains. Unset is 2,000 ms: the answer is main's wherever the strict
/// run decides within it, and `ro`'s queries (which it never decides) cost about this plus
/// 0.3 s. `0` skips the strict run (the rerun's rule only); garbage falls back.
#[test]
fn unencoded_chain_strict_ms_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_UNENCODED_CHAIN_STRICT_MS";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_reasoner::UNENCODED_CHAIN_STRICT_DEFAULT_MS, 2_000);
    assert_eq!(owl_dl_reasoner::unencoded_chain_strict_ms(), 2_000, "unset");
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_reasoner::unencoded_chain_strict_ms()
    };
    assert_eq!(with("0"), 0, "`0` skips the strict run");
    assert_eq!(with("500"), 500);
    assert_eq!(with("soon"), 2_000, "unparsable falls back to the default");
}

/// `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES`, the most `ABox` batches the #182 component
/// retry runs on. Unset is 32: the #182 ECO+GENEPIO merge (6 batches) keeps its answer, and
/// the cap replaced a wall-clock gate that ran the retry on `ore_ont_5548` on some runs and
/// not others. A number is honoured (`0` skips every retry), and garbage falls back.
#[test]
fn consistency_component_max_batches_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES";
    let _restore = EnvGuard::unset(key);
    assert_eq!(
        owl_dl_reasoner::CONSISTENCY_COMPONENT_MAX_BATCHES_DEFAULT,
        32
    );
    assert_eq!(
        owl_dl_reasoner::consistency_component_max_batches(),
        32,
        "unset"
    );
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_reasoner::consistency_component_max_batches()
    };
    assert_eq!(with("0"), 0, "`0` skips every retry");
    assert_eq!(with("100"), 100);
    assert_eq!(with("many"), 32, "unparsable falls back to the default");
}

/// #699: `RUSTDL_MAX_NESTING`, the deepest class expression conversion accepts. Unset is
/// 30,000: main's CLI (after #706, 8 MiB stack) answered up to 30,000 levels and overflowed at
/// 32,000 on a mixed `¬∀¬`/`⊔`/`⊓` chain and at 34,000 on an `∃` chain, so a lower default
/// would turn answers into errors (defaults favour completeness). A number is honoured, and
/// garbage falls back to the default.
#[test]
fn max_nesting_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_MAX_NESTING";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_core::nesting::DEFAULT_MAX_NESTING, 30_000);
    assert_eq!(owl_dl_core::nesting::max_nesting(), 30_000, "unset");
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_core::nesting::max_nesting()
    };
    assert_eq!(with("100"), 100);
    assert_eq!(with("20000"), 20_000);
    assert_eq!(with("deep"), 30_000, "unparsable falls back to the default");
}

/// #510 (2b): `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS`, numeric, pinned like #401's budget:
/// unset is the default (on), `0` turns the single instance query's deep retry off, a
/// number is honoured, and garbage falls back to the default.
#[test]
fn instance_depth_fallback_ms_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_INSTANCE_DEPTH_FALLBACK_MS";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_reasoner::INSTANCE_DEPTH_FALLBACK_DEFAULT_MS, 60_000);
    assert_eq!(
        owl_dl_reasoner::instance_depth_fallback_ms(),
        60_000,
        "unset: on"
    );
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_reasoner::instance_depth_fallback_ms()
    };
    assert_eq!(with("0"), 0, "`0` turns the retry off");
    assert_eq!(with("2500"), 2_500);
    assert_eq!(
        with("later"),
        60_000,
        "unparsable falls back to the default"
    );
}

/// #369: the lazy consistency check's two wedge budgets, numeric, pinned at
/// rustdl-manager's request. #419's surfaces (`instance`, `instances`,
/// `instances-expr`, `individuals`) use #401's `RUSTDL_CONSISTENCY_FALLBACK_MS`
/// (10 000; it cost them no answer); the follow-up's surfaces (`sat-expr`,
/// `subclass-expr`, `materialize_*`, `property-values`, the property disjointness
/// queries) use `RUSTDL_QUERY_LAZY_CONSISTENCY_MS` (2000; at 12 s they lost 7
/// answers to a 30 s cap). Unset is the default, a number is honoured, and
/// garbage falls back to the default. `0` reads as `0`: for
/// `RUSTDL_QUERY_LAZY_CONSISTENCY_MS` that means unbounded, while for
/// `RUSTDL_CONSISTENCY_FALLBACK_MS` it is a deadline already passed (the
/// "starve the budget" idiom of `consistency_give_up.rs`). #457 adds
/// `RUSTDL_QUERY_WEDGE_MS` (3000; `0` = unbounded), the named subsumption
/// query's H4 wedge budget.
#[test]
fn lazy_consistency_budgets_are_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (key, default, read) in [
        (
            "RUSTDL_CONSISTENCY_FALLBACK_MS",
            10_000,
            owl_dl_reasoner::consistency_fallback_ms as fn() -> u64,
        ),
        (
            "RUSTDL_QUERY_LAZY_CONSISTENCY_MS",
            2_000,
            owl_dl_reasoner::lazy_query_consistency_ms,
        ),
        // The second try of classify's pre-check, in percent of the time taken.
        (
            "RUSTDL_CLASSIFY_INCONSISTENCY_RETRY",
            50,
            owl_dl_reasoner::classify_inconsistency_retry_percent,
        ),
        // #457: the named subsumption query's H4 wedge; `0` = unbounded.
        (
            "RUSTDL_QUERY_WEDGE_MS",
            3_000,
            owl_dl_reasoner::query_wedge_ms,
        ),
    ] {
        let _restore = EnvGuard::unset(key);
        assert_eq!(read(), default, "{key} unset");
        #[allow(unsafe_code)]
        let with = |v: &str| {
            // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
            unsafe { std::env::set_var(key, v) };
            read()
        };
        assert_eq!(with("0"), 0, "{key}=0");
        assert_eq!(with("250"), 250, "{key}=250");
        assert_eq!(with("soon"), default, "{key} unparsable");
    }
}

/// #671: the non-simple automaton caps. Per role 128 states (PR 3; 64 in PR 1), 4,096 in
/// total; garbage falls back to the default. PR 3 chose 128 by the live cost on the files 64
/// capped, so a change edits this row. PR 3 also adds the cap on the axioms the encoding adds
/// (250,000; Fable's review of #679, F2).
#[test]
fn nonsimple_state_caps_are_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (key, default, read) in [
        (
            "RUSTDL_NONSIMPLE_MAX_ROLE_STATES",
            128,
            owl_dl_core::nonsimple::max_role_states as fn() -> usize,
        ),
        (
            "RUSTDL_NONSIMPLE_MAX_STATES",
            4_096,
            owl_dl_core::nonsimple::max_total_states,
        ),
        (
            "RUSTDL_NONSIMPLE_MAX_AXIOMS",
            250_000,
            owl_dl_core::nonsimple::max_added_axioms,
        ),
    ] {
        let _restore = EnvGuard::unset(key);
        assert_eq!(read(), default, "{key} unset");
        #[allow(unsafe_code)]
        let with = |v: &str| {
            // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
            unsafe { std::env::set_var(key, v) };
            read()
        };
        assert_eq!(with("512"), 512, "{key}=512");
        assert_eq!(with("many"), default, "{key} unparsable");
    }
}

/// Coded `DKey` disjointness (`ore_ont_4572` / `ore_ont_8445` OOM): families of at least 64 distinct
/// single values in one merge component are seeded through a binary code, and a
/// 16,000,000-candidate backstop skips (and records in `dropped`) any component past it.
/// `0` codes every family; garbage falls back to the default.
#[test]
fn dkey_disjoint_code_min_and_pair_cap_are_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    {
        let key = "RUSTDL_DKEY_DISJOINT_CODE_MIN";
        let read = owl_dl_core::convert::dkey_disjoint_code_min;
        let _restore = EnvGuard::unset(key);
        assert_eq!(read(), 64, "{key} unset");
        #[allow(unsafe_code)]
        let with = |v: &str| {
            // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
            unsafe { std::env::set_var(key, v) };
            read()
        };
        assert_eq!(with("0"), 0, "{key}=0");
        assert_eq!(with("many"), 64, "{key} unparsable");
    }
    {
        let key = "RUSTDL_DKEY_DISJOINT_PAIR_CAP";
        let read = owl_dl_core::convert::dkey_disjoint_pair_cap;
        let _restore = EnvGuard::unset(key);
        assert_eq!(read(), 16_000_000, "{key} unset");
        #[allow(unsafe_code)]
        let with = |v: &str| {
            // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
            unsafe { std::env::set_var(key, v) };
            read()
        };
        assert_eq!(with("10"), 10, "{key}=10");
        assert_eq!(with("many"), 16_000_000, "{key} unparsable");
    }
    {
        let key = "RUSTDL_STRING_LANG_WORK";
        let read = owl_dl_core::string_lang::string_lang_work;
        let _restore = EnvGuard::unset(key);
        assert_eq!(read(), 50_000_000, "{key} unset");
        #[allow(unsafe_code)]
        let with = |v: &str| {
            // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
            unsafe { std::env::set_var(key, v) };
            read()
        };
        assert_eq!(with("10"), 10, "{key}=10");
        assert_eq!(with("many"), 50_000_000, "{key} unparsable");
    }
}

/// #722 stage 2b: `RUSTDL_STRING_LANG_KEYS=0` is the revert for the derived string types too.
/// With keys on, `" a"` is no token, so asserting it under a token range is inconsistent;
/// with `=0`, the range is weakened to `xsd:string` as before stage 2b (a miss, signalled in
/// `dropped`), and the ontology is consistent.
#[test]
fn string_lang_keys_off_reverts_the_derived_types() {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let src = "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://e/o>\nDeclaration(DataProperty(:p)) \
               Declaration(NamedIndividual(:x))\nDataPropertyRange(:p xsd:token)\n\
               DataPropertyAssertion(:p :x \" a\")\n)\n";
    let consistent = || {
        let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .expect("parse ofn");
        owl_dl_reasoner::is_consistent(&onto).expect("consistency")
    };
    {
        let _g = EnvGuard::unset("RUSTDL_STRING_LANG_KEYS");
        assert!(!consistent(), "keys on: \" a\" is no token");
    }
    let prior = std::env::var_os("RUSTDL_STRING_LANG_KEYS");
    #[allow(unsafe_code)]
    // SAFETY: ENV_MUTEX is held.
    unsafe {
        std::env::set_var("RUSTDL_STRING_LANG_KEYS", "0");
    }
    let off = consistent();
    #[allow(unsafe_code)]
    // SAFETY: ENV_MUTEX is held.
    unsafe {
        match prior {
            Some(v) => std::env::set_var("RUSTDL_STRING_LANG_KEYS", v),
            None => std::env::remove_var("RUSTDL_STRING_LANG_KEYS"),
        }
    }
    assert!(
        off,
        "keys off: token is weakened to string, as before stage 2b"
    );
}

/// #722 stage 3b: `RUSTDL_STRING_CHECK_WORK`, the work units of one check-time
/// string-language product. Unset is 2,000,000 (work units per product); garbage falls
/// back. A lower value only cuts more products, each counted in `string_check_incomplete`.
#[test]
fn string_check_work_default_is_pinned() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_STRING_CHECK_WORK";
    let _restore = EnvGuard::unset(key);
    assert_eq!(owl_dl_datatypes::STRING_CHECK_WORK_DEFAULT, 2_000_000);
    assert_eq!(owl_dl_datatypes::string_check_work(), 2_000_000, "unset");
    #[allow(unsafe_code)]
    let with = |v: &str| {
        // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
        unsafe { std::env::set_var(key, v) };
        owl_dl_datatypes::string_check_work()
    };
    assert_eq!(with("10"), 10);
    assert_eq!(
        with("lots"),
        2_000_000,
        "unparsable falls back to the default"
    );
}

/// #722 stage 3b review (F4): `RUSTDL_STRING_LANG_COUNT=0` reverts the per-node string
/// conjunction check too, `Set`-only keys included. `g363d-case-00175` (`a0 : ∃m.{"a","b"}`
/// with both values negated: inconsistent, the oracle's answer) is decided only by that
/// check; with the flag off it reads consistent, as on main before stage 3b.
#[test]
fn string_lang_count_off_reverts_the_per_node_check() {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_STRING_LANG_COUNT";
    let _restore = EnvGuard::unset(key);
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/soundness-net/cases/g363d-case-00175.ofn"
    );
    let src = std::fs::read(path).expect("read 00175");
    let onto: SetOntology<RcStr> = read_ofn(
        &mut std::io::Cursor::new(src),
        ParserConfiguration::default(),
    )
    .expect("parse")
    .0;
    assert!(
        !owl_dl_reasoner::is_consistent(&onto).expect("consistent"),
        "default: the per-node check refutes it"
    );
    #[allow(unsafe_code)]
    // SAFETY: ENV_MUTEX is held; `_restore` puts the prior value back.
    unsafe {
        std::env::set_var(key, "0");
    }
    assert!(
        owl_dl_reasoner::is_consistent(&onto).expect("consistent"),
        "=0: as on main, the per-node check is off"
    );
}
