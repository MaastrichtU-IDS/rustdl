//! #344 — `consistent` trusted the hypertableau wedge's `Sat`, and the wedge does no
//! data-value counting: `a : P`, `P ⊑ ≤1 p.DataOneOf(1 2)`, `p(a,1)`, `p(a,2)` was
//! reported consistent. When the ontology has a `≥n`/`≤n` over a data range anywhere,
//! a wedge `Sat` is now verified on the main tableau, whose `concrete_domain_clash`
//! counts (`RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY`, default ON), bounded by its own
//! budget; a give-up keeps the wedge's `consistent`. Classify's consistency probe
//! does the same.
//!
//! ORACLE: `HermiT` 1.4.5 agrees on every verdict below except the pinned misses.
//! No `xsd:date` case: `HermiT` does not decide those.
//!
//! Every test locks the env mutex, since one test sets the flag.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    classify_top_down_with_timeout, is_consistent_with_stats, is_consistent_with_timeout,
};
use std::io::Cursor;
use std::time::Duration;

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets an env var for one test and restores it on drop (the `adaptive_budget.rs`
/// pattern); callers hold [`lock`].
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

fn onto(body: &str) -> SetOntology<RcStr> {
    let ofn = format!(
        "Prefix(:=<http://ex.org/>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/o>\n\
         Declaration(Class(:P)) Declaration(Class(:Q))\n\
         Declaration(DataProperty(:p)) Declaration(DataProperty(:q))\n\
         Declaration(ObjectProperty(:r))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n{body}\n)\n"
    );
    let mut reader = Cursor::new(ofn);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

/// Consistency through the unbounded and the bounded API, asserted to agree, with
/// the unbounded verdict decided rather than a give-up.
fn consistent(body: &str) -> bool {
    let o = onto(body);
    let (verdict, stats) = is_consistent_with_stats(&o).expect("consistent");
    assert!(!stats.incomplete, "a give-up, not a verdict: {body}");
    assert_eq!(
        is_consistent_with_timeout(&o, Duration::from_secs(60)).expect("bounded"),
        Some(verdict),
        "bounded and unbounded disagree on: {body}"
    );
    verdict
}

const LIMIT: &str = "DataMaxCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))";
const TWO_VALUES: &str = "DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
                          DataPropertyAssertion(:p :a \"2\"^^xsd:integer)";

/// The issue's reproducer, and the routes by which the limit reaches `a`.
#[test]
fn two_values_against_a_one_value_limit_are_inconsistent() {
    let _g = lock();
    for typing in [
        "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)",
        "SubClassOf(:P {LIMIT}) SubClassOf(:Q :P) ClassAssertion(:Q :a)",
        "SubClassOf(:P {LIMIT}) ObjectPropertyDomain(:r :P) ObjectPropertyAssertion(:r :a :b)",
        "SubClassOf(:P {LIMIT}) EquivalentClasses(:P ObjectSomeValuesFrom(:r :Q))\n\
         ClassAssertion(:Q :b) ObjectPropertyAssertion(:r :a :b)",
        "ClassAssertion({LIMIT} :a)",
        "ObjectPropertyDomain(:r {LIMIT}) ObjectPropertyAssertion(:r :a :b)",
        "SubClassOf(ObjectSomeValuesFrom(:r :Q) {LIMIT})\n\
         ClassAssertion(:Q :b) ObjectPropertyAssertion(:r :a :b)",
    ] {
        let body = format!("{}\n{TWO_VALUES}", typing.replace("{LIMIT}", LIMIT));
        assert!(!consistent(&body), "{typing}");
    }
}

/// Other forms of the limit and of the values.
#[test]
fn other_counting_shapes_are_inconsistent() {
    let _g = lock();
    for body in [
        // Exact, and ≤2 with three values.
        format!(
            "SubClassOf(:P DataExactCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)))\n\
             ClassAssertion(:P :a)\n{TWO_VALUES}"
        ),
        "SubClassOf(:P DataMaxCardinality(2 :p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer \"3\"^^xsd:integer)))\n\
         ClassAssertion(:P :a) DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
         DataPropertyAssertion(:p :a \"2\"^^xsd:integer) DataPropertyAssertion(:p :a \"3\"^^xsd:integer)"
            .to_string(),
        // Values as DataHasValue class assertions, and split across SameIndividual.
        format!(
            "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n\
             ClassAssertion(DataHasValue(:p \"1\"^^xsd:integer) :a)\n\
             ClassAssertion(DataHasValue(:p \"2\"^^xsd:integer) :a)"
        ),
        format!(
            "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a) SameIndividual(:a :b)\n\
             DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
             DataPropertyAssertion(:p :b \"2\"^^xsd:integer)"
        ),
        // A demand of two in [0,10] and a limit of two integers, plus a third value.
        "SubClassOf(:P DataMinCardinality(2 :p DatatypeRestriction(xsd:integer \
         xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"10\"^^xsd:integer)))\n\
         SubClassOf(:Q DataMaxCardinality(2 :p xsd:integer))\n\
         ClassAssertion(:P :a) ClassAssertion(:Q :a)\n\
         DataPropertyAssertion(:p :a \"50\"^^xsd:integer)"
            .to_string(),
        // Booleans: two values exist; three cannot.
        "SubClassOf(:P DataMaxCardinality(1 :p xsd:boolean)) ClassAssertion(:P :a)\n\
         DataPropertyAssertion(:p :a \"true\"^^xsd:boolean)\n\
         DataPropertyAssertion(:p :a \"false\"^^xsd:boolean)"
            .to_string(),
        "SubClassOf(:P DataMinCardinality(3 :p xsd:boolean)) ClassAssertion(:P :a)".to_string(),
        // A demand against a range enumeration; a class made unsatisfiable by counting.
        "SubClassOf(:P DataMinCardinality(3 :p xsd:integer))\n\
         DataPropertyRange(:p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))\n\
         ClassAssertion(:P :a)"
            .to_string(),
        format!(
            "SubClassOf(:P {LIMIT}) SubClassOf(:P DataHasValue(:p \"1\"^^xsd:integer))\n\
             SubClassOf(:P DataHasValue(:p \"2\"^^xsd:integer)) ClassAssertion(:P :a)"
        ),
        // Strings, with an inferred type.
        "SubClassOf(:P DataMaxCardinality(1 :p xsd:string))\n\
         ObjectPropertyDomain(:r :P) ObjectPropertyAssertion(:r :a :b)\n\
         DataPropertyAssertion(:p :a \"x\"^^xsd:string) DataPropertyAssertion(:p :a \"y\"^^xsd:string)"
            .to_string(),
    ] {
        assert!(!consistent(&body), "{body}");
    }
}

/// Negative controls: the values fit, are on another property, or the individual
/// is not under the limit; a limit on a sub-property does not count its super's
/// values; `"1"` and `"01"` are one value.
#[test]
fn values_the_limit_does_not_count_are_consistent() {
    let _g = lock();
    for body in [
        format!(
            "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n\
             DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
             DataPropertyAssertion(:p :a \"7\"^^xsd:integer)"
        ),
        format!(
            "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n\
             DataPropertyAssertion(:q :a \"1\"^^xsd:integer)\n\
             DataPropertyAssertion(:q :a \"2\"^^xsd:integer)"
        ),
        format!("SubClassOf(:P {LIMIT}) ClassAssertion(:Q :a)\n{TWO_VALUES}"),
        "SubClassOf(:P DataMaxCardinality(1 :q DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)))\n\
         SubDataPropertyOf(:q :p) ClassAssertion(:P :a)\n\
         DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
         DataPropertyAssertion(:p :a \"2\"^^xsd:integer)"
            .to_string(),
        format!(
            "SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n\
             DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
             DataPropertyAssertion(:p :a \"01\"^^xsd:integer)"
        ),
    ] {
        assert!(consistent(&body), "{body}");
        // #392: the main tableau verified the wedge's `Sat`, so it is not trusted. #918:
        // unless data values may need reasoning by cases, which it does not do.
        let (_, stats) = is_consistent_with_stats(&onto(&body)).expect("consistent");
        assert_eq!(
            stats.relies_on_trusted_consistency, stats.data_case_split_risk,
            "a verified Sat is not trusted: {body}"
        );
    }
}

/// `=0` restores the trusted wedge `Sat`, so the reproducer reads consistent,
/// reported as resting on that trust (#392).
#[test]
fn the_flag_reverts() {
    let _g = lock();
    let body = format!("SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n{TWO_VALUES}");
    let (reverted, stats) = {
        let _env = SetEnvGuard::set("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY", "0");
        is_consistent_with_stats(&onto(&body)).expect("consistent")
    };
    assert!(reverted, "=0 must restore the trusted wedge Sat");
    assert!(stats.relies_on_trusted_consistency, "{stats:?}");
    assert!(!consistent(&body));
}

/// A verification that gives up keeps the wedge's answer in its sound direction
/// and reports it as a give-up (#363 A2): with a zero budget the reproducer reads
/// consistent with `incomplete` set, and the bounded API answers `None` (no
/// verdict). Before A2 this test pinned `incomplete == false` and `Some(true)`.
#[test]
fn a_verification_give_up_is_reported_as_incomplete() {
    let _g = lock();
    let body = format!("SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n{TWO_VALUES}");
    let o = onto(&body);
    let (verdict, stats, bounded) = {
        let _env = SetEnvGuard::set("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS", "0");
        let (verdict, stats) = is_consistent_with_stats(&o).expect("consistent");
        let bounded = is_consistent_with_timeout(&o, Duration::from_secs(60)).expect("bounded");
        (verdict, stats, bounded)
    };
    assert!(
        verdict,
        "a give-up keeps `consistent` (the sound direction)"
    );
    assert!(stats.incomplete, "a give-up must be reported as incomplete");
    assert!(
        !stats.relies_on_trusted_consistency,
        "a give-up is `incomplete`, not trust"
    );
    assert_eq!(bounded, None, "a give-up is no verdict on the bounded path");
}

/// Classify agrees: the reproducer is inconsistent there too.
#[test]
fn classify_reports_the_inconsistency() {
    let _g = lock();
    let body = format!("SubClassOf(:P {LIMIT}) ClassAssertion(:P :a)\n{TWO_VALUES}");
    let stats = classify_top_down_with_timeout(&onto(&body), Duration::from_secs(10))
        .expect("classify")
        .stats();
    assert!(
        stats.inconsistent,
        "classify must report the KB inconsistent"
    );
    // #429: the pre-check trusted the wedge's (non-counting) `Sat` here, and the
    // probe's main tableau then found the clash. Trust is never reported beside
    // an inconsistency.
    assert!(
        !stats.relies_on_trusted_consistency,
        "an inconsistent classification never relies on a trusted Sat"
    );
}

/// #429: on a counting ontology the pre-check trusts the wedge's (non-counting)
/// `Sat`, and the consistency probe is admitted for counting, skips its wedge
/// layer and asks the main tableau, whose model clears the trust. Two values demanded of
/// a datatype that has them: consistent, and verified (no `data_case_split_risk`, #918).
#[test]
fn classify_clears_the_trust_when_the_main_tableau_finds_a_model() {
    let _g = lock();
    let body = "SubClassOf(:P DataMinCardinality(2 :p xsd:integer)) ClassAssertion(:P :a)\n\
                SubClassOf(:P ObjectUnionOf(:Q :R))";
    let stats = classify_top_down_with_timeout(&onto(body), Duration::from_secs(10))
        .expect("classify")
        .stats();
    assert!(!stats.inconsistent && !stats.data_case_split_risk);
    assert!(
        stats.consistency_probe_admitted,
        "the counting probe must run for this to test the clear"
    );
    assert!(
        !stats.relies_on_trusted_consistency,
        "a main-tableau model verified consistency: {stats:?}"
    );
}

/// KNOWN MISSES, sound: the main tableau does not count these either. `HermiT` says
/// inconsistent on each. FLIP when handled.
/// - a decimal, double or dateTime enumeration limit against asserted values (only
///   the integer range and enumeration buckets are counted together, #334).
///
/// The unqualified `≥n` against a range enumeration was the fourth, and is handled
/// since #645 (see `an_unqualified_count_against_a_range_enumeration_is_inconsistent`).
#[test]
fn shapes_the_tableau_does_not_count_are_known_misses() {
    let _g = lock();
    let enumeration = |dt: &str, v1: &str, v2: &str| {
        format!(
            "SubClassOf(:P DataMaxCardinality(1 :p DataOneOf(\"{v1}\"^^xsd:{dt} \"{v2}\"^^xsd:{dt})))\n\
             ClassAssertion(:P :a)\n\
             DataPropertyAssertion(:p :a \"{v1}\"^^xsd:{dt})\n\
             DataPropertyAssertion(:p :a \"{v2}\"^^xsd:{dt})"
        )
    };
    for body in [
        enumeration("decimal", "1.5", "2.5"),
        enumeration("double", "1.5", "2.5"),
        enumeration("dateTime", "2020-01-01T00:00:00", "2021-01-01T00:00:00"),
    ] {
        assert!(consistent(&body), "{body}");
    }
}

/// #645: an unqualified `≥3 p` against the range `{1, 2}` is inconsistent (`HermiT`).
/// The main tableau counts the unqualified demand against the range filter. This was
/// the fourth case of `shapes_the_tableau_does_not_count_are_known_misses`.
#[test]
fn an_unqualified_count_against_a_range_enumeration_is_inconsistent() {
    let _g = lock();
    assert!(!consistent(
        "SubClassOf(:P DataMinCardinality(3 :p))\n\
         DataPropertyRange(:p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))\n\
         ClassAssertion(:P :a)"
    ));
}

/// The tableau can bail out at its search-depth limit before the verification
/// budget ends; that is a give-up too: it keeps `consistent`, is not an error, and
/// (#363 A2) is reported as incomplete. Before A2 this pinned `incomplete == false`. Here
/// `a : C0` walks 257 nested `C_i ⊑ C_{i+1} ⊔ X_i` choices, each `X_i` contradicting
/// `C0`, past the depth limit; the counting constraint is unrelated. `HermiT`:
/// consistent.
#[test]
fn a_depth_bail_out_is_reported_as_incomplete() {
    use std::fmt::Write as _;
    let _g = lock();
    let mut body = String::new();
    for i in 0..257 {
        writeln!(
            body,
            "SubClassOf(:C{i} ObjectUnionOf(:C{j} :X{i})) SubClassOf(:X{i} ObjectComplementOf(:C0))",
            j = i + 1
        )
        .unwrap();
    }
    write!(
        body,
        "SubClassOf(:Q {LIMIT}) ClassAssertion(:C0 :a)\n\
         DataPropertyAssertion(:p :a \"1\"^^xsd:integer)"
    )
    .unwrap();
    let o = onto(&body);
    let (verdict, stats) = is_consistent_with_stats(&o).expect("consistent");
    assert!(verdict, "a depth bail-out keeps `consistent`");
    assert!(
        stats.incomplete,
        "a depth bail-out must be reported as incomplete"
    );
    assert_eq!(
        is_consistent_with_timeout(&o, Duration::from_secs(60)).expect("bounded"),
        None,
        "a depth bail-out is no verdict on the bounded path"
    );
}

/// Scope of the gate: an unqualified data cardinality (no data range to count) does
/// not turn it on, and the budget defaults to 1000 ms.
#[test]
fn the_gate_needs_a_counted_data_range() {
    let _g = lock();
    assert_eq!(owl_dl_reasoner::consistency_data_counting_verify_ms(), 1000);
    assert!(!consistent(
        "SubClassOf(:P DataMaxCardinality(1 :p)) ClassAssertion(:P :a)\n\
         DataPropertyAssertion(:p :a \"1\"^^xsd:integer)\n\
         DataPropertyAssertion(:p :a \"2\"^^xsd:integer)"
    ));
}
