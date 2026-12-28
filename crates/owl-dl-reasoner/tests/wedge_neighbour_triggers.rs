//! #902: a fact that travels along asserted edges through an inverse role was lost in
//! the wedge, so `consistent` and `classify` took an inconsistent ontology as consistent
//! and `realize` pruned entailed types with the wrong model.
//!
//! Each case derives `B` at an individual. `assert_type` checks the entailment on every
//! surface: the type itself, and the clash with the individual asserted not to be a `B`.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://e/#>)\nOntology(\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:M))\n\
         Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
         Declaration(NamedIndividual(:c)) Declaration(NamedIndividual(:d))\n{body}\n)\n"
    );
    read_ofn(
        &mut std::io::Cursor::new(src.into_bytes()),
        ParserConfiguration::default(),
    )
    .unwrap()
    .0
}

/// Whether `realize` gives `ind` the type `B`.
fn has_type_b(body: &str, ind: &str) -> bool {
    let r = owl_dl_reasoner::realize(&onto(body)).unwrap();
    r.entailed_types(&format!("http://e/#{ind}"))
        .iter()
        .any(|t| *t == "http://e/#B")
}

/// `(consistency check, classify)`.
fn consistent(body: &str) -> (bool, bool) {
    let o = onto(body);
    (
        owl_dl_reasoner::is_consistent(&o).unwrap(),
        !owl_dl_reasoner::classify(&o).unwrap().stats().inconsistent,
    )
}

fn assert_type(body: &str, ind: &str, want: bool) {
    assert_eq!(has_type_b(body, ind), want, "type of {ind}\n{body}");
    let denied = format!("{body} ClassAssertion(ObjectComplementOf(:B) :{ind})");
    assert_eq!(consistent(&denied), (!want, !want), "{denied}");
    assert_eq!(consistent(body), (true, true), "{body}");
}

const PATH: &str = "ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b) \
                    ObjectPropertyAssertion(:r :b :c) ";

#[test]
fn a_type_travels_along_asserted_edges() {
    let body = format!(
        "{PATH} SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) :M) \
         SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :M) :B)"
    );
    assert_type(&body, "c", true);
    assert_type(&body, "a", false);
    // Read forwards, nothing reaches `c`.
    assert_type(&body.replace("ObjectInverseOf(:r)", ":r"), "c", false);
}

#[test]
fn a_type_travels_through_a_symmetric_role_or_a_sub_role() {
    let rules = "SubClassOf(ObjectSomeValuesFrom(:s :A) :M) \
                 SubClassOf(ObjectSomeValuesFrom(:s :M) :B) ";
    let sym = "SymmetricObjectProperty(:r) SubObjectPropertyOf(:r :s)";
    assert_type(&format!("{PATH} {rules} {sym}"), "c", true);
    let inv = "SubObjectPropertyOf(ObjectInverseOf(:r) :s)";
    assert_type(&format!("{PATH} {rules} {inv}"), "c", true);
    let sub = "SubObjectPropertyOf(:r :s)";
    assert_type(&format!("{PATH} {rules} {sub}"), "c", false);
}

#[test]
fn a_type_is_read_two_asserted_edges_away() {
    let body = "ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b) \
         ObjectPropertyAssertion(:r :b :c) ObjectPropertyAssertion(:s :c :d) \
         SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) \
             ObjectSomeValuesFrom(ObjectInverseOf(:r) :A)) :M) \
         SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:s) :M) :B)";
    assert_type(body, "d", true);
    assert_type(body, "b", false);
}
