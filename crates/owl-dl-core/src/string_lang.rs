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

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

/// #722 stage 2b: the six string datatypes OWL 2 derives from `xsd:string` (Structural
/// Specification §4.3), each with a pattern whose language is its value space. OWL 2
/// applies no whitespace normalisation (the `whiteSpace` facet is not among its facets,
/// and XSD 1.1 §2.3 lets a system take lexical forms raw), so each lexical space equals
/// its value space and the lexical-to-value mapping is the identity (XSD 1.1 §3.3.1.2):
/// `" a "^^xsd:token` is ill-typed, not `"a"`.
///
/// - `normalizedString`: no `#x9`, `#xA`, `#xD` (XSD 1.1 §3.4.1).
/// - `token`: that, and no leading, trailing or doubled `#x20` (§3.4.2). XSD's `\s` is
///   `[#x20\t\n\r]`.
/// - `language`: XSD 1.1 §3.4.3's own pattern, "the only normative constraint".
/// - `NMTOKEN`, `Name`: XML's `Nmtoken` (`(NameChar)+`) and `Name` (`NameStartChar
///   (NameChar)*`), the facet patterns of §3.4.4 / §3.4.6. XSD 1.1 cites XML 1.1 (Second
///   Edition) and allows XML 1.0 (Fifth Edition); their `[4] NameStartChar` and `[4a]
///   NameChar` are identical, and `\i` / `\c` are exactly those
///   ([`owl_dl_strings::unicode::name_start_char`], pinned by a test).
/// - `NCName`: Namespaces in XML's `NCName`, a `Name` without `:` (1.1: `NCNameStartChar
///   ::= NameStartChar - ':'`, `NCNameChar ::= NameChar - ':'`; 1.0 Third Edition: `Name -
///   (Char* ':' Char*)`), the second conjunct of §3.4.7's facet.
pub const DERIVED_STRING_TYPES: [(&str, &str); 6] = [
    ("normalizedString", r"[^\t\n\r]*"),
    ("token", r"([^\s]+( [^\s]+)*)?"),
    ("language", "[a-zA-Z]{1,8}(-[a-zA-Z0-9]{1,8})*"),
    ("NMTOKEN", r"\c+"),
    ("Name", r"\i\c*"),
    ("NCName", r"[\i-[:]][\c-[:]]*"),
];

/// The derived string types, narrowest first: each is a subset of every later one (XSD 1.1
/// Part 2 §3.4; `string_lang_derived.rs` `h01_chain`).
const NARROWEST_FIRST: [&str; 6] = [
    "language",
    "NCName",
    "Name",
    "NMTOKEN",
    "token",
    "normalizedString",
];

/// The pattern of a derived string datatype ([`DERIVED_STRING_TYPES`]), by IRI.
#[must_use]
pub fn derived_pattern(iri: &str) -> Option<&'static str> {
    let local = iri.strip_prefix(XSD)?;
    DERIVED_STRING_TYPES
        .iter()
        .find(|(n, _)| *n == local)
        .map(|(_, p)| *p)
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
        // #722 stage 2b: a derived type's pattern is shown as the type. The derived types
        // form one chain (language ⊑ NCName ⊑ Name ⊑ NMTOKEN ⊑ token ⊑ normalizedString), so
        // the narrowest one present is the base and implies the others, which are dropped.
        let mut base = "xsd:string".to_string();
        for (n, p) in NARROWEST_FIRST
            .iter()
            .filter_map(|n| DERIVED_STRING_TYPES.iter().find(|(m, _)| m == n))
        {
            if let Some(i) = parts.iter().position(|s| *s == format!("pattern {p:?}")) {
                parts.remove(i);
                if base == "xsd:string" {
                    base = format!("xsd:{n}");
                }
            }
        }
        if parts.is_empty() && base != "xsd:string" {
            return base;
        }
        format!("{base}[{}]", parts.join(", "))
    }
}

impl PartialEq for LangKey {
    fn eq(&self, other: &Self) -> bool {
        self.spec == other.spec
    }
}
impl Eq for LangKey {}
/// By spec, as equality is (#722 stage 2b): a key's identity is its content.
impl std::hash::Hash for LangKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.spec.hash(h);
    }
}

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

/// The value set of `DatatypeRestriction(base, facets)` for `base` `xsd:string` or a
/// derived string type (#722 stage 2b), or `None` when it has no exact key: another base, a
/// facet other than `pattern` / `length` / `minLength` / `maxLength`, a malformed facet
/// value, an invalid or refused pattern, or a budget cut. A derived base adds its pattern
/// ([`DERIVED_STRING_TYPES`]): facets apply to the lexical form (XSD 1.1 §2.1), which is
/// the value, so the conjunction is exact.
pub(crate) fn restriction<A: ForIRI>(base: &str, facets: &[FacetRestriction<A>]) -> Option<StrSet> {
    if !string_lang_keys_enabled() {
        return None;
    }
    let mut min: u64 = 0;
    let mut max: Option<u64> = None;
    let mut patterns: BTreeSet<String> = BTreeSet::new();
    if base != XSD_STRING {
        patterns.insert(derived_pattern(base)?.to_string());
    }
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

/// #722 stage 2b: a bare derived string datatype as a key (always a `Lang`: each is infinite).
pub(crate) fn derived_type(iri: &str) -> Option<StrSet> {
    let p = derived_pattern(iri)?;
    if !string_lang_keys_enabled() {
        return None;
    }
    match compile(&spec_of(0, None, &[p.to_string()].into())) {
        Compiled::Value(v) => Some(v),
        Compiled::Unsupported => None,
    }
}

/// #722 stage 2b: the string value of `"lex"^^dt` for a derived string datatype `dt`, when
/// `lex` is in its lexical space (then the value is `lex` itself: the same data value as
/// `"lex"^^xsd:string`, XSD 1.1 §2.2.1 and §3.3.1.1). `None` for an ill-typed literal
/// (including one outside XML `Char`), which is never concluded from (#728 N1).
pub(crate) fn derived_literal(lex: &str, dt: &str) -> Option<String> {
    match derived_type(dt)? {
        StrSet::Lang(k) if k.lang().contains(lex) => Some(lex.to_string()),
        _ => None,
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

/// Decide `rel(a, b)` within the conversion's remaining budget; `None` on a cut. The work
/// charged is the work the computation took, also on a memo hit, so the memo changes only
/// speed.
fn relation(a: &LangKey, b: &LangKey, rel: Rel) -> Option<bool> {
    let key = (a.spec.clone(), b.spec.clone(), rel);
    if let Some((answer, cost)) = RELATIONS.with_borrow(|m| m.get(&key).copied()) {
        let spent = SPENT.get().saturating_add(cost);
        SPENT.set(spent);
        if spent > string_lang_work() {
            CUT.set(true);
            return None;
        }
        return Some(answer);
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
        Some(answer)
    } else {
        CUT.set(true);
        None
    }
}

// ── Explicit budgets: the string-set API outside conversion (#722 stage 2b, for stage 3b) ──

/// A work budget for the `StrSet` operations (`subset_in`, `disjoint_in`, `intersect_in`,
/// [`is_empty_in`], `count_in`). A unit is one unit of `owl_dl_strings::Budget::work`:
/// roughly one transition or subset entry visited while building or walking an
/// automaton, the unit of `RUSTDL_STRING_LANG_WORK`. The state and transition caps are the
/// defaults (16,384 states, 131,072 transitions). Compiling a key from its spec is not
/// charged: it runs under its own fixed budget, so a result depends only on the operands'
/// specs and the units.
pub struct StrWork {
    mode: WorkMode,
}

enum WorkMode {
    /// The current conversion's budget, relation memo and cut flag: the conversion-time
    /// wrappers (`StrSet::subset` …) use it, so they behave exactly as before.
    Conversion,
    Explicit {
        budget: Budget,
        cut: bool,
    },
}

impl StrWork {
    /// A budget of `units` work units.
    #[must_use]
    pub fn new(units: u64) -> Self {
        Self {
            mode: WorkMode::Explicit {
                budget: Budget::new(16_384, 131_072, 100_000, units),
                cut: false,
            },
        }
    }

    /// The current conversion's budget (see [`begin_conversion`]).
    pub(crate) fn conversion() -> Self {
        Self {
            mode: WorkMode::Conversion,
        }
    }

    /// Units spent so far.
    #[must_use]
    pub fn spent(&self) -> u64 {
        match &self.mode {
            WorkMode::Conversion => SPENT.get(),
            WorkMode::Explicit { budget, .. } => budget.used(),
        }
    }

    /// Whether some operation on this budget was cut.
    #[must_use]
    pub fn was_cut(&self) -> bool {
        match &self.mode {
            WorkMode::Conversion => CUT.get(),
            WorkMode::Explicit { cut, .. } => *cut,
        }
    }

    /// Run `f` on this budget; `None` (and the cut recorded) if it ran out.
    pub(crate) fn run<T>(
        &mut self,
        f: impl FnOnce(&Budget) -> Result<T, owl_dl_strings::Error>,
    ) -> Option<T> {
        match &mut self.mode {
            WorkMode::Conversion => {
                let remaining = string_lang_work().saturating_sub(SPENT.get());
                let budget = Budget::new(16_384, 131_072, 100_000, remaining);
                let r = f(&budget);
                SPENT.set(SPENT.get().saturating_add(budget.used()));
                r.inspect_err(|_| CUT.set(true)).ok()
            }
            WorkMode::Explicit { budget, cut } => f(budget).inspect_err(|_| *cut = true).ok(),
        }
    }
}

/// How many strings a `StrSet` holds (`StrSet::count_in`). More than `u64::MAX` is
/// `Infinite`, the sound side for a capacity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrCount {
    Finite(u64),
    Infinite,
}

/// `L(a) ⊆ L(b)` on `work`; `None` on a cut.
pub(crate) fn lang_subset_in(a: &LangKey, b: &LangKey, work: &mut StrWork) -> Option<bool> {
    if a.spec == b.spec {
        return Some(true);
    }
    match work.mode {
        WorkMode::Conversion => relation(a, b, Rel::Subset),
        WorkMode::Explicit { .. } => work.run(|bg| a.lang.is_subset(&b.lang, bg)),
    }
}

/// `L(a) ∩ L(b) = ∅` on `work`; `None` on a cut. A key is never empty, so equal specs
/// are not disjoint.
pub(crate) fn lang_disjoint_in(a: &LangKey, b: &LangKey, work: &mut StrWork) -> Option<bool> {
    if a.spec == b.spec {
        return Some(false);
    }
    match work.mode {
        WorkMode::Conversion => relation(a, b, Rel::Disjoint),
        WorkMode::Explicit { .. } => work.run(|bg| a.lang.is_disjoint(&b.lang, bg)),
    }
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
    lang_within_set_in(a, s, &mut StrWork::conversion()).unwrap_or(false)
}

/// `L(a) ⊆ S` on `work`, exactly (no size shortcut); `None` on a cut.
pub(crate) fn lang_within_set_in(
    a: &LangKey,
    s: &BTreeSet<String>,
    work: &mut StrWork,
) -> Option<bool> {
    work.run(|bg| a.lang.words(s.len(), bg))
        .map(|w| w.is_some_and(|words| words.iter().all(|w| s.contains(w))))
}

/// Whether `⋂ pos ∖ ⋃ neg` is empty, on `work`; `None` on a cut (#722 stage 2b, for stage 3b's
/// per-value-node check). An empty `pos` is Σ*. Operands are taken in `content_key`
/// order, so where a cut lands does not depend on the order given. A `Set` member of
/// `pos` outside XML `Char` is never concluded from: it survives every filter, so the
/// answer is then `Some(false)` (#728 N1).
#[must_use]
pub fn is_empty_in(pos: &[&StrSet], neg: &[&StrSet], work: &mut StrWork) -> Option<bool> {
    let mut pos: Vec<&StrSet> = pos.to_vec();
    let mut neg: Vec<&StrSet> = neg.to_vec();
    pos.sort_by_cached_key(|s| s.content_key());
    neg.sort_by_cached_key(|s| s.content_key());
    let sets: Vec<&BTreeSet<String>> = pos
        .iter()
        .filter_map(|s| match s {
            StrSet::Set(m) => Some(m),
            _ => None,
        })
        .collect();
    if sets.iter().any(|m| !all_in_xml_char(m)) {
        return Some(false);
    }
    if let Some((first, rest)) = sets.split_first() {
        // A finite candidate set: filter it, no automaton needed.
        let left = first.iter().filter(|w| {
            rest.iter().all(|m| m.contains(*w))
                && pos.iter().all(|s| s.contains(w))
                && !neg.iter().any(|s| s.contains(w))
        });
        return Some(left.count() == 0);
    }
    if neg.iter().any(|s| matches!(s, StrSet::Top)) {
        return Some(true);
    }
    let langs: Vec<&LangKey> = pos
        .iter()
        .filter_map(|s| match s {
            StrSet::Lang(k) => Some(&**k),
            _ => None,
        })
        .collect();
    work.run(|bg| {
        let mut acc = match langs.split_first() {
            Some((k, _)) => k.lang.clone(),
            None => Lang::universal(),
        };
        for k in langs.iter().skip(1) {
            acc = acc.intersect(&k.lang, bg)?;
        }
        for s in &neg {
            match s {
                StrSet::Top => unreachable!("handled above"),
                StrSet::Lang(k) => acc = acc.difference(&k.lang, bg)?,
                StrSet::Set(m) => {
                    // Members outside Σ are in no Σ-language: removing them is a no-op.
                    let words: Vec<&str> = m
                        .iter()
                        .map(String::as_str)
                        .filter(|w| owl_dl_strings::class::str_in_sigma(w))
                        .collect();
                    if let Some(l) = Lang::from_words(words, bg)? {
                        acc = acc.difference(&l, bg)?;
                    }
                }
            }
        }
        Ok(acc.is_empty())
    })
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

    // ── #722 stage 2b: derived string types ─────────────────────────────────────

    /// Risk 1: `\i` and `\c` are exactly XML's `[4] NameStartChar` and `[4a] NameChar`,
    /// copied here from XML 1.0 (Fifth Edition) §2.3, which is character-for-character the
    /// same in XML 1.1 (Second Edition) §2.3 (the two editions XSD 1.1 allows). Within Σ.
    #[test]
    fn name_classes_are_the_xml_productions() {
        use owl_dl_strings::class::IntervalSet;
        let name_start: [(u32, u32); 16] = [
            (0x3A, 0x3A), // ":"
            (0x41, 0x5A), // [A-Z]
            (0x5F, 0x5F), // "_"
            (0x61, 0x7A), // [a-z]
            (0xC0, 0xD6),
            (0xD8, 0xF6),
            (0xF8, 0x2FF),
            (0x370, 0x37D),
            (0x37F, 0x1FFF),
            (0x200C, 0x200D),
            (0x2070, 0x218F),
            (0x2C00, 0x2FEF),
            (0x3001, 0xD7FF),
            (0xF900, 0xFDCF),
            (0xFDF0, 0xFFFD),
            (0x1_0000, 0xE_FFFF),
        ];
        // NameChar ::= NameStartChar | "-" | "." | [0-9] | #xB7 | [#x0300-#x036F] |
        //              [#x203F-#x2040]
        let extra: [(u32, u32); 5] = [
            (0x2D, 0x2D),
            (0x2E, 0x2E),
            (0x30, 0x39),
            (0xB7, 0xB7),
            (0x0300, 0x036F),
        ];
        let sigma = IntervalSet::sigma();
        let set = |rs: &[(u32, u32)]| {
            rs.iter().fold(IntervalSet::empty(), |acc, &(lo, hi)| {
                acc.union(&IntervalSet::range(lo, hi))
            })
        };
        let i = set(&name_start).intersect(&sigma);
        let c = set(&name_start)
            .union(&set(&extra))
            .union(&IntervalSet::range(0x203F, 0x2040))
            .intersect(&sigma);
        assert_eq!(owl_dl_strings::unicode::name_start_char(), i);
        assert_eq!(owl_dl_strings::unicode::name_char(), c);
    }

    fn derived(n: &str) -> Arc<LangKey> {
        let Some(StrSet::Lang(k)) = derived_type(&format!("{XSD}{n}")) else {
            panic!("{n}: a key")
        };
        k
    }

    /// Each derived type's value space, at its edges (XSD 1.1 §3.4.1–§3.4.7).
    #[test]
    fn derived_types_are_their_value_spaces() {
        let cases: &[(&str, &str, bool)] = &[
            ("normalizedString", "", true),
            ("normalizedString", " a  b ", true),
            ("normalizedString", "a\tb", false),
            ("normalizedString", "a\nb", false),
            ("normalizedString", "a\rb", false),
            ("token", "", true),
            ("token", "a b", true),
            ("token", " a", false),
            ("token", "a ", false),
            ("token", "a  b", false),
            ("token", "a\tb", false),
            ("language", "en", true),
            ("language", "en-US", true),
            ("language", "x-a1b2c3d4", true),
            ("language", "", false),
            ("language", "abcdefghi", false),
            ("language", "en_US", false),
            ("language", "en-", false),
            ("language", "1en", false),
            ("NMTOKEN", "1a", true),
            ("NMTOKEN", "\u{b7}a", true),
            ("NMTOKEN", "a:b", true),
            ("NMTOKEN", "", false),
            ("NMTOKEN", "a b", false),
            ("Name", "a:b", true),
            ("Name", ":a", true),
            ("Name", "_a-1.b", true),
            ("Name", "é中", true),
            ("Name", "1a", false),
            ("Name", "\u{b7}a", false),
            ("Name", "-a", false),
            ("Name", "", false),
            ("NCName", "a-b", true),
            ("NCName", "a:b", false),
            ("NCName", ":a", false),
            ("NCName", "1a", false),
        ];
        for (n, s, inside) in cases {
            assert_eq!(derived(n).lang().contains(s), *inside, "{s:?} in xsd:{n}");
        }
    }

    /// A well-typed derived literal is its string; an ill-typed one is nothing (#722 stage 2b:
    /// OWL 2 takes lexical forms raw, so `" a "^^xsd:token` is not `"a"`).
    #[test]
    fn derived_literals_are_their_strings_when_well_typed() {
        let t = format!("{XSD}token");
        assert_eq!(derived_literal("a b", &t), Some("a b".to_string()));
        assert_eq!(derived_literal(" a ", &t), None);
        assert_eq!(derived_literal("a:b", &format!("{XSD}NCName")), None);
        assert_eq!(derived_literal("en_US", &format!("{XSD}language")), None);
        assert_eq!(
            derived_literal("x\u{1}y", &format!("{XSD}normalizedString")),
            None
        );
        assert_eq!(derived_literal("a", &format!("{XSD}integer")), None);
    }

    /// A derived key displays as its type; it is the same key as the pattern spelled out.
    #[test]
    fn a_derived_key_displays_as_its_type() {
        assert_eq!(derived("Name").display(), "xsd:Name");
        let spelled = decode(&spec_of(0, None, &[r"\i\c*".to_string()].into()));
        assert_eq!(spelled, Some(StrSet::Lang(derived("Name"))));
        let StrSet::Lang(k) = decode(&spec_of(
            0,
            Some(3),
            &[r"\i\c*".to_string(), "[a-z]+".to_string()].into(),
        ))
        .expect("a key") else {
            panic!("a key")
        };
        assert_eq!(k.display(), r#"xsd:Name[pattern "[a-z]+", maxLength 3]"#);
        // #733 review F4: with several derived patterns, the narrowest type is shown (the
        // chain is total, so it implies the others), whatever the table order.
        let pat = |n: &str| {
            derived_pattern(&format!("{XSD}{n}"))
                .expect("derived")
                .to_string()
        };
        for (types, shown) in [
            (&["token", "Name"][..], "xsd:Name"),
            (&["normalizedString", "NCName", "NMTOKEN"][..], "xsd:NCName"),
            (&["language", "token"][..], "xsd:language"),
        ] {
            let spec = spec_of(0, None, &types.iter().map(|n| pat(n)).collect());
            let Some(StrSet::Lang(k)) = decode(&spec) else {
                panic!("a key")
            };
            assert_eq!(k.display(), shown, "{types:?}");
        }
    }

    // ── #722 stage 2b: the explicit-budget API (for stage 3b) ───────────────────────

    /// Every string over `{a, b, c}` of length ≤ 7: the brute-force universe. Each key
    /// below has `maxLength` ≤ 7 and patterns over these letters, so its whole language
    /// lies in it.
    fn universe() -> Vec<String> {
        let mut all = vec![String::new()];
        let mut layer = vec![String::new()];
        for _ in 0..7 {
            layer = layer
                .iter()
                .flat_map(|w| ['a', 'b', 'c'].map(|c| format!("{w}{c}")))
                .collect();
            all.extend(layer.iter().cloned());
        }
        all
    }

    /// Mostly wide languages (they stay `Lang` at lengths up to 7), a few narrow ones (they
    /// become `Set`).
    const PATS: [&str; 12] = [
        "[abc]*",
        "[ab]*",
        "[abc]*a[abc]*",
        "[bc]+",
        "[abc]*b",
        "(a|b)[abc]*",
        "[abc]*(ab|ca)[abc]*",
        "c*[ab]+[abc]*",
        "[ac]{2,}[abc]*",
        "a*",
        "a?b?c?",
        "(a|bc)*",
    ];

    /// A tiny deterministic generator (no dependency).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            usize::try_from((self.0 >> 33) % n as u64).expect("fits")
        }
    }

    /// A random operand: a key (one or two patterns, a length window within 0..=7) or a
    /// finite set drawn from the universe. Many keys hold more than 64 strings, so they stay
    /// `Lang` (the tests below count that they do).
    fn operand(r: &mut Rng, u: &[String]) -> StrSet {
        if r.next(4) == 0 {
            let n = r.next(40);
            return StrSet::Set((0..n).map(|_| u[r.next(u.len())].clone()).collect());
        }
        let mut pats: BTreeSet<String> = BTreeSet::new();
        for _ in 0..=r.next(2) {
            pats.insert(PATS[r.next(PATS.len())].to_string());
        }
        let min = r.next(3) as u64;
        let max = (min + 4 + r.next(4) as u64).min(7);
        let Compiled::Value(v) = compile(&spec_of(min, Some(max), &pats)) else {
            panic!("compiles")
        };
        v
    }

    fn members(s: &StrSet, u: &[String]) -> BTreeSet<String> {
        u.iter().filter(|w| s.contains(w)).cloned().collect()
    }

    /// Every operation agrees with brute force on 600 random operand pairs and 300 random
    /// emptiness questions, at an ample budget. The counts prove the automaton paths are
    /// reached: `Lang` pairs, and emptiness that only the negatives produce (a third of the
    /// questions subtract a superset of the first positive).
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn the_api_agrees_with_brute_force() {
        let u = universe();
        let mut r = Rng(722);
        let (mut lang_pairs, mut emptied_by_neg) = (0, 0);
        for _ in 0..600 {
            let (x, y) = (operand(&mut r, &u), operand(&mut r, &u));
            if matches!((&x, &y), (StrSet::Lang(_), StrSet::Lang(_))) {
                lang_pairs += 1;
            }
            let (mx, my) = (members(&x, &u), members(&y, &u));
            let w = &mut StrWork::new(u64::MAX / 2);
            assert_eq!(x.subset_in(&y, w), Some(mx.is_subset(&my)), "{x:?} ⊆ {y:?}");
            assert_eq!(
                x.disjoint_in(&y, w),
                Some(mx.is_disjoint(&my)),
                "{x:?} ∩ {y:?}"
            );
            let z = x.intersect_in(&y, w).expect("a product is a key");
            assert_eq!(members(&z, &u), &mx & &my, "{x:?} ∩ {y:?} = {z:?}");
            assert_eq!(
                x.count_in(w),
                Some(StrCount::Finite(mx.len() as u64)),
                "{x:?}"
            );
            assert!(!w.was_cut());
        }
        for _ in 0..300 {
            let pos: Vec<StrSet> = (0..=r.next(3)).map(|_| operand(&mut r, &u)).collect();
            let mut neg: Vec<StrSet> = (0..r.next(3)).map(|_| operand(&mut r, &u)).collect();
            if r.next(3) == 0 {
                // A superset of `pos[0]`, split in two pieces: one key, one finite set.
                let p0 = members(&pos[0], &u);
                let piece = operand(&mut r, &u);
                let rest: BTreeSet<String> =
                    p0.iter().filter(|w| !piece.contains(w)).cloned().collect();
                neg.push(piece);
                neg.push(StrSet::Set(rest));
            }
            let left = u
                .iter()
                .any(|w| pos.iter().all(|s| s.contains(w)) && !neg.iter().any(|s| s.contains(w)));
            let some_without_neg = u.iter().any(|w| pos.iter().all(|s| s.contains(w)));
            if !left && some_without_neg && pos.iter().all(|s| matches!(s, StrSet::Lang(_))) {
                emptied_by_neg += 1;
            }
            let p: Vec<&StrSet> = pos.iter().collect();
            let n: Vec<&StrSet> = neg.iter().collect();
            assert_eq!(
                is_empty_in(&p, &n, &mut StrWork::new(u64::MAX / 2)),
                Some(!left),
                "{pos:?} ∖ {neg:?}"
            );
        }
        assert!(lang_pairs >= 100, "only {lang_pairs} Lang × Lang pairs");
        assert!(
            emptied_by_neg >= 10,
            "only {emptied_by_neg} emptied by negatives"
        );
    }

    /// Negatives that exactly cover the positives, through a key and a finite set:
    /// `[ab]{0,7}` (255 strings) minus the strings with an `a`, minus the 8 strings `b^k`,
    /// is empty; leave out one `b^k` and it is not.
    #[test]
    fn is_empty_in_subtracts_every_negative() {
        let key = |p: &str| decode(&spec_of(0, Some(7), &[p.to_string()].into())).expect("key");
        let pos = key("[ab]*");
        let with_a = key("[ab]*a[ab]*");
        assert!(matches!(
            (&pos, &with_a),
            (StrSet::Lang(_), StrSet::Lang(_))
        ));
        let bs: BTreeSet<String> = (0..=7).map(|k| "b".repeat(k)).collect();
        let w = &mut StrWork::new(1 << 30);
        assert_eq!(
            is_empty_in(&[&pos], &[&with_a, &StrSet::Set(bs.clone())], w),
            Some(true)
        );
        let mut fewer = bs;
        fewer.remove("bbb");
        assert_eq!(
            is_empty_in(&[&pos], &[&with_a, &StrSet::Set(fewer)], w),
            Some(false)
        );
        assert_eq!(is_empty_in(&[&pos], &[&with_a], w), Some(false));
        assert_eq!(is_empty_in(&[&pos, &with_a], &[&with_a], w), Some(true));
    }

    /// Operand order changes neither the answer nor where a cut lands; a budget of 0 cuts
    /// a real product and says so.
    #[test]
    fn is_empty_in_is_order_independent_at_every_budget() {
        let u = universe();
        let mut r = Rng(7);
        let keys = |r: &mut Rng| loop {
            let k = operand(r, &u);
            if matches!(k, StrSet::Lang(_)) {
                return k;
            }
        };
        for _ in 0..40 {
            let pos: Vec<StrSet> = (0..3).map(|_| keys(&mut r)).collect();
            let neg: Vec<StrSet> = (0..2).map(|_| keys(&mut r)).collect();
            for units in [0, 50, 500, 5_000, 50_000, 5_000_000] {
                let run = |p: Vec<&StrSet>, n: Vec<&StrSet>| {
                    let mut w = StrWork::new(units);
                    (is_empty_in(&p, &n, &mut w), w.spent(), w.was_cut())
                };
                let a = run(pos.iter().collect(), neg.iter().collect());
                let b = run(pos.iter().rev().collect(), neg.iter().rev().collect());
                assert_eq!(a, b, "units {units}");
                if units == 0 {
                    assert_eq!(a.0, None, "a product needs work");
                    assert!(a.2);
                }
            }
        }
        // An empty `pos` is Σ*, which no finite subtraction empties.
        let k = keys(&mut r);
        assert_eq!(
            is_empty_in(&[], &[&k], &mut StrWork::new(1 << 30)),
            Some(false)
        );
        assert_eq!(
            is_empty_in(&[], &[&StrSet::Top], &mut StrWork::new(0)),
            Some(true)
        );
    }

    /// A cut is `None`, never a guess; more than `u64::MAX` strings is `Infinite`.
    #[test]
    fn cuts_are_none_and_huge_counts_infinite() {
        let a = decode(&spec_of(0, None, &["[ab]*a[ab]{6}".to_string()].into())).expect("key");
        let b = decode(&spec_of(0, None, &["[ab]*b[ab]{6}".to_string()].into())).expect("key");
        let mut w = StrWork::new(0);
        assert_eq!(a.subset_in(&b, &mut w), None);
        assert_eq!(a.disjoint_in(&b, &mut w), None);
        assert!(w.was_cut());
        let big = decode(&spec_of(0, None, &["[a-z]{20}".to_string()].into())).expect("key");
        assert_eq!(
            big.count_in(&mut StrWork::new(1 << 30)),
            Some(StrCount::Infinite)
        );
        assert_eq!(
            StrSet::Top.count_in(&mut StrWork::new(0)),
            Some(StrCount::Infinite)
        );
    }

    /// A member outside XML `Char` is never concluded from (#728 N1, as agreed for stage 3b).
    #[test]
    fn a_non_char_member_is_never_concluded_from() {
        let x = StrSet::singleton("x\u{1}y".to_string());
        let xb = StrSet::Set(["x\u{1}y".to_string(), "b".to_string()].into());
        let b = StrSet::singleton("b".to_string());
        let l = decode(&spec_of(0, None, &["[^a]*".to_string()].into())).expect("key");
        let w = &mut StrWork::new(1 << 30);
        assert_eq!(x.subset_in(&xb, w), Some(true), "the same literal");
        assert_eq!(x.subset_in(&b, w), Some(false));
        assert_eq!(x.subset_in(&l, w), Some(false));
        assert_eq!(x.disjoint_in(&b, w), Some(false));
        assert_eq!(x.disjoint_in(&l, w), Some(false));
        assert_eq!(x.intersect_in(&b, w), None);
        assert_eq!(x.intersect_in(&l, w), None);
        assert_eq!(l.member("x\u{1}y"), None);
        assert_eq!(l.member("b"), Some(true));
        assert_eq!(is_empty_in(&[&x], &[&StrSet::Top], w), Some(false));
        assert_eq!(is_empty_in(&[&x, &b], &[], w), Some(false));
    }

    /// Content keys and hashes follow content, never the `Arc`.
    #[test]
    fn content_keys_follow_content() {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
        let h = |s: &StrSet| BuildHasherDefault::<DefaultHasher>::default().hash_one(s);
        let a = decode(&spec_of(0, None, &["[ab]+".to_string()].into())).expect("key");
        clear_memo();
        let b = decode(&spec_of(0, None, &["[ab]+".to_string()].into())).expect("key");
        let (StrSet::Lang(ka), StrSet::Lang(kb)) = (&a, &b) else {
            panic!()
        };
        assert!(!Arc::ptr_eq(ka, kb), "two compilations");
        assert_eq!(a, b);
        assert_eq!(a.content_key(), b.content_key());
        assert_eq!(h(&a), h(&b));
        let c = decode(&spec_of(0, None, &["[ab]*".to_string()].into())).expect("key");
        assert_ne!(a.content_key(), c.content_key());
    }
}
