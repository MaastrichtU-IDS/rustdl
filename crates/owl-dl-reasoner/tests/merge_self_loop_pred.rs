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
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(ObjectProperty(:r))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
         Declaration(NamedIndividual(:x)) Declaration(NamedIndividual(:y))\n{body}\n)\n"
    );
    let (o, _) = read_ofn(
        &mut std::io::Cursor::new(src.into_bytes()),
        ParserConfiguration::default(),
    )
    .unwrap();
    o
}

/// `(consistency check, classify)` verdicts.
fn verdicts(body: &str) -> (bool, bool) {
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
