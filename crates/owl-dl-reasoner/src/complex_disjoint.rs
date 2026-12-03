//! #613: the cost guard that lets #600's complex-disjointness fallback be on by
//! default.
//!
//! The fallback (`RUSTDL_CLAUSIFY_COMPLEX_DISJOINT`) gives the wedges the
//! `DisjointClasses` / `DisjointUnion` parts whose member the body encoder rejects.
//! Without them a wedge's trusted `Sat` misses what they entail; with them a
//! `⊤`-bodied clause can make a run far slower than main (one trigger-less axiom
//! beside a 200-class chain: 24.4 CPU-s and cut, against 0.06 s). So a surface whose
//! answer can rest on a wedge `Sat` runs in two tiers:
//!
//! 1. the weaker clause set (`InternalOntology::complex_disjoint = Some(false)`), with
//!    the caller's budgets: exactly main's answers at main's cost;
//! 2. only when the ontology has a fallback site, the full clause set
//!    (`Some(true)`) under its own budget ([`complex_disjoint_verify_ms`]) inside the
//!    caller's deadline.
//!
//! Each run's positives (a subsumption, an unsatisfiable class, an inconsistency) are
//! sound for the ontology: the full run's because its clause set is the ontology's,
//! the weaker run's because its clause set is a subset of those constraints. A
//! negative is taken from the full run only; where that run was cut, the weaker
//! run's verdict stands and is counted as `complex_disjoint_unverified`.

use owl_dl_core::InternalOntology;
use std::time::Instant;

/// `RUSTDL_COMPLEX_DISJOINT_VERIFY_MS` (default **30 000**): the budget of the full
/// (second-tier) run, in milliseconds, added to the weaker run's cost and capped by
/// the caller's deadline. `0` skips the full run: every answer is then the weaker
/// run's and `complex_disjoint_unverified` reads at least 1 on an ontology with a
/// fallback site.
#[must_use]
pub fn complex_disjoint_verify_ms() -> u64 {
    std::env::var("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30_000)
}

/// The two tiers' ontologies, or `None` for a single run on `internal` as given: the
/// flag is off, the caller already fixed the mode (`complex_disjoint` is `Some`, as in
/// a tier's own nested calls), or the ontology has no fallback site (both clause sets
/// are then the same).
pub(crate) fn tiers(internal: &InternalOntology) -> Option<(InternalOntology, InternalOntology)> {
    if internal.complex_disjoint.is_some()
        || !owl_dl_core::clause::complex_disjoint_clausify_enabled()
        || owl_dl_core::clause::complex_disjoint_sites(internal) == 0
    {
        return None;
    }
    let mut weak = internal.clone();
    weak.complex_disjoint = Some(false);
    let mut full = internal.clone();
    full.complex_disjoint = Some(true);
    Some((weak, full))
}

/// #613 (prototype) `RUSTDL_COMPLEX_DISJOINT_PAIR_FLOOR_MS` (default 300): the
/// smallest per-pair budget a pair of the full tier gets; the caller's per-pair
/// budget when larger. Bounded by the full tier's deadline either way.
pub(crate) fn full_pair_floor() -> std::time::Duration {
    std::time::Duration::from_millis(
        std::env::var("RUSTDL_COMPLEX_DISJOINT_PAIR_FLOOR_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(300),
    )
}

/// The full run's deadline: its own budget from now, capped by the caller's
/// `deadline`. `None` when the budget is 0 (the full run is skipped).
pub(crate) fn full_run_deadline(deadline: Option<Instant>) -> Option<Instant> {
    let ms = complex_disjoint_verify_ms();
    if ms == 0 {
        return None;
    }
    let own = Instant::now() + std::time::Duration::from_millis(ms);
    Some(deadline.map_or(own, |d| d.min(own)))
}

#[cfg(test)]
mod tests {
    /// #613: the full run's default budget, pinned (numeric knobs are outside
    /// `flag_defaults.rs`). Read only when the variable is unset.
    #[test]
    fn the_full_run_budget_defaults_to_30_s() {
        if std::env::var_os("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS").is_none() {
            assert_eq!(super::complex_disjoint_verify_ms(), 30_000);
        }
    }
}
