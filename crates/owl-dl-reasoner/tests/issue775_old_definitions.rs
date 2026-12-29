//! OWL 1 style definitions of an `rdfs:Class`, as reported in #775. What the reader accepts is
//! tested in `owl-dl-core/tests/rdf_old_definitions.rs`.
#![allow(clippy::unwrap_used)]
use owl_dl_reasoner::Classification;

fn classify(definition: &str) -> Classification {
    let xml = format!(
        "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'
           xmlns:rdfs='http://www.w3.org/2000/01/rdf-schema#'
           xmlns:owl='http://www.w3.org/2002/07/owl#'>
         <owl:Class rdf:about='urn:Q'/>
         <owl:Class rdf:about='urn:A'><rdfs:subClassOf rdf:resource='urn:Q'/></owl:Class>
         <owl:Class rdf:about='urn:B'><rdfs:subClassOf rdf:resource='urn:Q'/></owl:Class>
         <rdfs:Class rdf:about='urn:P'>{definition}</rdfs:Class></rdf:RDF>"
    );
    owl_dl_reasoner::classify(&owl_dl_core::rdf::read_rdf_xml(xml.as_bytes()).unwrap()).unwrap()
}

#[test]
fn enumerated_literals_define_no_class() {
    let h = classify(
        "<owl:oneOf><rdf:Description><rdf:first>x</rdf:first><rdf:rest
           rdf:resource='http://www.w3.org/1999/02/22-rdf-syntax-ns#nil'/></rdf:Description></owl:oneOf>",
    );
    assert!(!h.classes().iter().any(|c| c == "urn:P"));
    assert!(!h.completeness_guaranteed());
    assert!(
        h.stats()
            .dropped
            .by_kind()
            .contains_key("RDF/XML: unmapped triples")
    );
}

#[test]
fn the_defined_class_is_classified() {
    let ab = "<rdf:Description rdf:about='urn:A'/><rdf:Description rdf:about='urn:B'/>";
    for op in ["intersectionOf", "unionOf"] {
        let h = classify(&format!(
            "<owl:{op} rdf:parseType='Collection'>{ab}</owl:{op}>"
        ));
        assert!(h.is_subclass("urn:P", "urn:Q"), "{op}");
        assert_eq!(h.is_subclass("urn:P", "urn:A"), op == "intersectionOf");
        assert_eq!(h.is_subclass("urn:A", "urn:P"), op == "unionOf");
        assert!(h.stats().dropped.by_kind().is_empty(), "{op}");
    }
}
