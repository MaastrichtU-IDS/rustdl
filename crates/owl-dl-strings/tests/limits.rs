//! Resource limits (#724 review F2, F3): blow-ups return `Capped` quickly and in bounded
//! memory, and long length intervals (`maxLength 8000` is typical of schema-derived
//! ontologies) are answered exactly and fast.

use std::time::{Duration, Instant};

use owl_dl_strings::{Budget, Error, Lang};

/// Release builds must finish in well under a second; debug builds get a generous margin.
fn limit() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(30)
    } else {
        Duration::from_secs(1)
    }
}

fn timed<T>(what: &str, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    assert!(t.elapsed() < limit(), "{what} took {:?}", t.elapsed());
    r
}

/// `([C]?){9990}` with `C` a class of `n` separated code points: within the parser's size
/// cap (which counts a class as one node), but `n` ranges per copy (#724 re-review: 3.5 GB
/// at n = 9,000 and an 8 GB allocation abort at n = 17,000).
fn wide_class_repeat(n: u32) -> String {
    let class: String = (0..n)
        .map(|k| char::from_u32(0x4E00 + 2 * k).expect("cjk"))
        .collect();
    format!("([{class}]?){{9990}}")
}

/// 600 distinct characters per side: every DFA state carries ~1,200 labels.
fn fat_alternation() -> String {
    let ch = |k: u32| char::from_u32(0x4E00 + k).expect("cjk").to_string();
    let a = (0..600).map(ch).collect::<Vec<_>>().join("|");
    let b = (600..1200).map(ch).collect::<Vec<_>>().join("|");
    format!("({a}|{b})*({a})({a}|{b}){{10}}")
}

#[test]
fn subset_construction_blowups_are_capped_fast() {
    // Before the fix: 41 s / 5.6 GB, 27 s / 1.8 GB and > 120 s, each before `Capped`.
    for (name, p) in [
        ("(a?){20000}", "(a?){20000}".to_owned()),
        ("([ab]?[cd]?){4500}", "([ab]?[cd]?){4500}".to_owned()),
        ("fat alternation", fat_alternation()),
        ("([C]?){9990}, |C| = 9,000 ranges", wide_class_repeat(9_000)),
        (
            "([C]?){9990}, |C| = 17,000 ranges",
            wide_class_repeat(17_000),
        ),
    ] {
        let b = Budget::default();
        let r = timed(name, || Lang::from_pattern(&p, &b));
        assert_eq!(r, Err(Error::Capped), "{name}");
        // Work is metered: the budget, not the pattern, decided when to stop.
        assert!(b.used() > 0, "{name}: no work metered");
    }
    // Memory is bounded too (Linux: peak RSS of this test process, which the other tests
    // in this file barely add to). Class sharing and the bound on stored subsets keep it
    // near 35 MB; the unbounded construction reached 5.6 GB, and an unshared wide class
    // ~400 MB before the work meter stopped it.
    if let Some(kb) = peak_rss_kb() {
        assert!(kb < 256_000, "peak RSS {kb} kB");
    }
}

/// `VmHWM` from `/proc/self/status`, in kB (Linux only).
fn peak_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

#[test]
fn long_chains_minimise_fast() {
    // Moore's refinement took 6.5 s on this chain; Hopcroft is n log n.
    let b = Budget::default();
    let l = timed("a{4000}", || Lang::from_pattern("a{4000}", &b)).expect("a{4000}");
    assert_eq!(l.dfa().len(), 4002);
    assert!(l.contains(&"a".repeat(4000)) && !l.contains(&"a".repeat(3999)));
}

#[test]
fn max_length_8000_is_exact_and_fast() {
    let b = Budget::default();
    let a = Lang::from_pattern("a*", &b).expect("a*");
    let a8k = a.with_length(0, Some(8000), &b).expect("len");
    // a^8001 ∈ a* ∖ (a*,[0,8000]).
    assert_eq!(
        timed("a* ⊆ (a*,[0,8000])", || a.is_subset(&a8k, &b)),
        Ok(false)
    );
    assert_eq!(
        timed("(a*,[0,8000]) ⊆ a*", || a8k.is_subset(&a, &b)),
        Ok(true)
    );
    let a4k = a.with_length(0, Some(4000), &b).expect("len");
    assert_eq!(
        timed("(a*,[0,4000]) ⊆ (a*,[0,8000])", || a4k
            .is_subset(&a8k, &b)),
        Ok(true)
    );
    assert_eq!(
        timed("(a*,[0,8000]) ⊆ (a*,[0,4000])", || a8k
            .is_subset(&a4k, &b)),
        Ok(false)
    );
    // ¬(a*,[0,8000]) is exact: it folds the interval into an 8,002-state automaton.
    let c = timed("¬(a*,[0,8000])", || a8k.complement(&b)).expect("complement");
    assert!(c.contains(&"a".repeat(8001)) && !c.contains(&"a".repeat(8000)));
    assert!(c.contains("b") && c.contains(&format!("{}b", "a".repeat(10))) && !c.contains(""));
    assert!(timed("¬¬ ∩", || c.is_disjoint(&a8k, &b)).expect("disjoint"));
    let d = timed("(a*,[0,8000]) ∖ (a*,[0,4000])", || {
        a8k.difference(&a4k, &b)
    })
    .expect("diff");
    assert!(d.contains(&"a".repeat(4001)) && !d.contains(&"a".repeat(4000)));
}

/// #722 PR-U: Unicode classes are hundreds of ranges each (`\p{L}` is about 680 in Unicode
/// 16.0.0), so a pattern of a few characters carries thousands of interval labels.
/// Repeating or mixing them must stay metered: exact when small, `Capped` when not, never
/// unbounded. A complete DFA state over `\p{L}` has ~1,360 edges, so the 131,072-transition
/// bound caps a counted repeat of such a class at roughly 95 copies: a schema pattern like
/// `[\p{L}\p{N} ]{1,255}` has no exact language with the default budget (the caller keeps
/// its approximation), and is refused within ~150 ms.
#[test]
fn unicode_classes_in_repetition_are_metered() {
    for (p, capped) in [
        ("\\p{L}+", false),
        ("\\p{L}{1,90}", false),
        ("[\\p{L}\\p{M}\\p{N}]{1,40}", false),
        ("\\i\\c*", false),
        ("[\\w.\\-]+@[\\w.\\-]+", false),
        ("[\\p{L}\\p{N} ]{1,255}", true),
        ("[^\\p{C}]{0,255}", true),
        ("(\\p{L}?){9990}", true),
        ("([\\p{L}\\p{Nd}]?[\\p{Lu}\\p{Mn}]?){4500}", true),
        (
            "(\\p{Lu}|\\p{Ll}|\\p{Lt}|\\p{Lm}|\\p{Lo}|\\p{Mn}|\\p{Mc}|\\p{Me}|\\p{Nd}|\\p{Nl}\
             |\\p{No}|\\p{Pc}|\\p{Pd}|\\p{Ps}|\\p{Pe}|\\p{Pi}|\\p{Pf}|\\p{Po}|\\p{Zs}|\\p{Sm}\
             |\\p{Sc}|\\p{Sk}|\\p{So}|\\p{Cc}|\\p{Cf}|\\p{Co}|\\p{Cn})*",
            false,
        ),
    ] {
        let b = Budget::default();
        let r = timed(p, || Lang::from_pattern(p, &b));
        assert!(b.used() > 0, "{p}: no work metered");
        match r {
            Err(Error::Capped) => assert!(capped, "{p}: capped"),
            Ok(l) => {
                assert!(!capped, "{p}: exact");
                let _ = timed(p, || l.complement(&b));
            }
            Err(e) => panic!("{p}: {e}"),
        }
    }
    if let Some(kb) = peak_rss_kb() {
        assert!(kb < 256_000, "peak RSS {kb} kB");
    }
}

/// A wide class under a repeat of thousands (#722 PR-U). Every DFA state carries ~1,360
/// edges, so this built ~11 million transitions before minimisation (266 MB, ~2 s) and only
/// the work bound stopped it. [`Budget::built_transitions`] now refuses it, in bounded
/// memory and before the work bound.
#[test]
fn wide_classes_under_long_repeats_are_capped_fast() {
    for p in [
        "\\p{L}{0,8000}",
        "\\w{0,8000}",
        "[\\w-[\\p{L}]]{0,8000}",
        "\\p{Lu}{0,8000}",
    ] {
        let b = Budget::default();
        assert_eq!(
            timed(p, || Lang::from_pattern(p, &b)),
            Err(Error::Capped),
            "{p}"
        );
        assert!(
            b.used() < b.work,
            "{p}: {} work, so stopped by the work bound",
            b.used()
        );
    }
    if let Some(kb) = peak_rss_kb() {
        assert!(kb < 256_000, "peak RSS {kb} kB");
    }
}

/// #726 review F1: the pre-minimisation guard must not refuse what the default budget can
/// decide. These build 0.4 to 3.5 million transitions before minimising to 11 or 12 states;
/// a guard at twice [`Budget::transitions`] (262,144) refused all four, the first of them
/// with no Unicode class at all.
#[test]
fn large_intermediate_automata_with_small_minimal_ones_are_decided() {
    let odd: String = (0..45)
        .map(|k| char::from_u32(0x100 + 2 * k).expect("char"))
        .collect();
    let even: String = (0..45)
        .map(|k| char::from_u32(0x200 + 2 * k).expect("char"))
        .collect();
    for (pattern, inside, outside) in [
        (
            format!("[{odd}{even}]*[{odd}][{odd}{even}]{{9}}[{odd}{even}]*"),
            format!("\u{100}{}", "\u{200}".repeat(9)),
            "\u{200}".repeat(10),
        ),
        (
            "\\w*\\d\\w{9}\\w*".to_owned(),
            format!("1{}", "a".repeat(9)),
            "a".repeat(10),
        ),
        (
            ".*\\p{Lu}.{9}.*".to_owned(),
            format!("A{}", "a".repeat(9)),
            "a".repeat(12),
        ),
        (
            "(\\p{L}|\\p{N})*\\p{L}(\\p{L}|\\p{N}){8}(\\p{L}|\\p{N})*".to_owned(),
            "a".repeat(9),
            "1".repeat(9),
        ),
    ] {
        let budget = Budget::default();
        let started = Instant::now();
        let lang =
            Lang::from_pattern(&pattern, &budget).unwrap_or_else(|e| panic!("{pattern}: {e}"));
        let slow = if cfg!(debug_assertions) { 120 } else { 5 };
        assert!(
            started.elapsed() < Duration::from_secs(slow),
            "{pattern} took {:?}",
            started.elapsed()
        );
        assert!(
            lang.dfa().len() <= 13,
            "{pattern}: {} states",
            lang.dfa().len()
        );
        assert!(
            lang.contains(&inside) && !lang.contains(&outside),
            "{pattern}"
        );
    }
}
