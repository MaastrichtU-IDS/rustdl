//! #692: axioms that put a cardinality-like restriction on a non-simple role (outside
//! OWL 2 DL; `HermiT` refuses such ontologies).
//!
//! - Default: the axioms stay; the saturator does not merge on a non-simple functional
//!   role (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`), whose merge ran super-linearly (#692's
//!   fixture took 313 CPU-s, its 25-axiom reduction `i692_min` 4.5), and conversion counts
//!   the axioms in `nonsimple_out_of_profile`, which voids `completeness_guaranteed`.
//! - `RUSTDL_NONSIMPLE_DROP=1` (opt-in): conversion drops them, records them in
//!   `dropped`, and keeps their in-profile part. The tests of that arm set it explicitly.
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
        "Prefix(:=<urn:t:>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<urn:t:o>\n\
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

// Env plumbing: every test sets `RUSTDL_NONSIMPLE_DROP` for its arm, serialized here and
// restored on drop.
static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct DropArm {
    prior: Option<std::ffi::OsString>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl DropArm {
    /// `RUSTDL_NONSIMPLE_DROP=1` (`on`) or unset (the default, off) for one test.
    #[allow(unsafe_code)]
    fn set(on: bool) -> Self {
        let lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prior = std::env::var_os("RUSTDL_NONSIMPLE_DROP");
        // SAFETY: set_var / remove_var are unsafe under edition 2024; serialized by
        // ENV_MUTEX and restored on Drop.
        unsafe {
            if on {
                std::env::set_var("RUSTDL_NONSIMPLE_DROP", "1");
            } else {
                std::env::remove_var("RUSTDL_NONSIMPLE_DROP");
            }
        }
        Self { prior, _lock: lock }
    }
}

impl Drop for DropArm {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see `DropArm::set`.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var("RUSTDL_NONSIMPLE_DROP", v),
                None => std::env::remove_var("RUSTDL_NONSIMPLE_DROP"),
            }
        }
    }
}

/// #692's reduction: `Functional(r0)` on a transitive role (through `r0 ≡ r2`). It is
/// dropped and recorded, classify reports `completeness_guaranteed: false`, and the
/// saturator, which no longer merges on the non-simple role, finishes at once.
#[test]
fn the_reduced_fixture_drops_the_functional_and_returns() {
    let _arm = DropArm::set(true);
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
    let _arm = DropArm::set(true);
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
    let _arm = DropArm::set(true);
    let body = "TransitiveObjectProperty(:s) SubObjectPropertyOf(:t :s)\n\
                SubClassOf(:A ObjectMinCardinality(1 :s :B))\n\
                SubClassOf(:A ObjectSomeValuesFrom(:s :B))\n\
                SubClassOf(:A ObjectMaxCardinality(1 :t :B))\n\
                FunctionalObjectProperty(:t)";
    assert!(dropped(&onto(body)).is_empty());
}

/// D10 guard (drop arm): once the out-of-profile `Functional` is dropped, what remains (EL with a
/// transitive role) is pure EL, which the fragment gate certifies complete. Only the record
/// in `dropped` keeps `completeness_guaranteed` false; a drop that forgot to record would
/// certify an answer that misses the dropped axiom's consequences.
#[test]
fn a_drop_voids_the_completeness_guarantee_of_a_pure_el_ontology() {
    let _arm = DropArm::set(true);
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
    let _arm = DropArm::set(true);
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
    let _arm = DropArm::set(true);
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
    let _arm = DropArm::set(true);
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

/// Default arm (no drop), #692's reduction: nothing is dropped, the axiom is counted, and
/// the saturator, which no longer merges on the non-simple role, finishes at once.
#[test]
fn by_default_the_reduced_fixture_keeps_the_axiom_and_returns() {
    let _arm = DropArm::set(false);
    let o = parse(include_str!("fixtures/issue692/i692_min.ofn"));
    assert!(dropped(&o).is_empty(), "{:?}", dropped(&o));
    let t = std::time::Instant::now();
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(t.elapsed().as_secs() < 30, "took {:?}", t.elapsed());
    assert_eq!(c.stats().nonsimple_out_of_profile, 1);
    assert!(!c.completeness_guaranteed());
}

/// Default arm: the axiom stays, so the tableau and the wedge still reason with it. With
/// `Transitive(r)`, `Functional(r)`, `A ⊑ ∃r.B`, `A ⊑ ∃r.C` and `B ⊓ C ⊑ ⊥`, `A` is
/// unsatisfiable, as on main (the drop arm loses it).
#[test]
fn by_default_the_functional_on_a_transitive_role_still_reasons() {
    let _arm = DropArm::set(false);
    let o = onto(
        "TransitiveObjectProperty(:r) FunctionalObjectProperty(:r)\n\
         SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
         SubClassOf(:A ObjectSomeValuesFrom(:r :C))\n\
         DisjointClasses(:B :C)",
    );
    assert!(dropped(&o).is_empty());
    let c = owl_dl_reasoner::classify(&o).expect("classifies");
    assert!(
        c.unsatisfiable_classes().contains(&"urn:t:A"),
        "{:?}",
        c.unsatisfiable_classes()
    );
}

/// D10 guard (default arm, nothing dropped): the residue of each ontology below without
/// its out-of-profile axiom is pure EL with a transitive role, which the fragment gate
/// certifies complete (the control). With the axiom kept but not fully reasoned with,
/// `completeness_guaranteed` must stay false and the axiom must be counted. Today the
/// pure-EL gate admits none of these shapes, so the gate alone keeps the guarantee off;
/// `nonsimple_out_of_profile` keeps it off if the gate ever admits one (its condition
/// row in `completeness_contract.rs` fails when the guard is removed).
#[test]
fn an_out_of_profile_axiom_voids_the_guarantee_without_a_drop() {
    let _arm = DropArm::set(false);
    let base = "TransitiveObjectProperty(:r)\n\
                SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
                SubClassOf(:B ObjectSomeValuesFrom(:r :C))";
    let control = owl_dl_reasoner::classify(&onto(base)).expect("classifies");
    assert!(
        control.completeness_guaranteed(),
        "control: the residue is certified pure EL"
    );
    assert_eq!(control.stats().nonsimple_out_of_profile, 0);
    for ax in [
        "FunctionalObjectProperty(:r)",
        "InverseFunctionalObjectProperty(:r)",
        "IrreflexiveObjectProperty(:r)",
        "AsymmetricObjectProperty(:r)",
        "DisjointObjectProperties(:r :t)",
        "SubClassOf(:C ObjectHasSelf(:r))",
        "SubClassOf(:C ObjectMaxCardinality(1 :r))",
    ] {
        let o = onto(&format!("{base}\n{ax}"));
        assert!(
            dropped(&o).is_empty(),
            "{ax}: nothing is dropped by default"
        );
        let c = owl_dl_reasoner::classify(&o).expect("classifies");
        assert_eq!(c.stats().nonsimple_out_of_profile, 1, "{ax}");
        assert!(!c.completeness_guaranteed(), "{ax}: must not be certified");
    }
}

/// The four ways (#705 review) a functional or inverse-functional role is non-simple,
/// each with the merge-dependent consequence `A ⊑ T`: `A` has an `r`-successor in `B`
/// and one in `C`, functionality merges them into one in `B ⊓ C`, and `∃r.(B ⊓ C) ⊑ T`.
/// The saturator skips that merge on a non-simple role
/// (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`), so a fast path that runs it alone loses `A ⊑ T`:
/// before the gate rejected them, the first three lost it on `classify` and `consistent`.
/// The inverse-functional one is a control: its inverse already kept it off the fast path.
const MERGE_SHAPES: [(&str, &str); 4] = [
    (
        "functional on a transitive role",
        "TransitiveObjectProperty(:r) FunctionalObjectProperty(:r)",
    ),
    (
        "functional on a role equivalent to a transitive one",
        "TransitiveObjectProperty(:t) EquivalentObjectProperties(:r :t) \
         FunctionalObjectProperty(:r)",
    ),
    (
        "functional on a super-role of a transitive one",
        "TransitiveObjectProperty(:t) SubObjectPropertyOf(:t :r) FunctionalObjectProperty(:r)",
    ),
    (
        "inverse-functional on a transitive role",
        "TransitiveObjectProperty(:s) InverseFunctionalObjectProperty(:s) \
         InverseObjectProperties(:r :s)",
    ),
];

const MERGE_BODY: &str = "Declaration(Class(:T))\n\
     SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
     SubClassOf(:A ObjectSomeValuesFrom(:r :C))\n\
     SubClassOf(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B :C)) :T)";

/// F1 of the #705 review: the fragment gates must not hand such an ontology to the
/// saturator alone. `classify` has to keep `A ⊑ T` (the per-pair `is_subclass_of`
/// already did), and the out-of-profile axiom is counted.
#[test]
fn classify_keeps_what_the_merge_on_a_non_simple_role_derives() {
    let _arm = DropArm::set(false);
    for (what, rbox) in MERGE_SHAPES {
        let o = onto(&format!("{rbox}\n{MERGE_BODY}"));
        assert!(dropped(&o).is_empty(), "{what}");
        let c = owl_dl_reasoner::classify(&o).expect("classifies");
        assert!(
            c.is_subclass("urn:t:A", "urn:t:T"),
            "{what}: classify lost A ⊑ T"
        );
        assert!(c.stats().nonsimple_out_of_profile >= 1, "{what}");
        assert!(
            owl_dl_reasoner::is_subclass_of(&o, "urn:t:A", "urn:t:T").expect("answers"),
            "{what}: is_subclass_of"
        );
    }
}

/// F1 of the #705 review: with `⊤ ⊑ A` and `T ⊑ ⊥` the merge makes the ontology
/// inconsistent. Both `is_consistent` (its EL fast path) and `classify` must say so.
#[test]
fn the_inconsistency_the_merge_derives_is_reported() {
    let _arm = DropArm::set(false);
    for (what, rbox) in MERGE_SHAPES {
        let o = onto(&format!(
            "{rbox}\n{MERGE_BODY}\n\
             SubClassOf(owl:Thing :A) SubClassOf(:T owl:Nothing)"
        ));
        assert!(
            !owl_dl_reasoner::is_consistent(&o).expect("answers"),
            "{what}: is_consistent said consistent"
        );
        let c = owl_dl_reasoner::classify(&o).expect("classifies");
        assert!(c.stats().inconsistent, "{what}: classify said consistent");
    }
}

/// F4 of the #705 review: the consistency query on an out-of-profile ontology must not
/// claim completeness. The control (the same ontology without the transitive axiom) is
/// guaranteed. Since the fragment gate rejects such an ontology, `pure_el_mode` is false
/// here too, so the count's own term is pinned by the next test.
#[test]
fn the_consistency_query_voids_the_guarantee() {
    let _arm = DropArm::set(false);
    let body = format!("FunctionalObjectProperty(:r)\n{MERGE_BODY}");
    let (v, stats) = owl_dl_reasoner::is_consistent_with_stats(&onto(&body)).expect("answers");
    assert!(v);
    assert!(stats.completeness_guaranteed(), "control: {stats:?}");
    let o = onto(&format!("TransitiveObjectProperty(:r)\n{body}"));
    let (v, stats) = owl_dl_reasoner::is_consistent_with_stats(&o).expect("answers");
    assert!(v);
    assert_eq!(stats.nonsimple_out_of_profile, 1);
    assert!(!stats.completeness_guaranteed(), "{stats:?}");
}

/// F4 of the #705 review: `QueryStats::completeness_guaranteed` has its own
/// out-of-profile term, so a path that sets `pure_el_mode` without the fragment gate
/// cannot certify such an ontology.
#[test]
fn the_out_of_profile_count_alone_voids_the_query_guarantee() {
    let mut stats = owl_dl_reasoner::QueryStats::default();
    stats.pure_el_mode = true;
    assert!(stats.completeness_guaranteed(), "base: {stats:?}");
    stats.nonsimple_out_of_profile = 1;
    assert!(!stats.completeness_guaranteed(), "{stats:?}");
}
