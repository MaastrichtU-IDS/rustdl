//! #671 PR 4 on the CLI: with `RUSTDL_NONSIMPLE_ENCODE=1` the tableau prepares from the
//! automaton encoding, and materialises a chain edge only between two nominal nodes; with
//! `RUSTDL_NONSIMPLE_REGIME=1` as well, #664's blocking regime admits the chains (#674).
//!
//! - **The F1 classes** (Fable's #682 review): `sat` misses `P` and `Q` on `ch2`, `ch3`,
//!   `ch2_trans`, and `PM` on `late1`, with the flags off. `par1t`, `inv1t` and `nc1t` are
//!   #664's shapes plus an unrelated `Transitive(:tt)` (#674), which takes them out of the
//!   regime. With both flags on, `sat` gives `HermiT`'s unsat classes on every fixture, and
//!   each arm is pinned so a change in either direction is seen.
//! - **Reflexivity as `⊤ ⊑ ∃s.Self`** (#679 review, F3 of #677): the self-loop is a
//!   reflexive leg of `u∘s ⊑ t` only if the state run walks it.
//! - **`ABox`**: a chain through an anonymous middle between two individuals (`abox_mid`), a
//!   negative assertion on a non-simple role (`npa_tab`), `property-values`' entailment probe
//!   (`pv671b`: the probe family; `pv671`: no family, so the query runs unencoded), and
//!   `alias1` (more distinct individuals than state classes).
//! - **No class the encoding adds in any output** (`classify --json`, `realize`).
//! - **Fable's review of #684**: F1 (`fp62_min`, `fp242`: an encoded class assertion read
//!   against the input's closure gave a false inconsistency) and F2 (`pvh_3hop_stale`: a
//!   query `∀` the input already interned was not seen as an unencoded reader).
#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

const E: (&str, &str) = ("RUSTDL_NONSIMPLE_ENCODE", "1");
const R: (&str, &str) = ("RUSTDL_NONSIMPLE_REGIME", "1");
const TRACE: (&str, &str) = ("RUSTDL_TRACE", "1");
/// The tableau alone: no classify, query or consistency wedge.
const NO_WEDGE: [(&str, &str); 2] = [
    ("RUSTDL_HYPERTABLEAU", "0"),
    ("RUSTDL_WEDGE_CONSISTENCY", "0"),
];
const EX: &str = "http://ex/#";

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/nonsimple_tableau/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// One `rustdl` call with every inherited `RUSTDL_*` removed and `env` set.
fn rustdl(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    // The encoding is on by default since #671 PR 5, and the regime lift since #674. An arm
    // that does not set `ENCODE` or `REGIME` here means that flag off, as before, and an arm
    // that sets `=1` overrides this.
    cmd.env("RUSTDL_NONSIMPLE_ENCODE", "0");
    // On by default since the version after 0.9.0; they answer before the engine under test.
    cmd.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    cmd.env("RUSTDL_NONSIMPLE_REGIME", "0");
    let out = cmd.envs(env.iter().copied()).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {env:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The classes among `classes` that `sat` reads unsatisfiable.
fn unsat(fx: &str, classes: &[&str], env: &[(&str, &str)]) -> Vec<String> {
    let path = fixture(fx);
    classes
        .iter()
        .filter(|c| {
            let out = rustdl(&["sat", &path, &format!("{EX}{c}")], env);
            match stdout(&out).trim() {
                "unsat" => true,
                "sat" => false,
                other => panic!("{fx} {c} {env:?}: {other}"),
            }
        })
        .map(|c| (*c).to_string())
        .collect()
}

/// `(fixture, classes asked, flags off, encoding only, both flags = HermiT)`.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);

fn check(cases: &[Case]) {
    for &(fx, classes, off, enc, hermit) in cases {
        assert_eq!(unsat(fx, classes, &[]), off, "{fx}: flags off");
        assert_eq!(unsat(fx, classes, &[E]), enc, "{fx}: encoding only");
        assert_eq!(
            unsat(fx, classes, &[E, R]),
            hermit,
            "{fx}: both flags (HermiT)"
        );
    }
}

const CH: &[&str] = &["G2", "P", "Q", "X", "W", "Mark"];

#[test]
fn the_chain_family_matches_hermit_in_the_lifted_regime() {
    check(&[
        (
            "ch2",
            CH,
            &["G2", "X"],
            &["G2", "X"],
            &["G2", "P", "Q", "X"],
        ),
        (
            "ch3",
            CH,
            &["G2", "X"],
            &["G2", "X"],
            &["G2", "P", "Q", "X"],
        ),
        (
            "ch2_trans",
            CH,
            &["G2", "X"],
            &["G2", "X"],
            &["G2", "P", "Q", "X"],
        ),
    ]);
}

/// `late1`: a chain carries a requirement past the parent. The encoding alone finds `PM`.
#[test]
fn late1_matches_hermit_and_its_control_stays_satisfiable() {
    const L: &[&str] = &["G2", "P", "PM", "Q", "X", "Mark", "N"];
    check(&[
        (
            "late1",
            L,
            &["G2", "P", "Q", "X"],
            &["G2", "P", "PM", "Q", "X"],
            &["G2", "P", "PM", "Q", "X"],
        ),
        ("late1_ctl", L, &[], &[], &[]),
    ]);
}

/// #674: an unrelated `Transitive(:tt)` takes #664's shapes out of the regime.
#[test]
fn an_unrelated_transitive_role_no_longer_leaves_the_regime() {
    check(&[
        ("par1t", &["Q", "A", "P", "K"], &[], &[], &["Q"]),
        (
            "inv1t",
            &["A", "G", "P", "Q", "X", "D", "Y"],
            &["A", "G", "X"],
            &["A", "G", "X"],
            &["A", "G", "P", "Q", "X"],
        ),
        ("nc1t", &["Q", "A", "G"], &[], &[], &["Q"]),
    ]);
}

/// `u∘s ⊑ t`, `Q ≡ ∀t.B ⊓ ∃u.¬B`: `Q` is unsat iff `s` is reflexive, stated as `⊤ ⊑ ∃s.Self`
/// (`refl_self`) or as an axiom (`refl_ax`); satisfiable without (`refl_ctl`). The tableau
/// alone, in every arm.
#[test]
fn a_self_loop_is_a_reflexive_leg() {
    for env in [vec![], vec![E], vec![E, R]] {
        let env: Vec<_> = env.into_iter().chain(NO_WEDGE).collect();
        for (fx, want) in [
            ("refl_self", "unsat"),
            ("refl_ax", "unsat"),
            ("refl_ctl", "sat"),
        ] {
            let out = rustdl(&["sat", &fixture(fx), &format!("{EX}Q")], &env);
            assert_eq!(stdout(&out).trim(), want, "{fx} {env:?}");
        }
    }
}

/// `abox_mid`: `a —r→ y —r→ b` (anonymous `y`, `r ⊑ t`, `t` transitive) and `¬t(a, b)`.
/// `npa_tab`: `r(a, b)`, `r(b, c)`, `¬t(a, c)`. Both inconsistent (`HermiT`); their controls
/// (the negative assertion on another pair) consistent. The tableau alone, in every arm.
#[test]
fn abox_chains_and_negative_assertions_are_read() {
    for env in [vec![], vec![E], vec![E, R]] {
        let env: Vec<_> = env.into_iter().chain(NO_WEDGE).collect();
        for (fx, want) in [
            ("abox_mid", "inconsistent"),
            ("abox_mid_ctl", "consistent"),
            ("npa_tab", "inconsistent"),
            ("npa_tab_ctl", "consistent"),
            ("alias1", "consistent"),
        ] {
            let out = rustdl(&["consistent", &fixture(fx)], &env);
            let text = stdout(&out);
            let line = text.lines().find(|l| !l.starts_with('#')).unwrap_or("");
            assert_eq!(line.trim(), want, "{fx} {env:?}");
        }
    }
}

/// `property-values` asks `¬t(a, c)` with the entailment probe. `pv671d`: only the probe
/// finds `t(a, c)` (`a ∈ ∃t.∃t.{c}`; `q(a, c)` makes the pair a candidate; `t(b, a)` gives
/// `t` its probe family). `pv671b` asserts on `t`, so the query stays encoded too; `pv671`
/// asserts on `r ⊑ t` only, so there is no family, the probe runs unencoded (a late reader),
/// and the answer is the same.
#[test]
fn property_values_uses_the_probe_family() {
    let t_ac = format!("{EX}a\t{EX}t\t{EX}c");
    for (fx, late) in [("pv671d", false), ("pv671b", false), ("pv671", true)] {
        for env in [vec![], vec![E], vec![E, R]] {
            let encoded = !env.is_empty();
            let env: Vec<_> = env.into_iter().chain([TRACE]).collect();
            let out = rustdl(&["property-values", &fixture(fx)], &env);
            assert!(
                stdout(&out).contains(&t_ac),
                "{fx} {env:?}: {}",
                stdout(&out)
            );
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                err.contains("tableau: late unencoded reader"),
                late && encoded,
                "{fx} {env:?}"
            );
            assert_eq!(err.contains("tableau: nonsimple encoding Applied"), encoded);
        }
    }
}

/// Fable's review of #684, F1: an `ABox` collected from the encoding carries a state class
/// for `ClassAssertion(∀n0.C1, i0)`, and `abox_check` asked the input's EL closure about that
/// id, where it named an unrelated unsatisfiable saturator class: a false inconsistency on
/// every surface. `fp62_min` (5 axioms) and `fp242` are consistent (`HermiT`); `fp62_named`
/// puts the restriction behind a name and was right in every arm (the control). Wedge on and
/// off, `consistent` and `classify --json`.
#[test]
fn an_encoded_class_assertion_is_not_read_against_the_input_closure() {
    for fx in ["fp62_min", "fp62_named", "fp242"] {
        for env in [vec![], vec![E], vec![E, R]] {
            for wedge in [false, true] {
                let env: Vec<_> = env
                    .iter()
                    .copied()
                    .chain(if wedge { vec![] } else { NO_WEDGE.to_vec() })
                    .collect();
                let out = rustdl(&["consistent", &fixture(fx)], &env);
                let text = stdout(&out);
                let line = text.lines().find(|l| !l.starts_with('#')).unwrap_or("");
                assert_eq!(line.trim(), "consistent", "{fx} {env:?}");
                let out = rustdl(&["classify", "--json", &fixture(fx)], &env);
                let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(json["consistent"], true, "{fx} {env:?}");
            }
        }
    }
}

/// Fable's review of #684, F2: `property-values` checks `¬t(a, c)` with a raw `∀t.¬{c}` when
/// `t` has no probe family. In `pvh_3hop_stale` the input already wrote that concept
/// (`Z ⊑ ∀t.¬{c}`), so it kept its old pool id and the position scan did not see a late
/// reader: the context stayed encoded, the two intermediate chain edges of
/// `a —r→ y1 —r→ y2 —r→ c` were suppressed, and `t(a, c)` (entailed, `HermiT`) was lost. The
/// reasoner now marks the context itself. `pvh_3hop` (no `Z` axiom) is the control.
#[test]
fn a_query_forall_the_input_already_wrote_runs_unencoded() {
    let t_ac = format!("{EX}a\t{EX}t\t{EX}c");
    for fx in ["pvh_3hop_stale", "pvh_3hop"] {
        for env in [vec![], vec![E], vec![E, R]] {
            let encoded = !env.is_empty();
            let env: Vec<_> = env.into_iter().chain([TRACE]).collect();
            let out = rustdl(&["property-values", &fixture(fx)], &env);
            assert!(
                stdout(&out).contains(&t_ac),
                "{fx} {env:?}: {}",
                stdout(&out)
            );
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(
                err.contains("tableau: late unencoded reader"),
                encoded,
                "{fx} {env:?}"
            );
        }
    }
}

/// `classify` with the wedge off: the main tableau's unsat probes, whose model labels seed
/// the same-tier sweep (a state class there would index past the user classes). Both flags
/// on: `HermiT`'s unsat classes, nothing cut.
#[test]
fn wedge_off_classify_matches_hermit() {
    for (fx, hermit) in [
        ("ch2_trans", &["G2", "P", "Q", "X"][..]),
        ("inv1t", &["A", "G", "P", "Q", "X"]),
        ("late1", &["G2", "P", "PM", "Q", "X"]),
        ("par1t", &["Q"]),
    ] {
        let env: Vec<_> = [E, R].into_iter().chain(NO_WEDGE).collect();
        let path = fixture(fx);
        let out = rustdl(
            &["classify", "--json", "--pair-timeout-ms", "20000", &path],
            &env,
        );
        let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let mut unsat: Vec<String> = j["unsatisfiable"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().trim_start_matches(EX).to_string())
            .collect();
        unsat.sort();
        assert_eq!(unsat, hermit, "{fx}");
        assert_eq!(j["incomplete"], false, "{fx}");
    }
}

/// No state, `Y`, `Z` or probe class in `classify --json` or `realize`.
#[test]
fn no_class_the_encoding_adds_reaches_the_output() {
    for fx in ["ch2_trans", "late1", "npa_tab_ctl", "pv671b", "alias1"] {
        for (args, wedge) in [
            (vec!["classify", "--json"], true),
            (vec!["classify", "--json"], false),
            (vec!["realize"], true),
            (vec!["realize"], false),
        ] {
            let mut args = args.clone();
            let path = fixture(fx);
            args.push(&path);
            let mut env = vec![E, R];
            if !wedge {
                env.extend(NO_WEDGE);
            }
            let out = rustdl(&args, &env);
            assert!(
                !stdout(&out).contains("urn:rustdl-nfa"),
                "{fx} {args:?}: {}",
                stdout(&out)
            );
        }
    }
}
