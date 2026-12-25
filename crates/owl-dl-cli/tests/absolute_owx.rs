//! #849: all three spellings of each fixture must match the same `HermiT` answer.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const A: &str = "urn:example:A";
const OTHER: &str = "http://ex.org/ns/example:A";
const B: &str = "http://ex.org/B";
const X: &str = "http://ex.org/X";
const FORMS: [&str; 3] = ["collision", "renamed", "explicit"];

fn run(file: &str, cmd: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/owx-absolute")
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
    assert_eq!(v["consistent"], true, "{file}");
    assert_eq!(v["unsatisfiable"], json!(bottom), "{file}");
    assert_eq!(v["direct_subsumptions"], json!(edges), "{file}");
    assert_eq!(v["completeness_guaranteed"], true);
    assert_eq!(v["dropped"], json!({}));
    assert_eq!(v["incomplete"], false);
}

#[test]
fn scheme_collision_does_not_make_ontology_inconsistent() {
    for form in FORMS {
        let f = format!("inconsistent-{form}");
        classify(&f, &[B, A], &[]);
        assert_eq!(run(&f, "consistent", &[]), "consistent");
    }
}

#[test]
fn scheme_collision_does_not_empty_the_prefix_expansion() {
    for form in FORMS {
        let f = format!("fp-{form}");
        classify(&f, &[], &[(A, B)]);
        assert_eq!(run(&f, "sat", &[OTHER]), "sat");
        assert!(run(&f, "explain", &[OTHER, B]).contains(" : no"));
    }
}

#[test]
fn scheme_collision_preserves_empty_absolute_class() {
    for form in FORMS {
        let f = format!("miss-{form}");
        classify(&f, &[A], &[]);
        assert_eq!(run(&f, "sat", &[A]), "unsat");
    }
}

#[test]
fn scheme_collision_preserves_property_domain() {
    for form in FORMS {
        let f = format!("role-{form}");
        classify(&f, &[], &[(X, B)]);
        assert_eq!(run(&f, "subclass", &[X, B]), "yes");
    }
}
