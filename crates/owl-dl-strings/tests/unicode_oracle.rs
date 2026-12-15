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
//! hide behind a rule that does not cover it. The predicates are as narrow as the data
//! allows: X3 and X5 name the exact code points where Xerces departs (enumerated over all
//! of Σ into `unicode_aux.tsv`), and E3 the group shapes elementpath gets wrong.
//!
//! Three fixtures: `unicode_random.tsv` (random patterns), `unicode_boundary.tsv` (every
//! class endpoint ±1) and `unicode_invalid.tsv` (the new grammar's edges, many of them
//! patterns we reject as invalid, so that a wrong rejection is also caught).

#![allow(
    clippy::many_single_char_names,
    clippy::format_collect,
    clippy::struct_excessive_bools
)]
use owl_dl_strings::{Budget, Error, Lang, RegexError};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

const RANDOM: &str = include_str!("fixtures/unicode_random.tsv");
const BOUNDARY: &str = include_str!("fixtures/unicode_boundary.tsv");
const INVALID: &str = include_str!("fixtures/unicode_invalid.tsv");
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
        "its class algebra is inexact. elementpath 5.1.4 keeps a class as P ∪ ¬N (a positive \
         and a negative part, regex/character_classes.py) and: adding two complemented escapes \
         (\\P{..} \\W \\D \\S \\I \\C) gives ¬(A ∪ B) for ¬A ∪ ¬B (`[\\P{Ll}\\P{Lu}]` misses \
         'a'); negating a group with both parts swaps them, ¬P ∪ N for ¬P ∩ N (`[^a\\P{Ll}]` \
         matches 'A', `[^\\w\\W]` matches 'a'); subtracting a class with a negative part from \
         one with a negative part is wrong when either has a positive part (`[\\I-[\\Ia]]` \
         matches 'b'). It is right on `[^\\P{L}]`, `[a\\P{Ll}]`, `[\\P{L}-[a]]` and \
         `[^a-[\\P{L}]]`. XSD 1.1 §G.4.1: a group is the union of its items, a negated group \
         its complement, and a subtraction the difference. The predicate follows those three \
         operations on the parts' non-emptiness.",
    ),
    (
        "E2",
        &[Engine::Ep],
        "\\i \\I \\c \\C leave out [#x10000-#xEFFFF]; XSD 1.1 §G.4.2.5 takes them from XML 1.1 \
         NameStartChar / NameChar ([4], [4a]), which include it.",
    ),
    (
        "E4",
        &[Engine::Ep],
        "accepts patterns the XSD 1.1 grammar rejects, where we say invalid: `\\p{Cs}` \
         ([88]-[95] leave out Cs), `\\p{Is}` and block names with characters outside \
         [a-zA-Z0-9-] (IsBlock ::= 'Is' [a-zA-Z0-9-]+), a category name with '_' or white \
         space (`\\p{Cc_}`, `\\p{Cn }`: [88]-[95] spell each name exactly), `--[` (a \
         subtraction must follow a group, [81]), and a class left open after a subtraction \
         (`[a-[b]`).",
    ),
    (
        "E5",
        &[Engine::Ep],
        "a group that starts with a literal '-' followed by an escape (`[-\\w]`, `[^-\\d]`) \
         holds only the '-' there: `[-\\w]` rejects 'a'. XSD 1.1 §G.4.1 [77]: a leading '-' is \
         a literal, and the escape after it is another item of the group.",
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
        "Xerces gives supplementary code points no general category at all, not even Cn \
         consistently: `\\w` matches U+1F600, `\\p{C}` rejects U+10FFFF while `\\p{Cn}` matches \
         it. XSD 1.1 §G.4.2.2 gives them their Unicode categories, and Σ includes \
         [#x10000-#x10FFFF] (OWL 2 §2.3, XML 1.0 Char).",
    ),
    (
        "X3",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces' \\i \\c follow XML 1.0 Fourth Edition (letter tables); XSD 1.1 §G.4.2.5 cites \
         XML 1.1 NameStartChar / NameChar. Applies to a string holding one of the code points \
         where Xerces' \\i or \\c differs from XML 1.1 (aux list X3, from Xerces itself over \
         all of Σ).",
    ),
    (
        "X5",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces' \\d \\D use a fixed older digit table, not \\p{Nd}: U+1090 and U+1C41 (Nd \
         since Unicode 5.1) are not \\d there, though its own \\p{Nd} has them. XSD 1.1 \
         §G.4.2.5 defines \\d as \\p{Nd}. Applies to a string holding one of the code points \
         where Xerces' \\d differs from its own \\p{Nd} (aux list X5, over all of Σ).",
    ),
    (
        "X6",
        &[Engine::Xerces, Engine::Xsd],
        "accepts `\\p{Cs}` and `\\P{Cs}`, where we say invalid: XSD 1.1 [95] IsOthers ::= 'C' \
         [cfon]? leaves out Cs (no character of Σ is a surrogate).",
    ),
    (
        "X4",
        &[Engine::Xerces, Engine::Xsd],
        "Xerces knows only the Unicode 3.1 blocks (XSD 1.0): a newer block name is an error \
         there, and a block whose range grew has its 3.1 range. Block definitions follow the \
         Unicode version, which is implementation-defined (XSD 1.1 §G.4.2.3). Applies to a \
         well-formed block name ([a-zA-Z0-9-]+) not on the aux list of names whose 3.1 range \
         equals ours.",
    ),
];

struct Aux {
    x1: Vec<(u32, u32)>,
    x3: Vec<(u32, u32)>,
    x5: Vec<(u32, u32)>,
    stable_blocks: BTreeSet<String>,
}

fn aux() -> Aux {
    let mut a = Aux {
        x1: Vec::new(),
        x3: Vec::new(),
        x5: Vec::new(),
        stable_blocks: BTreeSet::new(),
    };
    for line in AUX.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split('\t').collect();
        let range = || {
            (
                u32::from_str_radix(f[1], 16).expect("hex"),
                u32::from_str_radix(f[2], 16).expect("hex"),
            )
        };
        match f[0] {
            "X1" => a.x1.push(range()),
            "X3" => a.x3.push(range()),
            "X5" => a.x5.push(range()),
            "X4" => {
                a.stable_blocks.insert(f[1].to_string());
            }
            other => panic!("aux kind {other}"),
        }
    }
    assert!(!a.x1.is_empty() && !a.x3.is_empty() && !a.x5.is_empty());
    assert!(a.stable_blocks.contains("BasicLatin"));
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
    /// elementpath's class algebra is inexact somewhere in the pattern (E3; see
    /// [`ep_value`]).
    ep_algebra_inexact: bool,
    /// Some group starts with a literal `-` followed by an escape (E5).
    leading_hyphen_escape: bool,
    /// A construct elementpath accepts against the grammar (E4).
    ep_lenient: bool,
    /// `\\p{Cs}` or `\\P{Cs}` (E4, X6).
    cs: bool,
}

/// One `[...]` group while scanning, as elementpath builds it: whether its positive part
/// may be non-empty, how many complemented escapes went into its negative part, whether its
/// items have ended (a `-[` subtraction follows them), and the subtracted group's value.
#[derive(Default)]
struct Group {
    negated: bool,
    p: bool,
    n: usize,
    closed: bool,
    sub: Option<(bool, bool)>,
}

/// elementpath's value for a finished group, as the non-emptiness of its (positive,
/// negative) parts, following `CharacterClass.add`, `complement` and `__isub__`; sets
/// `inexact` where one of them computes the wrong set.
fn ep_value(g: &Group, inexact: &mut bool) -> (bool, bool) {
    // add: two complements go into one negative part, ¬(A ∪ B) for ¬A ∪ ¬B.
    if g.n > 1 {
        *inexact = true;
    }
    let (mut p, mut n) = (g.p, g.n > 0);
    if g.negated {
        // complement: swaps the parts, exact only when one of them is empty.
        if p && n {
            *inexact = true;
        }
        (p, n) = if p || n { (n, p) } else { (true, false) };
    }
    if let Some((op, on)) = g.sub {
        // __isub__: inexact when both have a negative part and either a positive one.
        if n && on && (p || op) {
            *inexact = true;
        }
        (p, n) = match (n, on) {
            (true, true) => (true, op),
            (true, false) => (p, true),
            _ => (p, false),
        };
    }
    (p, n)
}

fn uses(p: &str) -> Uses {
    let c: Vec<char> = p.chars().collect();
    let mut u = Uses::default();
    let mut groups: Vec<Group> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if let Some(g) = groups.last_mut()
            && !g.closed
            && !matches!(c[i], '[' | ']' | '-' | '\\')
        {
            g.p = true;
        }
        match c[i] {
            '\\' if i + 1 < c.len() => {
                let e = c[i + 1];
                u.any.insert(e);
                if groups.is_empty() {
                    u.bare.insert(e);
                } else if let Some(g) = groups.last_mut()
                    && !g.closed
                {
                    if matches!(e, 'P' | 'W' | 'D' | 'S' | 'I' | 'C') {
                        g.n += 1;
                    } else {
                        g.p = true;
                    }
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
                        if b.is_empty() || !b.chars().all(|x| x.is_ascii_alphanumeric() || x == '-')
                        {
                            u.ep_lenient = true;
                        }
                    }
                    if name == "Cs" {
                        u.ep_lenient = true;
                        u.cs = true;
                    }
                    if !name.starts_with("Is") && name.contains(['_', ' ']) {
                        u.ep_lenient = true;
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
                let first = i + 1 + usize::from(negated);
                if c.get(first) == Some(&'-') && c.get(first + 1) == Some(&'\\') {
                    u.leading_hyphen_escape = true;
                }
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
                    let v = ep_value(&g, &mut u.ep_algebra_inexact);
                    if let Some(parent) = groups.last_mut() {
                        parent.sub = Some(v);
                    }
                }
            }
            '-' if c.get(i + 1) == Some(&'-') && c.get(i + 2) == Some(&'[') => {
                u.ep_lenient = true;
            }
            _ => {}
        }
        i += 1;
    }
    // A class left open: `[a-[b]` (the inner group closed, the outer one not).
    if groups.iter().any(|g| g.closed) {
        u.ep_lenient = true;
    }
    u
}

/// Whether `rule` applies to a row: pattern uses `u`, string `s`, our answer `us`.
fn applies(rule: &str, u: &Uses, s: &str, us: char, aux: &Aux) -> bool {
    let has = |set: &BTreeSet<char>, letters: &str| letters.chars().any(|l| set.contains(&l));
    let cps = || s.chars().map(|ch| ch as u32);
    let hits = |rs: &[(u32, u32)]| cps().any(|c| rs.iter().any(|&(lo, hi)| lo <= c && c <= hi));
    let category_based = has(&u.any, "pPwWdD");
    match rule {
        "E1" => has(&u.bare, "wWsS"),
        "E3" => u.ep_algebra_inexact,
        "E4" => u.ep_lenient && us == 'i',
        "E5" => u.leading_hyphen_escape,
        "X5" => has(&u.any, "dD") && hits(&aux.x5),
        "E2" => has(&u.any, "iIcC") && cps().any(|c| (0x1_0000..=0xE_FFFF).contains(&c)),
        "X1" => category_based && hits(&aux.x1),
        "X2" => category_based && cps().any(|c| c > 0xFFFF),
        "X3" => has(&u.any, "iIcC") && hits(&aux.x3),
        "X6" => u.cs && us == 'i',
        "X4" => u.blocks.iter().any(|b| {
            !aux.stable_blocks.contains(b)
                && !b.is_empty()
                && b.chars().all(|x| x.is_ascii_alphanumeric() || x == '-')
        }),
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
            .filter(|(name, engines, _)| engines.contains(e) && applies(name, u, s, us, aux))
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
/// - E5 (a leading `-` before an escape, with a block Xerces does not know): Xerces checks
///   the leading-hyphen shape on the rows with a category or a Unicode 3.1 block
///   (`[-\w]`, `[-\p{L}]` in `unicode_invalid.tsv`), and elementpath checks the block's
///   set at its every endpoint in `unicode_boundary.tsv`.
fn unchecked_is_covered(tags: &BTreeSet<&str>) -> bool {
    ["E1", "E3", "E5"].iter().any(|t| tags.contains(t))
        || (tags.contains("E2") && tags.contains("X3"))
}

fn run(name: &str, fixture: &str, min_rows: usize, min_decided_pct: usize) -> Stats {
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
    assert!(
        st.decided * 100 > st.rows * min_decided_pct,
        "{name}: {st:?}"
    );
    println!("{name}: {st:?}");
    st
}

#[test]
fn agrees_with_three_engines_on_random_unicode_patterns() {
    let st = run("random", RANDOM, 50_000, 70);
    for rule in ["E1", "E2", "E3", "X1", "X2", "X3", "X4", "X5"] {
        assert!(
            st.tagged.get(rule).copied().unwrap_or(0) > 0,
            "rule {rule} never used"
        );
    }
}

#[test]
fn class_boundary_unicode_differential() {
    run("boundary", BOUNDARY, 100_000, 70);
}

/// The new grammar's edges (#726 review F2): malformed `\\p{..}`, `\\p{Cs}`, `\\p{Is}`,
/// wrong-case and unknown names, `--[`, unclosed and misplaced subtractions, a leading `-`.
/// Most are invalid or refused, so the decided share is low by design; every invalid
/// verdict of ours is still checked against all three engines.
#[test]
fn agrees_with_three_engines_on_the_new_grammar_edges() {
    let st = run("invalid", INVALID, 5_000, 20);
    for rule in ["E4", "E5", "X6"] {
        assert!(
            st.tagged.get(rule).copied().unwrap_or(0) > 0,
            "rule {rule} never used"
        );
    }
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
        ("unicode_invalid.tsv", INVALID),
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
