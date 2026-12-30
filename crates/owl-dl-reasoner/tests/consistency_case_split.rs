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
    classify_property_hierarchies, is_class_satisfiable_with_stats, is_consistent_with_stats,
    is_consistent_with_timeout, realize,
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
const SEEDED_MS: &str = "RUSTDL_QUERY_SEEDED_FIRST_MS";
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

/// `classify` decides this in its saturation fast path.
const FAST_PATH: &str = "SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer \
     xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"2\"^^xsd:integer)))
    SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer \"5\"^^xsd:integer)) :U)
    ClassAssertion(:C :c)";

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

/// The clash needs the count and the rule. The model without the rules is checked with them.
#[test]
fn a_rule_that_takes_part_in_the_clash_is_seen() {
    let rule = "ClassAssertion(:V :c) DLSafeRule(Body(ClassAtom(:V Variable(<urn:swrl#x>))) \
                Head(ClassAtom(:C Variable(<urn:swrl#x>))))";
    let by_rule =
        |hi, max| issue(hi, max).replace("ClassAssertion(:C :c)", rule) + "\nClassAssertion(:W :e)";
    {
        let _env = Env::set(&[]);
        assert!(inconsistent(&by_rule(1, 2)));
        assert!(!inconsistent(&by_rule(2, 2)));
    }
    // At the limit: the answer from the model, trusted, and nothing undetermined.
    let _env = Env::set(&[(COUNT_MS, "0")]);
    for body in [by_rule(1, 2), by_rule(2, 2)] {
        let o = onto(&body);
        let (is, q) = consistent(&o);
        assert!(is && !q.incomplete && q.relies_on_trusted_consistency);
        let c = classify(&o).unwrap().stats();
        assert!(!c.inconsistent && !c.consistency_undetermined);
        assert!(c.relies_on_trusted_consistency);
        let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).unwrap();
        assert_eq!(bounded, Some(true));
    }
}

/// An inconsistent ontology (`HermiT`) whose main-tableau model is wrong: `≤1 d` needs a
/// split of the values 0 and 1, `d.{1,3}`.
const NEEDS_CASES: &str = "SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality(1 :d)) :U)
    SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer \"3\"^^xsd:integer)) :U)
    DisjointClasses(:U :C) ClassAssertion(:C :c)
    DataPropertyRange(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))";

/// A qualified count, which #344 checks.
const COUNTS: &str = "ClassAssertion(DataMaxCardinality(1 :e DataOneOf(\"1\"^^xsd:integer \
    \"2\"^^xsd:integer)) :c) DataPropertyAssertion(:e :c \"1\"^^xsd:integer)";

/// The main tableau does not split data values by cases either, so its model proves nothing
/// where that may be needed: every command says that "consistent" is trusted.
#[test]
fn a_model_does_not_end_the_trust() {
    let _env = Env::set(&[(SEEDED_MS, "0")]);
    for body in [
        issue(2, 2),
        FAST_PATH.to_string(),
        NEEDS_CASES.to_string(),
        format!("{}\n{COUNTS}", issue(2, 2)),
        format!("{NEEDS_CASES}\n{COUNTS}"),
    ] {
        let all = signals(&body);
        assert!(
            all.iter().all(|&s| s == [true, false, true, true]),
            "{body}: {all:?}"
        );
    }
}

/// Also where no wedge found the first model.
#[test]
fn the_main_tableau_alone_is_trusted_too() {
    let _env = Env::set(&[("RUSTDL_WEDGE_CONSISTENCY", "0")]);
    let trusted = |body: &str| {
        let o = onto(body);
        let (is, q) = consistent(&o);
        let c = classify(&o).unwrap().stats();
        let h = classify_property_hierarchies(&o).unwrap();
        assert!(is && !q.incomplete && !c.inconsistent);
        assert!(!c.consistency_undetermined && !h.consistency_undetermined);
        [
            q.relies_on_trusted_consistency,
            c.relies_on_trusted_consistency,
            h.relies_on_trusted_consistency,
        ]
    };
    assert_eq!(trusted(NEEDS_CASES), [true; 3]);
    // No case to split, or no individual.
    assert_eq!(
        trusted("ClassAssertion(ObjectUnionOf(:V :W) :c)"),
        [false; 3]
    );
    let tbox = NEEDS_CASES.replace("ClassAssertion(:C :c)", "");
    assert_eq!(trusted(&tbox), [false; 3]);
}

/// Where a main-tableau `Sat` is not a proven model (an axiom reads an inverse edge, and the
/// parent-equality block is off), it does not replace the wedge's: the answer stays trusted.
#[test]
fn a_sat_that_is_no_proven_model_leaves_the_trust() {
    let inverse = "SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) ObjectUnionOf(:V :W)) :W)";
    let count = "ClassAssertion(DataMinCardinality(2 :e xsd:integer) :c)";
    let ok = format!("{count}\n{inverse}");
    let bad = format!("{}\n{inverse}", issue(1, 2));
    for (block, trusted) in [("1", false), ("0", true)] {
        let _env = Env::set(&[(PARENT_EQ, block)]);
        let o = onto(&ok);
        let (is, stats) = consistent(&o);
        assert!(is && !stats.incomplete && !stats.data_case_split_risk);
        assert_eq!(
            stats.relies_on_trusted_consistency, trusted,
            "{PARENT_EQ}={block}"
        );
        let h = classify_property_hierarchies(&o).unwrap();
        assert_eq!(
            h.relies_on_trusted_consistency, trusted,
            "{PARENT_EQ}={block}"
        );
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

/// What the commands say about the consistency of `body`, with their signals.
fn signals(body: &str) -> Vec<[bool; 4]> {
    let mut out = Vec::new();
    for body in [body.to_string(), format!("{body}\n{FULL_PATH}")] {
        let o = onto(&body);
        let (is, q) = consistent(&o);
        let trusted = q.relies_on_trusted_consistency;
        out.push([is, q.incomplete, trusted, q.data_case_split_risk]);
        for s in [
            classify(&o).unwrap().stats(),
            classify_n2(&o).unwrap().stats(),
        ] {
            let trusted = s.relies_on_trusted_consistency;
            let open = s.consistency_undetermined;
            out.push([!s.inconsistent, open, trusted, s.data_case_split_risk]);
        }
        let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).unwrap();
        let h = classify_property_hierarchies(&o).unwrap();
        let open = h.consistency_undetermined;
        let trusted = h.relies_on_trusted_consistency;
        out.push([bounded == Some(true), open, trusted, true]);
        let (sat, q) = is_class_satisfiable_with_stats(&o, "http://ex.org/t#V").unwrap();
        let trusted = q.relies_on_trusted_consistency;
        out.push([
            sat,
            q.consistency_undetermined,
            trusted,
            q.data_case_split_risk,
        ]);
    }
    out
}

/// At the limit every command gives the answer and the signals it gives without the check:
/// a trusted `consistent`.
#[test]
fn at_the_limit_the_trusted_answer_stays() {
    // The unions on other individuals: the tableau looks at the clock when it branches.
    let union = "ClassAssertion(ObjectUnionOf(:V :W) :e)";
    let direct = (SEEDED_MS, "0");
    for body in [issue(2, 2), FAST_PATH.to_string()] {
        let body = format!("{body}\n{union}");
        let [cut, off] = [
            vec![(COUNT_MS, "0"), (PROBE_MS, "0"), direct],
            vec![(VERIFY, "0"), direct],
        ]
        .map(|vars| {
            let _env = Env::set(&vars);
            signals(&body)
        });
        assert_eq!(cut, off, "{body}");
        assert!(
            cut.iter().all(|&s| s == [true, false, true, true]),
            "{cut:?}"
        );
    }
}

/// `classify` gives the check the time that `consistent` gives it, not its probe's own.
#[test]
fn classify_has_the_time_of_consistent() {
    let _env = Env::set(&[(PROBE_MS, "0")]);
    let body = format!("{}\nClassAssertion(ObjectUnionOf(:V :W) :e)", issue(1, 2));
    assert!(classify(&onto(&body)).unwrap().stats().inconsistent);
}

/// Where the main tableau has already decided (#661: the wedge's graph blocks on a subset),
/// `classify` does not ask it again.
#[test]
fn a_decided_consistency_is_not_checked_again() {
    let _env = Env::set(&[]);
    let blocks = "SubClassOf(:Q ObjectSomeValuesFrom(:s :P)) SubClassOf(:Q :P)
        SubClassOf(:P ObjectSomeValuesFrom(:r :A))
        SubClassOf(:A ObjectSomeValuesFrom(:t ObjectUnionOf(:D1 :D2)))
        SubClassOf(ObjectSomeValuesFrom(:t :D1) :B) SubClassOf(ObjectSomeValuesFrom(:t :D2) :B)
        SubClassOf(ObjectSomeValuesFrom(:r :B) :X) ClassAssertion(:Q :q)";
    for (body, admitted) in [
        (issue(2, 2), true),
        (format!("{}\n{blocks}", issue(2, 2)), false),
    ] {
        let s = classify(&onto(&body)).unwrap().stats();
        assert!(!s.inconsistent && s.relies_on_trusted_consistency);
        assert_eq!(s.consistency_probe_admitted, admitted, "{body}");
    }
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

/// Whether there is anything at all is what `consistent` answers, so it rests on the same.
#[test]
fn owl_thing_rests_on_the_trusted_consistency() {
    use horned_owl::model::{Build, ClassExpression};
    use owl_dl_reasoner::{class_expression_entailed_subclass, class_expression_satisfiable};
    let _env = Env::set(&[]);
    const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
    let b = Build::new_rc();
    let class = |iri: &str| ClassExpression::Class(b.class(iri));
    let asks = |o: &SetOntology<RcStr>| {
        let sat = class_expression_satisfiable(o, &class(THING)).unwrap();
        let sub = class_expression_entailed_subclass(o, &class(THING), &class("http://ex.org/t#U"))
            .unwrap();
        let (named, stats) =
            owl_dl_reasoner::is_subclass_of_with_stats(o, THING, "http://ex.org/t#U").unwrap();
        assert!(sat.holds() && !sub.holds() && !named);
        assert!(!sat.incomplete() && !sub.incomplete() && !stats.incomplete);
        [
            is_consistent_with_stats(o)
                .unwrap()
                .1
                .relies_on_trusted_consistency,
            sat.relies_on_trusted_consistency(),
            sub.relies_on_trusted_consistency(),
            stats.relies_on_trusted_consistency,
        ]
    };
    // No assertion on `d`; no value of its range is both allowed and without `U`.
    let text =
        "ClassAssertion(:C :c) SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality(1 :d)) :U)
         SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer \"3\"^^xsd:integer)) :U)
         DisjointClasses(:U :C)
         DataPropertyRange(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))";
    assert_eq!(asks(&onto(text)), [true; 4]);
    // Without a range that may need cases a model of the main tableau proves it.
    let plain = "ClassAssertion(:C :c) SubClassOf(:C ObjectUnionOf(:U :V)) DisjointClasses(:U :C)";
    assert_eq!(asks(&onto(plain))[1..], [false; 3]);
}
