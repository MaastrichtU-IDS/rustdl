//! #896: which commands have one limit for all that the check of the wedge's models adds.
//!
//! `classify` limits its retries that decide nothing ([`crate::InvalidModelRepair`]). A command
//! that classifies on its way to something else (`realize`, `diagnose`, `report`) gives a pair
//! far more time than `classify` does, or no limit, so there the repairs and the retries that
//! do decide add up too. While a [`CheckLimit`] is open, every engine prepared on this thread
//! draws on its one [`CheckTime`]. Past it no model is repaired and no class or pair retried;
//! classify records those as cut.

use owl_dl_tableau::check_time::CheckTime;
use std::cell::RefCell;
use std::sync::Arc;

thread_local! {
    static OPEN: RefCell<Option<Arc<CheckTime>>> = const { RefCell::new(None) };
}

/// Restores what was open before, also on an error or a panic.
#[must_use]
pub struct CheckLimit(Option<Arc<CheckTime>>);

impl Drop for CheckLimit {
    fn drop(&mut self) {
        OPEN.set(self.0.take());
    }
}

impl CheckLimit {
    /// What is left of the open limit.
    #[must_use]
    pub fn left(&self) -> std::time::Duration {
        current().map_or(std::time::Duration::ZERO, |t| t.left())
    }
}

/// Until the guard is dropped, what runs on this thread is one command. Within another
/// one it is part of that.
pub fn one_check_limit() -> CheckLimit {
    enter(current().or_else(|| {
        #[cfg(test)]
        tests::OPENED.set(tests::OPENED.get() + 1);
        let limit = crate::InvalidModelRepair::MAX_WASTED;
        Some(Arc::new(CheckTime::new(limit)))
    }))
}

/// Go on with `time`, or with none (around a parallel loop: [`crate::case_split_limit::aside`]).
pub(crate) fn enter(time: Option<Arc<CheckTime>>) -> CheckLimit {
    CheckLimit(OPEN.replace(time))
}

pub(crate) fn current() -> Option<Arc<CheckTime>> {
    OPEN.with_borrow(Clone::clone)
}

#[cfg(test)]
mod tests {
    use super::{CheckTime, current, enter, one_check_limit};
    use horned_owl::io::ParserConfiguration;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::sync::Arc;
    use std::time::Duration;

    thread_local! {
        /// How many limits were opened on this thread.
        pub(super) static OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `classify` has only its own limits; the commands around it open one each.
    #[test]
    fn each_command_opens_one_limit() {
        let onto = frame();
        let opened = |run: &dyn Fn()| {
            OPENED.set(0);
            run();
            OPENED.get()
        };
        assert_eq!(opened(&|| drop(crate::classify(&onto).expect("c"))), 0);
        assert_eq!(opened(&|| drop(crate::realize(&onto).expect("r"))), 1);
        assert_eq!(opened(&|| drop(crate::diagnose(&onto).expect("d"))), 1);
        let both = || drop(crate::classify_and_diagnose(&onto).expect("b"));
        assert_eq!(opened(&both), 1);
    }

    /// #896: `C10 ⊑ C0`, which the wedge's model of `C10` denies wrongly.
    fn frame() -> SetOntology<RcStr> {
        let src = "Prefix(:=<http://t/>) Ontology(<http://t/x>
            SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :C10))
            SubClassOf(:C10 ObjectAllValuesFrom(:r0 :C8)) SubClassOf(:C8 :C7)
            SubClassOf(:C7 ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r0 :C0)))
            SubObjectPropertyOf(:r1 :r0) SubClassOf(:C8 ObjectMaxCardinality(1 :r0)))";
        horned_owl::io::ofn::reader::read(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .expect("parse")
        .0
    }

    fn used_up() -> Option<Arc<CheckTime>> {
        Some(Arc::new(CheckTime::new(Duration::ZERO)))
    }

    #[test]
    fn what_is_past_the_limit_is_recorded_as_cut() {
        let onto = frame();
        let found = |c: &crate::Classification| c.is_subclass("http://t/C10", "http://t/C0");
        let c = crate::classify(&onto).expect("classify");
        assert!(found(&c));
        assert_eq!(c.stats().wedge_invalid_undecided, 0);
        let d = crate::diagnose(&onto).expect("diagnose");
        assert!(!d.incomplete);
        assert_eq!(d.invalid_models_undecided, 0);

        let _limit = enter(used_up());
        let c = crate::classify(&onto).expect("classify");
        assert!(!found(&c), "no repair and no retry");
        assert!(c.stats().wedge_invalid_refused > 0);
        assert!(c.stats().timed_out_pairs >= c.stats().wedge_invalid_undecided);
        let (c, d) = crate::classify_and_diagnose(&onto).expect("diagnose");
        assert!(d.incomplete);
        assert_eq!(d.unsat_probes_cut, c.stats().timed_out_pairs);
        assert_eq!(
            d.invalid_models_undecided,
            c.stats().wedge_invalid_undecided
        );
        assert!(d.invalid_models_undecided > 0);
    }

    #[test]
    fn a_command_within_a_command_shares_its_limit() {
        assert!(current().is_none());
        {
            let _outer = one_check_limit();
            let outer = current().expect("open");
            {
                let _inner = one_check_limit();
                assert!(Arc::ptr_eq(&outer, &current().expect("open")));
            }
            assert!(Arc::ptr_eq(&outer, &current().expect("still open")));
        }
        assert!(current().is_none());
    }
}
