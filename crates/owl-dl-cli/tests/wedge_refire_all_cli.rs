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
//! The defaults match `HermiT` on all six: `RUSTDL_WEDGE_EQUAL_PARENT_LABELS` (default on)
//! refuses the blocks behind the misses. The tests of re-firing below turn that guard off.
//!
//! `RUSTDL_WEDGE_REFIRE_ALL=1` (default off) records and re-fires skipped generators.
//! With the guard off, the five single-delivery fixtures match `HermiT` with re-firing on or
//! off: the closure over required fillers gets P, PM, Q and X from `G2`, so their classify
//! answers no longer tell the two apart. The `stacked` diagnostic test checks the per-class
//! flags only for a class still missed.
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
    // On by default since the version after 0.9.0; they answer before the engine under test.
    c.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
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

/// Re-firing alone: the parent-label guard would recover these answers by itself.
const ON: &[(&str, &str)] = &[
    ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0"),
    ("RUSTDL_WEDGE_REFIRE_ALL", "1"),
];

/// With re-firing on and the guard off, the single-delivery fixtures match `HermiT`.
#[test]
fn refire_all_matches_hermit() {
    for &(dir, name) in FIXTURES {
        let v = classify(dir, name, ON);
        assert_eq!(v["consistent"], true, "{name}: {v}");
        assert_eq!(unsat(&v), set(&["G2", "P", "PM", "Q", "X"]), "{name}: {v}");
    }
}

/// The defaults recover every delivery, `stacked` included, and keep the control (#754).
#[test]
fn the_default_matches_hermit() {
    for &(dir, name) in FIXTURES.iter().chain(&[("wedge_refire", "stacked")]) {
        let v = classify(dir, name, &[]);
        assert_eq!(v["consistent"], true, "{name}: {v}");
        assert_eq!(unsat(&v), set(&["G2", "P", "PM", "Q", "X"]), "{name}: {v}");
    }
    let v = classify("nonsimple_tableau", "late1_ctl", &[]);
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(unsat(&v), BTreeSet::new(), "{v}");
}

/// With the guard off the wedge misses P, PM, Q and X again, but each requires an
/// instance of G2, so the closure over required fillers supplies them. The trusted
/// `Sat` signals stay.
#[test]
fn with_the_guard_off_the_closure_still_finds_every_class() {
    for &(dir, name) in FIXTURES {
        let v = classify(dir, name, &[("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0")]);
        assert_eq!(unsat(&v), set(&["G2", "P", "PM", "Q", "X"]), "{name}: {v}");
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

/// With the guard off, a second delivery (#754) leaves a strict subset block (#661).
/// The validator must flag each class that re-firing alone still misses.
#[test]
fn stacked_delivery_is_detected_even_with_refiring() {
    let v = classify(
        "wedge_refire",
        "stacked",
        &[
            ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0"),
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

/// Original #794 review fixtures (6da694d). Only the three return rules
/// and their side conditions differ from stacked.ofn. Preserve axiom order.
#[test]
fn three_rewritten_returns_match_hermit() {
    let source = include_str!("fixtures/wedge_refire/stacked.ofn").replace("\r\n", "\n");
    let original = "SubClassOf(:T3 ObjectAllValuesFrom(ObjectInverseOf(:k) :T2))
SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))
SubClassOf(:T1 ObjectAllValuesFrom(ObjectInverseOf(:k) :T0))
";
    assert_eq!(source.matches(original).count(), 1);
    let path = std::env::temp_dir().join(format!("rustdl-754-review-{}.ofn", std::process::id()));
    for (name, rules) in [
        ("adv1_conj", "SubClassOf(ObjectIntersectionOf(:T3 :K2) ObjectAllValuesFrom(ObjectInverseOf(:k) :T2))
SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))
SubClassOf(ObjectIntersectionOf(:T1 :K0) ObjectAllValuesFrom(ObjectInverseOf(:k) :T0))
"),
        ("adv2b_disj", "SubClassOf(:T3 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T2 :Z)))
SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))
SubClassOf(:T1 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T0 :Z)))
Declaration(Class(:Z))
DisjointClasses(:Z :K0)
DisjointClasses(:Z :K1)
DisjointClasses(:Z :U0)
"),
        ("adv3_atmost", "SubClassOf(:T3 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T2) ObjectMaxCardinality(1 ObjectInverseOf(:k))))
SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T1) ObjectMaxCardinality(1 ObjectInverseOf(:k))))
SubClassOf(:T1 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T0) ObjectMaxCardinality(1 ObjectInverseOf(:k))))
"),
        ("adv7_parentconj", "SubClassOf(ObjectIntersectionOf(:K1 ObjectSomeValuesFrom(:k :T3)) :T2)
SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) :T1)
SubClassOf(ObjectIntersectionOf(:U0 ObjectSomeValuesFrom(:k :T1)) :T0)
"),
        ("adv2_disj", "SubClassOf(:T3 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T2 :Z)))
SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))
SubClassOf(:T1 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T0 :Z)))
Declaration(Class(:Z))
SubClassOf(:Z <http://www.w3.org/2002/07/owl#Nothing>)
"),
    ] {
        let mut expected = set(&["G2", "P", "PM", "Q", "X"]);
        if name == "adv2_disj" {
            // This variant makes Z itself empty.
            expected.insert("Z".to_owned());
        }
        std::fs::write(&path, source.replace(original, rules)).unwrap();
        for refire in ["0", "1"] {
            let v = classify_path(&path, &[
                ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                ("RUSTDL_WEDGE_REFIRE_ALL", refire),
            ]);
            assert_eq!(v["consistent"], true, "{name} refire={refire}");
            assert_eq!(unsat(&v), expected, "{name} refire={refire}");
        }
    }
    std::fs::remove_file(path).unwrap();
}

/// #754, #661: only the constrained return rules empty all five classes.
/// Check their satisfiable controls under both cache and refire settings.
#[test]
fn stacked_return_obligations_and_controls() {
    let source = include_str!("fixtures/wedge_refire/stacked.ofn");
    let rung = "SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))";
    assert_eq!(source.matches(rung).count(), 1);
    let path = std::env::temp_dir().join(format!("rustdl-754-returns-{}.ofn", std::process::id()));
    for (positive, from, to) in [
        (
            "SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))",
            ":K1",
            ":Z",
        ),
        (
            "DisjointClasses(:K0 :Z) SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
            "DisjointClasses(:K0 :Z) ",
            "",
        ),
        (
            "SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T1) ObjectMaxCardinality(1 ObjectInverseOf(:k))))",
            "Cardinality(1",
            "Cardinality(2",
        ),
        (
            "SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) :T1)",
            ":K0",
            ":Z",
        ),
        // The two edges count toward the same inverse maximum only
        // when the generating edge is oriented correctly.
        (
            "Declaration(ObjectProperty(:witness))
Declaration(ObjectProperty(:bound))
SubObjectPropertyOf(:k :bound)
SubObjectPropertyOf(:witness :bound)
SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:witness) :T1) ObjectMaxCardinality(1 ObjectInverseOf(:bound))))",
            "SubObjectPropertyOf(:k :bound)",
            "SubObjectPropertyOf(ObjectInverseOf(:k) :bound)",
        ),
        // n2b
        (
            "DisjointClasses(:K0 :Z) SubClassOf(ObjectSomeValuesFrom(:k :T2) ObjectUnionOf(:T1 :Z))",
            "DisjointClasses(:K0 :Z) ",
            "",
        ),
        // n2
        (
            "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) ObjectUnionOf(:T1 :Z))",
            "DisjointClasses(:K0 :Z) ",
            "",
        ),
        // n1
        (
            "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
            "DisjointClasses(:K0 :Z) ",
            "",
        ),
        // n1b
        (
            "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:K1 :T2) ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
            "DisjointClasses(:K0 :Z) ",
            "",
        ),
    ] {
        for (replacement, expected) in [
            (positive.to_owned(), set(&["G2", "P", "PM", "Q", "X"])),
            (positive.replace(from, to), set(&[])),
        ] {
            let text = source.replace(rung, &format!("Declaration(Class(:Z)) {replacement}"));
            std::fs::write(&path, text).unwrap();
            for refire in ["0", "1"] {
                for caches in ["0", "1"] {
                    let v = classify_path(
                        &path,
                        &[
                            ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                            ("RUSTDL_WEDGE_REFIRE_ALL", refire),
                            ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
                            ("RUSTDL_WEDGE_BLOCK_WITNESS", caches),
                            ("RUSTDL_WEDGE_BLOCK_MEMO", caches),
                        ],
                    );
                    assert_eq!(v["consistent"], true);
                    assert_eq!(
                        unsat(&v),
                        expected,
                        "{replacement} refire={refire} caches={caches}"
                    );
                }
            }
        }
    }
    std::fs::remove_file(path).unwrap();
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

/// #808: disable pair and global timeouts and use an external watchdog to
/// cut a hung process short. Other budgets can still mark a run incomplete
/// under load, so check the named class answers from the net.
#[test]
fn parent_guard_finishes_recursive_generators() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    for (name, sub) in [("g363n-case-00292", "C6"), ("g363u-case-00604", "C3")] {
        for refire in ["0", "1"] {
            let path = format!(
                "{}/../../tests/soundness-net/cases/{name}.ofn",
                env!("CARGO_MANIFEST_DIR")
            );
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
            for (key, _) in std::env::vars() {
                if key.starts_with("RUSTDL_") {
                    cmd.env_remove(key);
                }
            }
            // On by default since the version after 0.9.0; they answer before the engine under test.
            cmd.env("RUSTDL_SHARED_MODEL", "0")
                .env("RUSTDL_SAT_INVERSE", "0");
            let mut child = cmd
                .args([
                    "classify",
                    "--json",
                    "--pair-timeout-ms",
                    "0",
                    "--global-timeout-ms",
                    "0",
                ])
                .arg(path)
                .env("RAYON_NUM_THREADS", "1")
                .env("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1")
                .env("RUSTDL_WEDGE_REFIRE_ALL", refire)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let start = Instant::now();
            while child.try_wait().unwrap().is_none() {
                if start.elapsed() > Duration::from_secs(30) {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{name} refire={refire} exceeded 30 seconds");
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{name} refire={refire}");
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(v["consistent"], true);
            assert_eq!(v["unsatisfiable"], serde_json::json!([]));
            // The universal case also has edges into both Thing equivalents.
            let expected = serde_json::json!([
                format!("http://gen.rustdl/o#{sub}"),
                "http://gen.rustdl/o#C0"
            ]);
            assert!(
                v["direct_subsumptions"]
                    .as_array()
                    .unwrap()
                    .contains(&expected),
                "{name} refire={refire}"
            );
        }
    }
}
