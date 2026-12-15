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

/// The unsatisfiable classes among `:C`, `:D`, `:E`, `:F` of `body`.
fn unsat(body: &str) -> Vec<String> {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://e/o>\nDeclaration(DataProperty(:p))\n\
         Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E))\n\
         Declaration(Class(:F))\n{body}\n)\n"
    );
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse ofn");
    let c =
        owl_dl_reasoner::classify_top_down_with_timeout(&onto, std::time::Duration::from_secs(30))
            .expect("classify");
    let mut u: Vec<String> = c
        .unsatisfiable_classes()
        .iter()
        .filter_map(|s| s.strip_prefix("http://e/").map(str::to_string))
        .collect();
    u.sort();
    u
}

/// The ranges of #728 review F2/N1: a language key, a pattern that normalises to a
/// finite set, and the same set enumerated.
const RANGES: [&str; 3] = [
    r#"DatatypeRestriction(xsd:string xsd:pattern "[^a]*")"#,
    r#"DatatypeRestriction(xsd:string xsd:pattern "b|c")"#,
    r#"DataOneOf("b" "c")"#,
];

/// The four forms of #728 review F2, for the literal `"x{ch}y"` against `range`: a
/// range in the `ABox`; `C`, a value under a universal; `D`, the same under
/// `xsd:string` (the control: `⊤` admits it); `E`, an enumeration of it under the
/// universal (seeded `Set × Lang` disjointness); `F`, its intersection with the range.
fn non_char_forms(ch: char, not_a: &str) -> (bool, Vec<String>) {
    let v = format!("\"x{ch}y\"");
    let abox = consistent(&format!(
        "DataPropertyRange(:p {not_a}) DataPropertyAssertion(:p :x {v})"
    ));
    let classes = unsat(&format!(
        "SubClassOf(:C ObjectIntersectionOf(DataHasValue(:p {v}) DataAllValuesFrom(:p {not_a})))\n\
         SubClassOf(:D ObjectIntersectionOf(DataHasValue(:p {v}) DataAllValuesFrom(:p xsd:string)))\n\
         SubClassOf(:E ObjectIntersectionOf(DataSomeValuesFrom(:p DataOneOf({v}))\n\
           DataAllValuesFrom(:p {not_a})))\n\
         SubClassOf(:F DataSomeValuesFrom(:p DataIntersectionOf(DataOneOf({v}) {not_a})))"
    ));
    (abox, classes)
}

/// #728 review F2: a literal with a character outside XML `Char` (U+0001, a form feed,
/// U+FFFE) is no value a range can decide, and `xsd:string` (`D`) admits it, so a
/// pattern range (or an enumeration, N1) never clashes with it: a miss, never a clash (the contract of
/// `literal_provably_outside_range`). `HermiT` rejects such a literal outright, so the
/// adjudication is that contract. Seeding an enumeration of it as disjoint from the
/// language, or intersecting it away, reported a false inconsistency here.
#[test]
fn a_literal_outside_xml_char_never_clashes_with_a_pattern() {
    for range in RANGES {
        for ch in ['\u{1}', '\u{c}', '\u{fffe}'] {
            let (abox, classes) = non_char_forms(ch, range);
            let u = ch as u32;
            assert!(abox, "U+{u:04X} vs {range}: the ABox stays consistent");
            assert!(
                classes.is_empty(),
                "U+{u:04X} vs {range}: unsat {classes:?}"
            );
        }
    }
}

/// The instrument for the test above: `"xay"` is in XML `Char` and outside every range,
/// so the same four forms clash (`D` excepted).
#[test]
fn the_same_forms_clash_on_a_character_in_xml_char() {
    for range in RANGES {
        let (abox, classes) = non_char_forms('a', range);
        assert!(!abox, "{range}");
        assert_eq!(classes, ["C", "E", "F"], "{range}");
    }
}
