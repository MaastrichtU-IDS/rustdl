//! #918: a consistency-wedge `Sat` was trusted although the contradiction needs a data
//! count the wedge drops: `C ⊑ ∀d.[0..1]`, `U ⊑ ∃d.{3}`, `C ⊓ ≤2 d ⊑ U`, `C(c)`, `d(c, 1)`
//! was reported consistent. Where a data range may need reasoning by cases
//! (`data_case_split_risk`), that `Sat` is now checked on the main tableau, as #344 does
//! for a qualified count, by `consistent`, `classify` and `realize`.
//!
//! ORACLE: `HermiT` agrees on every verdict below.
//!
//! Every test locks the env mutex, since some tests set flags.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    ClassificationStats, QueryStats, ReasonError, classify, classify_n2,
    is_class_satisfiable_with_stats, is_consistent_with_stats, is_consistent_with_timeout, realize,
};
use std::io::Cursor;
use std::time::Duration;

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Sets env vars for one test and unsets them on drop, under the mutex.
struct Env {
    keys: Vec<&'static str>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Env {
    #[allow(unsafe_code)]
    fn set(vars: &[(&'static str, &str)]) -> Self {
        let lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (k, v) in vars {
            // SAFETY: serialised via ENV_MUTEX, unset on Drop.
            unsafe { std::env::set_var(k, v) };
        }
        Self {
            keys: vars.iter().map(|&(k, _)| k).collect(),
            _lock: lock,
        }
    }
}

impl Drop for Env {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        for k in &self.keys {
            // SAFETY: see Env::set.
            unsafe { std::env::remove_var(k) };
        }
    }
}

const COUNT_MS: &str = "RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS";
const PROBE_MS: &str = "RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS";
const PARENT_EQ: &str = "RUSTDL_TABLEAU_PARENT_EQ_BLOCK";
const VERIFY: &str = "RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY";

fn onto(body: &str) -> SetOntology<RcStr> {
    let ofn = format!(
        "Prefix(:=<http://ex.org/t#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/t>\n\
         Declaration(Class(:C)) Declaration(Class(:U)) Declaration(Class(:V))\n\
         Declaration(Class(:W)) Declaration(DataProperty(:d))\n\
         Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
         Declaration(NamedIndividual(:c))\n{body}\n)\n"
    );
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(ofn), ParserConfiguration::default()).expect("parse ofn");
    onto
}

/// The disjunction that sends classify down the full path.
const FULL_PATH: &str = "SubClassOf(:V ObjectUnionOf(:W :U))";

fn range(lo: u32, hi: u32) -> String {
    format!(
        "DatatypeRestriction(xsd:integer xsd:minInclusive \"{lo}\"^^xsd:integer \
         xsd:maxInclusive \"{hi}\"^^xsd:integer)"
    )
}

/// The issue's ontology with `C ⊑ ∀d.[0..hi]`, and `≤max d` in the condition.
fn issue(hi: u32, max: u32) -> String {
    format!(
        "SubClassOf(:C DataAllValuesFrom(:d {}))\n\
         SubClassOf(:U DataSomeValuesFrom(:d DataOneOf(\"3\"^^xsd:integer)))\n\
         SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality({max} :d)) :U)\n\
         ClassAssertion(:C :c) DataPropertyAssertion(:d :c \"1\"^^xsd:integer)",
        range(0, hi)
    )
}

/// The same with the limit and the condition on every thing.
fn on_thing(hi: u32) -> String {
    format!(
        "SubClassOf(owl:Thing DataAllValuesFrom(:d {}))\n\
         SubClassOf(:U DataSomeValuesFrom(:d DataOneOf(\"3\"^^xsd:integer)))\n\
         SubClassOf(DataMaxCardinality(2 :d) :U)\n\
         DataPropertyAssertion(:d :c \"1\"^^xsd:integer)",
        range(0, hi)
    )
}

fn consistent(o: &SetOntology<RcStr>) -> (bool, QueryStats) {
    is_consistent_with_stats(o).expect("consistent")
}

/// Whether every command says "inconsistent", asserted to agree.
fn inconsistent(body: &str) -> bool {
    let said = [body.to_string(), format!("{body}\n{FULL_PATH}")].map(|b| {
        let o = onto(&b);
        let (is, stats) = consistent(&o);
        assert!(!stats.incomplete, "a give-up: {b}");
        let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).expect("bounded");
        assert_eq!(bounded, Some(is), "bounded: {b}");
        let cl = |s: ClassificationStats| (s.inconsistent, s.consistency_undetermined);
        assert_eq!(
            cl(classify(&o).unwrap().stats()),
            (!is, false),
            "classify: {b}"
        );
        assert_eq!(
            cl(classify_n2(&o).unwrap().stats()),
            (!is, false),
            "n2: {b}"
        );
        let re = matches!(realize(&o), Err(ReasonError::Inconsistent));
        assert_eq!(re, !is, "realize: {b}");
        !is
    });
    assert_eq!(said[0], said[1], "the two classify paths: {body}");
    said[0]
}

/// Consistent: a value fits, or the condition does not hold.
#[test]
fn a_count_that_does_not_force_the_clash_stays_consistent() {
    let _env = Env::set(&[]);
    // Room for a third value; room for the 3 itself; the condition asks for less than can be.
    for body in [
        issue(2, 2),
        issue(3, 2),
        issue(1, 1),
        on_thing(2),
        on_thing(3),
    ] {
        assert!(!inconsistent(&body), "{body}");
    }
}

/// The issue's case, and the same limit told of `owl:Thing`.
#[test]
fn a_count_forced_by_the_range_makes_it_inconsistent() {
    let _env = Env::set(&[]);
    for body in [issue(1, 2), issue(0, 1), on_thing(1)] {
        assert!(inconsistent(&body), "{body}");
    }
}

/// The rules-last route trusts a wedge model of the ontology without its rules, which misses
/// the count as well.
#[test]
fn a_rule_beside_the_count_does_not_hide_the_clash() {
    let _env = Env::set(&[]);
    let rule = "DLSafeRule(Body(ClassAtom(:C Variable(<urn:swrl#x>))) \
                Head(ClassAtom(:W Variable(<urn:swrl#x>))))";
    assert!(inconsistent(&format!("{}\n{rule}", issue(1, 2))));
    assert!(!inconsistent(&format!("{}\n{rule}", issue(2, 2))));
}

/// The main tableau's model replaces the wedge's; `data_case_split_risk` stays.
#[test]
fn a_model_ends_the_trust_but_not_the_risk() {
    let _env = Env::set(&[]);
    let o = onto(&issue(2, 2));
    let (is, stats) = consistent(&o);
    assert!(is && stats.data_case_split_risk && !stats.relies_on_trusted_consistency);
    for s in [
        classify(&o).unwrap().stats(),
        classify_n2(&o).unwrap().stats(),
    ] {
        assert!(s.data_case_split_risk && !s.relies_on_trusted_consistency);
    }
}

/// Where a main-tableau `Sat` is not a proven model (an axiom reads an inverse edge, and the
/// parent-equality block is off), it does not replace the wedge's: the answer stays trusted.
#[test]
fn a_sat_that_is_no_proven_model_leaves_the_trust() {
    let inverse = "SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) ObjectUnionOf(:V :W)) :W)";
    let ok = format!("{}\n{inverse}", issue(2, 2));
    let bad = format!("{}\n{inverse}", issue(1, 2));
    for (block, trusted) in [("1", false), ("0", true)] {
        let _env = Env::set(&[(PARENT_EQ, block)]);
        let o = onto(&ok);
        let (is, stats) = consistent(&o);
        assert!(is && !stats.incomplete);
        assert_eq!(
            stats.relies_on_trusted_consistency, trusted,
            "{PARENT_EQ}={block}"
        );
        let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).unwrap();
        assert_eq!(bounded, Some(true));
        for s in [
            classify(&o).unwrap().stats(),
            classify_n2(&o).unwrap().stats(),
        ] {
            assert_eq!(
                s.relies_on_trusted_consistency, trusted,
                "{PARENT_EQ}={block}"
            );
        }
        assert!(!consistent(&onto(&bad)).0, "a clash counts either way");
    }
}

/// At the limit the answer is the one from before the check, trusted, and marked as cut.
#[test]
fn at_the_limit_the_trusted_answer_stays() {
    let _env = Env::set(&[(COUNT_MS, "0"), (PROBE_MS, "0")]);
    // The union on another individual: the tableau looks at the clock when it branches.
    let body = format!("{}\nClassAssertion(ObjectUnionOf(:V :W) :e)", issue(2, 2));
    let o = onto(&body);
    let (is, stats) = consistent(&o);
    assert!(is && stats.incomplete, "{stats:?}");
    assert!(stats.relies_on_trusted_consistency && stats.data_case_split_risk);
    let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).unwrap();
    assert_eq!(bounded, Some(true), "the bounded call keeps its answer");
    for body in [body.clone(), format!("{body}\n{FULL_PATH}")] {
        let o = onto(&body);
        for s in [
            classify(&o).unwrap().stats(),
            classify_n2(&o).unwrap().stats(),
        ] {
            assert!(!s.inconsistent && s.consistency_undetermined, "{body}");
            assert!(
                s.data_case_split_risk && s.relies_on_trusted_consistency,
                "{body}"
            );
        }
    }
    // A single query keeps the route it took before the check.
    let (sat, q) = is_class_satisfiable_with_stats(&o, "http://ex.org/t#W").unwrap();
    assert!(sat && !q.incomplete, "{q:?}");
}

/// `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY=0` turns the check off, in every command.
#[test]
fn the_flag_reverts() {
    let _env = Env::set(&[(VERIFY, "0")]);
    for body in [issue(1, 2), format!("{}\n{FULL_PATH}", issue(1, 2))] {
        let o = onto(&body);
        let (is, stats) = consistent(&o);
        assert!(is && stats.relies_on_trusted_consistency && !stats.incomplete);
        assert!(!classify(&o).unwrap().stats().inconsistent);
        assert!(realize(&o).is_ok());
    }
}
