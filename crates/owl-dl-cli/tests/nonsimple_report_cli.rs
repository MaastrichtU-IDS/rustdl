//! #671 PR 1 on the CLI: the `RBox` analysis of non-simple roles, report only. `rustdl
//! nonsimple-report` prints one line; `RUSTDL_NONSIMPLE_REPORT=1` prints the same line once per
//! prepared ontology and changes nothing else.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

const HEAD: &str = "Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/o>
";

/// Writes one fixture to a per-test file (tests run in parallel).
struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str, body: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("rustdl-nonsimple-{}-{tag}.ofn", std::process::id()));
        std::fs::write(&path, format!("{HEAD}{body}\n)\n")).unwrap();
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One `rustdl` call with every inherited `RUSTDL_*` removed and `env` set.
fn run(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars() {
        if key.starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    cmd.envs(env.iter().copied()).args(args).output().unwrap()
}

/// Fable's `lrec3` (a left-recursive chain of length 3, which conversion decomposes) and
/// `symtrans` (a symmetric transitive role, and an inverse pair of transitive roles).
const LREC3: &str = "SubObjectPropertyOf(ObjectPropertyChain(:R :s1 :s2) :R)
SubClassOf(:A ObjectAllValuesFrom(:R :C))
SubClassOf(:A ObjectSomeValuesFrom(:R :B))
SubClassOf(:B ObjectSomeValuesFrom(:s1 :D))
SubClassOf(:D ObjectSomeValuesFrom(:s2 :E0))
SubClassOf(:E0 ObjectComplementOf(:C))";
const SYMTRANS: &str = "SymmetricObjectProperty(:t) TransitiveObjectProperty(:t)
InverseObjectProperties(:p :q) TransitiveObjectProperty(:p) TransitiveObjectProperty(:q)
SubClassOf(:A ObjectSomeValuesFrom(:t :B))
SubClassOf(:A ObjectAllValuesFrom(:t :C))
SubClassOf(:A ObjectComplementOf(:C))
SubClassOf(:A2 ObjectSomeValuesFrom(:p ObjectSomeValuesFrom(:p ObjectAllValuesFrom(:q \
ObjectAllValuesFrom(:q :C)))))
SubClassOf(:A2 ObjectComplementOf(:C))";

#[test]
fn the_report_says_whether_and_why_not() {
    for (tag, body, want) in [
        (
            "lrec3",
            LREC3,
            ["roles=1", "chains=1", "regular=true", "encodable=yes"],
        ),
        (
            "symtrans",
            SYMTRANS,
            ["roles=3", "chains=0", "regular=true", "encodable=yes"],
        ),
        (
            "nonreg",
            "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
             SubObjectPropertyOf(ObjectPropertyChain(:t :u) :s)",
            [
                "chains=2",
                "regular=false",
                "states=0",
                "encodable=non_regular",
            ],
        ),
        (
            "oop",
            "TransitiveObjectProperty(:t) FunctionalObjectProperty(:t)",
            [
                "roles=1",
                "regular=true",
                "state_cap=false",
                "encodable=out_of_profile",
            ],
        ),
        (
            "simple",
            "SubObjectPropertyOf(:r :s) SubClassOf(:A ObjectAllValuesFrom(:s :B))",
            [
                "roles=0",
                "regular=true",
                "states=0",
                "encodable=not_needed",
            ],
        ),
    ] {
        let f = Fixture::new(tag, body);
        let out = run(&["nonsimple-report", f.path()], &[]);
        assert!(out.status.success(), "{tag}: {out:?}");
        let line = String::from_utf8(out.stdout).unwrap();
        assert!(line.starts_with("nonsimple: "), "{tag}: {line}");
        for w in want {
            assert!(
                line.split_whitespace().any(|x| x == w),
                "{tag}: {w} in {line}"
            );
        }
    }
}

/// Report only: with the flag, `classify --json` prints the same stdout, and the line on stderr.
#[test]
fn the_report_flag_changes_no_output() {
    for (tag, body) in [("lrec3_inert", LREC3), ("symtrans_inert", SYMTRANS)] {
        let f = Fixture::new(tag, body);
        // `--pair-timeout-ms 0`: a per-pair cut is timing, and made the two runs differ.
        let off = run(
            &["classify", "--json", "--pair-timeout-ms", "0", f.path()],
            &[],
        );
        let on = run(
            &["classify", "--json", "--pair-timeout-ms", "0", f.path()],
            &[("RUSTDL_NONSIMPLE_REPORT", "1")],
        );
        assert!(off.status.success() && on.status.success(), "{tag}");
        let strip = |o: &Output| -> String {
            // `classify --json` reports its own wall time; everything else must match.
            let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
            let mut v = v;
            strip_timings(&mut v);
            v.to_string()
        };
        assert_eq!(strip(&off), strip(&on), "{tag}");
        let err_on = String::from_utf8_lossy(&on.stderr);
        let err_off = String::from_utf8_lossy(&off.stderr);
        assert!(err_on.contains("nonsimple: "), "{tag}: {err_on}");
        assert!(!err_off.contains("nonsimple: "), "{tag}: {err_off}");
    }
}

fn strip_timings(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            m.retain(|k, _| !k.contains("_ms") && !k.contains("elapsed") && !k.contains("wall"));
            for x in m.values_mut() {
                strip_timings(x);
            }
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(strip_timings),
        _ => {}
    }
}

#[test]
fn regularity_is_an_opt_in_precondition_not_an_inconsistency() {
    // W3C-DL-Ext S1: B < P ≤ A < Q ≤ B. Neither chain alone is cyclic.
    let gap = Fixture::new(
        "rgap",
        "SubObjectPropertyOf(:P :A)
        SubObjectPropertyOf(:Q :B)
        SubObjectPropertyOf(ObjectPropertyChain(:C :B :C) :P)
        SubObjectPropertyOf(ObjectPropertyChain(:A :D) :Q)",
    );
    let normal = run(&["consistent", "--json", gap.path()], &[]);
    assert!(normal.status.success());
    assert!(
        serde_json::from_slice::<serde_json::Value>(&normal.stdout).unwrap()["consistent"] == true
    );
    let strict = run(
        &["consistent", "--require-regular", "--json", gap.path()],
        &[],
    );
    assert!(!strict.status.success());
    assert!(strict.stdout.is_empty());
    assert!(String::from_utf8_lossy(&strict.stderr).contains("non-regular role hierarchy"));
    for (tag, body) in [
        ("recursive", LREC3),
        (
            "eqtrans",
            "SubObjectPropertyOf(:r :s)
        SubObjectPropertyOf(:s :r) SubObjectPropertyOf(ObjectPropertyChain(:r :r) :s)",
        ),
    ] {
        let f = Fixture::new(tag, body);
        assert!(
            run(&["consistent", "--require-regular", f.path()], &[])
                .status
                .success()
        );
    }
}
