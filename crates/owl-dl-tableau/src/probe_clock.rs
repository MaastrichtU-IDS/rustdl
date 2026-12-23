//! Clock for a synchronous classify probe. Rayon schedules whole probes. A probe
//! (including stack growth) stays on one worker and never awaits or spawns work.
//! Only local deadlines use the projected clock. Aggregate limits always use
//! real elapsed time, even while the worker is descheduled.
use std::cell::Cell;
use std::marker::PhantomData;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
fn thread_cpu() -> Option<Duration> {
    let mut ts = std::mem::MaybeUninit::uninit();
    // SAFETY: clock_gettime initializes the supplied timespec on success.
    let ts = unsafe {
        if libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, ts.as_mut_ptr()) != 0 {
            return None;
        }
        ts.assume_init()
    };
    Some(Duration::new(
        ts.tv_sec.try_into().ok()?,
        ts.tv_nsec.try_into().ok()?,
    ))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn thread_cpu() -> Option<Duration> {
    None
}

#[derive(Clone, Copy)]
struct Clock {
    origin: Instant,
    cpu: Duration,
    outer: Option<Instant>,
}

impl Clock {
    fn project(self, wall: Instant, sample: Option<Duration>) -> Instant {
        // Fall back to the original wall allowance if the OS clock fails.
        sample
            .and_then(|t| t.checked_sub(self.cpu))
            .map_or(wall, |elapsed| self.origin + elapsed)
    }

    fn expired(
        self,
        deadline: Instant,
        wall: Instant,
        sample: impl FnOnce() -> Option<Duration>,
    ) -> bool {
        // Until even wall time reaches the local deadline, a single worker
        // cannot have consumed the allowance. Avoid a syscall on the hot path.
        self.outer.is_some_and(|end| wall >= end)
            || (wall >= deadline && self.project(wall, sample()) >= deadline)
    }
}

thread_local! {
    static ACTIVE: Cell<Option<Clock>> = const { Cell::new(None) };
}

/// Only for use by the reasoner. Keep the guard on this thread until the
/// synchronous probe returns. Never pass its deadline to another worker.
#[must_use]
pub struct Budget {
    deadline: Option<Instant>,
    restore: Option<Clock>,
    _local: PhantomData<Rc<()>>,
}

impl Budget {
    pub fn start(cpu: bool, outer: Option<Instant>, local: Option<Duration>) -> Self {
        let clock = if cpu && local.is_some() {
            thread_cpu().map(|cpu| Clock {
                origin: Instant::now(),
                cpu,
                outer,
            })
        } else {
            None
        };
        let local_end = local.map(|t| clock.map_or_else(Instant::now, |c| c.origin) + t);
        let deadline = match (clock, outer, local_end) {
            (Some(_), _, end) => end,
            (None, Some(a), Some(b)) => Some(a.min(b)),
            (_, a, b) => a.or(b),
        };
        let restore = ACTIVE.replace(clock);
        Self {
            deadline,
            restore,
            _local: PhantomData,
        }
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }
}

impl Drop for Budget {
    fn drop(&mut self) {
        ACTIVE.set(self.restore);
    }
}

/// For sub-budgets derived inside the current probe.
#[must_use]
pub fn now() -> Instant {
    let wall = Instant::now();
    ACTIVE.get().map_or(wall, |c| c.project(wall, thread_cpu()))
}

#[inline]
#[must_use]
pub fn expired(deadline: Instant) -> bool {
    expired_at(deadline, Instant::now())
}

#[inline]
pub(crate) fn expired_at(deadline: Instant, wall: Instant) -> bool {
    ACTIVE
        .get()
        .map_or(wall >= deadline, |c| c.expired(deadline, wall, thread_cpu))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descheduling_does_not_spend_cpu_but_the_outer_limit_still_fires() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let clock = Clock {
            origin: start,
            cpu: ms(100),
            outer: Some(start + ms(50)),
        };
        let local = start + ms(5);
        // 30 ms of wall time, 4 ms of CPU charged to this worker.
        assert!(!clock.expired(local, start + ms(30), || Some(ms(104))));
        assert!(clock.expired(local, start + ms(30), || Some(ms(105))));
        assert!(clock.expired(local, start + ms(50), || Some(ms(101))));
        // The global limit also wins when the local limit is much longer.
        assert!(clock.expired(start + ms(100), start + ms(50), || unreachable!()));
        assert!(clock.expired(local, start + ms(30), || None));
        assert!(clock.expired(local, start + ms(30), || Some(ms(99))));
    }

    #[test]
    fn no_local_budget_keeps_the_wall_deadline() {
        let outer = Instant::now();
        let budget = Budget::start(true, Some(outer), None);
        assert_eq!(budget.deadline(), Some(outer));
        assert!(ACTIVE.get().is_none());
        assert!(expired(outer));
        let wall = Budget::start(false, Some(outer), Some(Duration::from_secs(60)));
        assert_eq!(wall.deadline(), Some(outer));
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn native_clock_is_scoped_to_one_worker_and_restored_after_unwind() {
        let outer = Instant::now();
        let guard = Budget::start(true, Some(outer), Some(Duration::from_secs(60)));
        assert!(ACTIVE.get().is_some());
        assert!(expired(guard.deadline().expect("local deadline")));
        std::thread::spawn(|| assert!(ACTIVE.get().is_none()))
            .join()
            .expect("isolated worker");
        let result = std::panic::catch_unwind(|| {
            let _nested = Budget::start(false, None, None);
            assert!(ACTIVE.get().is_none());
            panic!("simulated early exit")
        });
        assert!(result.is_err());
        assert!(ACTIVE.get().is_some());
        drop(guard);
        assert!(ACTIVE.get().is_none());
        let zero = Budget::start(true, None, Some(Duration::ZERO));
        assert!(expired(zero.deadline().expect("local deadline")));
    }
}
