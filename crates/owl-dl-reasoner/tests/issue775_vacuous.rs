//! Regression and negative control for #775.
#![allow(clippy::unwrap_used)]
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::classify;

fn onto(body: &str) -> SetOntology<RcStr> {
    let s = format!(
        "Prefix(:=<http://e/>) Ontology(Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(DataProperty(:p)) {body})"
    );
    read(
        &mut std::io::Cursor::new(s),
        horned_owl::io::ParserConfiguration::default(),
    )
    .unwrap()
    .0
}
#[test]
fn vacuity_is_scoped_to_class_axioms() {
    for body in ["DisjointClasses(:A :A)", "EquivalentClasses(:A :A)"] {
        let h = classify(&onto(body)).unwrap();
        assert!(h.unsatisfiable_classes().is_empty());
        assert_eq!(h.stats().collapsed_operands.vacuous, 1);
        assert!(!h.completeness_guaranteed());
    }
    for body in [
        "",
        "DisjointClasses(:A :A :B)",
        "SameIndividual(:a :a)",
        "EquivalentObjectProperties(:r :r)",
        "EquivalentClasses(:A :B :B)",
    ] {
        let h = classify(&onto(body)).unwrap();
        assert!(h.completeness_guaranteed(), "{body}");
    }
}
