//! `justify`, `repair` and the laconic search on ontologies with SWRL rules. Where rules can
//! change a class query only by an inconsistency, the query is asked of the ontology without
//! them. The answer was then "not entailed" on an ontology that a rule makes inconsistent,
//! where everything is entailed.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::{Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::justify::{
    Entailment, JustifyOutcome, Verdict, find_all_justifications_reporting,
    find_one_justification_reporting,
};
use owl_dl_reasoner::{
    ProveEntailmentResult, find_all_laconic_justifications_reporting, find_repairs,
    is_class_satisfiable, is_consistent, is_subclass_of, prove_entailment_rcstr_reporting,
};

fn onto(axioms: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<urn:t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<urn:t>
Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
Declaration(NamedIndividual(:i)) Declaration(NamedIndividual(:j)) Declaration(NamedIndividual(:k))
{axioms})"
    );
    read(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

const X: &str = "Variable(<urn:swrl#x>)";
const Y: &str = "Variable(<urn:swrl#y>)";

fn rule(body: &str, head: &str) -> String {
    format!("DLSafeRule(Body({body})Head({head}))")
}

fn c(n: &str) -> String {
    format!("urn:t#{n}")
}

/// Every kind of class query about classes that no axiom below relates.
fn class_queries() -> Vec<Entailment> {
    vec![
        Entailment::SubClassOf {
            sub: c("E"),
            sup: c("F"),
        },
        Entailment::EquivalentClasses {
            a: c("E"),
            b: c("F"),
        },
        Entailment::DisjointClasses {
            a: c("E"),
            b: c("F"),
        },
        Entailment::Unsatisfiable { class: c("E") },
    ]
}

/// (axioms, how many of them are needed): each is inconsistent through its rule, and
/// consistent without any one of those.
fn inconsistent() -> Vec<(String, usize)> {
    let class = |cl: &str| format!("ClassAtom(:{cl} {X})");
    vec![
        (
            format!(
                "ClassAssertion(:C :i) ClassAssertion(ObjectComplementOf(:D) :i) {}",
                rule(&class("C"), &class("D"))
            ),
            3,
        ),
        // Beside axioms that have nothing to do with it, also a nominal.
        (
            format!(
                "ClassAssertion(:C :i) ClassAssertion(ObjectComplementOf(:D) :i) {}
                 SubClassOf(:F ObjectOneOf(:j :k)) SubClassOf(:E ObjectSomeValuesFrom(:s :E))",
                rule(&class("C"), &class("D"))
            ),
            3,
        ),
        (
            format!(
                "ObjectPropertyAssertion(:r :i :j) NegativeObjectPropertyAssertion(:r :j :i) {}",
                rule(
                    &format!("ObjectPropertyAtom(:r {X} {Y})"),
                    &format!("ObjectPropertyAtom(:r {Y} {X})")
                )
            ),
            3,
        ),
        (
            format!(
                "ObjectPropertyAssertion(:r :i :j) DifferentIndividuals(:i :j) {}",
                rule(
                    &format!("ObjectPropertyAtom(:r {X} {Y})"),
                    &format!("SameIndividualAtom({X} {Y})")
                )
            ),
            3,
        ),
        (
            format!(
                "ClassAssertion(:C :i) NegativeDataPropertyAssertion(:p :i \"1\"^^xsd:integer) {}",
                rule(
                    &class("C"),
                    &format!("DataPropertyAtom(:p {X} \"1\"^^xsd:integer)")
                )
            ),
            3,
        ),
        // No head: the body is excluded.
        (
            format!("ClassAssertion(:C :i) {}", rule(&class("C"), "")),
            2,
        ),
    ]
}

/// The ontologies of [`inconsistent`] without one needed axiom.
fn consistent() -> Vec<String> {
    let mut out = Vec::new();
    for (axioms, _) in inconsistent() {
        for first in ["ClassAssertion(:C :i)", "ObjectPropertyAssertion(:r :i :j)"] {
            if axioms.contains(first) {
                out.push(axioms.replacen(first, "", 1));
            }
        }
    }
    assert_eq!(out.len(), 6);
    out
}

type Search = fn(&SetOntology<RcStr>, &Entailment) -> JustifyOutcome<RcStr>;

fn searches() -> [Search; 3] {
    [
        |o, q| find_one_justification_reporting(o, q).unwrap(),
        |o, q| find_all_justifications_reporting(o, q, 4).unwrap(),
        |o, q| find_all_laconic_justifications_reporting(o, q, 4).unwrap(),
    ]
}

#[test]
fn a_rule_that_never_fires_entails_nothing() {
    for axioms in consistent() {
        let o = onto(&axioms);
        assert!(is_consistent(&o).unwrap(), "{axioms}");
        for q in class_queries() {
            for search in searches() {
                let found = search(&o, &q);
                assert_eq!(found.status, Verdict::NotEntailed, "{q:?} {axioms}");
                assert!(!found.incomplete, "{q:?} {axioms}");
            }
            let repairs = find_repairs(&o, &q, 5).unwrap();
            assert!(!repairs.entailed && !repairs.incomplete, "{q:?} {axioms}");
        }
        let (result, _) = prove_entailment_rcstr_reporting(&o, &c("E"), &c("F")).unwrap();
        assert!(
            matches!(result, ProveEntailmentResult::NotEntailed),
            "{axioms}"
        );
    }
}

#[test]
fn a_rule_that_makes_the_ontology_inconsistent() {
    for (axioms, needed) in inconsistent() {
        let o = onto(&axioms);
        assert!(!is_consistent(&o).unwrap(), "{axioms}");
        assert!(is_subclass_of(&o, &c("E"), &c("F")).is_err(), "{axioms}");
        assert!(is_class_satisfiable(&o, &c("E")).is_err(), "{axioms}");
        for q in class_queries() {
            for search in searches() {
                let found = search(&o, &q);
                assert_eq!(found.status, Verdict::Entailed, "{q:?} {axioms}");
                for j in &found.justifications {
                    assert_eq!(j.axioms.len(), needed, "{q:?} {axioms}");
                    let rule = |a: &Component<RcStr>| matches!(a, Component::Rule(_));
                    assert!(j.axioms.iter().any(rule), "{q:?} {axioms}");
                }
                assert_eq!(found.justifications.len(), 1, "{q:?} {axioms}");
            }
            let repairs = find_repairs(&o, &q, 5).unwrap();
            assert!(repairs.entailed, "{q:?} {axioms}");
            assert_eq!(repairs.repairs.len(), needed, "{q:?} {axioms}");
        }
        let (result, flags) = prove_entailment_rcstr_reporting(&o, &c("E"), &c("F")).unwrap();
        assert!(
            matches!(result, ProveEntailmentResult::JustificationFallback(_)),
            "{axioms}"
        );
        assert!(flags.kb_inconsistent, "{axioms}");
    }
}

/// A class query that holds without the rule keeps its own justification.
#[test]
fn an_entailment_that_needs_no_rule() {
    let o = onto(&format!("SubClassOf(:E :F) {}", inconsistent()[0].0));
    let q = Entailment::SubClassOf {
        sub: c("E"),
        sup: c("F"),
    };
    let found = find_all_justifications_reporting(&o, &q, 5).unwrap();
    let mut sizes: Vec<_> = found
        .justifications
        .iter()
        .map(|j| j.axioms.len())
        .collect();
    sizes.sort_unstable();
    assert_eq!(sizes, [1, 3]);
}
