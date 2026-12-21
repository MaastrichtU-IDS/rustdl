//! #765: a blocked sibling may never generate the predecessor that would
//! force it into the self class. Exercise the default classifier directly.
#![allow(clippy::unwrap_used)]

use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn unsat(body: &str) -> Vec<String> {
    let source = format!(
        "Prefix(:=<http://ex.org/>)\nOntology(
        Declaration(Class(:A)) Declaration(Class(:B))
        Declaration(Class(:D)) Declaration(Class(:E))
        Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:ri))
        Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q))
        {body})"
    );
    let (ontology, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .unwrap();
    let result = owl_dl_reasoner::classify(&ontology).unwrap();
    assert!(!result.stats().inconsistent);
    let mut names: Vec<_> = result
        .unsatisfiable_classes()
        .into_iter()
        .map(|iri| iri.strip_prefix("http://ex.org/").unwrap().to_owned())
        .collect();
    names.sort();
    names
}

const W0760: &str = "
    InverseObjectProperties(:r :ri)
    FunctionalObjectProperty(:r)
    SubClassOf(:B ObjectSomeValuesFrom(:ri :D))
    SubClassOf(:D ObjectHasSelf(:r))
    SubClassOf(:E ObjectMinCardinality(2 :ri :B))";

#[test]
fn distinct_self_predecessors_cannot_share_a_target() {
    // Every B is a D and can only point to itself via r.
    assert_eq!(unsat(W0760), ["E"]);
}

const W0724: &str = "
    InverseObjectProperties(:r :ri)
    FunctionalObjectProperty(:r)
    SubClassOf(:A ObjectSomeValuesFrom(:s :B))
    SubClassOf(:A ObjectHasSelf(:r))
    SubClassOf(:B ObjectMinCardinality(2 :q :E))
    SubClassOf(:B ObjectMaxCardinality(1 :q :A))
    SubClassOf(:E ObjectSomeValuesFrom(:ri :A))";

#[test]
fn forced_filler_type_exceeds_qualified_maximum() {
    // w0724: E implies A, so B has incompatible bounds. A requires B.
    let body = W0724;
    assert_eq!(unsat(body), ["A", "B", "E"]);
    assert!(unsat(&body.replace("FunctionalObjectProperty(:r)", "")).is_empty());
}

// #765: HermiT finds all three classes empty for each rewrite. Run all
// variants before reporting failures so partial progress is visible.
#[test]
#[ignore = "#765: classify still misses w0724 rewrites"]
fn w0724_rewrites_preserve_the_qualified_maximum_clash() {
    let rewrites = [
        (
            "told loop",
            "SubClassOf(:A ObjectHasSelf(:r))",
            "Declaration(Class(:F)) SubClassOf(:A :F) SubClassOf(:F ObjectHasSelf(:r))",
        ),
        ("sub-role loop", "ObjectHasSelf(:r)", "ObjectHasSelf(:t)"),
        (
            "global maximum",
            "FunctionalObjectProperty(:r)",
            "SubClassOf(owl:Thing ObjectMaxCardinality(1 :r))",
        ),
        (
            "minimum one",
            "ObjectSomeValuesFrom(",
            "ObjectMinCardinality(1 ",
        ),
    ];
    let mut combined = W0724.to_owned();
    let mut cases = Vec::new();
    for (name, from, to) in rewrites {
        assert!(combined.contains(from));
        cases.push((name, W0724.replace(from, to)));
        combined = combined.replace(from, to);
    }
    cases.push(("combined", combined));
    let mut failures = Vec::new();
    for (name, mut body) in cases {
        if body.contains("ObjectHasSelf(:t)") {
            body.push_str(" Declaration(ObjectProperty(:t)) SubObjectPropertyOf(:t :r)");
        }
        let actual = unsat(&body);
        if actual != ["A", "B", "E"] {
            failures.push((name, actual));
        }
    }
    assert!(failures.is_empty(), "expected A, B, E. Got {failures:?}");
}

#[test]
fn no_forced_identity_without_the_matching_self_loop() {
    for replacement in ["ObjectHasSelf(:s)", "ObjectUnionOf(ObjectHasSelf(:r) :A)"] {
        assert!(unsat(&W0760.replace("ObjectHasSelf(:r)", replacement)).is_empty());
    }
}

#[test]
fn functionality_must_have_the_right_direction() {
    // A functional outgoing edge to a self-looping D does not imply D.
    let body = "
        FunctionalObjectProperty(:r)
        SubClassOf(:D ObjectHasSelf(:r))
        SubClassOf(:B ObjectSomeValuesFrom(:r :D))
        DisjointClasses(:B :D)";
    assert!(unsat(body).is_empty());
    let inverse = body.replace(
        "FunctionalObjectProperty",
        "InverseFunctionalObjectProperty",
    );
    assert_eq!(unsat(&inverse), ["B"]);
}

#[test]
fn a_folded_sibling_cannot_hide_a_second_forced_merge() {
    for body in [
        W0760.replace(
            "SubClassOf(:D ObjectHasSelf",
            "Declaration(Class(:F)) SubClassOf(:D :F) SubClassOf(:F ObjectHasSelf",
        ),
        W0760.replace(
            "SubClassOf(:D ObjectHasSelf(:r))",
            "SubObjectPropertyOf(:s :r) SubClassOf(:D ObjectHasSelf(:s))",
        ),
        W0760.replace(
            "FunctionalObjectProperty(:r)",
            "SubClassOf(owl:Thing ObjectMaxCardinality(1 :r))",
        ),
        W0760.replace(
            "ObjectSomeValuesFrom(:ri :D)",
            "ObjectMinCardinality(1 :ri :D)",
        ),
    ] {
        assert_eq!(unsat(&body), ["E"], "{body}");
        let single = body.replace(
            "ObjectMinCardinality(2 :ri :B)",
            "ObjectMinCardinality(1 :ri :B)",
        );
        assert!(unsat(&single).is_empty(), "{single}");
    }
}
