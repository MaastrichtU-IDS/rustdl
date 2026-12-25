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

/// The built-in annotation properties count without a declaration, in either order, and two
/// collisions are counted as two.
#[test]
fn built_in_and_multiple_collisions_are_counted() {
    let rdf = |body: &str| {
        format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#">{body}</rdf:RDF>"#
        )
    };
    let label = "<owl:DatatypeProperty rdf:about='http://www.w3.org/2000/01/rdf-schema#label'/>";
    let p = "<owl:AnnotationProperty rdf:about='urn:p'/><owl:DatatypeProperty rdf:about='urn:p'/>";
    for (body, count) in [(label.to_owned(), 1), (format!("{p}{label}"), 2)] {
        let o = owl_dl_core::rdf::read_rdf_xml(rdf(&body).as_bytes()).unwrap();
        let h = owl_dl_reasoner::classify(&o).unwrap();
        let stats = h.stats();
        let kinds = stats.dropped.by_kind();
        assert_eq!(
            kinds.get("RDF/XML: conflicting annotation and data property declarations"),
            Some(&count)
        );
        assert!(!h.completeness_guaranteed());
    }
}
