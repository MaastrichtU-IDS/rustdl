//! #917: `justify` and `repair` decide data property inclusion and disjointness for every
//! value, not for the literal 0. The old probe asserted `"0"^^xsd:integer`, so an axiom
//! about 0 read as one about all values, and a range that excludes 0 as a "no".
//!
//! Each expected answer is argued in its case's comment. `Unknown` is allowed only in
//! `open_when_no_engine_can_decide`.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::justify::{
    Entailment, Verdict, entails_reporting, find_one_justification_reporting,
};

fn onto(axioms: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<urn:t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<urn:t>
Declaration(DataProperty(:p)) Declaration(DataProperty(:q)) Declaration(Class(:C))
{axioms})"
    );
    read(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

/// `p ⊑ q`
fn sub() -> Entailment {
    Entailment::SubDataProperty {
        sub: "urn:t#p".into(),
        sup: "urn:t#q".into(),
    }
}

/// `p` and `q` disjoint
fn disjoint() -> Entailment {
    Entailment::DisjointDataProperties {
        a: "urn:t#p".into(),
        b: "urn:t#q".into(),
    }
}

fn equivalent() -> Entailment {
    Entailment::EquivalentDataProperties {
        a: "urn:t#p".into(),
        b: "urn:t#q".into(),
    }
}

#[track_caller]
fn check(axioms: &str, q: &Entailment, want: Verdict) {
    assert_eq!(
        entails_reporting(&onto(axioms), q).unwrap(),
        want,
        "{q:?} over {axioms}"
    );
}

const ZERO: &str = "\"0\"^^xsd:integer";
const ONE: &str = "\"1\"^^xsd:integer";

/// `p` value `v` implies `q` value `w`.
fn value_implies(v: &str, w: &str) -> String {
    format!("SubClassOf(DataHasValue(:p {v}) DataHasValue(:q {w}))\n")
}

/// No individual has the value `v` for both.
fn value_excludes(v: &str) -> String {
    format!("SubClassOf(DataHasValue(:p {v}) ObjectComplementOf(DataHasValue(:q {v})))\n")
}

/// An axiom about one value, whichever it is, says nothing about the others:
/// `p = {(a, 2)}, q = ∅` and `p = q = {(a, 2)}` are the counter-models.
#[test]
fn one_value_is_not_every_value() {
    for v in [
        ZERO,
        ONE,
        "\"7340033\"^^xsd:integer",
        "\"x\"",
        "\"true\"^^xsd:boolean",
        "\"1.5\"^^xsd:double",
    ] {
        check(&value_implies(v, v), &sub(), Verdict::NotEntailed);
        check(&value_excludes(v), &disjoint(), Verdict::NotEntailed);
    }
    let both = value_implies(ZERO, ZERO)
        + "SubClassOf(DataHasValue(:q \"0\"^^xsd:integer) DataHasValue(:p \"0\"^^xsd:integer))";
    check(&both, &equivalent(), Verdict::NotEntailed);
}

/// Neither is entailed: `p = {(a, v)}, q = ∅` and `p = q = {(a, v)}` satisfy each, for a
/// `v` in the ranges.
#[test]
fn unrelated_properties() {
    for axioms in [
        "",
        "DataPropertyRange(:p xsd:string)",
        "DataPropertyRange(:p xsd:integer) DataPropertyRange(:q xsd:integer)",
        "DataPropertyRange(:p xsd:boolean) DataPropertyRange(:q xsd:boolean)",
        "FunctionalDataProperty(:p) FunctionalDataProperty(:q)",
        "DataPropertyDomain(:p :C) DataPropertyDomain(:q :C)",
        "SubDataPropertyOf(:p :r) SubDataPropertyOf(:q :r)",
        // A rule relates the values of named individuals only.
        "DLSafeRule(Body(DataPropertyAtom(:r Variable(<urn:x>) Variable(<urn:y>))) \
         Head(DataPropertyAtom(:q Variable(<urn:x>) Variable(<urn:y>))))",
    ] {
        check(axioms, &sub(), Verdict::NotEntailed);
        check(axioms, &disjoint(), Verdict::NotEntailed);
    }
    // `p ⊑ q` with an integer value is no disjointness.
    check(
        "SubDataPropertyOf(:p :q)",
        &disjoint(),
        Verdict::NotEntailed,
    );
    // The ranges share 1: `p = q = {(a, 1)}`; and 0 is a `p`-value only.
    let ranges = "DataPropertyRange(:p DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))
        DataPropertyRange(:q DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))";
    check(ranges, &disjoint(), Verdict::NotEntailed);
    check(ranges, &sub(), Verdict::NotEntailed);
}

/// The axiom is there. A range without 0 does not take it away.
#[test]
fn asserted_axioms_are_entailed_whatever_the_range() {
    for range in [
        "",
        "DataPropertyRange(:p xsd:string)",
        "DataPropertyRange(:p xsd:boolean)",
        "DataPropertyRange(:p DataOneOf(\"1\"^^xsd:integer))",
        "DataPropertyRange(:p DatatypeRestriction(xsd:integer xsd:minInclusive \"5\"^^xsd:integer))",
        "DataPropertyRange(:q xsd:dateTime)",
        "FunctionalDataProperty(:p)",
    ] {
        check(
            &format!("SubDataPropertyOf(:p :q) {range}"),
            &sub(),
            Verdict::Entailed,
        );
        check(
            &format!("DisjointDataProperties(:p :q) {range}"),
            &disjoint(),
            Verdict::Entailed,
        );
        check(
            &format!("EquivalentDataProperties(:p :q) {range}"),
            &equivalent(),
            Verdict::Entailed,
        );
    }
}

/// `p` has no value at all, so it is included in `q` and disjoint from it.
#[test]
fn an_empty_property() {
    for axioms in [
        "DataPropertyDomain(:p owl:Nothing)",
        "DataPropertyDomain(:p :C) SubClassOf(:C owl:Nothing)",
        "DataPropertyRange(:p xsd:string) DataPropertyRange(:p xsd:integer)",
        "SubClassOf(owl:Thing DataMaxCardinality(0 :p))",
        "DisjointDataProperties(:p :r) SubDataPropertyOf(:p :r)",
        "SubDataPropertyOf(:p owl:bottomDataProperty)",
    ] {
        check(axioms, &sub(), Verdict::Entailed);
        check(axioms, &disjoint(), Verdict::Entailed);
    }
}

/// Entailed without a told axiom between `p` and `q`.
#[test]
fn entailed_through_other_axioms() {
    // No value is a string and an integer.
    check(
        "DataPropertyRange(:p xsd:string) DataPropertyRange(:q xsd:integer)",
        &disjoint(),
        Verdict::Entailed,
    );
    // Both values are the one `r`-value.
    let functional = "FunctionalDataProperty(:r) SubDataPropertyOf(:p :r) SubDataPropertyOf(:q :r)
        SubClassOf(DataSomeValuesFrom(:p rdfs:Literal) DataSomeValuesFrom(:q rdfs:Literal))";
    check(functional, &sub(), Verdict::Entailed);
    // Nothing has both properties.
    check(
        "SubClassOf(DataSomeValuesFrom(:p rdfs:Literal) \
         ObjectComplementOf(DataSomeValuesFrom(:q rdfs:Literal)))",
        &disjoint(),
        Verdict::Entailed,
    );
}

/// A told range that lists all values: every one of them is a `q`-value (or none is), so
/// the inclusion (the disjointness) holds; with one left out it does not.
#[test]
fn a_finite_range_is_checked_value_by_value() {
    let range = "DataPropertyRange(:p DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))\n";
    let all = range.to_owned() + &value_implies(ZERO, ZERO) + &value_implies(ONE, ONE);
    check(&all, &sub(), Verdict::Entailed);
    let one_left = range.to_owned() + &value_implies(ZERO, ZERO);
    check(&one_left, &sub(), Verdict::NotEntailed);
    let wrong_value = range.to_owned() + &value_implies(ZERO, ZERO) + &value_implies(ONE, ZERO);
    check(&wrong_value, &sub(), Verdict::NotEntailed);
    let none = range.to_owned() + &value_excludes(ZERO) + &value_excludes(ONE);
    check(&none, &disjoint(), Verdict::Entailed);
    let one_shared = range.to_owned() + &value_excludes(ZERO);
    check(&one_shared, &disjoint(), Verdict::NotEntailed);
    let (t, f) = ("\"true\"^^xsd:boolean", "\"false\"^^xsd:boolean");
    let boolean = "DataPropertyRange(:p xsd:boolean)\n".to_owned()
        + &value_implies(t, t)
        + &value_implies(f, f);
    check(&boolean, &sub(), Verdict::Entailed);
}

/// `p` has the values 0 and 1 only, by a range that is no list, and both are `q`-values:
/// entailed, but it needs a case split that no engine does. Never a definite "no".
#[test]
fn open_when_no_engine_can_decide() {
    let axioms = "DataPropertyRange(:p DatatypeRestriction(xsd:integer \
         xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"1\"^^xsd:integer))\n"
        .to_owned()
        + &value_implies(ZERO, ZERO)
        + &value_implies(ONE, ONE);
    check(&axioms, &sub(), Verdict::Unknown);
    let o = onto(&axioms);
    let found = find_one_justification_reporting(&o, &sub()).unwrap();
    assert!(found.justifications.is_empty() && found.incomplete);
    assert!(found.data_values_undecided && !found.no_verdict);
    let repairs = owl_dl_reasoner::find_repairs(&o, &sub(), 5).unwrap();
    assert!(!repairs.entailed && repairs.incomplete && repairs.data_values_undecided);
}

/// A data range elsewhere that may need a case split does not open this question.
#[test]
fn an_unrelated_case_split_does_not_open_the_question() {
    let elsewhere = "DataPropertyRange(:s DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))
        SubClassOf(DataHasValue(:s \"0\"^^xsd:integer) :C)";
    check(elsewhere, &sub(), Verdict::NotEntailed);
    check(elsewhere, &disjoint(), Verdict::NotEntailed);
    let o = onto(elsewhere);
    assert!(
        !find_one_justification_reporting(&o, &sub())
            .unwrap()
            .data_values_undecided
    );
}

/// The justification is the axioms that matter, and `repair` removes one of them.
#[test]
fn justification_and_repair() {
    let o = onto("SubDataPropertyOf(:p :q) DataPropertyRange(:p xsd:string)");
    let found = find_one_justification_reporting(&o, &sub()).unwrap();
    assert_eq!(found.status, Verdict::Entailed);
    assert_eq!(found.justifications[0].axioms.len(), 1);
    let repairs = owl_dl_reasoner::find_repairs(&o, &sub(), 5).unwrap();
    assert!(repairs.entailed);
    assert_eq!(repairs.repairs.len(), 1);
    assert_eq!(repairs.repairs[0].remove.len(), 1);
    // Nothing to repair where 0 alone is concerned.
    let o = onto(&value_implies(ZERO, ZERO));
    let repairs = owl_dl_reasoner::find_repairs(&o, &sub(), 5).unwrap();
    assert!(!repairs.entailed && !repairs.incomplete && repairs.repairs.is_empty());
}

/// Every value is a value of the top property, so nothing is needed to show it.
#[test]
fn the_top_property_includes_every_other() {
    const TOP: &str = "http://www.w3.org/2002/07/owl#topDataProperty";
    let sub = |sub: &str, sup: &str| Entailment::SubDataProperty {
        sub: sub.into(),
        sup: sup.into(),
    };
    // Not the converse, nor two unrelated properties, nor disjointness.
    check("", &sub(TOP, "urn:t#p"), Verdict::NotEntailed);
    check("", &sub("urn:t#p", "urn:t#q"), Verdict::NotEntailed);
    let apart = Entailment::DisjointDataProperties {
        a: "urn:t#p".into(),
        b: TOP.into(),
    };
    check("", &apart, Verdict::NotEntailed);
    for p in ["urn:t#p", TOP] {
        let o = onto("DataPropertyRange(:p xsd:integer) SubDataPropertyOf(:p :q)");
        let found = find_one_justification_reporting(&o, &sub(p, TOP)).unwrap();
        assert_eq!(found.status, Verdict::Entailed);
        assert!(found.justifications[0].axioms.is_empty(), "{p}");
        assert!(found.justifications[0].minimal_guaranteed && !found.incomplete);
    }
}

/// Two told ranges of `p` list its values, and no value is in both, so `p` is empty. Which
/// list was tried hung on the set's random order, and the boolean one alone gave "not
/// entailed": conversion drops an enumeration of several datatypes, so `true` looked allowed.
#[test]
fn every_told_list_of_values_is_tried() {
    let axioms = |more: &str| {
        format!(
            "DataPropertyRange(:p DataOneOf(\"2\"^^xsd:integer \"a\"))
             SubClassOf(DataHasValue(:q \"a\") ObjectComplementOf(DataHasValue(:p \"a\")))
             SubClassOf(DataHasValue(:q \"2\"^^xsd:integer)
                 ObjectComplementOf(DataHasValue(:p \"2\"^^xsd:integer)))
             {more}"
        )
    };
    // With the enumeration alone 2 and "a" are values of `p`, but not of `q`.
    check(&axioms(""), &sub(), Verdict::NotEntailed);
    let empty = axioms("DataPropertyRange(:p xsd:boolean)");
    // Each parse draws a new order.
    for _ in 0..12 {
        check(&empty, &sub(), Verdict::Entailed);
    }
}

/// Conversion drops an enumeration of several datatypes, and then nothing else puts the "no"
/// in doubt. The told lists still say what values there are.
#[test]
fn a_dropped_enumeration_still_lists_the_values() {
    let list = |values: &str| format!("DataPropertyRange(:p DataOneOf({values}))");
    let boolean = "DataPropertyRange(:p xsd:boolean)";
    let one_of_two = list("\"a\" \"1\"^^xsd:integer");
    let implies = value_implies("\"1\"^^xsd:integer", "\"1\"^^xsd:integer");
    // Some value is left that is no value of `q`.
    for axioms in [
        one_of_two.clone(),
        format!("{one_of_two} {implies}"),
        format!(
            "{one_of_two} {} {implies}",
            list("\"b\" \"a\" \"1\"^^xsd:integer")
        ),
        format!(
            "{} {boolean} {implies}",
            list("\"true\"^^xsd:boolean \"1\"^^xsd:integer")
        ),
    ] {
        check(&axioms, &sub(), Verdict::NotEntailed);
    }
    // Only 1 is left, or nothing.
    for axioms in [
        format!("{} {boolean}", list("\"a\" \"2\"^^xsd:integer")),
        format!(
            "{one_of_two} {} {implies}",
            list("\"b\" \"1\"^^xsd:integer")
        ),
        format!("{one_of_two} {}", list("\"b\" \"2\"^^xsd:integer")),
    ] {
        check(&axioms, &sub(), Verdict::Entailed);
    }
}
