use super::{PRECHECK_CUT, PrecheckCut, Started, budget, limit, second_try};
use crate::classify::{self, Classification, ClassificationStats};
use owl_dl_core::ontology::InternalOntology;
use std::cell::Cell;
use std::time::{Duration, Instant};

thread_local! {
    /// How many of the next runs of the routes are cut as if their time were up.
    static CUTS: Cell<u32> = const { Cell::new(0) };
    /// The first try's budget, as a cut run reports it.
    static OWN_MS: Cell<u64> = const { Cell::new(1) };
    pub(crate) static PERCENT: Cell<Option<u64>> = const { Cell::new(None) };
    /// How often the `ABox` saturation started.
    /// Whether the saturation of a second try counts as cut.
    pub(crate) static ABORT: Cell<bool> = const { Cell::new(false) };
    /// How many second tries began.
    pub(crate) static TRIES: Cell<u32> = const { Cell::new(0) };
    pub(crate) static ABOX_RUNS: Cell<u32> = const { Cell::new(0) };
}
/// So much that the second try has all the time it needs on any machine.
const PLENTY: u64 = 1_000_000_000_000;

pub(crate) fn cut_by_force() -> bool {
    let Some(left) = CUTS.get().checked_sub(1) else {
        return false;
    };
    CUTS.set(left);
    crate::mark_consistency_undetermined();
    crate::update_consistency_wedge_report(|r| {
        r.stalled = true;
        r.merge_churn_stops += 7;
    });
    PRECHECK_CUT.set(Some(PrecheckCut {
        own_ms: OWN_MS.get(),
        verified: false,
    }));
    true
}

fn read(src: &str) -> InternalOntology {
    use horned_owl::io::ofn::reader::read;
    use horned_owl::ontology::set::SetOntology;
    let (o, _): (SetOntology<horned_owl::model::RcStr>, _) = read(
        &mut src.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )
    .expect("parse");
    owl_dl_core::convert::convert_ontology(&o).expect("convert")
}

/// Inconsistent, and only the consistency wedge of the pre-check finds it.
fn clash() -> InternalOntology {
    read(include_str!("../../../../docs/family-mech4-ddmin-core.ofn"))
}

fn model() -> InternalOntology {
    read(
        "Prefix(:=<http://e/>) Ontology(
         SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B :D) SubClassOf(:C :D)
         SubClassOf(:E ObjectIntersectionOf(:B ObjectComplementOf(:B)))
         ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b))",
    )
}

fn a_second_ago() -> Instant {
    let second = Duration::from_secs(1);
    Instant::now()
        .checked_sub(second)
        .expect("the clock is older")
}

struct Given {
    cuts: u32,
    own_ms: u64,
    percent: u64,
}

const GIVEN: Given = Given {
    cuts: 1,
    own_ms: 1,
    percent: PLENTY,
};

/// Both classify drivers.
fn run(o: &InternalOntology, naive: bool, given: &Given) -> Classification {
    CUTS.set(given.cuts);
    OWN_MS.set(given.own_ms);
    PERCENT.set(Some(given.percent));
    let c = if naive {
        classify::classify_internal_with_timeout(o, None)
    } else {
        classify::classify_top_down_internal(o, None, None)
    };
    CUTS.set(0);
    PERCENT.set(None);
    assert!(PRECHECK_CUT.get().is_none(), "left for the next run");
    c.expect("classifies")
}

/// What a caller reads, without the clocks: the classes, the unsatisfiable ones, the
/// rows, and every signal.
fn answer(c: &Classification) -> String {
    let below = |a: &String| c.classes().iter().filter(|b| c.is_subclass(a, b)).count();
    let rows: Vec<usize> = c.classes().iter().map(below).collect();
    let stats = ClassificationStats {
        wedge_cost_histogram_ms: Default::default(),
        ..c.stats()
    };
    let stats = format!("{stats:#?}");
    let clock = |l: &&str| l.contains("wall_ms") || l.contains("_us: ");
    let stats: Vec<&str> = stats.lines().filter(|l| !clock(l)).collect();
    let empty = c.unsatisfiable_classes();
    format!("{:?} {rows:?} {empty:?} {}", c.classes(), stats.join("\n"))
}

const UNCUT: Given = Given { cuts: 0, ..GIVEN };

#[test]
fn a_second_try_invents_no_inconsistency() {
    let o = model();
    for naive in [false, true] {
        let uncut = run(&o, naive, &UNCUT);
        assert!(!uncut.stats().inconsistent && !uncut.stats().consistency_undetermined);
        let cut = run(&o, naive, &GIVEN);
        assert_same(&cut, &uncut, &format!("naive: {naive}"));
    }
}

/// Without the second try the clash stays unseen: the cases below rely on it.
#[test]
fn there_is_no_second_try_where_it_is_off_or_would_be_no_longer() {
    let o = clash();
    let off = Given {
        percent: 0,
        ..GIVEN
    };
    let no_longer = Given {
        own_ms: u64::MAX,
        ..GIVEN
    };
    for (why, given) in [("off", &off), ("no longer", &no_longer)] {
        let c = run(&o, false, given);
        assert!(!c.stats().inconsistent, "{why}");
        assert!(c.stats().consistency_undetermined, "{why}");
        assert!(c.stats().consistency_wedge_stalled, "{why}");
    }
    // The other driver finds the clash by itself, so here a consistent ontology.
    for given in [&off, &no_longer] {
        let c = run(&model(), true, given);
        assert!(c.stats().consistency_undetermined);
    }
}

/// The deadline of the whole run holds for the second try as well.
#[test]
fn a_second_try_ends_at_the_global_deadline() {
    let o = clash();
    let past = a_second_ago();
    let mut started = Started::now();
    started.at = past;
    PERCENT.set(Some(PLENTY));
    let cut = PrecheckCut {
        own_ms: 0,
        verified: false,
    };
    let found = |global_deadline| {
        second_try(&o, Some(cut), &started, global_deadline)
            .is_some_and(|late| late.stats().inconsistent)
    };
    assert!(!found(Some(past)));
    assert!(found(None));
    PERCENT.set(None);
}

#[test]
fn an_inconsistency_found_late_is_reported_as_one_found_early() {
    let o = clash();
    for naive in [false, true] {
        let early = run(&o, naive, &UNCUT);
        assert!(early.stats().inconsistent);
        let late = run(&o, naive, &GIVEN);
        assert!(late.stats().inconsistent, "naive: {naive}");
        assert_same(&late, &early, &format!("naive: {naive}"));
    }
}

/// A second try that is cut too changes nothing: the signals are the first one's.
#[test]
fn a_second_try_without_an_answer_leaves_the_first_ones_signals() {
    let twice = Given { cuts: 2, ..GIVEN };
    let off = Given {
        percent: 0,
        ..GIVEN
    };
    for o in [clash(), model()] {
        for naive in [false, true] {
            let c = run(&o, naive, &twice);
            let once = run(&o, naive, &off);
            assert_same(&c, &once, &format!("naive: {naive}"));
            assert!(c.stats().inconsistent || c.stats().consistency_undetermined);
        }
    }
}

#[test]
fn a_second_try_does_not_repeat_the_abox_saturation() {
    let o = model();
    ABOX_RUNS.set(0);
    run(&o, false, &UNCUT);
    assert_eq!(ABOX_RUNS.get(), 1);
    ABOX_RUNS.set(0);
    run(&o, false, &GIVEN);
    assert_eq!(ABOX_RUNS.get(), 0, "the forced cut comes before it");
}

#[test]
fn the_second_budget_is_a_share_of_the_time_taken() {
    let ms = Duration::from_millis;
    let budget = |own, taken, percent| budget(own, taken, percent, ms(12_000));
    assert_eq!(budget(3_000, ms(6_000), 50), None, "no more");
    assert_eq!(budget(3_000, ms(6_002), 50), Some(ms(3_001)));
    assert_eq!(budget(3_000, ms(20_000), 50), Some(ms(10_000)));
    assert_eq!(budget(3_000, ms(40_000), 50), Some(ms(12_000)), "the limit");
    assert_eq!(budget(12_000, ms(40_000), 50), None, "the limit, no more");
    assert_eq!(budget(3_000, ms(20_000), 0), None);
    assert_eq!(limit(), ms(12_000), "by default");
}

/// [`answer`] is the same, or panic with the lines that are not.
fn assert_same(a: &Classification, b: &Classification, what: &str) {
    let (a, b) = (answer(a), answer(b));
    let differ = |(a, b): &(&str, &str)| a != b;
    let lines: Vec<_> = a.lines().zip(b.lines()).filter(differ).collect();
    assert!(a == b, "{what}: {lines:#?}");
}

/// The ontology with these axioms.
fn with(axioms: &str) -> InternalOntology {
    read(&format!(
        "Prefix(:=<http://t/>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
         Ontology({axioms})"
    ))
}

/// At most `n` of two values, and `:i` has both. The wedge does not count them.
fn counted(n: u32) -> String {
    format!(
        "SubClassOf(:A ObjectSomeValuesFrom(:s :B))
         ClassAssertion(DataMaxCardinality({n} :p
             DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)) :i)
         DataPropertyAssertion(:p :i \"1\"^^xsd:integer)
         DataPropertyAssertion(:p :i \"2\"^^xsd:integer)"
    )
}

/// A value is 0 or 1, and `:B` forbids 0, and 1 if `both`. The wedge does not go through them.
fn by_cases(both: bool) -> String {
    let not = |n: u32| {
        format!(
            "SubClassOf(ObjectIntersectionOf(:B
                 DataSomeValuesFrom(:d DataOneOf(\"{n}\"^^xsd:integer))) owl:Nothing)"
        )
    };
    format!(
        "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) ClassAssertion(:A :a)
         SubClassOf(:B DataAllValuesFrom(:d
             DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer)))
         SubClassOf(:B DataSomeValuesFrom(:d rdfs:Literal)) {} {}",
        not(0),
        if both { not(1) } else { String::new() }
    )
}

/// The same in EL.
fn by_cases_el(both: bool) -> String {
    let x =
        |n: u32| format!("SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"{n}\"^^xsd:integer)) :X)");
    format!(
        "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) ClassAssertion(:A :a) DisjointClasses(:B :X)
         SubClassOf(:B DataSomeValuesFrom(:d
             DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))) {} {}",
        x(0),
        if both { x(1) } else { String::new() }
    )
}

/// Takes an ontology off the saturation's fast path.
const UNION: &str = "SubClassOf(:B8 ObjectUnionOf(:C8 :D8))";
/// Has the ontology classified without and with the clauses for it.
const TIERS: &str = "DisjointClasses(:P ObjectAllValuesFrom(:t :Q))";

/// What a wedge model does not show about data values is checked after a second try as after an
/// uncut pre-check, on the fast path and on the full one. Consistent ontologies first.
#[test]
fn data_values_are_checked_after_a_second_try_too() {
    // Whether the first list of axioms alone stays on the fast path.
    for (what, axioms, fast, inconsistent) in [
        ("count", counted(2), true, false),
        ("cases", by_cases(false), false, false),
        ("cases in EL", by_cases_el(false), true, false),
        ("count", counted(1), true, true),
        ("cases", by_cases(true), false, true),
        ("cases in EL", by_cases_el(true), true, true),
    ] {
        for more in ["", UNION] {
            let o = with(&format!("{axioms} {more}"));
            let fast = fast && more.is_empty();
            assert_eq!(classify::saturation_fast_path_admits(&o), fast);
            let uncut = run(&o, false, &UNCUT);
            assert_eq!(uncut.stats().inconsistent, inconsistent, "{what} {more}");
            assert!(!uncut.stats().consistency_undetermined, "{what} {more}");
            TRIES.set(0);
            let late = run(&o, false, &GIVEN);
            if (what, fast, inconsistent) == ("count", false, true) {
                // The full path counts by itself, and finds it without a second try.
                assert!(late.stats().inconsistent && TRIES.get() == 0);
            } else {
                assert_eq!(TRIES.get(), 1, "{what} {more}");
                assert_same(&late, &uncut, &format!("{what} {more}"));
            }
        }
    }
}

const RULE: &str = "DLSafeRule(Body(ClassAtom(:A Variable(<urn:swrl#x>)))
                               Head(ClassAtom(:Z Variable(<urn:swrl#x>))))";

/// The full path counts data values on the main tableau whatever the pre-check said. A model
/// from there proves consistency, whatever wedge a second try trusts afterwards.
#[test]
fn a_model_of_the_main_tableau_is_not_forgotten() {
    let o = with(&format!(
        "{UNION} ClassAssertion(DataMinCardinality(2 :p xsd:integer) :i)
         ClassAssertion(DataMaxCardinality(3 :p xsd:integer) :i)"
    ));
    let uncut = run(&o, false, &UNCUT);
    assert!(!uncut.stats().relies_on_trusted_consistency);
    assert_same(&run(&o, false, &GIVEN), &uncut, "retried");
}

/// The run beside the rules finds a model of the rest. Without a second try consistency is open
/// then, and with one it rests on the wedge.
#[test]
fn a_model_without_the_rules_proves_nothing_about_them() {
    let empty = "SubClassOf(:E :F) SubClassOf(:E ObjectComplementOf(:F)) ClassAssertion(:A :a)";
    let o = with(&format!("{empty} {UNION} {RULE}"));
    assert!(o.beside.is_some());
    let uncut = run(&o, false, &UNCUT);
    assert!(uncut.stats().relies_on_trusted_consistency);
    assert_same(&run(&o, false, &GIVEN), &uncut, "retried");
    let off = Given {
        percent: 0,
        ..GIVEN
    };
    assert!(run(&o, false, &off).stats().consistency_undetermined);
}

/// Here the run beside the rules verifies its model on the main tableau, which proves no more about
/// the rules. The chain makes it too large for the step that would verify the model with them.
#[test]
fn a_verified_model_without_the_rules_proves_nothing_about_them() {
    let chain: Vec<String> = (0..150)
        .map(|i| format!("ObjectPropertyAssertion(:z :k{i} :k{})", i + 1))
        .collect();
    let chain = chain.join(" ");
    let o = with(&format!(
        "SubClassOf(:E :F) SubClassOf(:E ObjectComplementOf(:F))
         SubClassOf(:C1 ObjectSomeValuesFrom(:r :C1))
         SubClassOf(ObjectSomeValuesFrom(:r :C1) :C4)
         SubClassOf(:C4 ObjectAllValuesFrom(ObjectInverseOf(:s) :C0))
         ClassAssertion(:C1 :i1) ObjectPropertyAssertion(:t :i1 :i0)
         DLSafeRule(Body(ClassAtom(:C1 Variable(<urn:swrl#x>))
                         ObjectPropertyAtom(:t Variable(<urn:swrl#x>) Variable(<urn:swrl#y>)))
                    Head(ClassAtom(:Q Variable(<urn:swrl#y>)))){chain}"
    ));
    let uncut = run(&o, false, &UNCUT);
    assert!(uncut.stats().relies_on_trusted_consistency);
    assert_same(&run(&o, false, &GIVEN), &uncut, "retried");
}

/// The same where the pre-check is the only part that knows the rules.
#[test]
fn data_values_are_checked_beside_rules_too() {
    for (axioms, inconsistent) in [
        (counted(2), false),
        (by_cases(false), false),
        (by_cases_el(false), false),
        (counted(1), true),
        (by_cases(true), true),
        (by_cases_el(true), true),
    ] {
        for more in ["", UNION] {
            let o = with(&format!("{axioms} {more} {RULE}"));
            assert!(o.beside.is_some());
            let uncut = run(&o, false, &UNCUT);
            assert_eq!(uncut.stats().inconsistent, inconsistent, "{axioms}");
            TRIES.set(0);
            let late = run(&o, false, &GIVEN);
            assert!(late.stats().inconsistent == inconsistent, "{axioms} {more}");
            if TRIES.get() == 1 {
                assert_same(&late, &uncut, &format!("{axioms} {more}"));
            }
        }
    }
}

/// A closure that is not complete proves nothing: `model` alone would pass for decided.
#[test]
fn a_second_try_whose_saturation_was_cut_has_no_answer() {
    let off = Given {
        percent: 0,
        ..GIVEN
    };
    for o in [clash(), model()] {
        ABORT.set(true);
        let c = run(&o, false, &GIVEN);
        ABORT.set(false);
        assert!(answer(&c) == answer(&run(&o, false, &off)));
        assert!(c.stats().consistency_undetermined);
    }
}

/// How many second tries `f` begins when the next `cuts` runs of the pre-check are cut.
fn tries<T>(cuts: u32, f: impl FnOnce() -> T) -> (u32, T) {
    CUTS.set(cuts);
    OWN_MS.set(0);
    PERCENT.set(Some(PLENTY));
    TRIES.set(0);
    let r = f();
    CUTS.set(0);
    PERCENT.set(None);
    (TRIES.get(), r)
}

/// Both tiers are cut, and one second try settles it, after the last of them.
#[test]
fn two_tiers_have_one_second_try() {
    for (axioms, inconsistent) in [(by_cases(false), false), (by_cases(true), true)] {
        let o = with(&format!("{axioms} {UNION} {TIERS}"));
        assert!(crate::complex_disjoint::tiers(&o).is_some());
        let classify = || classify::classify_top_down_internal(&o, None, None).expect("classifies");
        let (none, uncut) = tries(0, classify);
        let (one, late) = tries(2, classify);
        assert_eq!((none, one), (0, 1));
        assert_eq!(late.stats().inconsistent, inconsistent);
        assert_same(&late, &uncut, &axioms);
        // Only the first tier cut: the second one settles it.
        let (again, first) = tries(1, classify);
        assert_eq!(again, 0);
        assert_same(&first, &uncut, &axioms);
    }
}

/// Where the pairs of both tiers are cut, the rows are the first tier's. What the second try on
/// the other one's clauses says about consistency holds for them too.
#[test]
fn a_second_try_counts_for_the_first_tiers_rows() {
    let o = with(&format!("{} {UNION} {TIERS}", by_cases(false)));
    let soon = Some(Duration::from_nanos(1));
    let classify = || classify::classify_top_down_internal(&o, soon, None).expect("classifies");
    let (_, uncut) = tries(0, classify);
    assert!(uncut.stats().complex_disjoint_unverified > 0);
    assert!(!uncut.stats().consistency_undetermined);
    let (one, late) = tries(2, classify);
    assert_eq!(one, 1);
    assert!(!late.stats().consistency_undetermined);
    assert!(late.stats().relies_on_trusted_consistency);
}

/// The time of a run that came before counts for the share too, as `classify` on a reduced ontology
/// does for the one on the whole.
#[test]
fn the_share_is_of_the_time_since_the_command_began() {
    let src = "Prefix(:=<http://t/>) Ontology(SubClassOf(:A :B) ClassAssertion(:A :a))";
    let (o, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = horned_owl::io::ofn::reader::read(
        &mut src.as_bytes(),
        horned_owl::io::ParserConfiguration::default(),
    )
    .expect("parse");
    let long_ago = Instant::now()
        .checked_sub(Duration::from_secs(100))
        .expect("the clock is older");
    for (began, second) in [(Instant::now(), 0), (long_ago, 1)] {
        CUTS.set(1);
        // More than any run takes, and less than since `long_ago`.
        OWN_MS.set(99_000);
        PERCENT.set(Some(100));
        TRIES.set(0);
        let c = classify::classify_source(&o, None, None, began).expect("classifies");
        CUTS.set(0);
        PERCENT.set(None);
        assert_eq!(TRIES.get(), second);
        assert_eq!(c.stats().consistency_undetermined, second == 0);
    }
}

/// `realize` tries again once too, after the instance probes of its last tier, and then reports
/// what it does where the pre-check is not cut.
#[test]
fn realize_has_one_second_try() {
    // Here the consistency probe finds a model, which does not go through the cases of `:d`.
    let probed = "DataPropertyRange(:d DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))
        SubClassOf(:C DataAllValuesFrom(:d DataComplementOf(DataOneOf(\"1\"^^xsd:integer))))
        ClassAssertion(DataMinCardinality(2 :d
            DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)) :a)";
    // Here there are no cases, so that model is a proof, whatever wedge the second try trusts.
    let counted = "ClassAssertion(DataMinCardinality(2 :p xsd:integer) :i)
        ClassAssertion(DataMaxCardinality(3 :p xsd:integer) :i)";
    for tiers in ["", TIERS] {
        let cuts = if tiers.is_empty() { 1 } else { 2 };
        for (axioms, inconsistent) in [
            (by_cases(false), false),
            (probed.to_owned(), false),
            (counted.to_owned(), false),
            (by_cases(true), true),
        ] {
            let o = with(&format!("{axioms} {UNION} {tiers}"));
            let realize = || crate::realize_internal(&o);
            let (none, uncut) = tries(0, realize);
            let (one, late) = tries(cuts, realize);
            // Also where that is cut too: it comes after the last tier.
            assert_eq!(tries(cuts + 1, realize).0, 1, "{axioms} {tiers}");
            assert_eq!((none, one), (0, 1), "{axioms} {tiers}");
            assert_eq!(late.is_err(), inconsistent, "{axioms} {tiers}");
            assert_eq!(
                format!("{:?}", late.map(|r| r.relies_on_trusted_consistency())),
                format!("{:?}", uncut.map(|r| r.relies_on_trusted_consistency())),
            );
        }
    }
}
