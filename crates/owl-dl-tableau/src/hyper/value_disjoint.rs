//! Class disjointness that follows from functional roles, kept by value.
//!
//! `T1 ⊑ ∃r.{a}`, `T2 ⊑ ∃r.{b}`, `r` functional and `a ≠ b` asserted give `T1 ⊓ T2 ⊑ ⊥`.
//! Listing those pairs as `T1(X) ∧ T2(X) → ⊥` clauses is quadratic in the classes that
//! force a value: `ore_ont_10621` has 141,557,945 of them, from 11 roles and 85
//! individuals. [`ValueDisjoint`] stores what each class forces instead, and answers
//! whether two classes are such a pair.
//!
//! The engine asks at the place where the listed clauses fired, and takes the same
//! partner (the smallest class index), so the clash and its dep-set are the ones the
//! clauses gave.

use owl_dl_core::ir::{ClassId, RoleId};
use smallvec::SmallVec;
use std::collections::HashMap;

/// Work (values and partners visited) up to which [`ValueDisjoint::build`] counts each
/// class's distinct partners exactly. Past it, a partner reached through two roles is
/// counted twice. Only search budgets read the count.
const EXACT_DEGREE_WORK: u64 = 1 << 22;

/// See the module doc.
#[derive(Debug, Clone, Default)]
pub struct ValueDisjoint {
    /// `keys[start[c]..start[c + 1]]` is what class `c` forces.
    start: Vec<u32>,
    /// `(role, value)`, sorted within a class; `value` indexes `axioms`.
    keys: Vec<(u32, u32)>,
    /// Per value, the `DifferentIndividuals` axioms that name it, ascending. Two values
    /// are distinct iff they share one.
    axioms: Vec<SmallVec<[u32; 1]>>,
    /// Per class, how many classes it is disjoint with (see [`EXACT_DEGREE_WORK`]).
    degree: Vec<u32>,
    /// Half the sum of `degree`.
    pairs: usize,
}

impl ValueDisjoint {
    /// `facts` are `(class, role, individual)` for `class ⊑ ∃role.{individual}`; the
    /// caller passes only FUNCTIONAL roles. Each member of `different` is the individuals
    /// of one `DifferentIndividuals` axiom.
    #[must_use]
    pub fn build(
        facts: impl IntoIterator<Item = (ClassId, RoleId, u32)>,
        different: &[Vec<u32>],
    ) -> Self {
        let mut value_of: HashMap<u32, u32> = HashMap::new();
        let mut axioms: Vec<SmallVec<[u32; 1]>> = Vec::new();
        for (ax, inds) in different.iter().enumerate() {
            let ax = u32::try_from(ax).expect("axiom count fits u32");
            for &ind in inds {
                let v = *value_of.entry(ind).or_insert_with(|| {
                    axioms.push(SmallVec::new());
                    u32::try_from(axioms.len() - 1).expect("value count fits u32")
                });
                let list = &mut axioms[v as usize];
                if list.last() != Some(&ax) {
                    list.push(ax);
                }
            }
        }
        // An individual in no axiom is distinct from nothing: its facts give no pair.
        let mut rows: Vec<(u32, u32, u32)> = facts
            .into_iter()
            .filter_map(|(c, r, ind)| Some((c.index(), r.index(), *value_of.get(&ind)?)))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let classes = rows.last().map_or(0, |&(c, ..)| c as usize + 1);
        let mut start = vec![0u32; classes + 1];
        for &(c, ..) in &rows {
            start[c as usize + 1] += 1;
        }
        for c in 0..classes {
            start[c + 1] += start[c];
        }
        let mut this = Self {
            start,
            keys: rows.iter().map(|&(_, r, v)| (r, v)).collect(),
            axioms,
            degree: Vec::new(),
            pairs: 0,
        };
        this.degree = this.degrees(&rows);
        this.pairs = this.degree.iter().map(|&n| n as usize).sum::<usize>() / 2;
        this
    }

    fn degrees(&self, rows: &[(u32, u32, u32)]) -> Vec<u32> {
        // role -> value -> the classes forcing it
        let mut by_role: HashMap<u32, HashMap<u32, Vec<u32>>> = HashMap::new();
        for &(c, r, v) in rows {
            let by_value = by_role.entry(r).or_default();
            by_value.entry(v).or_default().push(c);
        }
        // Per (role, value), the partners it gives, by counting within each axiom.
        let mut reach: HashMap<(u32, u32), u64> = HashMap::new();
        for (&r, by_value) in &by_role {
            let mut in_axiom: HashMap<u32, u64> = HashMap::new();
            for (&v, classes) in by_value {
                for &ax in &self.axioms[v as usize] {
                    *in_axiom.entry(ax).or_default() += classes.len() as u64;
                }
            }
            let all: u64 = by_value.values().map(|classes| classes.len() as u64).sum();
            for (&v, classes) in by_value {
                let own = classes.len() as u64;
                let n = self.axioms[v as usize].iter().map(|ax| in_axiom[ax] - own);
                // Axioms that share more than `v` count a partner once each.
                reach.insert((r, v), n.sum::<u64>().min(all - own));
            }
        }
        let work: u64 = rows
            .iter()
            .map(|&(_, r, v)| reach[&(r, v)] + by_role[&r].len() as u64)
            .sum();
        let mut partners: Vec<u32> = Vec::new();
        (0..self.start.len() - 1)
            .map(|c| {
                let keys = self.keys_of(u32::try_from(c).expect("class index fits u32"));
                let n = if work <= EXACT_DEGREE_WORK {
                    partners.clear();
                    for &(r, v) in keys {
                        for (&w, classes) in &by_role[&r] {
                            if self.distinct(v, w) {
                                partners.extend(classes.iter().filter(|&&d| d as usize != c));
                            }
                        }
                    }
                    partners.sort_unstable();
                    partners.dedup();
                    partners.len() as u64
                } else {
                    keys.iter().map(|k| reach[k]).sum()
                };
                u32::try_from(n).unwrap_or(u32::MAX)
            })
            .collect()
    }

    #[inline]
    fn keys_of(&self, c: u32) -> &[(u32, u32)] {
        let c = c as usize;
        match (self.start.get(c), self.start.get(c + 1)) {
            (Some(&lo), Some(&hi)) => &self.keys[lo as usize..hi as usize],
            _ => &[],
        }
    }

    /// Whether some axiom asserts that values `v` and `w` differ.
    fn distinct(&self, v: u32, w: u32) -> bool {
        let other = &self.axioms[w as usize];
        let mut rest = other.iter().peekable();
        v != w
            && self.axioms[v as usize].iter().any(|ax| {
                while rest.next_if(|&at| at < ax).is_some() {}
                rest.peek() == Some(&ax)
            })
    }

    /// Whether class `c` forces a value at all; if not, it is in no pair.
    #[inline]
    #[must_use]
    pub fn forces_value(&self, c: u32) -> bool {
        !self.keys_of(c).is_empty()
    }

    /// Whether classes `a` and `b` force distinct values on one role.
    #[inline]
    #[must_use]
    pub fn disjoint(&self, a: u32, b: u32) -> bool {
        let (ka, kb) = (self.keys_of(a), self.keys_of(b));
        if a == b || ka.is_empty() || kb.is_empty() {
            return false;
        }
        ka.iter().any(|&(r, v)| {
            let from = kb.partition_point(|&(s, _)| s < r);
            kb[from..]
                .iter()
                .take_while(|&&(s, _)| s == r)
                .any(|&(_, w)| self.distinct(v, w))
        })
    }

    /// The smallest class in `labels` disjoint with `c`.
    #[must_use]
    pub fn first_partner(&self, c: ClassId, labels: &[ClassId]) -> Option<ClassId> {
        if !self.forces_value(c.index()) {
            return None;
        }
        labels
            .iter()
            .copied()
            .filter(|d| self.disjoint(c.index(), d.index()))
            .min_by_key(|d| d.index())
    }

    /// How many classes `c` is disjoint with: the clauses a pair list would have woken on
    /// `c`. For search budgets only (see [`EXACT_DEGREE_WORK`]).
    #[must_use]
    pub fn degree(&self, c: u32) -> usize {
        self.degree.get(c as usize).map_or(0, |&n| n as usize)
    }

    /// How many clauses a pair list would have had, from [`Self::degree`].
    #[must_use]
    pub fn pair_count(&self) -> usize {
        self.pairs
    }

    /// Whether no two classes are disjoint.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pairs == 0
    }

    /// Stored entries, for the size tests.
    #[must_use]
    pub fn stored_entries(&self) -> usize {
        self.start.len()
            + self.keys.len()
            + self.degree.len()
            + self.axioms.iter().map(SmallVec::len).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    type Fact = (ClassId, RoleId, u32);

    /// The pair list this structure replaced, as `HyperCache::build` computed it.
    fn listed_pairs(facts: &[Fact], different: &[Vec<u32>]) -> HashSet<(u32, u32)> {
        let mut distinct: HashSet<(u32, u32)> = HashSet::new();
        for inds in different {
            for i in 0..inds.len() {
                for j in (i + 1)..inds.len() {
                    distinct.insert((inds[i], inds[j]));
                    distinct.insert((inds[j], inds[i]));
                }
            }
        }
        let mut by_role: HashMap<RoleId, HashMap<u32, Vec<ClassId>>> = HashMap::new();
        for &(c, r, ind) in facts {
            by_role
                .entry(r)
                .or_default()
                .entry(ind)
                .or_default()
                .push(c);
        }
        let mut pairs = HashSet::new();
        for by_ind in by_role.values() {
            let entries: Vec<_> = by_ind.iter().collect();
            for a in 0..entries.len() {
                for b in (a + 1)..entries.len() {
                    if !distinct.contains(&(*entries[a].0, *entries[b].0)) {
                        continue;
                    }
                    for &c1 in entries[a].1 {
                        for &c2 in entries[b].1 {
                            if c1 != c2 {
                                pairs.insert((
                                    c1.index().min(c2.index()),
                                    c1.index().max(c2.index()),
                                ));
                            }
                        }
                    }
                }
            }
        }
        pairs
    }

    /// xorshift64*: a fixed sequence, so a failure names its seed.
    struct Rng(u64);
    impl Rng {
        fn below(&mut self, n: u32) -> u32 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            u32::try_from((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % u64::from(n))
                .expect("below a u32")
        }
    }

    fn fact(c: u32, r: u32, i: u32) -> Fact {
        (ClassId::new(c), RoleId::new(r), i)
    }

    #[test]
    fn agrees_with_the_pair_list_on_random_inputs() {
        const CLASSES: u32 = 24;
        let (mut some, mut none, mut unasserted) = (0usize, 0usize, 0usize);
        for seed in 1..=600u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let (roles, inds) = (1 + rng.below(4), 2 + rng.below(9));
            let n = rng.below(40);
            let facts: Vec<Fact> = (0..n)
                .map(|_| fact(rng.below(CLASSES), rng.below(roles), rng.below(inds)))
                .collect();
            // Axioms may overlap, repeat a member, or leave individuals out.
            let different: Vec<Vec<u32>> = (0..rng.below(4))
                .map(|_| (0..2 + rng.below(4)).map(|_| rng.below(inds)).collect())
                .collect();
            let want = listed_pairs(&facts, &different);
            let got = ValueDisjoint::build(facts.iter().copied(), &different);
            for a in 0..CLASSES + 2 {
                let mut degree = 0;
                for b in 0..CLASSES + 2 {
                    let listed = want.contains(&(a.min(b), a.max(b)));
                    assert_eq!(got.disjoint(a, b), listed, "seed {seed}: {a} vs {b}");
                    degree += usize::from(listed);
                }
                assert_eq!(got.degree(a), degree, "seed {seed}: degree of {a}");
                let labels: Vec<ClassId> = (0..CLASSES).rev().map(ClassId::new).collect();
                let first = (0..CLASSES).find(|&b| want.contains(&(a.min(b), a.max(b))));
                assert_eq!(
                    got.first_partner(ClassId::new(a), &labels)
                        .map(ClassId::index),
                    first,
                    "seed {seed}: first partner of {a}"
                );
            }
            assert_eq!(got.pair_count(), want.len(), "seed {seed}");
            assert_eq!(got.is_empty(), want.is_empty(), "seed {seed}");
            some += usize::from(!want.is_empty());
            none += usize::from(want.is_empty());
            unasserted += usize::from(different.is_empty() && !facts.is_empty());
        }
        assert!(
            some > 100 && none > 50 && unasserted > 50,
            "the generator must reach both outcomes: {some} {none} {unasserted}"
        );
    }

    /// 3,000 classes over 1,000 values are 4,495,500 pairs. Counts entries, not time.
    #[test]
    fn storage_is_linear_in_the_facts() {
        let facts = (0..3000).map(|c| fact(c, 0, c % 1000));
        let vd = ValueDisjoint::build(facts, &[(0..1000).collect()]);
        assert_eq!(vd.pair_count(), (3000 * 3000 - 1000 * 9) / 2);
        assert!(vd.stored_entries() < 12_000, "{}", vd.stored_entries());
        assert!(vd.disjoint(0, 1) && !vd.disjoint(0, 1000));
    }

    /// Past the exact-count bound a partner on two roles counts twice: never fewer.
    #[test]
    fn a_large_family_never_undercounts_partners() {
        let facts = (0..3000).flat_map(|c| [fact(c, 0, c % 3), fact(c, 1, c % 3)]);
        let vd = ValueDisjoint::build(facts, &[vec![0, 1, 2]]);
        assert_eq!(vd.degree(0), 4000);
    }

    /// An engine holding the table runs the same search as one whose clause set lists the
    /// pairs: same verdict, same counters, same root labels.
    #[test]
    fn overlapping_axioms_do_not_multiply_the_partners() {
        // 1,500 classes force individual 0 and 1,500 force 1, asserted distinct 17 times.
        let facts = (0..3_000).map(|c| fact(c, 0, c % 2));
        let different: Vec<Vec<u32>> = (2..19).map(|other| vec![0, 1, other]).collect();
        let values = ValueDisjoint::build(facts, &different);
        assert_eq!(values.degree(0), 1_500);
        assert_eq!(values.pair_count(), 1_500 * 1_500);
    }

    #[test]
    fn the_engine_searches_as_with_listed_clauses() {
        use crate::hyper::{HyperEngine, HyperResult};
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_core::ir::Role;
        const CLASSES: u32 = 14;
        let root = ClassId::new(CLASSES);
        let class = |c: u32| Atom::Class(ClassId::new(c), X);
        let clause = |body, head| DlClause { body, head };
        let (mut unsat, mut sat, mut decided_by_values) = (0usize, 0usize, 0usize);
        for seed in 1..=1500u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let mut base = Vec::new();
            for _ in 0..8 + rng.below(10) {
                let body = vec![class(rng.below(CLASSES))];
                let role = Role::named(RoleId::new(rng.below(2)));
                let filler = ClassId::new(rng.below(CLASSES));
                let head = match rng.below(6) {
                    0 | 1 => vec![class(rng.below(CLASSES))],
                    2 | 3 => (0..3).map(|_| class(rng.below(CLASSES))).collect(),
                    4 => vec![Atom::Exists(role, filler, X)],
                    _ => vec![Atom::AtMost(role, None, 1 + rng.below(2), X)],
                };
                base.push(clause(body, head));
            }
            let facts: Vec<Fact> = (0..10)
                .map(|_| fact(rng.below(CLASSES), rng.below(2), rng.below(4)))
                .collect();
            let different = vec![vec![0, 1, 2], vec![2, 3]];
            let mut extras: Vec<DlClause> = (0..3)
                .map(|_| clause(vec![Atom::Class(root, X)], vec![class(rng.below(CLASSES))]))
                .collect();
            extras.push(clause(
                vec![Atom::Class(root, X), class(rng.below(CLASSES))],
                vec![],
            ));

            let mut pairs: Vec<_> = listed_pairs(&facts, &different).into_iter().collect();
            pairs.sort_unstable();
            let at = base.len();
            let listed: Vec<DlClause> = base
                .iter()
                .cloned()
                .chain(
                    pairs
                        .iter()
                        .map(|&(a, b)| clause(vec![class(a), class(b)], vec![])),
                )
                .chain(extras.iter().cloned())
                .collect();
            let bare: Vec<DlClause> = base.into_iter().chain(extras).collect();
            let values = std::sync::Arc::new(ValueDisjoint::build(facts, &different));
            let run = |mut e: HyperEngine<'_>| {
                if seed % 2 == 0 {
                    e = e.with_semantic_branching();
                }
                if seed % 3 == 0 {
                    e = e.with_mrv_ordering();
                }
                if seed % 5 != 0 {
                    e = e.with_double_blocking().with_precise_card_deps();
                }
                let result = e.decide(64);
                let mut stats = e.stats();
                stats.match_attempts = 0; // counts clauses tried, which is the saving
                (result, stats, e.root_labels().to_vec())
            };
            let want = run(HyperEngine::new(&listed, root));
            let got = run(HyperEngine::new(&bare, root).with_value_disjoint(values, at));
            assert_eq!(got, want, "seed {seed}");
            unsat += usize::from(want.0 == HyperResult::Unsat);
            sat += usize::from(want.0 == HyperResult::Sat);
            let without = run(HyperEngine::new(&bare, root)).0;
            decided_by_values += usize::from(without != want.0);
        }
        assert!(
            unsat > 100 && sat > 100 && decided_by_values > 50,
            "the inputs must reach both verdicts and depend on the values: \
             {unsat} {sat} {decided_by_values}"
        );
    }
}
