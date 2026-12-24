//! `HermiT` gives the same hierarchy for shared and duplicated list heads.
//! Check both consumers: the one lost by the raw reader can vary by run.
#![allow(clippy::unwrap_used)]
use serde_json::Value;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const NS: &str = "http://gen.rustdl/o#";
const DANGLING: &str =
    r##"<owl:Class rdf:about="#X"><rdfs:subClassOf rdf:nodeID="missing"/></owl:Class>"##;

fn document(shared: bool, chain: bool, extra: &str) -> String {
    let (a, b) = if chain { ("r", "s") } else { ("A", "B") };
    let list = |id: &str| {
        format!(
            r##"
<rdf:Description rdf:nodeID="{id}">
  <rdf:first rdf:resource="#{a}"/>
  <rdf:rest><rdf:Description>
    <rdf:first rdf:resource="#{b}"/>
    <rdf:rest rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/>
  </rdf:Description></rdf:rest>
</rdf:Description>"##
        )
    };
    let second = if shared { "l" } else { "m" };
    let axioms = if chain {
        format!(
            r##"
<owl:ObjectProperty rdf:about="#r"/>
<owl:ObjectProperty rdf:about="#s"/>
<owl:Class rdf:about="#C"/>
<owl:Class rdf:about="#D"/>
<owl:Class rdf:about="#X"><rdfs:subClassOf><owl:Restriction>
  <owl:onProperty rdf:resource="#r"/>
  <owl:someValuesFrom><owl:Restriction>
    <owl:onProperty rdf:resource="#s"/>
    <owl:someValuesFrom rdf:resource="#Y"/>
  </owl:Restriction></owl:someValuesFrom>
</owl:Restriction></rdfs:subClassOf></owl:Class>
<owl:ObjectProperty rdf:about="#t"><owl:propertyChainAxiom rdf:nodeID="l"/><rdfs:domain rdf:resource="#C"/></owl:ObjectProperty>
<owl:ObjectProperty rdf:about="#u"><owl:propertyChainAxiom rdf:nodeID="{second}"/><rdfs:domain rdf:resource="#D"/></owl:ObjectProperty>"##
        )
    } else {
        format!(
            r##"
<owl:Class rdf:about="#A"/>
<owl:Class rdf:about="#B"/>
<owl:Class rdf:about="#X"><rdfs:subClassOf><owl:Class><owl:intersectionOf rdf:nodeID="l"/></owl:Class></rdfs:subClassOf></owl:Class>
<owl:Class rdf:about="#Y"><rdfs:subClassOf><owl:Class><owl:intersectionOf rdf:nodeID="{second}"/></owl:Class></rdfs:subClassOf></owl:Class>"##
        )
    };
    format!(
        r##"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
  xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#"
  xmlns:owl="http://www.w3.org/2002/07/owl#" xml:base="http://gen.rustdl/o">
<owl:Ontology rdf:about="http://gen.rustdl/o"/>
<owl:Class rdf:about="#Y"/>
{}{}
{axioms}
{extra}
</rdf:RDF>"##,
        list("l"),
        if shared { String::new() } else { list("m") }
    )
}

fn run(xml: &str, cmd: &str, args: &[&str]) -> Output {
    static N: AtomicUsize = AtomicUsize::new(0);
    let file = std::env::temp_dir().join(format!(
        "rustdl-lists-{}-{}.rdf",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&file, xml).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(cmd)
        .arg(&file)
        .args(args)
        .output()
        .unwrap();
    std::fs::remove_file(file).unwrap();
    out
}

fn classify(xml: &str) -> Value {
    let out = run(xml, "classify", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["completeness_guaranteed"], true);
    assert_eq!(json["incomplete"], false);
    assert_eq!(json["consistent"], true);
    json
}

fn pairs(json: &Value, expected: &[(&str, &str)]) {
    let actual = json["direct_subsumptions"].as_array().unwrap();
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (a, b) in expected {
        assert!(actual.contains(&serde_json::json!([format!("{NS}{a}"), format!("{NS}{b}")])));
    }
}

#[test]
fn shared_intersection_keeps_both_subclass_axioms() {
    for shared in [false, true] {
        pairs(
            &classify(&document(shared, false, "")),
            &[("X", "A"), ("X", "B"), ("Y", "A"), ("Y", "B")],
        );
    }
}

#[test]
fn shared_disjoint_intersection_empties_both_classes() {
    for shared in [false, true] {
        let xml = document(
            shared,
            false,
            r##"<owl:Class rdf:about="#A"><owl:disjointWith rdf:resource="#B"/></owl:Class>"##,
        );
        let json = classify(&xml);
        let bot = json["unsatisfiable"].as_array().unwrap();
        assert_eq!(bot.len(), 2);
        for c in ["X", "Y"] {
            let iri = format!("{NS}{c}");
            assert!(bot.contains(&Value::String(iri.clone())));
            let out = run(&xml, "sat", &[&iri]);
            assert_eq!(out.stdout, b"unsat\n");
        }
    }
}

#[test]
fn shared_property_chain_keeps_both_domains() {
    for shared in [false, true] {
        let xml = document(shared, true, "");
        pairs(&classify(&xml), &[("X", "C"), ("X", "D")]);
        for c in ["C", "D"] {
            let args = [&*format!("{NS}X"), &*format!("{NS}{c}")];
            assert_eq!(run(&xml, "subclass", &args).stdout, b"yes\n");
            let out = run(&xml, "explain", &args);
            assert!(
                String::from_utf8_lossy(&out.stdout).contains(" : yes"),
                "{out:?}"
            );
        }
    }
}

fn partial(xml: &str) -> Value {
    let out = run(xml, "classify", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("RDF/XML: unmapped"),
        "{out:?}"
    );
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json["completeness_guaranteed"], false);
    assert_eq!(json["incomplete"], false);
    json
}

#[test]
fn incomplete_rdf_preserves_answers_and_counts_unmapped_triples() {
    for shared in [false, true] {
        let xml = document(shared, false, DANGLING);
        let json = partial(&xml);
        assert_eq!(json["dropped"]["RDF/XML: unmapped triples"], 1);
        pairs(&json, &[("X", "A"), ("X", "B"), ("Y", "A"), ("Y", "B")]);
        let out = run(&xml, "subclass", &[&format!("{NS}X"), &format!("{NS}A")]);
        assert_eq!(out.stdout, b"yes\n");
        assert!(String::from_utf8_lossy(&out.stderr).contains("RDF/XML: unmapped"));
    }
    let xml = document(
        false,
        false,
        &format!("{DANGLING}{}", DANGLING.replace("missing", "other")),
    );
    assert_eq!(partial(&xml)["dropped"]["RDF/XML: unmapped triples"], 2);
}

#[test]
fn undeclared_string_metadata_on_schema_entities() {
    let identifier = r##"<owl:Class rdf:about="#X" xmlns:dc="http://example.org/metadata/">
        <dc:identifier>X</dc:identifier></owl:Class>
        <owl:Ontology rdf:about="http://gen.rustdl/o" xmlns:dc="http://example.org/metadata/">
        <dc:identifier>example.owl</dc:identifier></owl:Ontology>
        <rdfs:Datatype rdf:about="#D" xmlns:dc="http://example.org/metadata/">
        <dc:identifier>D</dc:identifier></rdfs:Datatype>
        <owl:ObjectProperty rdf:about="#prop" xmlns:dc="http://example.org/metadata/">
        <rdf:type rdf:resource="http://www.w3.org/2002/07/owl#SymmetricProperty"/>
        <rdf:type rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#Property"/>
        <dc:identifier xml:lang="en">prop</dc:identifier></owl:ObjectProperty>"##;
    for shared in [false, true] {
        let xml = document(shared, false, identifier);
        pairs(
            &classify(&xml),
            &[("X", "A"), ("X", "B"), ("Y", "A"), ("Y", "B")],
        );
        // Even a single logical leftover must prevent a completeness claim.
        let xml = document(shared, false, &format!("{identifier}{DANGLING}"));
        assert_eq!(partial(&xml)["dropped"]["RDF/XML: unmapped triples"], 1);
    }

    // An ambiguous subject or property cannot be rescued as metadata.
    for extra in [
        r##"<owl:NamedIndividual rdf:about="#X"/>"##,
        r##"<owl:Class rdf:about="#A"><rdfs:subClassOf><owl:Restriction>
            <owl:onProperty rdf:resource="http://example.org/metadata/identifier"/>
            <owl:hasValue>X</owl:hasValue>
        </owl:Restriction></rdfs:subClassOf></owl:Class>"##,
    ] {
        let xml = document(false, false, &format!("{identifier}{extra}"));
        partial(&xml);
    }
}

#[test]
fn disconnected_restriction_is_reported_as_a_structure() {
    let extra = r##"<owl:ObjectProperty rdf:about="#p"/>
      <owl:Restriction><owl:onProperty rdf:resource="#p"/>
      <owl:someValuesFrom rdf:resource="#A"/></owl:Restriction>"##;
    let json = partial(&document(false, false, extra));
    assert_eq!(json["dropped"]["RDF/XML: unmapped structures"], 1);
}
