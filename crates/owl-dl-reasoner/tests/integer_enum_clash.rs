//! #767: all restrictions on one data value must admit a common integer.
#![allow(clippy::unwrap_used)]

use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn ontology(body: &str) -> SetOntology<RcStr> {
    let source = format!(
        "Prefix(:=<http://example.org/>)
        Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
        Declaration(Class(:A)) Declaration(NamedIndividual(:a))
        Declaration(Class(:B)) {body})"
    );
    let (ontology, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .unwrap();
    ontology
}

fn consistent(body: &str) -> bool {
    owl_dl_reasoner::is_consistent(&ontology(&format!("ClassAssertion(:A :a) {body}"))).unwrap()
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

#[test]
fn classify_and_pair_queries_respect_integer_exclusions() {
    const A: &str = "http://example.org/A";
    const B: &str = "http://example.org/B";
    for (literal, other, blocked) in [
        (r#""3"^^xsd:integer"#, RIGHT, true),
        (r#""3"^^xsd:integer"#, "", false),
        (r#""3.0"^^xsd:decimal"#, RIGHT, true),
        (r#""3.0"^^xsd:decimal"#, "", false),
        // Float and double have value spaces disjoint from the integers.
        (r#""3.0"^^xsd:float"#, RIGHT, false),
        (r#""3.0"^^xsd:double"#, RIGHT, false),
    ] {
        let some = format!("DataSomeValuesFrom(:p DataComplementOf(DataOneOf({literal})))");
        let onto = ontology(&format!("{LEFT} {other} SubClassOf(:A {some})"));
        let result =
            owl_dl_reasoner::classify_with_timeout(&onto, std::time::Duration::from_secs(5))
                .unwrap();
        assert_eq!(
            result.unsatisfiable_classes().contains(&A),
            blocked,
            "{literal} {other}"
        );
        // B is unconstrained. Only an empty A entails A ⊑ B here.
        assert_eq!(
            owl_dl_reasoner::is_subclass_of(&onto, A, B).unwrap(),
            blocked,
            "{literal} {other}"
        );
    }
}

#[test]
fn decimal_alias_excludes_the_only_common_integer() {
    let demand = |v| {
        format!(
            r#"ClassAssertion(DataSomeValuesFrom(:p DataComplementOf(DataOneOf("{v}"^^xsd:decimal))) :a)"#
        )
    };
    for value in ["3.0", "03.000", "+3"] {
        assert!(
            !consistent(&format!("{LEFT} {RIGHT} {}", demand(value))),
            "{value}"
        );
    }
    for value in ["3.01", "2.0", "-3.0", "9223372036854775808.0"] {
        assert!(
            consistent(&format!("{LEFT} {RIGHT} {}", demand(value))),
            "{value}"
        );
    }
    assert!(consistent(&format!("{LEFT} {}", demand("3.0"))));
}

#[test]
fn a_negative_assertion_excludes_the_forced_integer() {
    let exists = "ClassAssertion(DataSomeValuesFrom(:p xsd:integer) :a)";
    let ban = r#"NegativeDataPropertyAssertion(:p :a "3"^^xsd:integer)"#;
    let forced = format!("{LEFT} {RIGHT} {exists}");
    assert!(!consistent(&format!("{forced} {ban}")));
    let decimal = r#"NegativeDataPropertyAssertion(:p :a "3.00"^^xsd:decimal)"#;
    assert!(!consistent(&format!("{forced} {decimal}")));
    assert!(consistent(&format!(
        "{forced} {}",
        decimal.replace("decimal", "float")
    )));
    assert!(consistent(&format!(
        "{forced} {}",
        decimal.replace("3.00", "3.01")
    )));
    assert!(!consistent(&format!(
        "{forced} SubDataPropertyOf(:p :q) {}",
        ban.replace(":p", ":q")
    )));
    assert!(consistent(&format!(
        "{forced} SubDataPropertyOf(:q :p) {}",
        ban.replace(":p", ":q")
    )));
    assert!(consistent(&format!("{LEFT} {RIGHT} {ban}")));
    assert!(consistent(&format!("{forced} {}", ban.replace(":p", ":q"))));
    assert!(consistent(&format!(
        "{forced} {}",
        ban.replace("\"3\"", "\"2\"")
    )));
    assert!(consistent(&format!(
        "{forced} Declaration(NamedIndividual(:b)) {}",
        ban.replace(":a", ":b")
    )));
}
