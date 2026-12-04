//! #669: a merge lost the reverse half (`preds`) of a self-loop, so an inverse role's
//! `≤1` (inverse functionality) undercounted at the survivor and the wedge answered
//! "consistent" on inconsistent `ABox`es. Negatives first: each positive below is
//! inconsistent only because inverse functionality must merge `x` into `a`; the
//! `_sat` controls drop the clash and must stay consistent. Each is checked through
//! the consistency check (the ABox-seeded wedge) and through `classify`.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://ex.org/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
         Declaration(NamedIndividual(:c)) Declaration(NamedIndividual(:x))\n\
         Declaration(NamedIndividual(:y))\n{body}\n)\n"
    );
    let (o, _) = read_ofn(
        &mut std::io::Cursor::new(src.into_bytes()),
        ParserConfiguration::default(),
    )
    .unwrap();
    o
}

/// Serialises the tests: `g1` below sets engine flags through the environment.
static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `(consistency check, classify)` verdicts.
fn verdicts(body: &str) -> (bool, bool) {
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    verdicts_locked(body)
}

fn verdicts_locked(body: &str) -> (bool, bool) {
    let o = onto(body);
    let c = owl_dl_reasoner::is_consistent(&o).unwrap();
    let k = owl_dl_reasoner::classify(&o).unwrap();
    (c, !k.stats().inconsistent)
}

fn assert_inconsistent(name: &str, body: &str) {
    assert_eq!(
        verdicts(body),
        (false, false),
        "{name}: inconsistent\n{body}"
    );
}

fn assert_consistent(name: &str, body: &str) {
    assert_eq!(verdicts(body), (true, true), "{name}: consistent\n{body}");
}

const IFP: &str = "InverseFunctionalObjectProperty(:r)";
const FP: &str = "FunctionalObjectProperty(:r)";

/// Fable's n2: the self-loop comes from `SameIndividual(a b)` merging `r(a,b)`.
#[test]
fn n2_a_merged_self_loop_keeps_its_reverse_edge() {
    let body = format!(
        "{IFP} ObjectPropertyAssertion(:r :a :b) SameIndividual(:a :b) \
         ObjectPropertyAssertion(:r :x :a) ClassAssertion(:B :x) \
         ClassAssertion(ObjectComplementOf(:B) :a)"
    );
    assert_inconsistent("n2", &body);
    assert_consistent("n2_sat", &body.replace("ObjectComplementOf(:B)", ":A"));
}

/// m3: an asserted self-loop on `a`, and `x`'s edge into `a` generated through a
/// nominal successor that is merged with `a`.
#[test]
fn m3_a_generated_edge_into_a_self_looped_nominal() {
    let body = format!(
        "{IFP} ObjectPropertyAssertion(:r :a :a) ClassAssertion(ObjectHasValue(:r :a) :x) \
         ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :a)"
    );
    assert_inconsistent("m3", &body);
    assert_consistent("m3_sat", &body.replace("ObjectComplementOf(:B)", ":A"));
}

/// The controls that already worked: the same clash reached without the lost entry.
#[test]
fn controls_without_the_lost_reverse_edge() {
    let cases = [
        // n2c: asserted self-loop, asserted edge.
        (
            "n2c",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :a :a) ObjectPropertyAssertion(:r :x :a) \
                 ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // n2d: `r(b,a)` and SameIndividual(a b), no self-loop through the merge.
        (
            "n2d",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :b :a) SameIndividual(:a :b) \
                 ObjectPropertyAssertion(:r :x :a) ClassAssertion(:B :x) \
                 ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // m1: functional, both edges asserted.
        (
            "m1",
            format!(
                "{FP} ObjectPropertyAssertion(:r :y :x) ObjectPropertyAssertion(:r :y :a) \
                 ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // m2: functional, the edges generated.
        (
            "m2",
            format!(
                "{FP} ClassAssertion(ObjectSomeValuesFrom(ObjectInverseOf(:r) \
                 ObjectHasValue(:r :a)) :x) ClassAssertion(:B :x) \
                 ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // m4: inverse functional, a self-loop and a generated predecessor.
        (
            "m4",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :a :a) \
                 ClassAssertion(ObjectSomeValuesFrom(ObjectInverseOf(:r) :B) :a) \
                 ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // m5: `r(b,a)` instead of the self-loop, `x`'s edge generated.
        (
            "m5",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :b :a) ClassAssertion(ObjectHasValue(:r :a) :x) \
                 ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :b)"
            ),
        ),
        // m7: self-loop, `x`'s edge asserted.
        (
            "m7",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :a :a) ObjectPropertyAssertion(:r :x :a) \
                 ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :a)"
            ),
        ),
        // m8: `∃r.{a}` instead of hasValue, with `r(b,a)`.
        (
            "m8",
            format!(
                "{IFP} ObjectPropertyAssertion(:r :b :a) \
                 ClassAssertion(ObjectSomeValuesFrom(:r ObjectOneOf(:a)) :x) \
                 ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :b)"
            ),
        ),
    ];
    for (name, body) in &cases {
        assert_inconsistent(name, body);
    }
}

/// Fable's g5: no functionality and no `≤` at all. `r(b,b)` and `a = b` make `a` its
/// own `r⁻`-neighbour, so `B ⊑ ∀r⁻.C` puts `C` on `a`; the lost reverse half hid that.
/// #669 is wider than inverse functionality.
#[test]
fn g5_a_universal_over_a_merged_self_loop() {
    let body = "ObjectPropertyAssertion(:r :b :b) ClassAssertion(:B :a) SameIndividual(:a :b) \
                SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C)) \
                ClassAssertion(ObjectComplementOf(:C) :a)";
    assert_inconsistent("g5", body);
}

/// Fable's wider positives: a `≤2 r⁻`, a qualified `≤1 r⁻.C`, a sub-role, and a
/// self-loop made by a `≤1` merge rather than `SameIndividual`.
#[test]
fn wider_shapes_over_a_merged_self_loop() {
    let cases = [
        (
            "c8_inc",
            "SubClassOf(:A ObjectMaxCardinality(2 ObjectInverseOf(:r))) ClassAssertion(:A :a) \
             ObjectPropertyAssertion(:r :a :b) SameIndividual(:a :b) \
             ObjectPropertyAssertion(:r :x :a) ObjectPropertyAssertion(:r :y :a) \
             DifferentIndividuals(:x :a :y)",
        ),
        (
            "v5_inc",
            "SubClassOf(:A ObjectMaxCardinality(1 ObjectInverseOf(:r) :C)) ClassAssertion(:A :b) \
             ClassAssertion(:C :a) ClassAssertion(:C :x) ObjectPropertyAssertion(:r :a :b) \
             SameIndividual(:a :b) ObjectPropertyAssertion(:r :x :a) ClassAssertion(:B :x) \
             ClassAssertion(ObjectComplementOf(:B) :a)",
        ),
        (
            "v6_inc",
            "InverseFunctionalObjectProperty(:r) SubObjectPropertyOf(:s :r) \
             ObjectPropertyAssertion(:s :a :b) SameIndividual(:a :b) \
             ObjectPropertyAssertion(:r :x :a) ClassAssertion(:B :x) \
             ClassAssertion(ObjectComplementOf(:B) :a)",
        ),
        (
            "v3_inc",
            "InverseFunctionalObjectProperty(:r) FunctionalObjectProperty(:s) \
             ObjectPropertyAssertion(:s :y :a) ObjectPropertyAssertion(:s :y :b) \
             ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:r :x :a) \
             ClassAssertion(:B :x) ClassAssertion(ObjectComplementOf(:B) :a)",
        ),
    ];
    for (name, body) in cases {
        assert_inconsistent(name, body);
    }
}

/// Over-merge controls: the new reverse halves must not make anything count twice or on
/// the wrong role. All consistent.
#[test]
fn over_merge_controls_stay_consistent() {
    let cases = [
        // Functional, not inverse functional: the self-loop must not merge `x` into `a`.
        (
            "c1_con",
            "FunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :a :b) \
             SameIndividual(:a :b) ObjectPropertyAssertion(:r :x :a) ClassAssertion(:B :x) \
             ClassAssertion(ObjectComplementOf(:B) :a)",
        ),
        // `x` is a successor of `a`, not a predecessor.
        (
            "c2_con",
            "InverseFunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :a :b) \
             SameIndividual(:a :b) ObjectPropertyAssertion(:r :a :x) ClassAssertion(:B :x) \
             ClassAssertion(ObjectComplementOf(:B) :a)",
        ),
        // `≤2 r⁻` with the self-loop and one other predecessor: room for both.
        (
            "c7_con",
            "SubClassOf(:A ObjectMaxCardinality(2 ObjectInverseOf(:r))) ClassAssertion(:A :a) \
             ObjectPropertyAssertion(:r :a :b) SameIndividual(:a :b) \
             ObjectPropertyAssertion(:r :x :a) DifferentIndividuals(:x :a)",
        ),
        // `≥2 ⊓ ≤2 r⁻`: the self-loop is counted once, not twice.
        (
            "c9_con",
            "SubClassOf(:A ObjectMinCardinality(2 ObjectInverseOf(:r))) \
             SubClassOf(:A ObjectMaxCardinality(2 ObjectInverseOf(:r))) ClassAssertion(:A :a) \
             ObjectPropertyAssertion(:r :a :b) SameIndividual(:a :b) \
             ObjectPropertyAssertion(:r :x :a) DifferentIndividuals(:x :a)",
        ),
    ];
    for (name, body) in cases {
        assert_consistent(name, body);
    }
}

/// The out-edge half of the fix has no default-path canary: with the default flags the
/// in-edge absorption also restores the self-loop's reverse half. It is pinned here with
/// both of that absorption's gates off (`RUSTDL_INVERSE_FUNC_MERGE=0`,
/// `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`), and by the hyper unit test
/// `a_merged_self_loop_is_its_own_inverse_neighbour`. Fable's g1.
#[test]
#[allow(unsafe_code)]
fn g1_out_edge_half_with_the_absorption_gates_off() {
    let body = "ObjectPropertyAssertion(:r :b :b) ClassAssertion(:B :a) SameIndividual(:a :b) \
                SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :B) :C) \
                ClassAssertion(ObjectComplementOf(:C) :a)";
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let keys = [
        "RUSTDL_INVERSE_FUNC_MERGE",
        "RUSTDL_HYPER_INCREMENTAL_FIXPOINT",
    ];
    let prior: Vec<_> = keys.iter().map(|k| std::env::var_os(k)).collect();
    // SAFETY: every test in this binary holds ENV_LOCK while it reads or writes these.
    unsafe {
        for k in keys {
            std::env::set_var(k, "0");
        }
    }
    let got = verdicts_locked(body);
    // SAFETY: as above.
    unsafe {
        for (k, v) in keys.iter().zip(prior) {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    assert!(
        !got.0,
        "g1 (both gates off): the consistency check must find the clash"
    );
}
