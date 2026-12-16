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

// ── #722 stage 2b: derived string types in the ABox ──────────────────────────────

/// A value asserted against a derived range is checked by membership: `" a"` and
/// `"a  b"` are no tokens, `"a b"` is one (as the `v*` tests of `string_lang_derived.rs`,
/// adjudicated by `HermiT`).
#[test]
fn a_value_outside_a_derived_range_is_inconsistent() {
    for bad in ["\" a\"", "\"a \"", "\"a  b\"", "\"a\tb\""] {
        assert!(
            !consistent(&format!(
                "DataPropertyRange(:p xsd:token) DataPropertyAssertion(:p :x {bad})"
            )),
            "{bad}"
        );
    }
    assert!(consistent(
        "DataPropertyRange(:p xsd:token) DataPropertyAssertion(:p :x \"a b\")"
    ));
    assert!(!consistent(
        "DataPropertyRange(:p xsd:NCName) DataPropertyAssertion(:p :x \"a:b\")"
    ));
    assert!(consistent(
        "DataPropertyRange(:p xsd:Name) DataPropertyAssertion(:p :x \"a:b\")"
    ));
}

/// A well-typed derived literal is its string (XSD 1.1 §2.2.1): `"a"^^xsd:token` is `"a"`
/// and lies in `NCName`; `"a b"^^xsd:token` does not. Language tags are compared as strings:
/// `"en"` and `"EN"` are two values.
#[test]
fn a_derived_literal_is_its_string() {
    assert!(consistent(
        "DataPropertyRange(:p xsd:NCName) DataPropertyAssertion(:p :x \"a\"^^xsd:token)"
    ));
    assert!(!consistent(
        "DataPropertyRange(:p xsd:NCName) DataPropertyAssertion(:p :x \"a b\"^^xsd:token)"
    ));
    assert!(consistent(
        "FunctionalDataProperty(:p) DataPropertyAssertion(:p :x \"a\"^^xsd:token)\n\
         DataPropertyAssertion(:p :x \"a\")"
    ));
    assert!(!consistent(
        "FunctionalDataProperty(:p) DataPropertyAssertion(:p :x \"en\"^^xsd:language)\n\
         DataPropertyAssertion(:p :x \"EN\"^^xsd:language)"
    ));
}

/// Ill-typed derived literals keep the #728 N1 contract: never a clash. OWL 2 has no
/// whitespace step, so `" a "^^xsd:token` is in no value space (`HermiT` throws); it is not
/// `"a"`, and it does not clash with `"b"`. One canary per shape: a token with a leading
/// space, an `NCName` with a colon, the language `"en_US"`. The control, `"a"^^xsd:token`,
/// is well typed and clashes.
#[test]
fn an_ill_typed_derived_literal_never_clashes() {
    for lit in [
        "\" a \"^^xsd:token",
        "\"a:b\"^^xsd:NCName",
        "\"en_US\"^^xsd:language",
    ] {
        assert!(
            consistent(&format!(
                "DataPropertyRange(:p DataOneOf(\"b\")) DataPropertyAssertion(:p :x {lit})"
            )),
            "{lit} vs \"b\""
        );
        assert!(
            consistent(&format!(
                "FunctionalDataProperty(:p) DataPropertyAssertion(:p :x {lit})\n\
                 DataPropertyAssertion(:p :x \"b\")"
            )),
            "{lit}, \"b\", functional"
        );
    }
    assert!(!consistent(
        "DataPropertyRange(:p DataOneOf(\"b\")) DataPropertyAssertion(:p :x \"a\"^^xsd:token)"
    ));
}

/// #733 review F1: a well-typed derived literal is counted as its string. `≤1 p.xsd:token`
/// with `"a"` and `"b"^^xsd:NCName` holds two different tokens (as with a plain `"b"`), and
/// `"a"^^xsd:token` is the same value as `"a"` for two disjoint properties. An ill-typed
/// one (`"b c"^^xsd:NCName`, `" a "^^xsd:token`) is never counted or compared (the N1
/// contract). Adjudicated by hand (XSD 1.1 §2.2.1: a derived value is its string);
/// `HermiT` agrees on the well-typed forms.
#[test]
fn a_derived_literal_is_counted_and_compared_as_its_string() {
    let limit = "SubClassOf(:C DataMaxCardinality(1 :p xsd:token)) ClassAssertion(:C :x)\n\
                 DataPropertyAssertion(:p :x \"a\")";
    for (second, sat) in [
        ("\"b\"", false),
        ("\"b\"^^xsd:NCName", false),
        ("\"b\"^^xsd:language", false),
        ("\"a\"^^xsd:Name", true),
        ("\"b c\"^^xsd:NCName", true),
    ] {
        assert_eq!(
            consistent(&format!("{limit}\nDataPropertyAssertion(:p :x {second})")),
            sat,
            "≤1 p.token, \"a\", {second}"
        );
    }
    let dj = "Declaration(DataProperty(:q)) DisjointDataProperties(:p :q)";
    for (lp, lq, sat) in [
        ("\"a\"^^xsd:token", "\"a\"", false),
        ("\"a\"^^xsd:token", "\"a\"^^xsd:NCName", false),
        ("\"a\"^^xsd:token", "\"b\"", true),
        ("\" a \"^^xsd:token", "\" a \"", true),
    ] {
        assert_eq!(
            consistent(&format!(
                "{dj}\nDataPropertyAssertion(:p :x {lp}) DataPropertyAssertion(:q :x {lq})"
            )),
            sat,
            "p {lp}, q {lq}, disjoint"
        );
    }
}

/// SENTINEL, a signalled sound miss that predates #722 stage 2b (#733 review): a limit
/// on every individual (`⊤ ⊑ ≤1 p.xsd:token`), or on an anonymous class asserted of `x`,
/// with two plain token values, is reported consistent. The consistency wedge's model does
/// not count the asserted literals against the string-language key, and its `Sat` is
/// trusted: `relies_on_trusted_consistency: true` in `classify --json` and `realize --json`.
/// With `RUSTDL_WEDGE_CONSISTENCY=0`, the main tableau answers inconsistent, correctly. The
/// `xsd:integer` forms are counted (the anonymous one since #731), and so is the named
/// form `C ⊑ ≤1 p.xsd:token` (DP-2b). Correct answer (by hand): inconsistent.
#[test]
#[ignore = "signalled sound miss, pre-existing: the trusted consistency wedge does not count values in a string key"]
fn a_global_token_limit_counts_plain_values() {
    for limit in [
        "SubClassOf(<http://www.w3.org/2002/07/owl#Thing> DataMaxCardinality(1 :p xsd:token))",
        "ClassAssertion(DataMaxCardinality(1 :p xsd:token) :x)",
    ] {
        assert!(
            !consistent(&format!(
                "{limit}\nDataPropertyAssertion(:p :x \"a\") DataPropertyAssertion(:p :x \"b\")"
            )),
            "{limit}"
        );
    }
}

/// #733 review F2: an ill-typed derived literal is in no value space, so it never clashes
/// with a range of another datatype either. The control, `"a"^^xsd:token`, is a string and
/// clashes with an integer range (`HermiT` agrees).
#[test]
fn an_ill_typed_derived_literal_never_clashes_with_another_datatype() {
    for lit in [
        "\" a \"^^xsd:token",
        "\"a:b\"^^xsd:NCName",
        "\"en_US\"^^xsd:language",
    ] {
        assert!(
            consistent(&format!(
                "DataPropertyRange(:p xsd:integer) DataPropertyAssertion(:p :x {lit})"
            )),
            "{lit} vs xsd:integer"
        );
    }
    assert!(!consistent(
        "DataPropertyRange(:p xsd:integer) DataPropertyAssertion(:p :x \"a\"^^xsd:token)"
    ));
}
