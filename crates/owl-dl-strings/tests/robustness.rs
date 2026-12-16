//! #722 PR4: the regex front end on arbitrary input. Whatever the pattern text, compiling
//! it either gives a language or an error (`Regex` invalid/refused, or `Capped`), never a
//! panic, a stack overflow or an unbounded run, and gives the same answer twice.
//!
//! `limits.rs` pins named adversarial cases; this samples the space around them: random
//! text over the regex metacharacters, escapes, digits, a non-ASCII and a supplementary
//! character, plus three generated shapes that reach the guards (deep group nesting for
//! `MAX_DEPTH`, wide counted repeats for `MAX_UNROLLED` and the subset bound, and long
//! alternations).

use std::time::{Duration, Instant};

use owl_dl_strings::regex::parse;
use owl_dl_strings::{Budget, Error, Lang};
use proptest::prelude::*;

/// Release builds must finish in well under a second; debug builds get a generous margin.
fn limit() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(1)
    }
}

/// Characters the text is drawn from: every regex metacharacter, escape letters, digits
/// (for counts), plain letters, `é` and a supplementary character.
const ALPHABET: &[char] = &[
    'a', 'b', 'c', '(', ')', '[', ']', '{', '}', '|', '*', '+', '?', '.', '^', '$', '-', ',', '\\',
    '0', '1', '2', '9', 'p', 'P', 'd', 'D', 'w', 'W', 'i', 'I', 'c', 'C', 's', 'S', 'L', 'u', 'n',
    'I', 's', 'é', '😀', ' ', '#', '&', '~',
];

fn random_text() -> impl Strategy<Value = String> {
    prop::collection::vec(prop::sample::select(ALPHABET), 0..48)
        .prop_map(|cs| cs.into_iter().collect())
}

/// `((…(a)…))`, nested `k` deep: refused past `MAX_DEPTH` (200), before any recursion
/// can exhaust the stack.
fn deep_groups() -> impl Strategy<Value = String> {
    (1usize..60_000).prop_map(|k| format!("{}a{}", "(".repeat(k), ")".repeat(k)))
}

/// A class or group under a large counted repeat, sometimes nested.
fn wide_repeats() -> impl Strategy<Value = String> {
    let atom = prop::sample::select(vec!["a", "[ab]", "a?", "(ab|c)", "\\d", "[a-z]?", "\\p{L}"]);
    (atom, 0u32..40_000, 0u32..3, prop::option::of(1u32..2_000)).prop_map(|(a, n, k, outer)| {
        let inner = if k == 0 {
            format!("{a}{{{n}}}")
        } else {
            format!("({a}){{0,{n}}}")
        };
        match outer {
            Some(m) => format!("({inner}){{{m}}}"),
            None => inner,
        }
    })
}

/// A long alternation of short words.
fn alternations() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-c]{1,4}", 1..400).prop_map(|ws| ws.join("|"))
}

fn compile(p: &str) -> Result<Lang, Error> {
    Lang::from_pattern(p, &Budget::default())
}

fn check(p: &str) -> Result<(), TestCaseError> {
    let t = Instant::now();
    let first = compile(p);
    let took = t.elapsed();
    prop_assert!(took < limit(), "{:?} took {:?}", truncate(p), took);
    // An invalid or refused pattern is a `Regex` error, and only then.
    if let Err(e) = parse(p) {
        prop_assert_eq!(&first, &Err(Error::Regex(e)), "{:?}", truncate(p));
    } else {
        prop_assert!(
            !matches!(first, Err(Error::Regex(_))),
            "{:?}: parses, then a regex error",
            truncate(p)
        );
    }
    // The answer is a function of the pattern.
    prop_assert_eq!(&compile(p), &first, "{:?}: not deterministic", truncate(p));
    Ok(())
}

fn truncate(p: &str) -> String {
    if p.chars().count() <= 80 {
        p.to_owned()
    } else {
        format!(
            "{}… ({} chars)",
            p.chars().take(80).collect::<String>(),
            p.chars().count()
        )
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1_000))]

    #[test]
    fn random_text_compiles_or_errors(p in random_text()) {
        check(&p)?;
    }

    #[test]
    fn alternations_compile_or_error(p in alternations()) {
        check(&p)?;
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn deep_nesting_is_refused_not_overflowed(p in deep_groups()) {
        check(&p)?;
    }

    #[test]
    fn wide_repeats_are_decided_or_capped_in_time(p in wide_repeats()) {
        check(&p)?;
    }
}
