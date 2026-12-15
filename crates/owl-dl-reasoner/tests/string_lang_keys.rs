//! #722 (stage 2a): facet-restricted `xsd:string` as exact string-language keys. Every
//! expectation is `HermiT`'s, recorded in `~/rustdl/sweeps/assurance/722/pr2a/can`, with
//! two exceptions: `n06` follows the XSD spec (`.` is `[^\n\r]`, so `.*` is not every
//! string), where `HermiT` (brics semantics) differs and Konclude agrees with the spec;
//! and the `u*` tests (Unicode classes, `\d`, `\w`, subtraction), which brics cannot
//! read: those are derived by hand from the Unicode categories, each with a
//! `DataOneOf` twin or a disjoint-category control, and the derivation is in its comment.
//! Every pair of named classes is checked both ways, so a missing edge fails too. The
//! `n*` tests are the negatives: a wrong relation between two languages, a wrong
//! normalisation or a wrong key reports a false unsat or a false subsumption there.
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

#[test]
fn n01_overlap_not_disjoint() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n01_overlap_not_disjoint>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-c0-9]+")))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn n02_not_subset() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n02_not_subset>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+[0-9]")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
)
"#,
        &[],
        &[("B", "C", false), ("C", "B", false)],
    );
}

#[test]
fn n03_length_window_nonempty() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n03_length_window_nonempty>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]*" xsd:minLength "3"^^xsd:nonNegativeInteger xsd:maxLength "3"^^xsd:nonNegativeInteger)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn n04_big_finite_vs_oneof() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n04_big_finite_vs_oneof>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{2}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DataOneOf("aa" "ab" "ac" "ad" "ae" "af" "ag" "ah" "ai" "aj" "ak" "al" "am" "an" "ao" "ap" "aq" "ar" "as" "at" "au" "av" "aw" "ax" "ay" "az" "ba" "bb" "bc" "bd" "be" "bf" "bg" "bh" "bi" "bj" "bk" "bl" "bm" "bn" "bo" "bp" "bq" "br" "bs" "bt" "bu" "bv" "bw" "bx" "by" "bz" "ca" "cb" "cc" "cd" "ce" "cf" "cg" "ch" "ci" "cj" "ck" "cl" "cm")))
)
"#,
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n05_set_not_in_lang() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n05_set_not_in_lang>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("a1" "b")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z][0-9]")))
)
"#,
        &[],
        &[("B", "C", false), ("C", "B", false)],
    );
}

/// Adjudicated by the XSD spec and Konclude, not `HermiT`: `.` is `[^\n\r]` (XSD 1.1
/// Part 2 Appendix G), so a string with a newline is in `B` and not in `C`. `HermiT`'s brics
/// `.` matches newlines too and reports `B ≡ C`; Konclude reports only `C ⊑ B`.
#[test]
fn n06_dot_is_not_everything() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n06_dot_is_not_everything>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:string))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern ".*")))
)
"#,
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n07_complement_overlap_sat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n07_complement_overlap_sat>
Declaration(DataProperty(:p))
Declaration(Class(:A))
DataPropertyRange(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z0-9]+")))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn n08_infinite_min_card_sat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n08_infinite_min_card_sat>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataMinCardinality(5 :p DatatypeRestriction(xsd:string xsd:pattern "[ab]+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]+")))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn n09_capped_pattern_no_fp() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n09_capped_pattern_no_fp>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*a[ab]{15}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*b[ab]{15}")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*a[ab]{15}")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*b[ab]{15}")))
)
"#,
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
fn n10_def_negative_side() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n10_def_negative_side>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
Declaration(Datatype(:d))
SubClassOf(DataSomeValuesFrom(:p :d) :A)
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{2}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9a]+")))
)
"#,
        &[],
        &[
            ("A", "B", false),
            ("A", "C", false),
            ("B", "A", true),
            ("B", "C", true),
            ("C", "A", false),
            ("C", "B", false),
        ],
    );
}

#[test]
fn n11_lang_within_set_minus_one() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n11_lang_within_set_minus_one>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-j][0-9]")))
EquivalentClasses(:C DataSomeValuesFrom(:p DataOneOf("a0" "a1" "a2" "a3" "a4" "a5" "a6" "a7" "a8" "a9" "b0" "b1" "b2" "b3" "b4" "b5" "b6" "b7" "b8" "b9" "c0" "c1" "c2" "c3" "c4" "c5" "c6" "c7" "c8" "c9" "d0" "d1" "d2" "d3" "d4" "d5" "d6" "d7" "d8" "d9" "e0" "e1" "e2" "e3" "e4" "e5" "e6" "e7" "e8" "e9" "f0" "f1" "f2" "f3" "f4" "f5" "f6" "f7" "f8" "f9" "g0" "g1" "g2" "g3" "g4" "g5" "g6" "g7" "g8" "g9" "h0" "h1" "h2" "h3" "h4" "h5" "h6" "h7" "h8" "h9" "i0" "i1" "i2" "i3" "i4" "i5" "i6" "i7" "i8" "i9" "j0" "j1" "j2" "j3" "j4" "j5" "j6" "j7" "j8")))
)
"#,
        &[],
        &[("B", "C", false), ("C", "B", true)],
    );
}

#[test]
fn n12_empty_vs_epsilon_forall() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n12_empty_vs_epsilon_forall>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{3}" xsd:maxLength "2"^^xsd:nonNegativeInteger)))
EquivalentClasses(:C DataAllValuesFrom(:p DataOneOf("")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", false)],
    );
}

#[test]
fn n13_complement_of_empty() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n13_complement_of_empty>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:F))
DataPropertyRange(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "[a-z]{3}" xsd:maxLength "2"^^xsd:nonNegativeInteger)))
SubClassOf(:A DataHasValue(:p "x"))
SubClassOf(:F DataHasValue(:p ""))
)
"#,
        &[],
        &[("A", "F", false), ("F", "A", false)],
    );
}

#[test]
fn n14_epsilon_member() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n14_epsilon_member>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]*")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:A DataHasValue(:p ""))
)
"#,
        &[],
        &[
            ("A", "B", true),
            ("A", "C", false),
            ("B", "A", false),
            ("B", "C", false),
            ("C", "A", false),
            ("C", "B", true),
        ],
    );
}

#[test]
fn n15_minlength_admits() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/n15_minlength_admits>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]*" xsd:minLength "3"^^xsd:nonNegativeInteger)))
SubClassOf(:A DataAllValuesFrom(:p DataOneOf("ab" "abc")))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn p01_disjoint_unsat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p01_disjoint_unsat>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p02_subset() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p02_subset>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+[0-9]")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z0-9]+")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", false)],
    );
}

#[test]
fn p03_empty_by_length() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p03_empty_by_length>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{3}" xsd:maxLength "2"^^xsd:nonNegativeInteger)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p04_empty_by_two_patterns() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p04_empty_by_two_patterns>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+" xsd:pattern "[0-9]+")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p05_conjunction_equiv() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p05_conjunction_equiv>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+" xsd:pattern "[a-z]*q[a-z]*")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]*q[a-z]*")))
EquivalentClasses(:D DataSomeValuesFrom(:p DataIntersectionOf(DatatypeRestriction(xsd:string xsd:pattern "[a-z]+") DatatypeRestriction(xsd:string xsd:pattern ".*q.*"))))
)
"#,
        &[],
        &[
            ("B", "C", true),
            ("B", "D", true),
            ("C", "B", true),
            ("C", "D", true),
            ("D", "B", true),
            ("D", "C", true),
        ],
    );
}

#[test]
fn p06_finite_twin() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p06_finite_twin>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "ab|cd")))
EquivalentClasses(:C DataSomeValuesFrom(:p DataOneOf("ab" "cd")))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("ab")))
)
"#,
        &[],
        &[
            ("B", "C", true),
            ("B", "D", false),
            ("C", "B", true),
            ("C", "D", false),
            ("D", "B", true),
            ("D", "C", true),
        ],
    );
}

#[test]
fn p07_literal_member() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p07_literal_member>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:E))
SubClassOf(:A DataHasValue(:p "abc"))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:E DataHasValue(:p "ab1"))
)
"#,
        &[],
        &[
            ("A", "B", true),
            ("A", "E", false),
            ("B", "A", false),
            ("B", "E", false),
            ("E", "A", false),
            ("E", "B", false),
        ],
    );
}

#[test]
fn p08_literal_outside_range() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p08_literal_outside_range>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
SubClassOf(:A DataHasValue(:p "abc"))
SubClassOf(:B DataHasValue(:p "123"))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p09_finite_card_unsat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p09_finite_card_unsat>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataMinCardinality(3 :p DatatypeRestriction(xsd:string xsd:pattern "[ab]")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p10_complement() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p10_complement>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
DataPropertyRange(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
SubClassOf(:A DataHasValue(:p "42"))
SubClassOf(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{2}")))
)
"#,
        &["A", "B"],
        &[],
    );
}

#[test]
fn p11_reporter_def() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p11_reporter_def>
Declaration(DataProperty(:p))
Declaration(Class(:Person))
Declaration(Class(:Q))
Declaration(Class(:Rr))
Declaration(Datatype(:date))
DatatypeDefinition(:date DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
DataPropertyRange(:p :date)
SubClassOf(:Person DataSomeValuesFrom(:p xsd:integer))
SubClassOf(:Q DataHasValue(:p "2020-01-01"))
SubClassOf(:Rr DataHasValue(:p "2020-1-01"))
)
"#,
        &["Person", "Rr"],
        &[],
    );
}

#[test]
fn p12_def_both_sides() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p12_def_both_sides>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
EquivalentClasses(:B DataSomeValuesFrom(:p :d))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{2}")))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9a-f]+")))
)
"#,
        &[],
        &[
            ("B", "C", false),
            ("B", "D", true),
            ("C", "B", true),
            ("C", "D", true),
            ("D", "B", false),
            ("D", "C", false),
        ],
    );
}

#[test]
fn p13_lang_within_set() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p13_lang_within_set>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-j][0-9]")))
EquivalentClasses(:C DataSomeValuesFrom(:p DataOneOf("a0" "a1" "a2" "a3" "a4" "a5" "a6" "a7" "a8" "a9" "b0" "b1" "b2" "b3" "b4" "b5" "b6" "b7" "b8" "b9" "c0" "c1" "c2" "c3" "c4" "c5" "c6" "c7" "c8" "c9" "d0" "d1" "d2" "d3" "d4" "d5" "d6" "d7" "d8" "d9" "e0" "e1" "e2" "e3" "e4" "e5" "e6" "e7" "e8" "e9" "f0" "f1" "f2" "f3" "f4" "f5" "f6" "f7" "f8" "f9" "g0" "g1" "g2" "g3" "g4" "g5" "g6" "g7" "g8" "g9" "h0" "h1" "h2" "h3" "h4" "h5" "h6" "h7" "h8" "h9" "i0" "i1" "i2" "i3" "i4" "i5" "i6" "i7" "i8" "i9" "j0" "j1" "j2" "j3" "j4" "j5" "j6" "j7" "j8" "j9")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", true)],
    );
}

#[test]
fn p14_everything() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p14_everything>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:string))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "(.|\\n|\\r)*")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", true)],
    );
}

#[test]
fn p15_set_in_lang() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p15_set_in_lang>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("a1" "b2")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z][0-9]")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", false)],
    );
}

#[test]
fn p16_length_only() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p16_length_only>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:length "3"^^xsd:nonNegativeInteger)))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:minLength "2"^^xsd:nonNegativeInteger)))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{3}")))
)
"#,
        &[],
        &[
            ("B", "C", true),
            ("B", "D", false),
            ("C", "B", false),
            ("C", "D", false),
            ("D", "B", true),
            ("D", "C", true),
        ],
    );
}

#[test]
fn p17_minlength_excludes() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p17_minlength_excludes>
Declaration(DataProperty(:p))
Declaration(Class(:A))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]*" xsd:minLength "3"^^xsd:nonNegativeInteger)))
SubClassOf(:A DataAllValuesFrom(:p DataOneOf("ab" "xy")))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn p18_set_intersect_lang() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p18_set_intersect_lang>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DataIntersectionOf(DataOneOf("a1" "bb") DatatypeRestriction(xsd:string xsd:pattern "[a-z][0-9]"))))
EquivalentClasses(:C DataSomeValuesFrom(:p DataOneOf("a1")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", true)],
    );
}

/// #727 review: two spellings of one language (`a+`, `aa*`, `a{1,}`) as two ranges of one
/// property: no false clash, and the equivalence is derived (keys differ, languages
/// do not, and only a computed product relates two keys).
#[test]
fn p19_two_spellings_one_language() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p19_two_spellings_one_language>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "a+"))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "aa*"))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a+")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa*")))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a+")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa*")))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a{1,}")))
)
"#,
        &[],
        &[
            ("A", "B", true),
            ("A", "C", true),
            ("A", "D", true),
            ("B", "A", false),
            ("B", "C", true),
            ("B", "D", true),
            ("C", "A", false),
            ("C", "B", true),
            ("C", "D", true),
            ("D", "A", false),
            ("D", "B", true),
            ("D", "C", true),
        ],
    );
}

/// #727 review (Fable): `aa{0,19990}` and `a{1,19991}` are both `{a^k : 1 ≤ k ≤ 19991}`, folded
/// to different values (`a+`, `[0, 19991]` vs `a*`, `[1, 19991]`). As two ranges of one
/// property: no clash, and `B ≡ C`; `D` (`k ≥ 2`) is below both. Hand-derived: `HermiT`
/// gives no answer on a 20,000-state automaton.
#[test]
fn p20_folded_pair() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p20_folded_pair>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "aa{0,19990}"))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "a{1,19991}"))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa{0,19990}")))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa{0,19990}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a{1,19991}")))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a{2,19991}")))
)
"#,
        &[],
        &[
            ("A", "B", true),
            ("A", "C", true),
            ("A", "D", false),
            ("B", "A", false),
            ("B", "C", true),
            ("B", "D", false),
            ("C", "A", false),
            ("C", "B", true),
            ("C", "D", false),
            ("D", "A", false),
            ("D", "B", true),
            ("D", "C", true),
        ],
    );
}

#[test]
fn p21_varchar_ascii() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/p21_varchar_ascii>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:D))
Declaration(Class(:F))
Declaration(Class(:G))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-zA-Z0-9 ]{1,255}")))
EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{1,10}")))
EquivalentClasses(:F DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{256}")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-zA-Z0-9 ]{1,255}")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{300}")))
SubClassOf(:G DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-zA-Z0-9 ]{1,255}")))
SubClassOf(:G DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{200,300}")))
)
"#,
        &["A"],
        &[
            ("B", "D", false),
            ("B", "F", false),
            ("B", "G", false),
            ("D", "B", true),
            ("D", "F", false),
            ("D", "G", false),
            ("F", "B", false),
            ("F", "D", false),
            ("F", "G", false),
            ("G", "B", true),
            ("G", "D", false),
            ("G", "F", false),
        ],
    );
}

/// `\d` is `\p{Nd}`, which strictly contains `[0-9]`: `C ⊑ B`, not `B ⊑ C`. Arabic-Indic
/// "١٢" (U+0661 U+0662, Nd) is in `B` and not in `C`.
#[test]
fn u01_digit_class_wider_than_ascii() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u01_digit_class_wider_than_ascii>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\d{2}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{2}")))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("١٢")))
)
"#,
        &[],
        &[
            ("B", "C", false),
            ("B", "D", false),
            ("C", "B", true),
            ("C", "D", false),
            ("D", "B", true),
            ("D", "C", false),
        ],
    );
}

/// L and Nd are disjoint categories, so `A` is unsat. `\w` is `[^\p{P}\p{Z}\p{C}]`,
/// which contains every letter, so `E` (the control) is satisfiable.
#[test]
fn u02_letters_disjoint_from_digits() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u02_letters_disjoint_from_digits>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:E))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\p{L}+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\d+")))
SubClassOf(:E DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\p{L}+")))
SubClassOf(:E DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\w+")))
)
"#,
        &["A"],
        &[],
    );
}

/// "A", "Z", "É" (U+00C9) are Lu, so `B ⊑ C`; "é" (U+00E9) is Ll, so not `D ⊑ C`. `C` has
/// more than three members, so not `C ⊑ B`.
#[test]
fn u03_uppercase_twin() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u03_uppercase_twin>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("A" "Z" "É")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\p{Lu}")))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("é")))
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

/// `[a-z-[aeiou]]` is the 21 consonants, disjoint from the vowels: `A` is unsat. "bcd" is
/// consonants only (`B ⊑ C`); "abc" contains a vowel (not `D ⊑ C`).
#[test]
fn u04_subtraction() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u04_subtraction>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z-[aeiou]]+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[aeiou]+")))
EquivalentClasses(:B DataSomeValuesFrom(:p DataOneOf("bcd")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z-[aeiou]]+")))
EquivalentClasses(:D DataSomeValuesFrom(:p DataOneOf("abc")))
)
"#,
        &["A"],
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

/// Every `[a-z]` letter is Ll, inside `\w`: `B ⊑ C`. "_" is Pc and "1" is Nd: not
/// `C ⊑ B` (`\w` keeps Nd).
#[test]
fn u05_word_contains_ascii() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u05_word_contains_ascii>
Declaration(DataProperty(:p))
Declaration(Class(:B))
Declaration(Class(:C))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "\\w+")))
)
"#,
        &[],
        &[("B", "C", true), ("C", "B", false)],
    );
}

/// A varchar shape (#727 folds it): `[a-zA-Z0-9 ] ⊆ [\p{L}\p{N} ]`, so `B ⊑ C`. "héllo wörld"
/// (11 characters, letters and a space) is in `C` and not in `B`; `"a_b"` is in neither (`_` is
/// Pc). `A` needs a value of length 1 to 255 and only allows length ≥ 256: unsat. `p21` is
/// the ASCII twin, adjudicated by `HermiT`.
#[test]
fn u06_varchar_unicode() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/u06_varchar_unicode>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:E))
Declaration(Class(:F))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-zA-Z0-9 ]{1,255}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[\\p{L}\\p{N} ]{1,255}")))
EquivalentClasses(:E DataSomeValuesFrom(:p DataOneOf("héllo wörld")))
EquivalentClasses(:F DataSomeValuesFrom(:p DataOneOf("a_b")))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[\\p{L}\\p{N} ]{1,255}")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "x{256,}")))
)
"#,
        &["A"],
        &[
            ("B", "C", true),
            ("B", "E", false),
            ("B", "F", false),
            ("C", "B", false),
            ("C", "E", false),
            ("C", "F", false),
            ("E", "B", false),
            ("E", "C", true),
            ("E", "F", false),
            ("F", "B", false),
            ("F", "C", false),
            ("F", "E", false),
        ],
    );
}
