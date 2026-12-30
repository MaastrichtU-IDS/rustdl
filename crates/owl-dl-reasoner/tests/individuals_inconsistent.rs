//! `same_individuals` / `different_individuals` on an inconsistent ontology: an error, as on
//! the other query surfaces, whichever way the pairs were found and also if there is none.
//! Before, only a pair that a probe found was checked. Told pairs, merges by functional roles
//! or rules, and empty lists were reported as if the ontology were consistent, so a pair could
//! be in both lists.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{ReasonError, different_individuals, same_individuals};

fn onto(axioms: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<urn:t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<urn:t>
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) Declaration(NamedIndividual(:c))
{axioms})"
    );
    read(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

#[track_caller]
fn assert_inconsistent(axioms: &str) {
    let o = onto(axioms);
    assert!(
        !owl_dl_reasoner::is_consistent(&o).unwrap(),
        "precondition: {axioms}"
    );
    assert!(
        matches!(same_individuals(&o, None), Err(ReasonError::Inconsistent)),
        "same: {axioms}"
    );
    assert!(
        matches!(
            different_individuals(&o, None),
            Err(ReasonError::Inconsistent)
        ),
        "different: {axioms}"
    );
}

/// The groups and the pairs of a consistent ontology.
#[track_caller]
fn lists(axioms: &str) -> (Vec<Vec<String>>, Vec<(String, String)>) {
    let o = onto(axioms);
    let same = same_individuals(&o, None).unwrap();
    let different = different_individuals(&o, None).unwrap();
    assert!(!same.consistency_undetermined() && !different.consistency_undetermined());
    (same.groups().to_vec(), different.pairs().to_vec())
}

const A: &str = "urn:t#a";
const B: &str = "urn:t#b";

/// `r(x, y)` for every `y` in `C`, by a rule.
const RULE: &str =
    "DLSafeRule(Body(ClassAtom(:C Variable(<urn:y>)) ClassAtom(:D Variable(<urn:x>)))
    Head(ObjectPropertyAtom(:r Variable(<urn:x>) Variable(<urn:y>))))
    ClassAssertion(:C :a) ClassAssertion(:C :b) ClassAssertion(:D :c)";

/// The rule gives `c` the `r`-values `a` and `b`. Functional `r` makes them the same.
#[test]
fn merges_by_a_rule() {
    let (same, different) = lists(&format!("{RULE} FunctionalObjectProperty(:r)"));
    assert_eq!(same, [[A, B]]);
    assert!(different.is_empty());
    // Without the functional role `a` and `b` stay different.
    let (same, different) = lists(&format!("{RULE} DifferentIndividuals(:a :b)"));
    assert!(same.is_empty());
    assert_eq!(different, [(A.to_owned(), B.to_owned())]);
    assert_inconsistent(&format!(
        "{RULE} FunctionalObjectProperty(:r) DifferentIndividuals(:a :b)"
    ));
}

/// A rule whose body holds for every pair.
#[test]
fn merges_by_a_rule_without_a_body() {
    assert_inconsistent(
        "DifferentIndividuals(:a :b) FunctionalObjectProperty(:r)
         DLSafeRule(Body() Head(ObjectPropertyAtom(:r Variable(<urn:x>) Variable(<urn:y>))))",
    );
}

/// Inconsistent only by cases (`c` is in `E` or in `F`), which the quick checks before the
/// lists do not see.
const BY_CASES: &str = "ClassAssertion(ObjectUnionOf(:E :F) :c)
    SubClassOf(:E ObjectAllValuesFrom(:s owl:Nothing)) SubClassOf(:F ObjectAllValuesFrom(:s owl:Nothing))
    ClassAssertion(ObjectSomeValuesFrom(:s owl:Thing) :c)";

#[test]
fn told_pairs_and_empty_lists() {
    assert_inconsistent(BY_CASES);
    assert_inconsistent(&format!("{BY_CASES} SameIndividual(:a :b)"));
    assert_inconsistent(&format!("{BY_CASES} DifferentIndividuals(:a :b)"));
    // One case left open: consistent.
    let open = BY_CASES.replace("SubClassOf(:F ObjectAllValuesFrom(:s owl:Nothing))", "");
    let (same, different) = lists(&open);
    assert!(same.is_empty() && different.is_empty());
    let (same, _) = lists(&format!("{open} SameIndividual(:a :b)"));
    assert_eq!(same, [[A, B]]);
}

/// No assertion, so no pair is possible, and the consistency check does not finish. It stops
/// after its two seconds, not after the ten of a query that found something, and says so.
#[test]
fn an_open_check_after_no_pair_is_short() {
    let o = onto(
        "DisjointUnion(owl:Thing :C0 :C2) SubObjectPropertyOf(:r0 :r2)
         SubClassOf(:C2 ObjectAllValuesFrom(:r0 owl:Nothing)) TransitiveObjectProperty(:r0)
         SubClassOf(owl:Thing ObjectExactCardinality(2 :r1 ObjectMaxCardinality(1 :r1 :C4)))
         SubClassOf(:C2 ObjectSomeValuesFrom(:r2 :C3))",
    );
    let start = std::time::Instant::now();
    let same = same_individuals(&o, None).unwrap();
    assert!(same.groups().is_empty());
    // A check that starts to finish makes this test empty: find another ontology then.
    assert!(same.consistency_undetermined());
    assert!(start.elapsed().as_secs() < 8, "{:?}", start.elapsed());
}
