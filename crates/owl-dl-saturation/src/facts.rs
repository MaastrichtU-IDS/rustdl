//! Storage of the derived existential facts `sub ⊑ ∃role.target`.
//!
//! Rules derive the same fact over and over: on chain-heavy ontologies 91-99.5% of the
//! insert attempts are repeats.  So the membership test decides the cost.  One big hash set
//! of triples misses the cache on nearly every test; here a `(role, target)` pair gets a
//! small id and each `sub` has its own compact set of pair ids, and rules test many pairs
//! against one `sub`, or look a pair up once for many `sub`s.

use crate::ExistentialFact;
use crate::rows::Row;
use owl_dl_core::{ClassId, RoleId};

/// Dense id of a `(role, target)` pair that occurs in some fact.
pub(crate) type PairId = u32;

#[derive(Debug, Clone, Default)]
pub(crate) struct FactStore {
    pair_ids: hashbrown::HashMap<(RoleId, ClassId), PairId>,
    pairs: Vec<(RoleId, ClassId)>,
    /// Every fact in derivation order; processed first in, first out.
    all: Vec<(ClassId, PairId)>,
    processed: usize,
    /// Per `sub`: its facts' pairs in derivation order.
    by_sub: Vec<Vec<PairId>>,
    /// Per `target`: its facts' `(sub, role)` in derivation order.
    by_target: Vec<Vec<(ClassId, RoleId)>>,
    /// Per `sub` with more than [`FactStore::SCAN_MAX`] facts: the set of its pairs.
    /// Shorter lists are scanned.  Grown on demand.
    sets: Vec<Row>,
}

impl FactStore {
    const SCAN_MAX: usize = 16;

    pub(crate) fn new(num_classes: usize) -> Self {
        let mut store = Self::default();
        store.grow_to(num_classes);
        store
    }

    pub(crate) fn grow_to(&mut self, num_classes: usize) {
        if self.by_sub.len() < num_classes {
            self.by_sub.resize_with(num_classes, Vec::new);
            self.by_target.resize_with(num_classes, Vec::new);
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.all.len()
    }

    #[cfg(test)]
    pub(crate) fn pair_count(&self) -> usize {
        self.pairs.len()
    }

    /// The id of `(role, target)`, assigned on first use.
    pub(crate) fn pair_id(&mut self, role: RoleId, target: ClassId) -> PairId {
        *self.pair_ids.entry((role, target)).or_insert_with(|| {
            self.pairs.push((role, target));
            u32::try_from(self.pairs.len() - 1).expect("pair count fits in u32")
        })
    }

    #[inline]
    pub(crate) fn pair(&self, pair: PairId) -> (RoleId, ClassId) {
        self.pairs[pair as usize]
    }

    #[inline]
    fn fact(&self, (sub, pair): (ClassId, PairId)) -> ExistentialFact {
        let (role, target) = self.pair(pair);
        ExistentialFact { sub, role, target }
    }

    /// Insert `(sub, pair)` and queue it; `false` if it was known.
    pub(crate) fn insert(&mut self, sub: ClassId, pair: PairId) -> bool {
        let si = sub.index() as usize;
        let list = &mut self.by_sub[si];
        if list.len() <= Self::SCAN_MAX {
            if list.contains(&pair) {
                return false;
            }
            if list.len() == Self::SCAN_MAX {
                if self.sets.len() <= si {
                    self.sets.resize_with(si + 1, Row::default);
                }
                for &p in list.iter().chain(std::iter::once(&pair)) {
                    self.sets[si].insert(p, self.pairs.len(), 0);
                }
            }
        } else if !self.sets[si].insert(pair, self.pairs.len(), 0) {
            return false;
        }
        list.push(pair);
        let (role, target) = self.pairs[pair as usize];
        self.by_target[target.index() as usize].push((sub, role));
        self.all.push((sub, pair));
        true
    }

    #[inline]
    pub(crate) fn has(&self, sub: ClassId, pair: PairId) -> bool {
        let si = sub.index() as usize;
        let list = &self.by_sub[si];
        if list.len() <= Self::SCAN_MAX {
            list.contains(&pair)
        } else {
            self.sets[si].contains(pair)
        }
    }

    pub(crate) fn contains(&self, sub: ClassId, role: RoleId, target: ClassId) -> bool {
        self.pair_ids
            .get(&(role, target))
            .is_some_and(|&p| self.has(sub, p))
    }

    /// The next unprocessed fact, in derivation order.
    pub(crate) fn pop(&mut self) -> Option<ExistentialFact> {
        let entry = *self.all.get(self.processed)?;
        self.processed += 1;
        Some(self.fact(entry))
    }

    /// Pairs of the facts about `sub`, in derivation order.
    #[inline]
    pub(crate) fn pairs_of(&self, sub: ClassId) -> &[PairId] {
        &self.by_sub[sub.index() as usize]
    }

    /// The facts about `sub`, in derivation order.
    pub(crate) fn of_sub(&self, sub: ClassId) -> impl Iterator<Item = ExistentialFact> + '_ {
        self.pairs_of(sub).iter().map(move |&p| self.fact((sub, p)))
    }

    /// The first fact about `sub` on each role, in derivation order.
    pub(crate) fn first_per_role(&self, sub: ClassId) -> Vec<ExistentialFact> {
        let mut out: Vec<ExistentialFact> = Vec::new();
        for f in self.of_sub(sub) {
            // Neighbours mostly share a role, and few roles occur per class.
            if out.last().is_none_or(|l| l.role != f.role) && !out.iter().any(|o| o.role == f.role)
            {
                out.push(f);
            }
        }
        out
    }

    /// `(sub, role)` of the facts with this target, in derivation order.
    #[inline]
    pub(crate) fn with_target(&self, target: ClassId) -> &[(ClassId, RoleId)] {
        &self.by_target[target.index() as usize]
    }

    /// Every fact in derivation order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = ExistentialFact> + '_ {
        self.all.iter().map(|&e| self.fact(e))
    }
}
