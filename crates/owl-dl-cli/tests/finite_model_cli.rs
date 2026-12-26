#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};
use std::process::Command;

fn run(src: &str, options: &[&str], code: i32) -> String {
    run_with_env(src, options, code, &[])
}

fn run_with_env(src: &str, options: &[&str], code: i32, env: &[(&str, &str)]) -> String {
    let result = invoke(src, options, env);
    assert_eq!(
        result.status.code(),
        Some(code),
        "{src} {options:?} {result:?}"
    );
    String::from_utf8(result.stdout).unwrap()
}

fn invoke(src: &str, options: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    // Each test has a distinct thread name. Avoid platform-specific punctuation.
    let name = std::thread::current().name().unwrap().replace(':', "_");
    let file = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("finite-{}-{name}.owl", std::process::id()));
    std::fs::write(&file, src).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg("finite-model")
        .arg(&file)
        .args(options)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    std::fs::remove_file(file).unwrap();
    result
}
fn json_result(src: &str, query: &[&str], code: i32) -> Value {
    let mut args = vec!["--max-size", "3", "--timeout-ms", "10000", "--json"];
    args.extend(query);
    serde_json::from_str(&run(src, &args, code)).unwrap()
}
#[test]
fn checked_queries_and_model() {
    let src = "Ontology(Declaration(Class(<urn:B>)) ClassAssertion(<urn:A> <urn:a>))";
    for (q, proof) in [
        (&[][..], "consistent"),
        (&["urn:A"][..], "satisfiable"),
        (&["urn:A", "urn:B"][..], "not_subsumed"),
    ] {
        assert_eq!(
            json_result(src, q, 0),
            json!({"outcome":"checked","proof":proof,"size":1})
        );
    }
    let v = json_result(src, &["urn:A", "urn:B", "--model"], 0);
    assert_eq!(v["model"]["classes"]["urn:A"], json!([0]));
    assert_eq!(v["model"]["individuals"]["urn:a"], 0);
    let text = run(
        src,
        &[
            "urn:A",
            "urn:B",
            "--model",
            "--max-size",
            "3",
            "--timeout-ms",
            "10000",
        ],
        0,
    );
    assert!(text.starts_with("checked model of size 1 proves not subsumed\n{"));
}
#[test]
fn open_outcomes() {
    let src = "Ontology(SubClassOf(<urn:A> <urn:B>))";
    assert_eq!(
        json_result(src, &["urn:A", "urn:B"], 3),
        json!({"outcome":"no_model_up_to","max_size":3})
    );
    assert_eq!(
        run(
            src,
            &["urn:A", "urn:B", "--max-size", "1", "--timeout-ms", "10000"],
            3
        ),
        "no model up to size 1. This proves nothing about the query.\n"
    );
    assert_eq!(
        run(src, &["--max-size", "1", "--timeout-ms", "0", "--json"], 3).trim(),
        r#"{"outcome":"limit"}"#
    );
    assert_eq!(
        run(src, &["--max-size", "1", "--timeout-ms", "0"], 3),
        "stopped at search limit. This proves nothing about the query.\n"
    );
    assert!(
        run(
            "Ontology(Import(<urn:missing>))",
            &["--max-size", "1", "--timeout-ms", "10000"],
            3
        )
        .starts_with("unsupported: Import")
    );
}
#[test]
fn partial_input_never_proves_consistency() {
    for src in [
        // F1: the shared reader accepts the completed triples at this boundary.
        r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#"><owl:Ontology rdf:about="urn:test"/><owl:Class rdf:about="urn:A"/>"#,
        r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#"><owl:Class rdf:about="urn:A"/><owl:Class"#,
        "Ontology(Declaration(Class(<urn:A>))",
        "Ontology() Ontology()",
        "Ontology() trailing",
    ] {
        let v = json_result(src, &["--model"], 3);
        assert_eq!(v["outcome"], "unsupported");
        assert!(v["reasons"][0].as_str().unwrap().contains("complete"));
        assert!(v.get("proof").is_none() && v.get("model").is_none());
    }
}
#[test]
fn bad_arguments_and_io() {
    for args in [
        vec![],
        vec!["--max-size", "1"],
        vec!["--timeout-ms", "1"],
        vec!["--max-size", "0", "--timeout-ms", "1"],
        vec!["--max-size", "17", "--timeout-ms", "1"],
        vec!["--max-size", "2", "--timeout-ms", "-1"],
        vec!["--max-size", "2", "--timeout-ms", "1", "A"],
        vec![
            "--max-size",
            "2",
            "--timeout-ms",
            "1",
            "urn:A",
            "urn:B",
            "urn:C",
        ],
    ] {
        assert!(run("Ontology()", &args, 2).is_empty());
    }
    let r = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .args([
            "finite-model",
            "no-such-directory/absent.ofn",
            "--max-size",
            "1",
            "--timeout-ms",
            "1",
        ])
        .output()
        .unwrap();
    assert_eq!(r.status.code(), Some(1));
}

#[test]
fn unsupported_before_timeout() {
    let src = "Ontology(FunctionalObjectProperty(<urn:r>) ClassAssertion(DataSomeValuesFrom(<urn:p> <http://www.w3.org/2001/XMLSchema#integer>) <urn:a>))";
    let out = run(src, &["--json", "--timeout-ms", "0", "--max-size", "1"], 3);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["outcome"], "unsupported");
    assert_eq!(
        v["reasons"],
        json!(["FunctionalObjectProperty", "data restriction"])
    );
}
#[test]
fn data_syntax_is_rejected_before_disabled_conversion() {
    let src = "Prefix(:=<urn:t:>) Ontology(SubDataPropertyOf(:p :q) EquivalentDataProperties(:p :q) DisjointDataProperties(:p :q) FunctionalDataProperty(:p))";
    let out = run_with_env(
        src,
        &["--json", "--max-size", "1", "--timeout-ms", "10000"],
        3,
        &[("RUSTDL_DATA_PROPERTIES", "0")],
    );
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["outcome"], "unsupported");
    for kind in [
        "SubDataPropertyOf",
        "EquivalentDataProperties",
        "DisjointDataProperties",
        "FunctionalDataProperty",
    ] {
        assert!(
            v["reasons"].as_array().unwrap().iter().any(|r| r == kind),
            "{v}"
        );
    }
}

#[test]
fn syntax_screen_precedes_conversion_budget_and_approximation_checks() {
    let src = r#"Prefix(:=<urn:t:>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>) Ontology(
FunctionalDataProperty(:p) DataPropertyAssertion(:p :a "one") DataPropertyAssertion(:p :b "two")
SubClassOf(:A DataSomeValuesFrom(:q DatatypeRestriction(xsd:string xsd:pattern "a+")))
SubClassOf(:B DataSomeValuesFrom(:q DatatypeRestriction(xsd:string xsd:pattern "b+")))
DataPropertyRange(:t DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime))
DataPropertyRange(:t DatatypeRestriction(xsd:dateTime xsd:maxInclusive "2020-01-02T00:00:00"^^xsd:dateTime))
SubClassOf(:C DataSomeValuesFrom(:t xsd:dateTimeStamp)))
"#;
    let out = run_with_env(
        src,
        &["--json", "--max-size", "1", "--timeout-ms", "10000"],
        3,
        &[
            ("RUSTDL_STRING_LANG_WORK", "0"),
            ("RUSTDL_DKEY_DISJOINT_PAIR_CAP", "0"),
            ("RUSTDL_DKEY_DISJOINT_CODE_MIN", "1000000000"),
        ],
    );
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["outcome"], "unsupported");
    assert_eq!(
        v["reasons"],
        json!([
            "DataPropertyAssertion",
            "DataPropertyRange",
            "FunctionalDataProperty",
            "data restriction"
        ])
    );
}

#[test]
fn query_names_must_be_classes() {
    let src = "Prefix(:=<http://ex/#>) Ontology(SubClassOf(:A :B) Declaration(ObjectProperty(:p)) Declaration(NamedIndividual(:i)) Declaration(Datatype(:t)))";
    for missing in [
        "http://ex/#b",
        "http://ex/#p",
        "http://ex/#i",
        "http://ex/#t",
        "http://www.w3.org/2001/XMLSchema#string",
    ] {
        for query in [
            vec![missing],
            vec![missing, "http://ex/#B"],
            vec!["http://ex/#A", missing],
        ] {
            let mut args = vec!["--max-size", "1", "--timeout-ms", "1000", "--json"];
            args.extend(query);
            let result = invoke(src, &args, &[]);
            assert_eq!(result.status.code(), Some(1), "{result:?}");
            assert!(result.stdout.is_empty());
            // A backtrace may follow when RUST_BACKTRACE is set, as in CI.
            let stderr = String::from_utf8(result.stderr).unwrap();
            assert_eq!(
                stderr.lines().next(),
                Some(format!("Error: class IRI not in ontology: {missing}").as_str())
            );
        }
    }
    let src = "Ontology(SubClassOf(<urn:A> ObjectSomeValuesFrom(<urn:p> <urn:B>)))";
    assert_eq!(json_result(src, &["urn:B"], 0)["proof"], "satisfiable");
    assert_eq!(
        json_result(
            "Ontology()",
            &[
                "http://www.w3.org/2002/07/owl#Thing",
                "http://www.w3.org/2002/07/owl#Nothing"
            ],
            0
        )["proof"],
        "not_subsumed"
    );
}

#[test]
fn reserved_names_are_checked_in_context() {
    for body in [
        "ClassAssertion(owl:nothing :a)",
        "Declaration(ObjectProperty(owl:Thing))",
        "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(owl:Thing) :B))",
        "Declaration(Class(owl:topObjectProperty))",
        "Declaration(Class(xsd:string))",
        "Declaration(NamedIndividual(rdf:type))",
        "ObjectPropertyAssertion(:p :a rdfs:Class)",
        "AnnotationAssertion(owl:Nothing :A \"text\")",
    ] {
        let src = format!(
            "Prefix(:=<urn:t:>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>) Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>) Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>) Ontology({body})"
        );
        let v = json_result(&src, &[], 3);
        assert_eq!(v["outcome"], "unsupported");
        assert!(
            v["reasons"][0].as_str().unwrap().contains("reserved IRI"),
            "{body} {v}"
        );
    }
    let src = r#"Ontology(AnnotationAssertion(<http://www.w3.org/2000/01/rdf-schema#label> <urn:A> "label"))"#;
    assert_eq!(json_result(src, &[], 0)["proof"], "consistent");
}

#[test]
fn longest_different_list_bounds_search() {
    let src = "Prefix(:=<urn:t:>) Ontology(DifferentIndividuals(:a :b :c :d :e :f :g :h :i :j :k :l) DifferentIndividuals(:a :m))";
    let out = run(src, &["--max-size", "11", "--timeout-ms", "0", "--json"], 3);
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({"outcome":"no_model_up_to","max_size":11})
    );
    let out = run(
        src,
        &["--max-size", "12", "--timeout-ms", "2000", "--json"],
        0,
    );
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["size"], 12);
}

#[test]
fn wide_disjointness_is_screened_before_conversion() {
    let names = (0..8000)
        .map(|i| format!(":A{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let src = format!("Prefix(:=<urn:t:>) Ontology(DisjointClasses({names}))");
    let out = run(&src, &["--max-size", "1", "--timeout-ms", "0", "--json"], 3);
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap(),
        json!({"outcome":"unsupported","reasons":["DisjointClasses exceeds 1024 operands"]})
    );
}
