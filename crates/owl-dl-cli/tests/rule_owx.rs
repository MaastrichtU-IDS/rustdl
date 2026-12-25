//! One base rule, entities, unused prefixes and standard prefixes in OWL/XML.
//! `HermiT` agrees except on `entity-iri` and `inner-relative`, where the OWL
//! API assigns other IRIs: it gives a reference the IRI it had under an earlier
//! base, and does not resolve a relative base.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const B: &str = "http://ex.org/B";

fn run(file: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/owx-rule")
        .join(format!("{file}.owx"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(args[0])
        .arg(path)
        .args(&args[1..])
        .output()
        .unwrap();
    assert!(out.status.success(), "{file}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn classify(file: &str, empty: &[&str], edges: &[(&str, &str)]) {
    let v: Value = serde_json::from_str(&run(file, &["classify", "--json"])).unwrap();
    assert_eq!(v["consistent"], true, "{file}");
    assert_eq!(v["unsatisfiable"], json!(empty), "{file}");
    assert_eq!(v["direct_subsumptions"], json!(edges), "{file}");
    // `entity-alias` has a data assertion, which is outside the guarantee.
    assert_eq!(
        v["completeness_guaranteed"],
        file != "entity-alias",
        "{file}"
    );
    assert_eq!(v["dropped"], json!({}), "{file}");
    assert_eq!(v["incomplete"], false, "{file}");
}

#[test]
fn references_are_appended_to_every_base() {
    classify("redundant-base", &["http://ex.org/ou/A"], &[]);
    classify("prefix-path", &["http://ex.org/ou/A"], &[]);
    classify("inner-no-separator", &["http://ex.org/subu/A"], &[]);
    classify("fragment-prefix-no-base", &["http://ex.org/onto#A"], &[]);
    // `a/b:c` has no prefix: both classes are the same one.
    classify("path-colon", &[], &[]);
}

#[test]
fn a_relative_inner_base_is_resolved_against_its_parent() {
    classify("inner-relative", &["http://ex.org/dir/sub#A"], &[]);
}

#[test]
fn an_entity_means_its_text_under_each_base() {
    for file in ["ent", "ent-ctl"] {
        classify(file, &[], &[("http://ex.org/root#A", B)]);
        assert_eq!(run(file, &["sat", "http://ex.org/sub#A"]), "sat");
    }
    classify("entity-iri", &["http://ex.org/root#A"], &[]);
    classify("entity-alias", &["urn:x:A"], &[]);
    classify("cdata", &[], &[]);
}

#[test]
fn an_unused_prefix_does_not_stop_the_load() {
    for file in ["unused-prefix", "robotpfx"] {
        classify(file, &[], &[("http://ex.org/o#A", B)]);
    }
    classify("empty-root-base", &[], &[("http://ex.org/A", B)]);
}

#[test]
fn colon_after_non_ascii_text_in_a_fragment() {
    classify("cafe", &[], &[("http://ex.org/o#café:x", B)]);
}

#[test]
fn undeclared_owl_prefix_is_the_standard_one() {
    classify("std-prefix", &["http://ex.org/o#A"], &[]);
}

#[test]
fn empty_iri_element_is_read() {
    classify("empty-iri", &[], &[("http://ex.org/o#A", B)]);
}

#[test]
fn a_dtd_is_read_correctly_or_refused() {
    // `<!ENTITY amp …>` in a comment, and an escaped OWL namespace.
    classify("dtd-comment", &[], &[("http://e/A&B", "http://e/AZB")]);
    classify("ns-reference", &[], &[("http://e/A", "http://e/B")]);
    for (file, feature) in [
        ("attlist-default", "ATTLIST"),
        ("entity-markup", "markup in an entity"),
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../owl-dl-reasoner/tests/fixtures/owx-rule")
            .join(format!("{file}.owx"));
        let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
            .arg("classify")
            .arg(path)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{file}");
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            message.contains(&format!("unsupported DTD feature: {feature}")),
            "{message}"
        );
    }
}
