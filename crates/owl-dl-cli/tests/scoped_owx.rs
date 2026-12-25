//! `HermiT` agrees on the scoped and absolute forms. Removing the inner
//! base instead binds #A to the root, changing all three answers.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const ROOT: &str = "http://ex.org/root#A";
const SUB: &str = "http://ex.org/sub#A";
const B: &str = "http://ex.org/B";
const X: &str = "http://ex.org/X";

fn run(file: &str, cmd: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/owx-base")
        .join(format!("{file}.owx"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(cmd)
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{file}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn classify(file: &str, bottom: &[&str], edges: &[(&str, &str)]) {
    let v: Value = serde_json::from_str(&run(file, "classify", &["--json"])).unwrap();
    assert_eq!(v["unsatisfiable"], json!(bottom), "{file}");
    assert_eq!(v["direct_subsumptions"], json!(edges), "{file}");
    assert_eq!(v["completeness_guaranteed"], true);
    assert_eq!(v["dropped"], json!({}));
    assert_eq!(v["incomplete"], false);
}

#[test]
fn nested_base_does_not_empty_the_root_class() {
    for f in ["fp-nested", "fp-absolute"] {
        classify(f, &[], &[(SUB, B)]);
        assert_eq!(run(f, "sat", &[ROOT]), "sat");
        assert!(run(f, "explain", &[ROOT, B]).contains(" : no"));
    }
    classify("fp-root", &[ROOT], &[]);
}

#[test]
fn nested_base_detects_empty_local_class() {
    for f in ["miss-nested", "miss-absolute"] {
        classify(f, &[SUB], &[]);
        assert_eq!(run(f, "sat", &[SUB]), "unsat");
    }
    classify("miss-root", &[], &[(ROOT, B)]);
}

#[test]
fn nested_base_applies_to_role_domain() {
    for f in ["role-nested", "role-absolute"] {
        classify(f, &[], &[(X, B)]);
        assert_eq!(run(f, "subclass", &[X, B]), "yes");
        assert!(run(f, "explain", &[X, B]).contains(" : yes"));
    }
    classify("role-root", &[], &[]);
}

#[test]
fn nested_base_scheme_collision_and_unicode_prefix_in_one_document() {
    let v: serde_json::Value =
        serde_json::from_str(&run("combined", "classify", &["--json"])).unwrap();
    assert_eq!(
        v["unsatisfiable"],
        serde_json::json!(["https://ex.org/local/A"])
    );
    assert_eq!(
        v["direct_subsumptions"],
        serde_json::json!([["http://prefix.org/A", "http://ex.org/B"]])
    );
    assert_eq!(v["dropped"], serde_json::json!({}));
    assert_eq!(v["completeness_guaranteed"], true);
}
