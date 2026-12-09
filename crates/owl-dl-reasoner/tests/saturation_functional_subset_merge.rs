//! #691: the saturator's functional witness-merge (Phase 2a) back-propagated the merged
//! filler only when an arrival grew the merged set. With `r1, r2 ⊑ rf`, `rf`
//! functional, `S ⊑ ∃r1.(X ⊓ Y)` and `S ⊑ ∃r2.X`, the r2 arrival (`{X}`) is a subset
//! of the r1 one (`{X, Y}`), so r2 never received `Y` and `∃r2.Y ⊑ H` never fired.
//! The saturation fast path admits EL plus `Functional` (`saturator_complete_fragment`)
//! and reported the closure with `incomplete: false` (a D10 shape). Konclude and
//! rustdl's own tableau (`explain`) derive `S ⊑ H`.
//!
//! Every positive below asserts the fast path is still the one that answers, so the
//! test pins the saturator, not a fall-back.
//!
//! Run: `cargo test -p owl-dl-reasoner --test saturation_functional_subset_merge`

#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

const NS: &str = "urn:t:";

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<{NS}>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<urn:t:o>\n\
         Declaration(Class(:S)) Declaration(Class(:X)) Declaration(Class(:Y))\n\
         Declaration(Class(:Z)) Declaration(Class(:H))\n\
         Declaration(ObjectProperty(:r1)) Declaration(ObjectProperty(:r2))\n\
         Declaration(ObjectProperty(:r3)) Declaration(ObjectProperty(:rf))\n\
         {body}\n)"
    );
    let mut reader = Cursor::new(src);
    read_ofn(&mut reader, ParserConfiguration::default())
        .expect("parse")
        .0
}

/// `(S ⊑ H in the closure, answered on the saturation fast path)`.
fn s_sub_h(body: &str) -> (bool, bool) {
    let c = owl_dl_reasoner::classify(&onto(body)).expect("classifies");
    (
        c.is_subclass(&format!("{NS}S"), &format!("{NS}H")),
        c.stats().pure_el_mode,
    )
}

const HIER: &str = "SubObjectPropertyOf(:r1 :rf) SubObjectPropertyOf(:r2 :rf)\n\
                    FunctionalObjectProperty(:rf)";

/// The issue's 7 axioms: the second arrival's filler is a subset of the first's.
#[test]
fn a_subset_arrival_receives_the_merged_filler() {
    let body = format!(
        "SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y)))\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r2 :X))\n{HIER}\n\
         SubClassOf(ObjectSomeValuesFrom(:r2 :Y) :H)"
    );
    assert_eq!(s_sub_h(&body), (true, true), "S ⊑ H on the fast path");
}

/// Three sub-roles: r2 and r3 both arrive with subsets of r1's filler; the
/// consequence reads r3.
#[test]
fn every_subset_arrival_receives_the_merged_filler() {
    let body = format!(
        "SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y :Z)))\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r2 :X))\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r3 :Y))\n{HIER}\n\
         SubObjectPropertyOf(:r3 :rf)\n\
         SubClassOf(ObjectSomeValuesFrom(:r3 :Z) :H)"
    );
    assert_eq!(s_sub_h(&body), (true, true), "S ⊑ H on the fast path");
}

/// The shape main already got right: the second filler is not a subset, so the set
/// grows and the old back-propagation runs.
#[test]
fn a_growing_arrival_was_already_merged() {
    let body = format!(
        "SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y)))\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r2 :Z))\n{HIER}\n\
         SubClassOf(ObjectSomeValuesFrom(:r2 :Y) :H)"
    );
    assert_eq!(s_sub_h(&body), (true, true));
}

/// False-positive side: without `Functional(rf)` the two witnesses may differ, and
/// `S ⊑ H` does not hold.
#[test]
fn without_functionality_nothing_is_merged() {
    let body = "SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y)))\n\
                SubClassOf(:S ObjectSomeValuesFrom(:r2 :X))\n\
                SubObjectPropertyOf(:r1 :rf) SubObjectPropertyOf(:r2 :rf)\n\
                SubClassOf(ObjectSomeValuesFrom(:r2 :Y) :H)";
    assert!(!s_sub_h(body).0, "S ⊑ H needs Functional(rf)");
}

/// #700 review `h12b`: the consequence is `⊥`, so the miss was an unsatisfiable class
/// reported satisfiable (HermiT: `S` and `Z` unsat).
#[test]
fn a_subset_arrival_reaches_an_unsatisfiable_class() {
    let body = format!(
        "SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y)))\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r2 :X))\n{HIER}\n\
         SubClassOf(ObjectSomeValuesFrom(:r2 :Y) :H)\n\
         SubClassOf(:H owl:Nothing)"
    );
    let c = owl_dl_reasoner::classify(&onto(&body)).expect("classifies");
    let unsat = c.unsatisfiable_classes();
    assert!(unsat.contains(&"urn:t:S"), "S is unsatisfiable: {unsat:?}");
    assert!(c.stats().pure_el_mode, "on the fast path");
}

/// #700 review `h06b`: the subset fact is inherited from a superclass (`S ⊑ S2`,
/// `S2 ⊑ ∃r2.X`), not told on `S`.
#[test]
fn an_inherited_subset_arrival_receives_the_merged_filler() {
    let body = format!(
        "Declaration(Class(:S2))\n\
         SubClassOf(:S2 ObjectSomeValuesFrom(:r2 :X))\n\
         SubClassOf(:S :S2)\n\
         SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y)))\n{HIER}\n\
         SubClassOf(ObjectSomeValuesFrom(:r2 :Y) :H)"
    );
    assert_eq!(s_sub_h(&body), (true, true), "S ⊑ H on the fast path");
}

/// #700 review `h16`: two functional super-roles; r1 is below both, so the merged
/// set must reach r2 (through `rf`) and r3 (through `rg`).
#[test]
fn two_functional_supers_each_pass_on_their_merge() {
    let body = "Declaration(ObjectProperty(:rg))\n\
                SubObjectPropertyOf(:r1 :rf) SubObjectPropertyOf(:r1 :rg)\n\
                SubObjectPropertyOf(:r2 :rf) SubObjectPropertyOf(:r3 :rg)\n\
                FunctionalObjectProperty(:rf) FunctionalObjectProperty(:rg)\n\
                SubClassOf(:S ObjectSomeValuesFrom(:r1 ObjectIntersectionOf(:X :Y :Z)))\n\
                SubClassOf(:S ObjectSomeValuesFrom(:r2 :X))\n\
                SubClassOf(:S ObjectSomeValuesFrom(:r3 :Y))\n\
                SubClassOf(ObjectIntersectionOf(ObjectSomeValuesFrom(:r3 :Z) \
                ObjectSomeValuesFrom(:r2 :Y)) :H)";
    assert_eq!(s_sub_h(body), (true, true), "S ⊑ H on the fast path");
}
