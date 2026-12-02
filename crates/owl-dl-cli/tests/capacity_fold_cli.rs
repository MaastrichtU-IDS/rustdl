//! #645: the data-capacity fold under its flags, through the shipped binary (the flags are
//! read from the environment, which in-process tests cannot set per test).
//!
//! `enum_range`: `Range(d, {1, 2})` with `DisjointClasses(C, ≤2 d)`. `≤2 d` always holds,
//! so `C` is unsat (`HermiT`); before the fold, classify trusted the wedge's `Sat`. `Y ⊑ ≥2
//! d` stays satisfiable: the range has exactly two values.
//!
//! `shared_intdec`: `DisjointDataProperties(d, e)` with `hasValue(d, 1) ⊓ hasValue(e, 1.0)`
//! (`C`, one value: unsat, `HermiT`) and `hasValue(e, 1.5)` (`Y`, satisfiable): the
//! shared-value check across the integer and decimal buckets (#645 (C)).

#![allow(clippy::unwrap_used)]

use std::process::Command;

fn unsat(env: &[(&str, &str)]) -> Vec<String> {
    unsat_in("enum_range", env)
}

fn unsat_in(fixture: &str, env: &[(&str, &str)]) -> Vec<String> {
    let path = format!(
        "{}/tests/fixtures/capacity_fold/{fixture}.ofn",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .envs(env.iter().copied())
        // A generous pair budget: a cut (a slow debug binary under parallel tests) can
        // only miss, and these tests assert what is found.
        .args(["classify", "--pair-timeout-ms", "10000", "--json", &path])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut u: Vec<String> = v["unsatisfiable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect();
    u.sort();
    u
}

#[test]
fn the_fold_decides_on_the_default_path() {
    assert_eq!(unsat(&[]), ["http://t/C"]);
}

/// With the enumeration seeding off, the enumeration keys are still collected for the
/// fold (as for #589's split-risk count).
#[test]
fn the_fold_decides_with_the_enumeration_seeding_off() {
    assert_eq!(unsat(&[("RUSTDL_DKEY_ONEOF_SEED", "0")]), ["http://t/C"]);
}

/// The kill switch reverts to the pre-#645 answer (a miss, not an FP). This pins a miss on
/// purpose, as the only observable of the switch: if another engine comes to decide `C`,
/// pick another witness rather than flip the assertion.
#[test]
fn the_kill_switch_reverts() {
    assert!(unsat(&[("RUSTDL_DKEY_CAPACITY_FOLD", "0")]).is_empty());
}

#[test]
fn a_value_shared_across_buckets_clashes() {
    assert_eq!(unsat_in("shared_intdec", &[]), ["http://t/C"]);
}

/// The (C) switch reverts to the integer-only compare: `1` against `1.0` is a miss again
/// (not an FP). Pinned on purpose as the switch's only observable.
#[test]
fn the_cross_bucket_switch_reverts() {
    assert!(
        unsat_in(
            "shared_intdec",
            &[("RUSTDL_DISJOINT_VALUE_CROSS_BUCKET", "0")]
        )
        .is_empty()
    );
}
