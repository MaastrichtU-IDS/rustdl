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
//!
//! `int742_decimal_limit`: `i : ≤1 p.decimal[3,5]` with `p(i, 4)` (integer) and `p(i, 4.5)`;
//! `int742_integer_limit`: `i : ≤1 p.integer[3,5]` with `p(i, 4.0)` (decimal) and `p(i, 5)`.
//! Both inconsistent (`HermiT`): #742's copy between the integer and decimal buckets.

#![allow(clippy::unwrap_used)]

use std::process::Command;

fn unsat(env: &[(&str, &str)]) -> Vec<String> {
    unsat_in("enum_range", env)
}

fn unsat_in(fixture: &str, env: &[(&str, &str)]) -> Vec<String> {
    let v = classify(fixture, env);
    let mut u: Vec<String> = v["unsatisfiable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_owned())
        .collect();
    u.sort();
    u
}

fn consistent_in(fixture: &str, env: &[(&str, &str)]) -> bool {
    let v = classify(fixture, env);
    assert_eq!(
        v["incomplete"], false,
        "{fixture}: a cut answer proves nothing"
    );
    v["consistent"].as_bool().unwrap()
}

fn classify(fixture: &str, env: &[(&str, &str)]) -> serde_json::Value {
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
    serde_json::from_slice(&out.stdout).unwrap()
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
/// (not an FP). Pinned on purpose as the switch's only observable. #742's copy between the
/// integer and decimal buckets also decides `C` (the integer `1` copied as a decimal
/// meets `1.0`), so it is switched off here too.
#[test]
fn the_cross_bucket_switch_reverts() {
    assert!(
        unsat_in(
            "shared_intdec",
            &[
                ("RUSTDL_DISJOINT_VALUE_CROSS_BUCKET", "0"),
                ("RUSTDL_DKEY_INT_DECIMAL_COPY", "0"),
            ]
        )
        .is_empty()
    );
}

/// Either switch alone keeps `C` decided: the other check still finds the shared value.
#[test]
fn either_cross_bucket_check_alone_decides_the_shared_value() {
    for key in [
        "RUSTDL_DISJOINT_VALUE_CROSS_BUCKET",
        "RUSTDL_DKEY_INT_DECIMAL_COPY",
    ] {
        assert_eq!(
            unsat_in("shared_intdec", &[(key, "0")]),
            ["http://t/C"],
            "{key}=0"
        );
    }
}

/// #742 on the default path: an integer counts in a decimal limit, and a whole decimal
/// in an integer limit.
#[test]
fn an_integer_and_a_decimal_count_in_each_others_limits() {
    assert!(!consistent_in("int742_decimal_limit", &[]));
    assert!(!consistent_in("int742_integer_limit", &[]));
}

/// The #742 switch reverts to main's answer: each value counts only in its own bucket, a
/// miss again (not an FP). Pinned on purpose as the switch's only observable.
#[test]
fn the_int_decimal_copy_switch_reverts() {
    let off = [("RUSTDL_DKEY_INT_DECIMAL_COPY", "0")];
    assert!(consistent_in("int742_decimal_limit", &off));
    assert!(consistent_in("int742_integer_limit", &off));
}
