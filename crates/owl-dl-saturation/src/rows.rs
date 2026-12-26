//! One growing set of `u32` ids, stored by size.
//!
//! The saturator keeps such a set per class (its subsumers, its subsumed classes, its
//! existential facts). Most hold a few ids, a few hold tens of thousands, so neither a
//! full-width bitset nor a hash set fits all of them.

use fixedbitset::FixedBitSet;

/// A set of ids below a universe size `n` that the owner passes to [`Row::insert`].
#[derive(Debug, Clone)]
pub(crate) enum Row {
    /// Up to [`Row::SHORT_MAX`] ids, ascending.
    Short(Vec<u32>),
    Hash(hashbrown::HashSet<u32>),
    /// May be narrower than the universe; an insert widens it.
    Bits(FixedBitSet),
}

impl Default for Row {
    fn default() -> Self {
        Row::Short(Vec::new())
    }
}

impl Row {
    /// An insert into a `Short` row moves at most 256 bytes.
    pub(crate) const SHORT_MAX: usize = 64;

    /// Insert `j`; return `true` iff it was new.
    ///
    /// A long row becomes a bitset when that takes no more memory than a hash set
    /// (about 8 bytes per id), or at once when `n <= bits_below`.
    pub(crate) fn insert(&mut self, j: u32, n: usize, bits_below: usize) -> bool {
        let bits_fit = |len: usize| n <= bits_below || n <= 64 * len;
        match self {
            Row::Short(ids) => {
                let Err(pos) = ids.binary_search(&j) else {
                    return false;
                };
                if ids.len() < Self::SHORT_MAX {
                    ids.insert(pos, j);
                } else {
                    let all = ids.iter().copied().chain(std::iter::once(j));
                    *self = if bits_fit(Self::SHORT_MAX + 1) {
                        Self::bits(all, n)
                    } else {
                        Row::Hash(all.collect())
                    };
                }
            }
            Row::Hash(ids) => {
                if !ids.insert(j) {
                    return false;
                }
                if bits_fit(ids.len()) {
                    *self = Self::bits(ids.iter().copied(), n);
                }
            }
            Row::Bits(bits) => {
                if j as usize >= bits.len() {
                    bits.grow(n.max(j as usize + 1));
                }
                return !bits.put(j as usize);
            }
        }
        true
    }

    fn bits(ids: impl Iterator<Item = u32>, n: usize) -> Self {
        let mut bits = FixedBitSet::with_capacity(n);
        for j in ids {
            if j as usize >= bits.len() {
                bits.grow(j as usize + 1);
            }
            bits.insert(j as usize);
        }
        Row::Bits(bits)
    }

    #[inline]
    pub(crate) fn contains(&self, j: u32) -> bool {
        self.as_ref().contains(j)
    }

    pub(crate) fn len(&self) -> usize {
        match self {
            Row::Short(ids) => ids.len(),
            Row::Hash(ids) => ids.len(),
            Row::Bits(bits) => bits.count_ones(..),
        }
    }

    #[inline]
    pub(crate) fn as_ref(&self) -> RowRef<'_> {
        match self {
            Row::Short(ids) => RowRef::Short(ids),
            Row::Hash(ids) => RowRef::Hash(ids),
            Row::Bits(bits) => RowRef::Bits(bits.as_slice()),
        }
    }
}

/// Borrowed view of a [`Row`], or of a row of a dense matrix.
#[derive(Clone, Copy)]
pub(crate) enum RowRef<'a> {
    Short(&'a [u32]),
    Hash(&'a hashbrown::HashSet<u32>),
    Bits(&'a [usize]),
}

const WORD: usize = usize::BITS as usize;

impl RowRef<'_> {
    #[inline]
    pub(crate) fn contains(&self, j: u32) -> bool {
        match self {
            RowRef::Short(ids) => ids.binary_search(&j).is_ok(),
            RowRef::Hash(ids) => ids.contains(&j),
            RowRef::Bits(words) => words
                .get(j as usize / WORD)
                .is_some_and(|w| w >> (j as usize % WORD) & 1 != 0),
        }
    }

    /// The members that are in none of the `minus` rows, **ascending**.
    pub(crate) fn minus(&self, minus: &[RowRef<'_>]) -> Vec<u32> {
        let keep = |j: &u32| !minus.iter().any(|m| m.contains(*j));
        match self {
            RowRef::Short(ids) => ids.iter().copied().filter(keep).collect(),
            RowRef::Hash(ids) => {
                let mut out: Vec<u32> = ids.iter().copied().filter(keep).collect();
                out.sort_unstable();
                out
            }
            RowRef::Bits(words) => {
                let mut out = Vec::new();
                // Bitsets subtract a block of words at a time: most differences are
                // empty, so a block is only looked into when something is left.
                for (bi, block) in words.chunks(BLOCK).enumerate() {
                    let mut left = [0usize; BLOCK];
                    left[..block.len()].copy_from_slice(block);
                    let from = bi * BLOCK;
                    for m in minus {
                        let RowRef::Bits(sub) = m else { continue };
                        if let Some(sub) = sub.get(from..from + BLOCK) {
                            for (l, s) in left.iter_mut().zip(sub) {
                                *l &= !s;
                            }
                        } else {
                            for (l, s) in left.iter_mut().zip(sub.iter().skip(from)) {
                                *l &= !s;
                            }
                        }
                    }
                    if left.iter().fold(0, |a, w| a | w) == 0 {
                        continue;
                    }
                    for (wi, mut w) in left.into_iter().enumerate() {
                        while w != 0 {
                            let j = (from + wi) * WORD + w.trailing_zeros() as usize;
                            out.push(u32::try_from(j).expect("id fits in u32"));
                            w &= w - 1;
                        }
                    }
                }
                if minus.iter().any(|m| !matches!(m, RowRef::Bits(_))) {
                    out.retain(keep);
                }
                out
            }
        }
    }
}

const BLOCK: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// Every form, across both promotions and a growing universe, against a `BTreeSet`:
    /// insert newness, membership, length, order, and differences between any two forms.
    #[test]
    fn rows_behave_like_ordered_sets_in_every_form() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move |below: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            u32::try_from(seed % u64::from(below)).expect("fits")
        };
        // (ids drawn, universe, bits_below): stays short; hash; hash then bits; bits at once.
        let shapes = [
            (40, 9_000, 0),
            (90, 100_000, 0),
            (400, 9_000, 0),
            (300, 9_000, 50_000),
        ];
        let mut rows: Vec<(Row, BTreeSet<u32>)> = Vec::new();
        for (count, n, bits_below) in shapes {
            let (mut row, mut want) = (Row::default(), BTreeSet::new());
            for k in 0..count {
                // The universe grows while the row does, as with runtime synthetics.
                let now = n / 2 + n / 2 * (k + 1) / count;
                let j = next(now);
                assert_eq!(row.insert(j, now as usize, bits_below), want.insert(j));
                assert!(!row.insert(j, now as usize, bits_below));
            }
            assert_eq!(row.len(), want.len());
            rows.push((row, want));
        }
        assert!(matches!(rows[0].0, Row::Short(_)));
        assert!(matches!(rows[1].0, Row::Hash(_)));
        assert!(matches!(rows[2].0, Row::Bits(_)));
        assert!(matches!(rows[3].0, Row::Bits(_)));
        for (a, sa) in &rows {
            assert!((0..9_100).all(|j| a.contains(j) == sa.contains(&j)));
            assert!(!a.contains(u32::MAX));
            assert!(a.as_ref().minus(&[]).iter().eq(sa));
            for (b, sb) in &rows {
                for (c, sc) in &rows {
                    let want: Vec<u32> = sa
                        .iter()
                        .copied()
                        .filter(|j| !sb.contains(j) && !sc.contains(j))
                        .collect();
                    assert_eq!(a.as_ref().minus(&[b.as_ref(), c.as_ref()]), want);
                }
                // Something is left: remove only part of `a`.
                let mut part = b.clone();
                for &j in sa.iter().step_by(2) {
                    part.insert(j, 100_000, 0);
                }
                let want: Vec<u32> = sa.iter().copied().filter(|j| !part.contains(*j)).collect();
                assert_eq!(a.as_ref().minus(&[part.as_ref()]), want);
            }
        }
    }
}
