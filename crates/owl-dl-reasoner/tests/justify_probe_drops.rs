//! `justify` and `repair` ask a query by adding axioms to the ontology. Conversion uses a
//! `HasKey` only beside assertions, so such an axiom can turn the key off. The answer was then
//! "not entailed", also where the key makes the ontology inconsistent (and everything is
//! entailed), and nothing said that the key was dropped.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::find_repairs;
use owl_dl_reasoner::justify::{Entailment, Verdict, find_one_justification_reporting};

fn onto(axioms: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<urn:t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<urn:t>
Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
Declaration(Class(:C)) Declaration(Class(:D))
Declaration(NamedIndividual(:i)) Declaration(NamedIndividual(:j)) Declaration(NamedIndividual(:k))
{axioms})"
    );
    read(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

/// `:p` is a key, and `:i`, `:j` share a value of it.
const KEY: &str = "HasKey(owl:Thing () (:p)) DataPropertyAssertion(:p :i \"x\")
    DataPropertyAssertion(:p :j \"x\")";
const APART: &str = "DifferentIndividuals(:i :j)";

/// One query of each kind whose check adds axioms. None holds in a consistent ontology
/// of the shape of [`KEY`].
fn queries() -> Vec<Entailment> {
    let iri = |n: &str| format!("urn:t#{n}");
    let (p, q, r, s) = (iri("p"), iri("q"), iri("r"), iri("s"));
    vec![
        Entailment::SubDataProperty {
            sub: p.clone(),
            sup: q.clone(),
        },
        Entailment::EquivalentDataProperties {
            a: p.clone(),
            b: q.clone(),
        },
        Entailment::DisjointDataProperties { a: p, b: q.clone() },
        Entailment::DataPropertyValue {
            source: iri("k"),
            prop: q,
            value_lexical: "y".into(),
            value_datatype: "http://www.w3.org/2001/XMLSchema#string".into(),
        },
        Entailment::SubObjectProperty {
            sub: r.clone(),
            sup: s.clone(),
        },
        Entailment::EquivalentObjectProperties {
            a: r.clone(),
            b: s.clone(),
        },
        Entailment::DisjointObjectProperties { a: r.clone(), b: s },
        Entailment::ObjectPropertyAssertion {
            source: iri("i"),
            prop: r,
            target: iri("k"),
        },
        Entailment::DisjointClasses {
            a: iri("C"),
            b: iri("D"),
        },
        Entailment::SameIndividual {
            a: iri("i"),
            b: iri("k"),
        },
        Entailment::DifferentIndividuals {
            a: iri("i"),
            b: iri("k"),
        },
    ]
}

/// Without the shared value nothing depends on the key: never "entailed", and a "not
/// entailed" only if the check could use the key.
#[test]
fn a_dropped_key_leaves_the_query_open() {
    let mut open = 0;
    for q in queries() {
        let found = find_one_justification_reporting(&onto(KEY), &q).unwrap();
        assert!(found.justifications.is_empty(), "{q:?}");
        if found.probe_dropped.is_empty() {
            assert_eq!(found.status, Verdict::NotEntailed, "{q:?}");
            continue;
        }
        open += 1;
        assert_eq!(found.status, Verdict::Unknown, "{q:?}");
        assert!(found.incomplete);
        assert_eq!(found.probe_dropped.values().sum::<u64>(), 1, "{q:?}");
        assert!(found.probe_dropped.keys().all(|k| k.contains("HasKey")));
        let repairs = find_repairs(&onto(KEY), &q, 5).unwrap();
        assert!(!repairs.entailed && repairs.incomplete, "{q:?}");
        assert_eq!(repairs.probe_dropped, found.probe_dropped);
    }
    // The kinds whose axioms are assertions keep the key.
    assert_eq!(open, 8);
}

/// The key makes `:i` and `:j` the same, and they are different: everything is entailed.
#[test]
fn a_key_that_makes_the_ontology_inconsistent() {
    let o = onto(&format!("{KEY} {APART}"));
    assert!(!owl_dl_reasoner::is_consistent(&o).unwrap());
    for q in queries() {
        let found = find_one_justification_reporting(&o, &q).unwrap();
        assert_eq!(found.status, Verdict::Entailed, "{q:?}");
        assert_eq!(found.justifications[0].axioms.len(), 4, "{q:?}");
        let repairs = find_repairs(&o, &q, 5).unwrap();
        assert!(repairs.entailed, "{q:?}");
    }
}

/// A key that is dropped with and without the query's axioms is not the query's doing: the
/// input's own `dropped` names it, and the answer stays as it was.
#[test]
fn a_key_that_the_input_drops_too() {
    let o = onto(&format!("{KEY} SubClassOf(:C :D)"));
    assert_eq!(owl_dl_reasoner::dropped_axioms(&o).unwrap().total(), 1);
    for q in queries() {
        let found = find_one_justification_reporting(&o, &q).unwrap();
        assert_eq!(found.status, Verdict::NotEntailed, "{q:?}");
        assert!(found.probe_dropped.is_empty(), "{q:?}");
    }
}
