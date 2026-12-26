//! Stored certificates for each axiom type, and tampered ones.
#![allow(clippy::unwrap_used)]

use super::*;
use serde_json::{Value, json};

const FIXTURES: &str = include_str!("../../tests/fixtures/finite_model/certificates.json");
const ONTOLOGY: &str = "Prefix(:=<urn:t:>) Ontology(Declaration(Class(:Unused)) SubClassOf(:A :B) ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b))";
const QUERY: [&str; 2] = ["urn:t:B", "urn:t:A"];

fn check(onto: &str, query: &[&str], certificate: &[u8]) -> Value {
    let args = tests::args(query, 1);
    serde_json::to_value(diagnose(&args, onto.as_bytes(), Some(certificate)).unwrap()).unwrap()
}
fn rejects(onto: &str, query: &[&str], certificate: &[u8], reason: &str) {
    assert_eq!(
        check(onto, query, certificate),
        json!({"outcome": "invalid_certificate", "reason": reason})
    );
}
fn certificate() -> Value {
    json!({
        "format": "rustdl-finite-model",
        "version": 1,
        "ontology_sha256": "04dc641cc49e01ff091404b63ec694d2fc3d73b7c77bf4fc44688b98abe29f30",
        "query": QUERY,
        "model": {
            "size": 2,
            "classes": {"urn:t:A": [0], "urn:t:B": [0, 1], "urn:t:Unused": []},
            "properties": {"urn:t:r": [[0, 1]]},
            "individuals": {"urn:t:a": 0, "urn:t:b": 1}
        }
    })
}
fn remove(c: &mut Value, part: &str, name: &str) {
    let old = c["model"][part].as_object_mut().unwrap().remove(name);
    assert!(old.is_some());
}

#[test]
fn every_axiom_type_has_a_valid_and_a_broken_certificate() {
    let cases: Vec<Value> = serde_json::from_str(FIXTURES).unwrap();
    for case in &cases {
        let text = |key: &str| case[key].as_str().unwrap();
        let query: Vec<&str> = (case["valid"]["query"].as_array().unwrap().iter())
            .map(|v| v.as_str().unwrap())
            .collect();
        let out = check(
            text("ontology"),
            &query,
            case["valid"].to_string().as_bytes(),
        );
        let proof = ["consistent", "satisfiable", "not_subsumed"][query.len()];
        assert_eq!(
            out,
            json!({
                "outcome": "checked", "proof": proof,
                "size": case["valid"]["model"]["size"], "model": case["valid"]["model"],
            }),
            "{case}"
        );
        // The document holds this one axiom, so nothing else can fail.
        rejects(
            text("ontology"),
            &query,
            case["broken"].to_string().as_bytes(),
            &format!("{} does not hold", text("axiom")),
        );
    }
    // The logical axioms that the syntax screen accepts.
    let kinds: BTreeSet<&str> = cases.iter().map(|c| c["axiom"].as_str().unwrap()).collect();
    assert_eq!(
        kinds,
        BTreeSet::from([
            "ClassAssertion",
            "DifferentIndividuals",
            "DisjointClasses",
            "EquivalentClasses",
            "EquivalentObjectProperties",
            "InverseObjectProperties",
            "IrreflexiveObjectProperty",
            "NegativeObjectPropertyAssertion",
            "ObjectPropertyAssertion",
            "ObjectPropertyDomain",
            "ObjectPropertyRange",
            "SameIndividual",
            "SubClassOf",
            "SubObjectPropertyOf",
            "SymmetricObjectProperty",
            "TransitiveObjectProperty",
        ])
    );
}

#[test]
fn tampered_certificates_are_rejected() {
    let good = certificate();
    let good_text = good.to_string();
    assert_eq!(
        check(ONTOLOGY, &QUERY, good_text.as_bytes())["proof"],
        "not_subsumed"
    );

    type Case = (fn(&mut Value), &'static str);
    let cases: &[Case] = &[
        // Extensions and elements.
        (
            |c| c["model"]["classes"]["urn:t:B"] = json!([1]),
            "SubClassOf does not hold",
        ),
        (
            |c| c["model"]["properties"]["urn:t:r"] = json!([[1, 0]]),
            "ObjectPropertyAssertion does not hold",
        ),
        (
            |c| c["model"]["individuals"]["urn:t:b"] = json!(0),
            "ObjectPropertyAssertion does not hold",
        ),
        (
            |c| c["model"]["classes"]["urn:t:A"] = json!([0, 1]),
            "no element answers the query",
        ),
        (
            |c| remove(c, "classes", "urn:t:Unused"),
            "missing class urn:t:Unused",
        ),
        (
            |c| remove(c, "properties", "urn:t:r"),
            "missing object property urn:t:r",
        ),
        (
            |c| remove(c, "individuals", "urn:t:a"),
            "missing individual urn:t:a",
        ),
        // Unknown names. A name of another kind and a built-in are unknown too.
        (
            |c| c["model"]["classes"]["urn:t:r"] = json!([]),
            "unknown class urn:t:r",
        ),
        (
            |c| c["model"]["classes"]["http://www.w3.org/2002/07/owl#Thing"] = json!([0]),
            "unknown class http://www.w3.org/2002/07/owl#Thing",
        ),
        (
            |c| c["model"]["properties"]["urn:t:x"] = json!([]),
            "unknown object property urn:t:x",
        ),
        (
            |c| c["model"]["individuals"]["urn:t:x"] = json!(0),
            "unknown individual urn:t:x",
        ),
        // Domain. Shifting by 32 or more would otherwise panic or wrap.
        (
            |c| c["model"]["size"] = json!(0),
            "size 0 is not 1 through 16",
        ),
        (
            |c| c["model"]["size"] = json!(17),
            "size 17 is not 1 through 16",
        ),
        (
            |c| c["model"]["size"] = json!(1),
            "element 1 is outside size 1",
        ),
        (
            |c| c["model"]["classes"]["urn:t:B"] = json!([0, 1, 64]),
            "element 64 is outside size 2",
        ),
        (
            |c| c["model"]["properties"]["urn:t:r"] = json!([[0, 1], [2, 0]]),
            "element 2 is outside size 2",
        ),
        (
            |c| c["model"]["properties"]["urn:t:r"] = json!([[0, 1], [0, 2]]),
            "element 2 is outside size 2",
        ),
        (
            |c| c["model"]["individuals"]["urn:t:b"] = json!(2),
            "element 2 is outside size 2",
        ),
        // Header.
        (|c| c["format"] = json!("other"), "unknown format \"other\""),
        (|c| c["version"] = json!(0), "unsupported version 0"),
        (
            |c| *c = json!({"format": "rustdl-finite-model", "version": 2, "new": []}),
            "unsupported version 2",
        ),
        (
            |c| c["query"] = json!(["urn:t:B"]),
            "made for a different query: [\"urn:t:B\"]",
        ),
        (
            |c| c["ontology_sha256"] = json!("0".repeat(64)),
            "made for a different ontology file",
        ),
    ];
    for (change, reason) in cases {
        let mut c = good.clone();
        change(&mut c);
        rejects(ONTOLOGY, &QUERY, c.to_string().as_bytes(), reason);
    }

    // The same certificate against another query or ontology. Each edit keeps
    // the model a model, so only the comparison with the original can object.
    let different = "made for a different query: [\"urn:t:B\", \"urn:t:A\"]";
    for query in [&[][..], &["urn:t:B"], &["urn:t:B", "urn:t:Unused"]] {
        rejects(ONTOLOGY, query, good_text.as_bytes(), different);
    }
    for onto in [
        ONTOLOGY.replace(" ClassAssertion(:A :a)", ""),
        ONTOLOGY.replace(
            "SubClassOf(:A :B)",
            "SubClassOf(:A :B) ClassAssertion(:B :b)",
        ),
        format!("{ONTOLOGY}\n"),
    ] {
        rejects(
            &onto,
            &QUERY,
            good_text.as_bytes(),
            "made for a different ontology file",
        );
    }

    // Unreadable input. A repeated name would hide the first extension.
    let edit = |from: &str, to: &str| {
        assert!(good_text.contains(from), "{from} in {good_text}");
        good_text.replacen(from, to, 1)
    };
    for (text, part) in [
        (String::new(), "EOF"),
        (good_text[..good_text.len() - 1].to_owned(), "EOF"),
        (format!("{good_text} {{}}"), "trailing characters"),
        ("{}".into(), "missing field `format`"),
        (
            edit("\"size\":2", "\"extra\":0,\"size\":2"),
            "unknown field `extra`",
        ),
        (
            edit("\"version\":1", "\"extra\":0,\"version\":1"),
            "unknown field `extra`",
        ),
        (edit(",\"size\":2", ""), "missing field `size`"),
        (edit("[0,1]", "[0,-1]"), "invalid value"),
        (edit("[[0,1]]", "[[0,1,1]]"), "trailing characters"),
        (
            edit("\"urn:t:A\":[0]", "\"urn:t:A\":[0,1],\"urn:t:A\":[0]"),
            "repeated name urn:t:A",
        ),
        (
            edit("\"urn:t:r\":", "\"urn:t:r\":[],\"urn:t:r\":"),
            "repeated name urn:t:r",
        ),
        (
            edit("\"urn:t:a\":0", "\"urn:t:a\":1,\"urn:t:a\":0"),
            "repeated name urn:t:a",
        ),
    ] {
        let out = check(ONTOLOGY, &QUERY, text.as_bytes());
        assert_eq!(out["outcome"], "invalid_certificate", "{text}");
        let reason = out["reason"].as_str().unwrap();
        assert!(
            reason.starts_with("malformed: ") && reason.contains(part),
            "{part}: {reason}"
        );
    }
}

/// Each certificate names the right file and holds an acceptable model, so
/// only the shared screening of the ontology can stop it.
#[test]
fn partial_or_unsupported_ontology_is_never_valid() {
    let model = Model {
        size: 1,
        classes: [("urn:t:A".to_owned(), [0].into())].into(),
        ..Model::default()
    };
    let nested = format!("{}:A{}", "ObjectComplementOf(".repeat(70), ")".repeat(70));
    for (body, reason) in [
        ("", None),
        ("Import(<urn:missing>)", Some("Import")),
        (
            "FunctionalObjectProperty(:r)",
            Some("FunctionalObjectProperty"),
        ),
        (
            "DisjointClasses(owl:Nothing owl:Nothing)",
            Some("repeated operands"),
        ),
        (
            &format!("SubClassOf({nested} {nested})"),
            Some("nesting exceeds 64"),
        ),
        (
            r#"Annotation(<urn:rustdl:parse:unmapped-triples> "1")"#,
            Some("unmapped"),
        ),
    ] {
        let good = tests::document(&format!("{body} Declaration(Class(:A))"));
        let query = ["urn:t:A"];
        // Without its last parenthesis the document is incomplete.
        for (onto, reason) in [
            (&good[..], reason),
            (&good[..good.len() - 1], Some("complete")),
        ] {
            let saved = certificate::encode(&model, onto.as_bytes(), &query.map(Into::into));
            let out = check(onto, &query, saved.unwrap().as_bytes());
            let Some(reason) = reason else {
                assert_eq!(out["outcome"], "checked", "{out}");
                continue;
            };
            assert_eq!(out["outcome"], "unsupported", "{onto} {out}");
            assert!(
                out["reasons"][0].as_str().unwrap().contains(reason),
                "{out}"
            );
        }
    }
}
