//! #766: distinguish an empty IEEE interval from one containing a single value.
#![allow(clippy::unwrap_used)]

use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn consistent(body: &str) -> bool {
    let source = format!(
        "Prefix(:=<http://example.org/>)
        Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(Declaration(DataProperty(:p)) Declaration(NamedIndividual(:a))
        {body})"
    );
    let (ontology, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .unwrap();
    owl_dl_reasoner::is_consistent(&ontology).unwrap()
}

fn exists(range: &str) -> bool {
    consistent(&format!(
        "ClassAssertion(DataSomeValuesFrom(:p {range}) :a)"
    ))
}

fn open(dt: &str, lo: &str, hi: &str) -> String {
    format!(
        r#"DatatypeRestriction(xsd:{dt} xsd:minExclusive "{lo}"^^xsd:{dt} xsd:maxExclusive "{hi}"^^xsd:{dt})"#
    )
}

#[test]
fn w3c_float_discrete_001_and_one_value_control() {
    assert!(!exists(&open("float", "0.0", "1.4E-45")));
    assert!(exists(&open("float", "0.0", "2.8E-45")));
    assert!(exists(&open("double", "0.0", "1.4E-45")));
}

#[test]
fn adjacent_double_bounds_and_inclusive_endpoints() {
    let range = open("double", "1.0", "1.0000000000000002");
    assert!(!exists(&range));
    assert!(exists(&range.replace("minExclusive", "minInclusive")));
    assert!(exists(&range.replace("maxExclusive", "maxInclusive")));
    assert!(exists(&open("double", "1.0", "1.0000000000000004")));
}

#[test]
fn zero_facets_compare_both_signs_as_equal() {
    for (dt, tiny) in [("float", "1.4E-45"), ("double", "5E-324")] {
        let neg = format!("-{tiny}");
        assert!(!exists(&open(dt, "-0.0", tiny)));
        assert!(!exists(&open(dt, &neg, "0.0")));
        assert!(exists(&open(dt, &neg, tiny)));
        assert!(exists(
            &open(dt, "-0.0", "0.0").replace("Exclusive", "Inclusive")
        ));
    }
}

#[test]
fn intersect_before_testing_emptiness() {
    let range = r#"DataIntersectionOf(
        DatatypeRestriction(xsd:float xsd:minExclusive "1"^^xsd:float)
        DatatypeRestriction(xsd:float xsd:maxExclusive "1.0000001"^^xsd:float))"#;
    assert!(!exists(range));
    assert!(exists(&range.replace("float", "double")));
}

#[test]
fn empty_range_forbids_values_but_does_not_require_one() {
    let range = open("float", "0", "1.4E-45");
    let ax = format!("DataPropertyRange(:p {range})");
    assert!(consistent(&ax));
    assert!(!consistent(&format!(
        r#"{ax} DataPropertyAssertion(:p :a "0"^^xsd:float)"#
    )));
    assert!(exists(&format!("DataComplementOf({range})")));
}
