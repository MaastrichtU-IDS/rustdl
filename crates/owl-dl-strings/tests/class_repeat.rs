//! The closed forms for a class under a counted repeat (#722 class-repeat) against the
//! general construction.
//!
//! **Canonicity.** For random `P₁·C{m,n}·P₂` (fixed-length `P₁`, `P₂`), the budget is swept
//! around the size of the explicit minimal automaton `G` (built with a large budget,
//! where nothing folds). Wherever the general path (`Lang::from_pattern_general`) decides
//! under the budget, the value must be its value (equal value and `content_hash`). Where it
//! does not, the value must be `Capped`, `G` itself (the chain, built directly), or a
//! folded language equal to `G` (subset both ways, and membership on sampled strings), and
//! a fold only where `G` is over the budget.

#![allow(clippy::many_single_char_names)]
use owl_dl_strings::{Budget, Error, Lang};
use std::fmt::Write as _;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next()).expect("fits") % n
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.below(v.len())]
    }
}

/// Parts around the repeat. Besides fixed-length ones, unequal-length alternations,
/// optionals, empty groups and empty classes (#727 review F2, from Fable's review set): the
/// shape detector must refuse those or fold exactly, which the language check pins.
const FIXED: &[&str] = &[
    "a",
    "[bc]",
    "(de|fg)",
    "\\d",
    "\\p{Lu}",
    ".",
    "x{2}",
    "-",
    "é",
    "(d|fg)",
    "a?",
    "()",
    "(a|)",
    "[a-[a]]",
    "x{0}",
    "(ab|cd){2}",
    "(a{2}|bc)",
    "(a{2}|b)",
    "(x|[a-[a]])",
    "b*",
    "b{1,2}",
    "(()|())",
    "((a|b)c)",
    "(a(b|c){2})",
    "([a-[a]]{0})",
    "b{2,}",
];
const CLASSES: &[&str] = &[
    "a",
    "[a-c]",
    "\\p{L}",
    "[^a]",
    "(a|\\d)",
    "\\w",
    "[\\p{L}\\p{N} ]",
    "[a-[a]]",
    "[\\s\\S]",
    "((a))",
    "(a|(b|c))",
];
const ALPHABET: &[char] = &[
    'a', 'b', 'c', 'd', 'e', 'f', 'g', 'x', '1', 'Q', 'é', ' ', '-', '\n',
];

fn pattern(r: &mut Rng) -> String {
    let mut p = String::new();
    for _ in 0..r.below(3) {
        p.push_str(r.pick(FIXED));
    }
    let c = r.pick(CLASSES);
    let m = r.below(7);
    if r.below(4) == 0 {
        let _ = write!(p, "{c}{{{m},}}");
    } else {
        let n = m + r.below(10);
        let _ = write!(p, "{c}{{{m},{n}}}");
    }
    for _ in 0..r.below(3) {
        p.push_str(r.pick(FIXED));
    }
    p
}

/// `(states, transitions)`, the transitions read from [`Lang::canonical_bytes`]: 17 bytes
/// of length interval, then per state an accept byte, a `u64` count and 12 bytes per edge.
fn size(l: &Lang) -> (usize, usize) {
    let bytes = l.canonical_bytes();
    let (mut at, mut edges) = (17, 0);
    for _ in 0..l.dfa().len() {
        let n = u64::from_le_bytes(bytes[at + 1..at + 9].try_into().expect("u64"));
        let n = usize::try_from(n).expect("fits");
        edges += n;
        at += 9 + 12 * n;
    }
    assert_eq!(at, bytes.len());
    (l.dfa().len(), edges)
}

fn big() -> Budget {
    Budget::new(1 << 20, 1 << 26, 1 << 20, u64::MAX)
}

/// Strings over a small alphabet, many of them at the lengths where a bound bites.
fn samples(r: &mut Rng, max_len: usize) -> Vec<String> {
    (0..300)
        .map(|_| {
            let len = r.below(max_len + 4);
            (0..len)
                .map(|_| ALPHABET[r.below(ALPHABET.len())])
                .collect()
        })
        .collect()
}

#[test]
fn folded_values_are_the_general_ones_wherever_the_general_path_decides() {
    let mut r = Rng(722);
    let (mut equal, mut chain, mut folded, mut capped) = (0, 0, 0, 0);
    // Debug builds cross-check every minimisation against Moore's algorithm: fewer cases.
    let patterns = if cfg!(debug_assertions) { 40 } else { 150 };
    for _ in 0..patterns {
        let p = pattern(&mut r);
        let g = Lang::from_pattern(&p, &big()).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(
            g.length_bounds(),
            (0, None),
            "{p}: folded with a large budget"
        );
        let (gs, gt) = size(&g);
        let longest = p.len() + 20;
        let words = samples(&mut r, longest);
        for t in [gt / 4, gt / 2, gt.saturating_sub(1), gt, gt + 1, gt * 2] {
            for s in [gs.saturating_sub(1), gs, 1 << 14] {
                let b = Budget::new(s, t, 100_000, 50_000_000);
                let fits = gs <= s && gt <= t;
                match (
                    Lang::from_pattern_general(&p, &b),
                    Lang::from_pattern(&p, &b),
                ) {
                    // The general path decides: the value must be its value.
                    (Ok(general), got) => {
                        assert_eq!(general, g, "{p} at ({s}, {t}): general path");
                        assert_eq!(got.as_ref(), Ok(&g), "{p} at ({s}, {t})");
                        assert_eq!(got.expect("ok").content_hash(), g.content_hash(), "{p}");
                        equal += 1;
                    }
                    // The general path gives up on its intermediate automaton; the chain
                    // builds the minimal one directly.
                    (Err(Error::Capped), Ok(f)) if f == g => {
                        assert!(fits, "{p} at ({s}, {t})");
                        chain += 1;
                    }
                    // Folded: only where the explicit automaton is over the budget, and
                    // the same language.
                    (Err(Error::Capped), Ok(f)) => {
                        assert!(!fits, "{p} at ({s}, {t}): folded though {gs}, {gt} fit");
                        assert_ne!(f.length_bounds(), (0, None), "{p} at ({s}, {t})");
                        let bb = big();
                        assert!(f.is_subset(&g, &bb).expect("⊆"), "{p}: folded ⊄ general");
                        assert!(g.is_subset(&f, &bb).expect("⊇"), "{p}: general ⊄ folded");
                        for w in &words {
                            assert_eq!(f.contains(w), g.contains(w), "{p} on {w:?}");
                        }
                        folded += 1;
                    }
                    (Err(Error::Capped), Err(Error::Capped)) => capped += 1,
                    other => panic!("{p} at ({s}, {t}): {other:?}"),
                }
            }
        }
    }
    println!("equal {equal}, chain {chain}, folded {folded}, capped {capped}");
    assert!(
        equal > 2 * patterns && folded > patterns,
        "equal {equal}, folded {folded}"
    );
}

/// The folded interval is exact at both ends, for every class and context shape: a word
/// one character short of or past the repeat's bounds is out, and the bounds are in.
#[test]
fn folded_bounds_are_exact() {
    // Each budget is under the explicit automaton's lower bound but fits the folded one.
    for (p, t, prefix, unit, suffix, m, n) in [
        ("[a-c]{3,40}", 64, "", "b", "", 3, Some(40)),
        ("x{2}[a-c]{3,40}é", 100, "xx", "c", "é", 3, Some(40)),
        ("(de|fg)\\p{L}{0,30}-", 8_000, "fg", "Q", "-", 0, Some(30)),
        ("\\d(a|\\d){50,}", 3_000, "1", "a", "", 50, None),
    ] {
        let b = Budget::new(1 << 14, t, 100_000, 50_000_000);
        let l = Lang::from_pattern(p, &b).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_ne!(l.length_bounds(), (0, None), "{p}: not folded");
        let w = |k: usize| format!("{prefix}{}{suffix}", unit.repeat(k));
        assert!(l.contains(&w(m)), "{p}: {m} copies");
        if m > 0 {
            assert!(!l.contains(&w(m - 1)), "{p}: {} copies", m - 1);
        }
        match n {
            Some(n) => {
                assert!(l.contains(&w(n)), "{p}: {n} copies");
                assert!(!l.contains(&w(n + 1)), "{p}: {} copies", n + 1);
            }
            None => assert!(l.contains(&w(m + 50)), "{p}: unbounded"),
        }
        // The class applies to the repeat's positions only.
        assert!(!l.contains(&format!("{prefix}{}é{suffix}", unit.repeat(m))) || unit == "Q");
    }
}
