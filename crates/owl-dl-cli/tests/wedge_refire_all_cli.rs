//! #754: the wedge does not expand a node that was blocked when its `∃`/`≥` fired and is
//! unblocked later, on a pool without nominals (#376's re-fire of a blocked skip runs only
//! under `RUSTDL_WEDGE_NN_GUARD`, which is inert without nominals). The wedge's `Sat` then
//! rests on a graph that is not a model, and classify trusts it.
//!
//! | fixture | shape | `HermiT` unsat |
//! |---|---|---|
//! | `nonsimple_tableau/late1` | role chains; a 31-step `u` ladder delivers `U0` late | G2 P PM Q X |
//! | `late1_enc` | `late1` through the #671 encoding, chains dropped: plain ALCI | G2 P PM Q X |
//! | `vA_min`, `vB_inv` | `late1_enc` variants (#753 review) | G2 P PM Q X |
//! | `advR` | `vA_min` with the ladder's generator on a role range (`rc ⊑ r`, `range(rc) ⊑ ∃u.L0`) (#757 review) | G2 P PM Q X |
//! | `stacked` | `vA_min` with a second four-edge ladder and a strict subset block (#661) | G2 P PM Q X |
//!
//! `RUSTDL_WEDGE_REFIRE_ALL=1` (default off) records and re-fires skipped generators.
//! With default blocking, the five single-delivery fixtures match `HermiT` with it on and report only `G2`
//! with it off. A labels-only wake-up also passes those five, including `advR` (#757).
//! On `stacked`, re-firing alone still misses P, PM, Q and X. The diagnostic test
//! enables block validation to check the per-class flags while the miss persists.
//! The helper removes every inherited `RUSTDL_*` variable.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::process::Command;

fn classify(dir: &str, name: &str, env: &[(&str, &str)]) -> serde_json::Value {
    let path = format!(
        "{}/tests/fixtures/{dir}/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    );
    classify_path(std::path::Path::new(&path), env)
}

fn classify_path(path: &std::path::Path, env: &[(&str, &str)]) -> serde_json::Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    let out = c
        .args(["classify", "--json", "--pair-timeout-ms", "1000"])
        .arg(path)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{}: {e}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn unsat(v: &serde_json::Value) -> BTreeSet<String> {
    v["unsatisfiable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let s = c.as_str().unwrap();
            s.rsplit('#').next().unwrap_or(s).to_string()
        })
        .collect()
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_string()).collect()
}

const FIXTURES: &[(&str, &str)] = &[
    ("nonsimple_tableau", "late1"),
    ("wedge_refire", "late1_enc"),
    ("wedge_refire", "vA_min"),
    ("wedge_refire", "advR"),
    ("wedge_refire", "vB_inv"),
];

const ON: &[(&str, &str)] = &[("RUSTDL_WEDGE_REFIRE_ALL", "1")];

/// With the flag on, the single-delivery fixtures match `HermiT`.
#[test]
fn refire_all_matches_hermit() {
    for &(dir, name) in FIXTURES {
        let v = classify(dir, name, ON);
        assert_eq!(v["consistent"], true, "{name}: {v}");
        assert_eq!(unsat(&v), set(&["G2", "P", "PM", "Q", "X"]), "{name}: {v}");
    }
}

/// Default off: main's answer, the miss, signalled only by the generic trusted-`Sat`
/// signals. When the default flips, this test flips with it.
#[test]
fn the_default_keeps_the_miss_and_signals_it() {
    for &(dir, name) in FIXTURES {
        let v = classify(dir, name, &[]);
        assert_eq!(unsat(&v), set(&["G2"]), "{name}: {v}");
        assert_eq!(v["completeness_guaranteed"], false, "{name}: {v}");
        assert!(
            v["trusted_sat_refutations"].as_u64().unwrap() > 0,
            "{name}: {v}"
        );
    }
}

/// `late1_ctl` (no unsatisfiable class for `HermiT`) keeps its answer with the flag on.
#[test]
fn refire_all_keeps_the_control() {
    let v = classify("nonsimple_tableau", "late1_ctl", ON);
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(unsat(&v), BTreeSet::new(), "{v}");
}

/// A second delivery (#754) leaves a strict subset block (#661). Until classification
/// recovers the entailments, the validator must flag each missed class.
#[test]
fn stacked_delivery_is_detected_even_with_refiring() {
    let v = classify(
        "wedge_refire",
        "stacked",
        &[
            ("RUSTDL_WEDGE_REFIRE_ALL", "1"),
            ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
        ],
    );
    assert_eq!(v["consistent"], true);
    let expected = set(&["G2", "P", "PM", "Q", "X"]);
    let found = unsat(&v);
    assert!(found.contains("G2") && found.is_subset(&expected), "{v}");
    if found != expected {
        assert_eq!(v["completeness_guaranteed"], false);
        let validation = &v["wedge_block_validation"];
        assert!(validation["invalid"].as_u64().unwrap() > 0);
        let flagged = validation["flagged_sat_classes"].as_array().unwrap();
        for name in expected.difference(&found) {
            let iri = format!("http://ex/#{name}");
            assert!(flagged.iter().any(|c| c == &iri), "unflagged {name}: {v}");
        }
    }
}

/// #754, #661: conjunctions, disjunction and a forced identification.
/// Each control breaks the return path. Expected sets from `HermiT`
/// via ROBOT 1.9.11, classifying each rewrite of the same fixture.
#[test]
fn scoped_guard_handles_stacked_returns() {
    let source = include_str!("fixtures/wedge_refire/stacked.ofn");
    let rung = "SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))";
    assert_eq!(source.matches(rung).count(), 1);
    let five = set(&["G2", "P", "PM", "Q", "X"]);
    let none = BTreeSet::new();
    for (replacement, expected) in [
        (
            "SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))",
            &five,
        ),
        (
            "SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) :T1)",
            &five,
        ),
        (
            "SubClassOf(ObjectIntersectionOf(:T2 :K0) ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))",
            &none,
        ),
        ("SubClassOf(:T2 ObjectAllValuesFrom(:k :T1))", &none),
        (
            "Declaration(Class(:Z)) DisjointClasses(:Z :K0) SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
            &five,
        ),
        (
            "Declaration(Class(:Z)) SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
            &none,
        ),
        (
            "SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T1) ObjectMaxCardinality(1 ObjectInverseOf(:k))))",
            &five,
        ),
        (
            "SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T1) ObjectMaxCardinality(2 ObjectInverseOf(:k))))",
            &none,
        ),
    ] {
        let path =
            std::env::temp_dir().join(format!("rustdl-754-returns-{}.ofn", std::process::id()));
        std::fs::write(&path, source.replace(rung, replacement)).unwrap();
        for caches in ["0", "1"] {
            for refire in ["0", "1"] {
                let v = classify_path(
                    &path,
                    &[
                        ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                        ("RUSTDL_WEDGE_REFIRE_ALL", refire),
                        ("RUSTDL_WEDGE_BLOCK_WITNESS", caches),
                        ("RUSTDL_WEDGE_BLOCK_MEMO", caches),
                        ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
                    ],
                );
                assert_eq!(v["consistent"], true);
                assert_eq!(
                    &unsat(&v),
                    expected,
                    "{replacement}, caches={caches}, refire={refire}: {v}"
                );
                assert_eq!(
                    v["wedge_block_validation"]["invalid"], 0,
                    "{replacement}: {v}"
                );
            }
        }
        std::fs::remove_file(path).unwrap();
    }
}

/// #754, #661: the scoped guard and generation schedule recover both deliveries.
/// Check the cached and uncached paths against the same `HermiT` results.
#[test]
fn scoped_parent_guard_recovers_stacked_delivery() {
    for refire in ["0", "1"] {
        for caches in ["1", "0"] {
            let flags = [
                ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                ("RUSTDL_WEDGE_REFIRE_ALL", refire),
                ("RUSTDL_WEDGE_BLOCK_WITNESS", caches),
                ("RUSTDL_WEDGE_BLOCK_MEMO", caches),
                ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
            ];
            for &(dir, name) in FIXTURES.iter().chain(&[("wedge_refire", "stacked")]) {
                let v = classify(dir, name, &flags);
                assert_eq!(v["wedge_block_validation"]["invalid"], 0, "{name}: {v}");
                assert_eq!(v["consistent"], true, "{name}: {v}");
                assert_eq!(unsat(&v), set(&["G2", "P", "PM", "Q", "X"]), "{name}: {v}");
            }
            let control = classify("nonsimple_tableau", "late1_ctl", &flags);
            let validation = &control["wedge_block_validation"];
            assert!(validation["sat_exits"].as_u64().unwrap() > 0);
            assert_eq!(validation["validated"], validation["sat_exits"]);
            assert_eq!(control["consistent"], true);
            assert!(unsat(&control).is_empty());
        }
    }
}
