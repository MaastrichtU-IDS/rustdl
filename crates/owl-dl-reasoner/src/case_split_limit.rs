//! #918: the time for checking a trusted `consistent` on the main tableau where a data range
//! may need reasoning by cases ([`crate::WedgeDataCheck::Cases`]).
//!
//! It is [`crate::consistency_data_counting_verify_ms`] for one question of the caller, not
//! for one check: `justify` asks about many subsets of an ontology, `classify` about the
//! ontology with its rules and without them, `consistent` about two tiers. Once it is used
//! up, the check gives up without starting, and the trusted answer stays with its signals.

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

thread_local! {
    /// The question being answered on this thread, and what is left of its limit.
    static OPEN: Cell<Option<(Question, Duration)>> = const { Cell::new(None) };
}

fn full() -> Duration {
    Duration::from_millis(crate::consistency_data_counting_verify_ms())
}

/// Ends the question on drop, also on an error or a panic.
pub(crate) struct Limit {
    /// The question belongs to a search, which goes on.
    shared: bool,
    outer: Option<(Question, Duration)>,
}

impl Drop for Limit {
    fn drop(&mut self) {
        if !self.shared {
            OPEN.set(self.outer);
        }
    }
}

/// Only a search shares its limit: a rayon worker that waits inside a classification can
/// start an unrelated one on the same thread (#792).
fn open(question: Question) -> Limit {
    if matches!(OPEN.get(), Some((Question::Search, _))) {
        return Limit {
            shared: true,
            outer: None,
        };
    }
    replace(question, full())
}

fn replace(question: Question, left: Duration) -> Limit {
    Limit {
        shared: false,
        outer: OPEN.replace(Some((question, left))),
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

/// Run `check` in what is left, and not past `cap`; `Ok(None)` when nothing is left.
pub(crate) fn within(
    cap: Option<Instant>,
    check: impl FnOnce(Instant) -> Result<Option<bool>, ReasonError>,
) -> Result<Option<bool>, ReasonError> {
    let left = OPEN.get().map_or_else(full, |(_, left)| left);
    if left.is_zero() {
        return Ok(None);
    }
    #[cfg(test)]
    let left = tests::count(left);
    let started = Instant::now();
    let own = started + left;
    let verdict = check(cap.map_or(own, |c| c.min(own)));
    if let Some((question, _)) = OPEN.get() {
        OPEN.set(Some((question, left.saturating_sub(started.elapsed()))));
    }
    verdict
}

#[cfg(test)]
mod tests {
    use super::{Duration, Instant, OPEN, passed, run, search, within};
    use crate::justify::{Entailment, PreparedJustifier, find_all_justifications_reporting};
    use crate::{QueryStats, classify, diagnose, is_consistent_with_stats};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::cell::Cell;
    use std::fmt::Write as _;

    thread_local! {
        /// Checks run on this thread, and what each takes of the limit besides its time.
        static RAN: Cell<usize> = const { Cell::new(0) };
        static COST: Cell<Duration> = const { Cell::new(Duration::ZERO) };
    }

    pub(super) fn count(left: Duration) -> Duration {
        RAN.set(RAN.get() + 1);
        left.saturating_sub(COST.get())
    }

    /// How many checks `f` runs when each takes `cost` ms of the 1000.
    fn checks<T>(cost: u64, f: impl FnOnce() -> T) -> (usize, T) {
        RAN.set(0);
        COST.set(Duration::from_millis(cost));
        let r = f();
        COST.set(Duration::ZERO);
        (RAN.get(), r)
    }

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

    #[test]
    fn justify_has_one_limit_for_all_subsets() {
        let o = onto(&issue(12));
        let search = || {
            find_all_justifications_reporting(&o, &Entailment::Inconsistent, 5).expect("justify")
        };
        // Time enough: the four axioms and nothing else.
        let (ran, all) = checks(0, search);
        assert!(ran > 5, "{ran}");
        assert_eq!(all.justifications[0].axioms.len(), 4);
        // Two checks use the limit up. Then a subset is "consistent" on trust, so more
        // axioms stay, and the search says what it rests on.
        let (ran, cut) = checks(400, search);
        assert_eq!(ran, 3);
        assert!(cut.justifications[0].axioms.len() > 4 && cut.relies_on_trusted_consistency);
        let prepared = PreparedJustifier::prepare(&o);
        let (ran, _) = checks(400, || {
            crate::find_repairs_prepared(&prepared, &Entailment::Inconsistent, 5).expect("repair")
        });
        assert_eq!(ran, 3);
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
        let (ran, d) = checks(0, ask);
        assert!(d.consistent && ran > 1, "{ran}");
        let (ran, d) = checks(1000, ask);
        assert!(d.consistent && d.relies_on_trusted_consistency);
        assert_eq!(ran, 1);
    }

    #[test]
    fn classify_checks_rules_once() {
        let rule = "DLSafeRule(Body(ClassAtom(:C Variable(<urn:swrl#x>)))
            Head(ObjectPropertyAtom(:r Variable(<urn:swrl#x>) :c)))";
        let consistent = issue(1).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        // With the union the tableau branches and sees that the time is up.
        for (more, cost) in [("", 0), ("ClassAssertion(ObjectUnionOf(:V :W) :e)", 1000)] {
            let o = onto(&format!("{consistent} {rule} {more}"));
            let (ran, c) = checks(cost, || classify(&o).expect("classify"));
            assert!(!c.stats().inconsistent && c.stats().relies_on_trusted_consistency);
            assert_eq!(ran, 1, "{cost}");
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
        assert_eq!(checks(1000, ask), (0, (false, true)));
    }

    #[test]
    fn the_two_tiers_of_consistent_share_the_limit() {
        // A complex member of a disjoint union makes the second tier.
        let tiers = "DisjointUnion(:T :P ObjectSomeValuesFrom(:r :Q))";
        let consistent = issue(1).replace("DataOneOf(\"3\"", "DataOneOf(\"1\"");
        let o = onto(&format!("{consistent} {tiers}"));
        let ask = || -> (bool, QueryStats) { is_consistent_with_stats(&o).expect("consistent") };
        let (ran, (is, _)) = checks(0, ask);
        assert!(is && ran == 2, "{ran}");
        let (ran, (is, _)) = checks(1000, ask);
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
