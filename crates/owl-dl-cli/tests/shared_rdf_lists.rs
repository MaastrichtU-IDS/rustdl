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

#[test]
fn annotation_follows_only_its_chain() {
    for role in ["t", "u"] {
        let extra = format!(
            r##"<owl:Axiom>
          <owl:annotatedSource rdf:resource="#{role}"/>
          <owl:annotatedProperty rdf:resource="http://www.w3.org/2002/07/owl#propertyChainAxiom"/>
          <owl:annotatedTarget rdf:nodeID="l"/>
          <rdfs:label>chain</rdfs:label></owl:Axiom>"##
        );
        pairs(
            &classify(&document(true, true, &extra)),
            &[("X", "C"), ("X", "D")],
        );
    }
}

#[test]
fn ordinary_reuse_with_typed_cells() {
    use std::fmt::Write;
    for (length, uses) in [(50, 5), (20, 6), (10, 7)] {
        let mut extra = String::new();
        for i in 0..length {
            let next = if i + 1 == length {
                r#"rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil""#.to_string()
            } else {
                format!(r#"rdf:nodeID="a{}""#, i + 1)
            };
            write!(extra, r##"<owl:Class rdf:about="#C{i}"/><rdf:List rdf:nodeID="a{i}"><rdf:first rdf:resource="#C{i}"/><rdf:rest {next}/></rdf:List>"##).unwrap();
        }
        for i in 0..uses {
            write!(extra, r##"<owl:Class rdf:about="#T{i}"><rdfs:subClassOf><owl:Class><owl:intersectionOf rdf:nodeID="a0"/></owl:Class></rdfs:subClassOf></owl:Class>"##).unwrap();
        }
        let v = classify(&document(true, false, &extra));
        assert_eq!(
            v["direct_subsumptions"].as_array().unwrap().len(),
            length * uses + 4
        );
    }
}

#[test]
fn invalid_list_does_not_cancel_other_repairs() {
    let extra = r##"<owl:Class rdf:about="#Z" xmlns:e="http://e/">
       <e:note>metadata</e:note>
       <rdfs:subClassOf><owl:Class><owl:intersectionOf rdf:nodeID="bad"/></owl:Class></rdfs:subClassOf>
       <rdfs:subClassOf><owl:Class><owl:unionOf rdf:nodeID="bad"/></owl:Class></rdfs:subClassOf>
       </owl:Class><rdf:Description rdf:nodeID="bad"><rdf:first rdf:resource="#A"/>
       <rdf:rest rdf:nodeID="bad"/></rdf:Description>"##;
    let v = partial(&document(true, false, extra));
    pairs(&v, &[("X", "A"), ("X", "B"), ("Y", "A"), ("Y", "B")]);
    let control = partial(&document(
        true,
        false,
        &extra.replace("<e:note>metadata</e:note>", ""),
    ));
    assert_eq!(v["dropped"], control["dropped"]);
}

#[test]
fn metadata_inference_requires_an_unambiguous_predicate_and_literal() {
    let note = r##"<owl:Class rdf:about="#X" xmlns:e="http://e/"><e:p>1</e:p></owl:Class>"##;
    classify(&document(false, false, note));
    for evidence in [
        r#"<owl:Class rdf:about="http://e/p"/>"#,
        r##"<owl:Class rdf:about="#X"><rdfs:seeAlso rdf:resource="http://e/p"/></owl:Class>"##,
    ] {
        partial(&document(false, false, &format!("{note}{evidence}")));
    }
    partial(&document(
        false,
        false,
        &note.replace(
            "<e:p>",
            r#"<e:p rdf:datatype="http://www.w3.org/2001/XMLSchema#integer">"#,
        ),
    ));
}

#[test]
fn json_consistent_and_realize_warn_about_leftovers() {
    for cmd in ["consistent", "realize"] {
        let out = run(&document(false, false, DANGLING), cmd, &["--json"]);
        assert!(out.status.success(), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("RDF/XML: unmapped"),
            "{out:?}"
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["dropped"]["RDF/XML: unmapped triples"], 1);
    }
}

#[test]
fn list_cell_class_assertions_survive_stitching() {
    for shared in [false, true] {
        for marker in ["<rdf:rest>", "<rdf:rest rdf:resource="] {
            let xml = document(shared, false, "").replacen(
                marker,
                &format!(
                    r#"<rdf:type rdf:resource="http://www.w3.org/2002/07/owl#Nothing"/>{marker}"#
                ),
                1,
            );
            let out = run(&xml, "classify", &["--json"]);
            assert!(out.status.success(), "{out:?}");
            let v: Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(v["consistent"], false, "{shared} {marker}");
            assert_eq!(v["dropped"], serde_json::json!({}));
        }
    }
}

#[test]
fn list_cell_is_not_the_intersection_it_encodes() {
    for shared in [false, true] {
        let xml = document(shared, false, "").replacen(
            "<rdf:rest>",
            r##"<owl:equivalentClass rdf:resource="#B"/><rdf:rest>"##,
            1,
        );
        let v = partial(&xml);
        assert_eq!(v["dropped"]["RDF/XML: unmapped triples"], 1);
        pairs(&v, &[("X", "A"), ("X", "B"), ("Y", "A"), ("Y", "B")]);
        let typed = document(shared, false, "").replace("<rdf:rest>", r#"<rdf:type rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#List"/><rdf:rest>"#);
        classify(&typed);
    }
}

#[test]
fn list_cell_object_property_assertion_enforces_domain() {
    let extra = r##"<owl:ObjectProperty rdf:about="#p">
       <rdfs:domain rdf:resource="http://www.w3.org/2002/07/owl#Nothing"/>
    </owl:ObjectProperty>"##;
    let xml = document(false, false, extra).replacen(
        "<rdf:rest>",
        r##"<e:p xmlns:e="http://gen.rustdl/o#" rdf:resource="#z"/><rdf:rest>"##,
        1,
    );
    let out = run(&xml, "classify", &["--json"]);
    assert!(out.status.success(), "{out:?}");
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["consistent"], false);
    assert_eq!(v["dropped"], serde_json::json!({}));
}
