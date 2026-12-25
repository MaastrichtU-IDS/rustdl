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
fn only_inhabited_singletons_force_equality() {
    let h = classify(&onto(
        "EquivalentClasses(:A ObjectOneOf(:a)) EquivalentClasses(:B ObjectOneOf(:b)) SubClassOf(:B :C) SubClassOf(:C :A) SubClassOf(:D :A)",
    )).unwrap();
    assert!(h.is_subclass("http://e/A", "http://e/B"));
    assert!(h.is_subclass("http://e/C", "http://e/B"));
    assert!(h.is_subclass("http://e/D", "http://e/B"));
    assert!(!h.is_subclass("http://e/A", "http://e/D"));
    let h = classify(&onto(
        "EquivalentClasses(:A ObjectOneOf(:a :c)) EquivalentClasses(:B ObjectOneOf(:b)) SubClassOf(:B :A)",
    )).unwrap();
    assert!(!h.is_subclass("http://e/A", "http://e/B"));
}
