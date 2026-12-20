//! Approved Direct Semantics consistency premises, converted with OWLAPI 5.5.1.
//! <https://www.w3.org/2009/11/owl-test/approved/semantics-direct.rdf>
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn parse(source: &str) -> SetOntology<RcStr> {
    let (onto, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .expect("OFN");
    onto
}

fn check(source: &str, expected: bool) {
    let onto = parse(source);
    let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
    assert!(ir.dropped.is_empty(), "{:?}", ir.dropped);
    assert_eq!(
        owl_dl_reasoner::is_consistent(&onto).expect("consistent"),
        expected,
        "{source}"
    );
}

#[test]
fn minus_infinity_is_not_in_owl_real() {
    let src = include_str!("fixtures/w3c769/minus-infinity.ofn");
    check(src, false);
    check(
        &src.replace("\"0\"^^xsd:unsignedInt", "\"1\"^^xsd:unsignedInt"),
        true,
    );
    check(&src.replace("owl:real", "rdfs:Literal"), true);
}

#[test]
fn new_feature_keys_002() {
    let src = include_str!("fixtures/w3c769/keys-002.ofn");
    check(src, false);
    check(&src.replacen("123-45-6789", "123-45-6790", 1), true);
    check(&src.replace("DifferentIndividuals", "SameIndividual"), true);
}

#[test]
fn new_feature_rational_002() {
    let src = include_str!("fixtures/w3c769/rational-002.ofn");
    check(src, false);
    check(&src.replace("1/2", "4 / 8"), false);
    check(&src.replace("1/2", "3/4"), true);
    check(&src.replace("Cardinality(2", "Cardinality(1"), true);
}

#[test]
fn webont_miscellaneous_203() {
    let src = include_str!("fixtures/w3c769/misc-203.ofn");
    check(src, false);
    // Normalize checkout line endings before editing the multiline literal.
    let src = src.replace("\r\n", "\n");
    // Match surrounding whitespace. The attribute orders still differ.
    check(
        &src.replace("\"<br>", "\"\n<br>")
            .replace("</img>\n\n", "</img>\n"),
        true,
    );
}

#[test]
fn webont_miscellaneous_204() {
    let src = include_str!("fixtures/w3c769/misc-204.ofn");
    check(src, false);
    check(&src.replace("Good!", "Bad!"), true);
}

#[test]
fn unsupported_inputs_stay_visible() {
    let rational = include_str!("fixtures/w3c769/rational-002.ofn");
    let keys = include_str!("fixtures/w3c769/keys-002.ofn");
    let xml = include_str!("fixtures/w3c769/misc-204.ofn");
    for src in [
        rational.replace("1/2", "1/3"),
        rational.replace("1/2", "1/0"),
        keys.replace("HasKey(owl:Thing", "HasKey(owl:Nothing"),
        xml.replace("<b>Bad!</b>", "<b>Bad!</i>"),
        xml.replace("Good!", "<!--comment-->"),
    ] {
        let ir = owl_dl_core::InternalOntology::try_from(&parse(&src)).expect("convert");
        assert_eq!(ir.dropped.total(), 1, "{src}");
    }
}

#[test]
fn real_filter_applies_to_subproperties_without_forcing_decimal_membership() {
    let source = |demand: &str| {
        format!(
            "
        Prefix(:=<http://example.org/>)
        Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
        Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(Declaration(DataProperty(:d)) Declaration(DataProperty(:p))
          Declaration(NamedIndividual(:a)) SubDataPropertyOf(:d :p)
          DataPropertyRange(:p owl:real) ClassAssertion({demand} :a))"
        )
    };
    check(&source("DataMinCardinality(2 :d xsd:double)"), false);
    check(&source("DataMinCardinality(2 :d xsd:integer)"), true);
    check(&source("DataMaxCardinality(0 :d xsd:double)"), true);
    check(
        &source(
            "ObjectIntersectionOf(DataSomeValuesFrom(:d owl:real) DataMaxCardinality(0 :d xsd:decimal))",
        ),
        true,
    );
}
