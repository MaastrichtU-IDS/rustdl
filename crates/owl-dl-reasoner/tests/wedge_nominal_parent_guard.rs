//! #675 `RUSTDL_WEDGE_NOMINAL_PARENT_GUARD` (default ON): the consistency and classify
//! wedges' pair blocking refuses a block when either pair's parent (resolved through
//! merges) carries a nominal; a merge keeps the nominal (or the older of two nominal
//! nodes); and a blockable node merged into a nominal-carrying node has its subtree
//! pruned and its `≥` witnesses regenerated.
//!
//! The pair condition compares parents by subset. In `core.ofn` the predecessor of
//! `i3`'s `r0`-witness was blocked by `i3`'s own predecessor (`L(witness) ⊆ L(i3)`), so
//! the blocked copy never fired `∃r2.{i3}`, the witness never merged into `i3`, and an
//! inconsistent ABox read consistent. This is the nominal instance of #661; the
//! general subset case is still open (`nn_parent`, `subset_parent_anon` below).
//!
//! Negatives first: every positive is also asserted MISSED with the flag off. The
//! termination fixtures assert the wedge's own outcome (a trusted `Sat`,
//! `relies_on_trusted_consistency`), not only the verdict, which the bounded tableau
//! fall-through would hide: the guard alone stalled the wedge on each of them.
//!
//! Every expected answer is HermiT's.
//!
//! Run: `cargo test -p owl-dl-reasoner --test wedge_nominal_parent_guard`

#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());
const FLAG: &str = "RUSTDL_WEDGE_NOMINAL_PARENT_GUARD";
/// #661's consistency check: a wedge `Sat` whose graph holds a non-equality block is
/// decided on the main tableau. It also catches most of this file's misses, so the arms
/// that show what the #675 guard does on its own turn it off.
const VERIFY_BLOCKS: &str = "RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS";

/// #754's guard (default on) refuses the same blocks and more, so the arms without the
/// #675 guard turn it off too.
const PARENT_LABELS: &str = "RUSTDL_WEDGE_EQUAL_PARENT_LABELS";

/// #896's check of the wedge's models (default on) finds these wrong graphs too, so the arms
/// without the #675 guard also turn it off.
const DISTRUST: &str = "RUSTDL_WEDGE_DISTRUST_INVALID";

struct SetEnvGuard {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}
impl SetEnvGuard {
    #[allow(unsafe_code)]
    fn set(key: &'static str, value: Option<&str>) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: set_var is unsafe under edition 2024. Serialized via ENV_MUTEX,
        // restored on Drop.
        unsafe {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        Self { key, prior }
    }
}
impl Drop for SetEnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see set.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

fn parse(src: &str) -> SetOntology<RcStr> {
    let (o, _) = read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).unwrap();
    o
}

/// `(consistent, the answer is the consistency wedge's own trusted Sat)`, at the defaults
/// (`on`), or (`!on`) with the guard, #754's guard, #661's block check and #896's check all `=0`: what
/// the wedge answered before any of them.
fn consistency(src: &str, on: bool) -> (bool, bool) {
    consistency_with(src, on, on)
}

/// [`consistency`], with the guard and #661's block check set separately.
fn consistency_with(src: &str, guard: bool, verify_blocks: bool) -> (bool, bool) {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _flag = SetEnvGuard::set(FLAG, if guard { None } else { Some("0") });
    let _labels = SetEnvGuard::set(PARENT_LABELS, if guard { None } else { Some("0") });
    let _models = SetEnvGuard::set(DISTRUST, if guard { None } else { Some("0") });
    let _blocks = SetEnvGuard::set(VERIFY_BLOCKS, if verify_blocks { None } else { Some("0") });
    let (consistent, stats) = owl_dl_reasoner::is_consistent_with_stats(&parse(src)).unwrap();
    (consistent, stats.relies_on_trusted_consistency)
}

/// The local names of classify's unsatisfiable classes.
fn unsat(src: &str, on: bool) -> Vec<String> {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _flag = SetEnvGuard::set(FLAG, if on { None } else { Some("0") });
    let _labels = SetEnvGuard::set(PARENT_LABELS, if on { None } else { Some("0") });
    let _models = SetEnvGuard::set(DISTRUST, if on { None } else { Some("0") });
    let c = owl_dl_reasoner::classify(&parse(src)).unwrap();
    let mut v: Vec<String> = c
        .unsatisfiable_classes()
        .iter()
        .map(|u| u.rsplit('/').next().unwrap().to_string())
        .collect();
    v.sort();
    v
}

/// HermiT: inconsistent. Found with the flag, read consistent without it.
fn inconsistent_found(name: &str, src: &str) {
    assert!(
        !consistency(src, true).0,
        "{name}: inconsistent with the guard"
    );
    assert!(
        consistency(src, false).0,
        "{name}: the miss the guard fixes (consistent with the flag off)"
    );
}

/// HermiT: consistent, and the wedge itself answers (a trusted `Sat`, no stall). Whether
/// the wedge answered is read with #661's block check off: with it on, a `Sat` whose graph
/// holds a non-equality block goes to the main tableau, which is not a stall.
fn wedge_sat(name: &str, src: &str) {
    assert!(consistency(src, true).0, "{name}: consistent");
    let (consistent, trusted_wedge_sat) = consistency_with(src, true, false);
    assert!(consistent, "{name}: consistent");
    assert!(
        trusted_wedge_sat,
        "{name}: the consistency wedge must return Sat itself (a stall falls through)"
    );
}

/// HermiT: exactly `want` unsatisfiable. Found with the flag, missed without it.
fn unsat_found(name: &str, src: &str, want: &[&str]) {
    assert_eq!(
        unsat(src, true),
        want,
        "{name}: unsatisfiable with the guard"
    );
    assert!(
        unsat(src, false).is_empty(),
        "{name}: the miss the guard fixes (none unsatisfiable with the flag off)"
    );
}

// ---------------------------------------------------------------- positives

/// The reduction of #675's file: `i3 : A10`, `A10 ⊑ ≥2 r0.A10`, `A10 ⊑ ∃r2⁻.A6`,
/// `∃r2.A10 ⊑ ∃r2.{i3}`, functional `r2`, reached through `i1 : ∃r2.A10`.
#[test]
fn core_an_inconsistent_abox_is_found() {
    inconsistent_found("core", include_str!("fixtures/issue675/core.ofn"));
}

/// #675's own file (fuzz seed 35107).
#[test]
fn cons35107_the_reported_file_is_inconsistent() {
    inconsistent_found("cons35107", include_str!("fixtures/issue675/cons35107.ofn"));
}

/// Fuzz seed 35273, the second instance.
#[test]
fn s35273_is_inconsistent() {
    inconsistent_found("s35273", include_str!("fixtures/issue675/s35273.ofn"));
}

/// The `≥2` form of `chain_merge_ctl`, which stalled under a sibling-exempt guard.
#[test]
fn stall_mode3_min_is_inconsistent() {
    inconsistent_found(
        "stall_mode3_min",
        include_str!("fixtures/issue675/stall_mode3_min.ofn"),
    );
}

/// The blocker's parent merges into the nominal after the block was set: the guard
/// reads the parent's representative, not the parent.
#[test]
fn a_parent_that_merges_into_a_nominal_later_is_seen() {
    inconsistent_found(
        "parent_merges_into_nominal",
        include_str!("fixtures/issue675/parent_merges_into_nominal.ofn"),
    );
    inconsistent_found(
        "parent_merges_into_nominal2",
        include_str!("fixtures/issue675/parent_merges_into_nominal2.ofn"),
    );
}

/// A chain of collapses onto the nominal.
#[test]
fn collapse_chain_is_inconsistent() {
    inconsistent_found(
        "collapse_chain",
        include_str!("fixtures/issue675/collapse_chain.ofn"),
    );
}

/// Classify: the same collapse inside one class, in a consistent TBox.
#[test]
fn classify_finds_the_unsatisfiable_classes() {
    unsat_found(
        "c_x2",
        include_str!("fixtures/issue675/c_x2.ofn"),
        &["A10", "X"],
    );
    unsat_found("c_x1", include_str!("fixtures/issue675/c_x1.ofn"), &["X"]);
    unsat_found("c_sub", include_str!("fixtures/issue675/c_sub.ofn"), &["X"]);
    unsat_found(
        "parent_merges_into_nominal_tbox",
        include_str!("fixtures/issue675/parent_merges_into_nominal_tbox.ofn"),
        &["P"],
    );
}

/// Classify, fuzz seed 35179: `A12` and `A6` unsatisfiable, missed before.
#[test]
fn classify_z35179() {
    unsat_found(
        "z35179",
        include_str!("fixtures/issue675/z35179.ofn"),
        &["A12", "A6"],
    );
}

// ---------------------------------------------------------------- controls

/// `≥1` where `core` has `≥2`: consistent, and the wedge still says so itself.
#[test]
fn v_sat_stays_consistent() {
    wedge_sat("v_sat", include_str!("fixtures/issue675/v_sat.ofn"));
}

#[test]
fn the_merge_controls_stay_consistent() {
    wedge_sat(
        "parent_merges_into_nominal_ctl",
        include_str!("fixtures/issue675/parent_merges_into_nominal_ctl.ofn"),
    );
    // #754's guard refuses this wedge graph's blocks. The wedge then gives up and the main
    // tableau proves consistency, so the answer no longer rests on a trusted `Sat`.
    let src = include_str!("fixtures/issue675/nn_parent_ctl.ofn");
    for verify_blocks in [true, false] {
        assert_eq!(
            consistency_with(src, true, verify_blocks),
            (true, false),
            "nn_parent_ctl: consistent, and proven"
        );
    }
}

// ---------------------------------------------------------------- termination

/// The guard alone stalled the consistency wedge on each of these: a nominal's
/// representative moved down to every fresh `{a}` copy, so no pair under it could
/// block. The merge rule keeps the nominal and prunes the merged node's subtree.
#[test]
fn nominal_cycles_terminate_in_the_wedge() {
    wedge_sat("nomcycle1", include_str!("fixtures/issue675/nomcycle1.ofn"));
    wedge_sat("nomcycle2", include_str!("fixtures/issue675/nomcycle2.ofn"));
}

#[test]
fn chain_merge_ctl_terminates_in_the_wedge() {
    wedge_sat(
        "chain_merge_ctl",
        include_str!("fixtures/issue675/chain_merge_ctl.ofn"),
    );
}

/// The three fuzz seeds that stalled under the guard alone.
#[test]
fn the_fuzz_stalls_terminate_in_the_wedge() {
    wedge_sat(
        "term_z35030",
        include_str!("fixtures/issue675/term_z35030.ofn"),
    );
    wedge_sat(
        "term_z35238",
        include_str!("fixtures/issue675/term_z35238.ofn"),
    );
    wedge_sat(
        "term_z35343",
        include_str!("fixtures/issue675/term_z35343.ofn"),
    );
}

// ------------------------------------------------- #661 (the consistency half)

// The three #661 sentinels. The wedge's subset parent condition still blocks here (no
// nominal parent), but the consistency wedge no longer trusts a graph with a non-equality
// block (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`, default on): the main tableau decides.
// They were `#[ignore]`d until then.

/// #661: the collapse target is `i3`'s unique functional successor, which carries no
/// nominal, so the parent condition's subset still passes. HermiT: inconsistent.
#[test]
fn nn_parent_sentinel_661() {
    assert!(!consistency(include_str!("fixtures/issue675/nn_parent.ofn"), true).0);
}

/// #661 (from the #672 re-review): the same subset parent condition with no nominal
/// parent, through an ABox. HermiT: inconsistent.
#[test]
fn na2_abox_sentinel_661() {
    assert!(!consistency(include_str!("fixtures/issue675/na2_abox.ofn"), true).0);
}

/// #661: anonymous parents. HermiT: inconsistent.
#[test]
fn subset_parent_anon_sentinel_661() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/subset_parent_anon.ofn"),
            true
        )
        .0
    );
}

// ------------------------------------------------- Fable's PR review (#676)

/// Whether classify entails `sub ⊑ sup` (local names, `http://ex.org/`).
fn subsumes(src: &str, sub: &str, sup: &str) -> bool {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let c = owl_dl_reasoner::classify(&parse(src)).unwrap();
    c.is_subclass(
        &format!("http://ex.org/{sub}"),
        &format!("http://ex.org/{sup}"),
    )
}

/// F1: a regenerated witness used to merge into a pruned node, which never
/// generates, and `consistent` read an inconsistent ABox consistent (main is right).
/// Pruned nodes are now unreachable and never survive a merge.
#[test]
fn f1_a_witness_never_merges_into_a_pruned_node() {
    for (name, src) in [
        (
            "F1_min",
            include_str!("fixtures/issue675/F1_false_consistent_min.ofn"),
        ),
        (
            "F1_delayed",
            include_str!("fixtures/issue675/F1_false_consistent_delayed.ofn"),
        ),
        (
            "F1_qualified",
            include_str!("fixtures/issue675/F1_false_consistent_qualified.ofn"),
        ),
    ] {
        assert!(!consistency(src, true).0, "{name}: inconsistent (HermiT)");
    }
}

/// F2: a nominal-carrying tree node was pruned and stayed its nominal's
/// representative, and classify missed what main finds. The prune now stops at
/// nominal-carrying nodes.
#[test]
fn f2_a_nominal_node_is_never_pruned() {
    let src = include_str!("fixtures/issue675/F2_classify_pruned_nominal.ofn");
    assert_eq!(unsat(src, true), ["Bad", "S"], "F2_pruned_nominal");
    let t1066 = include_str!("fixtures/issue675/F2_classify_fuzz_t1066.ofn");
    assert!(subsumes(t1066, "A0", "A5"), "F2_t1066: A0 ⊑ A5 (HermiT)");
}

/// F3: an NN-rule merge never pruned (the merged node carries the nominal), so the
/// consistency wedge stalled. The prune is now decided from the merged node being a
/// tree node.
#[test]
fn f3_nn_rule_merges_prune_and_terminate() {
    wedge_sat("F3_min", include_str!("fixtures/issue675/F3_stall_min.ofn"));
    wedge_sat(
        "F3_t1485",
        include_str!("fixtures/issue675/F3_stall_t1485.ofn"),
    );
    wedge_sat(
        "F3_n5095",
        include_str!("fixtures/issue675/F3_stall_n5095.ofn"),
    );
    wedge_sat(
        "F3_a800700",
        include_str!("fixtures/issue675/F3_stall_a800700.ofn"),
    );
    // HermiT: inconsistent (main reads it consistent).
    assert!(
        !consistency(
            include_str!("fixtures/issue675/F3_stall_n6452_inconsistent.ofn"),
            true
        )
        .0,
        "F3_n6452: inconsistent"
    );
}

/// F4: the merge rule kept individuals live, and D′'s open-disjunction gate then
/// dropped the base on ABoxes main's D′ used. D′'s base runs without the guard.
#[test]
fn f4_dprime_keeps_its_base() {
    let min = include_str!("fixtures/issue675/F4_dprime_gate_min.ofn");
    assert!(
        subsumes(min, "A2", "A1"),
        "F4_min: A2 ⊑ A1 (HermiT, found by D′)"
    );
    let a = include_str!("fixtures/issue675/F4_dprime_gate_a800143.ofn");
    for (sub, sup) in [("A10", "A0"), ("A10", "A3"), ("A4", "A1"), ("A4", "A11")] {
        assert!(subsumes(a, sub, sup), "F4_a800143: {sub} ⊑ {sup} (HermiT)");
    }
}

/// B2 pin: without the nominal-parent refusals in `witness_still_blocks`, a debug
/// build panics on the #613 shadow assert (the cache disagrees with the scan) while
/// classifying this nominal-free TBox (Fable's T_b2_pin_30046).
#[test]
fn b2_the_witness_re_check_applies_the_guard() {
    let src = include_str!("fixtures/issue675/T_b2_pin_30046.ofn");
    let _ = unsat(src, true);
}

/// Found by the review, wrong on main as well: HermiT says inconsistent.
#[test]
fn r_n5827_is_inconsistent() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/R_preexisting_n5827_min.ofn"),
            true
        )
        .0
    );
}

/// The latent live-to-pruned route (41 links at a trusted Sat before): consistent,
/// and the wedge answers itself.
#[test]
fn latent_live_to_pruned_n40244_stays_a_wedge_sat() {
    wedge_sat(
        "L_n40244",
        include_str!("fixtures/issue675/L_latent_live_to_pruned_n40244.ofn"),
    );
}

// ------------------------------------------------- re-review (#676, N1)

/// N1: a node whose `≥n` witnesses the prune took kept its fire-once mark and never
/// regenerated them; `consistent` read these inconsistent ABoxes consistent (main is
/// right). A node that loses a link to the prune loses its `≥`-done marks, so its `≥n`
/// fires again, and a pruned node's marks are not inherited.
#[test]
fn n1_a_pruned_witness_is_regenerated() {
    for (name, src) in [
        (
            "N1_nn_route",
            include_str!("fixtures/issue675/N1_stale_atleast_false_consistent.ofn"),
        ),
        (
            "N1_min3",
            include_str!("fixtures/issue675/N1_stale_atleast_min3.ofn"),
        ),
        (
            "N1_le_route",
            include_str!("fixtures/issue675/N1_stale_atleast_le_route.ofn"),
        ),
    ] {
        assert!(!consistency(src, true).0, "{name}: inconsistent (HermiT)");
    }
}

/// N1, TBox only: classify missed `S` (HermiT: G, M, P, S, Y unsatisfiable).
#[test]
fn n1_classify_finds_the_unsatisfiable_classes() {
    assert_eq!(
        unsat(
            include_str!("fixtures/issue675/N1_stale_atleast_classify_miss.ofn"),
            true
        ),
        ["G", "M", "P", "S", "Y"]
    );
}

/// N1's control: an `∃` where the files above have `≥2` was answered correctly
/// throughout (no fire-once mark).
#[test]
fn n1_control_exists_ok() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/N1_control_exists_ok.ofn"),
            true
        )
        .0
    );
}

/// N1b: a witness merged into a subtree node that is pruned later. Main is wrong
/// here too (through #675 itself); HermiT: inconsistent.
#[test]
fn n1b_a_witness_merged_into_a_pruned_node() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/N1b_witness_merged_into_pruned_both_wrong.ofn"),
            true
        )
        .0
    );
}

// ------------------------------------------- known residuals (sound, signalled)
//
// Recorded from the #676 review rounds; see
// `docs/known-limitations/wedge-nominal-parent-guard-residuals.md`. Each asserts main's
// behaviour (S2 is fixed by #680; N2′'s strip by #683).

// S1 (fuzz seed k900183, `fixtures/issue675/S1_k900183_new_stall_unknown.ofn`) has no
// test: it reproduces only on a release build's `rustdl consistent` (`unknown`). A debug
// build, and the library's consistency calls, reach the tableau fall-through and answer
// `true` on both arms, so no test here can tell the arms apart.

/// S2: an `∃` generation, a merge into the nominal and a prune repeated until the
/// deadline, so classify set `consistency_undetermined` and timed out pairs (HermiT:
/// consistent). #680: the #564 merge-churn predicate now counts the pruned nodes once
/// the fixpoint has grown 16× (`RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`), so the fixpoint stops
/// with `Stalled` at once and classify is decided with both signals clear.
#[test]
fn s2_prune_regenerate_cycle_ends() {
    let src = include_str!("fixtures/issue675/S2_prune_regenerate_cycle_min.ofn");
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _p = SetEnvGuard::set("RUSTDL_WEDGE_CHURN_COUNTS_PRUNES", None);
    let stats = owl_dl_reasoner::classify(&parse(src)).unwrap().stats();
    assert!(
        !stats.consistency_undetermined && stats.timed_out_pairs == 0,
        "S2: classify is decided and nothing is cut: {stats:?}"
    );
    let (consistent, stats) = owl_dl_reasoner::is_consistent_with_stats(&parse(src)).unwrap();
    assert!(consistent, "S2: HermiT says consistent");
    assert!(!stats.incomplete, "S2: consistent is decided: {stats:?}");
}

/// #680 (Fable's review of the first fix): S2's `TBox` without its cycle
/// (`A1 ⊑ ∃r1.A1`) plus 300 individuals in `A0` (Konclude: consistent). The consistency
/// wedge makes each individual a nominal, and each one builds, merges and prunes a few
/// nodes. Counting every prune as churn stopped that finite fixpoint (`unknown`, exit 3,
/// from 300 individuals up). Prunes now count only once a stretch has built 16× the
/// nodes it started with, so this stays a wedge `Sat`.
#[test]
fn a_finite_abox_that_prunes_is_not_churn() {
    let src = include_str!("fixtures/issue675/S2_adv_300_finite_abox_prunes.ofn");
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _p = SetEnvGuard::set("RUSTDL_WEDGE_CHURN_COUNTS_PRUNES", None);
    let (consistent, stats) = owl_dl_reasoner::is_consistent_with_stats(&parse(src)).unwrap();
    assert!(consistent, "Konclude: consistent");
    assert!(
        !stats.incomplete,
        "adv_300: consistent is decided: {stats:?}"
    );
    let stats = owl_dl_reasoner::classify(&parse(src)).unwrap().stats();
    assert!(
        !stats.consistency_undetermined,
        "adv_300: the consistency wedge is not stopped as churn: {stats:?}"
    );
}

/// #680 control: with `RUSTDL_WEDGE_CHURN_COUNTS_PRUNES=0` the cycle runs to the wedge's
/// deadline again (shortened here to 500 ms), so the flag is what ends it. The
/// answer is the same either way: the stop only ever returns `Stalled`. The parent-label
/// guard (#754) ends the cycle by itself, so it is off here.
#[test]
fn s2_cycle_runs_to_the_deadline_when_prunes_do_not_count() {
    let src = include_str!("fixtures/issue675/S2_prune_regenerate_cycle_min.ofn");
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _p = SetEnvGuard::set("RUSTDL_WEDGE_CHURN_COUNTS_PRUNES", Some("0"));
    let _labels = SetEnvGuard::set(PARENT_LABELS, Some("0"));
    let _f = SetEnvGuard::set("RUSTDL_CONSISTENCY_FALLBACK_MS", Some("500"));
    let stats = owl_dl_reasoner::classify(&parse(src)).unwrap().stats();
    assert!(
        stats.consistency_undetermined,
        "S2 with prunes not counted: the cycle reaches the deadline: {stats:?}"
    );
}

// ------------------------------------------------- #680 (PR #681 review)

/// #680: with nominal classes, every merged-away blocker candidate is refused. A rule
/// that refused one only under a nominal-carrying representative reopened these false
/// `consistent` answers (#676 had fixed them; HermiT: inconsistent): the stale labels
/// of a merged-away node hid the clash although its representative carried no nominal
/// (`R_c169`, `R_d17`), or its representative was itself pruned
/// (`G_ghost_pruned_rep_L5`).
#[test]
fn a_stale_merged_away_blocker_is_refused_in_a_nominal_pool() {
    for (name, src) in [
        (
            "R_c169",
            include_str!("fixtures/issue675/R_c169_false_consistent_reopened.ofn"),
        ),
        (
            "R_d17",
            include_str!("fixtures/issue675/R_d17_false_consistent_reopened.ofn"),
        ),
        (
            "G_ghost_L5",
            include_str!("fixtures/issue675/G_ghost_pruned_rep_L5.ofn"),
        ),
    ] {
        assert!(!consistency(src, true).0, "{name}: inconsistent (HermiT)");
    }
}

// ------------------------------------------------- #683 (g199 family)

/// #683 route 1 (`min_k4_w0`, g199 minimised): a prune inside the #137 net's own pass
/// took the only witness of an `∃` on the nominal survivor, whose label was already
/// there, so nothing re-fired it; the net ran once and `consistent` read an inconsistent
/// `ABox` consistent. The net now repeats while a pass pruned. HermiT: inconsistent.
#[test]
fn route1_a_prune_inside_the_net_is_followed_by_another_pass() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/683_route1_min_k4_w0.ofn"),
            true
        )
        .0,
        "route 1: inconsistent"
    );
}

/// #683 route 2 (g1088, g1354): the prune followed raw parent indices, so the children
/// of a node merged into the pruned subtree stayed live as orphans and blocked the
/// regenerated nodes. The prune now follows representatives to a fixpoint. HermiT:
/// inconsistent.
#[test]
fn route2_children_of_merged_away_nodes_are_pruned_too() {
    assert!(
        !consistency(include_str!("fixtures/issue675/683_route2_g1088.ofn"), true).0,
        "g1088: inconsistent"
    );
    assert!(
        !consistency(include_str!("fixtures/issue675/683_route2_g1354.ofn"), true).0,
        "g1354: inconsistent"
    );
}

/// #683 sentinels from Fable's plan review: a Sat-exit check that re-entered the search
/// from the outermost frame read these consistent files inconsistent (the inner frames'
/// choices stay in the graph with no frame left to backtrack them). Any future Sat-exit
/// fixer must keep them consistent. HermiT: consistent (`A0` unsatisfiable).
#[test]
fn sat_exit_reentry_sentinels_stay_consistent() {
    for (name, src) in [
        (
            "a0_first",
            include_str!("fixtures/issue675/683_fp_satcheck_a0_first.ofn"),
        ),
        (
            "safe_first",
            include_str!("fixtures/issue675/683_fp_satcheck_safe_first.ofn"),
        ),
    ] {
        assert!(consistency(src, true).0, "{name}: consistent (HermiT)");
    }
}

/// #683 / #685 review F0, F5: the route shapes behind a disjunction, so a prune is
/// followed by a restore and another prune. Main said `consistent` on all three
/// inconsistent frames (`classify` too); the two consistent ones are controls. HermiT
/// adjudicates all five.
#[test]
fn frames_behind_a_disjunction_prune_restore_and_prune_again() {
    for (name, src, want) in [
        (
            "r1_two_incons_late",
            include_str!("fixtures/issue675/683_frame_r1_two_incons_late.ofn"),
            false,
        ),
        (
            "r2_other_ind_incons",
            include_str!("fixtures/issue675/683_frame_r2_other_ind_incons.ofn"),
            false,
        ),
        (
            "r2b_tree_incons",
            include_str!("fixtures/issue675/683_frame_r2b_tree_incons.ofn"),
            false,
        ),
        (
            "r1_deep_cons",
            include_str!("fixtures/issue675/683_frame_r1_deep_cons.ofn"),
            true,
        ),
        (
            "r2_class_cons",
            include_str!("fixtures/issue675/683_frame_r2_class_cons.ofn"),
            true,
        ),
    ] {
        assert_eq!(consistency(src, true).0, want, "{name}");
    }
}
