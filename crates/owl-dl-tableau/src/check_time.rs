//! #896: one limit on the time that the check of the wedge's models adds to a command.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// What the second searches ([`crate::hyper::HyperEngine::limit_repair_time`]) and the
/// main-tableau retries of a command may take, whether they decide or not. Each is charged when
/// it ends, so with several threads the sum can be this much per thread.
#[derive(Debug)]
pub struct CheckTime {
    limit: Duration,
    spent_us: AtomicU64,
}

/// Charges its lifetime.
#[derive(Debug)]
pub struct Charge<'a>(&'a CheckTime, Instant);

impl Drop for Charge<'_> {
    fn drop(&mut self) {
        let us = u64::try_from(self.1.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.0.spent_us.fetch_add(us, Relaxed);
    }
}

impl CheckTime {
    #[must_use]
    pub fn new(limit: Duration) -> Self {
        Self {
            limit,
            spent_us: AtomicU64::new(0),
        }
    }

    #[must_use]
    pub fn left(&self) -> Duration {
        self.limit
            .saturating_sub(Duration::from_micros(self.spent_us.load(Relaxed)))
    }

    /// Charge what follows, until the value is dropped.
    #[must_use]
    pub fn charge(&self) -> Charge<'_> {
        Charge(self, Instant::now())
    }
}
