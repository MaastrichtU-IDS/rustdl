//! #767: all restrictions on one data value must admit a common integer.
#![allow(clippy::unwrap_used)]

use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn consistent(body: &str) -> bool {
    let source = format!(
        "Prefix(:=<http://example.org/>)
        Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
        Declaration(Class(:A)) Declaration(NamedIndividual(:a))
        ClassAssertion(:A :a) {body})"
    );
    let (ontology, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .unwrap();
    owl_dl_reasoner::is_consistent(&ontology).unwrap()
}

const LEFT: &str =
    r#"SubClassOf(:A DataAllValuesFrom(:p DataOneOf("2"^^xsd:integer "3"^^xsd:integer)))"#;
const RIGHT: &str =
    r#"SubClassOf(:A DataAllValuesFrom(:p DataOneOf("3"^^xsd:integer "4"^^xsd:integer)))"#;
const DEMAND: &str =
    r#"ClassAssertion(DataSomeValuesFrom(:p DataComplementOf(DataOneOf("3"^^xsd:integer))) :a)"#;

#[test]
fn w3c_inconsistent_data_complement_with_the_restrictions() {
    assert!(!consistent(&format!("{LEFT} {RIGHT} {DEMAND}")));
    assert!(consistent(&format!("{LEFT} {DEMAND}")));
    assert!(consistent(&format!("{RIGHT} {DEMAND}")));
    assert!(consistent(&format!("{LEFT} {RIGHT}")));
}

#[test]
fn w3c_different_types_in_datatype_restrictions_and_complement() {
    let left = LEFT.replace("2\"^^xsd:integer", "2\"^^xsd:short");
    let right = RIGHT.replace("4\"^^xsd:integer", "4\"^^xsd:int");
    assert!(!consistent(&format!("{right} {left} {DEMAND}")));
    let alias = DEMAND.replace("3\"^^xsd:integer", "03\"^^xsd:int");
    assert!(!consistent(&format!("{right} {left} {alias}")));
}

#[test]
fn independent_properties_and_witnesses() {
    let other = RIGHT.replace(":p", ":q");
    assert!(consistent(&format!("{LEFT} {other} {DEMAND}")));
    assert!(!consistent(&format!(
        "{LEFT} {other} {DEMAND} SubDataPropertyOf(:p :q)"
    )));
    let separate = RIGHT.replace("DataAllValuesFrom", "DataSomeValuesFrom");
    assert!(consistent(&format!("{LEFT} {separate} {DEMAND}")));
}

#[test]
fn several_exclusions_and_no_positive_bound() {
    let outside = |v| {
        format!(
            r#"SubClassOf(:A DataAllValuesFrom(:p DataComplementOf(DataOneOf("{v}"^^xsd:integer))))"#
        )
    };
    let exclusions = format!("{} {}", outside(2), outside(3));
    assert!(consistent(&format!("{LEFT} {exclusions}")));
    assert!(consistent(&format!("{exclusions} {DEMAND}")));
    assert!(!consistent(&format!("{LEFT} {exclusions} {DEMAND}")));
}

#[test]
fn three_pairwise_overlapping_positive_sets() {
    let demand =
        r#"ClassAssertion(DataSomeValuesFrom(:p DataOneOf("2"^^xsd:integer "4"^^xsd:integer)) :a)"#;
    assert!(!consistent(&format!("{LEFT} {RIGHT} {demand}")));
}

#[test]
fn one_clashing_branch_does_not_rule_out_an_alternative() {
    let choice = r#"ClassAssertion(ObjectUnionOf(
        DataAllValuesFrom(:p DataOneOf("3"^^xsd:integer "4"^^xsd:integer))
        DataAllValuesFrom(:p DataOneOf("2"^^xsd:integer "5"^^xsd:integer))) :a)"#;
    assert!(consistent(&format!("{LEFT} {DEMAND} {choice}")));
    let blocked = choice.replace("\"2\"", "\"3\"");
    assert!(!consistent(&format!("{LEFT} {DEMAND} {blocked}")));
}
