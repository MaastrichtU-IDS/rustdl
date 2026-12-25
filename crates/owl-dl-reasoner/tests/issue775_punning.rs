//! RDF declaration collisions (#775).
#![allow(clippy::unwrap_used)]
#[test]
fn ambiguous_predicate_is_reported_once() {
    for (extra, count) in [("", 0), ("<owl:AnnotationProperty rdf:about='urn:p'/>", 1)] {
        let s = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#"><owl:DatatypeProperty rdf:about="urn:p"/>{extra}</rdf:RDF>"#
        );
        let o = owl_dl_core::rdf::read_rdf_xml(s.as_bytes()).unwrap();
        let h = owl_dl_reasoner::classify(&o).unwrap();
        assert_eq!(
            h.stats()
                .dropped
                .by_kind()
                .get("RDF/XML: conflicting annotation and data property declarations")
                .copied()
                .unwrap_or_default(),
            count
        );
        if count > 0 {
            assert!(!h.completeness_guaranteed());
        }
    }
}
