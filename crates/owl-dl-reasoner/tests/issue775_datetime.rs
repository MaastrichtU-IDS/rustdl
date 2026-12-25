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
