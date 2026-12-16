//! #722 (stage 2b): the derived string types (`normalizedString`, token, language, NMTOKEN,
//! Name, `NCName`) as exact string-language keys. Every expectation is `HermiT`'s, recorded
//! in `~/rustdl/sweeps/assurance/722/pr2b/can`, except where a test says it is
//! hand-derived: `HermiT` misses three edges of the type hierarchy (NMTOKEN ⊑ token,
//! Name ⊑ token, language ⊑ `NCName`), and throws on ill-typed literals. Konclude is no
//! oracle here: it reads all six types as `xsd:string` (it reports `∃p.string ≡
//! ∃p.NCName`), so it agrees only on literal identity. Every pair of named classes is
//! checked both ways. The `n*` tests are the negatives, a wrong key reports a false unsat
//! or a false subsumption there.
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

const NS: &str = "http://example.org/";

/// Classify `src`; the unsat set is exactly `unsat` and each `(sub, sup, holds)` holds.
fn check(src: &str, unsat: &[&str], subs: &[(&str, &str, bool)]) {
    let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut Cursor::new(src.to_string()),
        ParserConfiguration::default(),
    )
    .expect("parse ofn");
    let c = owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(30))
        .expect("classify");
    let mut got: Vec<String> = c
        .unsatisfiable_classes()
        .iter()
        .filter_map(|s| s.strip_prefix(NS).map(str::to_string))
        .collect();
    got.sort();
    assert_eq!(got, unsat, "unsatisfiable classes");
    for (a, b, holds) in subs {
        assert_eq!(
            c.is_subclass(&format!("{NS}{a}"), &format!("{NS}{b}")),
            *holds,
            "{a} ⊑ {b}"
        );
    }
    assert_eq!(c.stats().timed_out_pairs, 0, "nothing may be cut");
}

/// `C ⊑ B` (language ⊑ token: a language tag has no whitespace, see `h01`), never
/// `B ⊑ C` (`"a b"` is a token, no language). Hand-derived; `HermiT` misses `C ⊑ B`.
#[test]
fn n01_token_not_language() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n01_token_not_language>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:token))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:language))
)
",
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n02_name_not_ncname() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n02_name_not_ncname>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:Name))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:NCName))
)
",
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n03_nmtoken_not_name() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n03_nmtoken_not_name>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:NMTOKEN))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:Name))
)
",
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n04_string_not_normalized() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n04_string_not_normalized>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:string))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:normalizedString))
)
",
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

/// `C ⊑ B` (token ⊑ `normalizedString`: `([^\s]+( [^\s]+)*)?` has no tab, CR or LF), never
/// `B ⊑ C` (`" a"`). Hand-derived; `HermiT` misses `C ⊑ B`.
#[test]
fn n05_normalized_not_token() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n05_normalized_not_token>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:normalizedString))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:token))
)
",
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n06_members_that_belong() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n06_members_that_belong>
Declaration(DataProperty(:p))
Declaration(Class(:LangOk))
Declaration(Class(:LangTag))
Declaration(Class(:NCNameOk))
Declaration(Class(:NameColon))
Declaration(Class(:NameColonFirst))
Declaration(Class(:NmtokColon))
Declaration(Class(:NmtokDigit))
Declaration(Class(:NormSp))
Declaration(Class(:TokEmpty))
Declaration(Class(:TokOk))
FunctionalDataProperty(:p)
SubClassOf(:TokOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a b"))))
SubClassOf(:TokEmpty ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf(""))))
SubClassOf(:NormSp ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:normalizedString) DataAllValuesFrom(:p DataOneOf(" a  b "))))
SubClassOf(:NameColon ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("a:b"))))
SubClassOf(:NameColonFirst ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf(":a"))))
SubClassOf(:NmtokDigit ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf("1a"))))
SubClassOf(:NmtokColon ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf("a:b"))))
SubClassOf(:LangOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf("en-US"))))
SubClassOf(:LangTag ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf("x-a1b2c3d4"))))
SubClassOf(:NCNameOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NCName) DataAllValuesFrom(:p DataOneOf("_a-1.b"))))
)
"#,
        &[],
        &[
            ("LangOk", "LangTag", false),
            ("LangOk", "NCNameOk", false),
            ("LangOk", "NameColon", false),
            ("LangOk", "NameColonFirst", false),
            ("LangOk", "NmtokColon", false),
            ("LangOk", "NmtokDigit", false),
            ("LangOk", "NormSp", false),
            ("LangOk", "TokEmpty", false),
            ("LangOk", "TokOk", false),
            ("LangTag", "LangOk", false),
            ("LangTag", "NCNameOk", false),
            ("LangTag", "NameColon", false),
            ("LangTag", "NameColonFirst", false),
            ("LangTag", "NmtokColon", false),
            ("LangTag", "NmtokDigit", false),
            ("LangTag", "NormSp", false),
            ("LangTag", "TokEmpty", false),
            ("LangTag", "TokOk", false),
            ("NCNameOk", "LangOk", false),
            ("NCNameOk", "LangTag", false),
            ("NCNameOk", "NameColon", false),
            ("NCNameOk", "NameColonFirst", false),
            ("NCNameOk", "NmtokColon", false),
            ("NCNameOk", "NmtokDigit", false),
            ("NCNameOk", "NormSp", false),
            ("NCNameOk", "TokEmpty", false),
            ("NCNameOk", "TokOk", false),
            ("NameColon", "LangOk", false),
            ("NameColon", "LangTag", false),
            ("NameColon", "NCNameOk", false),
            ("NameColon", "NameColonFirst", false),
            ("NameColon", "NmtokColon", false),
            ("NameColon", "NmtokDigit", false),
            ("NameColon", "NormSp", false),
            ("NameColon", "TokEmpty", false),
            ("NameColon", "TokOk", false),
            ("NameColonFirst", "LangOk", false),
            ("NameColonFirst", "LangTag", false),
            ("NameColonFirst", "NCNameOk", false),
            ("NameColonFirst", "NameColon", false),
            ("NameColonFirst", "NmtokColon", false),
            ("NameColonFirst", "NmtokDigit", false),
            ("NameColonFirst", "NormSp", false),
            ("NameColonFirst", "TokEmpty", false),
            ("NameColonFirst", "TokOk", false),
            ("NmtokColon", "LangOk", false),
            ("NmtokColon", "LangTag", false),
            ("NmtokColon", "NCNameOk", false),
            ("NmtokColon", "NameColon", false),
            ("NmtokColon", "NameColonFirst", false),
            ("NmtokColon", "NmtokDigit", false),
            ("NmtokColon", "NormSp", false),
            ("NmtokColon", "TokEmpty", false),
            ("NmtokColon", "TokOk", false),
            ("NmtokDigit", "LangOk", false),
            ("NmtokDigit", "LangTag", false),
            ("NmtokDigit", "NCNameOk", false),
            ("NmtokDigit", "NameColon", false),
            ("NmtokDigit", "NameColonFirst", false),
            ("NmtokDigit", "NmtokColon", false),
            ("NmtokDigit", "NormSp", false),
            ("NmtokDigit", "TokEmpty", false),
            ("NmtokDigit", "TokOk", false),
            ("NormSp", "LangOk", false),
            ("NormSp", "LangTag", false),
            ("NormSp", "NCNameOk", false),
            ("NormSp", "NameColon", false),
            ("NormSp", "NameColonFirst", false),
            ("NormSp", "NmtokColon", false),
            ("NormSp", "NmtokDigit", false),
            ("NormSp", "TokEmpty", false),
            ("NormSp", "TokOk", false),
            ("TokEmpty", "LangOk", false),
            ("TokEmpty", "LangTag", false),
            ("TokEmpty", "NCNameOk", false),
            ("TokEmpty", "NameColon", false),
            ("TokEmpty", "NameColonFirst", false),
            ("TokEmpty", "NmtokColon", false),
            ("TokEmpty", "NmtokDigit", false),
            ("TokEmpty", "NormSp", false),
            ("TokEmpty", "TokOk", false),
            ("TokOk", "LangOk", false),
            ("TokOk", "LangTag", false),
            ("TokOk", "NCNameOk", false),
            ("TokOk", "NameColon", false),
            ("TokOk", "NameColonFirst", false),
            ("TokOk", "NmtokColon", false),
            ("TokOk", "NmtokDigit", false),
            ("TokOk", "NormSp", false),
            ("TokOk", "TokEmpty", false),
        ],
    );
}

#[test]
fn n07_overlap_not_disjoint() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n07_overlap_not_disjoint>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p xsd:Name)))
SubClassOf(:B ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p xsd:language)))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:normalizedString) DataAllValuesFrom(:p DataComplementOf(xsd:token))))
)
",
        &[],
        &[
            ("A", "B", false),
            ("A", "C", false),
            ("B", "A", false),
            ("B", "C", false),
            ("C", "A", false),
            ("C", "B", false),
        ],
    );
}

#[test]
fn n08_negative_polarity_exact() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n08_negative_polarity_exact>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:E))
Declaration(Class(:F))
SubClassOf(DataSomeValuesFrom(:p xsd:token) :A)
EquivalentClasses(:E DataSomeValuesFrom(:p DataOneOf("a b")))
EquivalentClasses(:F DataSomeValuesFrom(:p DataOneOf(" a")))
)
"#,
        &[],
        &[
            ("A", "E", false),
            ("A", "F", false),
            ("E", "A", true),
            ("E", "F", false),
            ("F", "A", false),
            ("F", "E", false),
        ],
    );
}

#[test]
fn n09_nmtoken_infinite() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n09_nmtoken_infinite>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A ObjectIntersectionOf(DataMinCardinality(3 :p xsd:NMTOKEN) DataAllValuesFrom(:p xsd:NCName)))
)
",
        &[],
        &[],
    );
}

#[test]
fn n10_language_min_length_sat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n10_language_min_length_sat>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:language xsd:maxLength "1"^^xsd:nonNegativeInteger)))
SubClassOf(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:language xsd:minLength "20"^^xsd:nonNegativeInteger)))
)
"#,
        &[],
        &[("A", "B", false), ("B", "A", false)],
    );
}

#[test]
fn v01_token_lead_space() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v01_token_lead_space>
Declaration(DataProperty(:p))
Declaration(Class(:TokLead))
Declaration(Class(:TokOk))
FunctionalDataProperty(:p)
SubClassOf(:TokLead ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf(" a"))))
SubClassOf(:TokOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a"))))
)
"#,
        &["TokLead"],
        &[],
    );
}

#[test]
fn v02_token_double_space() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v02_token_double_space>
Declaration(DataProperty(:p))
Declaration(Class(:TokDouble))
Declaration(Class(:TokOk))
FunctionalDataProperty(:p)
SubClassOf(:TokDouble ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a  b"))))
SubClassOf(:TokOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a b"))))
)
"#,
        &["TokDouble"],
        &[],
    );
}

#[test]
fn v03_token_trail_tab() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v03_token_trail_tab>
Declaration(DataProperty(:p))
Declaration(Class(:TokTab))
Declaration(Class(:TokTrail))
FunctionalDataProperty(:p)
SubClassOf(:TokTrail ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a "))))
SubClassOf(:TokTab ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:token) DataAllValuesFrom(:p DataOneOf("a	b"))))
)
"#,
        &["TokTab", "TokTrail"],
        &[],
    );
}

#[test]
fn v04_normalized_tab() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v04_normalized_tab>
Declaration(DataProperty(:p))
Declaration(Class(:NormNl))
Declaration(Class(:NormOk))
Declaration(Class(:NormTab))
FunctionalDataProperty(:p)
SubClassOf(:NormTab ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:normalizedString) DataAllValuesFrom(:p DataOneOf("a	b"))))
SubClassOf(:NormNl ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:normalizedString) DataAllValuesFrom(:p DataOneOf("a
b"))))
SubClassOf(:NormOk ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:normalizedString) DataAllValuesFrom(:p DataOneOf(" a "))))
)
"#,
        &["NormNl", "NormTab"],
        &[],
    );
}

#[test]
fn v05_language_empty_long() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v05_language_empty_long>
Declaration(DataProperty(:p))
Declaration(Class(:LangDash))
Declaration(Class(:LangEmpty))
Declaration(Class(:LangLong))
Declaration(Class(:LangUnder))
FunctionalDataProperty(:p)
SubClassOf(:LangEmpty ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf(""))))
SubClassOf(:LangLong ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf("abcdefghi"))))
SubClassOf(:LangUnder ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf("en_US"))))
SubClassOf(:LangDash ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataOneOf("en-"))))
)
"#,
        &["LangDash", "LangEmpty", "LangLong", "LangUnder"],
        &[],
    );
}

#[test]
fn v06_ncname_colon() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v06_ncname_colon>
Declaration(DataProperty(:p))
Declaration(Class(:NCNameColon))
Declaration(Class(:NCNameColonFirst))
Declaration(Class(:NameColon))
FunctionalDataProperty(:p)
SubClassOf(:NCNameColon ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NCName) DataAllValuesFrom(:p DataOneOf("a:b"))))
SubClassOf(:NCNameColonFirst ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NCName) DataAllValuesFrom(:p DataOneOf(":a"))))
SubClassOf(:NameColon ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("a:b"))))
)
"#,
        &["NCNameColon", "NCNameColonFirst"],
        &[],
    );
}

#[test]
fn v07_name_start() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v07_name_start>
Declaration(DataProperty(:p))
Declaration(Class(:NameDash))
Declaration(Class(:NameDigit))
Declaration(Class(:NmtokDash))
FunctionalDataProperty(:p)
SubClassOf(:NameDigit ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("1a"))))
SubClassOf(:NameDash ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("-a"))))
SubClassOf(:NmtokDash ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf("-a"))))
)
"#,
        &["NameDash", "NameDigit"],
        &[],
    );
}

#[test]
fn v08_nmtoken_empty_space() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v08_nmtoken_empty_space>
Declaration(DataProperty(:p))
Declaration(Class(:NameEmpty))
Declaration(Class(:NmtokEmpty))
Declaration(Class(:NmtokSpace))
FunctionalDataProperty(:p)
SubClassOf(:NmtokEmpty ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf(""))))
SubClassOf(:NmtokSpace ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf("a b"))))
SubClassOf(:NameEmpty ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf(""))))
)
"#,
        &["NameEmpty", "NmtokEmpty", "NmtokSpace"],
        &[],
    );
}

#[test]
fn v09_language_digits() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/v09_language_digits>
Declaration(DataProperty(:p))
Declaration(Class(:LangDigits))
Declaration(Class(:LangLetters))
SubClassOf(:LangDigits ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))))
SubClassOf(:LangLetters ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[A-Z]+"))))
)
"#,
        &["LangDigits"],
        &[],
    );
}

/// The derivation chain string ⊐ `normalizedString` ⊐ token ⊐ NMTOKEN ⊐ Name ⊐ `NCName` ⊐
/// language, every pair both ways. Hand-derived from the productions (XSD 1.1 Part 2 §3.4; `\c` is XML `[4a] NameChar`, which has no
/// whitespace): `\c+` has no
/// whitespace, so every NMTOKEN is a token (no leading, trailing or double space, no
/// tab/CR/LF); `\i\c*` ⊆ `\c+` as `\i` ⊆ `\c`, so Name ⊑ NMTOKEN ⊑ token; the language
/// pattern `[a-zA-Z]{1,8}(-[a-zA-Z0-9]{1,8})*` starts with an ASCII letter (in `[\i-[:]]`)
/// and continues with letters, digits and `-` (all in `[\c-[:]]`), so language ⊑ `NCName`.
/// No converse: `"a\tb"`, `" a"`, `"a b"`, `"1a"`, `"a:b"`, `"abcdefghi"` separate each step.
/// `HermiT` misses NMTOKEN ⊑ token, Name ⊑ token and language ⊑ `NCName` (and what follows).
#[test]
fn h01_chain() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/h01_chain>
Declaration(DataProperty(:p))
Declaration(Class(:L))
Declaration(Class(:N))
Declaration(Class(:NC))
Declaration(Class(:NM))
Declaration(Class(:NS))
Declaration(Class(:S))
Declaration(Class(:T))
EquivalentClasses(:S DataSomeValuesFrom(:p xsd:string))
EquivalentClasses(:NS DataSomeValuesFrom(:p xsd:normalizedString))
EquivalentClasses(:T DataSomeValuesFrom(:p xsd:token))
EquivalentClasses(:NM DataSomeValuesFrom(:p xsd:NMTOKEN))
EquivalentClasses(:N DataSomeValuesFrom(:p xsd:Name))
EquivalentClasses(:NC DataSomeValuesFrom(:p xsd:NCName))
EquivalentClasses(:L DataSomeValuesFrom(:p xsd:language))
)
",
        &[],
        &[
            ("L", "N", true),
            ("L", "NC", true),
            ("L", "NM", true),
            ("L", "NS", true),
            ("L", "S", true),
            ("L", "T", true),
            ("N", "L", false),
            ("N", "NC", false),
            ("N", "NM", true),
            ("N", "NS", true),
            ("N", "S", true),
            ("N", "T", true),
            ("NC", "L", false),
            ("NC", "N", true),
            ("NC", "NM", true),
            ("NC", "NS", true),
            ("NC", "S", true),
            ("NC", "T", true),
            ("NM", "L", false),
            ("NM", "N", false),
            ("NM", "NC", false),
            ("NM", "NS", true),
            ("NM", "S", true),
            ("NM", "T", true),
            ("NS", "L", false),
            ("NS", "N", false),
            ("NS", "NC", false),
            ("NS", "NM", false),
            ("NS", "S", true),
            ("NS", "T", false),
            ("S", "L", false),
            ("S", "N", false),
            ("S", "NC", false),
            ("S", "NM", false),
            ("S", "NS", false),
            ("S", "T", false),
            ("T", "L", false),
            ("T", "N", false),
            ("T", "NC", false),
            ("T", "NM", false),
            ("T", "NS", true),
            ("T", "S", true),
        ],
    );
}

/// Hand-derived, as `h01`: language ⊆ `NCName`, so `A` (a language value outside `NCName`)
/// is unsat; Name ⊆ token, so `B` is unsat. `C` is satisfiable: `"a:b"` is a Name and no
/// `NCName`. `HermiT` finds neither unsat class.
#[test]
fn h02_language_in_ncname_disjoint_rest() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/h02_language_in_ncname_disjoint_rest>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:language) DataAllValuesFrom(:p DataComplementOf(xsd:NCName))))
SubClassOf(:B ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataComplementOf(xsd:token))))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataComplementOf(xsd:NCName))))
)
",
        &["A", "B"],
        &[],
    );
}

#[test]
fn f01_token_pattern() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f01_token_pattern>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:pattern " a")))
SubClassOf(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:pattern "a b")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn f02_ncname_pattern() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f02_ncname_pattern>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:NCName xsd:pattern "[0-9]+")))
SubClassOf(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:NCName xsd:pattern "[a-z]+")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn f03_language_length() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f03_language_length>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:language xsd:length "0"^^xsd:nonNegativeInteger)))
SubClassOf(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:language xsd:maxLength "1"^^xsd:nonNegativeInteger)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn f04_token_length_zero() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f04_token_length_zero>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:length "0"^^xsd:nonNegativeInteger)))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:normalizedString xsd:length "0"^^xsd:nonNegativeInteger)))
)
"#,
        &[],
        &[
            ("A", "C", true),
            ("A", "D", true),
            ("C", "A", false),
            ("C", "D", true),
            ("D", "A", false),
            ("D", "C", true),
        ],
    );
}

#[test]
fn f05_name_pattern_is_string_pattern() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f05_name_pattern_is_string_pattern>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:Name xsd:pattern "[a-z]+")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:NMTOKEN xsd:pattern "[a-z0-9]+")))
)
"#,
        &[],
        &[
            ("B", "C", true),
            ("B", "D", true),
            ("C", "B", true),
            ("C", "D", true),
            ("D", "B", false),
            ("D", "C", false),
        ],
    );
}

/// Name ∩ NMTOKEN = Name, and `NCName` ∩ language = language (language ⊑ `NCName` ⊑ Name,
/// `h01`). Hand-derived; `HermiT` misses `E ⊑ D`.
#[test]
fn f06_intersection_name_nmtoken() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f06_intersection_name_nmtoken>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
Declaration(Class(:E))
EquivalentClasses(:B DataSomeValuesFrom(:p DataIntersectionOf(xsd:Name xsd:NMTOKEN)))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:Name))
EquivalentClasses(:D DataSomeValuesFrom(:p DataIntersectionOf(xsd:NCName xsd:language)))
EquivalentClasses(:E DataSomeValuesFrom(:p xsd:language))
)
",
        &[],
        &[
            ("B", "C", true),
            ("B", "D", false),
            ("B", "E", false),
            ("C", "B", true),
            ("C", "D", false),
            ("C", "E", false),
            ("D", "B", true),
            ("D", "C", true),
            ("D", "E", true),
            ("E", "B", true),
            ("E", "C", true),
            ("E", "D", true),
        ],
    );
}

/// Risk 2 of #722 stage 2b: `xsd:Name` with `maxLength 255` is keyed in full (a length window
/// is kept beside the automaton, not unrolled), so `A` (no Name of ≤ 255 characters has
/// ≥ 256) is unsat and `B` (exactly 255) is not.
#[test]
fn f07_name_maxlength_255() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/f07_name_maxlength_255>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:Name xsd:maxLength "255"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:minLength "256"^^xsd:nonNegativeInteger))))
SubClassOf(:B ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:Name xsd:maxLength "255"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:minLength "255"^^xsd:nonNegativeInteger))))
)
"#,
        &["A"],
        &[],
    );
}

/// Identity (XSD 1.1 §2.2.1; `HermiT` and Konclude agree): `"a"^^xsd:token` is the
/// string `"a"`, and so are `"a"^^xsd:NCName` and `"a"^^xsd:language`.
#[test]
fn i01_token_eq_string() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/i01_token_eq_string>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
Declaration(Class(:E))
FunctionalDataProperty(:p)
SubClassOf(:A ObjectIntersectionOf(DataHasValue(:p "a"^^xsd:token) DataHasValue(:p "a")))
SubClassOf(:B ObjectIntersectionOf(DataHasValue(:p "a"^^xsd:token) DataHasValue(:p "b")))
EquivalentClasses(:C DataHasValue(:p "a"^^xsd:NCName))
EquivalentClasses(:D DataHasValue(:p "a"^^xsd:string))
EquivalentClasses(:E DataHasValue(:p "a"^^xsd:language))
)
"#,
        &["B"],
        &[
            ("A", "C", true),
            ("A", "D", true),
            ("A", "E", true),
            ("C", "A", false),
            ("C", "D", true),
            ("C", "E", true),
            ("D", "A", false),
            ("D", "C", true),
            ("D", "E", true),
            ("E", "A", false),
            ("E", "C", true),
            ("E", "D", true),
        ],
    );
}

#[test]
fn i02_oneof_mixed() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/i02_oneof_mixed>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
FunctionalDataProperty(:p)
EquivalentClasses(:A DataSomeValuesFrom(:p DataOneOf("a"^^xsd:Name)))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("a")))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NCName) DataAllValuesFrom(:p DataOneOf("a"))))
)
"#,
        &[],
        &[
            ("A", "B", true),
            ("A", "C", false),
            ("B", "A", true),
            ("B", "C", false),
            ("C", "A", true),
            ("C", "B", true),
        ],
    );
}

#[test]
fn i03_language_case() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/i03_language_case>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
FunctionalDataProperty(:p)
SubClassOf(:A ObjectIntersectionOf(DataHasValue(:p "en"^^xsd:language) DataHasValue(:p "EN"^^xsd:language)))
SubClassOf(:B DataHasValue(:p "EN"^^xsd:language))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn i04_derived_literal_vs_range() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/i04_derived_literal_vs_range>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
DataPropertyRange(:p xsd:NCName)
SubClassOf(:A DataHasValue(:p "a"^^xsd:token))
SubClassOf(:B DataHasValue(:p "a b"^^xsd:token))
SubClassOf(:C DataHasValue(:p "a:b"^^xsd:Name))
)
"#,
        &["B", "C"],
        &[],
    );
}

#[test]
fn i05_oneof_derived_in_range() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/i05_oneof_derived_in_range>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("ab"^^xsd:NMTOKEN "cd"^^xsd:language)))
EquivalentClasses(:C DataSomeValuesFrom(:p xsd:NCName))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("ab" "c d"^^xsd:token)))
)
"#,
        &[],
        &[
            ("B", "C", true),
            ("B", "D", false),
            ("C", "B", false),
            ("C", "D", false),
            ("D", "B", false),
            ("D", "C", false),
        ],
    );
}

/// `é` and `中` are `NameStartChar` (XML [4]); U+00B7 `·` is a `NameChar` only ([4a]), so
/// `"·a"` is an NMTOKEN and no Name, and `"a·"` is a Name.
#[test]
fn u01_name_unicode() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u01_name_unicode>
Declaration(DataProperty(:p))
Declaration(Class(:NameDot))
Declaration(Class(:NameE))
Declaration(Class(:NameHan))
Declaration(Class(:NameMid))
Declaration(Class(:NmtokDot))
FunctionalDataProperty(:p)
SubClassOf(:NameE ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("é"))))
SubClassOf(:NameHan ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NCName) DataAllValuesFrom(:p DataOneOf("中文"))))
SubClassOf(:NameMid ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("a·"))))
SubClassOf(:NameDot ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:Name) DataAllValuesFrom(:p DataOneOf("·a"))))
SubClassOf(:NmtokDot ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:NMTOKEN) DataAllValuesFrom(:p DataOneOf("·a"))))
)
"#,
        &["NameDot"],
        &[
            ("NameE", "NameHan", false),
            ("NameE", "NameMid", false),
            ("NameE", "NmtokDot", false),
            ("NameHan", "NameE", false),
            ("NameHan", "NameMid", false),
            ("NameHan", "NmtokDot", false),
            ("NameMid", "NameE", false),
            ("NameMid", "NameHan", false),
            ("NameMid", "NmtokDot", false),
            ("NmtokDot", "NameE", false),
            ("NmtokDot", "NameHan", false),
            ("NmtokDot", "NameMid", false),
        ],
    );
}

/// Ill-typed derived literals (the #728 N1 contract): OWL 2 takes a lexical form as it
/// is, so `" a "^^xsd:token`, `"a:b"^^xsd:NCName` and `"en_US"^^xsd:language` are in no
/// lexical space. `HermiT` throws `MalformedLiteralException`; rustdl never concludes from
/// them (no clash with `"b"` or `"a"`, nothing derived) and lists them in `dropped`. The
/// control `D` is well typed: `"a"^^xsd:token` is the string `"a"`, which is not `"b"`.
#[test]
fn w01_illtyped_no_clash() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/w01>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
Declaration(Class(:E))
FunctionalDataProperty(:p)
SubClassOf(:A ObjectIntersectionOf(DataHasValue(:p " a "^^xsd:token) DataHasValue(:p "b")))
SubClassOf(:B ObjectIntersectionOf(DataHasValue(:p "a:b"^^xsd:NCName) DataHasValue(:p "b")))
SubClassOf(:C ObjectIntersectionOf(DataHasValue(:p "en_US"^^xsd:language) DataHasValue(:p "b")))
SubClassOf(:D ObjectIntersectionOf(DataHasValue(:p "a"^^xsd:token) DataHasValue(:p "b")))
SubClassOf(:E ObjectIntersectionOf(DataHasValue(:p " a "^^xsd:token) DataHasValue(:p "a")))
)
"#,
        &["D"],
        &[
            ("A", "B", false),
            ("A", "C", false),
            ("A", "E", false),
            ("B", "A", false),
            ("B", "C", false),
            ("B", "E", false),
            ("C", "A", false),
            ("C", "B", false),
            ("C", "E", false),
            ("E", "A", false),
            ("E", "B", false),
            ("E", "C", false),
        ],
    );
}

/// The ill-typed literals of `w01` are not silently ignored: each axiom that holds one is
/// listed in `dropped`, and completeness is not claimed.
#[test]
fn w02_ill_typed_literals_are_signalled() {
    let src = r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/w02>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
SubClassOf(:A DataHasValue(:p " a "^^xsd:token))
SubClassOf(:B DataHasValue(:p "a:b"^^xsd:NCName))
SubClassOf(:C DataHasValue(:p "en_US"^^xsd:language))
)
"#;
    let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut Cursor::new(src.to_string()),
        ParserConfiguration::default(),
    )
    .expect("parse ofn");
    let c = owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(30))
        .expect("classify");
    assert!(!c.completeness_guaranteed());
    assert_eq!(c.stats().dropped.total(), 3, "{:?}", c.stats().dropped);
}
