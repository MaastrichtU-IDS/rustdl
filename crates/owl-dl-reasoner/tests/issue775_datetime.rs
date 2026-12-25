//! Regression and negative control for #775.
#![allow(clippy::unwrap_used)]
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::classify;

fn onto(body: &str) -> SetOntology<RcStr> {
    let s = format!(
        "Prefix(:=<http://e/>) Ontology(Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(DataProperty(:p)) {body})"
    );
    read(
        &mut std::io::Cursor::new(s),
        horned_owl::io::ParserConfiguration::default(),
    )
    .unwrap()
    .0
}
#[test]
fn date_union_respects_the_literal_datatype() {
    for (members, value, bad) in [
        ("xsd:dateTimeStamp xsd:dateTime", "", true),
        ("xsd:dateTime xsd:dateTimeStamp", "^^xsd:dateTime", false),
        ("xsd:dateTime xsd:dateTimeStamp xsd:string", "", false),
    ] {
        let o = onto(&format!(
            r#"ClassAssertion(DataAllValuesFrom(:p DataUnionOf({members})) :a) DataPropertyAssertion(:p :a "2026-04-30T17:00:00Z"{value})"#
        ));
        assert_eq!(classify(&o).unwrap().stats().inconsistent, bad);
    }
}

/// A member narrowed by a facet is not the whole datatype, so the union is left alone, and
/// an existential over the union accepts a typed value.
#[test]
fn a_faceted_member_is_not_absorbed() {
    for (body, bad) in [
        (
            r#"ClassAssertion(DataAllValuesFrom(:p DataUnionOf(xsd:dateTimeStamp DatatypeRestriction(xsd:dateTime xsd:minInclusive "2030-01-01T00:00:00Z"^^xsd:dateTime))) :a) DataPropertyAssertion(:p :a "2040-01-01T00:00:00Z"^^xsd:dateTime)"#,
            false,
        ),
        (
            r#"SubClassOf(DataSomeValuesFrom(:p DataUnionOf(xsd:dateTime xsd:dateTimeStamp)) owl:Nothing) DataPropertyAssertion(:p :a "2040-01-01T00:00:00Z"^^xsd:dateTime)"#,
            true,
        ),
    ] {
        assert_eq!(
            classify(&onto(body)).unwrap().stats().inconsistent,
            bad,
            "{body}"
        );
    }
}
