//! #722 (stage 2a): literals against string-language keys in the `ABox`. Each case is decided
//! by membership alone (hand-checked; `HermiT` agrees on the ASCII ones): a value outside
//! a pattern range makes the ontology inconsistent, a value inside it does not.
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

fn consistent(body: &str) -> bool {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://e/o>\nDeclaration(DataProperty(:p)) Declaration(Class(:C))\n\
         Declaration(NamedIndividual(:x))\n{body}\n)\n"
    );
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse ofn");
    owl_dl_reasoner::is_consistent(&onto).expect("consistency")
}

const DIGITS: &str = r#"DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")"#;

#[test]
fn a_value_outside_a_pattern_range_is_inconsistent() {
    assert!(!consistent(&format!(
        "DataPropertyRange(:p {DIGITS}) DataPropertyAssertion(:p :x \"abc\")"
    )));
    assert!(!consistent(&format!(
        "SubClassOf(:C DataAllValuesFrom(:p {DIGITS})) ClassAssertion(:C :x)\n\
         DataPropertyAssertion(:p :x \"12a\")"
    )));
}

#[test]
fn a_value_inside_a_pattern_range_is_consistent() {
    assert!(consistent(&format!(
        "DataPropertyRange(:p {DIGITS}) DataPropertyAssertion(:p :x \"123\")"
    )));
    assert!(consistent(&format!(
        "SubClassOf(:C DataAllValuesFrom(:p {DIGITS})) ClassAssertion(:C :x)\n\
         DataPropertyAssertion(:p :x \"0\")"
    )));
}

/// Unicode (#726): "١٢" (U+0661 U+0662) is `\d` (Nd) but not `[0-9]`.
#[test]
fn unicode_digits_are_in_d_but_not_in_ascii_digits() {
    let d = r#"DatatypeRestriction(xsd:string xsd:pattern "\\d+")"#;
    assert!(consistent(&format!(
        "DataPropertyRange(:p {d}) DataPropertyAssertion(:p :x \"\u{661}\u{662}\")"
    )));
    assert!(!consistent(&format!(
        "DataPropertyRange(:p {DIGITS}) DataPropertyAssertion(:p :x \"\u{661}\u{662}\")"
    )));
}
