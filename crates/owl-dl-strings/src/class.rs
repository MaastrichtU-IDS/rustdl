//! Sets of code points as sorted, disjoint, inclusive intervals, and the alphabet Σ.

/// The alphabet Σ: the XML 1.0 `Char` production, which is what OWL 2 strings are made of
/// (OWL 2 Structural Specification §2.3 / §4.3; XML 1.0 §2.2):
/// `#x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] | [#x10000-#x10FFFF]`.
/// A code point outside Σ is in no string value space.
pub const SIGMA: &[(u32, u32)] = &[
    (0x9, 0xA),
    (0xD, 0xD),
    (0x20, 0xD7FF),
    (0xE000, 0xFFFD),
    (0x1_0000, 0x10_FFFF),
];

/// Whether `c` is in Σ.
#[must_use]
pub fn in_sigma(c: u32) -> bool {
    SIGMA.iter().any(|&(lo, hi)| lo <= c && c <= hi)
}

/// Whether every character of `s` is in Σ (so `s` can be an OWL 2 string at all).
#[must_use]
pub fn str_in_sigma(s: &str) -> bool {
    s.chars().all(|c| in_sigma(c as u32))
}

/// A set of code points: sorted, disjoint, non-adjacent inclusive intervals, always a
/// subset of Σ. Adjacent intervals (`hi + 1 == lo`) are merged, so the representation of a
/// set is unique.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct IntervalSet {
    ranges: Vec<(u32, u32)>,
}

impl IntervalSet {
    /// The empty set.
    #[must_use]
    pub fn empty() -> Self {
        Self { ranges: Vec::new() }
    }

    /// Σ itself.
    #[must_use]
    pub fn sigma() -> Self {
        Self::from_ranges(SIGMA.iter().copied())
    }

    /// The set of one code point (empty if it is outside Σ).
    #[must_use]
    pub fn single(c: u32) -> Self {
        Self::range(c, c)
    }

    /// `[lo, hi] ∩ Σ` (empty if `lo > hi`).
    #[must_use]
    pub fn range(lo: u32, hi: u32) -> Self {
        if lo > hi {
            return Self::empty();
        }
        Self::from_ranges([(lo, hi)]).intersect(&Self::sigma_raw())
    }

    fn sigma_raw() -> Self {
        Self {
            ranges: SIGMA.to_vec(),
        }
    }

    /// Normalise arbitrary intervals (sorted, merged). Does not clip to Σ.
    pub(crate) fn from_ranges(it: impl IntoIterator<Item = (u32, u32)>) -> Self {
        let mut v: Vec<(u32, u32)> = it.into_iter().filter(|&(lo, hi)| lo <= hi).collect();
        v.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::with_capacity(v.len());
        for (lo, hi) in v {
            if let Some(last) = out.last_mut()
                && lo <= last.1.saturating_add(1)
            {
                last.1 = last.1.max(hi);
                continue;
            }
            out.push((lo, hi));
        }
        Self { ranges: out }
    }

    /// The intervals.
    #[must_use]
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// Whether `c` is a member.
    #[must_use]
    pub fn contains(&self, c: u32) -> bool {
        // Ranges are sorted: binary search on the lower bound.
        let i = self.ranges.partition_point(|&(lo, _)| lo <= c);
        i > 0 && self.ranges[i - 1].1 >= c
    }

    /// Union.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        Self::from_ranges(self.ranges.iter().chain(&other.ranges).copied())
    }

    /// Intersection.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Self {
        let (a, b) = (&self.ranges, &other.ranges);
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::new();
        while i < a.len() && j < b.len() {
            let lo = a[i].0.max(b[j].0);
            let hi = a[i].1.min(b[j].1);
            if lo <= hi {
                out.push((lo, hi));
            }
            if a[i].1 < b[j].1 {
                i += 1;
            } else {
                j += 1;
            }
        }
        Self::from_ranges(out)
    }

    /// `Σ ∖ self`.
    #[must_use]
    pub fn complement(&self) -> Self {
        Self::sigma_raw().difference(self)
    }

    /// `self ∖ other`.
    #[must_use]
    pub fn difference(&self, other: &Self) -> Self {
        let mut out = Vec::new();
        let mut j = 0;
        for &(lo, hi) in &self.ranges {
            let mut cur = lo;
            while j < other.ranges.len() && other.ranges[j].1 < cur {
                j += 1;
            }
            let mut k = j;
            let mut done = false;
            while k < other.ranges.len() && other.ranges[k].0 <= hi {
                let (olo, ohi) = other.ranges[k];
                if olo > cur {
                    out.push((cur, olo - 1));
                }
                if ohi >= hi {
                    done = true;
                    break;
                }
                cur = ohi + 1;
                k += 1;
            }
            if !done {
                out.push((cur, hi));
            }
        }
        Self::from_ranges(out)
    }

    /// Number of code points in the set.
    #[must_use]
    pub fn len(&self) -> u64 {
        self.ranges
            .iter()
            .map(|&(lo, hi)| u64::from(hi - lo) + 1)
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigma_excludes_controls_surrogates_and_nonchars() {
        let s = IntervalSet::sigma();
        for c in [0x0, 0x8, 0xB, 0xC, 0x1F, 0xD800, 0xDFFF, 0xFFFE, 0xFFFF] {
            assert!(!s.contains(c), "{c:#x}");
        }
        for c in [
            0x9, 0xA, 0xD, 0x20, 0xD7FF, 0xE000, 0xFFFD, 0x1_0000, 0x10_FFFF,
        ] {
            assert!(s.contains(c), "{c:#x}");
        }
        assert_eq!(s.ranges().len(), 5, "0x9-0xA merge, 0xD alone");
    }

    #[test]
    fn set_algebra() {
        let a = IntervalSet::range(0x61, 0x7A); // a-z
        let v = IntervalSet::from_ranges([(0x61, 0x61), (0x65, 0x65), (0x69, 0x69)]);
        let d = a.difference(&v);
        assert!(!d.contains(0x61) && d.contains(0x62) && !d.contains(0x65) && d.contains(0x7A));
        assert_eq!(d.len(), 23);
        assert_eq!(d.union(&v), a);
        assert!(d.intersect(&v).is_empty());
        assert_eq!(a.complement().complement(), a);
        assert_eq!(
            IntervalSet::range(0xD000, 0xE100).len(),
            0xD7FF - 0xD000 + 1 + 0x101
        );
    }
}
