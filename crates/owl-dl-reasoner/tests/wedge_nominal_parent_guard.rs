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

/// `(consistent, the answer is the consistency wedge's own trusted Sat)`, with the
/// flag at its default (`on`) or `=0`.
fn consistency(src: &str, on: bool) -> (bool, bool) {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _flag = SetEnvGuard::set(FLAG, if on { None } else { Some("0") });
    let (consistent, stats) = owl_dl_reasoner::is_consistent_with_stats(&parse(src)).unwrap();
    (consistent, stats.relies_on_trusted_consistency)
}

/// The local names of classify's unsatisfiable classes.
fn unsat(src: &str, on: bool) -> Vec<String> {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _flag = SetEnvGuard::set(FLAG, if on { None } else { Some("0") });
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

/// HermiT: consistent, and the wedge itself answers (a trusted `Sat`, no stall).
fn wedge_sat(name: &str, src: &str) {
    let (consistent, trusted_wedge_sat) = consistency(src, true);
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
    wedge_sat(
        "nn_parent_ctl",
        include_str!("fixtures/issue675/nn_parent_ctl.ofn"),
    );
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

// ---------------------------------------------------------------- open (#661)

/// #661 sentinel: the collapse target is `i3`'s unique functional successor, which
/// carries no nominal, so the parent condition's subset still passes. HermiT:
/// inconsistent. Starts passing when #661's equality parent condition lands.
#[test]
#[ignore = "#661: the subset parent condition without a nominal parent"]
fn nn_parent_sentinel_661() {
    assert!(!consistency(include_str!("fixtures/issue675/nn_parent.ofn"), true).0);
}

/// #661 sentinel: anonymous parents. HermiT: inconsistent.
#[test]
#[ignore = "#661: the subset parent condition with anonymous parents"]
fn subset_parent_anon_sentinel_661() {
    assert!(
        !consistency(
            include_str!("fixtures/issue675/subset_parent_anon.ofn"),
            true
        )
        .0
    );
}
