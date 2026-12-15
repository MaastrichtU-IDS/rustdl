//! Property tests of the automata against an independent reference: a direct
//! set-of-positions simulation of the parsed AST (no NFA, no subset construction, no
//! minimisation), evaluated on every string up to length 4 over a small alphabet.

use std::collections::BTreeSet;

use owl_dl_strings::regex::{Ast, parse};
use owl_dl_strings::{Budget, Count, Lang};
use proptest::prelude::*;

/// End positions reachable by matching `ast` from each of `starts`.
fn ends(ast: &Ast, s: &[u32], starts: &BTreeSet<usize>) -> BTreeSet<usize> {
    match ast {
        Ast::Empty => starts.clone(),
        Ast::Class(set) => starts
            .iter()
            .filter(|&&i| i < s.len() && set.contains(s[i]))
            .map(|&i| i + 1)
            .collect(),
        Ast::Concat(v) => v.iter().fold(starts.clone(), |acc, a| ends(a, s, &acc)),
        Ast::Alt(v) => v.iter().flat_map(|a| ends(a, s, starts)).collect(),
        Ast::Repeat { inner, min, max } => {
            let mut cur = starts.clone();
            for _ in 0..*min {
                cur = ends(inner, s, &cur);
            }
            let mut all = cur.clone();
            let mut k = *min;
            loop {
                if max.is_some_and(|m| k >= m) {
                    break;
                }
                let next = ends(inner, s, &cur);
                let grown: BTreeSet<usize> = next.difference(&all).copied().collect();
                all.extend(next.iter().copied());
                // Unbounded: stop at the fixpoint; bounded: keep stepping (positions are
                // finite, so an empty step ends it).
                if grown.is_empty() && max.is_none() || next.is_empty() {
                    break;
                }
                cur = next;
                k += 1;
            }
            all
        }
    }
}

fn reference(ast: &Ast, w: &str) -> bool {
    let s: Vec<u32> = w.chars().map(|c| c as u32).collect();
    ends(ast, &s, &BTreeSet::from([0])).contains(&s.len())
}

/// Every string of length ≤ 4 over {a, b, c, é}: 341 strings.
fn words() -> Vec<String> {
    let alpha = ['a', 'b', 'c', 'é'];
    let mut out = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..4 {
        layer = layer
            .iter()
            .flat_map(|w| alpha.iter().map(move |c| format!("{w}{c}")))
            .collect();
        out.extend(layer.iter().cloned());
    }
    out
}

fn pattern() -> impl Strategy<Value = String> {
    let atom = prop_oneof![
        Just("a".to_owned()),
        Just("b".to_owned()),
        Just("c".to_owned()),
        Just("é".to_owned()),
        Just(".".to_owned()),
        Just("[ab]".to_owned()),
        Just("[^a]".to_owned()),
        Just("[b-é]".to_owned()),
        Just("\\S".to_owned()),
        Just(String::new()),
    ];
    atom.prop_recursive(4, 24, 3, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 2..4).prop_map(|v| v.concat()),
            prop::collection::vec(inner.clone(), 2..4).prop_map(|v| format!("({})", v.join("|"))),
            (
                inner,
                prop_oneof![
                    Just("?"),
                    Just("*"),
                    Just("+"),
                    Just("{0,2}"),
                    Just("{2}"),
                    Just("{1,}"),
                    Just("{0}")
                ]
            )
                .prop_map(|(p, q)| format!("({p}){q}")),
        ]
    })
}

fn lang(p: &str) -> Lang {
    Lang::from_pattern(p, &Budget::default()).unwrap_or_else(|e| panic!("{p}: {e}"))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn membership_matches_the_reference(p in pattern()) {
        let ast = parse(&p).expect("parse");
        let l = lang(&p);
        for w in words() {
            prop_assert_eq!(l.contains(&w), reference(&ast, &w), "{:?} vs {:?}", p, w);
        }
    }

    #[test]
    fn boolean_algebra_matches_the_reference(p in pattern(), q in pattern()) {
        let b = Budget::default();
        let (ap, aq) = (parse(&p).expect("p"), parse(&q).expect("q"));
        let (lp, lq) = (lang(&p), lang(&q));
        let i = lp.intersect(&lq, &b).expect("∩");
        let d = lp.difference(&lq, &b).expect("∖");
        let c = lp.complement(&b).expect("¬");
        let u = lp.dfa().union(lq.dfa(), &b).expect("∪");
        for w in words() {
            let (x, y) = (reference(&ap, &w), reference(&aq, &w));
            prop_assert_eq!(i.contains(&w), x && y);
            prop_assert_eq!(d.contains(&w), x && !y);
            prop_assert_eq!(c.contains(&w), !x);
            prop_assert_eq!(u.accepts(&w), x || y);
        }
        // Inclusion is sound: a reported ⊆ has no enumerated counterexample.
        if lp.is_subset(&lq, &b).expect("⊆") {
            for w in words() {
                prop_assert!(!reference(&ap, &w) || reference(&aq, &w), "{:?} ⊆ {:?} at {:?}", p, q, w);
            }
        }
        prop_assert!(i.is_subset(&lp, &b).expect("⊆") && i.is_subset(&lq, &b).expect("⊆"));
    }

    #[test]
    fn equal_languages_are_equal_values(p in pattern(), q in pattern()) {
        let b = Budget::default();
        let (lp, lq) = (lang(&p), lang(&q));
        prop_assert_eq!(&lp, &lang(&format!("({p})|({p})")));
        prop_assert_eq!(&lp, &lang(&format!("(({p}))")));
        prop_assert_eq!(lp.dfa().union(lq.dfa(), &b).expect("∪"), lq.dfa().union(lp.dfa(), &b).expect("∪"));
        let same = lp.is_subset(&lq, &b).expect("⊆") && lq.is_subset(&lp, &b).expect("⊇");
        prop_assert_eq!(same, lp == lq, "{:?} / {:?}", p, q);
        if same {
            prop_assert_eq!(lp.content_hash(), lq.content_hash());
        }
    }

    #[test]
    fn counts_and_lengths_match_enumeration(p in pattern(), lo in 0u64..5, span in 0u64..5) {
        let b = Budget::default();
        let ap = parse(&p).expect("p");
        let hi = lo + span;
        // Restrict to the enumerated alphabet and lengths ≤ 4, so the count is checkable.
        let fin = lang(&p).intersect(&lang("[abcé]{0,4}"), &b).expect("∩");
        let want = words().iter().filter(|w| reference(&ap, w)).count() as u64;
        prop_assert_eq!(fin.count(&b).expect("count"), Count::Finite(want), "{:?}", p);
        let len = fin.with_length(lo, Some(hi), &b).expect("len");
        let in_len = |w: &str| (lo..=hi).contains(&(w.chars().count() as u64));
        let want_len = words().iter().filter(|w| reference(&ap, w) && in_len(w)).count() as u64;
        prop_assert_eq!(len.count(&b).expect("count"), Count::Finite(want_len));
        prop_assert_eq!(len.is_empty(), want_len == 0);
        let lp_len = lang(&p).with_length(lo, Some(hi), &b).expect("len");
        for w in words() {
            prop_assert_eq!(lp_len.contains(&w), reference(&ap, &w) && in_len(&w), "{:?} {:?}", p, w);
        }
        // Difference with a length-restricted subtrahend folds its interval.
        let sub = lang(&p).with_length(lo, Some(hi), &b).expect("len");
        let d = lang("[abcé]*").difference(&sub, &b).expect("∖");
        for w in words() {
            prop_assert_eq!(d.contains(&w), !(reference(&ap, &w) && in_len(&w)), "{:?} {:?}", p, w);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    /// `from_words` (a minimised trie) equals the alternation of the same words as a
    /// pattern, value for value, and enumerates back to the same set.
    #[test]
    fn from_words_matches_the_alternation(
        ws in prop::collection::btree_set("[abcé]{0,3}", 0..12)
    ) {
        let b = Budget::default();
        let l = Lang::from_words(ws.iter().map(String::as_str), &b).expect("w").expect("Σ");
        if ws.is_empty() {
            prop_assert_eq!(&l, &Lang::empty());
        } else {
            let alt = ws.iter().map(|w| format!("({w})")).collect::<Vec<_>>().join("|");
            prop_assert_eq!(&l, &lang(&alt), "{:?}", ws);
        }
        let mut back = l.words(64, &b).expect("words").expect("finite");
        back.sort();
        prop_assert_eq!(back, ws.iter().cloned().collect::<Vec<_>>());
        for w in words() {
            prop_assert_eq!(l.contains(&w), ws.contains(&w));
        }
    }
}
