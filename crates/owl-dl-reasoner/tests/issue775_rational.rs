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
fn a_rational_demand_needs_a_possible_value() {
    for (n, values, bad) in [
        (1, r#""1" "Circular""#, true),
        (0, r#""1""#, false),
        (1, r#""1" "2"^^xsd:integer"#, false),
    ] {
        let o = onto(&format!(
            "DataPropertyRange(:p DataOneOf({values})) SubClassOf(:A DataExactCardinality({n} :p owl:rational))"
        ));
        assert_eq!(
            classify(&o)
                .unwrap()
                .unsatisfiable_classes()
                .contains(&"http://e/A"),
            bad
        );
    }
}
