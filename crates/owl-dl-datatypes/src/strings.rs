//! #722 stage 3b: the string bucket over string-language keys ([`StrRange`]).
//!
//! `Top` and `Set` are the finite-set domain, and their arms call [`FiniteSet`]'s code, so
//! a file without a language key counts exactly as before. `Lang` is a string-language key
//! (PR2a/PR2b), related through the budgeted operations of `owl_dl_core::string_lang`.
//! `Unknown` is a product the check budget cut (B1): never empty, no capacity, a subset of
//! nothing and nothing a subset of it, never disjoint. Every operation is therefore
//! refute-only: a cut can only lose a clash.
//!
//! A per-ontology [`StrCheck`] rides in every `Lang` range: one is made per range map, and
//! every clone of the map (one per tableau) shares it. It holds the memo of relation
//! results and the count of distinct products the budget cut, the
//! `string_check_incomplete` signal. Each product runs on a fresh budget of
//! [`StrCheck::units`], so a result depends only on the operands' contents and the units:
//! the memo changes speed, never an answer.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use owl_dl_core::StrSet;
use owl_dl_core::string_lang::{StrCount, StrWork};

use crate::{FiniteSet, ValueRange};

/// The default work units of one check-time product (`RUSTDL_STRING_CHECK_WORK`).
/// A typical relation costs 10³–10⁵ units, so this is milliseconds.
pub const STRING_CHECK_WORK_DEFAULT: u64 = 2_000_000;

/// `RUSTDL_STRING_CHECK_WORK`: the work units of one check-time product. Default
/// [`STRING_CHECK_WORK_DEFAULT`]; a non-number falls back to it.
#[must_use]
pub fn string_check_work() -> u64 {
    std::env::var("RUSTDL_STRING_CHECK_WORK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(STRING_CHECK_WORK_DEFAULT)
}

/// `RUSTDL_STRING_LANG_COUNT`: **default ON**, `=0` reverts (#722 stage 3b). Read by the
/// reasoner (language keys enter the range map, conjunction routing) and by the tableau
/// (the per-node string conjunction check, `Set`-only keys included), so `=0` reverts
/// both to stage 2. Re-exported as `owl_dl_reasoner::string_lang_count_enabled`.
#[must_use]
pub fn string_lang_count_enabled() -> bool {
    std::env::var_os("RUSTDL_STRING_LANG_COUNT").is_none_or(|v| v != "0")
}

/// Memo capacity; past it results are recomputed (they are deterministic).
const MEMO_CAP: usize = 4_096;

#[derive(Clone, Debug)]
enum Memo {
    Bool(Option<bool>),
    Count(Option<StrCount>),
    Set(Option<StrSet>),
}

/// The per-ontology string check context: memo and cut counter (see the module doc).
#[derive(Debug)]
pub struct StrCheck {
    units: u64,
    memo: Mutex<HashMap<String, Memo>>,
    capped: Mutex<HashSet<String>>,
}

impl StrCheck {
    /// A context with `units` work units per product.
    #[must_use]
    pub fn new(units: u64) -> Arc<Self> {
        Arc::new(Self {
            units,
            memo: Mutex::new(HashMap::new()),
            capped: Mutex::new(HashSet::new()),
        })
    }

    /// The work units of one product.
    #[must_use]
    pub fn units(&self) -> u64 {
        self.units
    }

    /// How many distinct products the budget cut (`string_check_incomplete`).
    #[must_use]
    pub fn incomplete(&self) -> u64 {
        self.capped.lock().map_or(0, |c| c.len() as u64)
    }

    /// The memo keys of the products the budget cut, to count distinct cuts across
    /// several contexts.
    #[must_use]
    pub fn capped_keys(&self) -> Vec<String> {
        self.capped
            .lock()
            .map(|c| c.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn run(&self, key: String, cut: impl Fn(&Memo) -> bool, f: impl FnOnce(u64) -> Memo) -> Memo {
        if let Some(m) = self.memo.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return m;
        }
        let m = f(self.units);
        if cut(&m)
            && let Ok(mut c) = self.capped.lock()
        {
            c.insert(key.clone());
        }
        if let Ok(mut memo) = self.memo.lock()
            && memo.len() < MEMO_CAP
        {
            memo.insert(key, m.clone());
        }
        m
    }

    fn bool_op(
        &self,
        tag: &str,
        keys: &[String],
        f: impl FnOnce(&mut StrWork) -> Option<bool>,
    ) -> Option<bool> {
        let key = format!("{tag}\u{1}{}", keys.join("\u{1}"));
        match self.run(
            key,
            |m| matches!(m, Memo::Bool(None)),
            |u| Memo::Bool(f(&mut StrWork::new(u))),
        ) {
            Memo::Bool(b) => b,
            _ => None,
        }
    }

    /// Whether `⋂ pos ∖ ⋃ neg` is empty; `None` (and counted) on a cut. Operands are
    /// sorted by content inside `is_empty_in`; the memo key is sorted the same way.
    #[must_use]
    pub fn is_empty(&self, pos: &[&StrSet], neg: &[&StrSet]) -> Option<bool> {
        let mut p: Vec<String> = pos.iter().map(|s| s.content_key()).collect();
        let mut n: Vec<String> = neg.iter().map(|s| s.content_key()).collect();
        p.sort();
        n.sort();
        p.push("\u{2}".to_string());
        p.extend(n);
        self.bool_op("empty", &p, |w| {
            owl_dl_core::string_lang::is_empty_in(pos, neg, w)
        })
    }
}

/// A string-bucket range: see the module doc.
#[derive(Clone, Debug)]
pub enum StrRange {
    /// Every string.
    Top,
    /// A finite enumeration.
    Set(BTreeSet<String>),
    /// A string-language key (always `StrSet::Lang`), with its ontology's check context.
    Lang(StrSet, Arc<StrCheck>),
    /// A product the check budget cut: content unknown.
    Unknown,
}

impl PartialEq for StrRange {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (StrRange::Top, StrRange::Top) | (StrRange::Unknown, StrRange::Unknown) => true,
            (StrRange::Set(a), StrRange::Set(b)) => a == b,
            (StrRange::Lang(a, _), StrRange::Lang(b, _)) => a == b,
            _ => false,
        }
    }
}
impl Eq for StrRange {}

impl StrRange {
    /// The finite-set view, for `Top` and `Set` only.
    fn finite(&self) -> Option<FiniteSet<String>> {
        match self {
            StrRange::Top => Some(FiniteSet::Top),
            StrRange::Set(s) => Some(FiniteSet::Set(s.clone())),
            StrRange::Lang(..) | StrRange::Unknown => None,
        }
    }

    fn from_finite(f: FiniteSet<String>) -> Self {
        match f {
            FiniteSet::Top => StrRange::Top,
            FiniteSet::Set(s) => StrRange::Set(s),
        }
    }

    /// A `StrSet` from core, with `ctx` for a language key.
    #[must_use]
    pub fn from_strset(s: StrSet, ctx: &Arc<StrCheck>) -> Self {
        match s {
            StrSet::Top => StrRange::Top,
            StrSet::Set(m) => StrRange::Set(m),
            l @ StrSet::Lang(_) => StrRange::Lang(l, Arc::clone(ctx)),
        }
    }

    /// The core `StrSet` of a `Top`, `Set` or `Lang` range; `None` for `Unknown`.
    #[must_use]
    pub fn as_strset(&self) -> Option<StrSet> {
        match self {
            StrRange::Top => Some(StrSet::Top),
            StrRange::Set(m) => Some(StrSet::Set(m.clone())),
            StrRange::Lang(l, _) => Some(l.clone()),
            StrRange::Unknown => None,
        }
    }

    /// The check context of a `Lang` range.
    #[must_use]
    pub fn ctx(&self) -> Option<&Arc<StrCheck>> {
        match self {
            StrRange::Lang(_, c) => Some(c),
            _ => None,
        }
    }

    /// Whether this is a non-`Top` key (`Set` or `Lang`): one that can empty a conjunction.
    #[must_use]
    pub fn is_proper(&self) -> bool {
        matches!(self, StrRange::Set(_) | StrRange::Lang(..))
    }

    /// The members of `set` that may lie in the language `l`: a member outside XML
    /// `Char` is kept (never concluded from, #728 N1).
    fn filter(set: &BTreeSet<String>, l: &StrSet) -> BTreeSet<String> {
        set.iter()
            .filter(|w| l.member(w) != Some(false))
            .cloned()
            .collect()
    }
}

impl ValueRange for StrRange {
    fn is_empty(&self) -> bool {
        match self {
            StrRange::Set(s) => s.is_empty(),
            // A key is never empty after PR2a's normalisation; `Unknown` is never empty (B1).
            StrRange::Top | StrRange::Lang(..) | StrRange::Unknown => false,
        }
    }

    #[allow(clippy::many_single_char_names)] // the operand pairs of the match arms
    fn intersect(&self, other: &Self) -> Self {
        match (self, other) {
            (StrRange::Unknown, _) | (_, StrRange::Unknown) => StrRange::Unknown,
            (StrRange::Top, x) | (x, StrRange::Top) => x.clone(),
            (StrRange::Set(s), StrRange::Lang(l, _)) | (StrRange::Lang(l, _), StrRange::Set(s)) => {
                StrRange::Set(Self::filter(s, l))
            }
            (StrRange::Lang(a, ctx), StrRange::Lang(b, _)) => {
                // `intersect_in` compiles the product from its merged spec under the key
                // compile budget (stage 2b's conversion-time cap), not under this
                // context's `RUSTDL_STRING_CHECK_WORK` units, which charge only the walk.
                // A product over the compile cap is `Unknown` (B1), never empty.
                let mut specs = [a.content_key(), b.content_key()];
                specs.sort();
                let key = format!("meet\u{1}{}", specs.join("\u{1}"));
                let meet = ctx.run(
                    key,
                    |memo| matches!(memo, Memo::Set(None)),
                    |units| Memo::Set(a.intersect_in(b, &mut StrWork::new(units))),
                );
                match meet {
                    Memo::Set(Some(s)) => StrRange::from_strset(s, ctx),
                    _ => StrRange::Unknown,
                }
            }
            (x, y) => match (x.finite(), y.finite()) {
                (Some(a), Some(b)) => StrRange::from_finite(a.intersect(&b)),
                _ => StrRange::Unknown,
            },
        }
    }

    fn subset_of(&self, other: &Self) -> bool {
        match (self, other) {
            // B1: `Unknown` is a subset of nothing, and nothing is a subset of it.
            (StrRange::Unknown, _) | (_, StrRange::Unknown) => false,
            (_, StrRange::Top) => true,
            (StrRange::Top, _) => false,
            (StrRange::Set(a), StrRange::Set(b)) => a.is_subset(b),
            (StrRange::Set(a), StrRange::Lang(l, _)) => a.iter().all(|w| l.member(w) == Some(true)),
            (StrRange::Lang(a, ctx), b @ (StrRange::Set(_) | StrRange::Lang(..))) => {
                let Some(bs) = b.as_strset() else {
                    return false;
                };
                ctx.bool_op("sub", &[a.content_key(), bs.content_key()], |w| {
                    a.subset_in(&bs, w)
                })
                .unwrap_or(false)
            }
        }
    }

    fn capacity(&self) -> Option<u128> {
        match self {
            StrRange::Set(s) => Some(s.len() as u128),
            StrRange::Top | StrRange::Unknown => None,
            StrRange::Lang(l, ctx) => {
                let key = format!("count\u{1}{}", l.content_key());
                match ctx.run(
                    key,
                    |m| matches!(m, Memo::Count(None)),
                    |u| Memo::Count(l.count_in(&mut StrWork::new(u))),
                ) {
                    Memo::Count(Some(StrCount::Finite(n))) => Some(u128::from(n)),
                    _ => None,
                }
            }
        }
    }

    fn universe() -> Self {
        StrRange::Top
    }

    fn disjoint(&self, other: &Self) -> bool {
        match (self, other) {
            // B1: a cut is never disjoint.
            (StrRange::Unknown, _) | (_, StrRange::Unknown) => false,
            (StrRange::Lang(a, ctx), StrRange::Lang(b, _)) => {
                let mut k = [a.content_key(), b.content_key()];
                k.sort();
                ctx.bool_op("disj", &k, |w| a.disjoint_in(b, w))
                    .unwrap_or(false)
            }
            _ => self.intersect(other).is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Card, CardSat, card_sat};
    use proptest::prelude::*;

    /// A language key for `pattern`, through its `DKey` IRI.
    fn lang(pattern: &str, ctx: &Arc<StrCheck>) -> StrRange {
        use std::fmt::Write as _;
        let hex = pattern.bytes().fold(String::new(), |mut o, b| {
            let _ = write!(o, "{b:02x}");
            o
        });
        let iri = format!("urn:rustdl-dkey:str:~0-*.{hex}");
        let s = owl_dl_core::decode_string_dkey(&iri).expect("a language key");
        assert!(
            matches!(s, StrSet::Lang(_)),
            "{pattern} is not a language key"
        );
        StrRange::from_strset(s, ctx)
    }

    fn set(words: &[&str]) -> StrRange {
        StrRange::Set(words.iter().map(|w| (*w).to_string()).collect())
    }

    /// B1: `Unknown` is never empty, has no capacity, is a subset of nothing (not even
    /// `Top`), nothing is a subset of it (not even `∅`), and it is never disjoint.
    #[test]
    fn unknown_is_never_concluded_from() {
        let u = StrRange::Unknown;
        assert!(!u.is_empty());
        assert_eq!(u.capacity(), None);
        assert!(!u.subset_of(&StrRange::Top));
        assert!(!u.subset_of(&u));
        assert!(!set(&[]).subset_of(&u));
        assert!(!StrRange::Top.subset_of(&u));
        assert!(!u.disjoint(&set(&[])));
        assert!(!set(&["a"]).disjoint(&u));
        assert_eq!(u.intersect(&StrRange::Top), StrRange::Unknown);
        assert_eq!(set(&["a"]).intersect(&u), StrRange::Unknown);
    }

    /// N1u: a limit whose range is unknown counts nothing, and an unknown filter
    /// narrows a demand to unknown, which no rule refutes. "ab" and "cd" are outside
    /// `[x-z][a-z]*`: unsatisfiable would be a false clash.
    #[test]
    fn n1u_an_unknown_range_never_clashes() {
        let ctx = StrCheck::new(STRING_CHECK_WORK_DEFAULT);
        let d = || vec![Card::new(set(&["ab", "cd"]), 2)];
        let l = lang("[x-z][a-z]*", &ctx);
        assert_eq!(
            card_sat(None, &d(), &[Card::new(l.clone(), 1)]),
            CardSat::Sat
        );
        assert_eq!(
            card_sat(None, &d(), &[Card::new(StrRange::Unknown, 1)]),
            CardSat::Sat
        );
        assert_eq!(
            card_sat(Some(StrRange::Unknown), &d(), &[Card::new(l, 1)]),
            CardSat::Sat
        );
        // The control: the same demand under a limit that holds both values clashes.
        assert_eq!(
            card_sat(None, &d(), &[Card::new(lang("[a-z]+", &ctx), 1)]),
            CardSat::Unsat
        );
    }

    /// Counting a language, exactly and under a cut; the cut is counted once per product.
    #[test]
    fn capacity_counts_a_language_and_counts_a_cut() {
        let ctx = StrCheck::new(STRING_CHECK_WORK_DEFAULT);
        assert_eq!(lang("[a-z]{2}", &ctx).capacity(), Some(676));
        assert_eq!(lang("[a-z]{1,2}", &ctx).capacity(), Some(702));
        assert_eq!(lang("[a-z]+", &ctx).capacity(), None);
        assert_eq!(ctx.incomplete(), 0);
        let tiny = StrCheck::new(1);
        let l = lang("[a-z]{2}", &tiny);
        assert_eq!(l.capacity(), None, "a cut count is no capacity");
        assert_eq!(l.capacity(), None, "and the memo keeps it");
        assert_eq!(tiny.incomplete(), 1, "one distinct cut product");
    }

    /// `Set ∩ Lang` filters, `Set ⊆ Lang` is membership, and the `Lang` relations are
    /// the core's.
    #[test]
    fn language_relations() {
        let ctx = StrCheck::new(STRING_CHECK_WORK_DEFAULT);
        let a = lang("a[a-z]*", &ctx);
        let z = lang("[a-z]*z", &ctx);
        let az = lang("[a-z]+", &ctx);
        assert_eq!(set(&["ab", "b", "az"]).intersect(&a), set(&["ab", "az"]));
        assert!(set(&["ab", "az"]).subset_of(&a));
        assert!(!set(&["ab", "b"]).subset_of(&a));
        assert!(a.subset_of(&az) && !az.subset_of(&a));
        assert!(!a.disjoint(&z), "they meet at \"az\"");
        assert!(lang("a+", &ctx).disjoint(&lang("b+", &ctx)));
        assert!(!a.intersect(&z).is_empty());
        assert_eq!(ctx.incomplete(), 0);
        // A cut relation is the sound side: not a subset, not disjoint.
        let tiny = StrCheck::new(1);
        assert!(!lang("a[a-z]*", &tiny).subset_of(&lang("[a-z]+", &tiny)));
        assert!(!lang("a+", &tiny).disjoint(&lang("b+", &tiny)));
        assert!(tiny.incomplete() >= 1);
    }

    /// The per-node conjunction: pairwise meets, an empty triple, and a negation.
    #[test]
    fn conjunctions_with_negation() {
        let ctx = StrCheck::new(STRING_CHECK_WORK_DEFAULT);
        let k = |p: &str| lang(p, &ctx).as_strset().expect("key");
        let (a, z, t) = (k("a[a-z]*"), k("[a-z]*z"), k("[b-z][a-z]*[a-y]|[a-z]"));
        assert_eq!(ctx.is_empty(&[&a, &z], &[]), Some(false));
        assert_eq!(ctx.is_empty(&[&a, &z, &t], &[]), Some(true));
        assert_eq!(ctx.is_empty(&[&a], &[&z]), Some(false), "\"ab\"");
        assert_eq!(ctx.is_empty(&[&a], &[&k("[a-z]+")]), Some(true));
        // Polarity is part of the memo key: the same keys the other way round differ.
        assert_eq!(ctx.is_empty(&[&k("[a-z]+")], &[&a]), Some(false));
    }

    fn arb_finite() -> impl Strategy<Value = Option<BTreeSet<String>>> {
        prop::option::of(prop::collection::btree_set("[abc]{0,2}", 0..5))
    }

    fn pair(x: Option<BTreeSet<String>>) -> (StrRange, FiniteSet<String>) {
        match x {
            None => (StrRange::Top, FiniteSet::Top),
            Some(s) => (StrRange::Set(s.clone()), FiniteSet::Set(s)),
        }
    }

    proptest! {
        /// §6(a): on `Top` and `Set`, every trait method and `card_sat` agree with
        /// `FiniteSet`'s, so a file without a language key counts exactly as before.
        #[test]
        fn top_and_set_agree_with_finite_set(
            a in arb_finite(), b in arb_finite(), u in arb_finite(),
            mins in prop::collection::vec((arb_finite(), 0u32..4), 0..4),
            maxs in prop::collection::vec((arb_finite(), 0u32..4), 0..3),
        ) {
            let ((sa, fa), (sb, fb)) = (pair(a), pair(b));
            prop_assert_eq!(sa.is_empty(), fa.is_empty());
            prop_assert_eq!(sa.capacity(), fa.capacity());
            prop_assert_eq!(sa.subset_of(&sb), fa.subset_of(&fb));
            prop_assert_eq!(sa.disjoint(&sb), fa.disjoint(&fb));
            prop_assert_eq!(sa.intersect(&sb), StrRange::from_finite(fa.intersect(&fb)));
            let (su, fu) = pair(u);
            let sm: Vec<Card<StrRange>> =
                mins.iter().map(|(r, n)| Card::new(pair(r.clone()).0, *n)).collect();
            let fm: Vec<Card<FiniteSet<String>>> =
                mins.iter().map(|(r, n)| Card::new(pair(r.clone()).1, *n)).collect();
            let sx: Vec<Card<StrRange>> =
                maxs.iter().map(|(r, n)| Card::new(pair(r.clone()).0, *n)).collect();
            let fx: Vec<Card<FiniteSet<String>>> =
                maxs.iter().map(|(r, n)| Card::new(pair(r.clone()).1, *n)).collect();
            prop_assert_eq!(card_sat(Some(su), &sm, &sx), card_sat(Some(fu), &fm, &fx));
            prop_assert_eq!(
                card_sat(None, &sm, &sx),
                card_sat::<FiniteSet<String>>(None, &fm, &fx)
            );
        }
    }
}
