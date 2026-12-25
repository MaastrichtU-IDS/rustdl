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
fn xml_is_not_plain_or_language_text() {
    for (range, value, bad) in [
        ("rdf:XMLLiteral", r#""x"@en"#, true),
        ("rdf:XMLLiteral", r#""x""#, true),
        ("rdfs:Literal", r#""x"@en"#, false),
        ("rdf:XMLLiteral", r#""x"^^rdf:XMLLiteral"#, false),
    ] {
        let o = onto(&format!(
            "DataPropertyRange(:p {range}) DataPropertyAssertion(:p :a {value})"
        ));
        assert_eq!(classify(&o).unwrap().stats().inconsistent, bad);
    }
}
