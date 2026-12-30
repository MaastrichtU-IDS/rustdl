//! #918: the time for checking a trusted `consistent` on the main tableau where a data range
//! may need reasoning by cases ([`crate::WedgeDataCheck::Cases`]).
//!
//! It is [`crate::consistency_data_counting_verify_ms`] for one question of the caller, not
//! for one check: `justify` asks about many subsets of an ontology, `classify` about the
//! ontology with its rules and without them, `consistent` about two tiers. Only a check that
//! gives up uses it. Once it is used up, the check gives up without starting. The trusted
//! answer then stays with its signals; for a search it is no answer ([`gives_up`]).

use crate::ReasonError;
use std::cell::Cell;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Question {
    /// One consistency decision or classification.
    Run,
    /// A search that asks about many ontologies; what runs inside it shares its limit.
    Search,
}

#[derive(Debug, Clone, Copy)]
struct State {
    question: Question,
    /// What is left of the limit.
    left: Duration,
    /// Checks that gave up, also without starting.
    gave_up: u32,
    /// Those since the search last got on ([`progress`]).
    fruitless: u32,
    /// Some check found an inconsistency.
    refuted: bool,
}

thread_local! {
    /// The question being answered on this thread.
    static OPEN: Cell<Option<State>> = const { Cell::new(None) };
}

fn full() -> Duration {
    Duration::from_millis(crate::consistency_data_counting_verify_ms())
}

/// Ends the question on drop, also on an error or a panic.
pub(crate) struct Limit {
    /// The question belongs to a search, which goes on.
    shared: bool,
    outer: Option<State>,
}

impl Drop for Limit {
    fn drop(&mut self) {
        if !self.shared {
            OPEN.set(self.outer);
        }
    }
}

fn open(question: Question) -> Limit {
    if matches!(OPEN.get(), Some(s) if s.question == Question::Search) {
        return Limit {
            shared: true,
            outer: None,
        };
    }
    replace(question, full())
}

fn replace(question: Question, left: Duration) -> Limit {
    let state = State {
        question,
        left,
        gave_up: 0,
        fruitless: 0,
        refuted: false,
    };
    Limit {
        shared: false,
        outer: OPEN.replace(Some(state)),
    }
}

pub(crate) fn run() -> Limit {
    open(Question::Run)
}

pub(crate) fn search() -> Limit {
    open(Question::Search)
}

/// Until the guard is dropped the check does not run: a stronger ontology just passed it.
pub(crate) fn passed() -> Limit {
    replace(Question::Search, Duration::ZERO)
}

/// Hold the guard around a parallel loop: no question is open here. A rayon worker that waits
/// for its loop can run any other job of the pool on the same stack (#792), and a `justify`
/// or a classification that starts there is not part of this question.
pub(crate) fn aside() -> Limit {
    Limit {
        shared: false,
        outer: OPEN.take(),
    }
}

/// Run `check` in what is left, and not past `cap`; `Ok(None)` when nothing is left. A check
/// that decides leaves the limit as it is, so the quick ones of a long search do not use up
/// the time of the later ones.
pub(crate) fn within(
    cap: Option<Instant>,
    check: impl FnOnce(Instant) -> Result<Option<bool>, ReasonError>,
) -> Result<Option<bool>, ReasonError> {
    #[cfg(test)]
    tests::asked();
    let left = OPEN.get().map_or_else(full, |s| s.left);
    let started = Instant::now();
    let own = started + left;
    let run = || {
        if left.is_zero() {
            return Ok(None);
        }
        #[cfg(test)]
        if tests::count() {
            return Ok(None);
        }
        check(cap.map_or(own, |c| c.min(own)))
    };
    let verdict = run();
    if let Some(mut s) = OPEN.get() {
        if let Ok(Some(consistent)) = verdict {
            s.refuted |= !consistent;
        } else {
            let elapsed = started.elapsed();
            #[cfg(test)]
            let elapsed = elapsed + tests::cost();
            s.left = left.saturating_sub(elapsed);
            s.gave_up += 1;
            s.fruitless += 1;
        }
        OPEN.set(Some(s));
    }
    verdict
}

/// Run `f`, a part of the open question, and report whether a check in it gave up: a
/// "consistent" of `f` is then undecided.
pub(crate) fn gives_up<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let count = || OPEN.get().map_or(0, |s| s.gave_up);
    let before = count();
    let r = f();
    (r, count() != before)
}

/// Whether some check of the open question gave up.
pub(crate) fn gave_up() -> bool {
    OPEN.get().is_some_and(|s| s.gave_up > 0)
}

/// Whether some check of the open question found an inconsistency.
pub(crate) fn refuted() -> bool {
    OPEN.get().is_some_and(|s| s.refuted)
}

/// The search had an "entailed" or a repair, so it gets on without the checks that gave up.
pub(crate) fn progress() {
    if let Some(mut s) = OPEN.get() {
        s.fruitless = 0;
        OPEN.set(Some(s));
    }
}

/// Whether the search should end with what it has: this many subsets in a row stayed undecided.
/// `QuickXplain` over `n` axioms can need a few times log2 `n` of them for its next step.
const FRUITLESS_MAX: u32 = 64;

pub(crate) fn stuck() -> bool {
    #[cfg(not(test))]
    let max = FRUITLESS_MAX;
    #[cfg(test)]
    let max = tests::fruitless_max();
    OPEN.get().is_some_and(|s| s.fruitless >= max)
}

#[cfg(test)]
mod tests {
    use super::{Duration, FRUITLESS_MAX, Instant, passed, run, search, within};
    use crate::justify::{
        Entailment, GiveUps, JustifyOutcome, PreparedJustifier, Verdict, entails_reporting,
        find_all_justifications_reporting, find_one_justification_reporting, ontology_from,
        quickxplain,
    };
    use crate::laconic::find_laconic_justification_reporting;
    use crate::repair::{Repairs, find_repairs_prepared};
    use crate::{QueryStats, classify, diagnose, is_consistent_with_stats};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::cell::Cell;
    use std::fmt::Write as _;

    thread_local! {
        /// Checks wanted and checks run on this thread.
        static ASKED: Cell<u32> = const { Cell::new(0) };
        static RAN: Cell<usize> = const { Cell::new(0) };
        /// How many of them may decide; the later ones give up.
        static DECIDE: Cell<usize> = const { Cell::new(usize::MAX) };
        /// What each takes besides its time.
        static COST: Cell<Duration> = const { Cell::new(Duration::ZERO) };
        /// [`FRUITLESS_MAX`], which small examples do not reach.
        static MAX: Cell<u32> = const { Cell::new(FRUITLESS_MAX) };
    }

    pub(super) fn fruitless_max() -> u32 {
        MAX.get()
    }

    pub(super) fn asked() {
        ASKED.set(ASKED.get() + 1);
    }

    /// Whether the check that starts now is to give up.
    pub(super) fn count() -> bool {
        RAN.set(RAN.get() + 1);
        RAN.get() > DECIDE.get()
    }

    pub(super) fn cost() -> Duration {
        COST.get()
    }

    /// How many checks `f` runs when each takes `cost` ms and all after the first `decide`
    /// give up.
    fn checks<T>(decide: usize, cost: u64, f: impl FnOnce() -> T) -> (usize, T) {
        ASKED.set(0);
        RAN.set(0);
        DECIDE.set(decide);
        COST.set(Duration::from_millis(cost));
        let r = f();
        DECIDE.set(usize::MAX);
        COST.set(Duration::ZERO);
        (RAN.get(), r)
    }

    const ALL: usize = usize::MAX;

    fn onto(body: &str) -> SetOntology<RcStr> {
        let text = format!(
            "Prefix(:=<http://e/>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
             Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>) Ontology(<http://e/o> {body})"
        );
        let mut text = std::io::Cursor::new(text);
        horned_owl::io::ofn::reader::read(&mut text, ParserConfiguration::default())
            .expect("parse")
            .0
    }

    /// Inconsistent only by reasoning over the values of `:d`, with `n` axioms beside it.
    fn issue(n: usize) -> String {
        let mut more = String::new();
        for i in 0..n {
            let _ = write!(more, " ClassAssertion(:A{i} :a{i})");
        }
        format!(
            "SubClassOf(:C DataAllValuesFrom(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer)))
             SubClassOf(:U DataSomeValuesFrom(:d DataOneOf(\"3\"^^xsd:integer)))
             SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality(2 :d)) :U)
             ClassAssertion(:C :c) DataPropertyAssertion(:d :c \"1\"^^xsd:integer){more}"
        )
    }

    fn one(o: &SetOntology<RcStr>, q: &Entailment) -> JustifyOutcome<RcStr> {
        find_one_justification_reporting(o, q).expect("justify")
    }

    fn all(o: &SetOntology<RcStr>) -> JustifyOutcome<RcStr> {
        find_all_justifications_reporting(o, &Entailment::Inconsistent, 5).expect("justify --all")
    }

    fn laconic(o: &SetOntology<RcStr>) -> JustifyOutcome<RcStr> {
        find_laconic_justification_reporting(o, &Entailment::Inconsistent).expect("laconic")
    }

    fn repair(o: &SetOntology<RcStr>) -> Repairs<RcStr> {
        let prepared = PreparedJustifier::prepare(o);
        find_repairs_prepared(&prepared, &Entailment::Inconsistent, 9).expect("repair")
    }

    /// However many checks a search needs and however long they take, those that decide use
    /// nothing of the limit.
    #[test]
    fn a_check_that_decides_costs_nothing() {
        let o = onto(&issue(12));
        let (ran, j) = checks(ALL, 900, || one(&o, &Entailment::Inconsistent));
        assert!(ran > 5, "{ran}");
        assert_eq!(j.justifications[0].axioms.len(), 4);
        assert!(!j.incomplete);
        let (ran, j) = checks(ALL, 900, || all(&o));
        assert!(ran > 5, "{ran}");
        assert_eq!(j.justifications.len(), 1);
        assert_eq!(j.justifications[0].axioms.len(), 4);
        assert!(!j.incomplete);
        let (_, j) = checks(ALL, 900, || laconic(&o));
        assert!(!j.incomplete && j.justifications[0].axioms.len() == 4);
        let (_, r) = checks(ALL, 900, || repair(&o));
        assert!(!r.incomplete && r.repairs.len() == 4 && r.unverified_gave_up == 0);
    }

    /// After a give-up that uses the limit up no check starts, and what is not known is said.
    #[test]
    fn a_search_says_that_the_limit_is_used_up() {
        let o = onto(&issue(12));
        // The whole ontology is found inconsistent, and nothing after that.
        for search in [
            |o: &_| one(o, &Entailment::Inconsistent),
            |o: &_| all(o),
            |o: &_| laconic(o),
        ] {
            let (ran, j) = checks(1, 1000, || search(&o));
            assert_eq!(ran, 2);
            assert_eq!(j.status, Verdict::Entailed);
            assert!(j.incomplete && j.data_values_undecided);
            let (axioms, minimal) = (&j.justifications[0].axioms, &j.justifications[0]);
            assert!(axioms.len() > 4 && !minimal.minimal_guaranteed);
            let kept = ontology_from(&[], axioms);
            assert!(!is_consistent_with_stats(&kept).expect("consistent").0);
        }
        // Only the checks of the weakened axioms give up.
        let (ran, _) = checks(ALL, 0, || one(&o, &Entailment::Inconsistent));
        let (_, j) = checks(ran, 1000, || laconic(&o));
        assert!(j.incomplete && j.data_values_undecided);
        assert_eq!(j.justifications[0].axioms.len(), 4);
        // Removing one of the 13 other axioms is no repair, and none is reported. (Without
        // some of the four no check is needed.)
        let (ran, r) = checks(1, 1000, || repair(&o));
        assert_eq!(ran, 2);
        assert!(r.entailed && r.incomplete && !r.complete && r.data_values_undecided);
        assert!(r.unverified_gave_up >= 13, "{}", r.unverified_gave_up);
        let four = &one(&o, &Entailment::Inconsistent).justifications[0].axioms;
        assert!(r.repairs.iter().all(|x| four.contains(&x.remove[0])));
    }

    #[test]
    fn a_whole_ontology_left_open_is_unknown() {
        let o = onto(&issue(12));
        let q = Entailment::Inconsistent;
        let (ran, is) = checks(0, 1000, || entails_reporting(&o, &q).expect("oracle"));
        assert_eq!((ran, is), (1, Verdict::Unknown));
        for search in [|o: &_| one(o, &Entailment::Inconsistent), |o: &_| all(o)] {
            let (ran, j) = checks(0, 1000, || search(&o));
            assert_eq!((ran, j.status), (1, Verdict::Unknown));
            assert!(j.incomplete && j.data_values_undecided && j.justifications.is_empty());
        }
        let (_, r) = checks(0, 1000, || repair(&o));
        assert!(!r.entailed && r.incomplete && r.data_values_undecided);
        // A class query holds if the ontology is inconsistent.
        let q = Entailment::SubClassOf {
            sub: "http://e/A1".into(),
            sup: "http://e/A2".into(),
        };
        let (_, j) = checks(0, 1000, || one(&o, &q));
        assert_eq!(j.status, Verdict::Unknown);
        let (_, j) = checks(ALL, 0, || one(&o, &q));
        assert_eq!(j.status, Verdict::Entailed);
    }

    /// With a rule a "no" of a class query needs a check of the subset, which has the same limit.
    #[test]
    fn a_class_query_beside_a_rule_shares_the_limit() {
        let rule = "DLSafeRule(Body(ClassAtom(:A1 Variable(<urn:swrl#x>)))
            Head(ObjectPropertyAtom(:r Variable(<urn:swrl#x>) :c)))";
        let q = Entailment::SubClassOf {
            sub: "http://e/A1".into(),
            sup: "http://e/A2".into(),
        };
        let o = onto(&format!("{} {rule}", issue(3)));
        for search in [
            |o: &_, q: &_| one(o, q),
            |o: &_, q: &_| find_all_justifications_reporting(o, q, 5).expect("justify --all"),
        ] {
            let (all, j) = checks(ALL, 900, || search(&o, &q));
            assert_eq!((j.status, j.incomplete), (Verdict::Entailed, false));
            assert_eq!(j.justifications[0].axioms.len(), 4);
            // The first give-up uses the limit up, so no check follows it.
            for decide in 0..all {
                let (ran, j) = checks(decide, 1000, || search(&o, &q));
                assert_eq!(ran, decide + 1);
                assert!(j.incomplete && j.status != Verdict::NotEntailed, "{decide}");
                assert!(j.justifications.iter().all(|j| !j.minimal_guaranteed));
            }
        }
        let consistent = issue(3).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!("{consistent} {rule}"));
        let (_, j) = checks(ALL, 0, || one(&o, &q));
        assert_eq!((j.status, j.incomplete), (Verdict::NotEntailed, false));
        let (_, j) = checks(0, 1000, || one(&o, &q));
        assert_eq!((j.status, j.incomplete), (Verdict::Unknown, true));
    }

    /// Only a subset that is decided by itself shows that an axiom is needed, not one that is
    /// "consistent" since the whole ontology was taken to be so.
    #[test]
    fn a_lent_consistency_proves_no_minimality() {
        let o = onto(
            "SubClassOf(:A1 ObjectHasValue(:r :a)) SubClassOf(ObjectSomeValuesFrom(:r :P) :A2)
             ClassAssertion(ObjectIntersectionOf(:B DataSomeValuesFrom(:d DataOneOf(\"0\" \"1\"))
               ObjectComplementOf(DataSomeValuesFrom(:d DataOneOf(\"1\" \"5\")))) :a)
             DLSafeRule(Body(ClassAtom(:B Variable(<urn:swrl#x>)))
               Head(ClassAtom(:P Variable(<urn:swrl#x>))))",
        );
        let q = Entailment::SubClassOf {
            sub: "http://e/A1".into(),
            sup: "http://e/A2".into(),
        };
        let (_, j) = checks(ALL, 0, || one(&o, &q));
        assert_eq!((j.status, j.incomplete), (Verdict::Entailed, false));
        assert_eq!(j.justifications[0].axioms.len(), 4);
        let (_, j) = checks(0, 1000, || one(&o, &q));
        assert_eq!((j.status, j.incomplete), (Verdict::Entailed, true));
        assert_eq!(j.justifications[0].axioms.len(), 4);
    }

    /// The search does not go through hundreds of subsets that all stay undecided.
    #[test]
    fn a_search_that_gets_nowhere_ends() {
        let o = onto(&issue(60));
        MAX.set(20);
        let most = 22;
        for search in [
            |o: &_| one(o, &Entailment::Inconsistent),
            |o: &_| all(o),
            |o: &_| laconic(o),
        ] {
            let (_, j) = checks(1, 1000, || search(&o));
            assert!(ASKED.get() <= most, "{}", ASKED.get());
            assert!(j.incomplete && !j.justifications[0].minimal_guaranteed);
            let axioms = ontology_from(&[], &j.justifications[0].axioms);
            assert!(!is_consistent_with_stats(&axioms).expect("consistent").0);
        }
        let (_, r) = checks(1, 1000, || repair(&o));
        assert!(ASKED.get() <= most, "{}", ASKED.get());
        assert!(r.repairs.is_empty() && r.incomplete);
    }

    /// The clash is found without the check, which gives up on every consistent subset: the
    /// search still gets to the clash, and the repairs are those of the trusted answer.
    #[test]
    fn a_search_gets_on_without_the_check() {
        let clash = "SubClassOf(:X ObjectAllValuesFrom(:r :Z)) DisjointClasses(:Y :Z)
             ClassAssertion(:X :a1) ClassAssertion(:Y :a2) ObjectPropertyAssertion(:r :a1 :a2)";
        let consistent = issue(90).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!("{consistent} {clash}"));
        // The five need no check: each is needed, so nothing of the first answer is open. (That
        // there is no other justification is.)
        type Search = fn(&SetOntology<RcStr>) -> JustifyOutcome<RcStr>;
        let searches: [(Search, bool); 3] = [
            (|o| one(o, &Entailment::Inconsistent), false),
            (laconic, false),
            (all, true),
        ];
        for (search, open) in searches {
            let (ran, j) = checks(0, 1000, || search(&o));
            assert_eq!(ran, 1);
            assert_eq!(j.justifications.len(), 1);
            assert_eq!(j.justifications[0].axioms.len(), 5);
            assert_eq!(j.incomplete, open);
        }
        let (_, r) = checks(0, 1000, || repair(&o));
        assert_eq!((r.repairs.len(), r.unverified_gave_up), (5, 0));
        assert!(r.incomplete && !r.complete);
        assert!(r.relies_on_trusted_consistency && r.data_values_undecided);
        // Only the checks of the repairs give up.
        let (ran, j) = checks(ALL, 0, || all(&o));
        assert!(!j.incomplete);
        let (_, r) = checks(ran, 1000, || repair(&o));
        assert_eq!((r.repairs.len(), r.incomplete), (5, true));
    }

    /// What was not looked at is said, also where no check of this part gave up.
    #[test]
    fn an_ended_search_does_not_claim_minimality() {
        let axioms = &one(&onto(&issue(0)), &Entailment::Inconsistent).justifications[0].axioms;
        let _search = search();
        for max in [FRUITLESS_MAX, 0] {
            MAX.set(max);
            let mut give_ups = GiveUps::default();
            let kept = quickxplain(&[], axioms, &Entailment::Inconsistent, &mut give_ups);
            assert_eq!(kept.expect("quickxplain").len(), 4);
            assert_eq!(give_ups.gave_up, max == 0);
        }
    }

    /// Dozens of checks give up, but the search gets on between them.
    #[test]
    fn a_search_that_gets_on_does_not_end() {
        let mut o = issue(3).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        for i in 0..2 {
            let _ = write!(
                o,
                " SubClassOf(:X{i} ObjectAllValuesFrom(:r{i} :Z{i})) DisjointClasses(:Y{i} :Z{i})
                 ClassAssertion(:X{i} :x{i}) ClassAssertion(:Y{i} :y{i})
                 ObjectPropertyAssertion(:r{i} :x{i} :y{i})"
            );
        }
        let o = onto(&o);
        MAX.set(20);
        let (_, j) = checks(0, 1000, || all(&o));
        assert!(ASKED.get() > 60, "{}", ASKED.get());
        assert_eq!(j.justifications.len(), 2);
        assert!(j.justifications.iter().all(|j| j.axioms.len() == 5));
        let prepared = PreparedJustifier::prepare(&o);
        let (_, r) = checks(0, 1000, || {
            find_repairs_prepared(&prepared, &Entailment::Inconsistent, 99).expect("repair")
        });
        assert_eq!((r.repairs.len(), r.unverified_gave_up), (25, 0));
    }

    /// A class query on an ontology whose own consistency stayed open.
    #[test]
    fn a_class_query_says_that_consistency_is_open() {
        let consistent = issue(3).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!(
            "{consistent} SubClassOf(:A1 ObjectUnionOf(:P :Q)) SubClassOf(:P :A2) SubClassOf(:Q :A2)"
        ));
        let q = |sup: &str| Entailment::SubClassOf {
            sub: "http://e/A1".into(),
            sup: format!("http://e/{sup}"),
        };
        let (_, j) = checks(ALL, 0, || one(&o, &q("P")));
        assert_eq!((j.status, j.incomplete), (Verdict::NotEntailed, false));
        let (_, j) = checks(0, 1000, || one(&o, &q("P")));
        assert_eq!((j.status, j.incomplete), (Verdict::Unknown, true));
        let all = |o: &_, q: &_| find_all_justifications_reporting(o, q, 5).expect("justify --all");
        for (search, open) in [(one as fn(&_, &_) -> _, false), (all, true)] {
            let (_, j) = checks(ALL, 0, || search(&o, &q("A2")));
            assert!(!j.incomplete && j.justifications[0].axioms.len() == 3);
            // The three axioms are needed whatever the rest is; another justification may exist.
            let (_, j) = checks(0, 1000, || search(&o, &q("A2")));
            assert_eq!((j.incomplete, j.justifications[0].axioms.len()), (open, 3));
        }
        // On a chain the claim of the fragment stays.
        let o = onto(&format!("{consistent} SubClassOf(:X :Y) SubClassOf(:Y :Z)"));
        let q = Entailment::SubClassOf {
            sub: "http://e/X".into(),
            sup: "http://e/Z".into(),
        };
        let fragment_minimal = one(&o, &q).justifications[0].minimal_guaranteed;
        let (_, j) = checks(0, 1000, || one(&o, &q));
        assert_eq!((j.incomplete, j.justifications[0].axioms.len()), (false, 2));
        assert_eq!(j.justifications[0].minimal_guaranteed, fragment_minimal);
        let o = onto(&format!(
            "{consistent} SubClassOf(:A1 ObjectUnionOf(:P :Q)) SubClassOf(:P :A2) SubClassOf(:Q :A2)"
        ));
        let q = Entailment::SubClassOf {
            sub: "http://e/A1".into(),
            sup: "http://e/A2".into(),
        };
        let repair = || {
            let prepared = PreparedJustifier::prepare(&o);
            find_repairs_prepared(&prepared, &q, 9).expect("repair")
        };
        let (_, r) = checks(0, 1000, repair);
        assert!(r.incomplete && r.repairs.len() == 3);
    }

    #[test]
    fn diagnose_has_one_limit() {
        // Every class is unsatisfiable, so the consistency is asked once more.
        let o = onto(
            "SubClassOf(:C owl:Nothing) SubClassOf(:U owl:Nothing) DataPropertyAssertion(:d :c \"1\")
             SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\" \"5\")) ObjectSomeValuesFrom(:r owl:Thing))
             ClassAssertion(DataSomeValuesFrom(:d DataOneOf(\"0\" \"1\")) :c)",
        );
        let ask = || diagnose::diagnose(&o).expect("diagnose");
        let (ran, d) = checks(ALL, 0, ask);
        assert!(d.consistent && ran > 1, "{ran}");
        let (ran, d) = checks(0, 1000, ask);
        assert!(d.consistent && d.relies_on_trusted_consistency);
        assert_eq!(ran, 1);
    }

    #[test]
    fn classify_checks_rules_once() {
        let rule = "DLSafeRule(Body(ClassAtom(:C Variable(<urn:swrl#x>)))
            Head(ObjectPropertyAtom(:r Variable(<urn:swrl#x>) :c)))";
        let consistent = issue(1).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!("{consistent} {rule}"));
        for decide in [ALL, 0] {
            let (ran, c) = checks(decide, 1000, || classify(&o).expect("classify"));
            assert!(!c.stats().inconsistent && c.stats().relies_on_trusted_consistency);
            assert_eq!(ran, 1, "{decide}");
        }
    }

    /// #344's check of a count that the wedge skips has its own time, as before.
    #[test]
    fn a_skipped_count_does_not_use_the_limit() {
        let o = onto(
            "ClassAssertion(DataMaxCardinality(1 :d DataOneOf(\"1\" \"2\")) :c)
             DataPropertyAssertion(:d :c \"1\") DataPropertyAssertion(:d :c \"2\")",
        );
        let ask = || {
            let consistent = is_consistent_with_stats(&o).expect("consistent").0;
            (
                consistent,
                classify(&o).expect("classify").stats().inconsistent,
            )
        };
        assert_eq!(checks(0, 1000, ask), (0, (false, true)));
    }

    #[test]
    fn the_two_tiers_of_consistent_share_the_limit() {
        // A complex member of a disjoint union makes the second tier.
        let tiers = "DisjointUnion(:T :P ObjectSomeValuesFrom(:r :Q))";
        let consistent = issue(1).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!("{consistent} {tiers}"));
        let ask = || -> (bool, QueryStats) { is_consistent_with_stats(&o).expect("consistent") };
        let (ran, (is, _)) = checks(ALL, 1000, ask);
        assert!(is && ran == 2, "{ran}");
        let (ran, (is, _)) = checks(0, 1000, ask);
        assert!(is && ran == 1, "{ran}");
    }

    /// Uses `ms` of the limit; whether the check ran.
    fn spend(ms: u64) -> bool {
        let mut ran = false;
        within(None, |_| {
            ran = true;
            std::thread::sleep(Duration::from_millis(ms));
            Ok(None)
        })
        .expect("no error");
        ran
    }

    #[test]
    fn one_question_has_one_limit() {
        // The limit is 1000 ms; every check below uses more than half of it.
        {
            let _run = run();
            assert!(spend(600) && spend(600) && !spend(0));
        }
        assert!(spend(0), "a new question");
        let _search = search();
        for _ in 0..2 {
            let _inner = run();
            assert!(spend(600), "what runs inside a search shares its limit");
        }
        let _inner = run();
        assert!(!spend(0));
    }

    #[test]
    fn a_classification_inside_another_has_its_own_limit() {
        let _outer = run();
        assert!(spend(1100) && !spend(0));
        {
            let _stolen = run();
            assert!(spend(0));
        }
        assert!(!spend(0), "the outer one goes on with what it had");
    }

    /// #792: what runs on this thread while it waits for its parallel loop is another job of
    /// the pool. With one thread that is every item of the loop itself.
    #[test]
    fn a_job_run_while_waiting_has_its_own_limit() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(1)
            .stack_size(32 * 1024 * 1024)
            .build()
            .expect("one worker");
        let job = |_| {
            let o = onto(&issue(12));
            let (ran, j) = checks(1, 900, || one(&o, &Entailment::Inconsistent));
            (spend(0), ran, j.status)
        };
        let want = (true, 3, Verdict::Entailed);
        pool.install(|| {
            for outer in [search, passed] {
                let _outer = outer();
                while spend(600) {}
                let got: Vec<_> = crate::par_map_collect(vec![0, 1], job);
                assert_eq!(got, [want; 2]);
                let got = crate::in_reasoner_pool(|| job(0));
                assert_eq!(got, Some(want));
                assert!(!spend(0), "the outer question goes on with what it had");
            }
        });
    }

    #[test]
    fn a_passed_check_is_not_repeated() {
        let _run = run();
        {
            let _passed = passed();
            let _inner = run();
            assert!(!spend(0));
        }
        assert!(spend(0));
    }

    #[test]
    fn the_caller_can_ask_for_less() {
        let cap = Instant::now();
        within(Some(cap), |until| {
            assert_eq!(until, cap);
            Ok(None)
        })
        .expect("no error");
    }
}
