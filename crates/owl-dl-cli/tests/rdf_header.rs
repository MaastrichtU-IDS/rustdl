//! #853: compare RDF/XML ontology subjects with the corresponding ordinary axioms.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

fn run(file: &str, cmd: &str, args: &[&str]) -> (String, String) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/rdf-header")
        .join(format!("{file}.rdf"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(cmd)
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{file}: {out:?}");
    (
        String::from_utf8(out.stdout).unwrap().trim().to_owned(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn classify(file: &str) -> Value {
    let (out, _) = run(file, "classify", &["--json"]);
    serde_json::from_str(&out).unwrap()
}

#[test]
fn logical_assertions_including_both_orders_of_two_headers() {
    for f in ["assert", "two", "twoFirst", "other", "same", "data"] {
        let v = classify(f);
        assert_eq!(v["consistent"], false, "{f}");
        assert_eq!(v["dropped"], json!({}), "{f}");
        assert_eq!(run(f, "consistent", &[]).0, "inconsistent", "{f}");
    }
}

#[test]
fn ontology_iri_is_also_a_class() {
    let v = classify("sub");
    assert_eq!(
        v["direct_subsumptions"],
        json!([["http://e/o", "http://e/o#B"]])
    );
    assert_eq!(v["completeness_guaranteed"], true);
    assert_eq!(
        run("sub", "subclass", &["http://e/o", "http://e/o#B"]).0,
        "yes"
    );
}

#[test]
fn actual_ontology_annotations_are_harmless() {
    for f in ["decl", "metadata"] {
        let v = classify(f);
        assert_eq!(v["consistent"], true);
        assert_eq!(v["completeness_guaranteed"], true);
        assert_eq!(v["dropped"], json!({}));
    }
}

#[test]
fn ambiguous_values_and_anonymous_headers_are_counted() {
    let key = "RDF/XML: unresolved logical ontology annotations";
    for f in ["unclear", "literal", "anonymous"] {
        let (out, err) = run(f, "classify", &["--json"]);
        let v: Value = serde_json::from_str(&out).unwrap();
        // An anonymous subject may have lost its identity. Do not pin a
        // consistency verdict when the reader cannot reconstruct it.
        if f != "anonymous" {
            assert_eq!(v["consistent"], true, "{f}");
        }
        assert_eq!(v["completeness_guaranteed"], false, "{f}");
        assert_eq!(v["dropped"][key], 1, "{f}: {v}");
        assert!(err.contains(key), "{f}: {err}");
    }
}

#[test]
fn partial_graph_reports_both_sources_and_keeps_recovered_subclass() {
    let v = classify("partial");
    assert_eq!(
        v["direct_subsumptions"],
        json!([["http://e/o", "http://e/o#B"]])
    );
    assert_eq!(v["dropped"]["RDF/XML: unmapped triples"], 1);
    assert_eq!(
        v["dropped"]["RDF/XML: unresolved logical ontology annotations"],
        2
    );
    assert_eq!(v["completeness_guaranteed"], false);
}
