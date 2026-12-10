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

/// `≤0 r.B` is `∀r.¬B`, allowed on a non-simple role: it is kept, and with
/// `Transitive(r)` and `A ⊑ ∃r.∃r.B` the class `A` is unsatisfiable (`HermiT` agrees).
/// `ObjectExactCardinality(0 …)` lowers to the same `≤0` and is kept too.
#[test]
fn max_zero_and_exact_zero_on_a_non_simple_role_are_kept() {
    for card in ["ObjectMaxCardinality", "ObjectExactCardinality"] {
        let o = onto(&format!(
            "TransitiveObjectProperty(:r)\n\
             SubClassOf(:A {card}(0 :r :B))\n\
             SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)))"
        ));
        assert!(dropped(&o).is_empty(), "{card}(0): {:?}", dropped(&o));
        let c = owl_dl_reasoner::classify(&o).expect("classifies");
        assert!(
            c.unsatisfiable_classes().contains(&"urn:t:A"),
            "{card}(0): A must be unsat, got {:?}",
            c.unsatisfiable_classes()
        );
    }
}

/// The in-profile part of a dropped axiom is kept (with `RUSTDL_SALVAGE_DROPPED_CONJUNCTS`,
/// default on): `C ≡ A ⊓ ≤3 r` still gives `C ⊑ A`, and `B ⊑ C ⊓ ≤1 r` still gives
/// `B ⊑ C`. The axioms themselves are still recorded as dropped.
#[test]
fn the_in_profile_conjuncts_of_a_dropped_axiom_are_salvaged() {
    let o = onto(
        "TransitiveObjectProperty(:r)\n\
         EquivalentClasses(:C ObjectIntersectionOf(:A ObjectMaxCardinality(3 :r)))\n\
         SubClassOf(:B ObjectIntersectionOf(:A ObjectMaxCardinality(1 :r)))",
    );
    let mut d = dropped(&o);
    d.sort();
    assert_eq!(
        d,
        vec![
            (format!("EquivalentClasses: {NS_DROP}"), 1),
            (format!("SubClassOf: {NS_DROP}"), 1)
        ]
    );
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(
        c.is_subclass("urn:t:C", "urn:t:A"),
        "C ⊑ A from the equivalence"
    );
    assert!(
        c.is_subclass("urn:t:B", "urn:t:A"),
        "B ⊑ A from the subclass axiom"
    );
    assert!(
        !c.is_subclass("urn:t:A", "urn:t:C"),
        "the ⊒ side is not salvaged"
    );
}

/// `DisjointObjectProperties(p, q, r)` with only `r` non-simple keeps `p` and `q` disjoint;
/// `DisjointClasses` keeps its in-profile members.
#[test]
fn disjointness_among_the_in_profile_members_is_salvaged() {
    let o = onto(
        "TransitiveObjectProperty(:r)\n\
         DisjointObjectProperties(:s :t :r)\n\
         DisjointClasses(:A :B ObjectMaxCardinality(1 :r))\n\
         SubClassOf(:C ObjectIntersectionOf(:A :B))",
    );
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(
        c.unsatisfiable_classes().contains(&"urn:t:C"),
        "A and B stay disjoint: {:?}",
        c.unsatisfiable_classes()
    );
    let internal = owl_dl_core::convert::convert_ontology(&o).expect("converts");
    let kept: Vec<_> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            owl_dl_core::ontology::Axiom::DisjointObjectProperties(rs) => Some(rs.len()),
            _ => None,
        })
        .collect();
    assert_eq!(
        kept,
        vec![2],
        "s and t stay disjoint, r is dropped from the axiom"
    );
}
