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
    check(&src.replace("1/2", "4/8"), false);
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
        rational.replace("1/2", "4 / 8"),
        rational.replace("1/2", "1/3"),
        rational.replace("1/2", "1/0"),
        keys.replace("HasKey(owl:Thing", "HasKey(owl:Nothing"),
        xml.replace("<b>Bad!</b>", "<b>Bad!</i>"),
        xml.replace("Good!", "<!--comment-->"),
        xml.replace("Good!", "a<![CDATA[b]]>"),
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

fn numeric(body: &str) -> String {
    format!(
        "Prefix(:=<urn:test#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
 Ontology(Declaration(DataProperty(:p)) Declaration(NamedIndividual(:a)) {body})"
    )
}

#[test]
fn infinity_entails_its_ieee_type() {
    for ty in ["float", "double"] {
        let onto = parse(&numeric(&format!(
            r#"Declaration(Class(:C)) Declaration(Class(:D))
 SubClassOf(:C DataHasValue(:p "INF"^^xsd:{ty}))
 EquivalentClasses(:D DataSomeValuesFrom(:p xsd:{ty}))"#
        )));
        assert!(
            owl_dl_reasoner::is_subclass_of(&onto, "urn:test#C", "urn:test#D").expect("subclass")
        );
    }
}

#[test]
fn infinity_meets_numeric_constraints() {
    for ty in ["float", "double"] {
        for (restriction, expected) in [
            (
                r#"FunctionalDataProperty(:p) DataPropertyAssertion(:p :a "1.0"^^xsd:TYPE)"#,
                false,
            ),
            (
                r#"FunctionalDataProperty(:p) DataPropertyAssertion(:p :a "-INF"^^xsd:TYPE)"#,
                true,
            ),
            ("DataPropertyRange(:p xsd:integer)", false),
            ("DataPropertyRange(:p xsd:TYPE)", true),
            (r#"DataPropertyRange(:p DataOneOf("1.0"^^xsd:TYPE))"#, false),
            (
                r#"DataPropertyRange(:p DatatypeRestriction(xsd:TYPE xsd:minInclusive "0"^^xsd:TYPE))"#,
                false,
            ),
            (
                r#"DataPropertyRange(:p DatatypeRestriction(xsd:TYPE xsd:maxInclusive "0"^^xsd:TYPE))"#,
                true,
            ),
            (
                "ClassAssertion(DataAllValuesFrom(:p DataComplementOf(xsd:TYPE)) :a)",
                false,
            ),
            (
                r#"ClassAssertion(DataMaxCardinality(1 :p) :a) DataPropertyAssertion(:p :a "1"^^xsd:integer)"#,
                false,
            ),
        ] {
            check(
                &numeric(
                    &format!(r#"{restriction} DataPropertyAssertion(:p :a "-INF"^^xsd:TYPE)"#)
                        .replace("TYPE", ty),
                ),
                expected,
            );
        }
    }
}

#[test]
fn keys_do_not_identify_anonymous_or_unsupported_subjects() {
    let src = include_str!("fixtures/w3c769/keys-002.ofn");
    for source in [
        src.replace(
            "DataPropertyAssertion(<http://example.org/hasSSN> <http://example.org/Peter>",
            "DataPropertyAssertion(<http://example.org/hasSSN> _:anon",
        )
        .replace(
            "DifferentIndividuals(<http://example.org/Peter>",
            "DifferentIndividuals(_:anon",
        ),
        src.replacen("\"123-45-6789\"", "\"123-45-6789\"@en", 1),
        src.replace(
            "HasKey(owl:Thing () (",
            "Declaration(DataProperty(<urn:other>)) HasKey(owl:Thing () (<urn:other> ",
        ),
    ] {
        let onto = parse(&source);
        let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
        assert!(!ir.dropped.is_empty(), "{source}");
        assert!(owl_dl_reasoner::is_consistent(&onto).expect("consistent"));
    }
}

#[test]
fn equivalent_xml_serializations_are_one_value() {
    let src = include_str!("fixtures/w3c769/misc-204.ofn");
    for (a, b) in [
        ("<b/>", "<b></b>"),
        ("a&amp;b", "a&#38;b"),
        ("<b x='1' y='2'/>", "<b y='2' x='1'/>"),
    ] {
        check(
            &src.replace("<b>Bad!</b>", a).replace("<b>Good!</b>", b),
            true,
        );
    }
}

// #774 B14p, C04p, C07p and C02p. The inclusive control still admits MAX.
#[test]
fn beyond_finite_extrema_only_infinity_remains() {
    for (ty, max) in [
        ("float", "3.4028235E38"),
        ("double", "1.7976931348623157E308"),
    ] {
        for (sign, facet) in [("", "min"), ("-", "max")] {
            for (bound, singleton) in [("Inclusive", false), ("Exclusive", true)] {
                let range = format!(
                    r#"DatatypeRestriction(xsd:{ty} xsd:{facet}{bound} "{sign}{max}"^^xsd:{ty})"#
                );
                let point = format!(r#""{sign}INF"^^xsd:{ty}"#);
                let src = numeric(&format!(
                    "Declaration(Class(:C)) Declaration(Class(:D))
                    SubClassOf(:C DataSomeValuesFrom(:p {range}))
                    EquivalentClasses(:D DataHasValue(:p {point}))"
                ));
                let onto = parse(&src);
                let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
                assert!(ir.dropped.is_empty(), "{src}");
                assert_eq!(
                    owl_dl_reasoner::is_subclass_of(&onto, "urn:test#C", "urn:test#D")
                        .expect("subclass"),
                    singleton,
                    "{src}"
                );
                check(
                    &numeric(&format!(
                        "FunctionalDataProperty(:p)
                    ClassAssertion(DataSomeValuesFrom(:p {range}) :a)
                    NegativeDataPropertyAssertion(:p :a {point})"
                    )),
                    !singleton,
                );
            }
        }
    }
}
