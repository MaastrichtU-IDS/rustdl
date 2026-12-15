//! #722 (stage 2a): exact keys for facet-restricted `xsd:string`.
//!
//! A `DatatypeRestriction(xsd:string, pattern / length / minLength / maxLength …)` becomes
//! an exact string language (`owl-dl-strings`), normalised so the existing machinery stays
//! exact where it can:
//! - the empty language is [`StrSet::Set`] of nothing (lowered to `∃p.⊥`, as #635 does
//!   for crossing integer facets);
//! - every string (Σ*) is [`StrSet::Top`];
//! - a finite language of at most [`ENUMERATE_LIMIT`] strings is a [`StrSet::Set`] of
//!   them, counted exactly by the tableau's `FiniteSet`, when its strings can be
//!   enumerated within the compile budget (almost always; enumeration follows only
//!   transitions that can still reach acceptance within `maxLength`);
//! - anything else is [`StrSet::Lang`], which may then, rarely, be a small finite
//!   language that is not counted exactly (a miss, not a wrong answer).
//!
//! **Content-carrying keys.** A `Lang` key's identity is its canonical *spec*: the
//! restriction's patterns, sorted and de-duplicated, and its length interval. The `DKey`
//! IRI carries the spec itself (`str:~…`), so two keys are the same class iff they have
//! the same spec, independent of any registry, conversion order or retry (#724 design
//! review). Unequal specs may still denote the same language; only a computed product
//! ever decides a relation between two keys.
//!
//! **Determinism** (the stage 2a review conditions). Compiling a spec runs under its own fixed
//! [`Budget`], so whether it succeeds depends only on the spec, never on the process-wide
//! memo of compiled specs, which only saves time. Relations between two `Lang` keys
//! (inclusion, disjointness) charge a per-conversion work budget, reset at the start of
//! each conversion; conversion is sequential, so where the budget cuts depends only on the
//! ontology. A cut answers on the sound side (not a subset, not disjoint) and is recorded
//! in `dropped` as [`STRING_LANG_DROP_KIND`], so `completeness_guaranteed` is false.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use horned_owl::model::{FacetRestriction, ForIRI, Literal};
use horned_owl::vocab::Facet;
use owl_dl_strings::{Budget, Lang};

use crate::data_axioms::StrSet;

/// A finite language with at most this many strings is keyed as an enumeration.
pub const ENUMERATE_LIMIT: usize = 64;

/// The most pattern text a key may carry (bytes, all patterns together). Past it the
/// restriction is not keyed exactly (it is weakened or dropped, as before).
pub const MAX_SPEC_PATTERN_BYTES: usize = 4_096;

/// Distinct specs the process-wide compile memo keeps; past it, specs compile uncached.
const MEMO_CAP: usize = 4_096;

/// The `dropped` kind recorded when a relation between two string-language keys was not
/// decided within the conversion's budget.
pub const STRING_LANG_DROP_KIND: &str = "string language: relation over budget";

/// `RUSTDL_STRING_LANG_KEYS` (default ON): key facet-restricted `xsd:string` exactly.
/// `=0` restores the #723 behaviour (weakened where positive, dropped elsewhere).
#[must_use]
pub fn string_lang_keys_enabled() -> bool {
    std::env::var_os("RUSTDL_STRING_LANG_KEYS").is_none_or(|v| v != "0")
}

/// `RUSTDL_STRING_LANG_WORK` (default 50,000,000): automaton work units one conversion
/// may spend deciding relations between string-language keys.
#[must_use]
pub fn string_lang_work() -> u64 {
    std::env::var("RUSTDL_STRING_LANG_WORK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(50_000_000)
}

/// A compiled string-language key.
pub struct LangKey {
    spec: String,
    lang: Lang,
    min_len: u64,
    max_len: Option<u64>,
    patterns: Vec<String>,
}

impl LangKey {
    /// The canonical spec (the key's identity; also its IRI suffix after `~`).
    #[must_use]
    pub fn spec(&self) -> &str {
        &self.spec
    }

    /// The compiled language.
    #[must_use]
    pub fn lang(&self) -> &Lang {
        &self.lang
    }

    /// A short human-readable rendering for display (justifications, `Debug`): the
    /// patterns and the length interval, each pattern truncated to 80 characters. When
    /// one is truncated, a short hash of the spec follows, so two keys that differ only
    /// past the cut still render differently (#728 review F5).
    #[must_use]
    pub fn display(&self) -> String {
        let truncated = self.patterns.iter().any(|p| p.chars().count() > 80);
        let mut parts: Vec<String> = self
            .patterns
            .iter()
            .map(|p| {
                let mut s: String = p.chars().take(80).collect();
                if p.chars().count() > 80 {
                    s.push('…');
                }
                format!("pattern {s:?}")
            })
            .collect();
        match (self.min_len, self.max_len) {
            (0, None) => {}
            (a, Some(b)) if a == b => parts.push(format!("length {a}")),
            (a, b) => {
                if a > 0 {
                    parts.push(format!("minLength {a}"));
                }
                if let Some(b) = b {
                    parts.push(format!("maxLength {b}"));
                }
            }
        }
        if truncated {
            // FNV-1a over the spec: stable across runs and platforms.
            let h = self.spec.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            });
            parts.push(format!("#{:08x}", h >> 32));
        }
        format!("xsd:string[{}]", parts.join(", "))
    }
}

impl PartialEq for LangKey {
    fn eq(&self, other: &Self) -> bool {
        self.spec == other.spec
    }
}
impl Eq for LangKey {}

impl std::fmt::Debug for LangKey {
    /// The display form, never the (possibly long) spec.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display())
    }
}

fn hex(s: &str) -> String {
    use std::fmt::Write;
    s.bytes()
        .fold(String::with_capacity(2 * s.len()), |mut o, b| {
            let _ = write!(o, "{b:02x}");
            o
        })
}

fn unhex(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// The canonical spec of a restriction: `<min>-<max or *>` then `.<hex pattern>` per
/// pattern, sorted and de-duplicated (repeated `pattern` facets are a conjunction, OWL 2
/// Direct Semantics §2.2 Table 3, so their order is irrelevant).
fn spec_of(min: u64, max: Option<u64>, patterns: &BTreeSet<String>) -> String {
    let mut s = format!("{min}-{}", max.map_or("*".to_string(), |m| m.to_string()));
    for p in patterns {
        s.push('.');
        s.push_str(&hex(p));
    }
    s
}

fn parse_spec(spec: &str) -> Option<(u64, Option<u64>, BTreeSet<String>)> {
    let mut parts = spec.split('.');
    let (lo, hi) = parts.next()?.split_once('-')?;
    let min: u64 = lo.parse().ok()?;
    let max: Option<u64> = if hi == "*" {
        None
    } else {
        Some(hi.parse().ok()?)
    };
    let patterns: BTreeSet<String> = parts.map(unhex).collect::<Option<_>>()?;
    // Only canonical specs decode: a re-encoding must give the same text.
    (spec_of(min, max, &patterns) == spec).then_some((min, max, patterns))
}

/// What a spec compiles to.
#[derive(Clone)]
enum Compiled {
    /// No exact language (an invalid or refused pattern, or a budget cut).
    Unsupported,
    /// The normalised value set.
    Value(StrSet),
}

fn memo() -> &'static Mutex<HashMap<String, Compiled>> {
    static MEMO: OnceLock<Mutex<HashMap<String, Compiled>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Clear the process-wide compile memo (tests: answers must not depend on it).
pub fn clear_memo() {
    if let Ok(mut m) = memo().lock() {
        m.clear();
    }
}

/// Compile a spec under its own fixed budget and normalise it. Deterministic in `spec`.
fn compile_uncached(spec: &str) -> Compiled {
    let Some((min, max, patterns)) = parse_spec(spec) else {
        return Compiled::Unsupported;
    };
    let b = Budget::default();
    let lang = Lang::from_patterns(patterns.iter().map(String::as_str), &b)
        .and_then(|l| l.with_length(min, max, &b));
    let Ok(lang) = lang else {
        return Compiled::Unsupported;
    };
    if lang.is_universal() {
        return Compiled::Value(StrSet::Top);
    }
    match lang.words(ENUMERATE_LIMIT, &b) {
        Ok(Some(words)) => return Compiled::Value(StrSet::Set(words.into_iter().collect())),
        Ok(None) => {}
        Err(_) => return Compiled::Unsupported,
    }
    Compiled::Value(StrSet::Lang(Arc::new(LangKey {
        spec: spec.to_string(),
        lang,
        min_len: min,
        max_len: max,
        patterns: patterns.into_iter().collect(),
    })))
}

fn compile(spec: &str) -> Compiled {
    if let Ok(m) = memo().lock()
        && let Some(c) = m.get(spec)
    {
        return c.clone();
    }
    let c = compile_uncached(spec);
    if let Ok(mut m) = memo().lock()
        && m.len() < MEMO_CAP
    {
        m.insert(spec.to_string(), c.clone());
    }
    c
}

/// The value set of `DatatypeRestriction(xsd:string, facets)`, or `None` when it has no
/// exact key: a facet other than `pattern` / `length` / `minLength` / `maxLength`, a
/// malformed facet value, an invalid or refused pattern, or a budget cut.
pub(crate) fn restriction<A: ForIRI>(facets: &[FacetRestriction<A>]) -> Option<StrSet> {
    if !string_lang_keys_enabled() {
        return None;
    }
    let mut min: u64 = 0;
    let mut max: Option<u64> = None;
    let mut patterns: BTreeSet<String> = BTreeSet::new();
    for fr in facets {
        match fr.f {
            Facet::Pattern => {
                patterns.insert(string_value(&fr.l)?);
            }
            Facet::Length => {
                let n = length_value(&fr.l)?;
                min = min.max(n);
                max = Some(max.map_or(n, |m| m.min(n)));
            }
            Facet::MinLength => min = min.max(length_value(&fr.l)?),
            Facet::MaxLength => {
                let n = length_value(&fr.l)?;
                max = Some(max.map_or(n, |m| m.min(n)));
            }
            _ => return None,
        }
    }
    if patterns.iter().map(String::len).sum::<usize>() > MAX_SPEC_PATTERN_BYTES {
        return None;
    }
    match compile(&spec_of(min, max, &patterns)) {
        Compiled::Value(v) => Some(v),
        Compiled::Unsupported => None,
    }
}

/// A `pattern` facet value: a plain or `xsd:string` literal.
fn string_value<A: ForIRI>(l: &Literal<A>) -> Option<String> {
    crate::data_axioms::exact_string_literal(l)
}

/// A length facet value: an integer-typed literal whose lexical form is `[+]?[0-9]+`. Any
/// other form (whitespace included: OWL 2 has no pre-lexical step) is not accepted.
fn length_value<A: ForIRI>(l: &Literal<A>) -> Option<u64> {
    const INTEGER_TYPES: &[&str] = &[
        "nonNegativeInteger",
        "integer",
        "positiveInteger",
        "int",
        "long",
        "short",
        "byte",
        "unsignedInt",
        "unsignedLong",
        "unsignedShort",
        "unsignedByte",
    ];
    let Literal::Datatype {
        literal,
        datatype_iri,
    } = l
    else {
        return None;
    };
    let local = datatype_iri
        .as_ref()
        .strip_prefix("http://www.w3.org/2001/XMLSchema#")?;
    if !INTEGER_TYPES.contains(&local) {
        return None;
    }
    let digits = literal.strip_prefix('+').unwrap_or(literal);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Decode a key from its spec (the IRI suffix after `~`).
pub(crate) fn decode(spec: &str) -> Option<StrSet> {
    match compile(spec) {
        Compiled::Value(v @ StrSet::Lang(_)) => Some(v),
        // A canonical `Lang` spec never normalises to anything else; refuse rather than
        // guess if one does.
        _ => None,
    }
}

/// `a ∩ b` for two keys: the conjunction of their specs, compiled and normalised.
/// `None` if it has no exact key.
pub(crate) fn conjunction(a: &LangKey, b: &LangKey) -> Option<StrSet> {
    let min = a.min_len.max(b.min_len);
    let max = match (a.max_len, b.max_len) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (x, y) => x.or(y),
    };
    let patterns: BTreeSet<String> = a.patterns.iter().chain(&b.patterns).cloned().collect();
    if patterns.iter().map(String::len).sum::<usize>() > MAX_SPEC_PATTERN_BYTES {
        return None;
    }
    match compile(&spec_of(min, max, &patterns)) {
        Compiled::Value(v) => Some(v),
        Compiled::Unsupported => None,
    }
}

// ── Per-conversion relation budget ──────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Rel {
    Subset,
    Disjoint,
}

/// `(spec a, spec b, relation)`.
type RelKey = (String, String, Rel);

thread_local! {
    static SPENT: Cell<u64> = const { Cell::new(0) };
    static CUT: Cell<bool> = const { Cell::new(false) };
    /// `(spec a, spec b, relation) → (answer, work it cost)`. Per conversion.
    static RELATIONS: RefCell<HashMap<RelKey, (bool, u64)>> =
        RefCell::new(HashMap::new());
}

/// Reset the relation budget, cut flag and relation memo: called at the start of each
/// conversion.
pub(crate) fn begin_conversion() {
    SPENT.set(0);
    CUT.set(false);
    RELATIONS.with_borrow_mut(HashMap::clear);
}

/// Whether a relation was cut in this conversion (then recorded as
/// [`STRING_LANG_DROP_KIND`]).
pub(crate) fn conversion_was_cut() -> bool {
    CUT.get()
}

/// Decide `rel(a, b)` within the conversion's remaining budget. The work charged is the
/// work the computation took, also on a memo hit, so the memo changes only speed.
fn relation(a: &LangKey, b: &LangKey, rel: Rel, cut_answer: bool) -> bool {
    let key = (a.spec.clone(), b.spec.clone(), rel);
    if let Some((answer, cost)) = RELATIONS.with_borrow(|m| m.get(&key).copied()) {
        let spent = SPENT.get().saturating_add(cost);
        SPENT.set(spent);
        if spent > string_lang_work() {
            CUT.set(true);
            return cut_answer;
        }
        return answer;
    }
    let remaining = string_lang_work().saturating_sub(SPENT.get());
    let budget = Budget::new(16_384, 131_072, 100_000, remaining);
    let r = match rel {
        Rel::Subset => a.lang.is_subset(&b.lang, &budget),
        Rel::Disjoint => a.lang.is_disjoint(&b.lang, &budget),
    };
    SPENT.set(SPENT.get().saturating_add(budget.used()));
    if let Ok(answer) = r {
        RELATIONS.with_borrow_mut(|m| m.insert(key, (answer, budget.used())));
        answer
    } else {
        CUT.set(true);
        cut_answer
    }
}

/// `L(a) ⊆ L(b)`; on a budget cut, `false` (a missing edge: sound).
pub(crate) fn lang_subset(a: &LangKey, b: &LangKey) -> bool {
    a.spec == b.spec || relation(a, b, Rel::Subset, false)
}

/// `L(a) ∩ L(b) = ∅`; on a budget cut, `false` (sound).
pub(crate) fn lang_disjoint(a: &LangKey, b: &LangKey) -> bool {
    a.spec != b.spec && relation(a, b, Rel::Disjoint, false)
}

/// Whether every member of `set` is a string of XML `Char`s, a value a range can decide.
/// A member outside `Char` is never concluded from: it "may be in" any range, so a
/// set holding one is neither disjoint from nor counted against another (#728 review
/// F2/N1; the contract of `literal_provably_outside_range`).
#[must_use]
pub fn all_in_xml_char(set: &BTreeSet<String>) -> bool {
    set.iter().all(|s| owl_dl_strings::class::str_in_sigma(s))
}

/// `L(a) ⊆ S` for a finite set `S`: `a` has at most `|S|` strings, all in `S`. A key is
/// normally not finite with ≤ [`ENUMERATE_LIMIT`] strings (it would be a `Set`), so this
/// is computed only when `|S|` is larger; for the rare key that is, `false` is a miss.
/// On a budget cut, `false`.
pub(crate) fn lang_within_set(a: &LangKey, s: &BTreeSet<String>) -> bool {
    if s.len() <= ENUMERATE_LIMIT {
        return false;
    }
    let remaining = string_lang_work().saturating_sub(SPENT.get());
    let budget = Budget::new(16_384, 131_072, 100_000, remaining);
    let r = a.lang.words(s.len(), &budget);
    SPENT.set(SPENT.get().saturating_add(budget.used()));
    match r {
        Ok(Some(words)) => words.iter().all(|w| s.contains(w)),
        Ok(None) => false,
        Err(_) => {
            CUT.set(true);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key is inside a set of at most `ENUMERATE_LIMIT` strings only if it is a small
    /// finite language that could not be enumerated, and then this answers `false` (a
    /// miss); inside a larger set, only if every string is a member.
    #[test]
    fn a_key_is_inside_a_finite_set_only_if_every_string_is() {
        begin_conversion();
        let StrSet::Lang(k) = decode(&spec_of(0, None, &["[a-j][0-9]".to_string()].into()))
            .expect("a key (100 strings)")
        else {
            panic!("a key")
        };
        let all: BTreeSet<String> = ('a'..='j')
            .flat_map(|a| ('0'..='9').map(move |b| format!("{a}{b}")))
            .collect();
        assert!(lang_within_set(&k, &all));
        let mut most = all.clone();
        most.remove("j9");
        assert!(!lang_within_set(&k, &most));
        let small: BTreeSet<String> = all.iter().take(ENUMERATE_LIMIT).cloned().collect();
        assert!(!lang_within_set(&k, &small));
        assert!(!StrSet::Lang(k.clone()).subset(&StrSet::Set(small)));
        assert!(StrSet::Lang(k).subset(&StrSet::Set(all)));
    }

    /// #728 review F5: keys that differ only past the display cut render differently.
    #[test]
    fn a_truncated_display_is_still_distinct() {
        let long = "a".repeat(90);
        let key = |tail: &str| {
            let StrSet::Lang(k) =
                decode(&spec_of(0, None, &[format!("{long}{tail}+")].into())).expect("a key")
            else {
                panic!("a key")
            };
            k.display()
        };
        let (x, y) = (key("x"), key("y"));
        assert_ne!(x, y);
        assert!(x.contains('…') && x.contains('#'), "{x}");
        let StrSet::Lang(short) =
            decode(&spec_of(0, None, &["[a-z]+".to_string()].into())).expect("a key")
        else {
            panic!("a key")
        };
        assert_eq!(short.display(), r#"xsd:string[pattern "[a-z]+"]"#);
    }

    #[test]
    fn specs_are_canonical_and_round_trip() {
        let ps: BTreeSet<String> = ["b".to_string(), "a.c".to_string()].into_iter().collect();
        let s = spec_of(2, Some(9), &ps);
        assert_eq!(parse_spec(&s), Some((2, Some(9), ps.clone())));
        assert_eq!(parse_spec("2-9"), Some((2, Some(9), BTreeSet::new())));
        // Non-canonical forms are refused.
        assert_eq!(parse_spec("02-9"), None);
        assert_eq!(
            parse_spec(&format!("2-9.{}.{}", hex("b"), hex("a.c"))),
            None
        );
        assert_eq!(parse_spec("2-9.zz"), None);
    }
}
