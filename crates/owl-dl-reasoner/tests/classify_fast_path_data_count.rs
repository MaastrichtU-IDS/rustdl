//! #730 — classify's saturation fast path skipped #344's data-count check. An EL
//! `TBox` with an `ABox` goes to `saturation_fast_path_admits`, which returns
//! `classify_pure_el` before classify's consistency probe runs. Its only consistency
//! checks were the pre-check, which trusts the consistency wedge's `Sat`, and
//! `abox_check`. The wedge does not count data values, so `i : ≤1 p.{1, 2}`, `p(i, 1)`,
//! `p(i, 2)` was `consistent: true` from `classify` and from `realize` (which reads
//! classify's hierarchy), while `consistent` said inconsistent. The fast path now runs
//! one bounded main-tableau decision there (`RUSTDL_CLASSIFY_FAST_PATH_DATA_VERIFY`,
//! default ON).
//!
//! ORACLE: `HermiT` and Konclude agree on every verdict below.
//!
//! Every case runs through both classify drivers (`classify`, top-down, and
//! `classify_n2`), `realize` and `consistent`, and again with one disjunction added,
//! which sends classify down the full path; the two paths must agree.
//!
//! Every test locks the env mutex, since some tests set flags.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    ClassificationStats, ReasonError, classify, classify_n2, instances_of_reporting,
    is_class_satisfiable_with_stats, is_consistent_with_stats, is_instance_of_reporting, realize,
};
use std::io::Cursor;

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets an env var for one test and restores it on drop; callers hold [`lock`].
struct SetEnvGuard {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}

impl SetEnvGuard {
    #[allow(unsafe_code)]
    fn set(key: &'static str, value: &str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: set_var is unsafe under edition 2024. Held only for one test,
        // serialised via ENV_MUTEX, restored on Drop.
        unsafe {
            std::env::set_var(key, value);
        }
        Self { key, prior }
    }
}

impl Drop for SetEnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see SetEnvGuard::set.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

/// The disjunction that sends classify down the full path.
const FULL_PATH: &str = "SubClassOf(:B ObjectUnionOf(:C :D))";

fn onto(body: &str) -> SetOntology<RcStr> {
    let ofn = format!(
        "Prefix(:=<http://ex.org/t#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/t>\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(Class(:D)) Declaration(DataProperty(:p))\n\
         Declaration(NamedIndividual(:i))\n{body}\n)\n"
    );
    let mut reader = Cursor::new(ofn);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

/// What one surface said about consistency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Inconsistent,
    /// Consistent; `trusted` = rests on the wedge alone; `undetermined` = gave up.
    Consistent {
        trusted: bool,
        undetermined: bool,
    },
}

fn said(stats: &ClassificationStats) -> Said {
    if stats.inconsistent {
        Said::Inconsistent
    } else {
        Said::Consistent {
            trusted: stats.relies_on_trusted_consistency,
            undetermined: stats.consistency_undetermined,
        }
    }
}

/// Classify through both drivers (asserted to agree) and whether it took the fast
/// path.
fn classify_said(body: &str) -> (Said, bool) {
    let o = onto(body);
    let top_down = classify(&o).expect("classify").stats();
    let n2 = classify_n2(&o).expect("classify_n2").stats();
    assert_eq!(said(&top_down), said(&n2), "drivers disagree on: {body}");
    (said(&top_down), top_down.pure_el_mode)
}

fn realize_is_inconsistent(body: &str) -> bool {
    match realize(&onto(body)) {
        Err(ReasonError::Inconsistent) => true,
        Ok(_) => false,
        Err(e) => panic!("realize failed on {body}: {e}"),
    }
}

fn consistent(body: &str) -> bool {
    is_consistent_with_stats(&onto(body)).expect("consistent").0
}

const TWO_VALUES: &str = "DataPropertyAssertion(:p :i \"1\"^^xsd:integer)\n\
                          DataPropertyAssertion(:p :i \"2\"^^xsd:integer)";

/// Inconsistent, and classify reached them on the fast path with the wedge's `Sat`
/// trusted before the fix.
fn positives() -> Vec<String> {
    vec![
        // #344's own case.
        format!(
            "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\
             \"1\"^^xsd:integer \"2\"^^xsd:integer)) :i)\n{TWO_VALUES}"
        ),
        // Fable's: at most two values, two given, and a third one forced.
        format!(
            "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(2 :p) :i)\n{TWO_VALUES}\n\
             ClassAssertion(DataMinCardinality(1 :p DataOneOf(\
             \"3\"^^xsd:integer \"4\"^^xsd:integer)) :i)"
        ),
        "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p xsd:boolean) :i)\n\
         DataPropertyAssertion(:p :i \"true\"^^xsd:boolean)\n\
         DataPropertyAssertion(:p :i \"false\"^^xsd:boolean)"
            .to_string(),
        "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p DatatypeRestriction(\
         xsd:decimal xsd:minInclusive \"0\"^^xsd:decimal xsd:maxInclusive \"1\"^^xsd:decimal)) :i)\n\
         DataPropertyAssertion(:p :i \"0.5\"^^xsd:decimal)\n\
         DataPropertyAssertion(:p :i \"0.25\"^^xsd:decimal)"
            .to_string(),
    ]
}

/// Inconsistent cases classify already answered on the fast path before the fix
/// (another check catches them); they must stay inconsistent.
fn caught_already() -> Vec<String> {
    vec![
        "ClassAssertion(:A :i) ClassAssertion(DataExactCardinality(1 :p) :i)\n\
         DataPropertyAssertion(:p :i \"a\") DataPropertyAssertion(:p :i \"b\")"
            .to_string(),
        format!("ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p) :i)\n{TWO_VALUES}"),
        format!("FunctionalDataProperty(:p) ClassAssertion(:A :i)\n{TWO_VALUES}"),
        format!(
            "ClassAssertion(:A :i) SubClassOf(:A DataMaxCardinality(1 :p DataOneOf(\
             \"1\"^^xsd:integer \"2\"^^xsd:integer)))\n{TWO_VALUES}"
        ),
    ]
}

/// Consistent; the bool is whether the fix's check runs on it (it counts data values
/// and classify trusted the wedge), so that classify's consistency is now verified.
fn negatives() -> Vec<(String, bool)> {
    vec![
        // At most two values, two given: the #344 gate does not count an unqualified
        // ≤2 with no complement, so consistency stays on the wedge.
        (
            format!(
                "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(2 :p) :i)\n{TWO_VALUES}"
            ),
            false,
        ),
        (
            "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\
             \"1\"^^xsd:integer \"2\"^^xsd:integer)) :i)\n\
             DataPropertyAssertion(:p :i \"1\"^^xsd:integer)"
                .to_string(),
            true,
        ),
        // The same value twice (integer 1 and decimal 1.0).
        (
            "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(1 :p) :i)\n\
             DataPropertyAssertion(:p :i \"1\"^^xsd:integer)\n\
             DataPropertyAssertion(:p :i \"1.0\"^^xsd:decimal)"
                .to_string(),
            false,
        ),
        // Two values of a datatype that has them: no reasoning by cases (#918).
        (
            "ClassAssertion(:A :i) ClassAssertion(DataMinCardinality(2 :p xsd:integer) :i)"
                .to_string(),
            true,
        ),
        // Fable's negatives.
        (
            format!(
                "ClassAssertion(:A :i) ClassAssertion(DataMaxCardinality(2 :p) :i)\n{TWO_VALUES}\n\
                 ClassAssertion(DataMinCardinality(2 :p xsd:integer) :i)"
            ),
            true,
        ),
        (
            "FunctionalDataProperty(:p) ClassAssertion(:A :i)\n\
             DataPropertyAssertion(:p :i \"1\"^^xsd:integer)\n\
             ClassAssertion(DataMinCardinality(1 :p xsd:integer) :i)\n\
             ClassAssertion(DataMinCardinality(1 :p DataOneOf(\
             \"1\"^^xsd:integer \"5\"^^xsd:integer)) :i)"
                .to_string(),
            true,
        ),
    ]
}

#[test]
fn fast_path_finds_a_data_count_clash() {
    let _g = lock();
    // `off_and_report_modes_leave_the_answer_alone` shows each case reaches the fast
    // path's gap: without the check it is a trusted `consistent`. (An inconsistent
    // result is built by `classify_inconsistent`, so `pure_el_mode` cannot say.)
    for body in positives() {
        assert_eq!(classify_said(&body).0, Said::Inconsistent, "{body}");
        assert!(realize_is_inconsistent(&body), "realize: {body}");
        assert!(!consistent(&body), "consistent: {body}");
        let full = format!("{body}\n{FULL_PATH}");
        assert_eq!(
            classify_said(&full).0,
            Said::Inconsistent,
            "full path: {body}"
        );
        assert!(realize_is_inconsistent(&full), "realize, full path: {body}");
    }
}

/// The single queries (`sat`, `instance`, `instances`; the Python bindings call the
/// same functions) settle consistency on their own route, which already ran #344's
/// check: they must say inconsistent too.
#[test]
fn single_queries_agree_the_positives_are_inconsistent() {
    let _g = lock();
    let (a, i) = ("http://ex.org/t#A", "http://ex.org/t#i");
    for body in positives() {
        let o = onto(&body);
        assert!(
            matches!(
                is_class_satisfiable_with_stats(&o, a),
                Err(ReasonError::Inconsistent)
            ),
            "sat: {body}"
        );
        assert!(
            matches!(
                is_instance_of_reporting(&o, a, i),
                Err(ReasonError::Inconsistent)
            ),
            "instance: {body}"
        );
        assert!(
            matches!(
                instances_of_reporting(&o, a),
                Err(ReasonError::Inconsistent)
            ),
            "instances: {body}"
        );
    }
}

#[test]
fn inconsistencies_other_checks_catch_stay_caught() {
    let _g = lock();
    for body in caught_already() {
        assert_eq!(classify_said(&body).0, Said::Inconsistent, "{body}");
        assert!(realize_is_inconsistent(&body), "realize: {body}");
        assert!(!consistent(&body), "consistent: {body}");
    }
}

#[test]
fn consistent_counting_aboxes_stay_consistent_and_are_verified() {
    let _g = lock();
    // #918: with `data_case_split_risk` the main tableau's model proves nothing, so the
    // answer stays trusted, never undetermined. Without it the model ends the trust.
    let mut risks = std::collections::BTreeSet::new();
    for (body, checked) in negatives() {
        let risk = classify(&onto(&body))
            .expect("classify")
            .stats()
            .data_case_split_risk;
        if checked {
            risks.insert(risk);
        }
        let (s, fast) = classify_said(&body);
        assert!(fast, "not on the fast path: {body}");
        assert_eq!(
            s,
            Said::Consistent {
                trusted: !checked || risk,
                undetermined: false
            },
            "{body}"
        );
        assert!(!realize_is_inconsistent(&body), "realize: {body}");
        assert!(consistent(&body), "consistent: {body}");
        let full = format!("{body}\n{FULL_PATH}");
        let (s, fast) = classify_said(&full);
        assert!(!fast, "the full-path control took the fast path: {body}");
        assert!(matches!(s, Said::Consistent { .. }), "full path: {body}");
    }
    assert_eq!(risks.len(), 2, "checked cases with and without the risk");
}

/// A give-up keeps the wedge's answer and says so; it never makes the ontology
/// inconsistent.
#[test]
fn a_give_up_is_undetermined_never_inconsistent() {
    let _g = lock();
    let _ms = SetEnvGuard::set("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS", "0");
    for body in positives() {
        assert_eq!(
            classify_said(&body).0,
            Said::Consistent {
                trusted: true,
                undetermined: true
            },
            "{body}"
        );
    }
}

/// `=0` restores the old answer; `=report` runs the check but changes nothing.
#[test]
fn off_and_report_modes_leave_the_answer_alone() {
    let _g = lock();
    let old = Said::Consistent {
        trusted: true,
        undetermined: false,
    };
    for mode in ["0", "report"] {
        let _f = SetEnvGuard::set("RUSTDL_CLASSIFY_FAST_PATH_DATA_VERIFY", mode);
        for body in positives() {
            assert_eq!(classify_said(&body).0, old, "mode {mode}: {body}");
        }
    }
}
