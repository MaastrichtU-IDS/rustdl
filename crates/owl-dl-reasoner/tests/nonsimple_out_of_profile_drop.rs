//! #692 `RUSTDL_NONSIMPLE_DROP` (default ON): conversion drops every axiom that puts a
//! cardinality-like restriction on a non-simple role (outside OWL 2 DL; `HermiT`
//! refuses such ontologies) and records it in `dropped`. The saturator's functional
//! merge on a transitive role ran super-linearly there: #692's fixture took 313 CPU-s,
//! and its 25-axiom reduction (`i692_min`, here) 4.5.
//!
//! Run: `cargo test -p owl-dl-reasoner --test nonsimple_out_of_profile_drop`

#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

fn parse(src: &str) -> SetOntology<RcStr> {
    let mut reader = Cursor::new(src.to_string());
    read_ofn(&mut reader, ParserConfiguration::default())
        .expect("parse")
        .0
}

fn onto(body: &str) -> SetOntology<RcStr> {
    parse(&format!(
        "Prefix(:=<urn:t:>)\nOntology(<urn:t:o>\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
         Declaration(ObjectProperty(:t))\n{body}\n)"
    ))
}

fn dropped(o: &SetOntology<RcStr>) -> Vec<(String, u64)> {
    owl_dl_reasoner::dropped_axioms(o)
        .map(|d| d.by_kind().clone().into_iter().collect())
        .unwrap_or_default()
}

const NS_DROP: &str = "restriction on a non-simple property (#692)";

/// #692's reduction: `Functional(r0)` on a transitive role (through `r0 ≡ r2`). It is
/// dropped and recorded, classify reports `completeness_guaranteed: false`, and the
/// saturator, which no longer merges on the non-simple role, finishes at once.
#[test]
fn the_reduced_fixture_drops_the_functional_and_returns() {
    let o = parse(include_str!("fixtures/issue692/i692_min.ofn"));
    let d = dropped(&o);
    assert!(
        d.iter()
            .any(|(k, n)| k == &format!("FunctionalObjectProperty: {NS_DROP}") && *n == 1),
        "{d:?}"
    );
    let t = std::time::Instant::now();
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(t.elapsed().as_secs() < 30, "took {:?}", t.elapsed());
    assert!(!c.completeness_guaranteed(), "something was dropped");
}

/// Each out-of-profile shape is dropped; the simple controls beside them are kept.
#[test]
fn each_restriction_on_a_non_simple_role_is_dropped() {
    let cases = [
        ("FunctionalObjectProperty", "FunctionalObjectProperty(:r)"),
        (
            "InverseFunctionalObjectProperty",
            "InverseFunctionalObjectProperty(:r)",
        ),
        ("IrreflexiveObjectProperty", "IrreflexiveObjectProperty(:r)"),
        ("AsymmetricObjectProperty", "AsymmetricObjectProperty(:r)"),
        (
            "DisjointObjectProperties",
            "DisjointObjectProperties(:r :t)",
        ),
        ("SubClassOf", "SubClassOf(:A ObjectMaxCardinality(1 :r :B))"),
        ("SubClassOf", "SubClassOf(:A ObjectMinCardinality(2 :s :B))"),
        ("SubClassOf", "SubClassOf(:A ObjectHasSelf(:r))"),
        (
            "EquivalentClasses",
            "EquivalentClasses(:C ObjectIntersectionOf(:A ObjectMaxCardinality(3 :r)))",
        ),
    ];
    for (kind, ax) in cases {
        // `r` is transitive; `s ⊒ r` is non-simple through the hierarchy.
        let body = format!(
            "TransitiveObjectProperty(:r) SubObjectPropertyOf(:r :s)\n\
             FunctionalObjectProperty(:t)\n{ax}"
        );
        let d = dropped(&onto(&body));
        assert_eq!(
            d,
            vec![(format!("{kind}: {NS_DROP}"), 1)],
            "{ax}: only it is dropped (Functional(:t) is on a simple role)"
        );
    }
}

/// Not out of profile: `≥1` and `∃` on a non-simple role, and a cardinality on a simple
/// role below a transitive one (simplicity flows up, not down).
#[test]
fn allowed_uses_are_kept() {
    let body = "TransitiveObjectProperty(:s) SubObjectPropertyOf(:t :s)\n\
                SubClassOf(:A ObjectMinCardinality(1 :s :B))\n\
                SubClassOf(:A ObjectSomeValuesFrom(:s :B))\n\
                SubClassOf(:A ObjectMaxCardinality(1 :t :B))\n\
                FunctionalObjectProperty(:t)";
    assert!(dropped(&onto(body)).is_empty());
}

/// D10 guard: once the out-of-profile `Functional` is dropped, what remains (EL with a
/// transitive role) is pure EL, which the fragment gate certifies complete. Only the record
/// in `dropped` keeps `completeness_guaranteed` false; a drop that forgot to record would
/// certify an answer that misses the dropped axiom's consequences.
#[test]
fn a_drop_voids_the_completeness_guarantee_of_a_pure_el_ontology() {
    let o = onto(
        "TransitiveObjectProperty(:r) FunctionalObjectProperty(:r)\n\
         SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
         SubClassOf(:B ObjectSomeValuesFrom(:r :C))",
    );
    assert_eq!(
        dropped(&o),
        vec![(format!("FunctionalObjectProperty: {NS_DROP}"), 1)]
    );
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(!c.completeness_guaranteed(), "an axiom was dropped");
}
