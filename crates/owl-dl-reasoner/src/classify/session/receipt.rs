//! One committed transition, with taxonomy rows materialized only on request.
use super::{Classification, ElSession, Update};
use std::collections::BTreeMap;
use std::time::Duration;

/// Work on the last successful update. Counts describe the named taxonomy,
/// not retained backend saturation state.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Receipt {
    /// Revision this edit was applied to.
    pub base_revision: u64,
    /// Committed revision.
    pub revision: u64,
    /// Local subjects and module size, or the reason for a full run.
    pub update: Update,
    /// Surviving subjects whose rows were retained without recomputation.
    pub reused: usize,
    /// Live subjects recomputed, including new classes, excluding retirements.
    pub reclassified: usize,
    /// New or changed rows, including transitions to or from unsatisfiability.
    pub changed: usize,
    /// Classes entering the signature.
    pub added: usize,
    /// Classes leaving the signature.
    pub retired: usize,
    /// True if the local path converted only the addition batch.
    pub batch_conversion: bool,
    /// Whether the local update regenerated the locality index.
    pub compacted: bool,
    /// Wall time through commit, including snapshot comparison where applicable.
    /// Excludes parsing and materializing the response.
    pub elapsed: Duration,
}

/// A full named taxonomy or a patch against exactly one preceding revision.
/// `completeness_guaranteed == false` includes cut cases. Unlike `classify --json`,
/// there is no separate `incomplete` flag. Only `Receipt::update` carries the rebuild reason.
/// All identifiers are IRIs. Replace complete rows, then recompute derived
/// views (equivalence and direct parents) from the resulting relation.
#[derive(Debug)]
#[non_exhaustive]
pub struct Taxonomy<'a> {
    /// None means discard the old taxonomy and use this complete snapshot.
    pub base_revision: Option<u64>,
    /// Revision of the result.
    pub revision: u64,
    /// Transitive superclass rows including self for satisfiable classes.
    /// Unsatisfiable subjects have empty rows and implicitly entail every
    /// live class. An empty row never means deletion.
    pub rows: BTreeMap<&'a str, Vec<&'a str>>,
    /// New subjects for a patch, all subjects for a full snapshot.
    pub added: Vec<&'a str>,
    /// Remove these subjects. Empty for a full snapshot.
    pub retired: Vec<&'a str>,
    /// Complete replacement set, even for a patch.
    pub unsatisfiable: Vec<&'a str>,
    /// Same inconsistency signal as the committed classification.
    pub inconsistent: bool,
    /// A negative inconsistency flag alone does not establish consistency.
    pub consistency_undetermined: bool,
    /// False means missing answers cannot be treated as definitive negatives.
    pub completeness_guaranteed: bool,
    /// Number of dropped inputs. Consult the classification for diagnostics.
    pub dropped: u64,
}

#[derive(Default)]
pub(super) struct Changes {
    pub changed: Vec<String>,
    pub added: Vec<String>,
    pub retired: Vec<String>,
    pub reused: usize,
    pub batch_conversion: bool,
    pub compacted: bool,
}

fn row(c: &Classification, i: usize) -> Vec<&str> {
    if c.unsatisfiable_idxs.contains(&i) {
        return Vec::new();
    }
    let mut supers: Vec<_> = c
        .entailed
        .row_ascending(i)
        .into_iter()
        .map(|j| c.classes[j].as_str())
        .collect();
    supers.sort_unstable();
    supers
}

impl Changes {
    // Rebuilds can renumber every class. Compare by IRI before discarding
    // the old result, without holding two additional full taxonomies.
    pub(super) fn rebuilt(old: &Classification, new: &Classification) -> Self {
        let mut diff = Self::default();
        for (i, name) in new.classes.iter().enumerate() {
            if let Some(&j) = old.index.get(name) {
                if old.unsatisfiable_idxs.contains(&j) == new.unsatisfiable_idxs.contains(&i)
                    && row(old, j) == row(new, i)
                {
                    continue;
                }
            } else {
                diff.added.push(name.clone());
            }
            diff.changed.push(name.clone());
        }
        diff.retired = old
            .classes
            .iter()
            .filter(|n| !new.index.contains_key(*n))
            .cloned()
            .collect();
        diff
    }
}

impl ElSession {
    /// Session-local sequence number. Initialization is revision 1. Every
    /// successful transaction advances it, including a no-op. Errors do not.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.last.as_ref().map_or(1, |r| r.revision)
    }

    /// The latest successful edit, or None before the first edit.
    #[must_use]
    pub fn last_receipt(&self) -> Option<&Receipt> {
        self.last.as_ref()
    }

    pub(super) fn publish(&mut self, update: Update, mut diff: Changes, start: std::time::Instant) {
        let base_revision = self.revision();
        diff.added.sort_unstable();
        diff.retired.sort_unstable();
        self.last = Some(Receipt {
            base_revision,
            revision: base_revision + 1,
            update,
            reused: diff.reused,
            reclassified: self.result.classes.len() - diff.reused,
            changed: diff.changed.len(),
            added: diff.added.len(),
            retired: diff.retired.len(),
            batch_conversion: diff.batch_conversion,
            compacted: diff.compacted,
            elapsed: start.elapsed(),
        });
        self.changes = diff;
    }

    /// Supply the preceding revision from this same session to request a
    /// patch. Missing or mismatched bases return a full snapshot. Always
    /// request a full snapshot after reconnecting to a new session.
    #[must_use]
    pub fn taxonomy(&self, base: Option<u64>) -> Taxonomy<'_> {
        let c = &self.result;
        let base_revision =
            base.filter(|&b| self.last.as_ref().is_some_and(|r| r.base_revision == b));
        let (rows, added, retired) = if base_revision.is_some() {
            let d = &self.changes;
            (
                d.changed
                    .iter()
                    .map(|n| (n.as_str(), row(c, c.index[n])))
                    .collect(),
                d.added.iter().map(String::as_str).collect(),
                d.retired.iter().map(String::as_str).collect(),
            )
        } else {
            let rows: BTreeMap<_, _> = c
                .classes
                .iter()
                .enumerate()
                .map(|(i, n)| (n.as_str(), row(c, i)))
                .collect();
            let added = rows.keys().copied().collect();
            (rows, added, Vec::new())
        };
        Taxonomy {
            base_revision,
            revision: self.revision(),
            rows,
            added,
            retired,
            unsatisfiable: c.unsatisfiable_classes(),
            inconsistent: c.stats.inconsistent,
            consistency_undetermined: c.stats.consistency_undetermined,
            completeness_guaranteed: c.completeness_guaranteed(),
            dropped: c.stats.dropped.total(),
        }
    }
}
