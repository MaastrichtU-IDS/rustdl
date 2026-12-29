//! #896: `data_case_split_risk` where a condition counts data values: `≤n d.K` may follow
//! from what limits `d`'s values, `≥n d.K` from the values demanded; and where `≤n d.K` is
//! demanded of something that has no name. `HermiT` derives `U ⊑ T` for the plain cases
//! below; rustdl's `classify` does not, and said nothing.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

/// `K` and `J` stand for two disjoint integer ranges.
fn risk(body: &str) -> bool {
    let range = |lo, hi| {
        format!(
            "DatatypeRestriction(xsd:integer xsd:minInclusive \"{lo}\"^^xsd:integer \
             xsd:maxInclusive \"{hi}\"^^xsd:integer)"
        )
    };
    let body = (body.replace("$K", &range(0, 1))).replace("$J", &range(5, 9));
    let src = format!(
        "Prefix(:=<http://ex.org/t#>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)\n\
         Ontology(<http://ex.org/t>\nDeclaration(DataProperty(:d)) Declaration(DataProperty(:e))\n\
         {body}\n)\n"
    );
    let o: SetOntology<RcStr> = read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0;
    let o = owl_dl_core::convert::convert_ontology(&o).unwrap();
    owl_dl_core::convert::data_case_split_risk(&o)
}

const NONE_LEFT: &str = "SubClassOf(DataMaxCardinality(0 :d $K) :T)";

#[test]
fn an_at_most_condition_is_reported_wherever_it_stands() {
    let not_k = "SubClassOf(:U DataAllValuesFrom(:d DataComplementOf($K)))";
    for condition in [
        NONE_LEFT,
        "SubClassOf(DataMaxCardinality(1 :d $K) :T)",
        "EquivalentClasses(:T DataMaxCardinality(0 :d $K))",
        "EquivalentClasses(:T DataExactCardinality(0 :d $K))",
        "SubClassOf(ObjectUnionOf(:S DataMaxCardinality(0 :d $K)) :T)",
        "SubClassOf(ObjectIntersectionOf(:U DataMaxCardinality(0 :d $K)) :T)",
        "SubClassOf(ObjectSomeValuesFrom(:r DataMaxCardinality(0 :d $K)) :T)",
        "SubClassOf(:T2 ObjectComplementOf(DataMaxCardinality(0 :d $K)))",
        "SubClassOf(:T2 ObjectMaxCardinality(2 :r DataMaxCardinality(0 :d $K)))",
        "DisjointClasses(:T2 DataMaxCardinality(0 :d $K))",
        "DisjointUnion(:T DataMaxCardinality(0 :d $K) :S)",
    ] {
        assert!(risk(&format!("{not_k} {condition}")), "{condition}");
    }
}

#[test]
fn every_limit_on_the_values_is_seen() {
    for limit in [
        "SubClassOf(:U DataAllValuesFrom(:d $J))",
        "SubClassOf(:U DataAllValuesFrom(:d rdf:PlainLiteral))",
        "DataPropertyRange(:d DataComplementOf($K))",
        "SubClassOf(:U DataMaxCardinality(0 :d))",
        "FunctionalDataProperty(:d)",
        "SubClassOf(DataSomeValuesFrom(:d $K) owl:Nothing)",
        "SubClassOf(DataMinCardinality(2 :d $K) :X)",
        "DataPropertyDomain(:d :X)",
        "SubDataPropertyOf(:d :e) SubClassOf(:U DataAllValuesFrom(:e $J))",
        "EquivalentDataProperties(:d :e) SubClassOf(:U DataMaxCardinality(0 :e))",
        "SubClassOf(:U ObjectComplementOf(DataHasValue(:d \"1\"^^xsd:integer)))",
    ] {
        assert!(risk(&format!("{limit} {NONE_LEFT}")), "{limit}");
    }
}

#[test]
fn an_unqualified_condition_is_reported_where_a_range_bears_on_it() {
    let few = "SubClassOf(DataMaxCardinality(2 :d) :T)";
    assert!(risk(&format!(
        "{few} SubClassOf(:U DataAllValuesFrom(:d $K))"
    )));
    assert!(risk(&format!(
        "{few} SubClassOf(:U DataMaxCardinality(1 :d $K))
         SubClassOf(:U DataMaxCardinality(0 :d DataComplementOf($K)))"
    )));
}

#[test]
fn an_at_least_condition_is_reported_where_a_value_is_demanded() {
    for body in [
        "SubClassOf(:U DataSomeValuesFrom(:d $K)) SubClassOf(DataMinCardinality(1 :d $K) :T)",
        "SubClassOf(:U DataHasValue(:d \"1\"^^xsd:integer))
         EquivalentClasses(:T DataMinCardinality(1 :d $K))",
        "SubClassOf(:U DataHasValue(:d \"0\"^^xsd:integer))
         SubClassOf(:U DataHasValue(:d \"1\"^^xsd:integer))
         SubClassOf(DataMinCardinality(2 :d $K) :T)",
        "SubDataPropertyOf(:e :d) SubClassOf(:U DataMinCardinality(2 :e $K))
         SubClassOf(DataMinCardinality(2 :d $K) :T)",
    ] {
        assert!(risk(body), "{body}");
    }
}

/// `≤0 d.K` stands where only some cases of a class, or a filler, have to meet it.
#[test]
fn an_at_most_that_is_not_told_of_a_class_is_reported_where_a_value_is_demanded() {
    let some = "SubClassOf(:U DataSomeValuesFrom(:d $K))";
    for body in [
        "SubClassOf(ObjectComplementOf(DataMaxCardinality(0 :d $K)) :T)",
        "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(0 :d $K)))",
        "SubClassOf(owl:Thing DataMaxCardinality(0 :d $K))",
        "SubClassOf(ObjectIntersectionOf(:P :Q) DataMaxCardinality(0 :d $K))",
        "ObjectPropertyDomain(:r DataMaxCardinality(0 :d $K))",
        "ObjectPropertyRange(:r DataMaxCardinality(0 :d $K))",
        "DisjointUnion(:X :T DataMaxCardinality(0 :d $K))",
        "SubClassOf(:X ObjectAllValuesFrom(:r DataMaxCardinality(0 :d $K)))",
        // By way of a named class, and of one below it.
        "SubClassOf(:W DataMaxCardinality(0 :d $K)) SubClassOf(ObjectComplementOf(:W) :T)",
        "EquivalentClasses(:W DataMaxCardinality(0 :d $K)) SubClassOf(:X ObjectUnionOf(:T :W))",
        "SubClassOf(:W DataMaxCardinality(0 :d $K)) SubClassOf(:V :W)
         SubClassOf(:X ObjectSomeValuesFrom(:r ObjectIntersectionOf(:V :Y)))",
    ] {
        assert!(risk(&format!("{some} {body}")), "{body}");
    }
}

/// The wedge has no `≥n d.K`, so it misses what follows from having a value where only some
/// cases of a class, or a filler, demand one.
#[test]
fn a_demand_that_is_not_told_of_a_class_is_reported_where_having_a_value_matters() {
    let cases = "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d $K))
        SubClassOf(:B DataMinCardinality(2 :d $J))";
    let filler = "SubClassOf(:U ObjectSomeValuesFrom(:r :V))
        SubClassOf(:V DataMinCardinality(1 :d $K))";
    let individual = "SubClassOf(:U ObjectHasValue(:r :a))
        ClassAssertion(DataMinCardinality(1 :d $K) :a)";
    let of_its_class = "SubClassOf(:U ObjectHasValue(:r :a)) ClassAssertion(:V :a)
        SubClassOf(:V DataMinCardinality(1 :d $K))";
    for demand in [cases, filler, individual, of_its_class] {
        for rule in [
            "SubClassOf(DataMinCardinality(1 :d) :T)",
            "SubClassOf(DataSomeValuesFrom(:d rdfs:Literal) :T)",
            "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(0 :d)))",
            "SubDataPropertyOf(:d :e) SubClassOf(DataMinCardinality(1 :e) :T)",
            // A domain that is not named, also of a super-property.
            "DataPropertyDomain(:d ObjectIntersectionOf(:T :S))",
            "DataPropertyDomain(:d ObjectComplementOf(:U))",
            "DataPropertyDomain(:d ObjectSomeValuesFrom(:r :P))",
            "DataPropertyDomain(:d ObjectUnionOf(:S ObjectComplementOf(:W)))",
            "SubDataPropertyOf(:d :e) DataPropertyDomain(:e ObjectIntersectionOf(:T :S))",
            // Another range is allowed.
            "SubClassOf(:U DataAllValuesFrom(:d xsd:string))",
            "DataPropertyRange(:d xsd:string)",
            "SubClassOf(ObjectComplementOf(:T) DataAllValuesFrom(:d xsd:string))",
            "SubClassOf(owl:Thing ObjectUnionOf(:T DataAllValuesFrom(:d xsd:string)))",
            "SubClassOf(:V2 DataAllValuesFrom(:d xsd:string)) DisjointUnion(:Z :T :V2)",
        ] {
            assert!(risk(&format!("{demand} {rule}")), "{demand} {rule}");
        }
        // Found: a named domain or a union of such, and what is said of another property.
        for rule in [
            "DataPropertyDomain(:d :T)",
            "DataPropertyDomain(:d ObjectUnionOf(:T :S))",
            "DataPropertyDomain(:e ObjectIntersectionOf(:T :S))",
            "SubClassOf(:U DataAllValuesFrom(:e xsd:string))",
            "SubClassOf(DataMinCardinality(1 :e) :T)",
        ] {
            assert!(!risk(&format!("{demand} {rule}")), "{demand} {rule}");
        }
    }
    // No range: the count and the condition are both unqualified.
    let bare = "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d))
        SubClassOf(:B DataMinCardinality(2 :d)) SubClassOf(DataMinCardinality(1 :d) :T)";
    assert!(!risk(bare));
    // The `∀` allows just what is demanded.
    let same = "SubClassOf(:U ObjectUnionOf(:A :B)) SubClassOf(:A DataMinCardinality(1 :d $K))
        SubClassOf(:B DataMinCardinality(2 :d $K)) DataPropertyRange(:d $K)";
    assert!(!risk(same));
    // Told of the class itself.
    let told = "SubClassOf(:U DataMinCardinality(1 :d $K)) SubClassOf(DataMinCardinality(1 :d) :T)";
    assert!(!risk(told));
}

/// Nothing to compare, or found by every engine.
#[test]
fn other_uses_of_at_most_are_not_reported() {
    for body in [
        // Only demanded.
        "SubClassOf(:U DataMaxCardinality(1 :d $K)) FunctionalDataProperty(:d)",
        "SubClassOf(:U DataExactCardinality(1 :d $K)) DataPropertyRange(:d $K)",
        "SubClassOf(:W DataMaxCardinality(1 :d $K)) SubClassOf(:U ObjectIntersectionOf(:W :X))
         SubClassOf(:U DataSomeValuesFrom(:d $K))",
        // No value is demanded, or only of another property, or as many of the same kind.
        "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(0 :d $K)))",
        "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(0 :d $K)))
         SubClassOf(:U DataSomeValuesFrom(:e $K))",
        "SubClassOf(owl:Thing ObjectUnionOf(:T DataMaxCardinality(1 :d $K)))
         SubClassOf(:U DataMinCardinality(2 :d $K))",
        // Nothing limits `d`, or only the same `≤`, or something limits another property.
        "EquivalentClasses(:T DataMaxCardinality(0 :d $K))",
        "SubClassOf(:U DataMaxCardinality(1 :d $K)) SubClassOf(DataMaxCardinality(1 :d $K) :T)",
        "SubClassOf(:U DataAllValuesFrom(:e $J)) SubClassOf(DataMaxCardinality(0 :d $K) :T)",
        "SubClassOf(:U DataMinCardinality(3 :d $J)) SubClassOf(DataMinCardinality(2 :d $J) :T)",
        "SubClassOf(:U DataSomeValuesFrom(:e $K)) SubClassOf(DataMinCardinality(1 :d $K) :T)",
        // No data range.
        "SubClassOf(:U ObjectSomeValuesFrom(:r :X)) SubClassOf(ObjectMinCardinality(1 :r :X) :T)",
        "FunctionalDataProperty(:d) SubClassOf(DataMaxCardinality(1 :d) :T)",
        "ObjectPropertyRange(:r :X) FunctionalObjectProperty(:r)
         SubClassOf(ObjectMaxCardinality(1 :r :X) :T)",
    ] {
        assert!(!risk(body), "{body}");
    }
}
