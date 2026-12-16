//! Per-rule call counters for the tableau engine.
//!
//! Behind the `counters` Cargo feature. Each `apply_*` rule and key
//! mutator (`add_label_with_deps`, `add_edge_with_deps`,
//! `is_blocked`) bumps its slot; on `TableauContext::drop` the totals
//! are dumped to stderr when the `RUSTDL_COUNTERS=1` environment
//! variable is set.
//!
//! Intended use: identify the call-count histogram of a workload that
//! does not finish (e.g. `pizza.ofn`). Pairs with the pprof
//! flamegraphs in `docs/flamegraphs/` — the flamegraph names the hot
//! frames, the counters say how often they fire.
//!
//! Off-feature builds carry zero overhead — the field is omitted
//! from `TableauContext` and every `bump_*` call site is a no-op.

use std::cell::Cell;

/// Lightweight per-context counter bag. All counters are `Cell<u64>`
/// to allow bumping from `&self` callers (`is_blocked`).
#[derive(Debug, Default)]
pub(crate) struct RuleCounters {
    pub(crate) apply_and: Cell<u64>,
    pub(crate) apply_forall: Cell<u64>,
    pub(crate) apply_concept_rules: Cell<u64>,
    pub(crate) apply_nominal_rules: Cell<u64>,
    pub(crate) apply_role_rules: Cell<u64>,
    pub(crate) apply_residual_gcis: Cell<u64>,
    pub(crate) apply_exists: Cell<u64>,
    pub(crate) apply_min: Cell<u64>,
    pub(crate) apply_max: Cell<u64>,
    pub(crate) apply_nominal_assignment: Cell<u64>,
    pub(crate) apply_role_chains: Cell<u64>,
    pub(crate) apply_role_chains_body_iters: Cell<u64>,
    /// #671 PR 4: chain edges not materialised (an endpoint is not a nominal node).
    pub(crate) chain_edges_suppressed_in_tree: Cell<u64>,
    /// #671 PR 4: contexts with a late unencoded `∀`/`≤` over a non-simple role.
    pub(crate) late_unencoded_forall: Cell<u64>,
    pub(crate) apply_self_restriction: Cell<u64>,
    pub(crate) apply_role_axioms: Cell<u64>,

    pub(crate) add_label_calls: Cell<u64>,
    pub(crate) add_label_inserted: Cell<u64>,
    pub(crate) add_edge_calls: Cell<u64>,

    pub(crate) is_blocked_calls: Cell<u64>,
    /// Issue #76: candidate `≤n` merge pairs rejected by the trial merge
    /// because the survivor clashed immediately. Non-zero means the old
    /// first-pair behaviour would have committed to a contradictory merge.
    pub(crate) max_trial_merge_rejects: Cell<u64>,
    /// #370 vacuity counters: how often P7 (`apply_max`'s distinct fallback)
    /// and P4 (merge-frame exhaustion) used exact deps, and how often those
    /// came out strictly narrower than every active decision.
    pub(crate) merge_exact_p7: Cell<u64>,
    pub(crate) merge_exact_p7_narrower: Cell<u64>,
    pub(crate) merge_exact_p4: Cell<u64>,
    pub(crate) merge_exact_p4_narrower: Cell<u64>,
    pub(crate) is_blocked_true: Cell<u64>,
    /// #664 (Fable's reviews of #672): a nominal's `∃`/`≥` skipped a blocked neighbour
    /// as its witness (`blocked_witness`, the safe-neighbour condition).
    pub(crate) unsafe_nominal_witness_skips: Cell<u64>,
    /// #473: `apply_exists` / `apply_min` waits on an open nominal disjunction.
    pub(crate) nominal_disjunction_waits: Cell<u64>,
    /// #474: nominal-assignment merges, and how many of them pruned a subtree first.
    pub(crate) nominal_merges: Cell<u64>,
    pub(crate) nominal_merge_prunes: Cell<u64>,
    /// #485: `¬C` labels `apply_forall` added from a `≤0 R.C`.
    pub(crate) max_zero_forall: Cell<u64>,
    /// #490 lever B1: `concrete_domain_clash` calls skipped by the data-demand
    /// pre-filter, and calls that ran the full check.
    pub(crate) cd_clash_skipped: Cell<u64>,
    pub(crate) cd_clash_full: Cell<u64>,
    /// #722: data checks re-run with an unqualified `≤n r` as a limit, and the
    /// ones the limit made unsatisfiable (counted under `=report` too).
    pub(crate) cd_top_limit_checks: Cell<u64>,
    pub(crate) cd_top_limit_unsat: Cell<u64>,
    /// #722 stage 3b: per-node string conjunction checks run, and the clashes they
    /// found; string-bucket `card_sat` clashes with a language key in the bucket.
    pub(crate) str_node_checks: Cell<u64>,
    pub(crate) str_node_clash: Cell<u64>,
    pub(crate) str_lang_card_unsat: Cell<u64>,
    /// #742: concrete-domain checks that copied an integer demand to the decimal bucket or
    /// a whole decimal demand to the integer bucket, and those whose clash the copies made
    /// (re-run without them: no clash). The re-run doubles the other counters of that check.
    pub(crate) cd_int_dec_copies: Cell<u64>,
    pub(crate) cd_int_dec_decisive: Cell<u64>,
    /// Set by a check that pushed a copy; read and cleared by `concrete_domain_clash`.
    pub(crate) int_dec_pushed: Cell<bool>,
    /// Set while re-running a check without the copies.
    pub(crate) int_dec_suppress: Cell<bool>,
    /// #490 lever B2: `nominal_max_overfull` calls; `≤` labels skipped because
    /// `v` is not a candidate; over-full answers found before the full count.
    pub(crate) nmo_calls: Cell<u64>,
    pub(crate) nmo_label_skipped_v: Cell<u64>,
    pub(crate) nmo_early_exit: Cell<u64>,
    /// #490 lever B4 (counted only): `apply_min`'s over-full check, and how many
    /// of those ran on a node with no object `≥` label to apply.
    pub(crate) apply_min_overfull_check: Cell<u64>,
    pub(crate) apply_min_overfull_check_no_min: Cell<u64>,
    pub(crate) is_blocked_prefilter_rejects: Cell<u64>,
    pub(crate) is_blocked_subset_scans: Cell<u64>,

    /// Phase 3: `needs_deferred_or`'s bloom prefilter rejected the call
    /// (the deferred OR's concept or any of its disjuncts couldn't be
    /// in the label set per the bloom). Each reject skips the
    /// `binary_search` + per-disjunct iteration. See
    /// `docs/phase3-fix-target.md`.
    pub(crate) needs_deferred_or_bloom_rejects: Cell<u64>,

    /// Phase 3b: each call to `are_declared_inverses` that consulted
    /// the O(1) `hashbrown::HashSet` (i.e. `inverse_pairs_set` was
    /// non-empty). Bumped regardless of whether the pair was found, so
    /// it counts "fast-path consultations." Used by the Phase 3b
    /// structural canary to confirm the new lookup path is actually
    /// wired in. See `docs/phase3b-fix-target.md`.
    pub(crate) inverse_pair_fast_hits: Cell<u64>,

    /// Phase 3d: each time `apply_deferred_concept_or_rules`'s indexed
    /// branch encounters a trigger with no entry in
    /// `concept_rules_by_trigger` and skips with `continue` (instead of
    /// the legacy per-trigger linear scan over `&tbox.concept_rules`).
    /// Each bump represents an O(R) scan saved on a finalized `TBox`.
    /// See `docs/phase3d-fix-target.md`.
    pub(crate) apply_deferred_concept_or_skip_missing_trigger: Cell<u64>,
}

/// Increment by 1. Internal helper; macro callers go through the
/// `bump!` macro instead of touching this directly.
#[inline]
pub(crate) fn inc(c: &Cell<u64>) {
    c.set(c.get().wrapping_add(1));
}

/// Add `n` (used for batch counters like body-loop iterations).
/// Kept available for callers that want to count by something other
/// than 1; currently no in-tree callsite. Allow `dead_code` so adding
/// counters elsewhere doesn't require a separate cleanup pass.
#[allow(dead_code)]
#[inline]
pub(crate) fn add(c: &Cell<u64>, n: u64) {
    c.set(c.get().wrapping_add(n));
}

impl RuleCounters {
    /// Dump non-zero counters to stderr. Called from
    /// `TableauContext::drop` when `RUSTDL_COUNTERS=1`. Format:
    /// one counter per line, `name=value`. Each tableau context dumps
    /// independently — parallel classify will interleave multiple
    /// blocks, one per worker thread. Use `>2 counters.log` and grep
    /// in the analysis script.
    pub(crate) fn dump(&self, label: &str) {
        let entries: &[(&str, u64)] = &[
            ("apply_and", self.apply_and.get()),
            ("apply_forall", self.apply_forall.get()),
            ("apply_concept_rules", self.apply_concept_rules.get()),
            ("apply_nominal_rules", self.apply_nominal_rules.get()),
            ("apply_role_rules", self.apply_role_rules.get()),
            ("apply_residual_gcis", self.apply_residual_gcis.get()),
            ("apply_exists", self.apply_exists.get()),
            ("apply_min", self.apply_min.get()),
            ("apply_max", self.apply_max.get()),
            (
                "apply_nominal_assignment",
                self.apply_nominal_assignment.get(),
            ),
            ("apply_role_chains", self.apply_role_chains.get()),
            (
                "apply_role_chains_body_iters",
                self.apply_role_chains_body_iters.get(),
            ),
            (
                "chain_edges_suppressed_in_tree",
                self.chain_edges_suppressed_in_tree.get(),
            ),
            ("late_unencoded_forall", self.late_unencoded_forall.get()),
            ("apply_self_restriction", self.apply_self_restriction.get()),
            ("apply_role_axioms", self.apply_role_axioms.get()),
            ("add_label_calls", self.add_label_calls.get()),
            ("add_label_inserted", self.add_label_inserted.get()),
            ("add_edge_calls", self.add_edge_calls.get()),
            ("is_blocked_calls", self.is_blocked_calls.get()),
            (
                "max_trial_merge_rejects",
                self.max_trial_merge_rejects.get(),
            ),
            ("merge_exact_p7", self.merge_exact_p7.get()),
            (
                "merge_exact_p7_narrower",
                self.merge_exact_p7_narrower.get(),
            ),
            ("merge_exact_p4", self.merge_exact_p4.get()),
            (
                "merge_exact_p4_narrower",
                self.merge_exact_p4_narrower.get(),
            ),
            ("is_blocked_true", self.is_blocked_true.get()),
            (
                "unsafe_nominal_witness_skips",
                self.unsafe_nominal_witness_skips.get(),
            ),
            (
                "nominal_disjunction_waits",
                self.nominal_disjunction_waits.get(),
            ),
            ("nominal_merges", self.nominal_merges.get()),
            ("nominal_merge_prunes", self.nominal_merge_prunes.get()),
            ("max_zero_forall", self.max_zero_forall.get()),
            ("cd_clash_skipped", self.cd_clash_skipped.get()),
            ("cd_clash_full", self.cd_clash_full.get()),
            ("cd_top_limit_checks", self.cd_top_limit_checks.get()),
            ("cd_top_limit_unsat", self.cd_top_limit_unsat.get()),
            ("str_node_checks", self.str_node_checks.get()),
            ("str_node_clash", self.str_node_clash.get()),
            ("str_lang_card_unsat", self.str_lang_card_unsat.get()),
            ("cd_int_dec_copies", self.cd_int_dec_copies.get()),
            ("cd_int_dec_decisive", self.cd_int_dec_decisive.get()),
            ("nmo_calls", self.nmo_calls.get()),
            ("nmo_label_skipped_v", self.nmo_label_skipped_v.get()),
            ("nmo_early_exit", self.nmo_early_exit.get()),
            (
                "apply_min_overfull_check",
                self.apply_min_overfull_check.get(),
            ),
            (
                "apply_min_overfull_check_no_min",
                self.apply_min_overfull_check_no_min.get(),
            ),
            (
                "is_blocked_prefilter_rejects",
                self.is_blocked_prefilter_rejects.get(),
            ),
            (
                "is_blocked_subset_scans",
                self.is_blocked_subset_scans.get(),
            ),
            (
                "needs_deferred_or_bloom_rejects",
                self.needs_deferred_or_bloom_rejects.get(),
            ),
            ("inverse_pair_fast_hits", self.inverse_pair_fast_hits.get()),
            (
                "apply_deferred_concept_or_skip_missing_trigger",
                self.apply_deferred_concept_or_skip_missing_trigger.get(),
            ),
        ];
        let total: u64 = entries.iter().map(|(_, v)| *v).sum();
        if total == 0 {
            return;
        }
        eprintln!("# rustdl counters ({label}):");
        for (name, value) in entries {
            if *value > 0 {
                eprintln!("  {name}={value}");
            }
        }
    }
}
