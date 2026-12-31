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
//! | `cx2` | a witness on a functional role forced onto the predecessor | A B G P Q |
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
//! - Sentinels assert `HermiT`'s answers with a 1,000 ms pair budget to allow
//!   for debug builds and contended workers.
//! - Non-ignored signal tests, at the defaults, assert that while the answer is wrong it is
//!   never presented as complete: `completeness_guaranteed: false` with a non-zero
//!   `trusted_sat_refutations` or `incomplete: true` for classify. These
//!   tests allow a corrected answer and still check the signal on any remaining miss.
//! - Non-ignored controls assert `HermiT`'s answer on every `_ctl` fixture, so a validator
//!   that over-refuses into a false unsat fails here.
//!
//! #708 (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`) re-decides a consistency-wedge model
//! for non-equality blocks. The guarded path check prevents the gp4 equality block earlier.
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
    json_path(cmd, extra, &fixture(name))
}

fn json_path(cmd: &str, extra: &[&str], name: &str) -> serde_json::Value {
    json_with_env(cmd, extra, name, &[])
}

fn json_with_env(cmd: &str, extra: &[&str], name: &str, env: &[(&str, &str)]) -> serde_json::Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    // On by default since the version after 0.9.0; they answer before the engine under test.
    c.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    let mut args = vec![cmd, "--json"];
    args.extend_from_slice(extra);
    args.push(name);
    let out = c.envs(env.iter().copied()).args(&args).output().unwrap();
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
    ("cx2", &["A", "B", "G", "P", "Q"]),
    ("im1_wide", &["A", "G", "P", "Q"]),
    ("cx2_wide", &["A", "B", "G", "P", "Q"]),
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
fn cx2_matches_hermit() {
    assert_hermit("cx2");
}

/// Four U-witnesses allow an equal blocker to be blocked in turn.
#[test]
fn parent_obligations_survive_blocker_chains() {
    assert_hermit("im1_wide");
    assert_hermit("cx2_wide");
}

/// No clash without both role inclusions, or when the witnesses
/// can merge. The original controls drop the maximum or functionality.
#[test]
fn parent_obligation_controls_stay_satisfiable_without_cuts() {
    for name in [
        "im1_ctl",
        "cx2_ctl",
        "im1_merge_ctl",
        "cx2_merge_ctl",
        "im1_no_inverse_ctl",
        "im1_no_subrole_ctl",
        "im1_wide_ctl",
        "cx2_wide_ctl",
    ] {
        let v = json_args("classify", PAIR_MS, name);
        assert_eq!(v["incomplete"], false, "{name}");
        assert_eq!(v["consistent"], true, "{name}");
        assert!(unsat(&v).is_empty(), "{name}: {v}");
    }
}

#[test]
fn im1_matches_hermit() {
    assert_hermit("im1");
}

#[test]
fn joint_le_matches_hermit() {
    assert_hermit("joint_le");
}

#[test]
fn joint_cl_matches_hermit() {
    assert_hermit("joint_cl");
}

/// Four distinct A1 witnesses allow an equal child to be blocked in
/// turn. The maximum control permits all five witnesses. The denial
/// control tests for G2 instead of G on the incoming edge.
#[test]
fn joint_readers_cover_blocker_chains_and_satisfiable_controls() {
    for name in ["joint_le", "joint_cl"] {
        let want = SENTINELS.iter().find(|(n, _)| *n == name).unwrap().1;
        for suffix in ["_wide", "_ctl", "_wide_ctl"] {
            let case = format!("{name}{suffix}");
            let result = json_args("classify", PAIR_MS, &case);
            assert_eq!(result["incomplete"], false, "{case}");
            assert_eq!(result["consistent"], true, "{case}");
            assert_eq!(
                unsat(&result),
                if suffix == "_wide" {
                    set(want)
                } else {
                    set(&[])
                },
                "{case}"
            );
        }
    }
}

#[test]
fn d2_matches_hermit() {
    assert_hermit("d2");
}

/// The parent edges carry different role sets after a derived edge. An `#[ignore]`d sentinel
/// (#661) until the parent-label guard went on by default (#754).
#[test]
fn eb2_matches_hermit() {
    assert_hermit("eb2");
}

#[test]
fn gp4a_matches_hermit() {
    assert_hermit("gp4a");
}

#[test]
fn gp4b_matches_hermit() {
    assert_hermit("gp4b");
}

#[test]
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

/// `HermiT`: the G1 ∧ G2 witness must reach D1 or D2, but both are
/// forbidden at that distance. Removing G2 leaves a model. Test the
/// class and Q(a) separately so inconsistency cannot mask a class miss.
#[test]
fn guarded_paths_preserve_disjunctions_at_depths_two_through_six() {
    use std::fmt::Write as _;
    for depth in 2..=6 {
        let path = std::env::temp_dir().join(format!("gp4-{}-{depth}.ofn", std::process::id()));
        for control in [false, true] {
            let guard = if control {
                ":G1"
            } else {
                "ObjectIntersectionOf(:G1 :G2)"
            };
            let mut src = format!(
                "Prefix(:=<http://ex/#>)
                Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
                Ontology(
                SubClassOf(:Q ObjectSomeValuesFrom(:S :H))
                SubClassOf(:Q ObjectSomeValuesFrom(:S2 {guard}))
                SubClassOf(:H ObjectSomeValuesFrom(:T :M1))
                SubClassOf(:G1 ObjectSomeValuesFrom(:T :M1))\n"
            );
            for i in 1..depth {
                let next = if i + 1 == depth {
                    "ObjectUnionOf(:D1 :D2)".to_owned()
                } else {
                    format!(":M{}", i + 1)
                };
                writeln!(src, "SubClassOf(:M{i} ObjectSomeValuesFrom(:T {next}))").unwrap();
            }
            for end in [":D1", ":D2"] {
                let reach = (0..depth).fold(end.to_owned(), |f, _| {
                    format!("ObjectSomeValuesFrom(:T {f})")
                });
                writeln!(
                    src,
                    "SubClassOf(ObjectIntersectionOf(:G1 :G2 {reach}) owl:Nothing)"
                )
                .unwrap();
            }
            std::fs::write(&path, format!("{src})")).unwrap();
            let v = json_path("classify", PAIR_MS, path.to_str().unwrap());
            assert_eq!(v["incomplete"], false, "depth {depth}: {v}");
            assert_eq!(v["consistent"], true, "depth {depth}: {v}");
            assert_eq!(
                unsat(&v),
                if control { set(&[]) } else { set(&["Q"]) },
                "depth {depth} control {control}"
            );
            std::fs::write(&path, format!("{src}ClassAssertion(:Q :a))")).unwrap();
            for cmd in ["consistent", "classify"] {
                let extra: &[&str] = if cmd == "classify" { PAIR_MS } else { &[] };
                let v = json_path(cmd, extra, path.to_str().unwrap());
                assert_eq!(v["consistent"], control, "{cmd} depth {depth}: {v}");
                assert_eq!(v["incomplete"], false, "{cmd} depth {depth}: {v}");
            }
        }
        std::fs::remove_file(path).unwrap();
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

// ---------------------------------------------------------------------------------------
// #661 stage 2: `RUSTDL_WEDGE_BLOCK_VALIDATE=1`, the diagnostic block check (default off).
// ---------------------------------------------------------------------------------------

/// Which verdict a wrong file's exits must carry, and why.
#[derive(Clone, Copy, Debug)]
enum Expect {
    /// A local check finds the violation: (A) at the parent, (B) at the blocker, or the
    /// joint reading of several copies.
    Invalid,
    /// The check cannot decide it: different parent-edge roles (`eb2`), a `≤` the
    /// copy may push onto the parent (`im1`), or a body that is not a star (`d2`, `gp4`).
    Unvalidatable,
}

/// Every file whose classify answer is wrong on main (`HermiT`), at a 1000 ms pair budget:
/// (fixture directory, name, the verdict the check must give at some exit).
const WRONG: &[(&str, &str, Expect)] = &[
    ("wedge_block_validation", "pair2", Expect::Invalid),
    ("wedge_block_validation", "v_mark", Expect::Invalid),
    ("wedge_block_validation", "chain1", Expect::Invalid),
    ("wedge_block_validation", "chain2", Expect::Invalid),
    // `HermiT` has `Q` unsatisfiable here too: not a clean control.
    ("wedge_block_validation", "chain2_ctl", Expect::Invalid),
    ("wedge_block_validation", "cx1", Expect::Invalid),
    ("wedge_block_validation", "cx2", Expect::Invalid),
    ("wedge_block_validation", "d2_named", Expect::Invalid),
    ("wedge_block_validation", "par1", Expect::Invalid),
    ("wedge_block_validation", "tr", Expect::Invalid),
    ("wedge_block_validation", "joint_le", Expect::Invalid),
    ("wedge_block_validation", "joint_cl", Expect::Invalid),
    ("tableau_parent_eq", "inv1", Expect::Invalid),
    ("nonsimple_tableau", "inv1t", Expect::Invalid),
    ("nonsimple_tableau", "par1t", Expect::Invalid),
    ("nonsimple_tableau", "ch2", Expect::Invalid),
    ("nonsimple_tableau", "ch3", Expect::Invalid),
    ("nonsimple_tableau", "ch2_trans", Expect::Invalid),
    // #661 (#674 scoping): with the #671 encoding every clause is a star, and the graph
    // holds no block; an unblocked node was never expanded (the completeness check).
    ("nonsimple_tableau", "late1", Expect::Invalid),
    // #753 review (Fable): `late1_enc` variants (HermiT: `G2 P PM Q X` unsat). Only
    // `vA2_min` (`G2 ⊑ ≥2 r.PM`) pins the blocker walk: its unexpanded node sits under a
    // blocker that itself sits under a blocked node. `vA_min` and `vB_inv` are flagged
    // without it.
    ("wedge_block_validation", "vA2_min", Expect::Invalid),
    ("wedge_block_validation", "vA_min", Expect::Invalid),
    ("wedge_block_validation", "vB_inv", Expect::Invalid),
    // #753 re-review N1 (Fable's `m_vA_min_G2PM_lateH_d1`): the unexpanded node hangs off a
    // node that was merged into another, so it is a child of the survivor only through the
    // absorbed node's `kids`.
    ("wedge_block_validation", "mrg_lateh_d1", Expect::Invalid),
    // Undecided before #902: the wrong graph that this file ends in changed with the
    // clause triggers, and the check now finds the violation.
    ("wedge_block_validation", "eb1", Expect::Invalid),
    ("wedge_block_validation", "eb2", Expect::Unvalidatable),
    ("wedge_block_validation", "im1", Expect::Unvalidatable),
    ("wedge_block_validation", "d2", Expect::Unvalidatable),
    ("wedge_block_validation", "gp4_ctl", Expect::Unvalidatable),
    // #751 review (Fable): a clause centred on the blocked node's parent with an `∃`/`≥`
    // head on the child (`P ⊑ ∀R.∃R⁻.K`, `≥1 R⁻.K`); HermiT: `Q ≡ ⊥`.
    ("wedge_block_validation", "x1", Expect::Unvalidatable),
    ("wedge_block_validation", "x2", Expect::Unvalidatable),
];

/// Controls with no unsatisfiable class (`HermiT`). Their wedge graphs can hold invalid
/// blocks too (the axiom that made the violation visible is gone, not the violation), so
/// what is pinned is the answer, not a zero count.
const CONTROLS_ALL: &[&str] = &[
    "im1_ctl",
    "joint_le_ctl",
    "joint_cl_ctl",
    "d2_ctl",
    "eb2_ctl",
    "gp4_ctl",
    "cx1_ctl",
    "cx2_ctl",
    "inv1_ctl",
    "par1_ctl",
    "eb1_ctl",
    "tr_ctl",
    "x1_ctl",
];

/// `rustdl <cmd> --json [extra] <dir>/<name>.ofn` with `env` on top of the defaults.
fn json_in(
    dir: &str,
    cmd: &str,
    extra: &[&str],
    name: &str,
    env: &[(&str, &str)],
) -> serde_json::Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    // On by default since the version after 0.9.0; they answer before the engine under test.
    c.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    let path = format!(
        "{}/tests/fixtures/{dir}/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut args = vec![cmd, "--json"];
    args.extend_from_slice(extra);
    args.push(&path);
    let out = c.args(&args).envs(env.iter().copied()).output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{cmd} {name}: {e}: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

/// The parent-label guard (#754, default on) refuses most of the blocks the check is tested
/// on, so the tests of the check itself turn the guard off to keep the wrong graphs. They
/// also turn off what acts on the check since 0.9.0 ([`NOT_ACTED_ON`]).
const GUARD_OFF: &[(&str, &str)] = &[NOT_ACTED_ON, ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0")];
/// By default an invalid graph is not used (#896), and then these answers are right.
const NOT_ACTED_ON: (&str, &str) = ("RUSTDL_WEDGE_DISTRUST_INVALID", "0");
const ON: &[(&str, &str)] = &[
    NOT_ACTED_ON,
    ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0"),
    ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
];
/// The check at the default blocking.
const ON_DEFAULT_BLOCKING: &[(&str, &str)] = &[NOT_ACTED_ON, ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1")];
const PAIR_MS: &[&str] = &["--pair-timeout-ms", SENTINEL_PAIR_MS];

fn count(v: &serde_json::Value, key: &str) -> u64 {
    v["wedge_block_validation"][key]
        .as_u64()
        .unwrap_or_else(|| panic!("no wedge_block_validation.{key}: {v}"))
}

/// No silent zero: every wrong file has an exit counted with the verdict its shape needs.
#[test]
fn the_block_check_flags_every_wrong_file() {
    for &(dir, name, expect) in WRONG {
        let v = json_in(dir, "classify", PAIR_MS, name, ON);
        let (inv, unv) = (count(&v, "invalid"), count(&v, "unvalidatable"));
        match expect {
            Expect::Invalid => assert!(inv > 0, "{name}: no invalid exit: {v}"),
            Expect::Unvalidatable => {
                assert!(
                    inv == 0 && unv > 0,
                    "{name}: wanted unvalidatable only: {v}"
                );
            }
        }
        assert_eq!(count(&v, "truncated"), 0, "{name}: {v}");
    }
}

/// The joint reading: (A) reads every blocked child of a parent with its blocker's labels
/// at once. Read one child at a time, half of these exits pass (measured: `joint_le` 2 of
/// 4, `joint_cl` 1 of 3), so the counts pin the joint rule, not only "some exit".
#[test]
fn copies_of_one_parent_are_read_together() {
    for (name, want) in [("joint_le", 4), ("joint_cl", 3)] {
        let v = json_in("wedge_block_validation", "classify", PAIR_MS, name, ON);
        assert!(count(&v, "invalid") >= want, "{name}: {v}");
    }
}

/// The body-shape rule: `d2`'s depth-2 body and `gp4`'s depth-3 one make the clause set
/// non-star even when blocking no longer hides the clash.
#[test]
fn a_body_past_the_neighbours_is_counted_not_star() {
    for name in ["d2", "gp4a", "gp4b"] {
        let v = json_in("wedge_block_validation", "classify", PAIR_MS, name, ON);
        assert!(count(&v, "not_star_exits") > 0, "{name}: {v}");
    }
    for name in ["pair2", "im1", "eb2"] {
        let v = json_in("wedge_block_validation", "classify", PAIR_MS, name, ON);
        assert_eq!(count(&v, "not_star_exits"), 0, "{name}: {v}");
    }
}

/// The control still has an equality block. The validator cannot
/// certify its non-star body, although the ontology is consistent.
#[test]
fn the_consistency_wedge_exit_is_checked() {
    let v = json_in(
        "wedge_block_validation",
        "consistent",
        &[],
        "gp4_abox_ctl",
        ON,
    );
    assert_eq!(v["consistent"], true);
    assert!(count(&v, "sat_exits") > 0, "{v}");
    assert!(count(&v, "unvalidatable") > 0, "{v}");
}

const PROBE_UNCUT: &[(&str, &str)] = &[("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "60000")];

/// Default off and a diagnostic: off, the field is absent; on, every other field of the
/// output is the same as off, on the wrong files and the controls alike.
/// The consistency probe's default 200 ms can run out on a busy machine in one
/// run of the two, so it gets more.
#[test]
fn the_block_check_changes_no_output_but_its_own_field() {
    let names = WRONG
        .iter()
        .map(|&(d, n, _)| (d, n))
        .chain(CONTROLS_ALL.iter().map(|&n| ("wedge_block_validation", n)));
    for (dir, name) in names {
        for cmd in ["classify", "consistent"] {
            let extra: &[&str] = if cmd == "classify" { PAIR_MS } else { &[] };
            for (off_env, on_env) in [(GUARD_OFF, ON), (&[NOT_ACTED_ON][..], ON_DEFAULT_BLOCKING)] {
                let off_env = [off_env, PROBE_UNCUT].concat();
                let on_env = [on_env, PROBE_UNCUT].concat();
                let off = json_in(dir, cmd, extra, name, &off_env);
                assert!(
                    off.get("wedge_block_validation").is_none(),
                    "{cmd} {name}: {off}"
                );
                let mut on = json_in(dir, cmd, extra, name, &on_env);
                assert!(
                    on.get("wedge_block_validation").is_some(),
                    "{cmd} {name}: {on}"
                );
                on.as_object_mut().unwrap().remove("wedge_block_validation");
                assert_eq!(on, off, "{cmd} {name}: the flag changed the output");
            }
        }
    }
}

/// With the check on, every control keeps `HermiT`'s answer.
#[test]
fn the_controls_hold_with_the_block_check_on() {
    for name in CONTROLS_ALL {
        for env in [ON, ON_DEFAULT_BLOCKING] {
            let v = json_in("wedge_block_validation", "classify", PAIR_MS, name, env);
            assert_eq!(v["consistent"], true, "{name}: {v}");
            assert_eq!(unsat(&v), BTreeSet::new(), "{name}: {v}");
        }
    }
}

/// Per answer: `(fixture dir, file, classes HermiT finds unsatisfiable that classify reports
/// satisfiable with the parent-label guard off)`. [`STILL_WRONG`] has the misses
/// with it on.
const WRONG_CLASSES: &[(&str, &str, &[&str])] = &[
    ("wedge_block_validation", "pair2", &["Q"]),
    ("wedge_block_validation", "v_mark", &["Q"]),
    ("wedge_block_validation", "chain1", &["Q"]),
    ("wedge_block_validation", "chain2", &["Q"]),
    ("wedge_block_validation", "chain2_ctl", &["Q"]),
    ("wedge_block_validation", "cx1", &["A", "P", "Q"]),
    ("wedge_block_validation", "cx2", &["A", "P", "Q"]),
    ("wedge_block_validation", "d2_named", &["P", "Q"]),
    ("wedge_block_validation", "par1", &["Q"]),
    ("wedge_block_validation", "tr", &["P", "Q"]),
    (
        "wedge_block_validation",
        "joint_le",
        &["A1", "A2", "P", "Q"],
    ),
    ("wedge_block_validation", "joint_cl", &["A1", "P", "Q"]),
    ("tableau_parent_eq", "inv1", &["P", "Q"]),
    ("nonsimple_tableau", "inv1t", &["P", "Q"]),
    ("nonsimple_tableau", "par1t", &["Q"]),
    ("nonsimple_tableau", "ch2", &["P", "Q"]),
    ("nonsimple_tableau", "ch3", &["P", "Q"]),
    ("nonsimple_tableau", "ch2_trans", &["P", "Q"]),
    ("nonsimple_tableau", "late1", &["P", "PM", "Q", "X"]),
    (
        "wedge_block_validation",
        "mrg_lateh_d1",
        &["P", "PM", "Q", "X"],
    ),
    ("wedge_block_validation", "vA2_min", &["P", "PM", "Q", "X"]),
    ("wedge_block_validation", "vA_min", &["P", "PM", "Q", "X"]),
    ("wedge_block_validation", "vB_inv", &["P", "PM", "Q", "X"]),
    ("wedge_block_validation", "eb1", &["P", "Q"]),
    ("wedge_block_validation", "eb2", &["P", "P1", "Q"]),
    ("wedge_block_validation", "im1", &["P", "Q"]),
    ("wedge_block_validation", "d2", &["P", "Q"]),
    ("wedge_block_validation", "x1", &["Q"]),
    ("wedge_block_validation", "x2", &["Q"]),
];

/// Classes of [`WRONG_CLASSES`] that the closure over required fillers finds even with the
/// guard off: each needs an instance of a class another probe proves empty.
const CLOSED_WITH_GUARD_OFF: &[(&str, &[&str])] = &[
    ("d2_named", &["P", "Q"]),
    ("tr", &["P", "Q"]),
    ("inv1", &["P", "Q"]),
    ("inv1t", &["P", "Q"]),
    ("ch2", &["P", "Q"]),
    ("ch3", &["P", "Q"]),
    ("ch2_trans", &["P", "Q"]),
    ("late1", &["P", "PM", "Q", "X"]),
    ("mrg_lateh_d1", &["P", "PM", "Q", "X"]),
    ("vA2_min", &["P", "PM", "Q", "X"]),
    ("vA_min", &["P", "PM", "Q", "X"]),
    ("vB_inv", &["P", "PM", "Q", "X"]),
    ("eb1", &["P", "Q"]),
    ("eb2", &["P", "P1", "Q"]),
    ("im1", &["P", "Q"]),
    ("d2", &["P", "Q"]),
];

/// Per answer, not per file (#751 review): every class classify wrongly reports
/// satisfiable is answered from a label-cache wedge `Sat` whose own exit the check flagged,
/// so it is listed in `flagged_sat_classes`.
#[test]
fn each_wrongly_satisfiable_class_is_answered_from_a_flagged_exit() {
    let mut bad = Vec::new();
    for &(dir, name, classes) in WRONG_CLASSES {
        let v = json_in(dir, "classify", PAIR_MS, name, ON);
        let flagged: BTreeSet<&str> = v["wedge_block_validation"]["flagged_sat_classes"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: no flagged_sat_classes: {v}"))
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let closed = CLOSED_WITH_GUARD_OFF
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&[][..], |(_, c)| *c);
        for c in classes {
            let iri = format!("http://ex/#{c}");
            if closed.contains(c) {
                assert!(unsat(&v).contains(*c), "{name} {c}: {v}");
                continue;
            }
            assert!(
                !unsat(&v).contains(*c),
                "{name}: {c} is now unsat; update the table"
            );
            if !flagged.contains(iri.as_str()) {
                bad.push(format!("{name} {c}"));
            }
        }
    }
    assert!(bad.is_empty(), "not traced to a flagged exit: {bad:?}");
}

/// By default no invalid graph is used (#896), so even with the guard off every class of
/// [`WRONG_CLASSES`] is found, except where the check cannot judge the graph. The controls keep
/// `HermiT`'s answer.
#[test]
fn the_default_check_finds_them_with_the_guard_off() {
    let guard_off = &GUARD_OFF[1..];
    for &(dir, name, classes) in WRONG_CLASSES {
        let v = json_in(dir, "classify", PAIR_MS, name, guard_off);
        let not_judged = ["x1", "x2"].contains(&name);
        for c in classes {
            assert_eq!(unsat(&v).contains(*c), !not_judged, "{name} {c}: {v}");
        }
        assert!(!not_judged || count(&v, "unvalidatable") > 0, "{name}: {v}");
    }
    for name in CONTROLS_ALL {
        for env in [guard_off, &[][..]] {
            let v = json_in("wedge_block_validation", "classify", PAIR_MS, name, env);
            assert_eq!(v["consistent"], true, "{name}: {v}");
            assert_eq!(unsat(&v), BTreeSet::new(), "{name}: {v}");
        }
    }
}

/// What the parent-label guard (#754) still misses of [`WRONG_CLASSES`] (`HermiT`) without the
/// default check (`RUSTDL_WEDGE_DISTRUST_INVALID=0`).
const STILL_WRONG: &[(&str, &[&str])] = &[];

/// With the default blocking and no check of the models (`=0`), every class of [`WRONG_CLASSES`]
/// is found except [`STILL_WRONG`],
/// and each of those is answered from an exit the check flags. A class that starts reading
/// unsat is a fix: take it out of the table.
#[test]
fn the_guard_alone_finds_the_rest_and_the_diagnostic_flags_what_is_left() {
    for &(dir, name, classes) in WRONG_CLASSES {
        let left = STILL_WRONG
            .iter()
            .find(|(n, _)| *n == name)
            .map_or(&[][..], |(_, c)| *c);
        let v = json_in(dir, "classify", PAIR_MS, name, ON_DEFAULT_BLOCKING);
        let found = unsat(&v);
        let flagged = v["wedge_block_validation"]["flagged_sat_classes"]
            .as_array()
            .unwrap_or_else(|| panic!("{name}: no flagged_sat_classes: {v}"));
        for c in classes {
            assert_eq!(found.contains(*c), !left.contains(c), "{name} {c}: {v}");
            if left.contains(c) {
                let iri = format!("http://ex/#{c}");
                assert!(flagged.iter().any(|f| f == &iri), "{name} {c}: {v}");
                assert_eq!(v["completeness_guaranteed"], false, "{name}: {v}");
            }
        }
    }
}

/// An invalid exit is not a wrong answer (#753 review, F5): `late1_ctl` drops the axiom that
/// makes `late1`'s classes unsatisfiable, so `HermiT` finds no unsatisfiable class, and
/// neither does rustdl. Its wedge graphs still hold the unexpanded node (#754), so the check
/// counts invalid exits and flags classes whose answer is right: `late1`'s `P`, `PM`, `Q`,
/// `X`, flagged here only through the completeness half (#753 re-review, N4).
#[test]
fn late1_ctl_is_invalid_but_right() {
    let v = json_in("nonsimple_tableau", "classify", PAIR_MS, "late1_ctl", ON);
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(unsat(&v), BTreeSet::new(), "{v}");
    assert!(count(&v, "invalid") > 0, "{v}");
    let flagged: BTreeSet<&str> = v["wedge_block_validation"]["flagged_sat_classes"]
        .as_array()
        .unwrap_or_else(|| panic!("no flagged_sat_classes: {v}"))
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    for c in ["P", "PM", "Q", "X"] {
        let iri = format!("http://ex/#{c}");
        assert!(flagged.contains(iri.as_str()), "{c} not flagged: {v}");
    }
}

/// Positive rules on a recursive binary tree must not multiply the
/// branches before both disjuncts have established C ⊑ W.
#[test]
fn guarded_positive_paths_keep_the_recursive_subsumption() {
    let path = std::env::temp_dir().join(format!("guarded-tree-{}.ofn", std::process::id()));
    for depth in 3..=7 {
        let reach = (0..depth).fold(":D".to_owned(), |f, _| {
            format!("ObjectSomeValuesFrom(:r {f})")
        });
        let src = format!(
            "Prefix(:=<http://ex/#>) Ontology(
            SubClassOf(:C ObjectSomeValuesFrom(:r ObjectIntersectionOf(:C :H)))
            SubClassOf(:C ObjectSomeValuesFrom(:r ObjectIntersectionOf(:C :G)))
            SubClassOf(:C ObjectUnionOf(:X :Y))
            SubClassOf(ObjectIntersectionOf(:G {reach}) :B)
            SubClassOf(ObjectSomeValuesFrom(:r :X) :W)
            SubClassOf(ObjectSomeValuesFrom(:r :Y) :W))"
        );
        std::fs::write(&path, src).unwrap();
        let v = json_path("classify", PAIR_MS, path.to_str().unwrap());
        assert_eq!(v["incomplete"], false, "depth {depth}: {v}");
        assert_eq!(
            v["direct_subsumptions"],
            serde_json::json!([["http://ex/#C", "http://ex/#W"]]),
            "depth {depth}"
        );
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn guarded_positive_paths_keep_t8648084_subsumption() {
    // A shallow parent check can time out even with a generous pair budget.
    let v = classify_without_clock("t8648084", None);
    assert_eq!(v["incomplete"], false, "{v}");
    assert!(
        v["direct_subsumptions"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(["http://ex/#C1", "http://ex/#C0"])),
        "{v}"
    );
}

// #842: joint reader refusals exhaust the guarded search before it can
// close both branches of D. Allow headroom for debug builds.
#[test]
fn stalled_joint_guard_retries_with_original_blocking() {
    let v = json_args("classify", PAIR_MS, "le3_b4_uns");
    assert!(unsat(&v).contains("C"), "{v}");
    assert_eq!(v["incomplete"], false);
    let abox = json("consistent", "le3_b4_abu");
    assert_eq!(abox["consistent"], false, "{abox}");
}

// The default budget can prove P empty before C, or neither. In every
// case the explicit C ⊑ P must survive the hierarchy reduction.
#[test]
fn bounded_probes_keep_subclasses_of_empty_classes() {
    let v = json("classify", "pig_k7_h6_sub");
    let empty = unsat(&v);
    assert!(
        empty.contains("C")
            || v["direct_subsumptions"]
                .as_array()
                .unwrap()
                .contains(&serde_json::json!(["http://ex/#C", "http://ex/#P"])),
        "{v}"
    );
}

#[test]
fn path_stall_preserves_joint_reader_answers() {
    let v = json("consistent", "836_abox");
    assert_eq!(v["consistent"], false, "{v}");
    let v = json_args("classify", PAIR_MS, "836_classify");
    assert!(unsat(&v).contains("j_Q"), "{v}");
}

/// The pair walk skips the classes already known to be empty, so their users
/// must be closed over separately. The wider pair budget keeps the class probes
/// from being cut on a busy machine. The closure itself is pinned without a
/// clock in `owl-dl-reasoner`.
#[test]
fn empty_required_filler_survives_skipped_pairs() {
    let v = json_args("classify", PAIR_MS, "m1233");
    assert_eq!(
        unsat(&v),
        ["C0", "C1", "C2", "C3"]
            .map(String::from)
            .into_iter()
            .collect()
    );
}

/// `HermiT` finds these six classes empty. C2 needs a C3 ⊓ G1 witness and C3
/// is empty. Only the closure over required fillers finds C2, whose own probe
/// answers satisfiable (#836).
#[test]
fn empty_conjunct_of_a_required_filler_empties_the_class() {
    let v = json_args("classify", PAIR_MS, "gp00623");
    assert_eq!(v["incomplete"], false, "{v}");
    assert_eq!(unsat(&v), set(&["C0", "C1", "C2", "C3", "Q0", "Q1"]), "{v}");
}

/// An unrelated recursive guarded part must not cost X, which is empty only
/// through a's facts (`HermiT` agrees). In the first file the guard
/// refusals use up the step budget of the shared `ABox` base, in the second that
/// of X's own probe on it (#836).
#[test]
fn an_unrelated_guarded_cycle_keeps_abox_dependent_emptiness() {
    for name in ["836_dprime_base", "836_dprime_probe"] {
        let v = json_args("classify", PAIR_MS, name);
        assert_eq!(unsat(&v), set(&["X"]), "{name}: {v}");
    }
}

// An unrelated cycle can exhaust one guard while a different one is
// essential to the proof. Exercise both directions and the joint reader.
#[test]
fn parent_and_path_retries_keep_independent_proofs() {
    for (name, class) in [
        ("839_classify", "j_P"),
        ("both_cross_839stalls", "j_Q"),
        ("both_cross_836stalls", "j_Q"),
    ] {
        let v = json_args("classify", PAIR_MS, name);
        assert!(unsat(&v).contains(class), "{name}: {v}");
    }
}

#[test]
fn cyclic_parent_maximum_stays_consistent() {
    let v = json("consistent", "839_slow");
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(v["incomplete"], false, "{v}");
}

/// The same with a ring on which the parent obligation check refuses for ever
/// (#839): in the shared `ABox` base, and in X's own probe on it.
#[test]
fn an_unrelated_obligation_ring_keeps_abox_dependent_emptiness() {
    for name in ["839_dprime_base", "839_dprime_probe"] {
        let v = json_args("classify", PAIR_MS, name);
        assert_eq!(unsat(&v), set(&["X"]), "{name}: {v}");
    }
}

/// With all checks on, the parent and the path check both refuse until the
/// limit. Without the parent check the path check still stalls, and without both
/// oQ0 reads satisfiable. Only the attempt with the parent check alone
/// finds it (`HermiT` agrees).
#[test]
fn the_parent_check_gets_an_attempt_without_the_path_check() {
    let v = json_args("classify", PAIR_MS, "839_parent_and_path_stall");
    assert!(unsat(&v).contains("oQ0"), "{v}");
}

/// Only the parent check finds oP0 empty. C0 needs an oP0 witness, and X0 a C0
/// one, but their own probes stall on an unrelated cycle and answer without the
/// check. The closure over required fillers finds them (`HermiT` agrees).
#[test]
fn an_emptiness_found_by_the_parent_check_spreads_to_requiring_classes() {
    let v = json_args("classify", PAIR_MS, "839_required_filler");
    assert_eq!(
        unsat(&v),
        set(&["C0", "X0", "oA0", "oG0", "oP0", "oQ0"]),
        "{v}"
    );
}

/// Only the D' probe finds Q empty (it takes the `ABox`), after refusals of the
/// parent or the path check. X needs a Q witness, but its own probes stall on a
/// cycle that the same check refuses for ever, and answer without it. A
/// proof on the D' base must spread as one of the main wedge does (`HermiT` agrees).
#[test]
fn an_emptiness_found_on_the_dprime_base_spreads_to_requiring_classes() {
    for name in ["839_dprime_required_parent", "839_dprime_required_path"] {
        let v = json_args("classify", PAIR_MS, name);
        let unsat = unsat(&v);
        assert!(unsat.contains("Q") && unsat.contains("X"), "{name}: {v}");
    }
}

#[test]
fn sibling_reseed_leaves_room_for_the_independent_clash() {
    let v = json_args(
        "classify",
        &["--pair-timeout-ms", SENTINEL_PAIR_MS],
        "868_lost",
    );
    assert!(unsat(&v).contains("T"), "{v}");
}

// These assertions distinguish a recheck cut from an uncut verdict.
// Disable the independent shallow slices as well as the pair deadline.
fn classify_without_clock(name: &str, limit: Option<&str>) -> serde_json::Value {
    let mut env = vec![
        ("RUSTDL_ID_SHALLOW_MS", "0"),
        ("RUSTDL_TABLEAU_ID_SHALLOW_MS", "0"),
        ("RUSTDL_LABEL_CACHE_TIMEOUT_MS", "0"),
    ];
    if let Some(limit) = limit {
        env.push(("RUSTDL_REFIRE_CHECK_LIMIT", limit));
    }
    // A pair limit of 0 leaves the wedge a short limit of its own.
    json_with_env(
        "classify",
        &["--pair-timeout-ms", "100000", "--global-timeout-ms", "0"],
        &fixture(name),
        &env,
    )
}

/// #876: a temporary blocker expands after the last child skipped its
/// existential. Without disjointness the forced identification is legal.
#[test]
fn late_maximum_invalidates_the_replacement_blocker() {
    for (name, expected) in [
        ("876_late_maximum", set(&["C"])),
        ("876_late_maximum_ctl", set(&[])),
    ] {
        let v = classify_without_clock(name, None);
        assert_eq!(v["consistent"], true, "{name}");
        assert_eq!(v["incomplete"], false, "{name}");
        assert_eq!(unsat(&v), expected, "{name}");
    }
}

#[test]
fn late_parent_class_releases_a_skipped_generator() {
    assert_876_empty("877_label");
}

#[test]
fn rechecks_preserve_the_original_scan_allowance() {
    for name in ["877_lost_1", "877_lost_2"] {
        assert_876_empty(name);
    }
}

fn assert_876_empty(name: &str) {
    let v = json_args("classify", &["--pair-timeout-ms", SENTINEL_PAIR_MS], name);
    assert!(unsat(&v).contains("C"), "{name}: {v}");
}

#[test]
fn parent_rechecks_wait_for_the_open_choice() {
    for name in ["877_ring_plain", "877_ring_qualified", "877_ring_atmost2"] {
        assert_876_empty(name);
    }
}

#[test]
fn positive_return_to_the_predecessor_requires_the_child() {
    check_sq_return("other_all_1_2");
}

#[test]
fn guarded_choices_complete_before_the_scan_cut() {
    check_sq_return("main_scan_limit");
}

fn check_sq_return(name: &str) {
    for (case, expected) in [
        (name.to_owned(), set(&["C"])),
        (format!("{name}_ctl"), set(&[])),
    ] {
        let v = json_args("classify", &["--pair-timeout-ms", SENTINEL_PAIR_MS], &case);
        assert_eq!(v["consistent"], true, "{case}");
        assert_eq!(v["incomplete"], false, "{case}");
        assert_eq!(unsat(&v), expected, "{case}");
    }
}

#[test]
fn joint_returns_cover_three_arms_and_existential_heads() {
    for case in ["880_miss_a_three", "880_miss_a_ex"] {
        assert_876_empty(case);
    }
}

#[test]
fn return_priority_covers_larger_and_qualified_maxima() {
    for case in ["880_miss_b_le2", "880_miss_b_maxq"] {
        assert_876_empty(case);
    }
}

#[test]
fn joint_return_with_a_nested_trigger_needs_the_local_witness() {
    check_sq_return("880_miss_a_deep");
}

#[test]
fn joint_return_can_continue_past_the_predecessor() {
    check_sq_return("880_miss_a_hop");
}

/// The U witness must deliver ≤2 R to the Sq successor even when
/// earlier P siblings have already expanded. C, D and D2 are disjoint.
#[test]
fn return_order_preserves_the_predecessor_clash() {
    let v = json_args("classify", PAIR_MS, "881_order");
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(v["incomplete"], false, "{v}");
    assert_eq!(unsat(&v), set(&["C"]), "{v}");
}

/// The maximum on P depends on the choice A1 for the W0 witness. Choosing B
/// instead leaves C satisfiable, so the clash found at the scan limit must
/// keep that decision and try the other disjunct.
#[test]
fn scan_limit_clash_keeps_the_open_choice() {
    let v = json_args("classify", PAIR_MS, "880_scan_clash_choice");
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(unsat(&v), set(&[]), "{v}");
}

/// The Sq witness in P has the original C instance as an R-successor
/// and another R-successor in D. Its late maximum identifies the two
/// (in the qualified case both successors belong to Z).
#[test]
fn stalled_parent_recheck_preserves_the_ring_subsumption() {
    for name in ["881_ring_sub", "ring0006", "late0076"] {
        let v = classify_without_clock(name, None);
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        assert_ring_subsumption(&v);
    }
}

fn assert_ring_subsumption(v: &serde_json::Value) {
    assert!(unsat(v).is_empty(), "{v}");
    assert!(
        v["direct_subsumptions"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(["http://ex/#C", "http://ex/#D"])),
        "{v}"
    );
}

/// Both fixtures finish uncut at the default allowance. With one check
/// the control falls back to weaker guards. With eight the ring recovers
/// C ⊑ D, but cuts elsewhere must still be reported.
#[test]
fn discarded_parent_recheck_cut_marks_classification_incomplete() {
    let classify = |name, limit| {
        let v = classify_without_clock(name, Some(limit));
        assert_eq!(v["incomplete"], true, "{name}: {v}");
        v
    };
    classify("876_late_maximum_ctl", "1");
    assert_ring_subsumption(&classify("881_ring_sub", "8"));
}

#[test]
fn nested_return_rule_from_target() {
    check_nested_return("881_miss_rule_from_target");
}

#[test]
fn nested_return_two_heads() {
    check_nested_return("881_miss_two_heads");
}

#[test]
fn nested_return_root_label() {
    check_nested_return("881_miss_root_label");
}

#[test]
fn nested_return_hop() {
    check_nested_return("881_miss_hop");
}

fn check_nested_return(name: &str) {
    for (case, expected) in [
        (name.to_owned(), set(&["C"])),
        (format!("{name}_ctl"), set(&[])),
    ] {
        let v = classify_without_clock(&case, None);
        assert_eq!(v["consistent"], true, "{case}");
        assert_eq!(v["incomplete"], false, "{case}");
        assert_eq!(unsat(&v), expected, "{case}");
    }
}

#[test]
fn return_from_the_witness_agrees_with_return_from_the_parent() {
    let parent = classify_without_clock("same1", None);
    assert_eq!(parent["incomplete"], false);
    assert_eq!(unsat(&parent), set(&["C"]));
    check_nested_return("leaf1");
}

#[test]
fn return_from_the_witness_can_start_below_the_blocked_child() {
    check_nested_return("leaf2");
}

/// The blocked child holds A1, but its choice between Z and Z2 at the
/// return target stays open: the search does not branch at blocked nodes.
#[test]
fn return_from_the_witness_can_be_a_choice() {
    check_nested_return("leaf_choice");
}

#[test]
fn recursive_return_distinguishes_two_targets_of_the_same_role() {
    for (name, expected) in [
        ("rec_min", set(&["C", "P", "A0", "DA0"])),
        ("rec_min_ctl", set(&[])),
    ] {
        let v = classify_without_clock(name, None);
        assert_eq!(v["consistent"], true, "{name}");
        assert_eq!(v["incomplete"], false, "{name}");
        assert_eq!(unsat(&v), expected, "{name}");
    }
}
