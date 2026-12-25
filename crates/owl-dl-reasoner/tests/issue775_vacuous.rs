//! Regression and negative control for #775.
#![allow(clippy::unwrap_used)]
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::classify;

fn onto(body: &str) -> SetOntology<RcStr> {
    let s = format!(
        "Prefix(:=<http://e/>) Ontology(Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D)) Declaration(DataProperty(:p)) {body})"
    );
    read(
        &mut std::io::Cursor::new(s),
        horned_owl::io::ParserConfiguration::default(),
    )
    .unwrap()
    .0
}

#[test]
fn repeated_disjoint_members_withhold_the_guarantee_even_when_constraints_remain() {
    for (body, vacuous) in [
        ("DisjointClasses(:A :A)", 1),
        ("DisjointClasses(:A :A :B)", 0),
        ("DisjointClasses(:A :B :A :B)", 0),
        ("DisjointUnion(:D :A :A)", 0),
        ("DisjointUnion(:D :A :B :A)", 0),
    ] {
        let h = classify(&onto(body)).unwrap();
        let c = h.stats().collapsed_operands;
        assert_eq!(
            (c.axioms, c.vacuous, c.class_disjointness),
            (1, vacuous, 1),
            "{body}"
        );
        assert!(h.unsatisfiable_classes().is_empty(), "{body}");
        assert!(!h.completeness_guaranteed(), "{body}");
    }
}

#[test]
fn singleton_union_keeps_its_covering_equivalence() {
    let h = classify(&onto("DisjointUnion(:D :A :A)")).unwrap();
    assert!(h.is_subclass("http://e/D", "http://e/A"));
    assert!(h.is_subclass("http://e/A", "http://e/D"));
}

#[test]
fn equivalent_repetitions_and_other_controls_keep_the_guarantee() {
    for (body, vacuous) in [
        ("", 0),
        ("DisjointClasses(:A :B)", 0),
        ("EquivalentClasses(:A :A)", 1),
        ("EquivalentClasses(:A :B :B)", 0),
        ("SameIndividual(:a :a)", 1),
        ("EquivalentObjectProperties(:r :r)", 1),
    ] {
        let h = classify(&onto(body)).unwrap();
        let c = h.stats().collapsed_operands;
        assert_eq!((c.vacuous, c.class_disjointness), (vacuous, 0), "{body}");
        assert!(h.completeness_guaranteed(), "{body}");
    }
}
