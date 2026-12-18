//! #661, the classify half: the hypertableau wedge's trusted `Sat` is not validated.
//!
//! The wedge blocks a node `n` (parent `np`) on a node `m` (parent `mp`) under a *subset*
//! pair condition. Unravelled, the copy of `m` that stands in for `n` carries `m`'s
//! labels, so a clause reading across or past the parent edge can fire with a head the
//! graph lacks. The graph is then not a model, yet the wedge's `Sat` is trusted: classify
//! takes a class as satisfiable (or a pair as not subsumed) without the tableau. Each
//! fixture below is a shape found in #661's step-2 probe or its review (issue comments):
//!
//! | fixture | shape | `HermiT` unsat |
//! |---|---|---|
//! | `im1` | a `≤` reaches the parent through `∀U⁻.≤1R` (an `at_most`, not a label) | A G P Q |
//! | `joint_le` | two blocked children of one parent violate a `≤1` only together | A1 A2 B G P Q |
//! | `joint_cl` | two blocked children violate one clause with two successor variables | A1 B1 G P Q |
//! | `d2` | a depth-2 body centred at the parent's parent | A G P Q |
//! | `eb2` | the parent edges carry different role sets after a derived edge | A G P P1 Q |
//! | `gp4a`, `gp4b` | an *equality* block; a depth-3 body sees the pair differ at the grandparent | Q |
//! | `gp4_abox` | `gp4a` plus `Q(a)`: inconsistent | (inconsistent) |
//!
//! Every `_ctl` fixture drops the axiom that makes the defect visible; `HermiT` finds no
//! unsatisfiable class in any of them, and `gp4_abox_ctl` is consistent. Verdicts are
//! `HermiT`'s (2026-12-13 to 2026-12-18; `gp4_abox`: `InconsistentOntologyException`).
//!
//! What this file pins today:
//! - `#[ignore]`d sentinels assert `HermiT`'s answer at `--pair-timeout-ms 1000`, where the
//!   defect is intact and no pair is cut on a release or a debug build (at the 5 ms default a
//!   debug or contended run cuts `im1`, `d2` and `eb2`, so a correct fix could stay red). They
//!   fail on main; a pass is a finding (run them with `cargo test -- --ignored`, and attribute
//!   which engine fixed it).
//! - Non-ignored signal tests, at the defaults, assert that while the answer is wrong it is
//!   never presented as complete: `completeness_guaranteed: false` with a non-zero
//!   `trusted_sat_refutations` or `incomplete: true` for classify, and
//!   `relies_on_trusted_consistency: true` for a `consistent: true`. They are implications on
//!   the answer, so a fix that makes the answer right passes them; a change to the signals
//!   can still break them, which is their point.
//! - Non-ignored controls assert `HermiT`'s answer on every `_ctl` fixture, so a validator
//!   that over-refuses into a false unsat fails here.
//!
//! #708 (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`) re-decides a consistency-wedge model
//! only when it holds a non-equality block, so it does not see `gp4_abox`'s equality block.
//! The helper removes every inherited `RUSTDL_*`, so these run at the defaults.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::process::Command;

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/wedge_block_validation/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// `rustdl <cmd> --json <fixture>` at the defaults (every inherited `RUSTDL_*` removed).
fn json(cmd: &str, name: &str) -> serde_json::Value {
    json_args(cmd, &[], name)
}

/// [`json`] with `extra` arguments before the fixture.
fn json_args(cmd: &str, extra: &[&str], name: &str) -> serde_json::Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    let path = fixture(name);
    let mut args = vec![cmd, "--json"];
    args.extend_from_slice(extra);
    args.push(&path);
    let out = c.args(&args).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{cmd} {name}: {e}: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// The local names (after `#`) of classify's `unsatisfiable` list.
fn unsat(v: &serde_json::Value) -> BTreeSet<String> {
    v["unsatisfiable"]
        .as_array()
        .unwrap_or_else(|| panic!("no unsatisfiable list: {v}"))
        .iter()
        .map(|x| x.as_str().unwrap().rsplit('#').next().unwrap().to_string())
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_string()).collect()
}

/// `HermiT`'s unsatisfiable classes for each classify sentinel.
const SENTINELS: &[(&str, &[&str])] = &[
    ("im1", &["A", "G", "P", "Q"]),
    ("joint_le", &["A1", "A2", "B", "G", "P", "Q"]),
    ("joint_cl", &["A1", "B1", "G", "P", "Q"]),
    ("d2", &["A", "G", "P", "Q"]),
    ("eb2", &["A", "G", "P", "P1", "Q"]),
    ("gp4a", &["Q"]),
    ("gp4b", &["Q"]),
];

const CONTROLS: &[&str] = &[
    "im1_ctl",
    "joint_le_ctl",
    "joint_cl_ctl",
    "d2_ctl",
    "eb2_ctl",
    "gp4_ctl",
];

/// The sentinels' pair budget: the defect is intact and uncut there (see the module doc).
const SENTINEL_PAIR_MS: &str = "1000";

fn assert_hermit(name: &str) {
    let want = SENTINELS.iter().find(|(n, _)| *n == name).unwrap().1;
    let v = json_args("classify", &["--pair-timeout-ms", SENTINEL_PAIR_MS], name);
    assert_eq!(v["consistent"], true, "{name}: {v}");
    assert_eq!(
        v["incomplete"], false,
        "{name}: a cut pair proves nothing: {v}"
    );
    assert_eq!(
        unsat(&v),
        set(want),
        "{name}: HermiT's unsatisfiable classes"
    );
}

#[test]
#[ignore = "#661: im1, a `≤` on the parent (`∀U⁻.≤1R`) read through a subset block; the wedge's Sat is trusted"]
fn im1_matches_hermit() {
    assert_hermit("im1");
}

#[test]
#[ignore = "#661: joint_le, two blocked children violate a `≤1` only together; the wedge's Sat is trusted"]
fn joint_le_matches_hermit() {
    assert_hermit("joint_le");
}

#[test]
#[ignore = "#661: joint_cl, two blocked children violate one two-successor clause together; the wedge's Sat is trusted"]
fn joint_cl_matches_hermit() {
    assert_hermit("joint_cl");
}

#[test]
#[ignore = "#661: d2, a depth-2 body centred at the parent's parent reads the copy; the wedge's Sat is trusted"]
fn d2_matches_hermit() {
    assert_hermit("d2");
}

#[test]
#[ignore = "#661: eb2, the parent edges carry different role sets after a derived edge; the wedge's Sat is trusted"]
fn eb2_matches_hermit() {
    assert_hermit("eb2");
}

#[test]
#[ignore = "#661: gp4a, an equality block with a depth-3 body that sees the grandparent; the wedge's Sat is trusted"]
fn gp4a_matches_hermit() {
    assert_hermit("gp4a");
}

#[test]
#[ignore = "#661: gp4b, gp4a with the axioms reordered (equality block, depth-3 body); the wedge's Sat is trusted"]
fn gp4b_matches_hermit() {
    assert_hermit("gp4b");
}

#[test]
#[ignore = "#661: gp4_abox, gp4a plus Q(a); an equality block that #708 does not re-decide, so consistent trusts the wedge"]
fn gp4_abox_is_inconsistent() {
    let v = json("consistent", "gp4_abox");
    assert_eq!(v["consistent"], false, "consistent: {v}");
    let v = json_args(
        "classify",
        &["--pair-timeout-ms", SENTINEL_PAIR_MS],
        "gp4_abox",
    );
    assert_eq!(v["consistent"], false, "classify: {v}");
}

/// While a sentinel's answer differs from `HermiT`'s, classify must not present it as
/// complete: `completeness_guaranteed` is false, and either the trusted wedge `Sat`s are
/// counted or a pair was cut (`incomplete`; under `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` a
/// wrong answer can carry no trusted `Sat` and a cut instead). The signal #661 gives on
/// these shapes today is only this global one.
#[test]
fn a_wrong_sentinel_answer_is_never_presented_as_complete() {
    for (name, want) in SENTINELS {
        let v = json("classify", name);
        if unsat(&v) == set(want) {
            continue;
        }
        assert_eq!(v["completeness_guaranteed"], false, "{name}: {v}");
        assert!(
            v["trusted_sat_refutations"].as_u64().unwrap() > 0 || v["incomplete"] == true,
            "{name}: a wrong answer with no trusted Sat counted and nothing cut: {v}"
        );
    }
}

/// A `consistent: true` on `gp4_abox` (wrong: `HermiT` says inconsistent) rests on the
/// consistency wedge alone and must say so, on `consistent` and on classify.
#[test]
fn a_trusted_consistent_on_gp4_abox_is_flagged() {
    for cmd in ["consistent", "classify"] {
        let v = json(cmd, "gp4_abox");
        if v["consistent"] == true {
            assert_eq!(v["relies_on_trusted_consistency"], true, "{cmd}: {v}");
        }
    }
}

/// The controls have no unsatisfiable class (`HermiT`); a validator that refuses too much
/// must not invent one.
#[test]
fn the_controls_match_hermit() {
    for name in CONTROLS {
        let v = json("classify", name);
        assert_eq!(v["consistent"], true, "{name}: {v}");
        assert_eq!(unsat(&v), BTreeSet::new(), "{name}: {v}");
    }
    // Consistent per `HermiT`; today on the consistency wedge alone, which must say so.
    let v = json("consistent", "gp4_abox_ctl");
    assert_eq!(v["consistent"], true, "gp4_abox_ctl: {v}");
    if v["consistency_wedge_blocks_reverified"] == 0 {
        assert_eq!(
            v["relies_on_trusted_consistency"], true,
            "gp4_abox_ctl: {v}"
        );
    }
}
