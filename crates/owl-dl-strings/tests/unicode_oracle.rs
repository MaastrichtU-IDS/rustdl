//! Differential test of the Unicode-dependent regex constructs (#722 PR-U: categories,
//! blocks, `\i \c \w \d` and their complements, nested class subtraction) against three
//! engines from two lineages: elementpath (Python, XSD 1.1, Unicode 16.0.0, the version this
//! crate pins) and the JDK's Xerces regex and W3C XML Schema validator (one code base, XSD
//! 1.0). See the fixture headers for provenance.
//!
//! **Contract, per row and engine.** The engine *agrees* when it gives our answer, or says
//! `invalid` where we refuse or reject the pattern, or gives any answer where we refuse
//! (refusing is sound). Every other combination is a disagreement, and a disagreement is
//! allowed only where one of [`RULES`] applies to that engine and row. Each rule is a
//! documented departure of that engine from XSD 1.1, with the spec citation.
//!
//! **Tags.** The rules that excuse a row are written into the fixture (`STRING:VVV:TAGS`) by
//! `bless_tags`, and recomputed on every run: the test fails if a row's tags differ from
//! "the rules whose predicate holds, for each engine that disagrees". So a tag cannot be
//! hand-added, cannot go stale when the code starts agreeing, and a new disagreement cannot
//! hide behind a rule that does not cover it.

#![allow(clippy::many_single_char_names, clippy::format_collect)]
use owl_dl_strings::{Budget, Error, Lang, RegexError};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

const RANDOM: &str = include_str!("fixtures/unicode_random.tsv");
const BOUNDARY: &str = include_str!("fixtures/unicode_boundary.tsv");
const AUX: &str = include_str!("fixtures/unicode_aux.tsv");

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Engine {
    /// elementpath 5.1.4.
    Ep,
    /// JDK 17 Xerces regex.
    Xerces,
    /// JDK 17 W3C XML Schema validator (Xerces again, through a schema).
    Xsd,
}

const ENGINES: [Engine; 3] = [Engine::Ep, Engine::Xerces, Engine::Xsd];

/// `(name, engines it applies to, why the engine departs from XSD 1.1)`.
const RULES: &[(&str, &[Engine], &str)] = &[
    (
        "E1",
        &[Engine::Ep],
        "a bare \\w \\W \\s \\S (outside a character class) is passed to Python `re`, whose \
         \\w is alphanumerics plus '_' and whose \\s is Unicode white space; XSD 1.1 §G.4.2.5 \
         defines \\w as [#x0000-#x10FFFF]-[\\p{P}\\p{Z}\\p{C}] and \\s as [#x20\\t\\n\\r]. Inside \
         a class elementpath is exact, and `bare_and_bracketed_escapes_are_one_set` pins ours.",
    ),
    (
        "E3",
        &[Engine::Ep],
        "a character class group that holds a complemented escape (\\P{..} \\W \\D \\S \\I \\C)          and is negated or holds another item is computed wrongly: `[^a\\P{Ll}]` matches 'A'          and `[\\P{Ll}\\P{Lu}]` misses 'a' (a union of complements is taken as the          complement of the union). XSD 1.1 §G.4.1: a group denotes the union of its items,          then a negated group its complement.",
    ),
    (
        "E2",
        &[Engine::Ep],
        "\\i \\I \\c \\C leave out [#x10000-#xEFFFF]; XSD 1.1 §G.4.2.5 takes them from XML 1.1 \
         NameStartChar / NameChar ([4], [4a]), which include it.",
    ),
    (
        "X1",
        &[Engine::Xerces, Engine::Xsd],
        "the JDK 17 character tables are Unicode 13.0.0; this crate uses 16.0.0, and the \
         version is implementation-defined (XSD 1.1 §G.4.2.2). Applies to a category-based \
         escape against a code point whose general category changed between the two.",
    ),
    (
        "X2",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces gives every supplementary code point no category (as if Cn); XSD 1.1 §G.4.2.2 \
         assigns them their Unicode categories, and Σ includes [#x10000-#x10FFFF] (OWL 2 §2.3, \
         XML 1.0 Char).",
    ),
    (
        "X3",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces' \\i \\c follow XML 1.0 Fourth Edition (letter tables); XSD 1.1 §G.4.2.5 cites \
         XML 1.1 NameStartChar / NameChar.",
    ),
    (
        "X5",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces' \\d \\D use a fixed older digit table, not \\p{Nd}: U+1090 and U+1C41 (Nd          since Unicode 5.1) are not \\d there, though its own \\p{Nd} has them. XSD 1.1          §G.4.2.5 defines \\d as \\p{Nd}.",
    ),
    (
        "X4",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces knows only the Unicode 3.1 blocks (XSD 1.0): a newer block name is an error \
         there, and a block whose range grew has its 3.1 range. Block definitions follow the \
         Unicode version, which is implementation-defined (XSD 1.1 §G.4.2.3). Applies to a \
         block name not on the aux list of names whose 3.1 range equals ours.",
    ),
];

struct Aux {
    x1: Vec<(u32, u32)>,
    stable_blocks: BTreeSet<String>,
}

fn aux() -> Aux {
    let mut a = Aux {
        x1: Vec::new(),
        stable_blocks: BTreeSet::new(),
    };
    for line in AUX.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "X1" => a.x1.push((
                u32::from_str_radix(f[1], 16).expect("hex"),
                u32::from_str_radix(f[2], 16).expect("hex"),
            )),
            "X4" => {
                a.stable_blocks.insert(f[1].to_string());
            }
            other => panic!("aux kind {other}"),
        }
    }
    assert!(!a.x1.is_empty() && a.stable_blocks.contains("BasicLatin"));
    a
}

/// What a pattern uses, read by a scanner independent of the parser.
#[derive(Default)]
struct Uses {
    /// Escape letters anywhere (`p`, `w`, `i`, ...).
    any: BTreeSet<char>,
    /// Escape letters outside every character class.
    bare: BTreeSet<char>,
    /// Block names (`IsX` without `Is`).
    blocks: BTreeSet<String>,
    /// Some group holds a complemented escape and is negated or holds another item (E3).
    mixed_complement: bool,
}

/// One `[...]` group while scanning: negated, items seen, complemented escapes seen, and
/// whether its items have ended (a `-[` subtraction follows them).
#[derive(Default)]
struct Group {
    negated: bool,
    items: usize,
    complemented: usize,
    closed: bool,
}

fn uses(p: &str) -> Uses {
    let c: Vec<char> = p.chars().collect();
    let mut u = Uses::default();
    let mut groups: Vec<Group> = Vec::new();
    let mut i = 0;
    let close = |g: &Group, u: &mut Uses| {
        if g.complemented > 0 && (g.negated || g.items > 1) {
            u.mixed_complement = true;
        }
    };
    while i < c.len() {
        if let Some(g) = groups.last_mut()
            && !g.closed
            && !matches!(c[i], '[' | ']' | '-')
        {
            g.items += 1;
        }
        match c[i] {
            '\\' if i + 1 < c.len() => {
                let e = c[i + 1];
                u.any.insert(e);
                if groups.is_empty() {
                    u.bare.insert(e);
                } else if let Some(g) = groups.last_mut()
                    && !g.closed
                    && matches!(e, 'P' | 'W' | 'D' | 'S' | 'I' | 'C')
                {
                    g.complemented += 1;
                }
                i += 2;
                if matches!(e, 'p' | 'P') && c.get(i) == Some(&'{') {
                    let end = c[i..]
                        .iter()
                        .position(|&x| x == '}')
                        .map_or(c.len(), |k| i + k);
                    let name: String = c[i + 1..end].iter().collect();
                    if let Some(b) = name.strip_prefix("Is") {
                        u.blocks.insert(b.to_string());
                    }
                    i = end + 1;
                }
                continue;
            }
            '[' => {
                if let Some(g) = groups.last_mut() {
                    g.closed = true;
                }
                let negated = c.get(i + 1) == Some(&'^');
                groups.push(Group {
                    negated,
                    ..Group::default()
                });
                if negated {
                    i += 1;
                }
            }
            ']' => {
                if let Some(g) = groups.pop() {
                    close(&g, &mut u);
                }
            }
            _ => {}
        }
        i += 1;
    }
    u
}

fn applies(rule: &str, u: &Uses, s: &str, aux: &Aux) -> bool {
    let has = |set: &BTreeSet<char>, letters: &str| letters.chars().any(|l| set.contains(&l));
    let cps = || s.chars().map(|ch| ch as u32);
    let category_based = has(&u.any, "pPwWdD");
    match rule {
        "E1" => has(&u.bare, "wWsS"),
        "E3" => u.mixed_complement,
        "X5" => has(&u.any, "dD"),
        "E2" => has(&u.any, "iIcC") && cps().any(|c| (0x1_0000..=0xE_FFFF).contains(&c)),
        "X1" => category_based && cps().any(|c| aux.x1.iter().any(|&(lo, hi)| lo <= c && c <= hi)),
        "X2" => category_based && cps().any(|c| c > 0xFFFF),
        "X3" => has(&u.any, "iIcC"),
        "X4" => u.blocks.iter().any(|b| !aux.stable_blocks.contains(b)),
        other => panic!("rule {other}"),
    }
}

/// This crate's answer: `m`/`n`, or `r` (refused or capped) or `i` (invalid).
fn ours(lang: &Result<Lang, Error>, s: &str) -> char {
    match lang {
        Ok(l) if l.contains(s) => 'm',
        Ok(_) => 'n',
        Err(Error::Regex(RegexError::Invalid { .. })) => 'i',
        Err(_) => 'r',
    }
}

fn agrees(ours: char, theirs: char) -> bool {
    theirs == 'e' || ours == 'r' || ours == theirs || (ours == 'i' && theirs == 'i')
}

fn unhex(s: &str) -> String {
    let bytes: Vec<u8> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex"))
        .collect();
    String::from_utf8(bytes).expect("utf-8")
}

/// The tags a row must carry: for each engine that disagrees, every rule for that engine
/// whose predicate holds. `Err` names a disagreement no rule covers.
fn expected_tags(
    p: &str,
    u: &Uses,
    s: &str,
    verdicts: &[char],
    us: char,
    aux: &Aux,
) -> Result<BTreeSet<&'static str>, String> {
    let mut tags = BTreeSet::new();
    for (e, &v) in ENGINES.iter().zip(verdicts) {
        if agrees(us, v) {
            continue;
        }
        let covering: Vec<&'static str> = RULES
            .iter()
            .filter(|(name, engines, _)| engines.contains(e) && applies(name, u, s, aux))
            .map(|r| r.0)
            .collect();
        if covering.is_empty() {
            return Err(format!(
                "{p:?} vs {s:?}: {e:?} says {v}, we say {us}, no rule applies"
            ));
        }
        tags.extend(covering);
    }
    Ok(tags)
}

struct Row {
    s: String,
    s_hex: String,
    verdicts: Vec<char>,
    tags: BTreeSet<String>,
}

fn rows(fixture: &str) -> Vec<(String, String, Vec<Row>)> {
    fixture
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|line| {
            let (ph, rest) = line.split_once('\t').expect("tab");
            let items = rest
                .split(',')
                .map(|it| {
                    let mut f = it.split(':');
                    let s_hex = f.next().expect("string").to_string();
                    let verdicts: Vec<char> = f.next().expect("verdicts").chars().collect();
                    assert_eq!(verdicts.len(), 3, "{it}");
                    let tags = f
                        .next()
                        .map(|t| t.split('+').map(str::to_string).collect())
                        .unwrap_or_default();
                    Row {
                        s: unhex(&s_hex),
                        s_hex,
                        verdicts,
                        tags,
                    }
                })
                .collect();
            (ph.to_string(), unhex(ph), items)
        })
        .collect()
}

#[derive(Default, Debug)]
struct Stats {
    rows: usize,
    decided: usize,
    refused: usize,
    tagged: BTreeMap<&'static str, usize>,
    /// Decided rows where no engine agrees with us, each excused by a rule: no oracle
    /// checks them directly (see [`unchecked_is_covered`]).
    unchecked: usize,
}

/// Runs the contract over one fixture. Returns the failures, the stats, and the fixture
/// re-rendered with the computed tags.
fn check(fixture: &str, aux: &Aux) -> (Vec<String>, Stats, String) {
    let mut failures = Vec::new();
    let mut st = Stats::default();
    let mut out: String = fixture
        .lines()
        .filter(|l| l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect();
    let mut cache: HashMap<String, Result<Lang, Error>> = HashMap::new();
    for (ph, p, items) in rows(fixture) {
        let u = uses(&p);
        let lang = cache
            .entry(p.clone())
            .or_insert_with(|| Lang::from_pattern(&p, &Budget::default()));
        let mut rendered = Vec::new();
        for r in items {
            st.rows += 1;
            let us = ours(lang, &r.s);
            match us {
                'm' | 'n' => st.decided += 1,
                'r' => st.refused += 1,
                _ => {}
            }
            let want = match expected_tags(&p, &u, &r.s, &r.verdicts, us, aux) {
                Ok(t) => t,
                Err(e) => {
                    failures.push(e);
                    BTreeSet::new()
                }
            };
            let have: BTreeSet<&str> = r.tags.iter().map(String::as_str).collect();
            if have != want {
                failures.push(format!(
                    "{p:?} vs {:?}: tags {have:?}, the rules give {want:?}",
                    r.s
                ));
            }
            for t in &want {
                *st.tagged.entry(t).or_default() += 1;
            }
            if matches!(us, 'm' | 'n') && !r.verdicts.iter().any(|&v| v != 'e' && agrees(us, v)) {
                st.unchecked += 1;
                if !unchecked_is_covered(&want) {
                    failures.push(format!(
                        "{p:?} vs {:?}: no engine checks this row ({want:?})",
                        r.s
                    ));
                }
            }
            let v: String = r.verdicts.iter().collect();
            rendered.push(if want.is_empty() {
                format!("{}:{v}", r.s_hex)
            } else {
                format!(
                    "{}:{v}:{}",
                    r.s_hex,
                    want.into_iter().collect::<Vec<_>>().join("+")
                )
            });
        }
        let _ = writeln!(out, "{ph}\t{}", rendered.join(","));
    }
    (failures, st, out)
}

/// A row no engine agrees on is allowed only where what elementpath gets wrong is covered
/// by another check:
/// - E3 (its set algebra on groups with complemented escapes): our algebra
///   (`IntervalSet` union, complement, difference) does not depend on Unicode and is checked
///   by `class_boundary.tsv` and `tests/algebra.rs`, and every operand set at its every
///   endpoint by the single-escape rows of `unicode_boundary.tsv`;
/// - E1 (a bare `\w \W \s \S`): the bracketed twin of the same escape is checked, and
///   `regex::tests::bare_and_bracketed_escapes_are_one_set` pins that the two are one set;
/// - E2 with X3 (`\i \c` against the supplementary planes, where both engines depart from
///   XML 1.1): `tests/unicode.rs::name_characters_follow_xml_1_1` pins the production.
fn unchecked_is_covered(tags: &BTreeSet<&str>) -> bool {
    tags.contains("E3") || tags.contains("E1") || (tags.contains("E2") && tags.contains("X3"))
}

fn run(name: &str, fixture: &str, min_rows: usize) -> Stats {
    let (mut failures, st, _) = check(fixture, &aux());
    failures.sort();
    failures.dedup();
    let shown: Vec<&String> = failures.iter().take(40).collect();
    assert!(
        failures.is_empty(),
        "{name}: {} failures:\n{shown:#?}",
        failures.len()
    );
    assert!(st.rows >= min_rows, "{name}: {st:?}");
    // The exact path must be exercised, not only refusals.
    assert!(st.decided * 10 > st.rows * 7, "{name}: {st:?}");
    println!("{name}: {st:?}");
    st
}

#[test]
fn agrees_with_three_engines_on_random_unicode_patterns() {
    let st = run("random", RANDOM, 50_000);
    for rule in ["E1", "X1", "X2", "X3", "X4"] {
        assert!(
            st.tagged.get(rule).copied().unwrap_or(0) > 0,
            "rule {rule} never used"
        );
    }
}

#[test]
fn class_boundary_unicode_differential() {
    run("boundary", BOUNDARY, 100_000);
}

/// Rewrites the fixtures' tags from the rules. Run after regenerating the fixtures:
/// `OWL_DL_STRINGS_BLESS=1 cargo test -p owl-dl-strings --test unicode_oracle -- --ignored`.
/// A row no rule covers still fails here.
#[test]
#[ignore = "rewrites the fixtures; run by hand after regenerating them"]
fn bless_tags() {
    assert_eq!(
        std::env::var("OWL_DL_STRINGS_BLESS").as_deref(),
        Ok("1"),
        "set OWL_DL_STRINGS_BLESS=1"
    );
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let aux = aux();
    for (file, text) in [
        ("unicode_random.tsv", RANDOM),
        ("unicode_boundary.tsv", BOUNDARY),
    ] {
        let (failures, st, out) = check(text, &aux);
        let real: Vec<&String> = failures
            .iter()
            .filter(|f| f.contains("no rule applies"))
            .collect();
        assert!(
            real.is_empty(),
            "{file}: {} uncovered:\n{:#?}",
            real.len(),
            &real[..real.len().min(40)]
        );
        std::fs::write(dir.join(file), out).expect("write");
        println!("{file}: {st:?}");
    }
}
