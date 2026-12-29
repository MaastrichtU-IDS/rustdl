//! #896: `≥n d.K` over a data range has no successor node in the main tableau, so nothing
//! that follows from having a `d`-value was found there: `≥1 d ⊑ T`, a domain on a
//! super-property, `∃d.K ⊑ T`. All tests ask the main tableau alone
//! (`RUSTDL_HYPERTABLEAU=0`). `HermiT` gives every answer asserted here.
#![allow(clippy::unwrap_used, unsafe_code)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

/// `K` is `[0, 4]`, `$WIDE` holds it, `$FAR` is disjoint from it.
fn onto(body: &str) -> SetOntology<RcStr> {
    static MAIN_TABLEAU: std::sync::Once = std::sync::Once::new();
    // SAFETY: the only write, before any test of this binary reads the environment.
    MAIN_TABLEAU.call_once(|| unsafe { std::env::set_var("RUSTDL_HYPERTABLEAU", "0") });
    let range = |lo, hi| {
        format!(
            "DatatypeRestriction(xsd:integer xsd:minInclusive \"{lo}\"^^xsd:integer \
             xsd:maxInclusive \"{hi}\"^^xsd:integer)"
        )
    };
    let body = (body.replace("$K", &range(0, 4)))
        .replace("$WIDE", &range(0, 9))
        .replace("$FAR", &range(20, 30));
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/x>\n\
         Declaration(Class(:U)) Declaration(Class(:T)) Declaration(DataProperty(:d))\n{body}\n)\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

fn below(body: &str) -> bool {
    owl_dl_reasoner::is_subclass_of(&onto(body), "http://t/U", "http://t/T").unwrap()
}

fn satisfiable(body: &str) -> bool {
    owl_dl_reasoner::is_class_satisfiable(&onto(body), "http://t/U").unwrap()
}

/// What `U` is told, each time some value of `d` in `K`, or one of two such demands.
const DEMANDS: &[&str] = &[
    "SubClassOf(:U DataMinCardinality(1 :d $K))",
    "SubClassOf(:U DataMinCardinality(3 :d $K))",
    "SubClassOf(:U DataExactCardinality(1 :d $K))",
    "SubClassOf(:U ObjectComplementOf(DataMaxCardinality(0 :d $K)))",
    "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d $K))
     SubClassOf(:B DataMinCardinality(2 :d $K))",
    "FunctionalDataProperty(:d) SubClassOf(:U DataMinCardinality(1 :d $K))",
];

/// Negatives first. In each, some model has a `U` that is no `T`.
#[test]
fn nothing_follows_without_a_value() {
    for body in [
        "SubClassOf(:U DataMinCardinality(0 :d $K)) SubClassOf(DataMinCardinality(1 :d) :T)",
        "SubClassOf(:U DataMaxCardinality(1 :d $K)) SubClassOf(DataMinCardinality(1 :d) :T)",
        // One value is not two.
        "SubClassOf(:U DataMinCardinality(1 :d $K)) SubClassOf(DataMinCardinality(2 :d) :T)",
        // The sub-property has a domain, the property has not.
        "SubClassOf(:U DataMinCardinality(1 :d $K)) SubDataPropertyOf(:e :d)
         SubClassOf(DataMinCardinality(1 :e) :T)",
        // The value may lie outside the range asked about.
        "SubClassOf(:U DataMinCardinality(1 :d $WIDE)) SubClassOf(DataSomeValuesFrom(:d $K) :T)",
        "SubClassOf(:U DataMinCardinality(1 :d $FAR)) SubClassOf(DataSomeValuesFrom(:d $K) :T)",
        // No value of another property, or of a sub-property, in the range.
        "SubClassOf(:U DataMinCardinality(1 :d $K)) SubClassOf(:U :Q)
         SubClassOf(ObjectIntersectionOf(:Q DataSomeValuesFrom(:e $K)) owl:Nothing)",
        "SubClassOf(:U DataMinCardinality(1 :d $K)) SubClassOf(:U :Q) SubDataPropertyOf(:e :d)
         SubClassOf(ObjectIntersectionOf(:Q DataSomeValuesFrom(:e $K)) owl:Nothing)",
        // Only one case has a value.
        "SubClassOf(:U ObjectUnionOf(:Q DataMinCardinality(1 :d $K)))
         SubClassOf(DataMinCardinality(1 :d) :T)",
    ] {
        assert!(!below(body), "{body}");
        assert!(satisfiable(body), "{body}");
    }
}

/// The value is demanded in one case only, and what follows from it clashes with both
/// members of a second union. The search has to go back to the first union: a conclusion
/// without the demand's dependencies would make `U` empty.
#[test]
fn a_demand_that_is_taken_back_takes_its_conclusions_with_it() {
    let two = "SubClassOf(:U ObjectUnionOf(:X :Y))";
    let demand = "SubClassOf(:U ObjectUnionOf(DataMinCardinality(1 :d $K) :Q))";
    let on_t =
        "SubClassOf(DataMinCardinality(1 :d) :T) DisjointClasses(:T :X) DisjointClasses(:T :Y)";
    // `X` and `Y` each get `∀d.¬K`.
    let no_value = "SubClassOf(ObjectIntersectionOf(:X DataSomeValuesFrom(:d $K)) owl:Nothing)
        SubClassOf(ObjectIntersectionOf(:Y DataSomeValuesFrom(:d $K)) owl:Nothing)";
    // The `∀d.¬K` is the one that is taken back.
    let filter_first = "SubClassOf(:U ObjectUnionOf(:P :Q))
        SubClassOf(ObjectIntersectionOf(:P DataSomeValuesFrom(:d $K)) owl:Nothing)
        SubClassOf(:X DataMinCardinality(1 :d $K)) SubClassOf(:Y DataMinCardinality(2 :d $K))";
    for body in [
        format!("{demand} {two} {on_t}"),
        format!("{two} {demand} {on_t}"),
        format!("{demand} {two} {no_value}"),
        format!("{two} {filter_first}"),
    ] {
        assert!(satisfiable(&body), "{body}");
        let without = format!("{body} SubClassOf(:Q owl:Nothing)");
        assert!(!satisfiable(&without), "{without}");
    }
}

/// The same with a value in both cases, so that the search meets the one that clashes
/// first in one of the two forms, whichever case it tries first.
#[test]
fn a_clash_of_one_case_leaves_the_other() {
    let demands = "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:U ObjectUnionOf(:X :Y))";
    let not_with = |c: &str, p: &str| {
        format!("SubClassOf(ObjectIntersectionOf(:{c} DataSomeValuesFrom(:{p} $K)) owl:Nothing)")
    };
    let values =
        "SubClassOf(:A DataMinCardinality(1 :d $K)) SubClassOf(:B DataMinCardinality(1 :e $K))";
    for p in ["d", "e"] {
        let on_t = format!(
            "{values} SubClassOf(DataMinCardinality(1 :{p}) :T) DisjointClasses(:T :X)
             DisjointClasses(:T :Y)"
        );
        let demand_first = format!("{values} {} {}", not_with("X", p), not_with("Y", p));
        let filter_first = format!(
            "{} {} SubClassOf(:X DataMinCardinality(1 :{p} $K))
             SubClassOf(:Y DataMinCardinality(2 :{p} $K))",
            not_with("A", "d"),
            not_with("B", "e")
        );
        for case in [on_t, demand_first, filter_first] {
            assert!(satisfiable(&format!("{demands} {case}")), "{p}: {case}");
        }
    }
}

#[test]
fn having_a_value_is_enough() {
    for demand in DEMANDS {
        for rule in [
            "SubClassOf(DataMinCardinality(1 :d) :T)",
            "SubClassOf(DataSomeValuesFrom(:d rdfs:Literal) :T)",
            "DataPropertyDomain(:d :T)",
            "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(0 :d)))",
            "SubDataPropertyOf(:d :e) SubClassOf(DataMinCardinality(1 :e) :T)",
            "SubClassOf(DataMinCardinality(1 :d) ObjectUnionOf(:T :S)) DisjointClasses(:S :U)",
        ] {
            assert!(below(&format!("{demand} {rule}")), "{demand} {rule}");
        }
    }
}

#[test]
fn a_value_in_the_range_is_enough() {
    for demand in DEMANDS {
        for rule in [
            "SubClassOf(DataSomeValuesFrom(:d $K) :T)",
            "SubClassOf(DataSomeValuesFrom(:d $WIDE) :T)",
            "SubDataPropertyOf(:d :e) SubClassOf(DataSomeValuesFrom(:e $K) :T)",
        ] {
            assert!(below(&format!("{demand} {rule}")), "{demand} {rule}");
        }
    }
}

/// `U` is empty here, so it is below everything, with or without the rule.
#[test]
fn a_demand_that_cannot_be_met_stays_a_clash() {
    for body in [
        "SubClassOf(:U DataMinCardinality(6 :d $K)) DataPropertyDomain(:d :S)",
        "SubClassOf(:U DataMinCardinality(1 :d $K)) SubClassOf(:U DataMaxCardinality(0 :d))
         DataPropertyDomain(:d :S)",
        "FunctionalDataProperty(:d) SubClassOf(:U DataMinCardinality(2 :d $K))",
        "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d $K))
         SubClassOf(:B DataMinCardinality(2 :d $K)) SubClassOf(DataSomeValuesFrom(:d $K) owl:Nothing)",
        "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d $K))
         SubClassOf(:B DataMinCardinality(2 :d $K)) SubClassOf(DataMinCardinality(1 :d) owl:Nothing)",
    ] {
        assert!(!satisfiable(body), "{body}");
    }
    // Two disjoint properties can have different values.
    let body = "DisjointDataProperties(:d :e) SubClassOf(:U DataMinCardinality(1 :d $K))
        SubClassOf(:U DataMinCardinality(1 :e $K)) DataPropertyDomain(:d :S)
        DataPropertyDomain(:e :S)";
    assert!(satisfiable(body));
}
