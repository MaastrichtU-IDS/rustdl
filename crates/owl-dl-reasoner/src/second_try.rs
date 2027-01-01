//! The second try of classify's inconsistency pre-check.
//!
//! The budget of the pre-check is a guess at what it may cost
//! ([`crate::classify_inconsistency_budget_ms`]). Where the clock cut its consistency wedge, it
//! runs once more after the classification, when it is known what the rest cost, for a share of
//! that ([`classify_inconsistency_retry_percent`]). So the total stays in proportion, and on a
//! slow or busy machine, where the first try is cut although it would do elsewhere, the share is
//! larger: `ore_ont_8445` is inconsistent and needs 2 of its 3 s on a free core, and was reported
//! consistent beside busy neighbours.
//!
//! What counts is as if the pre-check had not been cut. An inconsistency is a proof, as from the
//! first try, and replaces the whole result. After "consistent" the data values are checked as
//! after an uncut pre-check, and the signals about consistency are those of this try. Without an
//! answer nothing changes.
//!
//! A command has one second try, after the last of its classifications: the two tiers of
//! [`mod@crate::complex_disjoint`], or the runs of [`mod@crate::unread`].

use std::sync::Mutex;
use std::time::{Duration, Instant};

use owl_dl_core::ontology::InternalOntology;

use crate::classify::{Classification, with_classify_stats};
use crate::unread::ProcessCounts;
use crate::{INCONSISTENCY_GENEROUS_MS, ReasonError};

/// A run whose pre-check had its wedge cut by the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrecheckCut {
    /// The budget that was not enough.
    pub(crate) own_ms: u64,
    /// The main tableau found a model later in the run, so consistency does not rest on a wedge.
    pub(crate) verified: bool,
}

thread_local! {
    /// Set by [`crate::consistency_routes`], read by [`with_classify_stats`].
    pub(crate) static PRECHECK_CUT: std::cell::Cell<Option<PrecheckCut>> =
        const { std::cell::Cell::new(None) };
}

/// `RUSTDL_CLASSIFY_INCONSISTENCY_RETRY` — how long the second try of classify's
/// inconsistency pre-check may take, in percent of what the command has taken until
/// then. **Default 50**, and then at most [`INCONSISTENCY_GENEROUS_MS`], so that a file the
/// first try gave that much gets no second one; a set percentage has no such limit. `0` turns
/// it off. With an explicit `RUSTDL_CLASSIFY_INCONSISTENCY_MS`, which fixes the budget
/// outright, there is no second try unless this is set too.
///
/// The limit is soft: building the clauses and the first step of the saturation do not look at
/// the clock, and the check of data values after a wedge model has its own limit
/// ([`crate::consistency_data_counting_verify_ms`]).
#[must_use]
pub fn classify_inconsistency_retry_percent() -> u64 {
    #[cfg(test)]
    if let Some(percent) = tests::PERCENT.get() {
        return percent;
    }
    let set = std::env::var("RUSTDL_CLASSIFY_INCONSISTENCY_RETRY").ok();
    match set.and_then(|s| s.parse().ok()) {
        Some(percent) => percent,
        None if crate::classify_inconsistency_budget_override_ms().is_some() => 0,
        None => 50,
    }
}

/// The most a second try may take ([`classify_inconsistency_retry_percent`]). Measured on the
/// ORE files that end undetermined: more time than this decides more of them, all consistent,
/// and would push files that take nearly a minute over it.
fn limit() -> Duration {
    const DAY: Duration = Duration::from_secs(24 * 60 * 60);
    #[cfg(test)]
    if tests::PERCENT.get().is_some() {
        return DAY;
    }
    if std::env::var_os("RUSTDL_CLASSIFY_INCONSISTENCY_RETRY").is_some() {
        DAY
    } else {
        Duration::from_millis(INCONSISTENCY_GENEROUS_MS)
    }
}

/// The time for a second try after `taken`, `None` if it would be no more than the
/// `own_ms` that were not enough.
fn budget(own_ms: u64, taken: Duration, percent: u64, limit: Duration) -> Option<Duration> {
    let taken = u64::try_from(taken.as_micros()).unwrap_or(u64::MAX);
    let share = Duration::from_micros(taken.saturating_mul(percent) / 100);
    let budget = share.min(limit);
    (budget > Duration::from_millis(own_ms)).then_some(budget)
}

/// The start of a command.
pub(crate) struct Started {
    at: Instant,
    counts: ProcessCounts,
}

impl Started {
    /// The command began `at` that time, with runs whose counts are not in question.
    pub(crate) fn since(at: Instant) -> Self {
        Self { at, ..Self::now() }
    }

    pub(crate) fn now() -> Self {
        Self {
            at: Instant::now(),
            counts: ProcessCounts::now(),
        }
    }
}

/// What the process counted for work whose result was not used.
static DISCARDED: Mutex<ProcessCounts> = Mutex::new(ProcessCounts::ZERO);

fn discard(counts: &ProcessCounts) {
    let mut all = DISCARDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *all = all.plus(counts);
}

/// Take back what was counted for work whose result was not used. Only for a program that runs
/// one command ([`ProcessCounts::take_back`]).
#[doc(hidden)]
pub fn take_back_discarded_counts() {
    let mut all = DISCARDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::mem::replace(&mut *all, ProcessCounts::ZERO).take_back();
}

/// The second try, after a run on `internal` whose pre-check ended as `cut` says. `None` if there
/// is none, or it has no answer. Else a classification that is the result if it is inconsistent;
/// if not, only its signals about consistency mean something.
pub(crate) fn second_try(
    internal: &InternalOntology,
    cut: Option<PrecheckCut>,
    started: &Started,
    global_deadline: Option<Instant>,
) -> Option<Classification> {
    let percent = classify_inconsistency_retry_percent();
    let budget = budget(cut?.own_ms, started.at.elapsed(), percent, limit())?;
    let now = Instant::now();
    if global_deadline.is_some_and(|d| d <= now) {
        return None;
    }
    let until = global_deadline.map_or(now + budget, |d| d.min(now + budget));
    #[cfg(test)]
    tests::TRIES.set(tests::TRIES.get() + 1);
    let before = ProcessCounts::now();
    let mut saturation = ProcessCounts::ZERO;
    let mut decided = false;
    let run = with_classify_stats(internal, || {
        let (closure, aborted) = owl_dl_saturation::saturate_with_deadline(internal, Some(until));
        #[cfg(test)]
        let aborted = aborted || tests::ABORT.get();
        saturation = ProcessCounts::now().since(&before);
        let blank = Classification::blank();
        if aborted {
            return Ok(blank);
        }
        let model = &mut None;
        if crate::consistency_routes(internal, &closure, 0, Some(until), true, model, None) {
            decided = true;
            return Ok(Classification::inconsistent(internal));
        }
        decided = !crate::CONSISTENCY_UNDETERMINED.get();
        if !decided {
            return Ok(blank);
        }
        // Not within `until`: an uncut pre-check is followed by the same check.
        Ok(blank.with_data_check(internal, &closure, global_deadline))
    });
    let late = run.ok().map(|(c, _)| c).filter(|_| decided);
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!(
            "classify: second try of the pre-check, {} of {} ms: inconsistent={} decided={decided}",
            now.elapsed().as_millis(),
            budget.as_millis(),
            late.as_ref().is_some_and(|c| c.stats().inconsistent),
        );
    }
    discard(&match &late {
        None => ProcessCounts::now().since(&before),
        // The classification is not used.
        Some(late) if late.stats().inconsistent => before.since(&started.counts),
        // The saturation was counted before.
        Some(_) => saturation,
    });
    late
}

/// `run`'s result, or what a second try makes of it.
pub(crate) fn settled(
    (c, cut): (Classification, Option<PrecheckCut>),
    internal: &InternalOntology,
    started: &Started,
    global_deadline: Option<Instant>,
) -> Classification {
    match second_try(internal, cut, started, global_deadline) {
        Some(late) => c.after_second_try(late, cut.is_some_and(|c| c.verified), internal),
        None => c,
    }
}

/// [`settled`] for a command that is one run, without the shared model.
pub(crate) fn with_second_try(
    internal: &InternalOntology,
    global_deadline: Option<Instant>,
    run: impl FnOnce() -> Result<(Classification, Option<PrecheckCut>), ReasonError>,
) -> Result<Classification, ReasonError> {
    let started = Started::now();
    let mut c = settled(run()?, internal, &started, global_deadline);
    // Such a run asks for no model.
    c.without_shared_model();
    Ok(c)
}

#[cfg(test)]
pub(crate) mod tests;
