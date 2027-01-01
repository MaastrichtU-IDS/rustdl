//! Conversion from `horned-owl`'s model into our [`InternalOntology`].
//!
//! - Day 10: concept-level conversion ([`convert_class_expression`],
//!   [`convert_object_property`], [`convert_individual`]).
//! - Day 11: axiom-level conversion ([`convert_component`],
//!   [`convert_ontology`]) — this file.
//! - Day 12: reverse conversion + round-trip proptest (still to come).

mod datetime;

use horned_owl::model::{
    AnnotatedComponent, Class, DataRange, Literal, SubObjectPropertyExpression,
};
use horned_owl::model::{ClassExpression, Component, ForIRI, Individual, ObjectPropertyExpression};
use horned_owl::ontology::set::SetOntology;
use thiserror::Error;

use crate::ConceptPool;
use crate::Vocabulary;
use crate::data_axioms::{
    DataIntersectionDkey, DateKey, DateTimeKey, Decimal, FloatRange, IntSet, IntegerRange, LangSet,
    OrdRange, RangeBucket, StrSet, exact_lang_literal, exact_string_literal,
    float_range_holds_nothing, parse_data_intersection_dkey, parse_date, parse_datetime,
    parse_decimal,
};
use crate::ir::{ClassId, ConceptExpr, ConceptId, IndividualId, Role};
use crate::ontology::{Axiom, InternalOntology, SubRolePath};
use crate::set_operands::{Components, Part};

mod data_values;
mod keys;
mod lang_seed;

/// IRI namespace for synthetic *data-key* (`DKey`) classes. These are
/// opaque atomic fillers introduced when lowering `xsd:integer`-typed
/// `DataHasValue` / `DataSomeValuesFrom` restrictions to the
/// object-style `∃p.DKey(range)` encoding (see the data-property arms of
/// [`convert_class_expression`]). They are NOT user classes: the
/// classifier filters this prefix out of the reported class list so
/// `DKey` subsumptions never appear in output (see
/// `crates/owl-dl-reasoner/src/classify.rs`).
///
/// The full IRI deterministically encodes the range, DATATYPE-TAGGED so
/// integer and float (real) keys live in disjoint namespaces and can
/// NEVER cross-subsume — a soundness requirement (an integer value must
/// not subsume a float range or vice versa):
/// - **integer**: `urn:rustdl-dkey:<min>:<max>` where each bound is a
///   decimal i64 or `*` for the unbounded (`None`) end.
/// - **float/double** (Phase D6 Part B): `urn:rustdl-dkey:f:<min>:<min_incl>:<max>:<max_incl>`
///   where each bound is the `f64::to_bits()` decimal (EXACT round-trip,
///   so `"1.0"` and `"1.00"` key identically) or `*`, and each `_incl`
///   flag is `i` (inclusive) or `e` (exclusive). The `f:` tag makes the
///   integer parser reject float keys (its `split_once(':')` yields the
///   token `"f"`, which fails `parse::<i64>()`).
///
/// This makes interning idempotent (same range → same IRI → same
/// `ClassId` via vocabulary dedup) and lets the post-conversion pass
/// recover each range — and its datatype kind — by parsing the IRI.
pub const DKEY_IRI_PREFIX: &str = "urn:rustdl-dkey:";

/// Reserved IRI namespace for anonymous individuals interned during conversion.
/// Anonymous individuals are first-class `IndividualId`s under this prefix; they
/// participate in all ABox/identity reasoning but are filtered from named-individual
/// output surfaces (they have no real IRI). Cannot collide with an input individual IRI.
pub const ANON_IRI_PREFIX: &str = "urn:rustdl-anon:";

/// `owl:Thing`, which every class-expression use lowers to the pool's `⊤`.
pub const OWL_THING_IRI: &str = "http://www.w3.org/2002/07/owl#Thing";

/// `owl:Nothing`, which every class-expression use lowers to the pool's `⊥`.
pub const OWL_NOTHING_IRI: &str = "http://www.w3.org/2002/07/owl#Nothing";

/// Is `iri` one of the two built-in classes, `owl:Thing` or `owl:Nothing`?
/// They are never named classes in the vocabulary (#427): a use lowers to `⊤`/`⊥`,
/// and a declaration interns nothing. A query naming one must resolve it to `⊤`/`⊥`.
#[must_use]
pub fn is_builtin_class_iri(iri: &str) -> bool {
    iri == OWL_THING_IRI || iri == OWL_NOTHING_IRI
}

/// Datatype tag for the `xsd:float` (f32-precision) `DKey` namespace.
/// Full prefix is `urn:rustdl-dkey:f:`.
const DKEY_FLOAT_TAG: &str = "f:";

/// Datatype tag for the `xsd:double` (f64-precision) `DKey` namespace.
/// Full prefix is `urn:rustdl-dkey:db:`. The prefix `db:` is mutually
/// non-prefixing with all other tags (`f:`, `fo:`, `dec:`, `deo:`, `date:`,
/// `dao:`, `dt:`, `dto:`, `str:`, and the untagged integer form), so the
/// decoder exclusivity property is preserved.
const DKEY_DOUBLE_TAG: &str = "db:";

/// Build the deterministic integer `DKey` IRI.
fn dkey_iri(range: IntegerRange) -> String {
    fn bound(b: Option<i64>) -> String {
        b.map_or_else(|| "*".to_string(), |v| v.to_string())
    }
    format!("{DKEY_IRI_PREFIX}{}:{}", bound(range.min), bound(range.max))
}

/// Datatype tag for the `xsd:integer` INTERVAL-SET `DKey` namespace (#42 item 1).
/// Full prefix is `urn:rustdl-dkey:iset:`, components `;`-separated
/// (`urn:rustdl-dkey:iset:0:5;10:15`).
///
/// Namespace-safe against every existing decoder, and the integer one is the case
/// worth stating: the untagged integer form splits on the FIRST `:` and parses both
/// halves as `i64`, so `iset:0:5;10:15` yields the token `"iset"`, which fails that
/// parse. Every other decoder uses `strip_prefix(tag)`, and `iset:` neither prefixes
/// nor is prefixed by `f:`, `db:`, `dec:`, `date:`, `dt:`, `str:`, `lang:`, `io:`,
/// `fo:`, `dbo:`, `deo:`, `dao:` or `dto:`. Both parser matrices pin this.
const DKEY_INT_SET_TAG: &str = "iset:";

/// Build the deterministic `xsd:integer` interval-set `DKey` IRI.
///
/// **A ONE-COMPONENT SET ENCODES TO THE HISTORICAL UNTAGGED IRI, BYTE-IDENTICAL.**
/// That is the other half of the non-regression argument in [`IntSet`]'s docs: every
/// key the pre-#42 engine could produce still interns to the same `ClassId`, so only
/// genuinely multi-interval keys use the new form and the existing bucket is provably
/// unmoved. It also keeps the encoding canonical — one set, one spelling, one class.
fn int_set_dkey_iri(set: &IntSet) -> String {
    let ranges = set.ranges();
    if let [single] = ranges {
        return dkey_iri(*single);
    }
    fn bound(b: Option<i64>) -> String {
        b.map_or_else(|| "*".to_string(), |v| v.to_string())
    }
    let body = ranges
        .iter()
        .map(|r| format!("{}:{}", bound(r.min), bound(r.max)))
        .collect::<Vec<_>>()
        .join(";");
    format!("{DKEY_IRI_PREFIX}{DKEY_INT_SET_TAG}{body}")
}

/// Parse any `xsd:integer` `DKey` IRI — untagged single interval OR `iset:`-tagged
/// multi-interval — back into an [`IntSet`]. This is the bucket collector for
/// `seed_dkey_subsumptions`, so it must accept BOTH forms: the untagged one carries
/// every key written before #42 item 1.
///
/// The untagged case goes through [`IntSet::single`], which does not normalise. That is
/// deliberate — see [`IntSet::single`]; normalising here would silently change the
/// empty-range corner of a bucket this change is supposed to leave alone.
///
/// A tagged IRI with fewer than two components is REJECTED: the encoder never emits
/// one (a single interval takes the untagged form), so accepting it would admit a
/// second spelling of a set that already has a canonical `ClassId`.
fn parse_int_set_dkey_iri(iri: &str) -> Option<IntSet> {
    let Some(rest) = iri
        .strip_prefix(DKEY_IRI_PREFIX)
        .and_then(|r| r.strip_prefix(DKEY_INT_SET_TAG))
    else {
        return parse_dkey_iri(iri).map(IntSet::single);
    };
    fn bound(s: &str) -> Result<Option<i64>, ()> {
        if s == "*" {
            Ok(None)
        } else {
            s.parse::<i64>().map(Some).map_err(|_| ())
        }
    }
    let mut ranges = Vec::new();
    for comp in rest.split(';') {
        let (min_s, max_s) = comp.split_once(':')?;
        ranges.push(IntegerRange {
            min: bound(min_s).ok()?,
            max: bound(max_s).ok()?,
        });
    }
    if ranges.len() < 2 {
        return None;
    }
    IntSet::normalized(ranges)
}

/// Internal helper: build a float-family `DKey` IRI with the given `tag`.
/// Bounds are encoded via `f64::to_bits()` for exact round-trip;
/// inclusivity is `i`/`e`.
fn tagged_float_dkey_iri(tag: &str, range: FloatRange) -> String {
    fn bound(b: Option<f64>) -> String {
        b.map_or_else(|| "*".to_string(), |v| v.to_bits().to_string())
    }
    fn flag(incl: bool) -> char {
        if incl { 'i' } else { 'e' }
    }
    format!(
        "{DKEY_IRI_PREFIX}{tag}{}:{}:{}:{}",
        bound(range.min),
        flag(range.min_incl),
        bound(range.max),
        flag(range.max_incl),
    )
}

/// Build the deterministic `xsd:float` (`f:`) `DKey` IRI.
/// Bounds are f64 representations of f32 values (exact by construction
/// since every f32 is an exact f64); same-f32 lexicals map to the same
/// bit pattern.
///
/// Only ever called with a FACET range (a datatype restriction or the
/// `DataIntersectionOf` fold), so it writes [`FloatRange::facet_key`] (#590); a
/// literal point goes through [`lower_float_data_to_some`] with its exact bits.
fn float_dkey_iri(range: FloatRange) -> String {
    tagged_float_dkey_iri(DKEY_FLOAT_TAG, range.facet_key())
}

/// Build the deterministic `xsd:double` (`db:`) `DKey` IRI.
/// A facet range only, as [`float_dkey_iri`].
fn double_dkey_iri(range: FloatRange) -> String {
    tagged_float_dkey_iri(DKEY_DOUBLE_TAG, range.facet_key())
}

/// #590: whether the ontology's `DKey` vocabulary tells the two zeros apart: a
/// `-0` float/double value (a literal point or an enumeration member) or the
/// degenerate facet range `[0, 0]`, which holds both. Reasoning with these is sound
/// but not complete: `C ⊑ ∃d.[0, 0]` with `hasValue(+0) ⊑ E` and `hasValue(-0) ⊑ E`
/// entails `C ⊑ E` by a case split no engine path performs. The fragment gate reads
/// this to withhold the completeness guarantee. No ORE file has one.
#[must_use]
pub fn has_signed_zero_split(internal: &InternalOntology) -> bool {
    let neg_zero = |v: f64| v.to_bits() == (-0.0f64).to_bits();
    internal.vocabulary.classes().any(|(_, iri)| {
        let range = parse_float_dkey_iri(iri).or_else(|| parse_double_dkey_iri(iri));
        if let Some(r) = range {
            return r.min.is_some_and(neg_zero) || r.max.is_some_and(neg_zero);
        }
        parse_float_oneof_iri(iri)
            .or_else(|| parse_double_oneof_iri(iri))
            .is_some_and(|set| set.iter().any(|v| neg_zero(v.0)))
    })
}

/// Whether `iri` is a synthetic `DKey` class IRI (any datatype bucket).
/// The tableau has no vocabulary, so the reasoner uses this (+ the
/// `decode_*_dkey` family) to build a `ClassId → range` side-map for the
/// concrete-domain check. See the P2/P3 design spec.
#[must_use]
pub fn is_dkey_iri(iri: &str) -> bool {
    iri.starts_with(DKEY_IRI_PREFIX)
}

/// Whether this key denotes the entire `owl:real` value space.
#[must_use]
pub fn is_real_dkey(iri: &str) -> bool {
    iri == data_values::REAL
}

/// Public single-point decode of an INTEGER `DKey` IRI into its inclusive
/// `(min, max)` bounds (`None` = unbounded on that side). Returns `None`
/// for any non-integer-bucket or malformed `DKey` IRI. Primitive bounds
/// are returned so the internal `IntegerRange` type need not be exposed.
#[must_use]
pub fn decode_integer_dkey(iri: &str) -> Option<(Option<i64>, Option<i64>)> {
    parse_dkey_iri(iri).map(|r| (r.min, r.max))
}

/// Decode a multi-interval `xsd:integer` `DKey` IRI (the `iset:` form, #42 item 1)
/// into its intervals as `(min, max)` pairs, `None` meaning unbounded (#343). Only the
/// TAGGED form: an untagged single-interval key is [`decode_integer_dkey`]'s, so no
/// key is decoded twice.
#[must_use]
pub fn decode_int_set_dkey(iri: &str) -> Option<Vec<(Option<i64>, Option<i64>)>> {
    iri.strip_prefix(DKEY_IRI_PREFIX)?
        .strip_prefix(DKEY_INT_SET_TAG)?;
    let set = parse_int_set_dkey_iri(iri)?;
    Some(set.ranges().iter().map(|r| (r.min, r.max)).collect())
}

/// Parse a `DKey` IRI back into its INTEGER range. Returns `None` for
/// any IRI that is not a well-formed integer `DKey` IRI (including all
/// float-tagged keys — the `f:` tag's `"f"` token fails the i64 parse).
pub(crate) fn parse_dkey_iri(iri: &str) -> Option<IntegerRange> {
    let rest = iri.strip_prefix(DKEY_IRI_PREFIX)?;
    let (min_s, max_s) = rest.split_once(':')?;
    // Each bound is "*" (unbounded → None) or a decimal i64. A non-"*"
    // token that fails to parse is a malformed IRI → reject the whole.
    fn bound(s: &str) -> Result<Option<i64>, ()> {
        if s == "*" {
            Ok(None)
        } else {
            s.parse::<i64>().map(Some).map_err(|_| ())
        }
    }
    Some(IntegerRange {
        min: bound(min_s).ok()?,
        max: bound(max_s).ok()?,
    })
}

/// Internal helper: parse a float-family `DKey` IRI with the given `tag`
/// back into a [`FloatRange`]. Returns `None` for any IRI not carrying
/// exactly this tag, or any malformed bound/flag.
fn parse_tagged_float_dkey_iri(iri: &str, tag: &str) -> Option<FloatRange> {
    let rest = iri.strip_prefix(DKEY_IRI_PREFIX)?;
    let rest = rest.strip_prefix(tag)?;
    let mut parts = rest.splitn(4, ':');
    let min_s = parts.next()?;
    let min_f = parts.next()?;
    let max_s = parts.next()?;
    let max_f = parts.next()?;
    fn bound(s: &str) -> Result<Option<f64>, ()> {
        if s == "*" {
            Ok(None)
        } else {
            s.parse::<u64>()
                .map(|bits| Some(f64::from_bits(bits)))
                .map_err(|_| ())
        }
    }
    fn flag(s: &str) -> Result<bool, ()> {
        match s {
            "i" => Ok(true),
            "e" => Ok(false),
            _ => Err(()),
        }
    }
    Some(FloatRange {
        min: bound(min_s).ok()?,
        min_incl: flag(min_f).ok()?,
        max: bound(max_s).ok()?,
        max_incl: flag(max_f).ok()?,
    })
}

/// Parse a `DKey` IRI back into its `xsd:float` (`f:`) range. Returns `None`
/// for any IRI that is not a well-formed `xsd:float`-tagged `DKey` IRI.
pub(crate) fn parse_float_dkey_iri(iri: &str) -> Option<FloatRange> {
    parse_tagged_float_dkey_iri(iri, DKEY_FLOAT_TAG)
}

/// Parse a `DKey` IRI back into its `xsd:double` (`db:`) range. Returns
/// `None` for any IRI that is not a well-formed `xsd:double`-tagged `DKey` IRI.
pub(crate) fn parse_double_dkey_iri(iri: &str) -> Option<FloatRange> {
    parse_tagged_float_dkey_iri(iri, DKEY_DOUBLE_TAG)
}

// ── Phase D8 (2026-06-09): decimal / date / dateTime DKey buckets ────────
//
// Three more datatype-tagged `DKey` namespaces, each DISJOINT from integer,
// float, and each other — a soundness requirement (a decimal value space is
// not a binary-float value space; mixing timezone-free temporals with
// numerics is meaningless). The tags are mutually non-prefixing and
// non-numeric so the five `parse_*_dkey_iri` decoders are pairwise
// exclusive (verified by the `parser_matrix_*` canaries):
//   integer   → untagged      `urn:rustdl-dkey:<i64|*>:<i64|*>`
//   float     → `f:`          (existing)
//   decimal   → `dec:`        exact lexical key (no `:`)
//   date      → `date:`       `y.mo.d`  (no `:`)
//   dateTime  → `dt:`         `y.mo.d.h.mi.s`  (no `:`)
// Inner component separators are `.` (never `:`), so the four `:` in the
// `{min}:{min_incl}:{max}:{max_incl}` envelope are the ONLY colons and the
// `splitn(4, ':')` decode is unambiguous.
const DKEY_DECIMAL_TAG: &str = "dec:";
const DKEY_DATE_TAG: &str = "date:";
const DKEY_DATETIME_TAG: &str = "dt:";

// ── #760: `xsd:dateTimeStamp` ───────────────────────────────────────────────
//
// The `xsd:dateTime` values with a timezone. ONE key, `S`, for the bare datatype; a
// restriction `dateTimeStamp[f]` lowers to `S ⊓ dt[f]` (the two types share their
// order). The `dt:` bucket holds only timezone-less values, so `S` is related to its keys
// by `seed_datetimestamp`: `S ⊑ dt:*`, `S` disjoint from every enumeration key and from
// every range key no timezoned value fits in (`excludes_timezoned`), and `S` in the
// dateTime family. Not in the counting map: `S` is infinite.
const DKEY_DTS_TAG: &str = "dts:";

fn dts_dkey_iri() -> String {
    format!("{DKEY_IRI_PREFIX}{DKEY_DTS_TAG}*")
}

/// First-class data-property lowering. **Default ON** — set
/// `RUSTDL_DATA_PROPERTIES=0` to opt out. (Like Konclude/HermiT, an OWL 2 DL
/// reasoner reasons about data properties by default. Flipped ON after the
/// gate-ON path was validated: full unit suite green, ORE classification net
/// FP=0, and the `xsd:float` value-identity FP fixed by dropping float in the
/// gate-ON `ABox` arms. Sound under-approximation — `xsd:float`, disjoint-dp
/// value clashes, and `a dp v` queries are deliberately not decided.) Read per
/// call so tests can toggle.
fn data_properties_enabled() -> bool {
    std::env::var("RUSTDL_DATA_PROPERTIES").map_or(true, |v| v != "0")
}

/// Build a tagged `DKey` IRI for an [`OrdRange<T>`], encoding each bound via
/// `key` (which MUST NOT emit a `:`) and inclusivity as `i`/`e`.
fn ord_dkey_iri<T>(tag: &str, range: &OrdRange<T>, key: impl Fn(&T) -> String) -> String {
    let bound = |b: &Option<T>| b.as_ref().map_or_else(|| "*".to_string(), &key);
    let flag = |incl: bool| if incl { 'i' } else { 'e' };
    format!(
        "{DKEY_IRI_PREFIX}{tag}{}:{}:{}:{}",
        bound(&range.min),
        flag(range.min_incl),
        bound(&range.max),
        flag(range.max_incl),
    )
}

/// Inverse of [`ord_dkey_iri`]. Returns `None` for any IRI not carrying
/// EXACTLY this `tag` (so it rejects every other bucket's keys, including
/// the untagged integer form), or any malformed bound/flag.
fn parse_ord_dkey_iri<T: Ord + Clone>(
    iri: &str,
    tag: &str,
    key: impl Fn(&str) -> Option<T>,
) -> Option<OrdRange<T>> {
    let rest = iri.strip_prefix(DKEY_IRI_PREFIX)?.strip_prefix(tag)?;
    let mut parts = rest.splitn(4, ':');
    let min_s = parts.next()?;
    let min_f = parts.next()?;
    let max_s = parts.next()?;
    let max_f = parts.next()?;
    let bound = |s: &str| -> Result<Option<T>, ()> {
        if s == "*" {
            Ok(None)
        } else {
            key(s).map(Some).ok_or(())
        }
    };
    let flag = |s: &str| -> Result<bool, ()> {
        match s {
            "i" => Ok(true),
            "e" => Ok(false),
            _ => Err(()),
        }
    };
    Some(OrdRange {
        min: bound(min_s).ok()?,
        min_incl: flag(min_f).ok()?,
        max: bound(max_s).ok()?,
        max_incl: flag(max_f).ok()?,
    })
}

/// Canonical `:`-free key for a [`Decimal`] bound (its own normalized
/// lexical form: `[-]int[.frac]`, with a `0` integer part for sub-1 values).
fn decimal_key(d: &Decimal) -> String {
    let sign = if d.negative { "-" } else { "" };
    let int = if d.int.is_empty() {
        "0"
    } else {
        d.int.as_str()
    };
    if d.frac.is_empty() {
        format!("{sign}{int}")
    } else {
        format!("{sign}{int}.{}", d.frac)
    }
}

fn date_key(k: &DateKey) -> String {
    format!("{}.{}.{}", k.0, k.1, k.2)
}

fn parse_date_key(s: &str) -> Option<DateKey> {
    let mut it = s.split('.');
    let y = it.next()?.parse().ok()?;
    let mo = it.next()?.parse().ok()?;
    let d = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((y, mo, d))
}

fn datetime_key(k: &DateTimeKey) -> String {
    format!("{}.{}.{}.{}.{}.{}", k.0, k.1, k.2, k.3, k.4, k.5)
}

fn parse_datetime_key(s: &str) -> Option<DateTimeKey> {
    let mut it = s.split('.');
    let y = it.next()?.parse().ok()?;
    let mo = it.next()?.parse().ok()?;
    let d = it.next()?.parse().ok()?;
    let h = it.next()?.parse().ok()?;
    let mi = it.next()?.parse().ok()?;
    let sec = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((y, mo, d, h, mi, sec))
}

pub(crate) fn parse_decimal_dkey_iri(iri: &str) -> Option<OrdRange<Decimal>> {
    parse_ord_dkey_iri(iri, DKEY_DECIMAL_TAG, parse_decimal)
}

pub(crate) fn parse_date_dkey_iri(iri: &str) -> Option<OrdRange<DateKey>> {
    parse_ord_dkey_iri(iri, DKEY_DATE_TAG, parse_date_key)
}

pub(crate) fn parse_datetime_dkey_iri(iri: &str) -> Option<OrdRange<DateTimeKey>> {
    parse_ord_dkey_iri(iri, DKEY_DATETIME_TAG, parse_datetime_key)
}

/// Public single-point decode of an `xsd:float` (`f:`) `DKey` IRI into its
/// bound components `(min, min_incl, max, max_incl)`. Returns `None` for any
/// non-float-bucket or malformed `DKey` IRI. Mirrors [`decode_integer_dkey`] —
/// returns decomposed components so the internal `FloatRange` type need not be
/// exposed.
#[must_use]
pub fn decode_float_dkey(iri: &str) -> Option<(Option<f64>, bool, Option<f64>, bool)> {
    parse_float_dkey_iri(iri).map(|r| (r.min, r.min_incl, r.max, r.max_incl))
}

/// Public single-point decode of an `xsd:double` (`db:`) `DKey` IRI into its
/// bound components `(min, min_incl, max, max_incl)`. Returns `None` for any
/// non-double-bucket or malformed `DKey` IRI.
#[must_use]
pub fn decode_double_dkey(iri: &str) -> Option<(Option<f64>, bool, Option<f64>, bool)> {
    parse_double_dkey_iri(iri).map(|r| (r.min, r.min_incl, r.max, r.max_incl))
}

/// Public single-point decode of a DECIMAL `DKey` IRI into its bound components
/// `(min, min_incl, max, max_incl)`. Returns `None` for any non-decimal-bucket
/// or malformed `DKey` IRI.
#[must_use]
pub fn decode_decimal_dkey(iri: &str) -> Option<(Option<Decimal>, bool, Option<Decimal>, bool)> {
    parse_decimal_dkey_iri(iri).map(|r| (r.min, r.min_incl, r.max, r.max_incl))
}

/// Public single-point decode of a DATE `DKey` IRI into its bound components
/// `(min, min_incl, max, max_incl)`. Returns `None` for any non-date-bucket
/// or malformed `DKey` IRI.
#[must_use]
pub fn decode_date_dkey(iri: &str) -> Option<(Option<DateKey>, bool, Option<DateKey>, bool)> {
    parse_date_dkey_iri(iri).map(|r| (r.min, r.min_incl, r.max, r.max_incl))
}

/// Public single-point decode of a DATETIME `DKey` IRI into its bound components
/// `(min, min_incl, max, max_incl)`. Returns `None` for any non-datetime-bucket
/// or malformed `DKey` IRI.
#[must_use]
pub fn decode_datetime_dkey(
    iri: &str,
) -> Option<(Option<DateTimeKey>, bool, Option<DateTimeKey>, bool)> {
    parse_datetime_dkey_iri(iri).map(|r| (r.min, r.min_incl, r.max, r.max_incl))
}

/// Generic counterpart of [`lower_data_to_some`] for the [`OrdRange`]
/// datatypes: intern the tagged `DKey(range)` filler and return
/// `∃p.DKey(range)`.
fn lower_ord_data_to_some<T: Ord + Clone>(
    range: &OrdRange<T>,
    tag: &str,
    key: impl Fn(&T) -> String,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&ord_dkey_iri(tag, range, key));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

// ── Phase D9 (2026-06-09): xsd:string value-set DKey bucket ──────────────
//
// Strings are EQUALITY-typed (not ordered), so the key is a set, not an
// interval. Own `str:` tag, strictly disjoint from the five numeric/temporal
// buckets. Members are hex-encoded (UTF-8 bytes → `[0-9a-f]*`) so arbitrary
// string content — including `:`, `.`, unicode — round-trips through the
// `:`-delimited IRI unambiguously; `*` (not valid hex) marks `Top`.
const DKEY_STRING_TAG: &str = "str:";

fn hex_encode(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn hex_decode(s: &str) -> Option<String> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    let b = s.as_bytes();
    let mut bytes = Vec::with_capacity(s.len() / 2);
    let mut i = 0;
    while i < b.len() {
        let hi = (b[i] as char).to_digit(16)?;
        let lo = (b[i + 1] as char).to_digit(16)?;
        // hi, lo ∈ 0..=15 ⟹ hi*16+lo ∈ 0..=255; try_from documents that.
        bytes.push(u8::try_from(hi * 16 + lo).ok()?);
        i += 2;
    }
    String::from_utf8(bytes).ok()
}

pub(crate) fn str_dkey_iri(set: &StrSet) -> String {
    strset_dkey_iri(DKEY_STRING_TAG, set)
}

/// The `StrSet` encoding under `tag`. `xsd:string`, `xsd:boolean` and
/// `xsd:anyURI` share it, each under its own tag (#314).
fn strset_dkey_iri(tag: &str, set: &StrSet) -> String {
    match set {
        StrSet::Top => format!("{DKEY_IRI_PREFIX}{tag}*"),
        // #722 PR2a: the empty set needs its own form. An empty body would decode as
        // `{""}` (one empty member), conflating `∀p.∅` with `∀p.{""}`. Pattern facets
        // can now produce an empty language; `DataOneOf` never could.
        StrSet::Set(members) if members.is_empty() => {
            format!("{DKEY_IRI_PREFIX}{tag}{EMPTY_SET_MARK}")
        }
        StrSet::Set(members) => {
            let body = members
                .iter()
                .map(|m| hex_encode(m.as_bytes()))
                .collect::<Vec<_>>()
                .join(":");
            format!("{DKEY_IRI_PREFIX}{tag}{body}")
        }
        // #722 PR2a: the key carries its canonical spec. `~` is not a hex digit, so no
        // `Set` encoding can start with it. Only the `str:` bucket mints these.
        StrSet::Lang(k) => {
            debug_assert_eq!(tag, DKEY_STRING_TAG, "only xsd:string has language keys");
            format!("{DKEY_IRI_PREFIX}{tag}{LANG_SPEC_MARK}{}", k.spec())
        }
    }
}

/// The body of an empty `StrSet` `DKey` IRI (#722 (stage 2a)); not a hex digit.
const EMPTY_SET_MARK: char = '!';

/// Marks a string-language key's spec in a `str:` `DKey` IRI (#722 (stage 2a)).
const LANG_SPEC_MARK: char = '~';

/// Whether `iri` is a string-language `DKey` (#722 (stage 2a)), whose IRI is long and opaque:
/// user-facing output should show [`lang_dkey_display`] instead.
#[must_use]
pub fn is_lang_dkey_iri(iri: &str) -> bool {
    iri.strip_prefix(DKEY_IRI_PREFIX)
        .and_then(|r| r.strip_prefix(DKEY_STRING_TAG))
        .is_some_and(|r| r.starts_with(LANG_SPEC_MARK))
}

/// The IRI to show a user for class `iri`: `iri` itself, except that a string-language
/// `DKey` (#722 (stage 2a)) shows its restriction, as
/// `urn:rustdl-dkey:str:xsd:string[pattern "…"]`, in place of its (long, hex-encoded)
/// spec. Every renderer of internal classes
/// for output goes through this.
#[must_use]
pub fn display_class_iri(iri: &str) -> std::borrow::Cow<'_, str> {
    if is_lang_dkey_iri(iri)
        && let Some(d) = lang_dkey_display(iri)
    {
        return std::borrow::Cow::Owned(format!("{DKEY_IRI_PREFIX}{DKEY_STRING_TAG}{d}"));
    }
    std::borrow::Cow::Borrowed(iri)
}

/// The display form of a string-language `DKey` IRI, e.g.
/// `xsd:string[pattern "[0-9]{4}", maxLength 10]`; `None` for any other IRI.
#[must_use]
pub fn lang_dkey_display(iri: &str) -> Option<String> {
    match parse_string_dkey_iri(iri)? {
        StrSet::Lang(k) => Some(k.display()),
        _ => None,
    }
}

/// Public single-point decode of a STRING `DKey` IRI into its [`StrSet`]
/// (`Top` or a finite string set). Returns `None` for any non-string-bucket
/// or malformed `DKey` IRI, mirroring [`decode_integer_dkey`].
#[must_use]
pub fn decode_string_dkey(iri: &str) -> Option<StrSet> {
    parse_string_dkey_iri(iri)
}

fn parse_string_dkey_iri(iri: &str) -> Option<StrSet> {
    parse_strset_dkey_iri(DKEY_STRING_TAG, iri)
}

fn parse_strset_dkey_iri(tag: &str, iri: &str) -> Option<StrSet> {
    let rest = iri.strip_prefix(DKEY_IRI_PREFIX)?.strip_prefix(tag)?;
    if rest == "*" {
        return Some(StrSet::Top);
    }
    if rest.len() == 1 && rest.starts_with(EMPTY_SET_MARK) {
        return Some(StrSet::Set(std::collections::BTreeSet::new()));
    }
    if let Some(spec) = rest.strip_prefix(LANG_SPEC_MARK) {
        return if tag == DKEY_STRING_TAG {
            crate::string_lang::decode(spec)
        } else {
            None
        };
    }
    let mut set = std::collections::BTreeSet::new();
    for tok in rest.split(':') {
        set.insert(hex_decode(tok)?);
    }
    Some(StrSet::Set(set))
}

fn lower_str_data_to_some(
    set: &StrSet,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&str_dkey_iri(set));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

// ── Issue #322: rdf:PlainLiteral ─────────────────────────────────────────
//
// `rdf:PlainLiteral` is `xsd:string` ∪ `rdf:langString`. It gets ONE key, `P`,
// with every string and langString key `⊑ P` and, under the family flag, `P`
// disjoint from the numeric, dateTime, boolean and anyURI keys. It has no
// `P ⊑ string ⊔ langString`, so it can miss an entailment, never add a wrong one.
const DKEY_PLAIN_TAG: &str = "plain:";

fn plain_dkey_iri() -> String {
    format!("{DKEY_IRI_PREFIX}{DKEY_PLAIN_TAG}*")
}

fn is_plain_dkey_iri(iri: &str) -> bool {
    iri == plain_dkey_iri()
}

// ── Issue #314: xsd:boolean and xsd:anyURI value-set DKey buckets ────────
//
// Both are equality-typed, so they reuse the `StrSet` encoding, each under its
// own tag: the three datatypes are pairwise disjoint, and a shared bucket would
// let `"true"^^xsd:boolean` subsume `"true"^^xsd:string`. Boolean members are
// the canonical lexical forms `"false"` / `"true"`.
const DKEY_BOOL_TAG: &str = "bool:";
const DKEY_ANYURI_TAG: &str = "uri:";

/// Public decode of a BOOLEAN `DKey` IRI into its value set (#325). `None` for
/// any other bucket, a malformed IRI, or a member that is not a canonical
/// boolean lexical form (`Top` never occurs: bare `xsd:boolean` keys to the
/// exact set).
#[must_use]
pub fn decode_bool_dkey(iri: &str) -> Option<std::collections::BTreeSet<bool>> {
    match parse_bool_dkey_iri(iri)? {
        StrSet::Top | StrSet::Lang(_) => None,
        StrSet::Set(members) => members
            .iter()
            .map(|m| match m.as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            })
            .collect(),
    }
}

/// Public decode of an `xsd:anyURI` `DKey` IRI into its [`StrSet`] (#325).
/// `None` for any other bucket or a malformed IRI.
#[must_use]
pub fn decode_anyuri_dkey(iri: &str) -> Option<StrSet> {
    parse_anyuri_dkey_iri(iri)
}

fn parse_bool_dkey_iri(iri: &str) -> Option<StrSet> {
    parse_strset_dkey_iri(DKEY_BOOL_TAG, iri)
}

fn parse_anyuri_dkey_iri(iri: &str) -> Option<StrSet> {
    parse_strset_dkey_iri(DKEY_ANYURI_TAG, iri)
}

fn lower_strset_data_to_some(
    tag: &str,
    set: &StrSet,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&strset_dkey_iri(tag, set));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

// ── Issue #72 (2026-08-26): rdf:langString value-set DKey bucket ─────────
//
// `rdf:langString` is equality-typed like `xsd:string`, but a literal's
// identity is the PAIR (lexical form, language tag). Its own `lang:` tag,
// strictly disjoint from `str:` and from the six numeric/temporal buckets —
// the datatypes really are disjoint (see `Family::LangString`), so sharing a
// bucket with `str:` would make `"bonjour"` and `"bonjour"@fr` subsume each
// other, a false positive.
//
// Member encoding is `hex(lexical).hex(tag)`: BOTH halves hex-encoded, joined
// by `.`, members joined by `:`. Since hex is `[0-9a-f]*`, neither separator
// can occur inside a half, so the two-level decode is unambiguous for
// arbitrary content — the same reason D9 hex-encodes at all. `*` marks `Top`.
const DKEY_LANG_TAG: &str = "lang:";

fn lang_dkey_iri(set: &LangSet) -> String {
    match set {
        LangSet::Top => format!("{DKEY_IRI_PREFIX}{DKEY_LANG_TAG}*"),
        LangSet::Set(members) => {
            let body = members
                .iter()
                .map(|(lex, tag)| {
                    format!(
                        "{}.{}",
                        hex_encode(lex.as_bytes()),
                        hex_encode(tag.as_bytes())
                    )
                })
                .collect::<Vec<_>>()
                .join(":");
            format!("{DKEY_IRI_PREFIX}{DKEY_LANG_TAG}{body}")
        }
    }
}

/// Public single-point decode of a LANGSTRING `DKey` IRI into its [`LangSet`].
/// Returns `None` for any non-langString-bucket or malformed `DKey` IRI,
/// mirroring [`decode_string_dkey`].
#[must_use]
pub fn decode_lang_dkey(iri: &str) -> Option<LangSet> {
    parse_lang_dkey_iri(iri)
}

fn parse_lang_dkey_iri(iri: &str) -> Option<LangSet> {
    let rest = iri
        .strip_prefix(DKEY_IRI_PREFIX)?
        .strip_prefix(DKEY_LANG_TAG)?;
    if rest == "*" {
        return Some(LangSet::Top);
    }
    let mut set = std::collections::BTreeSet::new();
    for tok in rest.split(':') {
        let (lex, tag) = tok.split_once('.')?;
        set.insert((hex_decode(lex)?, hex_decode(tag)?));
    }
    Some(LangSet::Set(set))
}

fn lower_lang_data_to_some(
    set: &LangSet,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&lang_dkey_iri(set));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

// ── Numeric DataOneOf DKey buckets (Phase D-numeric-oneof) ───────────────
//
// Five new ONEOF tags, each strictly disjoint from each other and from all
// interval tags. Using `io:`, `fo:`, `deo:`, `dao:`, `dto:` avoids any
// collision with the existing tags (`f:`, `dec:`, `date:`, `dt:`, `str:`,
// untagged integer). The inner separator is `;` (not `:` or `.`) so the
// `:`-delimited four-field envelope decode stays unambiguous.
//
// Each IRI encodes the SET of distinct values, semicolon-separated:
//   io:<v1>;<v2>;…       integer oneof  (decimal i64 strings)
//   fo:<bits1>;<bits2>;… float oneof    (xsd:float, f32-rounded then widened;
//                                        f64::to_bits decimal, normalized)
//   dbo:<bits1>;<bits2>;… double oneof  (xsd:double, f64::to_bits decimal)
//   deo:<k1>;<k2>;…      decimal oneof  (decimal_key encoding, no `:`)
//   dao:<k1>;<k2>;…      date oneof     (date_key  encoding, no `:`)
//   dto:<k1>;<k2>;…      dateTime oneof (datetime_key encoding, no `:`)
//
// Soundness: pairwise mutual exclusivity is enforced by the unique prefix;
// a float-oneof IRI (`fo:...`) will return `None` from all non-float-oneof
// parsers because none of their prefixes match `fo:`. Verified by the
// `numeric_oneof_parser_matrix_exclusivity` canary below.

const DKEY_INT_ONEOF_TAG: &str = "io:";
const DKEY_FLOAT_ONEOF_TAG: &str = "fo:";
const DKEY_DOUBLE_ONEOF_TAG: &str = "dbo:";
const DKEY_DECIMAL_ONEOF_TAG: &str = "deo:";
const DKEY_DATE_ONEOF_TAG: &str = "dao:";
const DKEY_DATETIME_ONEOF_TAG: &str = "dto:";

/// Encode a numeric-oneof set using a per-item encoding function.
/// Items are joined by `;` (inner separator; `key` MUST NOT emit `;` or `:`).
fn numeric_oneof_iri<T>(
    tag: &str,
    set: &std::collections::BTreeSet<T>,
    key: impl Fn(&T) -> String,
) -> String {
    let body = set.iter().map(key).collect::<Vec<_>>().join(";");
    format!("{DKEY_IRI_PREFIX}{tag}{body}")
}

/// Decode a numeric-oneof `DKey` IRI back into its set, parsing each
/// `;`-separated token via `parse_key`. Returns `None` for any non-matching
/// tag or malformed token.
fn parse_numeric_oneof_iri<T: Ord>(
    iri: &str,
    tag: &str,
    parse_key: impl Fn(&str) -> Option<T>,
) -> Option<std::collections::BTreeSet<T>> {
    let rest = iri.strip_prefix(DKEY_IRI_PREFIX)?.strip_prefix(tag)?;
    let mut set = std::collections::BTreeSet::new();
    for tok in rest.split(';') {
        set.insert(parse_key(tok)?);
    }
    Some(set)
}

// ── INTEGER ONEOF ──────────────────────────────────────────────────────

fn int_oneof_iri(set: &std::collections::BTreeSet<i64>) -> String {
    numeric_oneof_iri(DKEY_INT_ONEOF_TAG, set, std::string::ToString::to_string)
}

fn parse_int_oneof_iri(iri: &str) -> Option<std::collections::BTreeSet<i64>> {
    parse_numeric_oneof_iri(iri, DKEY_INT_ONEOF_TAG, |s| s.parse().ok())
}

/// Public decoder for an INTEGER-ONEOF `DKey` IRI. Returns `None` for any
/// non-integer-oneof or malformed IRI.
#[must_use]
pub fn decode_int_oneof_dkey(iri: &str) -> Option<std::collections::BTreeSet<i64>> {
    parse_int_oneof_iri(iri)
}

// ── FLOAT ONEOF ────────────────────────────────────────────────────────

/// Key for a float oneof member: `f64::to_bits()` decimal (exact round-trip).
#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "must match Fn(&T)->String bound in numeric_oneof_iri"
)]
fn float_oneof_member_key(w: &crate::data_axioms::OrdF64) -> String {
    // Encode as u64 bit-representation (exact round-trip, same format as before).
    w.to_f64().to_bits().to_string()
}

fn float_oneof_iri(set: &std::collections::BTreeSet<crate::data_axioms::OrdF64>) -> String {
    numeric_oneof_iri(DKEY_FLOAT_ONEOF_TAG, set, float_oneof_member_key)
}

fn parse_float_oneof_iri(
    iri: &str,
) -> Option<std::collections::BTreeSet<crate::data_axioms::OrdF64>> {
    parse_numeric_oneof_iri(iri, DKEY_FLOAT_ONEOF_TAG, |s| {
        let bits: u64 = s.parse().ok()?;
        let v = f64::from_bits(bits);
        // Reject NaN / ±∞ defensively (shouldn't appear: they were rejected at
        // parse time, but if someone hand-crafts an IRI, don't propagate).
        if !v.is_finite() {
            return None;
        }
        // #590: sign-exact (identity), as `parse_xsd_float_oneof` built it.
        Some(crate::data_axioms::OrdF64(v))
    })
}

/// Public decoder for a FLOAT-ONEOF `DKey` IRI. Members are sign-exact (#590): the
/// concrete-domain bridge counts enumeration values by identity, so `{+0, -0}` holds
/// two values, as OWL 2 §4.2 requires. The enumeration buckets are counted apart
/// from the interval buckets, so the `total_cmp` order never meets an interval bound.
#[must_use]
pub fn decode_float_oneof_dkey(
    iri: &str,
) -> Option<std::collections::BTreeSet<crate::data_axioms::OrdF64>> {
    parse_float_oneof_iri(iri)
}

// ── DOUBLE ONEOF ───────────────────────────────────────────────────────
// A SEPARATE bucket from `fo:` because OWL 2 gives `xsd:float` and `xsd:double`
// disjoint value spaces — see `data_axioms::parse_xsd_double_oneof`. The `db:`
// interval tag and this `dbo:` tag do not shadow each other: `"dbo:…"` does not
// start with `"db:"` (the char after `db` is `o`, not `:`), and vice versa.

fn double_oneof_iri(set: &std::collections::BTreeSet<crate::data_axioms::OrdF64>) -> String {
    numeric_oneof_iri(DKEY_DOUBLE_ONEOF_TAG, set, float_oneof_member_key)
}

fn parse_double_oneof_iri(
    iri: &str,
) -> Option<std::collections::BTreeSet<crate::data_axioms::OrdF64>> {
    parse_numeric_oneof_iri(iri, DKEY_DOUBLE_ONEOF_TAG, |s| {
        let bits: u64 = s.parse().ok()?;
        let v = f64::from_bits(bits);
        if !v.is_finite() {
            return None;
        }
        Some(crate::data_axioms::OrdF64(v))
    })
}

/// Public decoder for a DOUBLE-ONEOF `DKey` IRI; sign-exact, as
/// [`decode_float_oneof_dkey`].
#[must_use]
pub fn decode_double_oneof_dkey(
    iri: &str,
) -> Option<std::collections::BTreeSet<crate::data_axioms::OrdF64>> {
    parse_double_oneof_iri(iri)
}

// ── DECIMAL ONEOF ──────────────────────────────────────────────────────

fn decimal_oneof_iri(set: &std::collections::BTreeSet<Decimal>) -> String {
    numeric_oneof_iri(DKEY_DECIMAL_ONEOF_TAG, set, decimal_key)
}

fn parse_decimal_key_from_str(s: &str) -> Option<Decimal> {
    crate::data_axioms::parse_decimal(s)
}

fn parse_decimal_oneof_iri(iri: &str) -> Option<std::collections::BTreeSet<Decimal>> {
    parse_numeric_oneof_iri(iri, DKEY_DECIMAL_ONEOF_TAG, parse_decimal_key_from_str)
}

/// Public decoder for a DECIMAL-ONEOF `DKey` IRI.
#[must_use]
pub fn decode_decimal_oneof_dkey(iri: &str) -> Option<std::collections::BTreeSet<Decimal>> {
    parse_decimal_oneof_iri(iri)
}

// ── DATE ONEOF ─────────────────────────────────────────────────────────

fn date_oneof_iri(set: &std::collections::BTreeSet<DateKey>) -> String {
    numeric_oneof_iri(DKEY_DATE_ONEOF_TAG, set, date_key)
}

fn parse_date_oneof_iri(iri: &str) -> Option<std::collections::BTreeSet<DateKey>> {
    parse_numeric_oneof_iri(iri, DKEY_DATE_ONEOF_TAG, parse_date_key)
}

/// Public decoder for a DATE-ONEOF `DKey` IRI.
#[must_use]
pub fn decode_date_oneof_dkey(iri: &str) -> Option<std::collections::BTreeSet<DateKey>> {
    parse_date_oneof_iri(iri)
}

// ── DATETIME ONEOF ─────────────────────────────────────────────────────

fn datetime_oneof_iri(set: &std::collections::BTreeSet<DateTimeKey>) -> String {
    numeric_oneof_iri(DKEY_DATETIME_ONEOF_TAG, set, datetime_key)
}

fn parse_datetime_oneof_iri(iri: &str) -> Option<std::collections::BTreeSet<DateTimeKey>> {
    parse_numeric_oneof_iri(iri, DKEY_DATETIME_ONEOF_TAG, parse_datetime_key)
}

/// Public decoder for a DATETIME-ONEOF `DKey` IRI.
#[must_use]
pub fn decode_datetime_oneof_dkey(iri: &str) -> Option<std::collections::BTreeSet<DateTimeKey>> {
    parse_datetime_oneof_iri(iri)
}

/// Build the deterministic `DKey` IRI for a folded `RangeBucket`.
/// Used by the `DataIntersectionOf` lowering path: after the bucket's ranges
/// have been intersected in `data_axioms.rs`, convert.rs must turn the result
/// back into an IRI using the same encoding as the individual-range parsers.
pub(crate) fn bucket_to_dkey_iri(b: RangeBucket) -> String {
    match b {
        RangeBucket::Integer(r) => dkey_iri(r),
        RangeBucket::Float(r) => float_dkey_iri(r),
        RangeBucket::Double(r) => double_dkey_iri(r),
        RangeBucket::Decimal(r) => ord_dkey_iri(DKEY_DECIMAL_TAG, &r, decimal_key),
        RangeBucket::Date(r) => ord_dkey_iri(DKEY_DATE_TAG, &r, date_key),
        RangeBucket::DateTime(r) => ord_dkey_iri(DKEY_DATETIME_TAG, &r, datetime_key),
        RangeBucket::Str(s) => str_dkey_iri(&s),
    }
}

/// Phase D11: the shared core of the data-restriction encodings — lower a
/// recognized `DataRange` to `(role, DKey-filler)` where `role` is the data
/// property treated as a forward object role and the filler is the opaque
/// `DKey(range)` atomic class. `DataSomeValuesFrom` wraps this in `∃`,
/// `DataAllValuesFrom` in `∀`; both then share the told `DKey ⊑ DKey`
/// subsumption (and, for ∀, the `DisjointClasses` seeding). Returns `None`
/// for any range the datatype machinery doesn't recognize, so the caller
/// emits `UnsupportedDataRange` and the whole axiom drops (sound).
/// Why the three `Data{Min,Max,Exact}Cardinality` arms pre-flatten their range.
///
/// A union of ENUMERATIONS is one enumeration — `{1} ⊔ {2}` IS `{1,2}` — and none
/// of the per-datatype `lower_*_data_cardinality` parsers recognises a
/// `DataUnionOf`, so without the flatten the whole axiom DROPPED (visibly, via
/// `dropped`). OWL 2 Direct Semantics:
///
/// ```text
/// DataMinCardinality( n DPE DR ) = { x | #{ y | (x,y) ∈ (DPE)^DP and y ∈ (DR)^DT } ≥ n }
/// DataOneOf( lt1 ... ltn )       = { (lt1)^LT , ... , (ltn)^LT }
/// ```
///
/// `#` counts DISTINCT values, so the flattened form denotes exactly the same set
/// and the rewrite is a logical identity — sound and completeness-preserving by
/// construction, for `≤` and `=` as much as for `≥`.
///
/// **NAME THE OPERATOR BEFORE CITING A PEER — they split, and in opposite
/// directions.** On `≥n` over a union, `HermiT` is right while Konclude and `JFact`
/// under-report. On `≤n`/`=n` it REVERSES: Konclude and `JFact` are right and
/// `HermiT` answers satisfiable, the first `HermiT` under-report recorded here.
/// The control that makes that a finding rather than noise is that `HermiT`
/// decides the identical hand-written `DataOneOf` correctly.
///
/// ALL-OR-NOTHING is inherited from [`flatten_union_of_oneofs`] and is
/// FP-critical: a partial flatten would yield a strictly NARROWER range, which in
/// a `≤n` position manufactures a clash.
///
/// Flatten `DataUnionOf` whose members are ALL enumerations into one `DataOneOf`
/// (#42 item 1).
///
/// `DataOneOf(a) ⊔ DataOneOf(b)` **is** `DataOneOf(a, b)` — a logical identity, so
/// this is sound and completeness-preserving by construction rather than by
/// measurement. It matters because a union in a UNIVERSAL, range or counting
/// position cannot be split into a class-level disjunction the way
/// `DataSomeValuesFrom(p, DataUnionOf(…))` already is, so before this the whole
/// axiom was dropped: `∀p.({1} ⊔ {2})` with `∃p.{5}` reported `A` satisfiable where
/// Konclude and `HermiT` report it unsatisfiable.
///
/// **Enumerations only, deliberately.** A union of INTERVALS (`[0,5] ⊔ [10,15]`) is
/// not a single interval and would need an interval-set representation none of the
/// range types have; those still drop, which is sound. Any non-enumeration member
/// makes the whole thing return `None` rather than flattening part of it — a
/// partial flatten would be a strictly WEAKER range in a `∀` position, which is
/// unsound in the sufficient direction (the same all-or-drop discipline D9
/// established for a `DataOneOf` with one non-string member).
///
/// **Datatype consistency needs no check here.** The flattened `DataOneOf` goes
/// back through the same per-datatype `parse_*_oneof` chain, and those are already
/// all-or-nothing per bucket, so a mixed-datatype union fails to parse and drops
/// exactly as it does today. Adding a check here would duplicate that and risk
/// drifting from it.
///
/// An EMPTY union is left alone: `∅` in a `∀` position says the property has no
/// values, which is not what the existing `∃p.∅ = ⊥` handling means, and conflating
/// them would be a semantics change rather than a normalisation.
fn flatten_union_of_oneofs<A: ForIRI>(dr: &DataRange<A>) -> Option<DataRange<A>> {
    fn collect<A: ForIRI>(dr: &DataRange<A>, out: &mut Vec<Literal<A>>) -> bool {
        crate::nesting::deep(|| {
            match dr {
                DataRange::DataOneOf(ls) => {
                    out.extend(ls.iter().cloned());
                    true
                }
                // Nested unions flatten too; `⊔` is associative.
                DataRange::DataUnionOf(ms) => ms.iter().all(|m| collect(m, out)),
                _ => false,
            }
        })
    }
    let DataRange::DataUnionOf(members) = dr else {
        return None;
    };
    if members.is_empty() {
        return None;
    }
    let mut lits = Vec::new();
    for m in members {
        if !collect(m, &mut lits) {
            return None;
        }
    }
    if lits.is_empty() {
        return None;
    }
    Some(DataRange::DataOneOf(lits))
}

fn data_range_dkey<A: ForIRI>(
    dr: &DataRange<A>,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Option<(Role, ConceptId)> {
    crate::nesting::deep(|| {
        // dateTimeStamp is a subset of dateTime. Only absorb bare
        // members and only when the wider datatype itself occurs.
        if let DataRange::DataUnionOf(xs) = dr
            && let Some(wide) = xs.iter().find(|x| matches!(x,DataRange::Datatype(dt) if dt.0.as_ref()==crate::data_axioms::XSD_DATETIME))
            && xs.iter().all(|x| x == wide || crate::data_axioms::is_bare_datetimestamp(x))
        {
            return data_range_dkey(wide, dp_iri, vocab, pool);
        }
        // A union of enumerations is one enumeration (#42 item 1). Done before the
        // parser chain so every existing per-datatype arm applies unchanged. The
        // flattened form is a `DataOneOf`, never a `DataUnionOf`, so this recurses at
        // most once.
        if let Some(flat) = flatten_union_of_oneofs(dr) {
            return data_range_dkey(&flat, dp_iri, vocab, pool);
        }
        // A union of xsd:integer INTERVALS (and/or integer enumerations) is one interval
        // SET (#42 item 1 residual). MUST stay after the enumeration flattener: an
        // all-enumeration union belongs in the `io:` bucket, whose `BTreeSet::is_subset`
        // is exact, not here, where subsumption degrades to the `∀∃` lift. Only matches a
        // `DataUnionOf`, so it cannot shadow the scalar `parse_integer_range` arm below.
        if let Some(set) = crate::data_axioms::parse_integer_interval_set(dr) {
            let role = Role::named(vocab.intern_role(dp_iri));
            let dkey_class = vocab.intern_class(&int_set_dkey_iri(&set));
            return Some((role, pool.atomic(dkey_class)));
        }
        // #722 PR4: a `DataIntersectionOf` folds to one key, or to ⊥ when it is empty,
        // so every consumer of this function (a union member, a complement, a data
        // cardinality) reads it exactly, as the ∃/∀/Range arms already did. A member
        // that is not a plain range still returns `None` (drop).
        if data_properties_enabled()
            && let Some(intersection) = crate::data_axioms::parse_data_intersection_dkey(dr)
        {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some(match intersection {
                DataIntersectionDkey::Bucket(b) => {
                    let iri = bucket_to_dkey_iri(b);
                    (role, pool.atomic(vocab.intern_class(&iri)))
                }
                DataIntersectionDkey::Empty => (role, pool.bot()),
            });
        }
        if matches!(dr, DataRange::Datatype(dt) if dt.0.as_ref() == "http://www.w3.org/2002/07/owl#real")
        {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some((role, pool.atomic(vocab.intern_class(data_values::REAL))));
        }
        // #314: `rdfs:Literal` is the top data range. Every `p`-successor is a data
        // value, so `∃p.rdfs:Literal` is `∃p.⊤`, `∀p.rdfs:Literal` is `∀p.⊤`, and
        // its complement is empty. Exact, so no DKey is needed.
        if crate::data_axioms::is_rdfs_literal(dr) {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some((role, pool.top()));
        }
        if crate::data_axioms::is_rdf_plain_literal(dr) {
            let role = Role::named(vocab.intern_role(dp_iri));
            let plain = vocab.intern_class(&plain_dkey_iri());
            return Some((role, pool.atomic(plain)));
        }
        // #635 review: crossing integer facets (`[≥ 2.5, ≤ 2.7]` is `[3, 2]`, or
        // `[≥ 3, ≤ 2]`) describe NO value. `∃d.⊥` says exactly that, so a class
        // demanding such a value is unsat; a `DKey` for the empty range had no edges and
        // missed it with the guarantee set.
        if let Some(r) = crate::data_axioms::parse_integer_range(dr)
            && r.is_empty()
        {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some((role, pool.bot()));
        }
        // #722 PR2a: likewise a string restriction whose language is empty (`[a-z]{3}`
        // with `maxLength 2`, a class subtracted from itself …).
        if let Some(r) = crate::data_axioms::parse_string_range(dr)
            && r.is_empty()
        {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some((role, pool.bot()));
        }
        // #760: `xsd:dateTimeStamp`, bare, restricted, or as a member of an intersection.
        if let Some(filler) = datetimestamp_filler(dr, dp_iri, vocab, pool) {
            let role = Role::named(vocab.intern_role(dp_iri));
            return Some((role, filler));
        }
        let iri = if let Some(r) = crate::data_axioms::parse_integer_range(dr) {
            dkey_iri(r)
        } else if let Some(r) = crate::data_axioms::parse_xsd_float_range(dr) {
            if float_range_holds_nothing(r, true) {
                return Some((Role::named(vocab.intern_role(dp_iri)), pool.bot()));
            }
            // xsd:float: f32-precision — same-f32 lexicals → same DKey IRI.
            float_dkey_iri(r)
        } else if let Some(r) = crate::data_axioms::parse_xsd_double_range(dr) {
            if float_range_holds_nothing(r, false) {
                return Some((Role::named(vocab.intern_role(dp_iri)), pool.bot()));
            }
            // xsd:double: f64-precision — separate bucket from xsd:float.
            double_dkey_iri(r)
        } else if let Some(r) = crate::data_axioms::parse_decimal_range(dr) {
            ord_dkey_iri(DKEY_DECIMAL_TAG, &r, decimal_key)
        } else if let Some(r) = crate::data_axioms::parse_date_range(dr) {
            ord_dkey_iri(DKEY_DATE_TAG, &r, date_key)
        } else if let Some(r) = crate::data_axioms::parse_datetime_range(dr) {
            ord_dkey_iri(DKEY_DATETIME_TAG, &r, datetime_key)
        } else if let Some(r) = datetime::restriction(dr) {
            if r.is_empty() {
                return Some((Role::named(vocab.intern_role(dp_iri)), pool.bot()));
            }
            r.iri()
        } else if let Some(s) = crate::data_axioms::parse_string_range(dr) {
            str_dkey_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_lang_range(dr) {
            // Issue #72: bare `rdf:langString` (→ Top) or a `DataOneOf` of
            // language-tagged literals. Placed AFTER the string arm, which cannot
            // match a language-tagged member (`exact_string_literal` rejects them),
            // so the two are disjoint by construction rather than by ordering.
            lang_dkey_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_boolean_range(dr) {
            strset_dkey_iri(DKEY_BOOL_TAG, &s)
        } else if let Some(s) = crate::data_axioms::parse_anyuri_range(dr) {
            strset_dkey_iri(DKEY_ANYURI_TAG, &s)
        } else if let Some(s) = crate::data_axioms::parse_integer_oneof(dr) {
            int_oneof_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_xsd_float_oneof(dr) {
            float_oneof_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_xsd_double_oneof(dr) {
            double_oneof_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_decimal_oneof(dr) {
            decimal_oneof_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_date_oneof(dr) {
            date_oneof_iri(&s)
        } else if let Some(s) = crate::data_axioms::parse_datetime_oneof(dr) {
            datetime_oneof_iri(&s)
        } else {
            return None;
        };
        let role = Role::named(vocab.intern_role(dp_iri));
        let dkey_class = vocab.intern_class(&iri);
        Some((role, pool.atomic(dkey_class)))
    })
}

/// #760: the filler of a data range built on `xsd:dateTimeStamp`, or `None` when `dr`
/// is not one or a part does not lower (the caller then drops the axiom):
///
/// * bare `xsd:dateTimeStamp` → `S`;
/// * `xsd:dateTimeStamp[f]` → `S ⊓ dt[f]` (`⊥` when `f` is empty);
/// * `DataIntersectionOf` with a member `xsd:dateTimeStamp` or its complement → the
///   conjunction of the members' fillers, a `DataComplementOf(r)` member giving
///   `¬filler(r)`.
///
/// Each part is exact, so the conjunction is: intersection is conjunction on the value
/// node, and a complement is the negated key there, as in the `∃`/`∀` complement arms.
fn datetimestamp_filler<A: ForIRI>(
    dr: &DataRange<A>,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Option<ConceptId> {
    let dts = |vocab: &mut Vocabulary, pool: &mut ConceptPool| {
        let c = vocab.intern_class(&dts_dkey_iri());
        pool.atomic(c)
    };
    if crate::data_axioms::is_bare_datetimestamp(dr) {
        return Some(dts(vocab, pool));
    }
    if let Some(r) = crate::data_axioms::parse_datetimestamp_facets(dr) {
        if r.is_empty() {
            return Some(pool.bot());
        }
        let s = dts(vocab, pool);
        let k = pool.atomic(vocab.intern_class(&ord_dkey_iri(DKEY_DATETIME_TAG, &r, datetime_key)));
        return Some(pool.and([s, k]));
    }
    let DataRange::DataIntersectionOf(members) = dr else {
        return None;
    };
    let mentions_dts = |m: &DataRange<A>| match m {
        DataRange::DataComplementOf(inner) => crate::data_axioms::is_bare_datetimestamp(inner),
        m => crate::data_axioms::is_bare_datetimestamp(m),
    };
    if !members.iter().any(mentions_dts) {
        return None;
    }
    let mut parts = Vec::with_capacity(members.len());
    for m in members {
        if crate::data_axioms::is_bare_datetimestamp(m) {
            parts.push(dts(vocab, pool));
            continue;
        }
        let part = if let DataRange::DataComplementOf(inner) = m {
            let (_, f) = data_range_dkey(inner, dp_iri, vocab, pool)?;
            pool.not(f)
        } else {
            data_range_dkey(m, dp_iri, vocab, pool)?.1
        };
        parts.push(part);
    }
    Some(pool.and(parts))
}

/// The `dropped` label recorded when `xsd:dateTimeStamp` meets `xsd:dateTime` ranges
/// whose combination it does not decide (see [`seed_datetimestamp`]).
pub const DTS_RANGE_COMBINATION_LABEL: &str =
    "xsd:dateTimeStamp: approximated (combinations of bounded dateTime ranges)";

/// #760: relate the `xsd:dateTimeStamp` key `S`, when one is interned, to the
/// timezone-less `xsd:dateTime` keys, and return it:
///
/// * `S ⊑ dt:*` for the unbounded range key (`dateTimeStamp ⊆ dateTime`);
/// * `S` disjoint from every range key [`excludes_timezoned`] (both bounds, at most 28h
///   apart: points and literal values included) and from every enumeration key (their
///   members are timezone-less literals).
///
/// Each edge is exact for the pair. What pairwise edges cannot say is that `S` meets
/// two keys only where the two overlap, so `S ⊓ [a, ∞) ⊓ (−∞, b]` is empty when
/// `b − a ≤ 28h` while each pair is not. Whenever `S` sits next to a range key that
/// admits timezoned values and some other bounded range key, a combination like that is
/// possible, and [`DTS_RANGE_COMBINATION_LABEL`] is recorded (D10: never a silent miss).
///
/// [`excludes_timezoned`]: crate::data_axioms::excludes_timezoned
fn seed_datetimestamp(
    out: &mut InternalOntology,
    dt_dkeys: &[(ClassId, OrdRange<DateTimeKey>)],
) -> Option<ClassId> {
    let dts_iri = dts_dkey_iri();
    let s = out
        .vocabulary
        .classes()
        .find_map(|(cid, iri)| (iri == dts_iri).then_some(cid))?;
    let cs = out.concepts.atomic(s);
    let mut admitting = 0usize;
    let mut bounded = 0usize;
    for (k, r) in dt_dkeys {
        let ck = out.concepts.atomic(*k);
        if r.min.is_none() && r.max.is_none() {
            out.axioms.push(Axiom::SubClassOf { sub: cs, sup: ck });
        } else if crate::data_axioms::excludes_timezoned(r) {
            out.axioms.push(Axiom::DisjointClasses(vec![cs, ck]));
            bounded += 1;
        } else {
            admitting += 1;
            bounded += 1;
        }
    }
    let oneofs: Vec<ClassId> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_datetime_oneof_iri(iri).map(|_| cid))
        .collect();
    for k in oneofs {
        let ck = out.concepts.atomic(k);
        out.axioms.push(Axiom::DisjointClasses(vec![cs, ck]));
    }
    if admitting >= 1 && bounded >= 2 {
        out.dropped.record(DTS_RANGE_COMBINATION_LABEL.to_string());
    }
    Some(s)
}

/// Intern the synthetic integer `DKey(range)` filler class and return the
/// `∃p.DKey(range)` concept. `p` is the data property treated as a
/// (forward) object-style role.
fn lower_data_to_some(
    range: IntegerRange,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&dkey_iri(range));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

/// Float-family counterpart of [`lower_data_to_some`]: intern the float-family
/// `DKey(range)` filler (tagged by `tag` — `DKEY_FLOAT_TAG` for xsd:float,
/// `DKEY_DOUBLE_TAG` for xsd:double) and return `∃p.DKey(range)`.
fn lower_float_data_to_some(
    tag: &str,
    range: FloatRange,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> ConceptId {
    let role_id = vocab.intern_role(dp_iri);
    let dkey_class = vocab.intern_class(&tagged_float_dkey_iri(tag, range));
    let filler = pool.atomic(dkey_class);
    pool.some(Role::named(role_id), filler)
}

/// Lower a single literal `l` to the concept `∃dp.DKey(point l)`, reusing the
/// per-datatype point-range `DKey` encoding. `None` for any literal whose datatype
/// the `DKey` machinery does not recognize (caller drops — sound under-approximation).
fn data_point_some<A: ForIRI>(
    dp_iri: &str,
    l: &Literal<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Option<ConceptId> {
    if let Some(v) = crate::data_axioms::integer_family_literal_value(l) {
        Some(lower_data_to_some(
            IntegerRange::point(v),
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(fv) = float_literal_value(l) {
        Some(lower_float_data_to_some(
            fv.tag,
            FloatRange::point(fv.value),
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(iri) = data_values::extra_point(l) {
        let filler = pool.atomic(vocab.intern_class(&iri));
        Some(pool.some(Role::named(vocab.intern_role(dp_iri)), filler))
    } else if let Some(v) = decimal_literal_value(l) {
        Some(lower_ord_data_to_some(
            &OrdRange::point(v),
            DKEY_DECIMAL_TAG,
            decimal_key,
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(v) = date_literal_value(l) {
        Some(lower_ord_data_to_some(
            &OrdRange::point(v),
            DKEY_DATE_TAG,
            date_key,
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(v) = datetime_literal_value(l) {
        Some(lower_ord_data_to_some(
            &OrdRange::point(v),
            DKEY_DATETIME_TAG,
            datetime_key,
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(iri) = datetime::point(l) {
        let filler = pool.atomic(vocab.intern_class(&iri));
        Some(pool.some(Role::named(vocab.intern_role(dp_iri)), filler))
    } else if let Some((lex, tag)) = exact_lang_literal(l) {
        // Issue #72. Must come BEFORE the `xsd:string` arm — not because the
        // arms could both match (they cannot: `exact_string_literal` rejects
        // `Literal::Language`), but so the ordering states the intent that a
        // language-tagged literal is its own datatype and never falls through
        // to the string bucket.
        Some(lower_lang_data_to_some(
            &LangSet::singleton(lex, tag),
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(b) = crate::data_axioms::boolean_literal_value(l) {
        // #314. Neither this arm nor the anyURI one can overlap the string
        // fallback: `exact_string_literal` accepts only `xsd:string`.
        Some(lower_strset_data_to_some(
            DKEY_BOOL_TAG,
            &StrSet::singleton(b),
            dp_iri,
            vocab,
            pool,
        ))
    } else if let Some(u) = crate::data_axioms::exact_anyuri_literal(l) {
        Some(lower_strset_data_to_some(
            DKEY_ANYURI_TAG,
            &StrSet::singleton(u),
            dp_iri,
            vocab,
            pool,
        ))
    } else {
        exact_string_literal(l)
            .map(|s| lower_str_data_to_some(&StrSet::singleton(s), dp_iri, vocab, pool))
    }
}

/// Errors produced by conversion from `horned-owl` to our IR.
#[derive(Debug, Error, Clone, Eq, PartialEq)]
pub enum ConversionError {
    /// A class expression variant our IR cannot represent in this phase.
    /// The `kind` field names the offending constructor.
    #[error("unsupported class expression variant: {kind}")]
    UnsupportedConcept { kind: &'static str },

    /// An axiom variant our IR cannot represent in this phase.
    #[error("unsupported axiom kind: {kind}")]
    UnsupportedAxiom { kind: &'static str },

    /// Anonymous individuals are not part of our IR in Phase 0; they are
    /// scheduled for the `ABox` work in Phase 7.
    #[error("anonymous individuals are not supported (planned for Phase 7)")]
    AnonymousIndividual,

    /// Data ranges (everything `xsd:*`-like) wait until Phase 3 minimal
    /// datatype support and Phase 7 full concrete domains.
    #[error("data ranges and data properties are not supported until Phase 3")]
    UnsupportedDataRange,

    /// #699: a class expression or data range is nested deeper than the limit
    /// ([`crate::nesting::max_nesting`]). The whole ontology is refused, rather than the
    /// axiom dropped, so a caller sees why.
    #[error(
        "a class expression is nested {depth} levels deep, more than the limit of {limit} \
         (set RUSTDL_MAX_NESTING to raise it)"
    )]
    TooDeep { depth: usize, limit: usize },
}

/// Convert a horned-owl [`ClassExpression`] to a [`ConceptId`] in `pool`,
/// interning any encountered class IRIs into `vocab`.
///
/// Concept-level rewriting is performed here because our IR has no direct
/// counterpart for some horned-owl constructors:
///
/// | horned-owl                  | IR encoding              |
/// |-----------------------------|--------------------------|
/// | `ObjectHasValue { r, i }`   | `Some(r, Nominal(i))`    |
/// | `ObjectExactCardinality`    | `And(Min(n,r,c), Max(n,r,c))` |
/// | `ObjectOneOf([a, b, ...])`  | `Or(Nominal(a), Nominal(b), ...)` |
/// | `ObjectIntersectionOf([])`  | `Top`                    |
/// | `ObjectUnionOf([])`         | `Bot`                    |
///
/// These rewrites are logically lossless — our IR's `And/Or/Some/Max/Min`
/// already canonicalize internally.
pub fn convert_class_expression<A: ForIRI>(
    ce: &ClassExpression<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Result<ConceptId, ConversionError> {
    crate::nesting::deep(|| {
        match ce {
            ClassExpression::Class(c) => {
                let iri: &str = c.0.as_ref();
                // OWL 2 built-in vocabulary: owl:Thing ≡ ⊤, owl:Nothing ≡ ⊥.
                // The IRI form is the only legal way to refer to them in
                // ClassExpression (horned-owl has no dedicated Top/Bottom
                // variants), so we intercept here and lower to the IR's
                // structural Top/Bot rather than interning the IRI as if
                // it were an arbitrary user class.
                match iri {
                    OWL_THING_IRI => Ok(pool.top()),
                    OWL_NOTHING_IRI => Ok(pool.bot()),
                    _ => {
                        let class_id = vocab.intern_class(iri);
                        Ok(pool.atomic(class_id))
                    }
                }
            }
            ClassExpression::ObjectIntersectionOf(xs) => {
                let ids = convert_many(xs, vocab, pool)?;
                if ids.is_empty() {
                    Ok(pool.top())
                } else {
                    Ok(pool.and(ids))
                }
            }
            ClassExpression::ObjectUnionOf(xs) => {
                let ids = convert_many(xs, vocab, pool)?;
                if ids.is_empty() {
                    Ok(pool.bot())
                } else {
                    Ok(pool.or(ids))
                }
            }
            ClassExpression::ObjectComplementOf(inner) => {
                let inner_id = convert_class_expression(inner, vocab, pool)?;
                Ok(pool.not(inner_id))
            }
            ClassExpression::ObjectOneOf(xs) => {
                let mut ids = Vec::with_capacity(xs.len());
                for ind in xs {
                    let id = convert_individual(ind, vocab)?;
                    ids.push(pool.nominal(id));
                }
                if ids.is_empty() {
                    Ok(pool.bot())
                } else {
                    Ok(pool.or(ids))
                }
            }
            ClassExpression::ObjectSomeValuesFrom { ope, bce } => {
                let role = convert_object_property(ope, vocab)?;
                let inner = convert_class_expression(bce, vocab, pool)?;
                Ok(pool.some(role, inner))
            }
            ClassExpression::ObjectAllValuesFrom { ope, bce } => {
                let role = convert_object_property(ope, vocab)?;
                let inner = convert_class_expression(bce, vocab, pool)?;
                Ok(pool.all(role, inner))
            }
            ClassExpression::ObjectHasValue { ope, i } => {
                let role = convert_object_property(ope, vocab)?;
                let ind = convert_individual(i, vocab)?;
                let nom = pool.nominal(ind);
                Ok(pool.some(role, nom))
            }
            ClassExpression::ObjectHasSelf(ope) => {
                let role = convert_object_property(ope, vocab)?;
                Ok(pool.self_restriction(role))
            }
            ClassExpression::ObjectMinCardinality { n, ope, bce } => {
                let role = convert_object_property(ope, vocab)?;
                let inner = convert_class_expression(bce, vocab, pool)?;
                Ok(pool.min(*n, role, inner))
            }
            ClassExpression::ObjectMaxCardinality { n, ope, bce } => {
                let role = convert_object_property(ope, vocab)?;
                let inner = convert_class_expression(bce, vocab, pool)?;
                Ok(pool.max(*n, role, inner))
            }
            ClassExpression::ObjectExactCardinality { n, ope, bce } => {
                let role = convert_object_property(ope, vocab)?;
                let inner = convert_class_expression(bce, vocab, pool)?;
                let lo = pool.min(*n, role, inner);
                let hi = pool.max(*n, role, inner);
                Ok(pool.and([lo, hi]))
            }
            // Integer-facet data restrictions lower to the object-style
            // `∃p.DKey(range)` encoding so the enclosing existential /
            // conjunction axiom SURVIVES `ce_or_skip!` (instead of being
            // dropped wholesale). Sound by construction: we only ever ADD
            // subsumptions that genuinely hold (value ∈ range / r1 ⊆ r2,
            // seeded in `convert_ontology`). The property `p` becomes the
            // role, so CR5's role-match keeps height-keys from subsuming
            // width-keys for free.
            //
            // SCOPE — integer facets ONLY. Any unrecognized data range
            // (non-integer datatype, float/decimal/dateTime/string, an
            // unparseable literal, `DataAllValuesFrom`, or any data
            // cardinality) MUST still return `UnsupportedDataRange` so the
            // whole axiom drops. Partial lowering of a mixed conjunction
            // would WEAKEN an equivalence RHS → false-positive subsumption
            // via the sufficient direction. Do not best-effort. (The
            // sanctioned salvage is `salvage_necessary_conjuncts`, which keeps
            // only NECESSARY-direction consequences of an axiom that dropped.)
            ClassExpression::DataSomeValuesFrom { dp, dr } => {
                // `∃p.DKey(range)` for any recognized datatype range (integer
                // incl. bare xsd:integer, float/double, decimal, date, dateTime,
                // string/oneOf). Distinct DKey datatype buckets never
                // cross-subsume, with one exception: integer range keys are seeded
                // into decimal range keys (`seed_int_within_decimal`, #180). Any
                // other range drops (UnsupportedDataRange).
                //
                // DataIntersectionOf: fold members into a single range (exact —
                // no approximation). If the intersection is provably empty, lower
                // to ⊥ directly (`pool.bot()`): any class C with `C ⊑ ∃p.empty`
                // is unsatisfiable. Drop on any unrecognized member or nested
                // composite (sound under-approximation).
                if data_properties_enabled()
                    && let Some(intersection) = parse_data_intersection_dkey(dr)
                {
                    return match intersection {
                        DataIntersectionDkey::Bucket(b) => {
                            let iri = bucket_to_dkey_iri(b);
                            let role = Role::named(vocab.intern_role(dp.0.as_ref()));
                            let filler = pool.atomic(vocab.intern_class(&iri));
                            Ok(pool.some(role, filler))
                        }
                        DataIntersectionDkey::Empty => Ok(pool.bot()),
                    };
                }
                // #769: an existential over a mixed enumeration containing infinity
                // is a disjunction of has-value demands. Require every member.
                if data_properties_enabled()
                    && let DataRange::DataOneOf(lits) = dr
                    && lits.iter().any(|l| data_values::infinity(l).is_some())
                {
                    let points = lits
                        .iter()
                        .map(|l| data_point_some(dp.0.as_ref(), l, vocab, pool))
                        .collect::<Option<Vec<_>>>()
                        .ok_or(ConversionError::UnsupportedDataRange)?;
                    return Ok(pool.or(points));
                }
                // DataUnionOf: lower to a class-level disjunction
                // `∃p.DKey(r1) ⊔ ∃p.DKey(r2) ⊔ ...` — EXACT for the ∃ direction.
                //
                // Soundness: ALL members must be lowerable; if ANY member is
                // unrecognized (nested composite, DataComplementOf, etc.) we drop
                // the ENTIRE union (return UnsupportedDataRange). Partial lowering
                // would make the ∃ restriction narrower than the original range,
                // which could create false-positive subsumptions — FP=0 is sacred.
                //
                // Empty DataUnionOf = ∃p.∅ = ⊥ (any class needing ∃p.empty is unsat).
                if data_properties_enabled()
                    && let DataRange::DataUnionOf(members) = dr
                {
                    if members.is_empty() {
                        return Ok(pool.bot());
                    }
                    let mut disjuncts: Vec<ConceptId> = Vec::with_capacity(members.len());
                    for m in members {
                        match data_range_dkey(m, dp.0.as_ref(), vocab, pool) {
                            Some((role, filler)) => disjuncts.push(pool.some(role, filler)),
                            // ANY unrecognized member → drop the whole union (sound).
                            None => return Err(ConversionError::UnsupportedDataRange),
                        }
                    }
                    return Ok(pool.or(disjuncts));
                }
                // DataComplementOf: lower the inner range to DKey(r), then wrap
                // the filler in a negation → `∃p.¬DKey(r)`.  A value-node carries
                // `DKey({v})` (a point); a clash `DKey({v}) ⊓ ¬DKey(r)` fires ONLY
                // when the told edge `DKey({v}) ⊑ DKey(r)` exists (seeded iff v∈r),
                // so this is FP-safe. Composite inner ranges (DataUnionOf,
                // DataIntersectionOf, nested DataComplementOf) return None from
                // data_range_dkey → drop the whole axiom (sound under-approximation).
                if data_properties_enabled()
                    && let DataRange::DataComplementOf(inner) = dr
                {
                    return match data_range_dkey(inner, dp.0.as_ref(), vocab, pool) {
                        Some((role, filler)) => {
                            let not_filler = pool.not(filler); // split to satisfy borrow-checker
                            Ok(pool.some(role, not_filler))
                        }
                        None => Err(ConversionError::UnsupportedDataRange),
                    };
                }
                match data_range_dkey(dr, dp.0.as_ref(), vocab, pool) {
                    Some((role, filler)) => {
                        let some = pool.some(role, filler);
                        Ok(match datetime_shadow(dr, 1, dp.0.as_ref(), vocab, pool) {
                            Some(shadow) => pool.and([some, shadow]),
                            None => some,
                        })
                    }
                    None => Err(ConversionError::UnsupportedDataRange),
                }
            }
            ClassExpression::DataHasValue { dp, l } => {
                data_point_some(dp.0.as_ref(), l, vocab, pool)
                    .ok_or(ConversionError::UnsupportedDataRange)
            }
            // Phase D11: `∀p.DKey(range)` — the universal-restriction counterpart
            // of DataSomeValuesFrom. Sound object-encoding (under-approximate:
            // a `DKey(range)` member need not be a real in-range value, so object
            // models are MORE permissive ⟹ subsumption/unsat can only MISS,
            // never FP). The lowering yields a `ConceptExpr::All`, which is OUT of
            // `saturator_complete_fragment` (the saturator has no ∀-rule), so any
            // ontology bearing it routes to the complete hybrid tableau (Phase
            // D10). There the told `DKey ⊑ DKey` edges give ∀-monotonicity and
            // the seeded `DisjointClasses` (D11b) give the `∃p.DKey(v) ⊓
            // ∀p.DKey(r)` membership clash when `v ∉ r`.
            //
            // DataIntersectionOf: fold → DKey. An empty intersection is `∀p.⊥` ("no
            // p-value at all"), exact, as `data_range_dkey` already lowers an empty
            // integer or string range (#635, #722 PR2a). It used to drop (#722 PR4).
            ClassExpression::DataAllValuesFrom { dp, dr } => {
                // #314: `∀p.rdfs:Literal` is `⊤`.
                if data_properties_enabled() && crate::data_axioms::is_rdfs_literal(dr) {
                    return Ok(pool.top());
                }
                if data_properties_enabled()
                    && let Some(intersection) = parse_data_intersection_dkey(dr)
                {
                    return match intersection {
                        DataIntersectionDkey::Bucket(b) => {
                            let iri = bucket_to_dkey_iri(b);
                            let role = Role::named(vocab.intern_role(dp.0.as_ref()));
                            let filler = pool.atomic(vocab.intern_class(&iri));
                            Ok(pool.all(role, filler))
                        }
                        DataIntersectionDkey::Empty => {
                            let role = Role::named(vocab.intern_role(dp.0.as_ref()));
                            let bot = pool.bot();
                            Ok(pool.all(role, bot))
                        }
                    };
                }
                // DataComplementOf: `∀p.¬DKey(r)` — contravariant with ∀-monotonicity
                // (∀p.¬DKey(r1) ⊑ ∀p.¬DKey(r2) iff r2 ⊆ r1). Clash fires when a
                // value-node carries DKey({v}) ⊓ ¬DKey(r) with told DKey({v})⊑DKey(r).
                // Drop on composite inner (data_range_dkey returns None).
                if data_properties_enabled()
                    && let DataRange::DataComplementOf(inner) = dr
                {
                    return match data_range_dkey(inner, dp.0.as_ref(), vocab, pool) {
                        Some((role, filler)) => {
                            let not_filler = pool.not(filler); // split to satisfy borrow-checker
                            Ok(pool.all(role, not_filler))
                        }
                        None => Err(ConversionError::UnsupportedDataRange),
                    };
                }
                match data_range_dkey(dr, dp.0.as_ref(), vocab, pool) {
                    Some((role, filler)) => Ok(pool.all(role, filler)),
                    None => Err(ConversionError::UnsupportedDataRange),
                }
            }
            // Concrete-domain solver (P3): lower qualified data cardinality to
            // object `Min`/`Max` over the DKey filler so the tableau's
            // concrete-domain clash can count it (capacity / conflict). Try each
            // bucket in turn; parsers are mutually exclusive by datatype IRI so
            // only one branch matches. Unrecognized (specific) datatypes still drop
            // (UnsupportedDataRange → whole axiom drops, soundly). Unqualified
            // `rdfs:Literal` cardinality is handled by the final `.or_else` fallback
            // (lower_unqualified_data_cardinality) when the data-properties gate is ON.
            // The tableau SUPPRESSES object-cardinality expansion for DKey fillers,
            // so this never materialises successors (it would otherwise blow up on
            // a large `≥n` over a tiny range).
            ClassExpression::DataMinCardinality { n, dp, dr } => {
                // #42: flatten a union of enumerations before the per-datatype chain —
                // see `flatten_union_of_oneofs_for_cardinality` for the identity, the
                // per-operator oracle split, and why this must not be a partial flatten.
                let flat = flatten_union_of_oneofs(dr);
                let dr = flat.as_ref().unwrap_or(dr);
                lower_dts_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    .or_else(|_| lower_inter_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| lower_int_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| lower_str_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| lower_bool_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| lower_uri_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| lower_float_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| {
                        lower_decimal_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| lower_date_data_cardinality(*n, dp, dr, vocab, pool, true, false))
                    .or_else(|_| {
                        lower_datetime_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_int_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_float_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_decimal_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_date_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_datetime_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                    })
                    .or_else(|_| {
                        lower_unqualified_data_cardinality(*n, dp, dr, vocab, pool, true, false)
                            .ok_or(ConversionError::UnsupportedDataRange)
                    })
            }
            ClassExpression::DataMaxCardinality { n, dp, dr } => {
                // #42: flatten a union of enumerations before the per-datatype chain —
                // see `flatten_union_of_oneofs_for_cardinality` for the identity, the
                // per-operator oracle split, and why this must not be a partial flatten.
                let flat = flatten_union_of_oneofs(dr);
                let dr = flat.as_ref().unwrap_or(dr);
                lower_dts_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    .or_else(|_| lower_inter_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| lower_int_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| lower_str_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| lower_bool_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| lower_uri_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| lower_float_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| {
                        lower_decimal_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| lower_date_data_cardinality(*n, dp, dr, vocab, pool, false, true))
                    .or_else(|_| {
                        lower_datetime_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_int_oneof_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_float_oneof_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_decimal_oneof_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_date_oneof_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_datetime_oneof_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                    })
                    .or_else(|_| {
                        lower_unqualified_data_cardinality(*n, dp, dr, vocab, pool, false, true)
                            .ok_or(ConversionError::UnsupportedDataRange)
                    })
            }
            ClassExpression::DataExactCardinality { n, dp, dr } => {
                // #42: flatten a union of enumerations before the per-datatype chain —
                // see `flatten_union_of_oneofs_for_cardinality` for the identity, the
                // per-operator oracle split, and why this must not be a partial flatten.
                let flat = flatten_union_of_oneofs(dr);
                let dr = flat.as_ref().unwrap_or(dr);
                lower_dts_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    .or_else(|_| lower_inter_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| lower_int_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| lower_str_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| lower_bool_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| lower_uri_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| lower_float_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| {
                        lower_decimal_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| lower_date_data_cardinality(*n, dp, dr, vocab, pool, true, true))
                    .or_else(|_| {
                        lower_datetime_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_int_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_float_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_decimal_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_date_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_datetime_oneof_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                    })
                    .or_else(|_| {
                        lower_unqualified_data_cardinality(*n, dp, dr, vocab, pool, true, true)
                            .ok_or(ConversionError::UnsupportedDataRange)
                    })
            }
        }
    })
}

/// Lower a data cardinality restriction qualified by a `DataIntersectionOf` (#722 PR4)
/// over the key the intersection folds to. An empty intersection is folded here, not left
/// to the tableau: `≥n p.⊥` (n ≥ 1) is `⊥`, `≤n p.⊥` is `⊤`, so `=n p.⊥` is `⊥` for n ≥ 1
/// and `⊤` for n = 0. Returns `UnsupportedDataRange` for any other qualifier, or for an
/// intersection with a member that is not a plain range.
fn lower_inter_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if !matches!(dr, DataRange::DataIntersectionOf(_)) {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    if filler == pool.bot() {
        return Ok(if want_min && n > 0 {
            pool.bot()
        } else {
            pool.top()
        });
    }
    let lo = want_min.then(|| pool.min(n, role, filler));
    let hi = want_max.then(|| pool.max(n, role, filler));
    Ok(match (lo, hi) {
        (Some(c), None) | (None, Some(c)) => c,
        (Some(l), Some(h)) => pool.and([l, h]),
        (None, None) => unreachable!("at least one of min/max requested"),
    })
}

/// Lower an integer-qualified data cardinality restriction to object
/// `Min`/`Max` (or their `And` for `Exact`) over the integer `DKey` filler.
/// Returns `UnsupportedDataRange` (⇒ the whole axiom drops, soundly) for any
/// non-integer-bucket or unqualified qualifier — integer-first scoping.
fn lower_int_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    // A union of integer intervals (#343) lowers through `data_range_dkey` to the same
    // interval-set key a `∀` over it gets, so qualifier and filter count together.
    if crate::data_axioms::parse_integer_range(dr).is_none()
        && crate::data_axioms::parse_integer_interval_set(dr).is_none()
    {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a STRING-qualified data cardinality restriction to object
/// `Min`/`Max` (or their `And` for `Exact`) over the string `DKey` filler.
/// Returns `UnsupportedDataRange` (⇒ the whole axiom drops, soundly) for any
/// non-string-bucket qualifier — mirrors [`lower_int_data_cardinality`].
fn lower_str_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_string_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower an `xsd:boolean`-qualified data cardinality restriction (#325) to
/// object `Min`/`Max` over the boolean `DKey` filler, which the tableau's
/// concrete-domain check counts as a set of at most two values. Returns
/// `UnsupportedDataRange` for any other qualifier — mirrors
/// [`lower_str_data_cardinality`].
fn lower_bool_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_boolean_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    Ok(card_concept(pool, n, role, filler, want_min, want_max))
}

/// Lower an `xsd:anyURI`-qualified data cardinality restriction (#325). Only an
/// enumeration bounds the count; bare `xsd:anyURI` is infinite. Mirrors
/// [`lower_bool_data_cardinality`].
fn lower_uri_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_anyuri_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    Ok(card_concept(pool, n, role, filler, want_min, want_max))
}

/// `≥n role.filler`, `≤n role.filler`, or both, as asked.
fn card_concept(
    pool: &mut ConceptPool,
    n: u32,
    role: Role,
    filler: ConceptId,
    want_min: bool,
    want_max: bool,
) -> ConceptId {
    match (want_min, want_max) {
        (true, false) => pool.min(n, role, filler),
        (false, true) => pool.max(n, role, filler),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            pool.and([lo, hi])
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a FLOAT-family-qualified data cardinality restriction (xsd:float OR
/// xsd:double) to object `Min`/`Max` (or their `And` for `Exact`) over the
/// appropriate float-family `DKey` filler. Returns `UnsupportedDataRange` for
/// any non-float-family qualifier — mirrors [`lower_int_data_cardinality`].
fn lower_float_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    // Accept both xsd:float (f32-precision) and xsd:double (f64-precision);
    // data_range_dkey will route each to the correct tagged bucket.
    if crate::data_axioms::parse_xsd_float_range(dr).is_none()
        && crate::data_axioms::parse_xsd_double_range(dr).is_none()
    {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DECIMAL-qualified data cardinality restriction to object `Min`/`Max`
/// (or their `And` for `Exact`) over the decimal `DKey` filler. Returns
/// `UnsupportedDataRange` for any non-decimal-bucket qualifier.
fn lower_decimal_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_decimal_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DATE-qualified data cardinality restriction to object `Min`/`Max`
/// (or their `And` for `Exact`) over the date `DKey` filler. Returns
/// `UnsupportedDataRange` for any non-date-bucket qualifier.
fn lower_date_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_date_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DATETIME-qualified data cardinality restriction to object `Min`/`Max`
/// (or their `And` for `Exact`) over the datetime `DKey` filler. Returns
/// `UnsupportedDataRange` for any non-datetime-bucket qualifier.
fn lower_datetime_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_datetime_range(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// #760: a qualified data cardinality over an `xsd:dateTimeStamp` range (see
/// [`datetimestamp_filler`]). Its key is not in the tableau's counting map, so the count
/// is the ordinary object one (`≥n` makes distinct successors, `≤n` merges them), which is
/// exact: every non-empty `xsd:dateTimeStamp` range is infinite.
fn lower_dts_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    let filler = datetimestamp_filler(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    let role = Role::named(vocab.intern_role(dp.0.as_ref()));
    let shadow = if want_min {
        datetime_shadow(dr, n, dp.0.as_ref(), vocab, pool)
    } else {
        None
    };
    let lowered = match (want_min, want_max) {
        (true, false) => pool.min(n, role, filler),
        (false, true) => pool.max(n, role, filler),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            pool.and([lo, hi])
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    };
    Ok(match shadow {
        Some(shadow) => pool.and([lowered, shadow]),
        None => lowered,
    })
}

/// #760: `≥n p.dateTime`, the entailed shadow of `≥n p.R` for a range `R` that lies
/// inside `xsd:dateTimeStamp` (bare, restricted, or an intersection with it as a
/// member), else `None`. Conjoining it adds no model constraint (every `R` value is a
/// `dateTime`), but it gives the tableau's concrete-domain check, which counts only the
/// `DKey`s it maps and not `S`, a demand to count: without it `∃p.S ⊓ ≤0 p.dateTime`
/// stayed satisfiable. Added only when the ontology has a qualified data cardinality
/// ([`datatype_prescan`]), the only thing that counts it: elsewhere the extra
/// `dateTime` key would meet the other `dateTime` keys and raise
/// `data_case_split_risk` for nothing.
///
fn datetime_shadow<A: ForIRI>(
    dr: &DataRange<A>,
    n: u32,
    dp_iri: &str,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Option<ConceptId> {
    let inside = crate::data_axioms::is_bare_datetimestamp(dr)
        || crate::data_axioms::parse_datetimestamp_facets(dr).is_some()
        || matches!(dr, DataRange::DataIntersectionOf(ms)
            if ms.iter().any(crate::data_axioms::is_bare_datetimestamp));
    if !inside || n == 0 || !DTS_SHADOW.get() {
        return None;
    }
    let top = OrdRange::<DateTimeKey>::unbounded();
    let key = pool.atomic(vocab.intern_class(&ord_dkey_iri(DKEY_DATETIME_TAG, &top, datetime_key)));
    let role = Role::named(vocab.intern_role(dp_iri));
    Some(if n == 1 {
        pool.some(role, key)
    } else {
        pool.min(n, role, key)
    })
}

// ── Numeric-oneof data cardinality lowering ────────────────────────────────
//
// Five new `lower_*_oneof_data_cardinality` functions, one per numeric type.
// Each is the "oneof" counterpart of its interval sibling:
//   `lower_int_data_cardinality`    → `lower_int_oneof_data_cardinality`
//   …etc.
// All use the same pattern: check their respective `parse_*_oneof` gate
// (returns `Err(UnsupportedDataRange)` if wrong type), then call
// `data_range_dkey` (which by this point can produce an oneof IRI) and
// wrap in `Min`/`Max`/`And` as requested.
//
// They are added to the `DataMinCardinality`/`DataMaxCardinality`/
// `DataExactCardinality` dispatch chain in `convert_class_expression`.

/// Lower an INTEGER-ONEOF qualified data cardinality to `Min`/`Max` over the
/// integer-oneof `DKey` filler. Returns `UnsupportedDataRange` for any
/// non-`DataOneOf`-of-integers qualifier.
fn lower_int_oneof_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_integer_oneof(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a FLOAT-ONEOF or DOUBLE-ONEOF qualified data cardinality. Returns
/// `UnsupportedDataRange` for any other qualifier. The two datatypes share this
/// entry point but land in DIFFERENT `DKey` buckets (`fo:` / `dbo:`) — see
/// `data_axioms::parse_xsd_double_oneof`.
fn lower_float_oneof_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_xsd_float_oneof(dr).is_none()
        && crate::data_axioms::parse_xsd_double_oneof(dr).is_none()
    {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DECIMAL-ONEOF qualified data cardinality. Returns `UnsupportedDataRange`
/// for any non-`DataOneOf`-of-decimals qualifier.
fn lower_decimal_oneof_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_decimal_oneof(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DATE-ONEOF qualified data cardinality. Returns `UnsupportedDataRange`
/// for any non-`DataOneOf`-of-dates qualifier.
fn lower_date_oneof_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_date_oneof(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Lower a DATETIME-ONEOF qualified data cardinality. Returns `UnsupportedDataRange`
/// for any non-`DataOneOf`-of-dateTimes qualifier.
fn lower_datetime_oneof_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Result<ConceptId, ConversionError> {
    if crate::data_axioms::parse_datetime_oneof(dr).is_none() {
        return Err(ConversionError::UnsupportedDataRange);
    }
    let (role, filler) = data_range_dkey(dr, dp.0.as_ref(), vocab, pool)
        .ok_or(ConversionError::UnsupportedDataRange)?;
    match (want_min, want_max) {
        (true, false) => Ok(pool.min(n, role, filler)),
        (false, true) => Ok(pool.max(n, role, filler)),
        (true, true) => {
            let lo = pool.min(n, role, filler);
            let hi = pool.max(n, role, filler);
            Ok(pool.and([lo, hi]))
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    }
}

/// Gated fallback for UNQUALIFIED data cardinality (`≥n dp` / `≤n dp` over
/// `rdfs:Literal`): lower to the same cardinality over the IR `⊤` filler.
/// `None` ⇒ not applicable (gate off, or range not `rdfs:Literal`) ⇒ caller drops.
/// Only exactly `rdfs:Literal` may fall back to `⊤`: a specific unrecognized
/// datatype must keep dropping, since `⊤` there over-constrains a `≤n`
/// restriction (an unsound FP).
fn lower_unqualified_data_cardinality<A: ForIRI>(
    n: u32,
    dp: &horned_owl::model::DataProperty<A>,
    dr: &DataRange<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
    want_min: bool,
    want_max: bool,
) -> Option<ConceptId> {
    if !data_properties_enabled() || !crate::data_axioms::is_rdfs_literal(dr) {
        return None;
    }
    let role = Role::named(vocab.intern_role(dp.0.as_ref()));
    let top = pool.top();
    Some(match (want_min, want_max) {
        (true, false) => pool.min(n, role, top),
        (false, true) => pool.max(n, role, top),
        (true, true) => {
            let lo = pool.min(n, role, top);
            let hi = pool.max(n, role, top);
            pool.and([lo, hi])
        }
        (false, false) => unreachable!("at least one of min/max requested"),
    })
}

/// A float-family literal value paired with its `DKey` tag so the caller
/// can put it in the correct bucket (`f:` for xsd:float, `db:` for xsd:double).
struct FloatLiteralValue {
    value: f64,
    tag: &'static str,
}

/// Phase D6 (Part B): extract an `xsd:float` / `xsd:double`-typed literal's
/// value. Returns `None` for any other literal kind or an unparseable /
/// non-finite (NaN, ±∞) value — sound under-approximation.
///
/// **Precision**: `xsd:float` is f32; we parse as `f32` then widen to `f64`
/// so that two lexicals denoting the same f32 value map to the SAME f64 bit
/// pattern (and therefore the same `DKey` IRI). `xsd:double` is f64-exact and
/// is parsed directly as `f64`. The returned `tag` selects the correct bucket.
fn float_literal_value<A: ForIRI>(l: &Literal<A>) -> Option<FloatLiteralValue> {
    match l {
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/2001/XMLSchema#float" => {
            // Parse as f32, widen: same-f32 lexicals → same f64 bit pattern.
            let v = literal
                .parse::<f32>()
                .ok()
                .map(f64::from)
                .filter(|v| v.is_finite())?;
            Some(FloatLiteralValue {
                value: v,
                tag: DKEY_FLOAT_TAG,
            })
        }
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/2001/XMLSchema#double" => {
            let v = literal.parse::<f64>().ok().filter(|v| v.is_finite())?;
            Some(FloatLiteralValue {
                value: v,
                tag: DKEY_DOUBLE_TAG,
            })
        }
        _ => None,
    }
}

/// Phase D8: extract an `xsd:decimal`-typed literal as an exact [`Decimal`].
fn decimal_literal_value<A: ForIRI>(l: &Literal<A>) -> Option<Decimal> {
    match l {
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/2001/XMLSchema#decimal" => {
            parse_decimal(literal)
        }
        _ => None,
    }
}

/// Phase D8: extract an `xsd:date`-typed literal as a [`DateKey`]. Timezone
/// suffixes are dropped by `parse_date` (sound under-approx).
fn date_literal_value<A: ForIRI>(l: &Literal<A>) -> Option<DateKey> {
    match l {
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/2001/XMLSchema#date" => {
            parse_date(literal)
        }
        _ => None,
    }
}

/// Phase D8: extract an `xsd:dateTime`-typed literal as a [`DateTimeKey`].
/// Fractional or zoned points use `datetime::point` separately (#768).
fn datetime_literal_value<A: ForIRI>(l: &Literal<A>) -> Option<DateTimeKey> {
    match l {
        Literal::Datatype {
            literal,
            datatype_iri,
        } if datatype_iri.as_ref() == "http://www.w3.org/2001/XMLSchema#dateTime" => {
            parse_datetime(literal)
        }
        _ => None,
    }
}

fn convert_many<A: ForIRI>(
    xs: &[ClassExpression<A>],
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Result<Vec<ConceptId>, ConversionError> {
    let mut out = Vec::with_capacity(xs.len());
    for ce in xs {
        out.push(convert_class_expression(ce, vocab, pool)?);
    }
    Ok(out)
}

/// Convert a horned-owl [`ObjectPropertyExpression`] to a [`Role`].
///
/// `InverseObjectProperty` lowers to [`Role::Inverse`] as of Phase 3
/// commit 2. The named property inside the inversion is interned in
/// the role vocabulary just like a forward use; downstream rules
/// decide direction by inspecting [`Role::is_inverse`].
pub fn convert_object_property<A: ForIRI>(
    ope: &ObjectPropertyExpression<A>,
    vocab: &mut Vocabulary,
) -> Result<Role, ConversionError> {
    match ope {
        ObjectPropertyExpression::ObjectProperty(op) => {
            let iri: &str = op.0.as_ref();
            Ok(Role::named(vocab.intern_role(iri)))
        }
        ObjectPropertyExpression::InverseObjectProperty(op) => {
            let iri: &str = op.0.as_ref();
            Ok(Role::inverse(vocab.intern_role(iri)))
        }
    }
}

/// Convert a horned-owl [`Individual`] (named individuals by IRI; anonymous individuals interned under `ANON_IRI_PREFIX`).
pub fn convert_individual<A: ForIRI>(
    i: &Individual<A>,
    vocab: &mut Vocabulary,
) -> Result<IndividualId, ConversionError> {
    match i {
        Individual::Named(ni) => {
            let iri: &str = ni.0.as_ref();
            Ok(vocab.intern_individual(iri))
        }
        Individual::Anonymous(anon) => {
            let label: &str = anon.0.as_ref();
            let synthetic = format!("{ANON_IRI_PREFIX}{label}");
            Ok(vocab.intern_individual(&synthetic))
        }
    }
}

fn intern_class_decl<A: ForIRI>(c: &Class<A>, vocab: &mut Vocabulary) -> ClassId {
    let iri: &str = c.0.as_ref();
    vocab.intern_class(iri)
}

fn convert_sub_role_path<A: ForIRI>(
    sub: &SubObjectPropertyExpression<A>,
    vocab: &mut Vocabulary,
) -> Result<SubRolePath, ConversionError> {
    match sub {
        SubObjectPropertyExpression::ObjectPropertyExpression(ope) => {
            Ok(SubRolePath::Role(convert_object_property(ope, vocab)?))
        }
        SubObjectPropertyExpression::ObjectPropertyChain(chain) => {
            let mut roles = Vec::with_capacity(chain.len());
            for link in chain {
                roles.push(convert_object_property(link, vocab)?);
            }
            Ok(SubRolePath::Chain(roles))
        }
    }
}

fn convert_individuals<A: ForIRI>(
    inds: &[Individual<A>],
    vocab: &mut Vocabulary,
) -> Result<Vec<IndividualId>, ConversionError> {
    let mut out = Vec::with_capacity(inds.len());
    for i in inds {
        out.push(convert_individual(i, vocab)?);
    }
    Ok(out)
}

fn convert_roles<A: ForIRI>(
    opes: &[ObjectPropertyExpression<A>],
    vocab: &mut Vocabulary,
) -> Result<Vec<Role>, ConversionError> {
    let mut out = Vec::with_capacity(opes.len());
    for o in opes {
        out.push(convert_object_property(o, vocab)?);
    }
    Ok(out)
}

/// Axiom-site helper: convert a `ClassExpression`, propagating ANY error
/// (including [`ConversionError::UnsupportedDataRange`]) out of
/// `convert_component` via `Err`. Issue #43: this axiom-carrying component is
/// no longer silently swallowed here — `convert_ontology`'s caller-side match
/// records the drop (`DroppedAxioms`) and continues, so nothing aborts and
/// nothing is lost from the diagnostic surface.
macro_rules! ce_or_skip {
    ($expr:expr) => {
        match $expr {
            Ok(c) => c,
            Err(e) => return Err(e),
        }
    };
}

/// Convert a single horned-owl [`Component`] to one of our axioms.
///
/// Returns:
/// - `Ok(Some(axiom))` when the component maps to an axiom in our IR.
/// - `Ok(None)` when the component is metadata, annotation-related, or a
///   benign declaration (`DeclareDataProperty`, `DeclareDatatype`, …) and
///   has no representation in our IR — silently dropped, benign (see the
///   module docs for the rationale); never counted as a "dropped axiom".
/// - `Err(_)` when the component is semantically meaningful (reasoning-load-
///   bearing content: assertions, ranges, domains, …) but unsupported in this
///   phase — unsupported data ranges via the `ce_or_skip!` macro, unrecognized
///   data-property literals/ranges, the `RUSTDL_DATA_PROPERTIES=0` gate-off
///   fall-through, anonymous individuals, `HasKey`, an
///   `Import`, which is never resolved (#579), etc. Issue #43:
///   `convert_ontology` no longer aborts on this — it records the drop in
///   `InternalOntology::dropped` (via [`drop_label`]) and continues with the
///   remaining components.
#[allow(clippy::too_many_lines)] // intrinsic to the breadth of horned-owl's Component enum
pub fn convert_component<A: ForIRI>(
    c: &Component<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Result<Option<Axiom>, ConversionError> {
    use Component as C;
    match c {
        // ── Silently dropped: metadata + annotation axioms ──────────────
        // None of these carry reasoning-load-bearing content.
        #[allow(clippy::match_same_arms)]
        C::OntologyID(_)
        | C::DocIRI(_)
        | C::OntologyAnnotation(_)
        | C::DeclareAnnotationProperty(_)
        | C::AnnotationAssertion(_)
        | C::SubAnnotationPropertyOf(_)
        | C::AnnotationPropertyDomain(_)
        | C::AnnotationPropertyRange(_) => Ok(None),

        // ── Declarations ────────────────────────────────────────────────
        // #427: declaring a built-in interns nothing. It used to intern an
        // axiom-free ordinary class under the built-in's IRI, a "twin" that every
        // use of the IRI bypasses (they lower to ⊤/⊥ above), so queries resolving
        // the IRI through the vocabulary answered for the twin: `sat owl:Nothing`
        // said "sat", `A ⊑ owl:Thing` said "no". Now a declared built-in is
        // exactly the undeclared one.
        C::DeclareClass(d) if is_builtin_class_iri(d.0.0.as_ref()) => Ok(None),
        C::DeclareClass(d) => Ok(Some(Axiom::DeclareClass(intern_class_decl(&d.0, vocab)))),
        C::DeclareObjectProperty(d) => {
            let iri: &str = d.0.0.as_ref();
            Ok(Some(Axiom::DeclareObjectProperty(vocab.intern_role(iri))))
        }
        C::DeclareNamedIndividual(d) => {
            let iri: &str = d.0.0.as_ref();
            Ok(Some(Axiom::DeclareNamedIndividual(
                vocab.intern_individual(iri),
            )))
        }
        // ── Data properties + datatypes: sound under-approximation ──────
        // Phase D1 (2026-06-03): silently drop data-related declarations
        // and axioms. Class subsumption inferences that DEPEND on data
        // axioms (e.g., disjointness derivable from
        // DataMaxCardinality(1, dp) + DataMinCardinality(2, dp)) are
        // missed; no false positives are introduced. Class expressions
        // containing data-range constructors cause the enclosing axiom
        // to be dropped via the `ce_or_skip!` macro at axiom sites
        // (see `convert_class_expression`'s UnsupportedDataRange returns).
        // Phase D2 measurement decides whether real data-cardinality
        // reasoning (Tier B) is needed; Phase D3+ would add datatype
        // ranges (Tier C).
        C::DeclareDataProperty(_) | C::DeclareDatatype(_) => Ok(None),

        // ── TBox ────────────────────────────────────────────────────────
        C::SubClassOf(ax) => {
            let sub = ce_or_skip!(convert_class_expression(&ax.sub, vocab, pool));
            let sup = ce_or_skip!(convert_class_expression(&ax.sup, vocab, pool));
            Ok(Some(Axiom::SubClassOf { sub, sup }))
        }
        C::EquivalentClasses(ax) => {
            let mut ids = Vec::with_capacity(ax.0.len());
            for ce in &ax.0 {
                ids.push(ce_or_skip!(convert_class_expression(ce, vocab, pool)));
            }
            // #538: one operand left after `set_operands::canonical` says nothing; the
            // operand is interned above, so the signature is kept.
            if ids.len() < 2 {
                return Ok(None);
            }
            Ok(Some(Axiom::EquivalentClasses(ids)))
        }
        C::DisjointClasses(ax) => {
            let mut ids = Vec::with_capacity(ax.0.len());
            for ce in &ax.0 {
                ids.push(ce_or_skip!(convert_class_expression(ce, vocab, pool)));
            }
            // #538: as for `EquivalentClasses`. Two operands that only DENOTE the same
            // concept (`A`, `A ⊓ owl:Thing`) are distinct here and keep `A` unsat.
            if ids.len() < 2 {
                return Ok(None);
            }
            Ok(Some(Axiom::DisjointClasses(ids)))
        }
        C::DisjointUnion(ax) => {
            // DisjointUnion stores a ClassId. Interning a built-in there
            // creates an ordinary class disconnected from structural ⊤/⊥.
            let iri: &str = ax.0.0.as_ref();
            let class = (!is_builtin_class_iri(iri)).then(|| intern_class_decl(&ax.0, vocab));
            let mut members = Vec::with_capacity(ax.1.len());
            for ce in &ax.1 {
                members.push(ce_or_skip!(convert_class_expression(ce, vocab, pool)));
            }
            if let Some(class) = class {
                // #538: one member after set canonicalization still gives D ≡ C.
                if let [member] = members[..] {
                    return Ok(Some(Axiom::EquivalentClasses(vec![
                        pool.atomic(class),
                        member,
                    ])));
                }
                return Ok(Some(Axiom::DisjointUnion { class, members }));
            }
            if iri == OWL_NOTHING_IRI {
                // Every member is empty, hence already pairwise disjoint.
                members.push(pool.bot());
                return Ok(Some(Axiom::EquivalentClasses(members)));
            }
            // A partition of ⊤ requires coverage and pairwise disjointness.
            // Keep both in one GCI so convert_component preserves one source
            // axiom. Check pairs before simplifying the union: structurally
            // different members may have normalized to the same concept.
            let mut constraints = vec![pool.or(members.iter().copied())];
            for (i, &left) in members.iter().enumerate() {
                for &right in &members[..i] {
                    let overlap = pool.and([left, right]);
                    constraints.push(pool.not(overlap));
                }
            }
            Ok(Some(Axiom::SubClassOf {
                sub: pool.top(),
                sup: pool.and(constraints),
            }))
        }

        // ── RBox ────────────────────────────────────────────────────────
        C::SubObjectPropertyOf(ax) => {
            let sub = convert_sub_role_path(&ax.sub, vocab)?;
            let sup = convert_object_property(&ax.sup, vocab)?;
            Ok(Some(Axiom::SubObjectPropertyOf { sub, sup }))
        }
        C::EquivalentObjectProperties(ax) => {
            let roles = convert_roles(&ax.0, vocab)?;
            // #538: one role left after `set_operands::canonical` says nothing.
            if roles.len() < 2 {
                return Ok(None);
            }
            Ok(Some(Axiom::EquivalentObjectProperties(roles)))
        }
        C::DisjointObjectProperties(ax) => {
            let roles = convert_roles(&ax.0, vocab)?;
            // #538: as for `EquivalentObjectProperties`.
            if roles.len() < 2 {
                return Ok(None);
            }
            Ok(Some(Axiom::DisjointObjectProperties(roles)))
        }
        C::InverseObjectProperties(ax) => {
            let a = Role::named(vocab.intern_role(ax.0.0.as_ref()));
            let b = Role::named(vocab.intern_role(ax.1.0.as_ref()));
            Ok(Some(Axiom::InverseObjectProperties(a, b)))
        }
        C::ObjectPropertyDomain(ax) => {
            let role = convert_object_property(&ax.ope, vocab)?;
            let domain = ce_or_skip!(convert_class_expression(&ax.ce, vocab, pool));
            Ok(Some(Axiom::ObjectPropertyDomain { role, domain }))
        }
        C::ObjectPropertyRange(ax) => {
            let role = convert_object_property(&ax.ope, vocab)?;
            let range = ce_or_skip!(convert_class_expression(&ax.ce, vocab, pool));
            Ok(Some(Axiom::ObjectPropertyRange { role, range }))
        }
        C::FunctionalObjectProperty(ax) => Ok(Some(Axiom::FunctionalRole(
            convert_object_property(&ax.0, vocab)?,
        ))),
        C::InverseFunctionalObjectProperty(ax) => {
            let role = convert_object_property(&ax.0, vocab)?;
            // #149: `InverseFunctional(p⁻)` IS `Functional(p)` — the
            // characteristics SWAP across polarity (see the identity table on
            // `expand_role_characteristics`). Normalize here so every consumer
            // (the unconditional `≤1` GCI, the saturator's FunctionalRole
            // bitset, `abox_check` P5, the fragment gates) sees the standard
            // spelling. Without this the axiom sat behind
            // `inv_func_merge_consumable` and was silently inert on any
            // ABox-free ontology: `A` reported satisfiable with `dropped`
            // empty. Cost profile after normalization is identical to the
            // user having written `FunctionalObjectProperty(:p)`.
            //
            // `Functional(p⁻)` is deliberately NOT normalized to
            // `InverseFunctionalRole(p)`: today it converts to
            // `FunctionalRole(p⁻)` whose `≤1 p⁻` GCI is emitted
            // UNCONDITIONALLY and is measured correct — rerouting it through
            // the gated inverse-functional arm would regress it.
            if role.is_inverse() {
                Ok(Some(Axiom::FunctionalRole(role.flip())))
            } else {
                Ok(Some(Axiom::InverseFunctionalRole(role)))
            }
        }
        C::ReflexiveObjectProperty(ax) => Ok(Some(Axiom::ReflexiveRole(convert_object_property(
            &ax.0, vocab,
        )?))),
        C::IrreflexiveObjectProperty(ax) => Ok(Some(Axiom::IrreflexiveRole(
            convert_object_property(&ax.0, vocab)?,
        ))),
        C::SymmetricObjectProperty(ax) => Ok(Some(Axiom::SymmetricRole(convert_object_property(
            &ax.0, vocab,
        )?))),
        C::AsymmetricObjectProperty(ax) => Ok(Some(Axiom::AsymmetricRole(
            convert_object_property(&ax.0, vocab)?,
        ))),
        C::TransitiveObjectProperty(ax) => Ok(Some(Axiom::TransitiveRole(
            convert_object_property(&ax.0, vocab)?,
        ))),

        // ── ABox ────────────────────────────────────────────────────────
        C::ClassAssertion(ax) => {
            let class = ce_or_skip!(convert_class_expression(&ax.ce, vocab, pool));
            let individual = convert_individual(&ax.i, vocab)?;
            Ok(Some(Axiom::ClassAssertion { class, individual }))
        }
        C::ObjectPropertyAssertion(ax) => {
            let role = convert_object_property(&ax.ope, vocab)?;
            let subject = convert_individual(&ax.from, vocab)?;
            let object = convert_individual(&ax.to, vocab)?;
            Ok(Some(Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            }))
        }
        C::NegativeObjectPropertyAssertion(ax) => {
            let role = convert_object_property(&ax.ope, vocab)?;
            let subject = convert_individual(&ax.from, vocab)?;
            let object = convert_individual(&ax.to, vocab)?;
            Ok(Some(Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            }))
        }
        // #538: one individual left after `set_operands::canonical` (`SameIndividual(a a)`,
        // `DifferentIndividuals(a a)`) says nothing; it is interned, so it stays an
        // individual of the ontology.
        C::SameIndividual(ax) => {
            let inds = convert_individuals(&ax.0, vocab)?;
            Ok((inds.len() >= 2).then_some(Axiom::SameIndividual(inds)))
        }
        C::DifferentIndividuals(ax) => {
            let inds = convert_individuals(&ax.0, vocab)?;
            Ok((inds.len() >= 2).then_some(Axiom::DifferentIndividuals(inds)))
        }

        // ── DataPropertyAssertion: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // When the gate is ON, lower `dp(from, to)` to a `ClassAssertion` via
        // the DKey reduction (`∃dp.DKey(point v)` — the individual is then a
        // member of that concept). When the gate is OFF, or the literal is an
        // unrecognized datatype, drop silently (sound under-approximation).
        C::DataPropertyAssertion(ax) if data_properties_enabled() => {
            // xsd:float is now handled with f32-precision parsing (same-f32
            // lexicals → same DKey IRI) so the drop guard is no longer needed.
            // xsd:double is f64-exact. Both flow through data_point_some.
            match data_point_some(ax.dp.0.as_ref(), &ax.to, vocab, pool) {
                Some(class) => {
                    let individual = convert_individual(&ax.from, vocab)?;
                    Ok(Some(Axiom::ClassAssertion { class, individual }))
                }
                // unrecognized literal datatype — drop (sound), but this is
                // CONTENT (an ABox assertion), so record it (issue #43 review).
                None => Err(ConversionError::UnsupportedDataRange),
            }
        }

        // ── NegativeDataPropertyAssertion: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // Lower `¬dp(from, to)` to a `ClassAssertion` of `¬∃dp.DKey(point v)`:
        // the individual `from` must NOT have the data value `to` for property `dp`.
        // When the gate is OFF, or the literal is an unrecognized datatype, drop
        // silently (sound under-approximation).
        C::NegativeDataPropertyAssertion(ax) if data_properties_enabled() => {
            // xsd:float is now handled with f32-precision parsing so the drop
            // guard is no longer needed.  xsd:double is f64-exact. Both flow
            // through data_point_some.
            match data_point_some(ax.dp.0.as_ref(), &ax.to, vocab, pool) {
                Some(some_concept) => {
                    let class = pool.not(some_concept); // ¬∃dp.DKey(point v)
                    let individual = convert_individual(&ax.from, vocab)?;
                    Ok(Some(Axiom::ClassAssertion { class, individual }))
                }
                // unrecognized literal datatype — drop (sound), but this is
                // CONTENT (an ABox assertion), so record it (issue #43 review).
                None => Err(ConversionError::UnsupportedDataRange),
            }
        }

        // ── SubDataPropertyOf: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // Lower `sub ⊑ sup` (data properties) to a `SubObjectPropertyOf`
        // role-hierarchy axiom by interning both IRIs into the shared role
        // table. When the gate is OFF, falls through to the catch-all Ok(None).
        C::SubDataPropertyOf(ax) if data_properties_enabled() => {
            let sub = SubRolePath::Role(Role::named(vocab.intern_role(ax.sub.0.as_ref())));
            let sup = Role::named(vocab.intern_role(ax.sup.0.as_ref()));
            Ok(Some(Axiom::SubObjectPropertyOf { sub, sup }))
        }

        // ── EquivalentDataProperties: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // Lower an equivalence cluster of data properties to
        // `EquivalentObjectProperties` over the shared role table.
        // When the gate is OFF, falls through to the catch-all Ok(None).
        C::EquivalentDataProperties(ax) if data_properties_enabled() => {
            let roles: Vec<Role> =
                ax.0.iter()
                    .map(|dp| Role::named(vocab.intern_role(dp.0.as_ref())))
                    .collect();
            // #538: one property left after `set_operands::canonical` says nothing.
            Ok((roles.len() >= 2).then_some(Axiom::EquivalentObjectProperties(roles)))
        }

        // ── DisjointDataProperties: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // Disjoint(dp,dq) → DisjointObjectProperties on the dp-roles (gate-ON).
        // When the gate is OFF, falls through to the catch-all Ok(None).
        C::DisjointDataProperties(ax) if data_properties_enabled() => {
            let roles: Vec<Role> =
                ax.0.iter()
                    .map(|dp| Role::named(vocab.intern_role(dp.0.as_ref())))
                    .collect();
            // #538: as for `EquivalentDataProperties`.
            Ok((roles.len() >= 2).then_some(Axiom::DisjointObjectProperties(roles)))
        }
        // ── FunctionalDataProperty: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // Functional(dp) → FunctionalRole(dp-role): ≤1 value via functional-merge (gate-ON).
        // When the gate is OFF, falls through to the catch-all Ok(None).
        C::FunctionalDataProperty(ax) if data_properties_enabled() => {
            let dp = &ax.0;
            let role = Role::named(vocab.intern_role(dp.0.as_ref()));
            Ok(Some(Axiom::FunctionalRole(role)))
        }
        // ── DataPropertyDomain: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // DataPropertyDomain(dp,C) → ObjectPropertyDomain on the dp-role (gate-ON).
        // When the gate is OFF, falls through to the catch-all Ok(None).
        C::DataPropertyDomain(ax) if data_properties_enabled() => {
            let role = Role::named(vocab.intern_role(ax.dp.0.as_ref()));
            let domain = ce_or_skip!(convert_class_expression(&ax.ce, vocab, pool));
            Ok(Some(Axiom::ObjectPropertyDomain { role, domain }))
        }
        // ── DataPropertyRange: gated lowering (RUSTDL_DATA_PROPERTIES) ──
        // DataPropertyRange(dp,R) → ObjectPropertyRange with DKey(R) filler (gate-ON).
        // When the gate is OFF, or the range is unrecognized, drop silently (sound).
        C::DataPropertyRange(ax) if data_properties_enabled() => {
            // #314: a `rdfs:Literal` range is trivially true, so nothing is lost.
            // Emitting `ObjectPropertyRange(p, ⊤)` instead cost the ABox pre-check
            // 0.13 → 4.5 s on `ore_ont_1555` for no information.
            if crate::data_axioms::is_rdfs_literal(&ax.dr) {
                return Ok(None);
            }
            // xsd:float is now handled with f32-precision parsing (separate
            // `f:` bucket) so the drop guard is no longer needed.
            //
            // DataIntersectionOf: fold to a single range. An empty intersection is the
            // range ⊥ ("p has no value"), exact, as an empty integer or string range
            // already lowers through `data_range_dkey` (#635, #722 PR2a). It used to
            // drop (#722 PR4).
            if let Some(intersection) = parse_data_intersection_dkey(&ax.dr) {
                return match intersection {
                    DataIntersectionDkey::Bucket(b) => {
                        let iri = bucket_to_dkey_iri(b);
                        let role = Role::named(vocab.intern_role(ax.dp.0.as_ref()));
                        let range = pool.atomic(vocab.intern_class(&iri));
                        Ok(Some(Axiom::ObjectPropertyRange { role, range }))
                    }
                    DataIntersectionDkey::Empty => {
                        let role = Role::named(vocab.intern_role(ax.dp.0.as_ref()));
                        Ok(Some(Axiom::ObjectPropertyRange {
                            role,
                            range: pool.bot(),
                        }))
                    }
                };
            }
            // DataComplementOf: DataPropertyRange(p, DataComplementOf(r)) →
            // ObjectPropertyRange(role, ¬DKey(r)). Semantics: every value on
            // the role must lie outside r. Drop on composite inner (sound).
            if let DataRange::DataComplementOf(inner) = &ax.dr {
                return match data_range_dkey(inner, ax.dp.0.as_ref(), vocab, pool) {
                    Some((role, range)) => Ok(Some(Axiom::ObjectPropertyRange {
                        role,
                        range: pool.not(range),
                    })),
                    // unrecognized inner → drop (sound), but CONTENT — record it.
                    None => Err(ConversionError::UnsupportedDataRange),
                };
            }
            match data_range_dkey(&ax.dr, ax.dp.0.as_ref(), vocab, pool) {
                Some((role, range)) => Ok(Some(Axiom::ObjectPropertyRange { role, range })),
                // unrecognized range → drop (sound), but CONTENT — record it.
                None => Err(ConversionError::UnsupportedDataRange),
            }
        }

        // ── Data property / datatype CONTENT axioms: dropped when the
        // `RUSTDL_DATA_PROPERTIES` gate is OFF (or, for `DatatypeDefinition`,
        // unconditionally — there is no gated lowering for it). Sound
        // under-approximation (see the DeclareDataProperty / DeclareDatatype
        // block above for the rationale), but unlike a bare declaration these
        // are reasoning-load-bearing axioms, so issue #43's review requires
        // recording the drop rather than silently swallowing it.
        #[allow(clippy::match_same_arms)]
        C::SubDataPropertyOf(_)
        | C::EquivalentDataProperties(_)
        | C::DisjointDataProperties(_)
        | C::DataPropertyDomain(_)
        | C::DataPropertyRange(_)
        | C::FunctionalDataProperty(_)
        | C::DatatypeDefinition(_)
        | C::DataPropertyAssertion(_)
        | C::NegativeDataPropertyAssertion(_) => Err(ConversionError::UnsupportedDataRange),

        // Ontology-level string keys are handled in keys::lower. Report other keys.
        C::HasKey(_) => Err(ConversionError::UnsupportedAxiom { kind: "HasKey" }),

        // `convert_ontology` rewrites rules into axioms first (`crate::rules`), as a rule
        // means nothing without the ontology's individuals. A rule converted on its own is
        // refused, never skipped (#557).
        C::Rule(_) => Err(ConversionError::UnsupportedAxiom { kind: "SWRL" }),

        // ── Imports: not resolved, and RECORDED as dropped (#579) ──
        // Neither the CLI nor the reasoner loads an imported ontology, so its
        // axioms are missing from what we reason with. Until #579 this was
        // `Ok(None)` with the metadata above, and a pure-EL file importing
        // anything still read `completeness_guaranteed: true`. Recording it as
        // `"Import: unsupported axiom (unresolved import)"` turns every claim that
        // reads `dropped` false. Answers do not change. A caller that has merged
        // the import closure (Protégé's plugin writes a fresh flattened ontology,
        // so it carries no `Import`) should also remove the declarations.
        C::Import(_) => Err(ConversionError::UnsupportedAxiom {
            kind: "unresolved import",
        }),
    }
}

/// Stable discriminant name for the axiom-carrying `Component` variants that
/// can be dropped (i.e. can make [`convert_component`] return `Err`). Used
/// only to build the [`drop_label`] diagnostic string — never affects
/// reasoning. The `_ => "Other"` fallback keeps this sound (just a coarser
/// label) for any variant not spelled out here.
fn component_kind<A: ForIRI>(c: &Component<A>) -> &'static str {
    use Component as C;
    match c {
        C::SubClassOf(_) => "SubClassOf",
        C::EquivalentClasses(_) => "EquivalentClasses",
        C::DisjointClasses(_) => "DisjointClasses",
        C::DisjointUnion(_) => "DisjointUnion",
        C::ClassAssertion(_) => "ClassAssertion",
        C::ObjectPropertyAssertion(_) => "ObjectPropertyAssertion",
        C::NegativeObjectPropertyAssertion(_) => "NegativeObjectPropertyAssertion",
        C::ObjectPropertyDomain(_) => "ObjectPropertyDomain",
        C::ObjectPropertyRange(_) => "ObjectPropertyRange",
        C::SubObjectPropertyOf(_) => "SubObjectPropertyOf",
        C::EquivalentObjectProperties(_) => "EquivalentObjectProperties",
        C::DisjointObjectProperties(_) => "DisjointObjectProperties",
        C::HasKey(_) => "HasKey",
        C::DataPropertyDomain(_) => "DataPropertyDomain",
        C::DataPropertyRange(_) => "DataPropertyRange",
        C::DataPropertyAssertion(_) => "DataPropertyAssertion",
        C::NegativeDataPropertyAssertion(_) => "NegativeDataPropertyAssertion",
        C::SubDataPropertyOf(_) => "SubDataPropertyOf",
        C::EquivalentDataProperties(_) => "EquivalentDataProperties",
        C::DisjointDataProperties(_) => "DisjointDataProperties",
        C::FunctionalDataProperty(_) => "FunctionalDataProperty",
        C::DatatypeDefinition(_) => "DatatypeDefinition",
        C::Rule(_) => "Rule",
        C::Import(_) => "Import",
        _ => "Other",
    }
}

/// `"<component>: <reason>"` — the diagnostic kind label recorded in
/// [`crate::DroppedAxioms`] for a component that [`convert_component`]
/// dropped (returned `Err` for).
fn drop_label<A: ForIRI>(c: &Component<A>, e: &ConversionError) -> String {
    let comp = component_kind(c);
    match e {
        ConversionError::UnsupportedDataRange => format!("{comp}: unsupported data range"),
        ConversionError::AnonymousIndividual => format!("{comp}: anonymous individual"),
        ConversionError::UnsupportedConcept { kind } => {
            format!("{comp}: unsupported concept ({kind})")
        }
        ConversionError::UnsupportedAxiom { kind } => format!("{comp}: unsupported axiom ({kind})"),
        // Raised for the whole ontology before any component is converted, never per
        // component; labelled anyway so the match stays exhaustive.
        ConversionError::TooDeep { .. } => format!("{comp}: nested too deep"),
    }
}

/// #722: convert the rewrite of a rejected component (see `string_facets`). Returns
/// `false`, changing nothing, when no part of it converts: the caller then drops the
/// original as before. Otherwise keeps every part that converts and records the
/// component in `dropped` unless the rewrite was exact (definitions substituted, nothing
/// weakened, every part kept), so `completeness_guaranteed` stays false (D10). When a
/// part was lost (a split equivalence whose other direction still drops), the #180
/// salvage of the original runs too (#723 review F1): the kept parts need not cover the
/// necessary conjuncts the salvage keeps.
fn apply_facet_rewrite<A: ForIRI>(
    original: &Component<A>,
    rw: &crate::string_facets::Rewrite<A>,
    out: &mut InternalOntology,
    salvage: bool,
) -> Option<bool> {
    let mut kept = Vec::new();
    let mut lost = false;
    for c in &rw.components {
        match convert_component(c, &mut out.vocabulary, &mut out.concepts) {
            Ok(Some(ax)) => kept.push(ax),
            Ok(None) => {}
            Err(_) => lost = true,
        }
    }
    if kept.is_empty() {
        return None;
    }
    out.axioms.extend(kept);
    if lost && salvage {
        let salvaged =
            salvage_necessary_conjuncts(original, &mut out.vocabulary, &mut out.concepts);
        out.axioms.extend(salvaged);
    }
    let kind = component_kind(original);
    if rw.weakened {
        out.dropped
            .record(format!("{kind}: {}", rw.approximated_label()));
    } else if lost {
        out.dropped
            .record(format!("{kind}: partially kept (split equivalence)"));
    }
    // Kept exactly: nothing weakened and nothing lost.
    Some(!rw.weakened && !lost)
}

/// #180: when a class axiom is dropped because part of it cannot be converted,
/// keep the parts that are entailed on their own. Default ON;
/// `RUSTDL_SALVAGE_DROPPED_CONJUNCTS=0` drops the whole axiom as before.
#[must_use]
pub fn salvage_dropped_conjuncts_enabled() -> bool {
    std::env::var_os("RUSTDL_SALVAGE_DROPPED_CONJUNCTS").is_none_or(|v| v != "0")
}

/// The top-level conjuncts of `ce`, with nested intersections flattened.
fn top_level_conjuncts<A: ForIRI>(ce: &ClassExpression<A>) -> Vec<&ClassExpression<A>> {
    match ce {
        ClassExpression::ObjectIntersectionOf(xs) => {
            xs.iter().flat_map(top_level_conjuncts).collect()
        }
        _ => vec![ce],
    }
}

/// The NECESSARY-side consequences of a class axiom that [`convert_component`]
/// dropped, for the conjuncts that do convert.
///
/// * `SubClassOf(C, X₁ ⊓ … ⊓ Xₙ)` with `C` convertible: `C ⊑ Xᵢ` for every
///   convertible `Xᵢ`.
/// * `EquivalentClasses(M₁ … Mₖ)`: the convertible members stay equivalent, and
///   for every member `Mⱼ = X₁ ⊓ … ⊓ Xₙ` that does not convert, every convertible
///   member is subsumed by each convertible `Xᵢ`.
///
/// **Sound because it only weakens a right-hand side**: `C ⊑ X ⊓ U` entails
/// `C ⊑ X` whatever `U` is. Nothing is ever kept on a LEFT side, where dropping
/// a conjunct would strengthen the axiom: a `SubClassOf` whose subclass does not
/// convert yields nothing, and the sufficient direction of an equivalence
/// (`X ⊓ U ⊑ C`) is never kept. The axiom is still counted in `dropped`, because
/// part of it is still lost.
///
/// `ore_ont_14379` lost `ObservationEvent ⊑ Event` this way: one conjunct of
/// `ObservationEvent ≡ Event ⊓ … ⊓ ∀usingStrictOrder.xsd:boolean` has an
/// unsupported data range, so the whole equivalence was dropped.
pub(crate) fn salvage_necessary_conjuncts<A: ForIRI>(
    c: &Component<A>,
    vocab: &mut Vocabulary,
    pool: &mut ConceptPool,
) -> Vec<Axiom> {
    let mut out = Vec::new();
    match c {
        Component::SubClassOf(ax) => {
            let Ok(sub) = convert_class_expression(&ax.sub, vocab, pool) else {
                return out;
            };
            for k in top_level_conjuncts(&ax.sup) {
                if let Ok(sup) = convert_class_expression(k, vocab, pool) {
                    out.push(Axiom::SubClassOf { sub, sup });
                }
            }
        }
        Component::EquivalentClasses(ax) => {
            let mut whole: Vec<ConceptId> = Vec::new();
            let mut partial: Vec<&ClassExpression<A>> = Vec::new();
            for m in &ax.0 {
                match convert_class_expression(m, vocab, pool) {
                    Ok(id) => whole.push(id),
                    Err(_) => partial.push(m),
                }
            }
            for m in partial {
                for k in top_level_conjuncts(m) {
                    if let Ok(sup) = convert_class_expression(k, vocab, pool) {
                        for &sub in &whole {
                            out.push(Axiom::SubClassOf { sub, sup });
                        }
                    }
                }
            }
            if whole.len() >= 2 {
                out.push(Axiom::EquivalentClasses(whole));
            }
        }
        _ => {}
    }
    out
}

/// Sort `convert_ontology`'s components by a fixed-seed HASH (tie-broken by the full
/// `Ord`) instead of by the derived `Ord` directly. **Default OFF**, `=1` opts in.
///
/// The figures below are from before the sort by rank keys (`component_order.rs`), which keeps
/// today's order and takes most of this gain.
///
/// **What it buys.** `components.sort()` was the single hottest frame in the front end on
/// large inputs — a frame-pointer profile attributes **12.34%** of `ore_ont_10926`'s whole
/// run and 7.60% of `ore_ont_9768`'s to `ClassExpression::partial_cmp` reached from it,
/// because the derived `Ord` recurses `Component` → `ClassExpression` → `Rc<str>` and ends
/// in `memcmp`. Hashing is O(n) and the compares become `u64`.
///
/// **Why it is OFF rather than default.** The sort exists to pin determinism —
/// `SetOntology` is a `HashSet`, so this ordering fixes the
/// `intern_class`/`intern_role`/`intern_individual` sequence and hence every
/// `ClassId`/`RoleId`/`ConceptId`. A hash order is equally deterministic but **different**,
/// so it reassigns those ids. That is observable downstream anywhere a tie breaks by id,
/// and #59 established that output order is load-bearing for this project's
/// byte-comparison gates. Two further caveats a flip would have to answer:
///
/// * `DefaultHasher` is not guaranteed stable across rustc versions, so ids could shift on
///   a toolchain bump — today's structural order does not.
/// * The tiebreak keeps it a total order under collision, but a collision-heavy input pays
///   the deep compare anyway.
///
/// **BOTH WERE MEASURED (2026-08-23). It wins, and it still stays OFF.**
///
/// Win, `convert_ms` OFF → ON: `ore_ont_10926` 12,507 → 8,140 (**1.54×**), `ore_ont_9768`
/// 503 → 450 (1.12×), `ore_ont_9674` 7,887 → 7,637 (1.03×), `ore_ont_3524` 15,483 →
/// 15,162 (1.02×). The large win is on the comparison-heavy input, as predicted; `3524`
/// barely moves because its conversion cost is the told-table axiom scan, not this sort.
///
/// **Why it stays OFF — the differential found a real effect, not a cosmetic one.** On
/// `sio` the ANSWERS are identical (direct rows set-equal 1,616 = 1,616 with 0 on either
/// side; equivalence groups and unsatisfiable sets equal) but the completeness SIGNAL is
/// not: `incomplete` goes **`false` → `true`**. The reordering changes which pairs are
/// probed in which order, and one then hits a per-pair deadline that it previously did
/// not. So this is not "a different but equivalent canonical order" — it perturbs the
/// search, and the answer set matching on this fixture is luck rather than a guarantee.
/// A wall measurement alone would have shipped that.
///
/// To make it default one would have to show the perturbation cannot lose rows — e.g. a
/// corpus-scale ΔMISSED arm at a non-truncating budget, plus an argument for why a
/// deadline-sensitive reordering is acceptable at all. Until then the 1.54× is available
/// opt-in for conversion-bound batch work where `incomplete` is not being relied on.
fn convert_hash_sort_enabled() -> bool {
    std::env::var_os("RUSTDL_CONVERT_HASH_SORT").is_some_and(|v| v == "1")
}

thread_local! {
    /// #760: whether [`datetime_shadow`] adds its demand (see there).
    static DTS_SHADOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// #759: whether the ontology being converted mentions a
    /// [`PARTIAL_NON_MAP_DATATYPES`] member (see [`record_partial_datatype_use`]).
    static PARTIAL_DATATYPE_SEEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Review F1: datatypes defined through a [`PARTIAL_NON_MAP_DATATYPES`] member.
    static PARTIAL_ALIASES: std::cell::RefCell<PartialAliases> =
        std::cell::RefCell::new(PartialAliases::new());
    /// The deadline [`convert_ontology_with_deadline`] polls, and whether it fired.
    /// Thread-local so the heavy passes keep their signatures; conversion runs on
    /// one thread.
    static CONVERT_DEADLINE: std::cell::Cell<Option<std::time::Instant>> =
        const { std::cell::Cell::new(None) };
    static CONVERT_CUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Test hook: polls left before the cut, and polls made. `None` = no hook.
    static CONVERT_POLLS_LEFT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    static CONVERT_POLLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the active conversion deadline has passed (#162). Latches: once it
/// returns `true` it keeps returning `true` for the rest of the conversion, so
/// every later pass is skipped consistently. Always `false` outside
/// [`convert_ontology_with_deadline`]. Reads the clock, so call it per outer
/// iteration, not per pair.
pub(crate) fn conversion_cut() -> bool {
    if CONVERT_CUT.get() {
        return true;
    }
    CONVERT_POLLS.set(CONVERT_POLLS.get() + 1);
    if let Some(left) = CONVERT_POLLS_LEFT.get() {
        if left == 0 {
            CONVERT_CUT.set(true);
            return true;
        }
        CONVERT_POLLS_LEFT.set(Some(left - 1));
        return false;
    }
    let cut = CONVERT_DEADLINE
        .get()
        .is_some_and(|d| std::time::Instant::now() >= d);
    if cut {
        CONVERT_CUT.set(true);
    }
    cut
}

/// [`convert_ontology`], stopping at `deadline` (#162). Returns the ontology and
/// whether the deadline cut it short.
///
/// A cut conversion is a SUBSET of what the full one produces. The main loop
/// stops converting components, the loops in the `DKey` seeding stop, and every
/// later derivation pass is skipped. Each of those only adds entailed axioms or
/// rewrites one into an equivalent form, so the result is a weaker ontology:
/// reasoning over it can miss entailments but never invent one. The final sort
/// still runs.
///
/// # Errors
///
/// As [`convert_ontology`].
pub fn convert_ontology_with_deadline<A: ForIRI>(
    src: &SetOntology<A>,
    deadline: Option<std::time::Instant>,
) -> Result<(InternalOntology, bool), ConversionError> {
    let _reset = ConvertCutState::arm(deadline, None);
    let out = convert_ontology(src)?;
    Ok((out, CONVERT_CUT.get()))
}

/// Test hook for [`convert_ontology_with_deadline`]: cut at the `(polls + 1)`-th
/// deadline poll instead of at a time, so a test can land the cut at a chosen
/// point deterministically. Returns the ontology, whether it was cut, and how
/// many polls were made.
///
/// # Errors
///
/// As [`convert_ontology`].
#[doc(hidden)]
pub fn convert_ontology_cut_after_polls<A: ForIRI>(
    src: &SetOntology<A>,
    polls: usize,
) -> Result<(InternalOntology, bool, usize), ConversionError> {
    let _reset = ConvertCutState::arm(None, Some(polls));
    let out = convert_ontology(src)?;
    Ok((out, CONVERT_CUT.get(), CONVERT_POLLS.get()))
}

/// Sets the thread-local cut state for one conversion and clears it on drop,
/// including on an error return or a panic.
struct ConvertCutState;

impl ConvertCutState {
    fn arm(deadline: Option<std::time::Instant>, polls: Option<usize>) -> Self {
        CONVERT_DEADLINE.set(deadline);
        CONVERT_POLLS_LEFT.set(polls);
        CONVERT_POLLS.set(0);
        CONVERT_CUT.set(false);
        Self
    }
}

impl Drop for ConvertCutState {
    fn drop(&mut self) {
        CONVERT_DEADLINE.set(None);
        CONVERT_POLLS_LEFT.set(None);
        CONVERT_CUT.set(false);
    }
}

/// Convert an entire horned-owl [`SetOntology`] into an [`InternalOntology`].
///
/// Issue #43: a component that `convert_component` can't lower no longer
/// aborts the whole conversion. Its error is recorded (via [`drop_label`])
/// into the returned ontology's [`InternalOntology::dropped`] tally instead,
/// and conversion continues with the remaining components — a sound
/// under-approximation (a dropped axiom can only make the resulting KB
/// weaker, never introduce a false entailment). horned-owl iterates a
/// `HashSet`, so the components arrive in HashMap-iteration order (different
/// between processes). Two stabilizations make every downstream pass —
/// vocabulary interning, absorption, saturation, the tableau search —
/// deterministic across runs:
///
/// 1. Sort components by their derived `Ord` *before* lowering, so the
///    sequence of `intern_class` / `intern_role` / `intern_individual`
///    calls is reproducible. This pins `ClassId` / `RoleId` /
///    `IndividualId` assignment (and therefore every `ConceptId` derived
///    from them) to a single canonical order across runs.
/// 2. Sort the lowered axiom list afterwards. Step 1 already guarantees
///    a deterministic sequence given a stable component order, but
///    sorting the output too keeps the contract explicit and survives
///    any future change to lowering that might shuffle ordering.
///
/// Same input → same axiom vector → reproducible reasoning behaviour and
/// timings.
pub fn convert_ontology<A: ForIRI>(
    src: &SetOntology<A>,
) -> Result<InternalOntology, ConversionError> {
    // #699: measured without recursing; too deep is an error, not an overflow. The rest
    // runs on a stack sized for the depth, for horned-owl's derived impls (the sort's
    // `Ord`, `Clone`, `Drop`), which cannot move to a new segment the way the recursive
    // passes do through `nesting::deep`.
    let depth = crate::nesting::nesting_depth(src);
    let limit = crate::nesting::max_nesting();
    if depth > limit {
        return Err(ConversionError::TooDeep { depth, limit });
    }
    crate::nesting::with_stack_for_depth(depth, || convert_ontology_inner(src))
}

/// Convert `src` with its SWRL rules rewritten into axioms (see [`crate::rules`]).
fn convert_ontology_inner<A: ForIRI>(
    src: &SetOntology<A>,
) -> Result<InternalOntology, ConversionError> {
    let Some(lowered) = crate::rules::lower(src) else {
        return convert_rule_free(src, Vocabulary::new());
    };
    // First, so that whatever a conversion leaves in thread-locals is the full ontology's.
    let mut plain = (lowered.beside || lowered.check.is_some())
        .then(|| convert_rule_free(&lowered.plain, Vocabulary::new()))
        .transpose()?;
    // Seeded with its vocabulary, so that an id means the same in both: `realize` reads the
    // classification of the one with the ids of the other.
    let vocabulary = plain
        .as_ref()
        .map_or_else(Vocabulary::new, |plain| plain.vocabulary.clone());
    let shared = u32::try_from(vocabulary.num_classes()).expect("fits u32");
    let defined = lowered
        .check
        .as_ref()
        .and_then(|c| c.defined(&lowered.plain))
        .map(|o| convert_rule_free(&o, vocabulary.clone()))
        .transpose()?;
    let mut out = convert_rule_free(&lowered.ontology, vocabulary)?;
    out.rules = lowered.summary;
    out.concepts.common_class = out.vocabulary.class_id(&crate::rules::named_class_iri());
    // A cut conversion need not hold every axiom of the ontology.
    if let Some(mut plain) = plain.take_if(|_| !conversion_cut()) {
        plain.rules = lowered.summary;
        for reason in &lowered.dropped {
            plain.dropped.record(reason.clone());
        }
        let plain = std::sync::Arc::new(plain);
        let on = defined.map_or_else(|| plain.clone(), std::sync::Arc::new);
        out.rule_check = lowered
            .check
            .and_then(|c| c.converted(on, out.axioms.len(), shared))
            .map(std::sync::Arc::new);
        if lowered.beside {
            out.beside = Some(plain);
            let ids = lowered.beside_except.iter();
            out.beside_except = ids.filter_map(|c| out.vocabulary.class_id(&c.0)).collect();
        }
    }
    for reason in lowered.dropped {
        out.dropped.record(reason);
    }
    Ok(out)
}

fn convert_rule_free<A: ForIRI>(
    src: &SetOntology<A>,
    vocabulary: Vocabulary,
) -> Result<InternalOntology, ConversionError> {
    convert_part(Part(&src.iter().collect::<Vec<_>>()), vocabulary)
}

/// [`convert_ontology`] of these axioms, without a copy of them. They must have no SWRL rule, as
/// those are rewritten first.
/// No axiom may be listed twice: the counts of what was dropped or collapsed are per entry.
///
/// # Errors
///
/// As [`convert_ontology`].
///
/// # Panics
///
/// If there is a rule.
pub fn convert_axioms<A: ForIRI>(
    src: &[&AnnotatedComponent<A>],
) -> Result<InternalOntology, ConversionError> {
    let rule = |ac: &&AnnotatedComponent<A>| matches!(ac.component, Component::Rule(_));
    assert!(!src.iter().any(rule), "a rule is not rewritten");
    let depth = (src
        .iter()
        .map(|ac| crate::nesting::component_depth(&ac.component)))
    .max();
    let (depth, limit) = (depth.unwrap_or(0), crate::nesting::max_nesting());
    if depth > limit {
        return Err(ConversionError::TooDeep { depth, limit });
    }
    crate::nesting::with_stack_for_depth(depth, || convert_part(Part(src), Vocabulary::new()))
}

fn convert_part<A: ForIRI>(
    src: Part<'_, '_, A>,
    vocabulary: Vocabulary,
) -> Result<InternalOntology, ConversionError> {
    // #722 PR2a: relations between string-language keys charge one budget per
    // conversion, on the thread that runs it (conversion is sequential).
    crate::string_lang::begin_conversion();
    // #760: on for this ontology's conversion only, so a later conversion on the thread
    // (a query's class expression) never sees a stale value.
    let (cardinality, partial) = datatype_prescan(src);
    DTS_SHADOW.set(cardinality);
    PARTIAL_DATATYPE_SEEN.set(partial);
    let body = convert_ontology_body(src, vocabulary);
    DTS_SHADOW.set(false);
    PARTIAL_DATATYPE_SEEN.set(false);
    PARTIAL_ALIASES.set(PartialAliases::new());
    let mut out = body?;
    if crate::string_lang::conversion_was_cut() {
        out.dropped
            .record(crate::string_lang::STRING_LANG_DROP_KIND.to_string());
    }
    Ok(out)
}

fn convert_ontology_body<'a, A: ForIRI + 'a>(
    src: impl Components<'a, A>,
    vocabulary: Vocabulary,
) -> Result<InternalOntology, ConversionError> {
    // #162: a deadline that has already passed converts nothing. Checked before
    // the sort, which on large ontologies is itself seconds of comparisons.
    if conversion_cut() {
        return Ok(InternalOntology::new());
    }
    // #538: the operands of n-ary axioms are a set. Each component is canonicalised
    // (repeated operands removed, see `set_operands`) BEFORE the sort, so an ontology
    // that repeats an operand converts to exactly the IR of the one that does not.
    // Changed components live in `canonical`; the rest stay borrowed from `src`.
    let mut collapsed = crate::CollapsedOperands::default();
    let mut canonical: Vec<AnnotatedComponent<A>> = Vec::new();
    let mut components: Vec<&AnnotatedComponent<A>> = Vec::new();
    for ac in src {
        match crate::set_operands::canonical(&ac.component) {
            None => components.push(ac),
            Some(component) => {
                collapsed.record(&component);
                canonical.push(AnnotatedComponent {
                    component,
                    ann: ac.ann.clone(),
                });
            }
        }
    }
    components.extend(canonical.iter());
    // The order is the components' derived `Ord`. It decides every id that conversion
    // hands out, and through them the order of the output, so it must not change.
    // `component_order::sort` gives the same order as `components.sort_unstable()`. It
    // compares rank keys first, because the derived comparison is expensive: it recurses
    // `Component` → `ClassExpression` → IRI and ends in a `memcmp` of strings that share
    // long prefixes. The choice of sorting algorithm does not matter (`sort` against
    // `sort_unstable`: no difference measured); the comparisons are the cost.
    if convert_hash_sort_enabled() {
        // Sort by a FIXED-SEED hash, tie-broken by the full `Ord`. Deterministic (the
        // tiebreak makes it a total order even under hash collision) and far cheaper:
        // O(n) hashing plus O(n log n) `u64` compares, versus O(n log n) deep recursive
        // `Component` → `ClassExpression` → `Rc<str>` comparisons.
        //
        // `DefaultHasher::new()` is fixed-seed (unlike `RandomState`), so this is stable
        // run to run. It is NOT guaranteed stable across rustc versions — see the flag's
        // doc for why that matters and why this is opt-in.
        let mut keyed: Vec<(u64, &AnnotatedComponent<A>)> = components
            .iter()
            .map(|c| {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (*c).hash(&mut h);
                (h.finish(), *c)
            })
            .collect();
        keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        components = keyed.into_iter().map(|(_, c)| c).collect();
    } else {
        crate::component_order::sort(&mut components);
    }
    // A canonicalised component can equal another one of the set (`DisjointClasses(C D)`
    // next to `DisjointClasses(C C D)`); equal elements are adjacent under either order.
    components.dedup();
    let mut out = InternalOntology::new();
    out.vocabulary = vocabulary;
    out.collapsed_operands = collapsed;
    let salvage = salvage_dropped_conjuncts_enabled();
    // #722: datatype definitions to substitute, and string facets to weaken, in a
    // component conversion rejects (see `string_facets`).
    let facet_rewrite = (crate::string_facets::string_facet_weakening_enabled()
        && data_properties_enabled())
    .then(|| crate::string_facets::Definitions::collect(components.iter().map(|c| &c.component)));
    let keys_lowered = keys::lower(&components, &mut out);
    let mut definitions: Vec<&Component<A>> = Vec::new();
    for (i, ac) in components.into_iter().enumerate() {
        // At `i == 0` this repeats the check before the sort; harmless, and it
        // keeps the poll pattern uniform for the test hook.
        if i % 1024 == 0 && conversion_cut() {
            break;
        }
        if let Some((kind, count)) = crate::rdf::diagnostic(&ac.component) {
            out.dropped.record_count(kind.to_owned(), count);
            continue;
        }
        // #722 PR2a (D10 guard): a component that mentions a defined datatype is
        // converted through its substitution, never on its own, so a definition counts as
        // fully used only if every use went through here. Defensive: no conversion is
        // known to accept a defined datatype on its own today (every use errs and takes
        // the rewrite below), so no test can tell this path from that one; it keeps the
        // `dropped` accounting right if one ever does.
        let pre = facet_rewrite
            .as_ref()
            .filter(|d| !d.is_empty())
            .and_then(|d| crate::string_facets::rewrite(&ac.component, d))
            .filter(|rw| rw.substituted);
        if let (Some(rw), Some(defs)) = (&pre, &facet_rewrite) {
            if let Some(exact) = apply_facet_rewrite(&ac.component, rw, &mut out, salvage) {
                defs.kept(rw, exact);
                record_partial_datatype_use(&ac.component, &mut out.dropped);
                continue;
            }
            defs.taint(&rw.referenced);
        }
        if keys_lowered && matches!(ac.component, Component::HasKey(_)) {
            continue;
        }
        match convert_component(&ac.component, &mut out.vocabulary, &mut out.concepts) {
            Ok(Some(axiom)) => {
                out.axioms.push(axiom);
                record_partial_datatype_use(&ac.component, &mut out.dropped);
            }
            Ok(None) => {} // benign: metadata / annotation / declaration — no reasoning content
            Err(e) => {
                if let Some(defs) = &facet_rewrite {
                    if pre.is_none()
                        && let Some(rw) = crate::string_facets::rewrite(&ac.component, defs)
                    {
                        if let Some(exact) =
                            apply_facet_rewrite(&ac.component, &rw, &mut out, salvage)
                        {
                            defs.kept(&rw, exact);
                            record_partial_datatype_use(&ac.component, &mut out.dropped);
                            continue;
                        }
                        defs.taint(&rw.referenced);
                    }
                    // Labelled after the loop, once every use has been converted.
                    if matches!(ac.component, Component::DatatypeDefinition(_)) {
                        definitions.push(&ac.component);
                        continue;
                    }
                }
                out.dropped.record(drop_label(&ac.component, &e));
                if salvage {
                    let kept = salvage_necessary_conjuncts(
                        &ac.component,
                        &mut out.vocabulary,
                        &mut out.concepts,
                    );
                    out.axioms.extend(kept);
                }
            }
        }
    }
    if let Some(defs) = &facet_rewrite {
        for c in definitions {
            if let Some(label) = defs.label(c) {
                out.dropped.record(label);
            }
        }
    }
    // Phase D4 (2026-06-03): scan for data-axiom patterns the main
    // conversion dropped (DeclareDataProperty, DataMin/Max, Functional,
    // DataPropertyDomain, SubDataPropertyOf, DataSome) and emit derived
    // class-subsumption / unsat axioms. The vocabulary is now fully
    // populated so class IRIs resolve. Sound under-approximation:
    // patterns we don't recognize stay dropped; recognized patterns
    // contribute additional axioms that close specific completeness
    // gaps without changing any other behavior. See
    // crates/owl-dl-core/src/data_axioms.rs for the pattern docs +
    // crates/owl-dl-reasoner/tests/datatype_completeness.rs for the
    // TDD harness.
    let bot_id = out.concepts.bot();
    let top_id = out.concepts.top();
    // We intern atomic concept lookups inside the closure so the pool
    // gets all referenced atomic classes (some may not have been
    // referenced by any axiom that survived ce_or_skip!).
    // RefCell scoped tightly so its borrow on out.concepts ends before
    // out.axioms.extend (which doesn't need it but reads cleaner).
    let derived = if conversion_cut() {
        Vec::new()
    } else {
        let concepts_cell = std::cell::RefCell::new(&mut out.concepts);
        crate::data_axioms::derive_data_axioms(src, &out.vocabulary, top_id, bot_id, |cid| {
            concepts_cell.borrow_mut().atomic(cid)
        })
    };
    out.axioms.extend(derived);
    // Seed told-subsumptions between the synthetic `DKey(range)` filler
    // classes introduced by the integer-facet data lowering above:
    // `DKey(r1) ⊑ DKey(r2)` iff `r1 ⊆ r2` (and `r1` is the sub).
    // This is the ONE missing inference that makes
    // `DataHasValue(p, v) ⊑ DataSomeValuesFrom(p, range)` hold when
    // `v ∈ range` — the property match is handled by CR5 (both lower to
    // `∃p.DKey(...)` on the same role). Sound by construction: every
    // emitted edge is a genuine value-space containment. The `DKey`
    // classes never appear in the reported class list (filtered by
    // `DKEY_IRI_PREFIX` in the reasoner), so these edges add no output
    // noise — they only relay through the existential machinery.
    if !conversion_cut() {
        seed_dkey_subsumptions(&mut out);
    }
    // Disjunctive data-property domains: for `DataPropertyDomain(dp,
    // D₁ ⊔ … ⊔ Dₙ)` (all atomic) and each class `C` using `dp`, emit the
    // bare disjunctive GCI `C ⊑ (D₁ ⊔ … ⊔ Dₙ)`. Sound (`C ⊑ ∃dp.⊤ ⊑ ⊔Dᵢ`).
    // We build the union here because the `ConceptPool` lives on `out`;
    // `data_axioms` only returns the resolved class ids. The bare GCI is
    // then folded to `C ⊑ E` by `derive_disjunction_existentials` below
    // (common told-subsumer) and also case-split natively by the tableau.
    // Closes the SAO/BFO cross-ontology cluster — see
    // `docs/sao-bfo-chain-2026-06-10.md`.
    let domain_unions = if conversion_cut() {
        Vec::new()
    } else {
        crate::data_axioms::derive_data_domain_unions(src, &out.vocabulary)
    };
    for (c_id, disjunct_ids) in domain_unions {
        let sub = out.concepts.atomic(c_id);
        let members: Vec<_> = disjunct_ids
            .into_iter()
            .map(|d| out.concepts.atomic(d))
            .collect();
        let sup = out.concepts.or(members);
        if sub != sup {
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
    }
    // #692: count the restrictions on non-simple roles (outside OWL 2 DL) into
    // `nonsimple_out_of_profile`, and with `RUSTDL_NONSIMPLE_DROP=1` drop them, recorded in
    // `dropped`, before any pass derives from `Functional` or a cardinality.
    if !conversion_cut() {
        crate::nonsimple::flag_out_of_profile_uses(&mut out, crate::nonsimple::drop_enabled());
    }
    // Split a union on the LHS of a subclass axiom into one axiom per disjunct
    // — `(D₁ ⊔ … ⊔ Dₙ) ⊑ C ≡ ⋀ Dᵢ ⊑ C` (sound equivalence). Runs first so
    // both the EL saturator (which drops union-LHS) and the disjunction-
    // existential / told-table passes below see the atomic-LHS form.
    if !conversion_cut() {
        crate::disjunctive_antecedent::split_disjunctive_antecedents(&mut out);
    }
    // #139: `A ⊑ X`, `D ≡ X` (same interned conjuncts) ⟹ `A ⊑ D`, emitted as an
    // atomic axiom so it reaches every engine without a per-pair probe. Runs
    // before the told-table passes below so they see the new edges. Sound
    // (told subsumption + syntactic identity). RUSTDL_TOLD_DEFINITION_MATCH,
    // default ON.
    // #180: `D ≡ C ⊓ ∃R.B ⊓ ∀R.B` with `R` functional ⟹ `C ⊓ ∃R.B ⊑ D`, the
    // `∀`-free sufficient direction the EL saturator can read. Runs before told
    // matching only so both see the same axioms; neither reads the other's output.
    // RUSTDL_FUNCTIONAL_FORALL_DEF, default ON.
    if !conversion_cut() {
        let _ = crate::functional_forall::derive_functional_forall_defs(&mut out);
    }
    if !conversion_cut() {
        let _ = crate::told_definition_match::derive_told_definition_matches(&mut out);
    }
    // Derive `X ⊑ ∃R.C` from `X ⊑ ∃R.(D₁ ⊔ … ⊔ Dₙ)` when the disjuncts
    // share a told-subsumer C (sound under-approximation; feeds the EL
    // saturator a case-split it otherwise drops). Runs on the fully
    // populated IR.
    // Pass 1 hands its told tables to pass 2 when it appended nothing, so the
    // immediately-following rebuild is skipped. Behaviour-identical: the tables are
    // reused ONLY when the ontology is provably unchanged, and pass 2 rebuilds
    // otherwise (which is what preserves the intentional dependency noted below —
    // pass 2 must see pass 1's additions).
    let reusable_told = if conversion_cut() {
        None
    } else {
        crate::disjunction_existential::derive_disjunction_existentials(&mut out)
    };
    // SP-A: forced-disjunct over atomic disjunctions. Runs AFTER
    // derive_disjunction_existentials so it sees the common-subsumer axioms that
    // pass adds (richer told tables ⟹ more forcings). Sound; atomic-only.
    if !conversion_cut() {
        crate::approx_saturation::derive_forced_disjuncts_with(&mut out, reusable_told);
    }
    // Canonicalize `X ⊑ ¬Y` into `X ⊓ Y ⊑ ⊥` (a logical equivalence). The gates
    // reject `ConceptExpr::Not` outright, so one negated GCI routes an
    // otherwise-EL ontology onto the O(n²) hybrid path; the lowered-⊥ form is
    // in-fragment (Lever 1b) and completely reasoned over by the saturator's
    // ConjunctiveUnsat rule. Runs on the fully populated IR, and BEFORE any NNF
    // view is taken — `nnf_axioms` would already have turned `¬(A ⊓ B)` into an
    // `Or`. Gated RUSTDL_NEG_TO_BOT_GCI (default ON).
    if !conversion_cut() {
        let _ = crate::negation_gci::rewrite_negated_supers(&mut out);
    }
    // HF3: decompose role chains longer than 2 legs into a cascade of
    // 2-leg chains using fresh auxiliary roles, so both the wedge
    // clausifier (which only encodes 2-leg chains) and the main tableau
    // (`collect_chain_axioms`, len==2 only) pick them up. Runs late so the
    // vocabulary is fully populated; allocates aux roles IN the vocabulary
    // so `num_roles()` grows and `build_role_hierarchy` / the engine stay
    // consistent. Sound + additive — see `decompose_long_chains`.
    if !conversion_cut() {
        decompose_long_chains(&mut out);
    }
    // Functional object-property ENFORCEMENT for the tableau + hypertableau
    // wedge. `FunctionalRole(R)` is read by the EL saturator's bitset
    // machinery (classify), but the wedge clausifier DROPS it and the main
    // tableau never sees a `≤1 R` constraint — so consistency / ABox-merge /
    // non-EL paths miss functional-merge clashes. We emit a derived
    // ROLE-TRIGGERED GCI `∃R.⊤ ⊑ ≤1 R` that both engines pick up through
    // existing machinery (the wedge's `Some`-antecedent + `Max`-consequent
    // clausifier; the tableau's `apply_max`). The `FunctionalRole` axiom is
    // KEPT (the saturator still reads it).
    //
    // Inverse-functional (`InverseFunctionalRole(R)`) gets `∃R⁻.⊤ ⊑ ≤1 R⁻` too
    // (`RUSTDL_INVERSE_FUNC_MAX`), but only where `inv_func_merge_consumable` admits it;
    // see that function. (An older note here said the engine could not perform the
    // `≤1 R⁻` merge; that was corrected 2026-08-18.)
    // Propagate functionality ACROSS a declared inverse pair. Runs **AFTER**
    // `derive_functional_max_cardinality`, and the order is load-bearing.
    //
    // It originally ran before, so that a newly-derived functional role also picked up
    // that pass's `∃R.⊤ ⊑ ≤1 R` enforcement GCI. That was measured to be the wrong
    // choice: a 1,920-ontology sweep found **4 ontologies going from 1–5 s to
    // non-terminating** (`ore_ont_16372`, `7532`, `9662`, `9786`), each carrying 76–118
    // inverse pairs and ~21 functional roles, so the derivation marks many roles
    // functional and every one adds a `≤1` constraint for `apply_max` to police.
    // Diagnostic: `ore_ont_7532`'s `role_rules_unguarded` went 80 → 81, and none of the
    // four has a single `ObjectPropertyAssertion`, which rules out the materialisation
    // half as the cause.
    //
    // Running after keeps the cheap win and drops the expensive one: the derived
    // characteristics still reach `abox_check`'s P5 (which reads axioms, not GCIs), while
    // no derived-functional role gains an enforcement GCI. The materialisation half is
    // unaffected because it fires on a role whose functionality is DECLARED, so the `≤1`
    // GCI it needs already exists.
    if !conversion_cut() {
        derive_functional_max_cardinality(&mut out);
        derive_inverse_pair_functionality(&mut out);
    }
    // #539: the bottom roles are empty, and a universal role told empty or negatively
    // asserted is a contradiction. No engine knew either, so conversion states them as
    // axioms every engine already applies (see `top_bottom_roles`). Runs last, on the
    // final role axioms (chain decomposition included), and adds nothing to an ontology
    // that does not mention the built-in property IRIs.
    if !conversion_cut() {
        crate::top_bottom_roles::state_top_bottom_role_semantics(&mut out);
    }
    // #543 (S+F): state the universal-role meaning of the uses that need no fresh
    // symbol; the rest stay flagged (`universal_role_ordinary`). A no-op unless
    // `owl:topObjectProperty` is interned. Data properties are never folded: an IRI used
    // as both (outside OWL 2 DL) would turn a data axiom into a universal consequence.
    let properties = property_iris(src);
    if !conversion_cut()
        && crate::top_bottom_roles::fold_enabled()
        && out
            .vocabulary
            .role_id(crate::top_bottom_roles::OWL_TOP_OBJECT_PROPERTY)
            .is_some()
    {
        crate::top_bottom_roles::fold_universal_role_uses(&mut out, &properties.data);
    }
    // #915. Also after a cut: the axioms converted so far are reasoned with.
    let data = properties.data.iter().map(String::as_str);
    let values = crate::ValueSort::new(&out.vocabulary, data, |p| properties.object.contains(p));
    out.values = std::sync::Arc::new(values);
    out.axioms.sort();
    Ok(out)
}

/// #759: datatypes outside the OWL 2 datatype map (Structural Specification §4) that
/// conversion still keeps and reasons with, each with the `dropped` label every axiom
/// using it gets, so an answer that rests on one is never certified (D10). Every other
/// non-map datatype (`xsd:time`, the `g*` types, `xsd:duration`, `rdf:XMLLiteral`,
/// `xsd:anySimpleType`, …) fails conversion and is dropped.
///
/// * `xsd:date`: ranges, facets, enumerations and literals get `DKey`s ordered among
///   themselves, but it is in no datatype family, so it is disjoint from another
///   datatype only where one data range combines them (`DataIntersectionOf(xsd:date
///   xsd:integer)` is empty), never across ranges (`HermiT` rejects `xsd:date`, so no
///   oracle adjudicates such a clash; see `seed_cross_bucket_disjoint`).
/// * `rdf:langString` (review of #761): reserved vocabulary, not in the map, so an input
///   using it is not OWL 2 DL and the Direct Semantics gives no answer. rustdl reasons with
///   the RDF 1.1 value space (pairs of a string and a non-empty language tag; RDF 1.1
///   Concepts §3.3, RDF 1.1 Semantics §7), which `HermiT` does not.
///   Language-tagged literals themselves are `rdf:PlainLiteral` values, in the map, and
///   are not counted.
const PARTIAL_NON_MAP_DATATYPES: &[(&str, &str)] = &[
    (
        "http://www.w3.org/2001/XMLSchema#date",
        "approximated (xsd:date: outside the OWL 2 datatype map, cross-datatype disjointness \
         only within a single data range)",
    ),
    (
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString",
        "approximated (rdf:langString: outside the OWL 2 datatype map; RDF 1.1 value space \
         assumed)",
    ),
];

/// The index in [`PARTIAL_NON_MAP_DATATYPES`] of `iri`, if it is a member.
fn partial_member(iri: &str) -> Option<usize> {
    PARTIAL_NON_MAP_DATATYPES
        .iter()
        .position(|(m, _)| *m == iri)
}

/// The [`PARTIAL_NON_MAP_DATATYPES`] members `iri` stands for: itself if a member, and
/// (review F1) every member its `DatatypeDefinition` mentions, directly or through
/// another definition: `DatatypeDefinition(:myDate xsd:date)` makes every use of
/// `:myDate` a use of `xsd:date`.
fn partial_members_of(iri: &str, out: &mut std::collections::BTreeSet<usize>) {
    out.extend(partial_member(iri));
    PARTIAL_ALIASES.with_borrow(|a| {
        if let Some(ms) = a.get(iri) {
            out.extend(ms.iter().copied());
        }
    });
}

/// #759: the [`PARTIAL_NON_MAP_DATATYPES`] members a component uses, as a data range or
/// as a literal's datatype, in any position.
fn partial_non_map_datatypes<A: ForIRI>(c: &Component<A>) -> std::collections::BTreeSet<usize> {
    use horned_owl::model::Datatype;
    use horned_owl::visitor::immutable::{Visit, Walk};
    struct Find(std::collections::BTreeSet<usize>);
    impl<A: ForIRI> Visit<A> for Find {
        fn visit_datatype(&mut self, dt: &Datatype<A>) {
            partial_members_of(dt.0.as_ref(), &mut self.0);
        }
        fn visit_literal(&mut self, l: &Literal<A>) {
            if let Literal::Datatype { datatype_iri, .. } = l {
                partial_members_of(datatype_iri.as_ref(), &mut self.0);
            }
        }
    }
    let mut walk = Walk::new(Find(std::collections::BTreeSet::new()));
    walk.component(c);
    walk.into_visit().0
}

/// #759 (D10): a kept axiom over a partially supported non-map datatype is reasoned
/// with a weaker or assumed semantics, so it is counted in `dropped` as approximated,
/// once per such datatype it uses. Before this, `xsd:date` with `xsd:integer` on one
/// property left a class satisfiable with `dropped` empty and `completeness_guaranteed`
/// true.
fn record_partial_datatype_use<A: ForIRI>(c: &Component<A>, dropped: &mut crate::DroppedAxioms) {
    // The per-component walk runs only when the pre-scan found a mention at all.
    if !PARTIAL_DATATYPE_SEEN.get() {
        return;
    }
    for i in partial_non_map_datatypes(c) {
        let label = PARTIAL_NON_MAP_DATATYPES[i].1;
        dropped.record(format!("{}: {label}", component_kind(c)));
    }
}

/// One walk over the source for #759/#760. Returns whether it has a qualified data
/// cardinality (a `DataMinCardinality`, `DataMaxCardinality` or `DataExactCardinality` in
/// any position), and whether it mentions a [`PARTIAL_NON_MAP_DATATYPES`] member.
fn datatype_prescan<'a, A: ForIRI + 'a>(src: impl Components<'a, A>) -> (bool, bool) {
    use horned_owl::model::Datatype;
    use horned_owl::visitor::immutable::{Visit, Walk};
    struct Find(bool, bool);
    impl<A: ForIRI> Visit<A> for Find {
        fn visit_class_expression(&mut self, ce: &ClassExpression<A>) {
            self.0 |= matches!(
                ce,
                ClassExpression::DataMinCardinality { .. }
                    | ClassExpression::DataMaxCardinality { .. }
                    | ClassExpression::DataExactCardinality { .. }
            );
        }
        fn visit_datatype(&mut self, dt: &Datatype<A>) {
            self.1 |= partial_member(dt.0.as_ref()).is_some();
        }
        fn visit_literal(&mut self, l: &Literal<A>) {
            if let Literal::Datatype { datatype_iri, .. } = l {
                self.1 |= partial_member(datatype_iri.as_ref()).is_some();
            }
        }
    }
    let mut walk = Walk::new(Find(false, false));
    for c in src {
        walk.annotated_component(c);
    }
    let f = walk.into_visit();
    if f.1 {
        PARTIAL_ALIASES.set(partial_aliases(src));
    }
    (f.0, f.1)
}

/// Review F1: for each datatype whose `DatatypeDefinition` mentions a
/// [`PARTIAL_NON_MAP_DATATYPES`] member, transitively, the members it stands for (a
/// fixpoint over the definitions; cycles terminate because the sets only grow).
fn partial_aliases<'a, A: ForIRI + 'a>(src: impl Components<'a, A>) -> PartialAliases {
    use horned_owl::model::Datatype;
    use horned_owl::visitor::immutable::{Visit, Walk};
    struct Mentions(std::collections::HashSet<String>);
    impl<A: ForIRI> Visit<A> for Mentions {
        fn visit_datatype(&mut self, dt: &Datatype<A>) {
            self.0.insert(dt.0.as_ref().to_string());
        }
        fn visit_literal(&mut self, l: &Literal<A>) {
            if let Literal::Datatype { datatype_iri, .. } = l {
                self.0.insert(datatype_iri.as_ref().to_string());
            }
        }
    }
    let defs: Vec<(String, std::collections::HashSet<String>)> = src
        .into_iter()
        .filter_map(|ac| match &ac.component {
            Component::DatatypeDefinition(d) => {
                let mut walk = Walk::new(Mentions(std::collections::HashSet::new()));
                walk.data_range(&d.range);
                Some((d.kind.0.as_ref().to_string(), walk.into_visit().0))
            }
            _ => None,
        })
        .collect();
    let mut aliases = PartialAliases::new();
    loop {
        let mut changed = false;
        for (kind, mentions) in &defs {
            let mut found: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
            for m in mentions {
                found.extend(partial_member(m));
                if let Some(ms) = aliases.get(m) {
                    found.extend(ms.iter().copied());
                }
            }
            if found.is_empty() {
                continue;
            }
            let entry = aliases.entry(kind.clone()).or_default();
            let before = entry.len();
            entry.extend(found);
            changed |= entry.len() != before;
        }
        if !changed {
            return aliases;
        }
    }
}

/// Defined datatype IRI → the [`PARTIAL_NON_MAP_DATATYPES`] indices it stands for.
type PartialAliases = std::collections::HashMap<String, std::collections::BTreeSet<usize>>;

/// The IRIs the source uses as data properties and as object properties, in ANY position:
/// declarations, axioms, and restrictions inside class expressions (`DataSomeValuesFrom`,
/// `DataMaxCardinality`, …), found by walking every component with horned-owl's visitor,
/// which reports each typed property. An IRI in both sets is outside OWL 2 DL; #543's fold
/// refuses a universal role among the first set, or a data restriction would be folded as
/// if on the universal object role. See also [`crate::ValueSort`].
#[derive(Default)]
struct PropertyIris {
    data: std::collections::BTreeSet<String>,
    object: std::collections::BTreeSet<String>,
}

impl<A: ForIRI> horned_owl::visitor::immutable::Visit<A> for PropertyIris {
    fn visit_data_property(&mut self, p: &horned_owl::model::DataProperty<A>) {
        if !self.data.contains(p.0.as_ref()) {
            self.data.insert(p.0.as_ref().to_string());
        }
    }
    fn visit_object_property(&mut self, p: &horned_owl::model::ObjectProperty<A>) {
        if !self.object.contains(p.0.as_ref()) {
            self.object.insert(p.0.as_ref().to_string());
        }
    }
}

fn property_iris<'a, A: ForIRI + 'a>(src: impl Components<'a, A>) -> PropertyIris {
    let mut walk = horned_owl::visitor::immutable::Walk::new(PropertyIris::default());
    for c in src {
        walk.annotated_component(c);
    }
    walk.into_visit()
}

/// `RUSTDL_INVERSE_PAIR_FUNC` — derive functionality across a declared inverse
/// pair. **Default OFF**; `=1` enables.
#[must_use]
pub fn inverse_pair_functionality_enabled() -> bool {
    std::env::var_os("RUSTDL_INVERSE_PAIR_FUNC").is_some_and(|v| v == "1")
}

/// From `InverseObjectProperties(A, B)` — i.e. `B ≡ A⁻` — derive the functionality
/// characteristic of each partner from the other:
///
/// ```text
/// Functional(A)        ⟹ InverseFunctional(B)
/// Functional(B)        ⟹ InverseFunctional(A)
/// InverseFunctional(A) ⟹ Functional(B)
/// InverseFunctional(B) ⟹ Functional(A)
/// ```
///
/// **Valid, not heuristic.** `Functional(A)` says every `x` has at most one
/// `A`-successor. With `B(x,y) ⟺ A(y,x)`, that is precisely "every `y` has at most
/// one `B`-predecessor", which is what `InverseFunctional(B)` means. The other three
/// follow by the symmetry of `InverseObjectProperties` and `A ≡ B⁻`.
///
/// **Why this is needed** (`docs/known-limitations/inverse-pair-functionality-not-derived.md`):
/// `abox_check`'s P5 handles a *declared* `InverseFunctionalRole` correctly, but nothing
/// derived one, so a 5-axiom `ABox` that `Konclude` and `HermiT` both call inconsistent was
/// reported `consistent`. Delta-debugging `ore_ont_4141` (67,143 axioms → a 7-axiom
/// core) landed on exactly this.
///
/// **Deliberately conservative:** only axioms whose role is `Role::Named` participate.
/// `Functional(ObjectInverseOf(p))` is *equivalent* to `InverseFunctional(p)` and could
/// be folded in, but normalising polarity here would widen the change for a shape that
/// does not occur in the motivating corpus; it stays a documented residual.
///
/// **The risk direction is INVERTED from most passes here.** This ADDS characteristics,
/// making the KB stronger and more clashes derivable, so the failure mode is a FALSE
/// POSITIVE rather than a miss. It also feeds the `merge_inducing` / `collapse` sets at
/// the `DKey` gate (`:3066`, `:3169`), where marking extra roles merge-inducing can
/// re-inflate the O(k²) disjointness seeding that gate exists to suppress — so
/// `ore_ont_9347` (113 concept rules) and `ore_ont_5368` (18,620,251) are load-bearing
/// gates for any default flip, not optional extras.
fn derive_inverse_pair_functionality(out: &mut InternalOntology) {
    if !inverse_pair_functionality_enabled() {
        return;
    }
    let mut functional: std::collections::HashSet<crate::ir::RoleId> =
        std::collections::HashSet::new();
    let mut inverse_functional: std::collections::HashSet<crate::ir::RoleId> =
        std::collections::HashSet::new();
    let mut pairs: Vec<(crate::ir::RoleId, crate::ir::RoleId)> = Vec::new();
    for axiom in &out.axioms {
        match axiom {
            Axiom::FunctionalRole(r) if !r.is_inverse() => {
                functional.insert(r.role_id());
            }
            Axiom::InverseFunctionalRole(r) if !r.is_inverse() => {
                inverse_functional.insert(r.role_id());
            }
            Axiom::InverseObjectProperties(a, b) if !a.is_inverse() && !b.is_inverse() => {
                pairs.push((a.role_id(), b.role_id()));
            }
            _ => {}
        }
    }
    // Fixpoint: a derived characteristic can feed another inverse pair (`p⁻ = q`,
    // `q⁻ = r`), so iterate until nothing new appears rather than making one pass.
    // Bounded by 2 × |roles| insertions, so it always terminates.
    let mut added: Vec<Axiom> = Vec::new();
    loop {
        let mut grew = false;
        for &(a, b) in &pairs {
            for (src, dst) in [(a, b), (b, a)] {
                if functional.contains(&src) && inverse_functional.insert(dst) {
                    added.push(Axiom::InverseFunctionalRole(Role::named(dst)));
                    grew = true;
                }
                if inverse_functional.contains(&src) && functional.insert(dst) {
                    added.push(Axiom::FunctionalRole(Role::named(dst)));
                    grew = true;
                }
            }
        }
        if !grew {
            break;
        }
    }
    out.axioms.extend(added);

    // ---- Part 2: materialise the inverse ABox edges for FUNCTIONAL partners ----
    //
    // Deriving the characteristic is necessary but NOT sufficient. The engine cannot
    // merge PREDECESSORS: `derive_functional_max_cardinality` is deliberately
    // forward-only because `∃R⁻.⊤ ⊑ ≤1 R⁻` is a measured no-op (see its comment). So
    // `InverseFunctionalRole(S)` alone still leaves the clash undetected on the
    // tableau path, which is where the *direct* analogue is actually caught — probes
    // confirm the direct case is decided even with BOTH ABox pre-checks disabled.
    //
    // The fix reuses that proven forward path instead of building predecessor merge:
    // for a declared pair `(R, S)` where `R` is functional, every asserted `S(a, b)`
    // entails `R(b, a)`, so materialising it lets the existing
    // `∃R.⊤ ⊑ ≤1 R` + `apply_max` fire at `b`. Verified by hand-adding the edges to
    // the reproducer: `consistent` → `inconsistent`.
    //
    // Sound: `InverseObjectProperties(R, S)` makes `R(b, a)` an ENTAILED ground fact,
    // so this adds no model. **Bounded on purpose:** materialisation happens only when
    // the target role is functional (declared or derived above), so edge growth is
    // proportional to assertions on the partner of a functional role rather than to the
    // whole ABox. An unbounded version would double the edge count of every ontology
    // declaring an inverse pair.
    let mut inverse_of: std::collections::HashMap<crate::ir::RoleId, Vec<crate::ir::RoleId>> =
        std::collections::HashMap::new();
    for &(a, b) in &pairs {
        inverse_of.entry(a).or_default().push(b);
        inverse_of.entry(b).or_default().push(a);
    }
    let existing: std::collections::HashSet<(crate::ir::RoleId, IndividualId, IndividualId)> = out
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } if !role.is_inverse() => Some((role.role_id(), *subject, *object)),
            _ => None,
        })
        .collect();
    let mut edges: Vec<Axiom> = Vec::new();
    let mut seen = existing.clone();
    for ax in &out.axioms {
        let Axiom::ObjectPropertyAssertion {
            role,
            subject,
            object,
        } = ax
        else {
            continue;
        };
        if role.is_inverse() {
            continue;
        }
        for &partner in inverse_of.get(&role.role_id()).into_iter().flatten() {
            // Only where it can matter: the partner must be functional, so that the
            // forward `≤1` constraint exists to fire on the materialised edge.
            if !functional.contains(&partner) {
                continue;
            }
            if seen.insert((partner, *object, *subject)) {
                edges.push(Axiom::ObjectPropertyAssertion {
                    role: Role::named(partner),
                    subject: *object,
                    object: *subject,
                });
            }
        }
    }
    out.axioms.extend(edges);
}

/// Whether a sub-role of a `≤1`-bounded role that carries a `≥2` gets its own
/// derived `∃s.⊤ ⊑ ≤1 s` (#211, `RUSTDL_SUB_ROLE_FUNCTIONAL_MAX`, **default ON**,
/// `=0` reverts). Entailed (`s ⊑ f` and `Functional(f)` ⟹ `Functional(s)`),
/// so FP-safe. It lets classify see the clash without Layer A; see
/// `derive_functional_max_cardinality`.
#[must_use]
pub fn sub_role_functional_max_enabled() -> bool {
    std::env::var_os("RUSTDL_SUB_ROLE_FUNCTIONAL_MAX").is_none_or(|v| v != "0")
}

/// Whether `InverseFunctionalRole(r)` also derives `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤`
/// (`RUSTDL_INVERSE_FUNC_MAX`, **default ON since 2026-08-22**, `=0` reverts; pinned in
/// `crates/owl-dl-reasoner/tests/flag_defaults.rs`).
///
/// **Logically equivalent, so FP-safe:** `InverseFunctional(r)` ⟺ `Functional(r⁻)` ⟺
/// `⊤ ⊑ ≤1 r⁻`, and the `∃r⁻.⊤` guard only makes it vacuous where there are no
/// `r⁻`-successors. The GCI is entailed, so it can add entailments but never
/// manufacture one.
///
/// It emits axioms into ontologies carrying an inverse-functional role, but only where
/// `inv_func_merge_consumable` admits it, which (a) can change classify output —
/// soundly, by finding more — and (b) interacts with the fragment gates, since a `Max`
/// is normally disqualifying and only the exact derived shape is whitelisted
/// (`classify::is_derived_inverse_functional_max`). It shipped default ON after a
/// corpus sweep (`c6714381`; the measurement is recorded beside its row in
/// `flag_defaults.rs`). An earlier paragraph here said "default OFF pending
/// measurement"; that was stale (#564).
#[must_use]
pub fn inverse_functional_max_enabled() -> bool {
    std::env::var_os("RUSTDL_INVERSE_FUNC_MAX").is_none_or(|v| v != "0")
}

/// Skip a `DKey` disjointness component wholesale when every one of its pairs is provably
/// droppable (`RUSTDL_DKEY_GROUP_SKIP`, **DEFAULT ON** since 2026-08-21, `=0` reverts —
/// swept jointly with `RUSTDL_DKEY_STR_SIZE_INDEX`; see that flag for the numbers).
///
/// The drop condition is component-level, not per-pair, so the O(k²) walk can be replaced
/// by an O(k) test. Measured waste it ENUMERATES AWAY: `ore_ont_10929` 248,465,112
/// pair-visits at a 100% drop rate, `ore_ont_15635` 294,744,041.
///
/// **PARTIAL — it does not remove those ontologies' conversion cost.** Measured
/// `ore_ont_10929` 96.5 s → 77.5 s (1.24×) and `ore_ont_15635` 92.2 s → 67.4 s (1.37×),
/// against the 2.6 s that `RUSTDL_DATA_PROPERTIES=0` reaches — so ~77 s of 96 s remains.
/// This touches only the DISJOINTNESS loop; the leading suspect for the residual is
/// `seed_bucket`'s SUBSUMPTION seeding, which walks k² ORDERED pairs (~3.6 × 10⁹ at that
/// ontology's 60,323 distinct string keys). That attribution is arithmetic, not a
/// measurement — probe the two seeding calls before touching the loop.
///
/// See `docs/benchmarks/2026-08-20-dkey-residual-class-unpark-case.md`.
/// Size-indexed `xsd:string` subsumption seeding (`RUSTDL_DKEY_STR_SIZE_INDEX`,
/// **DEFAULT ON**, `=0` reverts). EXACT — see `seed_str_bucket_indexed`.
///
/// Flipped on a two-arm sweep over the **651** data-property-bearing ORE ontologies:
/// **614 identical, 0 `ok → DNF`, 0 answer changes**, **3 DNF→ok recoveries**
/// (`ore_ont_10929` 4.89 s, `15635` 7.62 s, `10517` 48.30 s), 9 wins up to 7.8×, 2 losses
/// worth +0.24 s and +0.15 s, aggregate **+1.8%**. Inert without data-property axioms
/// (25/25 non-bearing ontologies byte-identical).
#[must_use]
pub fn dkey_str_size_index_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_STR_SIZE_INDEX").is_none_or(|v| v != "0")
}

#[must_use]
pub fn dkey_group_skip_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_GROUP_SKIP").is_none_or(|v| v != "0")
}

/// Is an inverse-functional merge on `r` **consumable** — i.e. could it force two NAMED
/// individuals to be identified?
///
/// The `≤1 r⁻` GCI exists for exactly one purpose: to trigger `hyper.rs`'s
/// predecessor-walking merge so `realize` stops dropping inverse-functional-forced
/// individual equality. That merge can only matter where two individuals share an
/// `r`-successor, which requires `r` (or its inverse) to appear in an
/// `ObjectPropertyAssertion`. Emitting it anywhere else is pure cost.
///
/// **Measured, which is why this gate exists.** The three ontologies that blocked the
/// default flip — `ore_ont_9662`, `7532`, `9786` — have **8**
/// `InverseFunctionalObjectProperty` declarations each and **zero**
/// `ObjectPropertyAssertion`. So the GCI put an `at_most` on eight inverse roles at every
/// node with such a successor, over 288–484 existentials, for a merge that could never
/// fire: 1.4→26.4 s (19×), 1.9→89.3 s (47×), 2.3→70.2 s (31×). `ore_ont_13859`, which has
/// **1** such declaration, showed no slowdown — the cost scales with the count.
///
/// **What this gate deliberately forgoes.** `ore_ont_13859`'s gain (+3 direct rows, the
/// +17-closure figure in the design record) is a TBox-side classify gain and it also has no
/// `ObjectPropertyAssertion`, so this gate suppresses it too. That is the intended trade:
/// the flag is a `realize` fix, and the classify-side gain came bundled with a classify-side
/// cost 19–47× larger on more ontologies. Recovering it needs a separate, TBox-aware
/// argument — not this flag.
///
/// **#564:** this gate is about cost, and its census misses a second predecessor that
/// arrives through a merge, so a declined bound can be needed. Every wedge that
/// `owl-dl-reasoner`'s `HyperCache::build` clausifies now carries every declined bound
/// (`RUSTDL_CLASSIFY_WEDGE_IF_BOUND`): classify's label cache and pairs, and the
/// per-pair named query's wedge behind `is_subclass_of` / `subclass` / `explain`.
/// Measured free on the three ontologies above. This gate still decides what the
/// main tableau, the saturator and the other consumers of the converted axioms get.
///
/// Same shape as `RUSTDL_DKEY_MERGING_GATE`: seed only where the axiom is consumable.
fn inv_func_merge_consumable(out: &InternalOntology, r: Role) -> bool {
    let target = r.role_id();
    if out.axioms.iter().any(|ax| match ax {
        Axiom::ObjectPropertyAssertion { role, .. } => role.role_id() == target,
        _ => false,
    }) {
        return true;
    }
    // #290: an assertion on a SUB-role of `r` or `r⁻` is an `r`-edge too, read one way
    // or the other (`S ⊑ r⁻` makes `a S b` the edge `b r a`), so two of them can force
    // the merge just as two `r`-assertions can. Only the exact id was checked, so
    // `InverseFunctional(G)`, `S ⊑ G⁻`, `a S b`, `a S c`, `DifferentIndividuals(b, c)`
    // got no `≤1` and was reported consistent. Gated on a polarity or sub-role axiom
    // existing, so an ontology without one pays only the scan above.
    if out.axioms.iter().any(|ax| {
        matches!(
            ax,
            Axiom::SubObjectPropertyOf { .. }
                | Axiom::EquivalentObjectProperties(_)
                | Axiom::InverseObjectProperties(..)
                | Axiom::SymmetricRole(_)
        )
    }) {
        // Signed inclusions are mirrored (`s ⊑ t` iff `s⁻ ⊑ t⁻`), so the closure below
        // `r⁻` is the flip of the one below `r`: one closure covers both readings.
        let edges = signed_role_edges(out);
        let below: std::collections::HashSet<crate::ir::RoleId> = signed_closure_below(&edges, r)
            .into_iter()
            .map(Role::role_id)
            .collect();
        if out.axioms.iter().any(|ax| match ax {
            Axiom::ObjectPropertyAssertion { role, .. } => below.contains(&role.role_id()),
            _ => false,
        }) {
            return true;
        }
    }
    // #149, the TBox-aware admission this gate's doc asked for. The emitted GCI
    // is `∃f.⊤ ⊑ ≤1 f` with `f = r⁻`, and it can only ever fire a merge on a
    // node with TWO `f`-successors. Admit exactly the ontologies whose TBox can
    // construct that:
    //   - two distinct `∃f._` / `≥n f._` generators (they can co-occur on one
    //     node via conjunction or a shared subsumer), or one `≥n` with n ≥ 2 —
    //     which with the `≤1` is a clash outright;
    //   - a single `∃r.{a}`-shaped generator (`ObjectHasValue` lowering): a
    //     NOMINAL target is shared, so two nodes carrying the concept give `a`
    //     two `r`-predecessors, i.e. two `f`-successors.
    // The three ontologies whose 19–47× regression put this gate here
    // (`ore_ont_9662`, `7532`, `9786`; 8 IF declarations each) stay excluded:
    // `7532`/`9786` have no inverse-polarity or nominal generators at all, and
    // `9662`'s three inverse-existentials are on `bearer_of`, not on any of its
    // IF roles — verified per-role before this predicate was written.
    //
    // KNOWN RESIDUAL — mechanism now EXPLAINED (2026-09-25) and the widening
    // DELIBERATELY DECLINED: `ore_ont_13859` gains +17 rows under UNCONDITIONAL
    // emission via `IF(p)` + `InverseObjectProperties(p, q)` (so Functional(q)),
    // told `∃q.C`, and a definition `B ≡ A ⊓ ∃q.C ⊓ ∀q.C` — the classify
    // probe's ¬B expands to `∃q.¬C`, the `≤1 q` merges that fresh witness into
    // the told one, the clash makes `∀q.C` hold, and the sufficient direction
    // fires. TWO census blind spots at once: the generator is spelled through
    // the DECLARED INVERSE (this census compares raw role ids), and the second
    // edge is manufactured by PROBE-TIME NEGATION of the `∀` (the documented
    // NNF-invisibility limit, live).
    //
    // The widening that would see both — inverse-partner spellings plus
    // `All(f, _)` as a generator — was measured against the blockers before
    // being written, and it RE-ADMITS them: all three SIO ontologies declare
    // inverses on every IF role, with 9–13 ∃/∀ generators through the partners
    // (more than 13859 has). A static predicate that admits 13859 cannot
    // exclude them, and their cost is the 19–47× this gate exists to prevent.
    // +17 entailments against that tail is declined; do not re-propose a
    // generator-presence widening without a predicate that separates
    // "generators exist" from "generators produce entailments", which three
    // structural-predicate hunts in this repo have failed to find.
    //
    // Census limits (all in the sound-MISS direction): the pool holds TOLD
    // forms at this point, so a generator manufactured later by NNF
    // (`¬∀f.C → ∃f.¬C`) is invisible; and generators on a strict SUB-role of
    // `f` are not counted (no closed hierarchy exists yet at this stage).
    // A reflexive `r` supplies the second `f`-successor itself: every node is
    // its own `r⁻`-successor, so one `∃r⁻._` generator already makes two
    // (#192 gap 1). The wedge only counts that self-loop when a `≤n` is
    // present, which is what this GCI provides.
    if role_is_reflexive(out, target) {
        return true;
    }
    let flipped = r.flip();
    // #207/#209: a `≥n` with n ≥ 2 on any role `s ⊑ r⁻` makes two
    // `r⁻`-successors, a clash with the `≤1` outright, so it cannot be the
    // "generators exist but entail nothing" shape the declined widening above
    // re-admits (the SIO blockers' partner generators are ∃/∀, not `≥2`).
    // Resolved for this arm ONLY, through the signed sub-role closure, which
    // covers declared inverses, symmetry, equivalences, sub-roles and any
    // chain of them.
    // Built on the first `≥2` only: most IF-bearing ontologies have none, and
    // the closure rescans every axiom (once per IF role).
    let mut below_flipped: Option<Vec<Role>> = None;
    let mut singles = 0usize;
    for e in out.concepts.iter_exprs() {
        let (role, n, filler) = match e {
            crate::ir::ConceptExpr::Some(q, c) => (*q, 1u32, *c),
            crate::ir::ConceptExpr::Min(n, q, c) => (*q, *n, *c),
            _ => continue,
        };
        if n == 0 {
            continue;
        }
        if n >= 2
            && below_flipped
                .get_or_insert_with(|| signed_sub_roles_of(out, flipped))
                .contains(&role)
        {
            return true;
        }
        if role == flipped {
            singles += 1;
            if singles >= 2 {
                return true;
            }
        } else if role == r
            && matches!(out.concepts.get(filler), crate::ir::ConceptExpr::Nominal(_))
        {
            return true;
        }
    }
    false
}

/// Every signed role `s` with `s ⊑ goal` (including `goal`) under the told
/// role axioms: `SubObjectPropertyOf` (role, not chain) gives `a ⊑ b` and
/// `a⁻ ⊑ b⁻`; `EquivalentObjectProperties` both directions;
/// `InverseObjectProperties(a, b)` gives `b ≡ a⁻`; `SymmetricObjectProperty(x)`
/// gives `x ≡ x⁻`. Told forms only, so a role made sub-role by a later pass is
/// not seen (a sound MISS for its callers).
fn signed_sub_roles_of(out: &InternalOntology, goal: Role) -> Vec<Role> {
    signed_closure_below(&signed_role_edges(out), goal)
}

/// The signed `(sub, sup)` inclusions [`signed_sub_roles_of`] closes over.
pub(crate) fn signed_role_edges(out: &InternalOntology) -> Vec<(Role, Role)> {
    let mut edges: Vec<(Role, Role)> = Vec::new();
    let both = |a: Role, b: Role, edges: &mut Vec<(Role, Role)>| {
        edges.push((a, b));
        edges.push((a.flip(), b.flip()));
    };
    for ax in &out.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub),
                sup,
            } => both(*sub, *sup, &mut edges),
            Axiom::EquivalentObjectProperties(roles) => {
                for a in roles {
                    for b in roles {
                        if a != b {
                            both(*a, *b, &mut edges);
                        }
                    }
                }
            }
            Axiom::InverseObjectProperties(a, b) => {
                both(*b, a.flip(), &mut edges);
                both(a.flip(), *b, &mut edges);
            }
            Axiom::SymmetricRole(x) => {
                both(*x, x.flip(), &mut edges);
            }
            _ => {}
        }
    }
    edges
}

/// Every role reaching `goal` through `edges` (reflexive).
pub(crate) fn signed_closure_below(edges: &[(Role, Role)], goal: Role) -> Vec<Role> {
    let mut set = vec![goal];
    loop {
        let before = set.len();
        for &(sub, sup) in edges {
            if set.contains(&sup) && !set.contains(&sub) {
                set.push(sub);
            }
        }
        if set.len() == before {
            return set;
        }
    }
}

/// Whether role `target` is reflexive: declared `ReflexiveObjectProperty`, or a
/// super-role (through `SubObjectPropertyOf` / `EquivalentObjectProperties`) or
/// declared inverse of one that is. Keyed by role id, since `r` is reflexive iff `r⁻` is.
fn role_is_reflexive(out: &InternalOntology, target: crate::ir::RoleId) -> bool {
    let mut set: Vec<crate::ir::RoleId> = out
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::ReflexiveRole(r) => Some(r.role_id()),
            _ => None,
        })
        .collect();
    if set.is_empty() {
        return false;
    }
    let mut edges: Vec<(crate::ir::RoleId, crate::ir::RoleId)> = Vec::new();
    for ax in &out.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub),
                sup,
            } => edges.push((sub.role_id(), sup.role_id())),
            Axiom::EquivalentObjectProperties(roles) => {
                for a in roles {
                    for b in roles {
                        if a != b {
                            edges.push((a.role_id(), b.role_id()));
                        }
                    }
                }
            }
            // `s = r⁻` is reflexive iff `r` is.
            Axiom::InverseObjectProperties(a, b) => {
                edges.push((a.role_id(), b.role_id()));
                edges.push((b.role_id(), a.role_id()));
            }
            _ => {}
        }
    }
    loop {
        let before = set.len();
        for &(sub, sup) in &edges {
            if set.contains(&sub) && !set.contains(&sup) {
                set.push(sup);
            }
        }
        if set.contains(&target) {
            return true;
        }
        if set.len() == before {
            return false;
        }
    }
}

/// Emit a derived role-triggered `≤1` GCI for every (forward) functional
/// object property.
///
/// For `Axiom::FunctionalRole(R)` emit `SubClassOf(∃R.⊤, ≤1 R)`. The `≤1` is
/// UNQUALIFIED (`Max(1, role, ⊤)`).
///
/// SOUNDNESS: the emitted GCI is EXACTLY the axiom's meaning —
/// `FunctionalRole(R) ≡ ⊤ ⊑ ≤1R`, and the role-triggered `∃R.⊤ ⊑ ≤1R` is
/// satisfiability-equivalent (a node with no `R`-successor trivially satisfies
/// `≤1R`). Additive: it can only enable genuine `≤1`-merge clashes, never
/// spurious ones (the engines' merge is sound). The original `FunctionalRole`
/// axiom is left in place so the saturator's bitset handling is untouched.
///
/// Translates `Axiom::FunctionalRole(R)` always, and
/// `Axiom::InverseFunctionalRole(R)` under `RUSTDL_INVERSE_FUNC_MAX` (default ON),
/// gated by `inv_func_merge_consumable`.
///
/// **CORRECTED 2026-08-18.** This comment used to say inverse-functionality was
/// "deliberately NOT translated: the engine does not perform `≤1 R⁻` predecessor
/// merges (even explicit ones — verified), so the GCI would be a silent no-op."
/// **That is false, and it was load-bearing** — it is why the inverse GCI went
/// unwritten for months. `HyperEngine` DOES perform them: `hyper.rs` walks a node's
/// `preds` and merges `R`-predecessors, guarded by `inverse_func_merge`
/// (`RUSTDL_INVERSE_FUNC_MERGE`, **default ON** since 2026-07-11). That merge is
/// triggered by an explicit `≤1` constraint on the node — so the GCI is not a no-op,
/// it is the *only* thing that supplies the trigger. Its absence is what made
/// inverse-functional-forced individual equality invisible to `realize`
/// (`docs/known-limitations/realize-drops-derived-individual-equality.md`).
///
/// NOTE: a `FunctionalObjectProperty(ObjectInverseOf(r))`
/// — inverse-functionality written the other way — converts to
/// `Axiom::FunctionalRole(R⁻)` and DOES get `∃R⁻.⊤ ⊑ ≤1 R⁻` emitted; that is
/// sound (correct functional semantics on the inverse role) and routes to the
/// hybrid path (the fast-path gate rejects inverse roles), where it is harmless.
///
/// PERF: role-triggered (`∃R.⊤ ⊑ ≤1R`), NOT global (`⊤ ⊑ ≤1R`) — fires merge
/// work only on nodes that already have an `R`-successor.
///
/// The derived `SubClassOf{Some(R,⊤), Max(1,R,⊤)}` shape is recognized by
/// `saturator_complete_fragment` (classify.rs) so EL+functional ontologies
/// (GALEN/notgalen) stay on the saturation fast path — the derived `≤n` must
/// not kick them onto the slower hybrid path.
fn derive_functional_max_cardinality(out: &mut InternalOntology) {
    // Collect the forward functional roles to constrain. Duplicate GCIs are
    // harmless — the pool interns the shape and `out.axioms.sort()` keeps the
    // axiom list canonical — but dedup the source roles to avoid emitting the
    // same GCI twice.
    let mut roles: Vec<Role> = out
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(r) => Some(*r),
            // `InverseFunctional(r)` ⟺ `Functional(r⁻)`, so the analogous derived GCI
            // is the same bound on the INVERSE role. Without it the wedge has no
            // `at_most` constraint to enforce, and `HyperEngine`'s
            // predecessor-walking merge (`hyper.rs`, guarded by
            // `inverse_func_merge`) is never triggered — which is why
            // inverse-functional-forced individual equality was invisible to the
            // `ABox`-seeded witness while the functional case worked.
            // See `docs/known-limitations/realize-drops-derived-individual-equality.md`.
            Axiom::InverseFunctionalRole(r)
                if inverse_functional_max_enabled() && inv_func_merge_consumable(out, *r) =>
            {
                Some(r.flip())
            }
            _ => None,
        })
        .collect();
    if roles.is_empty() {
        return;
    }
    // #211: `f` functional and `s ⊑ f` make `s` functional too, so a `≥2 s`
    // clashes. The `≤1 f` above only fires on an `f`-edge, and with exact-id
    // role matching (classify without Layer A, e.g. above its cost cap) an
    // `s`-edge is not one, so the clash was silently missed. Emit the entailed
    // `∃s.⊤ ⊑ ≤1 s` for exactly those sub-roles that carry a `≥n, n ≥ 2`:
    // they are already off the EL fast path, so the new `Max` costs no
    // routing, and the bound needs no hierarchy to apply.
    let min_two_roles: Vec<Role> = out
        .concepts
        .iter_exprs()
        .filter_map(|e| match e {
            crate::ir::ConceptExpr::Min(n, q, _) if *n >= 2 => Some(*q),
            _ => None,
        })
        .collect();
    if !min_two_roles.is_empty() && sub_role_functional_max_enabled() {
        let edges = signed_role_edges(out);
        let mut extra = Vec::new();
        for f in &roles {
            for s in signed_closure_below(&edges, *f) {
                if s != *f && min_two_roles.contains(&s) {
                    extra.push(s);
                }
            }
        }
        roles.extend(extra);
    }
    roles.sort_by_key(|r| (r.role_id().index(), r.is_inverse()));
    roles.dedup();
    let top = out.concepts.top();
    for role in roles {
        let sub = out.concepts.some(role, top);
        let sup = out.concepts.max(1, role, top);
        out.axioms.push(Axiom::SubClassOf { sub, sup });
    }
}

/// Decompose every `SubObjectPropertyOf{ Chain(parts), sup }` with
/// `parts.len() > 2` into a left-associative cascade of length-2 chains
/// joined by FRESH auxiliary roles, replacing the original axiom:
///
/// ```text
///   R₁∘R₂∘R₃ ⊑ S   ≡   R₁∘R₂ ⊑ aux₀ ,  aux₀∘R₃ ⊑ S
///   R₁∘R₂∘R₃∘R₄ ⊑ S ≡  R₁∘R₂ ⊑ aux₀ ,  aux₀∘R₃ ⊑ aux₁ ,  aux₁∘R₄ ⊑ S
/// ```
///
/// SOUNDNESS:
/// - The decomposition is an EXACT equivalence for any associativity
///   (each aux denotes precisely its prefix composition).
/// - **Aux IRIs are unique per decomposition site**
///   (`urn:rustdl-aux-role:<axiom-idx>:<leg-idx>`), so an aux role is
///   PRODUCED only by its prefix chain and CONSUMED only by its suffix
///   chain — never shared across two different compositions (which would
///   be a silent FP). No common-prefix CSE (sound only if the shared aux
///   denotes the identical leg-prefix; not worth the FP risk).
/// - Allocating aux roles via `intern_role` grows `vocabulary.num_roles()`,
///   keeping the clausifier, `build_role_hierarchy`, and the engine's
///   role indices mutually consistent (the role hierarchy is sized to
///   `num_roles()` and panics on out-of-range ids).
/// - Aux roles appear ONLY in the two decomposed chain axioms — they have
///   no hierarchy edges of their own and no class-level use, so they are
///   opaque connectors. They are interned by IRI in the reserved
///   `urn:rustdl-aux-role:` namespace, unique per `(axiom-idx, leg-idx)`, so
///   they collide only with an adversarially-named declared role in that
///   reserved namespace (the same risk profile as the `urn:rustdl-dkey:`
///   IRIs) — never with an ordinary declared role.
///
/// Length-≤2 chains and `TransitiveRole` are untouched.
fn decompose_long_chains(out: &mut InternalOntology) {
    // Collect the long chains with their original index (for unique aux
    // IRIs), then rebuild the axiom list.
    let long: Vec<(usize, Vec<Role>, Role)> = out
        .axioms
        .iter()
        .enumerate()
        .filter_map(|(i, ax)| match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } if parts.len() > 2 => Some((i, parts.clone(), *sup)),
            _ => None,
        })
        .collect();
    if long.is_empty() {
        return;
    }
    // Remove the originals (mark by index), then append the decomposition.
    let drop_idx: std::collections::HashSet<usize> = long.iter().map(|(i, _, _)| *i).collect();
    let kept: Vec<Axiom> = out
        .axioms
        .iter()
        .enumerate()
        .filter(|(i, _)| !drop_idx.contains(i))
        .map(|(_, ax)| ax.clone())
        .collect();
    out.axioms = kept;
    for (axiom_idx, parts, sup) in long {
        // Left-fold: cur ∘ parts[i] ⊑ (aux | sup).
        let mut cur = parts[0];
        let last = parts.len() - 1;
        for (leg_idx, &leg) in parts.iter().enumerate().skip(1) {
            let target = if leg_idx == last {
                sup
            } else {
                let iri = format!("urn:rustdl-aux-role:{axiom_idx}:{leg_idx}");
                Role::Named(out.vocabulary.intern_role(&iri))
            };
            out.axioms.push(Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(vec![cur, leg]),
                sup: target,
            });
            cur = target;
        }
    }
}

/// Emit `SubClassOf(DKey(r1), DKey(r2))` for every ordered pair of
/// distinct synthetic `DKey` filler classes where `r1 ⊆ r2`. O(k²) in
/// the number of distinct integer ranges (small in practice — bounded
/// by the count of distinct facet/value combinations in the ontology).
fn seed_dkey_subsumptions(out: &mut InternalOntology) {
    // #589: the edges this pass seeds start here; the split-risk count reads only those.
    let seeded_from = out.axioms.len();
    DKEY_PAIRS_SPENT.set(0);
    // Bucket DKeys BY DATATYPE so edges are seeded WITHIN a bucket. The one
    // cross-bucket edge is integer range ⊑ decimal range
    // (`seed_int_within_decimal`, #180): the integer value space IS a subset
    // of the decimal one. No other `⊑` edge crosses buckets; float/double vs
    // decimal/integer are disjoint value spaces, and that disjointness is seeded
    // below (#86) for range and enumeration keys alike (#650).
    // The decoders are pairwise mutually exclusive on IRIs (the
    // `parser_matrix_*` canaries pin this), so a given `DKey` IRI lands in
    // exactly one bucket.
    // The integer bucket holds INTERVAL SETS (#42 item 1): `parse_int_set_dkey_iri`
    // accepts the historical untagged single-interval IRI as a one-component set and
    // the `iset:`-tagged form as many. Every op below is a quantified lift of the
    // `IntegerRange` op it replaced, so the one-component keys — which is all of them
    // on any ontology without a `DataUnionOf` of integer ranges — behave exactly as
    // before by construction.
    let int_dkeys: Vec<(ClassId, IntSet)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_int_set_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    // xsd:float (f:) and xsd:double (db:) are SEPARATE buckets — they have
    // disjoint OWL value spaces (float is f32, double is f64); cross-bucket
    // subsumption would be unsound.
    let float_dkeys: Vec<(ClassId, FloatRange)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_float_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let double_dkeys: Vec<(ClassId, FloatRange)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_double_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let dec_dkeys: Vec<(ClassId, OrdRange<Decimal>)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_decimal_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let date_dkeys: Vec<(ClassId, OrdRange<DateKey>)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_date_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let dt_dkeys: Vec<(ClassId, OrdRange<DateTimeKey>)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_datetime_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let str_dkeys: Vec<(ClassId, StrSet)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_string_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    // Issue #72: `rdf:langString`, its own bucket — never mixed with `str:`,
    // since the two datatypes are disjoint and a shared bucket would make
    // `"x"` and `"x"@fr` subsume one another.
    let lang_dkeys: Vec<(ClassId, LangSet)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_lang_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    // #314: `xsd:boolean` and `xsd:anyURI`, each its own bucket.
    let bool_dkeys: Vec<(ClassId, StrSet)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_bool_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    let uri_dkeys: Vec<(ClassId, StrSet)> = out
        .vocabulary
        .classes()
        .filter_map(|(cid, iri)| parse_anyuri_dkey_iri(iri).map(|r| (cid, r)))
        .collect();
    // ── The six NUMERIC `DataOneOf` buckets (`io:` / `fo:` / `dbo:` / `deo:` /
    // `dao:` / `dto:`) ────────────────────────────────────────────────────────
    // These were minted by `data_range_dkey` but NEVER collected here, so they
    // got neither told `DKey ⊑ DKey` edges nor `DisjointClasses(DKey, DKey)`
    // entries — while `is_pure_el` still certified the saturator-only closure
    // COMPLETE (`incomplete: false`). That is the D10 failure class: the gate
    // says complete, the engine drops the axiom. The `str:` bucket (the seventh
    // enumeration bucket) was always seeded; these five/six were the asymmetry.
    //
    // Each is a `BTreeSet<T>` over an EXACTLY-keyed value domain, so set
    // inclusion IS `⊑` and set intersection-emptiness IS provable disjointness —
    // no boundary algebra, unlike the interval buckets. Same `seed_bucket` /
    // `seed_disjoint_bucket` route as every other bucket; strictly WITHIN a
    // bucket, so int / float / double / decimal / date / dateTime enumerations
    // never cross-subsume (the `numeric_oneof_parser_matrix_exclusivity` canary
    // pins the decoders pairwise-exclusive). Only the RANGE buckets get the
    // integer ⊑ decimal edge.
    //
    // Gated `RUSTDL_DKEY_ONEOF_SEED` (default ON since 2026-08-03; `=0` reverts).
    let oneof_seed = dkey_oneof_seed_enabled();
    let int_oneof_dkeys: OneofBucket<i64> =
        collect_oneof_dkeys(out, oneof_seed, parse_int_oneof_iri);
    let float_oneof_dkeys: OneofBucket<crate::data_axioms::OrdF64> =
        collect_oneof_dkeys(out, oneof_seed, parse_float_oneof_iri);
    let double_oneof_dkeys: OneofBucket<crate::data_axioms::OrdF64> =
        collect_oneof_dkeys(out, oneof_seed, parse_double_oneof_iri);
    let dec_oneof_dkeys: OneofBucket<Decimal> =
        collect_oneof_dkeys(out, oneof_seed, parse_decimal_oneof_iri);
    let date_oneof_dkeys: OneofBucket<DateKey> =
        collect_oneof_dkeys(out, oneof_seed, parse_date_oneof_iri);
    let dt_oneof_dkeys: OneofBucket<DateTimeKey> =
        collect_oneof_dkeys(out, oneof_seed, parse_datetime_oneof_iri);
    // Bounded DKey-disjointness seeding (2026-07-20): compute the merge-aware
    // role-component map NOW — before `seed_bucket` pushes the told
    // `DKey ⊑ DKey` edges, whose bare-atomic DKey operands would otherwise be
    // conservatively classified as "unanchored" (= pair with everything) by
    // the axiom scan, re-inflating the pair count.
    let bounded_components = bounded_dkey_disjoint_enabled().then(|| dkey_components(out));
    // `DKey(r1) ⊑ DKey(r2)` iff `r1 ⊆ r2` (distinct keys ⟹ strict subset,
    // since equal ranges share one ClassId). Integer/float ranges are
    // `Copy`; the ordered ranges compare by reference.
    seed_bucket(out, &int_dkeys, IntSet::subset);
    // #590: signed-zero identity for the literal zero points.
    seed_bucket(out, &float_dkeys, |a, b| a.key_subset(*b));
    seed_bucket(out, &double_dkeys, |a, b| a.key_subset(*b));
    seed_bucket(out, &dec_dkeys, OrdRange::subset);
    seed_bucket(out, &date_dkeys, OrdRange::subset);
    seed_bucket(out, &dt_dkeys, OrdRange::subset);
    // #760: before `dt_dkeys` is read for the families below, which `dts_key` joins.
    let dts_key = seed_datetimestamp(out, &dt_dkeys);
    if dkey_str_size_index_enabled() {
        seed_str_bucket_indexed(out, &str_dkeys);
    } else {
        seed_bucket(out, &str_dkeys, StrSet::subset);
    }
    // Issue #72: `rdf:langString`. ORE has up to 8,976 distinct values in one ontology
    // (`ore_ont_4049`), so this bucket is indexed too, with the pairwise walk's order.
    lang_seed::seed_lang_bucket(out, &lang_dkeys);
    // #314: same `StrSet` subset relation, so the size index is exact here too.
    // `uri:` can be as large as `str:` (ORE has ~4,300 distinct anyURI values).
    if dkey_str_size_index_enabled() {
        seed_str_bucket_indexed(out, &bool_dkeys);
        seed_str_bucket_indexed(out, &uri_dkeys);
    } else {
        seed_bucket(out, &bool_dkeys, StrSet::subset);
        seed_bucket(out, &uri_dkeys, StrSet::subset);
    }
    // Numeric-oneof `⊑`: `DKey(S1) ⊑ DKey(S2)` iff `S1 ⊆ S2` (exact set
    // inclusion — every member of `S1` is a member of `S2`, so any value in
    // `S1` is in `S2`). Empty when the flag is off ⟹ these are no-ops.
    seed_bucket(out, &int_oneof_dkeys, std::collections::BTreeSet::is_subset);
    seed_bucket(
        out,
        &float_oneof_dkeys,
        std::collections::BTreeSet::is_subset,
    );
    seed_bucket(
        out,
        &double_oneof_dkeys,
        std::collections::BTreeSet::is_subset,
    );
    seed_bucket(out, &dec_oneof_dkeys, std::collections::BTreeSet::is_subset);
    seed_bucket(
        out,
        &date_oneof_dkeys,
        std::collections::BTreeSet::is_subset,
    );
    seed_bucket(out, &dt_oneof_dkeys, std::collections::BTreeSet::is_subset);
    // #180: `xsd:integer` is derived from `xsd:decimal`, so an integer key whose
    // values all lie in a decimal range is subsumed by it. The ONLY cross-bucket
    // subsumption seeded; see `seed_int_within_decimal`.
    if dkey_int_within_decimal_enabled() {
        seed_int_within_decimal(out, &int_dkeys, &dec_dkeys);
    }
    // #247: the integer/decimal edges `seed_int_within_decimal` leaves out
    // (enumerations, and a whole-number decimal inside an integer key).
    let int_dec_cross = dkey_int_decimal_cross_enabled();
    if int_dec_cross {
        seed_int_decimal_cross_subsumptions(
            out,
            &int_dkeys,
            &int_oneof_dkeys,
            &dec_dkeys,
            &dec_oneof_dkeys,
        );
    }

    // Phase D11b: `DisjointClasses(DKey(ra), DKey(rb))` for every PROVABLY
    // disjoint pair within a bucket — the basis of the `∃p.DKey(v) ⊓
    // ∀p.DKey(r)` membership clash (v ∉ r) AND the functional / `≤1`-data-
    // property MERGE clash (`∃p.DKey(v1) ⊓ ∃p.DKey(v2)` at one node, v1≠v2).
    // `disjoint` is conservative (true only when no value is shared), so a
    // wrong "disjoint" — which would spuriously make a class ⊥ = FP — cannot
    // arise from overlapping ranges. These are within-bucket; the cross-bucket
    // disjointness (float / double / the `owl:real` family, range and enumeration
    // keys) is seeded below by #86 / #650, and the datatype families after it.
    //
    // BOUNDED (2026-07-20, `RUSTDL_BOUNDED_DKEY_DISJOINT`, default ON): the
    // unconditional all-pairs seeding is O(k²) in the number of distinct data
    // values k, which is LARGE when DKeys come from ABox
    // `DataPropertyAssertion`s (ore_ont_10425: 5261 values → ~14M axioms →
    // front-end conversion DNF). A disjointness axiom is only ever CONSUMED
    // when both DKeys land in ONE node label, which requires their data roles
    // to be connected through a merge-inducing super-role (functional /
    // inverse-functional / in a `≤n` / carrying a `∀role.DKey` or a
    // DKey-range) — see `dkey_components`. Seeding only within those
    // merge-aware role components drops zero consumable clash (NOT
    // co-occurrence guessing; cross-component DKeys provably never share a
    // label) and cuts the volume to O(Σ_component values²). Two prior
    // dead-ends baked in here: the pairs are GROUPED by component first (a
    // per-pair filter over the O(k²) walk still stalls), and the union is
    // gated on merge-inducing supers ONLY (unioning on every `SubProperty`
    // collapses everything under an `owl:topDataProperty`-style root back to
    // one O(k²) component). `=0` restores the unconditional all-pairs path.
    // Spec: docs/superpowers/specs/2026-07-20-dkey-disjointness-bounded-seeding-spec.md
    let comp = bounded_components.as_ref();
    seed_disjoint_bucket(out, &int_dkeys, IntSet::disjoint, comp);
    seed_disjoint_bucket(out, &float_dkeys, |a, b| a.key_disjoint(*b), comp);
    seed_disjoint_bucket(out, &double_dkeys, |a, b| a.key_disjoint(*b), comp);
    seed_disjoint_bucket(out, &dec_dkeys, OrdRange::disjoint, comp);
    seed_disjoint_bucket(out, &date_dkeys, OrdRange::disjoint, comp);
    seed_disjoint_bucket(out, &dt_dkeys, OrdRange::disjoint, comp);
    let (extended_dt, extended_ranges) =
        datetime::seed(out, &dt_dkeys, &dt_oneof_dkeys, dts_key, comp);
    seed_disjoint_bucket_coded(
        out,
        &str_dkeys,
        StrSet::disjoint,
        comp,
        Some(str_point as fn(&_) -> _),
    );
    seed_disjoint_bucket_coded(
        out,
        &lang_dkeys,
        LangSet::disjoint,
        comp,
        Some(lang_point as fn(&_) -> _),
    );
    seed_disjoint_bucket_coded(
        out,
        &bool_dkeys,
        StrSet::disjoint,
        comp,
        Some(str_point as fn(&_) -> _),
    );
    seed_disjoint_bucket_coded(
        out,
        &uri_dkeys,
        StrSet::disjoint,
        comp,
        Some(str_point as fn(&_) -> _),
    );

    // #86 — CROSS-BUCKET disjointness. Within-bucket disjointness (above) has
    // always been seeded; cross-bucket never was, so a value of one numeric
    // datatype asserted against a range of another never clashed:
    // `DataPropertyRange(p, xsd:double)` + `DataPropertyAssertion(p, a,
    // "1.0"^^xsd:float)` is INCONSISTENT per Konclude AND HermiT, and rustdl
    // reported it consistent. That is the dual of the v0.4.6-v0.4.9 FP: folding
    // float and double into one bucket made them EQUIVALENT, and splitting the
    // buckets removed the false equivalence without adding the disjointness the
    // split implies.
    //
    // ONLY GENUINELY DISJOINT PAIRS BELONG HERE. `xsd:integer` is a SUBSET of
    // `xsd:decimal` (Konclude reports both directions CONSISTENT), so that pair
    // is deliberately absent — seeding it would emit a false `DisjointClasses`
    // and turn this MISS into a false UNSAT, in the one subsystem that has
    // already shipped an FP for months. Guarded by
    // `integer_value_in_decimal_range_is_consistent`.
    // #650: the enumeration keys, for the cross-datatype disjointness passes below (the
    // numeric cross pairs, the families, `rdf:PlainLiteral`). The within-space passes
    // (`seed_disjoint_bucket`, `seed_range_oneof_disjoint`, the #247 integer/decimal pairs)
    // still read the seeding buckets, which that flag leaves empty: a known limitation
    // (`docs/known-limitations/dkey-numeric-buckets-are-not-disjoint.md`). Collected even when
    // `RUSTDL_DKEY_ONEOF_SEED=0` leaves the seeding buckets empty: that flag turns off the
    // enumeration `⊑` seeding, not these clashes, which the value spaces force. Without
    // them a `DataOneOf("1.0"^^xsd:float)` range against `hasValue(d, "1.0"^^xsd:double)`
    // (`HermiT`: unsatisfiable) read satisfiable and certified.
    let (int_o, float_o, double_o, dec_o, dt_o) = if oneof_seed {
        (
            key_ids(&int_oneof_dkeys),
            key_ids(&float_oneof_dkeys),
            key_ids(&double_oneof_dkeys),
            key_ids(&dec_oneof_dkeys),
            key_ids(&dt_oneof_dkeys),
        )
    } else {
        (
            key_ids(&collect_oneof_dkeys(out, true, parse_int_oneof_iri)),
            key_ids(&collect_oneof_dkeys(out, true, parse_float_oneof_iri)),
            key_ids(&collect_oneof_dkeys(out, true, parse_double_oneof_iri)),
            key_ids(&collect_oneof_dkeys(out, true, parse_decimal_oneof_iri)),
            key_ids(&collect_oneof_dkeys(out, true, parse_datetime_oneof_iri)),
        )
    };
    if dkey_cross_bucket_disjoint_enabled() {
        // #650: range and enumeration keys of each numeric datatype alike.
        let with = |range: &[ClassId], oneof: Vec<ClassId>| [range.to_vec(), oneof].concat();
        let ints = with(&key_ids(&int_dkeys), int_o.clone());
        let floats = with(&key_ids(&float_dkeys), float_o.clone());
        let doubles = with(&key_ids(&double_dkeys), double_o.clone());
        let decs = with(&key_ids(&dec_dkeys), dec_o.clone());
        // IEEE floats are disjoint from each other and from the exact numerics.
        seed_cross_bucket_disjoint(out, &floats, &doubles, comp);
        seed_cross_bucket_disjoint(out, &floats, &decs, comp);
        seed_cross_bucket_disjoint(out, &floats, &ints, comp);
        seed_cross_bucket_disjoint(out, &doubles, &decs, comp);
        seed_cross_bucket_disjoint(out, &doubles, &ints, comp);
        // NOT (ints, decs) blanket — xsd:integer ⊂ xsd:decimal. Integer/decimal
        // pairs whose VALUES do not meet are seeded below, per pair (#247).
    }
    // #315 — disjointness BETWEEN DATATYPE FAMILIES. The numeric types, `xsd:string`,
    // `rdf:langString` and `xsd:dateTime` have pairwise disjoint value spaces in OWL 2,
    // but only the IEEE-vs-exact numeric pairs above were ever seeded, so
    // `DataPropertyRange(p, xsd:integer)` with `C ⊑ ∃p.xsd:string` left `C` satisfiable.
    // Linear, not pairwise: each family gets one synthetic class `Family`, every key
    // gets `DKey ⊑ Family`, and each family pair one `DisjointClasses`. A pairwise
    // seeding would be O(kₐ·k_b) in distinct literals, which `ABox` data makes large.
    // `xsd:date` is left out: it is not in the OWL 2 datatype map, and `HermiT` rejects
    // it, so no oracle can adjudicate a `date` clash.
    // #322: every string and langString key is a `rdf:PlainLiteral` value. Only
    // when some axiom mentions `rdf:PlainLiteral`, so the pass is inert otherwise.
    let plain_key = out
        .vocabulary
        .classes()
        .find_map(|(cid, iri)| is_plain_dkey_iri(iri).then_some(cid));
    if let Some(p) = plain_key {
        let sup = out.concepts.atomic(p);
        for &(k, _) in &str_dkeys {
            let sub = out.concepts.atomic(k);
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
        for (k, _) in &lang_dkeys {
            let sub = out.concepts.atomic(*k);
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
    }
    let (xml, extra_numeric) = data_values::seed(
        out,
        comp,
        int_dkeys
            .iter()
            .map(|(id, _)| *id)
            .chain(dec_dkeys.iter().map(|(id, _)| *id))
            .chain(int_o.iter().chain(&dec_o).copied()),
        float_dkeys
            .iter()
            .chain(&double_dkeys)
            .map(|(id, _)| *id)
            .chain(float_o.iter().chain(&double_o).copied()),
    );
    if dkey_family_disjoint_enabled() {
        let mut numeric = extra_numeric;
        numeric.extend(int_dkeys.iter().map(|(c, _)| *c));
        numeric.extend(float_dkeys.iter().map(|(c, _)| *c));
        numeric.extend(double_dkeys.iter().map(|(c, _)| *c));
        numeric.extend(dec_dkeys.iter().map(|(c, _)| *c));
        numeric.extend(&int_o);
        numeric.extend(&float_o);
        numeric.extend(&double_o);
        numeric.extend(&dec_o);
        let string: Vec<ClassId> = str_dkeys.iter().map(|(c, _)| *c).collect();
        // Language-tagged VALUES only. A bare `rdf:langString` range (the `Top` key) is
        // left out. `rdf:langString` is not in the OWL 2 datatype map, so an input using it
        // is not OWL 2 DL and the Direct Semantics gives no answer. By RDF 1.1 (Concepts
        // §3.3, Semantics §7) its values all carry a non-empty language tag, so it is
        // disjoint from `xsd:string`; `HermiT` reads it as holding plain strings
        // (`docs/assurance/oracle-defects.md`, *Limits that are not defects*). The `TBox`
        // clash is not claimed here. The literal pre-check does find `Range(p,
        // rdf:langString)` against `"abc"` inconsistent, the RDF 1.1 answer. Every axiom
        // using `rdf:langString` is counted in `dropped` as approximated (#759 pattern), so
        // neither answer is certified. A string range against a language-tagged value
        // still clashes.
        let lang: Vec<ClassId> = lang_dkeys
            .iter()
            .filter(|(_, r)| !matches!(r, crate::data_axioms::LangSet::Top))
            .map(|(c, _)| *c)
            .collect();
        let mut datetime: Vec<ClassId> = dt_dkeys.iter().map(|(c, _)| *c).collect();
        datetime.extend(&dt_o);
        // #760: `xsd:dateTimeStamp ⊆ xsd:dateTime`, so its key is in the family too.
        datetime.extend(dts_key);
        datetime.extend(extended_dt);
        // #314: `xsd:boolean` and `xsd:anyURI` reuse the `StrSet` encoding but are
        // their own families. Unlike bare `rdf:langString`, a bare `xsd:anyURI`
        // range is disjoint from plain strings for `HermiT` too, so no key is left out.
        let boolean: Vec<ClassId> = bool_dkeys.iter().map(|(c, _)| *c).collect();
        let any_uri: Vec<ClassId> = uri_dkeys.iter().map(|(c, _)| *c).collect();
        // #322: `P` is disjoint from every family it does not contain. Pairwise
        // with each key, which is linear because `P` is a single key.
        if let Some(p) = plain_key {
            let cp = out.concepts.atomic(p);
            for &k in numeric
                .iter()
                .chain(&datetime)
                .chain(&boolean)
                .chain(&any_uri)
            {
                let ck = out.concepts.atomic(k);
                out.axioms.push(Axiom::DisjointClasses(vec![cp, ck]));
            }
        }
        // #759 survey: a bare `rdf:langString` range is left out of the `langstring`
        // family (see above), which also left it overlapping `xsd:integer`, so
        // `Range(p, rdf:langString)`, `Range(p, xsd:integer)`, `C ⊑ ∃p.rdfs:Literal` kept
        // `C` satisfiable and certified (`HermiT`: unsat). On RDF 1.1's reading and on
        // `HermiT`'s alike it holds only strings, so like `P` it is disjoint from the
        // non-text families.
        for (t, _) in lang_dkeys
            .iter()
            .filter(|(_, r)| matches!(r, crate::data_axioms::LangSet::Top))
        {
            let ct = out.concepts.atomic(*t);
            for &k in numeric
                .iter()
                .chain(&datetime)
                .chain(&boolean)
                .chain(&any_uri)
            {
                let ck = out.concepts.atomic(k);
                out.axioms.push(Axiom::DisjointClasses(vec![ct, ck]));
            }
        }
        seed_family_disjoint(
            out,
            &[
                ("numeric", numeric),
                ("xml", xml),
                ("string", string),
                ("langstring", lang),
                ("datetime", datetime),
                ("boolean", boolean),
                ("anyuri", any_uri),
            ],
        );
    }
    // Numeric-oneof disjointness. FP-CRITICAL DIRECTION: emitting a
    // `DisjointClasses` ADDS clashes, so a wrong "disjoint" is a false UNSAT,
    // not a miss. `BTreeSet::is_disjoint` is exact here because every bucket's
    // key type is an EXACT representative of its OWL value (i64 for
    // `xsd:integer`; the normalized-lexical `Decimal` — never an `f64`, whose
    // rounding would make two distinct decimals collide; timezone-free
    // component tuples for `date`/`dateTime`; and, for the two IEEE buckets,
    // signed-zero-normalized `OrdF64` at the bucket's OWN precision — `fo:`
    // f32-rounded, `dbo:` f64 — kept in SEPARATE buckets because OWL 2 gives
    // `xsd:float` and `xsd:double` disjoint value spaces). So distinct keys
    // ⟹ distinct values ⟹ the sets really are disjoint.
    seed_disjoint_bucket(
        out,
        &int_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );
    seed_disjoint_bucket(
        out,
        &float_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );
    seed_disjoint_bucket(
        out,
        &double_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );
    seed_disjoint_bucket(
        out,
        &dec_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );
    seed_disjoint_bucket(
        out,
        &date_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );
    seed_disjoint_bucket(
        out,
        &dt_oneof_dkeys,
        std::collections::BTreeSet::is_disjoint,
        comp,
    );

    // #42 item 2 — RANGE bucket vs ENUMERATION bucket of the SAME datatype.
    //
    // `DataHasValue` and facet restrictions land in the range bucket; `DataOneOf`
    // lands in the set bucket just seeded above. Each bucket was compared only
    // against ITSELF, so `∃p.{5} ⊓ ∀p.{1,2}` never clashed even though 5 ∉ {1,2}.
    //
    // `xsd:string` was unaffected and that is the tell: BOTH its forms lower to one
    // `StrSet` in the `str:` bucket, so `StrSet::disjoint` already compared them.
    // The numeric and temporal datatypes split across two buckets and lost the
    // comparison — which is why the string control passed while the integer one did
    // not. NOT a dropped construct: `dropped` was empty, the clash was simply never
    // derivable, so this was a SILENT miss rather than a reported one.
    //
    // Needs no flag: `collect_oneof_dkeys` returns empty under
    // `RUSTDL_DKEY_ONEOF_SEED=0`, so the flag-off path feeds these calls nothing,
    // exactly as it does the `seed_disjoint_bucket` calls above.
    seed_range_oneof_disjoint(
        out,
        &int_dkeys,
        &int_oneof_dkeys,
        |r: &IntSet, v: &i64| r.contains(*v),
        comp,
    );
    seed_range_oneof_disjoint(
        out,
        &float_dkeys,
        &float_oneof_dkeys,
        float_range_holds_member,
        comp,
    );
    seed_range_oneof_disjoint(
        out,
        &double_dkeys,
        &double_oneof_dkeys,
        float_range_holds_member,
        comp,
    );
    seed_range_oneof_disjoint(out, &dec_dkeys, &dec_oneof_dkeys, OrdRange::contains, comp);
    seed_range_oneof_disjoint(
        out,
        &date_dkeys,
        &date_oneof_dkeys,
        OrdRange::contains,
        comp,
    );
    seed_range_oneof_disjoint(out, &dt_dkeys, &dt_oneof_dkeys, OrdRange::contains, comp);
    // #556 — the SUBSUMPTION half of #42 item 2. Only disjointness was seeded across
    // the range and enumeration buckets of one datatype, so `∃d.{1}` (the `io:`
    // bucket) never met `¬∃d.[1,1]` (a `NegativeDataPropertyAssertion`, which lands
    // in the range bucket): `a : ∃d.{1}`, `¬d(a, 1)` read consistent on every path.
    // HermiT and Konclude both say inconsistent.
    seed_range_oneof_subsumptions(
        out,
        &int_dkeys,
        &int_oneof_dkeys,
        |r: &IntSet, v: &i64| r.contains(*v),
        |r: &IntSet, cap| enumerate_int_set(r, cap),
    );
    seed_range_oneof_subsumptions(
        out,
        &float_dkeys,
        &float_oneof_dkeys,
        float_range_holds_member,
        float_range_point_value,
    );
    seed_range_oneof_subsumptions(
        out,
        &double_dkeys,
        &double_oneof_dkeys,
        float_range_holds_member,
        float_range_point_value,
    );
    seed_range_oneof_subsumptions(
        out,
        &dec_dkeys,
        &dec_oneof_dkeys,
        OrdRange::contains,
        ord_range_point,
    );
    seed_range_oneof_subsumptions(
        out,
        &date_dkeys,
        &date_oneof_dkeys,
        OrdRange::contains,
        ord_range_point,
    );
    seed_range_oneof_subsumptions(
        out,
        &dt_dkeys,
        &dt_oneof_dkeys,
        OrdRange::contains,
        ord_range_point,
    );
    // #247: integer/decimal disjointness, per pair of values. Never blanket: the
    // integer value space is INSIDE the decimal one (see the #86 note above).
    if int_dec_cross {
        seed_int_decimal_cross_disjoint(
            out,
            &int_dkeys,
            &int_oneof_dkeys,
            &dec_dkeys,
            &dec_oneof_dkeys,
            comp,
        );
    }
    // #589: after every `⊑` edge is seeded, count the keys that may need a case split.
    // The enumeration keys are collected for it even when `RUSTDL_DKEY_ONEOF_SEED=0`
    // left the seeding buckets empty: with no edges at all, they need the flag most.
    let plain = plain_key.into_iter().collect::<Vec<_>>();
    let all_oneofs = (!oneof_seed).then(|| {
        (
            collect_oneof_dkeys(out, true, parse_int_oneof_iri),
            collect_oneof_dkeys(out, true, parse_float_oneof_iri),
            collect_oneof_dkeys(out, true, parse_double_oneof_iri),
            collect_oneof_dkeys(out, true, parse_decimal_oneof_iri),
            collect_oneof_dkeys(out, true, parse_date_oneof_iri),
            collect_oneof_dkeys(out, true, parse_datetime_oneof_iri),
        )
    });
    let (int_o, float_o, double_o, dec_o, date_o, dt_o) = match &all_oneofs {
        Some((io, fo, dbo, deo, dao, dto)) => {
            (&io[..], &fo[..], &dbo[..], &deo[..], &dao[..], &dto[..])
        }
        None => (
            &int_oneof_dkeys[..],
            &float_oneof_dkeys[..],
            &double_oneof_dkeys[..],
            &dec_oneof_dkeys[..],
            &date_oneof_dkeys[..],
            &dt_oneof_dkeys[..],
        ),
    };
    let buckets = SplitBuckets {
        int: &int_dkeys,
        int_oneof: int_o,
        dec: &dec_dkeys,
        dec_oneof: dec_o,
        float: &float_dkeys,
        float_oneof: float_o,
        double: &double_dkeys,
        double_oneof: double_o,
        date: &date_dkeys,
        date_oneof: date_o,
        dt: &dt_dkeys,
        dt_oneof: dt_o,
        str: &str_dkeys,
        lang: &lang_dkeys,
        bool: &bool_dkeys,
        uri: &uri_dkeys,
        plain: &plain,
    };
    // #645: fold data counts the range cannot meet (or always meets) to `⊥` / `⊤`,
    // before the split-risk walk reads the axioms.
    // The folded twins it inserts sit before the seeded edges, so the edges start later.
    let seeded_from = if dkey_capacity_fold_enabled() {
        seeded_from + fold_data_capacity(out, seeded_from, &buckets)
    } else {
        seeded_from
    };
    out.dkey_split_risk_keys =
        count_dkey_split_risks(out, seeded_from, &buckets, &extended_ranges, dts_key);
}

/// #645: `RUSTDL_DKEY_CAPACITY_FOLD` (default **ON**, `=0` reverts): fold a data count
/// against the capacity of the property's range. See [`fold_data_capacity`].
#[must_use]
pub fn dkey_capacity_fold_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_CAPACITY_FOLD").is_none_or(|v| v != "0")
}

/// #645: the largest value count the capacity fold enumerates; a bigger key is not
/// counted (no fold), which is the safe direction.
const CAPACITY_FOLD_CAP: usize = 64;

/// #645 (test hook): the capacity fold's value count of the `DKey` class `iri`, read
/// through the same [`SplitKey::value_count`] the fold uses. The reasoner's tests pin it
/// to be at least the tableau's audited `CardRange` capacity: a count below it would
/// fold a satisfiable count to `⊥`.
#[doc(hidden)]
#[must_use]
pub fn capacity_fold_dkey_count(iri: &str) -> Option<usize> {
    let c = CAPACITY_FOLD_CAP;
    if let Some(s) = parse_int_set_dkey_iri(iri) {
        return SplitKey::Int(&s).value_count(c);
    }
    if let Some(s) = parse_int_oneof_iri(iri) {
        return SplitKey::IntPts(&s).value_count(c);
    }
    if let Some(r) = parse_float_dkey_iri(iri) {
        return SplitKey::Float(r, true).value_count(c);
    }
    if let Some(r) = parse_double_dkey_iri(iri) {
        return SplitKey::Float(r, false).value_count(c);
    }
    if let Some(s) = parse_float_oneof_iri(iri).or_else(|| parse_double_oneof_iri(iri)) {
        return SplitKey::FloatPts(&s).value_count(c);
    }
    if let Some(r) = parse_decimal_dkey_iri(iri) {
        return SplitKey::Dec(&r).value_count(c);
    }
    if let Some(s) = parse_decimal_oneof_iri(iri) {
        return SplitKey::DecPts(&s).value_count(c);
    }
    if let Some(r) = parse_date_dkey_iri(iri) {
        return SplitKey::Date(&r).value_count(c);
    }
    if let Some(s) = parse_date_oneof_iri(iri) {
        return SplitKey::DatePts(&s).value_count(c);
    }
    if let Some(r) = parse_datetime_dkey_iri(iri) {
        return SplitKey::Dt(&r).value_count(c);
    }
    if let Some(s) = parse_datetime_oneof_iri(iri) {
        return SplitKey::DtPts(&s).value_count(c);
    }
    if let Some(s) = parse_string_dkey_iri(iri)
        .or_else(|| parse_bool_dkey_iri(iri))
        .or_else(|| parse_anyuri_dkey_iri(iri))
    {
        return SplitKey::Str(&s).value_count(c);
    }
    if let Some(s) = parse_lang_dkey_iri(iri) {
        return SplitKey::Lang(&s).value_count(c);
    }
    None
}

/// #645: fold data counts against the capacity of the property's range.
///
/// A data property `d` whose range key holds at most `m` values (a range on `d` or on
/// any super-property: each bounds it alone) has at most `m` distinct values per
/// individual. So `≥n d.F` is `⊥` when `n > m_F` and `≤k d.F` is `⊤` when `k ≥ m_F`,
/// where `m_F` bounds how many of the range's values `F` admits: the count of the
/// range's values inside `F` when the range can be listed, `0` when `F`'s value space
/// shares nothing with the range's, `F`'s own count (which needs no range at all:
/// `≥3 d.{1,2}` is `⊥`), else `m`. These are identities, so a fold is sound at either
/// polarity and in the `ABox`: `a : ≥3 d` with a boolean range becomes `a : ⊥`.
///
/// Before (#645), only classify's counting routes saw such a count, and only where the
/// class's own axioms carried it; a count reaching a class otherwise (`DisjointClasses(C,
/// ≤2 d)`, `B ≡ ¬A` with `A ≡ ≤2 d`, a domain, a chain, a range filler, an `ABox`
/// assertion under `classify`/`realize`) left a trusted wedge `Sat`.
///
/// What is folded where, so that no engine loses a constraint it uses:
/// - `≥n` → `⊥` everywhere (where it occurs positively that is the gain; where it
///   occurs negatively, `⊥ ⊑ X` loses nothing);
/// - `≤k` → `⊤` only where it occurs negatively (`≤k d ⊑ A`, a `DisjointClasses`
///   member, under `¬`). A positive `≤k` with `k ≥ m` says nothing new, but the
///   tableau's data pigeonhole reads it (`⊤ ⊑ ≤2 d1` over a disjoint pair under `d1`),
///   so it stays. Where it occurs both ways (an equivalence, a `DisjointUnion`), it folds
///   only when its whole member becomes `⊤` or `⊥` (`A ≡ ≤2 d`), and then the folded axiom
///   is added and the original kept. Otherwise it stays: `A ≡ B ⊓ ≤2 d` keeps its `≤2 d`
///   (a definition's twin cost `ore_ont_10109` 40% CPU for nothing), which leaves
///   `B ⊑ A` a signalled miss, the same as with the fold off.
///
/// **FP direction: `m` too small.** Only exact counts are used ([`SplitKey::value_count`],
/// [`capacity_members`]), and an overestimate only folds less. Each folded axiom is
/// recorded in `InternalOntology::capacity_folds` with the axioms it relied on. Returns
/// how many axioms were inserted at `seeded_from` (the kept originals' folded twins).
fn fold_data_capacity(
    out: &mut InternalOntology,
    seeded_from: usize,
    b: &SplitBuckets<'_>,
) -> usize {
    use std::collections::{HashMap, HashSet, VecDeque};
    type Bound = Option<(usize, u16, Option<Vec<(CapValue, usize)>>, Vec<usize>)>;
    let keys = split_key_index(b);
    let user = seeded_from.min(out.axioms.len());
    // `owl:topDataProperty` relates everything to every value: never a bound, never folded.
    let top_dp = out
        .vocabulary
        .role_id(crate::top_bottom_roles::OWL_TOP_DATA_PROPERTY);
    // Per role: (count, value space, listed members, range axiom index) of each countable
    // atomic range.
    #[allow(clippy::type_complexity)]
    let mut ranges: HashMap<
        crate::ir::RoleId,
        Vec<(usize, u16, Option<Vec<(CapValue, usize)>>, usize)>,
    > = HashMap::new();
    // Property inclusions upward: sub → [(sup, axiom index)].
    let mut ups: HashMap<crate::ir::RoleId, Vec<(crate::ir::RoleId, usize)>> = HashMap::new();
    for (i, ax) in out.axioms[..user].iter().enumerate() {
        match ax {
            Axiom::ObjectPropertyRange {
                role: Role::Named(r),
                range,
            } if Some(*r) != top_dp => {
                if let ConceptExpr::Atomic(k) = out.concepts.get(*range)
                    && let Some((space, Some(key))) = keys.get(k)
                    && let Some(m) = key.value_count(CAPACITY_FOLD_CAP)
                {
                    let members = capacity_members(key, *space, CAPACITY_FOLD_CAP);
                    ranges.entry(*r).or_default().push((m, *space, members, i));
                }
            }
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(Role::Named(sub)),
                sup: Role::Named(sup),
            } if Some(*sup) != top_dp => ups.entry(*sub).or_default().push((*sup, i)),
            Axiom::EquivalentObjectProperties(rs) => {
                let named: Vec<_> = rs
                    .iter()
                    .filter_map(|r| match r {
                        Role::Named(id) => Some(*id),
                        Role::Inverse(_) => None,
                    })
                    .collect();
                for a in &named {
                    for c in &named {
                        if a != c && Some(*c) != top_dp {
                            ups.entry(*a).or_default().push((*c, i));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // Every range bound reachable up the hierarchy, each with the inclusions that carry
    // it (breadth-first, so the shortest path). Memoised per role.
    let mut bound_memo: HashMap<crate::ir::RoleId, Vec<Bound>> = HashMap::new();
    let mut bounds = |r: crate::ir::RoleId| -> Vec<Bound> {
        if let Some(v) = bound_memo.get(&r) {
            return v.clone();
        }
        let mut found: Vec<Bound> = Vec::new();
        let mut seen: HashSet<crate::ir::RoleId> = HashSet::from([r]);
        let mut queue: VecDeque<(crate::ir::RoleId, Vec<usize>)> = VecDeque::from([(r, vec![])]);
        while let Some((q, path)) = queue.pop_front() {
            for (m, space, members, ax) in ranges.get(&q).into_iter().flatten() {
                let mut prem = path.clone();
                prem.push(*ax);
                found.push(Some((*m, *space, members.clone(), prem)));
            }
            for &(sup, ax) in ups.get(&q).into_iter().flatten() {
                if seen.insert(sup) {
                    let mut p = path.clone();
                    p.push(ax);
                    queue.push_back((sup, p));
                }
            }
        }
        bound_memo.insert(r, found.clone());
        found
    };
    // The fold decision for `≥n r.f` (`is_min`) or `≤n r.f`: `Some(premise axiom
    // indices)` when it folds. The smallest bound wins; each candidate is sound alone.
    let mut decide = |pool: &ConceptPool, is_min: bool, n: u32, r: Role, f: ConceptId| {
        let Role::Named(rid) = r else { return None };
        if Some(rid) == top_dp {
            return None;
        }
        let n = n as usize;
        let filter = match pool.get(f) {
            ConceptExpr::Atomic(k) => keys.get(k),
            _ => None,
        };
        let mut candidates: Vec<(usize, Vec<usize>)> = Vec::new();
        for (m, space, members, prem) in bounds(rid).into_iter().flatten() {
            candidates.push((m, prem.clone()));
            if let Some((fspace, fkey)) = filter {
                if fspace & space == 0 {
                    candidates.push((0, prem.clone()));
                } else if let Some(members) = &members {
                    let inside: usize = members
                        .iter()
                        .filter(|(v, _)| capacity_admits(fkey.as_ref(), *fspace, v))
                        .map(|(_, mult)| mult)
                        .sum();
                    candidates.push((inside, prem));
                }
            }
        }
        if let Some((_, Some(key))) = filter
            && let Some(c) = key.value_count(CAPACITY_FOLD_CAP)
        {
            candidates.push((c, Vec::new()));
        }
        let (m, prem) = candidates.into_iter().min_by_key(|c| c.0)?;
        let folds = if is_min { n > m } else { n >= m };
        folds.then_some(prem)
    };
    // Pre-scan: nothing to fold, nothing to rewrite (the conversion stays byte-identical).
    let counts: Vec<(ConceptId, ConceptExpr)> = out
        .concepts
        .iter_with_ids()
        .filter(|(_, e)| matches!(e, ConceptExpr::Min(..) | ConceptExpr::Max(..)))
        .map(|(id, e)| (id, e.clone()))
        .collect();
    let mut folded_nodes: HashMap<ConceptId, (bool, Vec<usize>)> = HashMap::new();
    for (id, e) in counts {
        let (is_min, n, r, f) = match e {
            ConceptExpr::Min(n, r, f) => (true, n, r, f),
            ConceptExpr::Max(n, r, f) => (false, n, r, f),
            _ => continue,
        };
        if let Some(prem) = decide(&out.concepts, is_min, n, r, f) {
            folded_nodes.insert(id, (is_min, prem));
        }
    }
    if folded_nodes.is_empty() {
        return 0;
    }
    // Rewrite top-down with polarity, memoised: a fold below changes every concept above.
    let mut memo: CapacityMemo = HashMap::new();
    let mut folds = Vec::new();
    let mut kept_twins = Vec::new();
    // Rewrite against a copy of the pool, adopted only when an axiom folds: a rewrite
    // that is then rejected (a `≤k` in a definition) interns concepts, and those would
    // shift the ids every later pass mints, so a file nothing folds in would no longer
    // convert byte-identically.
    let mut scratch = out.concepts.clone();
    for i in 0..user {
        let original = out.axioms[i].clone();
        let pool = &mut scratch;
        let (mut new, mut acc) =
            capacity_fold_axiom(pool, &original, true, &folded_nodes, &mut memo);
        // A `≤k` that also occurs positively folds only where its whole member becomes
        // a constant (`A ≡ ≤2 d` is `A ≡ ⊤`): that is the gain, and its twin is cheap. A
        // definition `C ≡ B ⊓ =1 d.{x}` would only gain `B ⊓ ∃d.{x} ⊑ C` while its twin
        // doubles the definition (ore_ont_10109: +40% CPU, no answer changed), so there
        // only the `≥n` folds apply.
        if acc.positive_max && !capacity_members_constant(pool, &original, &new) {
            (new, acc) = capacity_fold_axiom(pool, &original, false, &folded_nodes, &mut memo);
        }
        if new == original {
            continue;
        }
        acc.premises.sort_unstable();
        acc.premises.dedup();
        let premises = acc
            .premises
            .iter()
            .map(|&p| out.axioms[p].clone())
            .collect();
        if acc.positive_max {
            // A `≤k` that also occurs positively: add the folded twin, keep the original.
            kept_twins.push(new.clone());
        } else {
            out.axioms[i] = new.clone();
        }
        folds.push(crate::ontology::CapacityFold {
            folded: new,
            original,
            premises,
        });
    }
    if folds.is_empty() {
        return 0;
    }
    out.concepts = scratch;
    let added = kept_twins.len();
    out.axioms.splice(user..user, kept_twins);
    out.capacity_folds = folds;
    added
}

/// #645: `ax` with its foldable counts folded (see [`fold_data_capacity`]); a `≤k` at
/// both polarities folds only when `both_max`.
fn capacity_fold_axiom(
    pool: &mut ConceptPool,
    ax: &Axiom,
    both_max: bool,
    folded: &std::collections::HashMap<ConceptId, (bool, Vec<usize>)>,
    memo: &mut CapacityMemo,
) -> (Axiom, CapacityAcc) {
    let mut acc = CapacityAcc::default();
    let mut map = |c: ConceptId, pol: Polarity, pool: &mut ConceptPool, acc: &mut CapacityAcc| {
        capacity_fold_concept(pool, c, pol, both_max, folded, memo, acc)
    };
    let new = match ax {
        Axiom::SubClassOf { sub, sup } => Axiom::SubClassOf {
            sub: map(*sub, Polarity::Neg, pool, &mut acc),
            sup: map(*sup, Polarity::Pos, pool, &mut acc),
        },
        Axiom::EquivalentClasses(cs) => Axiom::EquivalentClasses(
            cs.iter()
                .map(|c| map(*c, Polarity::Both, pool, &mut acc))
                .collect(),
        ),
        Axiom::DisjointClasses(cs) => Axiom::DisjointClasses(
            cs.iter()
                .map(|c| map(*c, Polarity::Neg, pool, &mut acc))
                .collect(),
        ),
        Axiom::DisjointUnion { class, members } => Axiom::DisjointUnion {
            class: *class,
            members: members
                .iter()
                .map(|c| map(*c, Polarity::Both, pool, &mut acc))
                .collect(),
        },
        Axiom::ObjectPropertyDomain { role, domain } => Axiom::ObjectPropertyDomain {
            role: *role,
            domain: map(*domain, Polarity::Pos, pool, &mut acc),
        },
        Axiom::ObjectPropertyRange { role, range } => Axiom::ObjectPropertyRange {
            role: *role,
            range: map(*range, Polarity::Pos, pool, &mut acc),
        },
        Axiom::ClassAssertion { class, individual } => Axiom::ClassAssertion {
            class: map(*class, Polarity::Pos, pool, &mut acc),
            individual: *individual,
        },
        other => other.clone(),
    };
    (new, acc)
}

/// #645: every member of an equivalence or a `DisjointUnion` that the fold changed
/// became `⊤` or `⊥`.
fn capacity_members_constant(pool: &ConceptPool, original: &Axiom, new: &Axiom) -> bool {
    let pairs: Vec<(ConceptId, ConceptId)> = match (original, new) {
        (Axiom::EquivalentClasses(a), Axiom::EquivalentClasses(b))
        | (Axiom::DisjointUnion { members: a, .. }, Axiom::DisjointUnion { members: b, .. }) => {
            a.iter().copied().zip(b.iter().copied()).collect()
        }
        _ => return false,
    };
    pairs
        .iter()
        .filter(|(x, y)| x != y)
        .all(|(_, y)| matches!(pool.get(*y), ConceptExpr::Top | ConceptExpr::Bot))
}

/// #645: where a concept occurs in an axiom: positively (`C ⊑ X`'s `X`), negatively
/// (`X ⊑ C`'s `X`, a disjointness member) or both (an equivalence).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Polarity {
    Pos,
    Neg,
    Both,
}

impl Polarity {
    fn flip(self) -> Self {
        match self {
            Polarity::Pos => Polarity::Neg,
            Polarity::Neg => Polarity::Pos,
            Polarity::Both => Polarity::Both,
        }
    }
}

/// #645: what folding one axiom used: the premise axiom indices, and whether a `≤k` was
/// folded where it also occurs positively (then the original axiom is kept).
#[derive(Default, Clone)]
struct CapacityAcc {
    premises: Vec<usize>,
    positive_max: bool,
}

type CapacityMemo =
    std::collections::HashMap<(ConceptId, Polarity, bool), (ConceptId, CapacityAcc)>;

/// #645: `c` at polarity `pol` with each foldable count below it replaced by its
/// constant (see [`fold_data_capacity`] for which fold where), accumulating into `acc`.
fn capacity_fold_concept(
    pool: &mut ConceptPool,
    c: ConceptId,
    pol: Polarity,
    both_max: bool,
    folded: &std::collections::HashMap<ConceptId, (bool, Vec<usize>)>,
    memo: &mut CapacityMemo,
    acc: &mut CapacityAcc,
) -> ConceptId {
    crate::nesting::deep(|| {
        let merge = |acc: &mut CapacityAcc, got: &CapacityAcc| {
            acc.premises.extend(&got.premises);
            acc.positive_max |= got.positive_max;
        };
        if let Some((v, got)) = memo.get(&(c, pol, both_max)) {
            let v = *v;
            let got = got.clone();
            merge(acc, &got);
            return v;
        }
        let mut mine = CapacityAcc::default();
        let out = match folded.get(&c) {
            Some((true, prem)) => {
                mine.premises.extend(prem);
                pool.bot()
            }
            Some((false, prem)) if pol == Polarity::Neg || (pol == Polarity::Both && both_max) => {
                mine.premises.extend(prem);
                mine.positive_max = pol == Polarity::Both;
                pool.top()
            }
            _ => {
                let mut sub =
                    |pool: &mut ConceptPool, x: ConceptId, p: Polarity, mine: &mut CapacityAcc| {
                        capacity_fold_concept(pool, x, p, both_max, folded, memo, mine)
                    };
                let expr = pool.get(c).clone();
                match expr {
                    ConceptExpr::Not(inner) => {
                        let next = sub(pool, inner, pol.flip(), &mut mine);
                        match pool.get(next) {
                            _ if next == inner => c,
                            ConceptExpr::Top => pool.bot(),
                            ConceptExpr::Bot => pool.top(),
                            _ => pool.not(next),
                        }
                    }
                    ConceptExpr::And(items) => {
                        let ys: Vec<ConceptId> = items
                            .iter()
                            .map(|x| sub(pool, *x, pol, &mut mine))
                            .collect();
                        if ys.as_slice() == &*items {
                            c
                        } else {
                            pool.and(ys)
                        }
                    }
                    ConceptExpr::Or(items) => {
                        let ys: Vec<ConceptId> = items
                            .iter()
                            .map(|x| sub(pool, *x, pol, &mut mine))
                            .collect();
                        if ys.as_slice() == &*items {
                            c
                        } else {
                            pool.or(ys)
                        }
                    }
                    ConceptExpr::Some(role, inner) => {
                        let next = sub(pool, inner, pol, &mut mine);
                        if next == inner {
                            c
                        } else {
                            pool.some(role, next)
                        }
                    }
                    ConceptExpr::All(role, inner) => {
                        let next = sub(pool, inner, pol, &mut mine);
                        if next == inner {
                            c
                        } else {
                            pool.all(role, next)
                        }
                    }
                    ConceptExpr::Min(bound, role, inner) => {
                        let next = sub(pool, inner, pol, &mut mine);
                        if next == inner {
                            c
                        } else {
                            pool.min(bound, role, next)
                        }
                    }
                    // `≤n r.F` = `¬(≥n+1 r.F)`: its filler occurs at the flipped polarity.
                    ConceptExpr::Max(bound, role, inner) => {
                        let next = sub(pool, inner, pol.flip(), &mut mine);
                        if next == inner {
                            c
                        } else {
                            pool.max(bound, role, next)
                        }
                    }
                    ConceptExpr::Top
                    | ConceptExpr::Bot
                    | ConceptExpr::Atomic(_)
                    | ConceptExpr::Nominal(_)
                    | ConceptExpr::SelfRestriction(_) => c,
                }
            }
        };
        // Two operands can bring the same premises (`= n R.C` holds `C` twice): keep each
        // once, or the list doubles with every nested exact cardinality (#900).
        mine.premises.sort_unstable();
        mine.premises.dedup();
        merge(acc, &mine);
        memo.insert((c, pol, both_max), (out, mine));
        out
    })
}

/// #645: one data value, canonical across the buckets that can hold it, for the
/// capacity fold's `range ∩ filter` count. Integers and decimals are one `Num` (the
/// integers are decimals). IEEE values compare by their canonical value (`-0 = +0`),
/// which can only merge, so a count over them errs upward.
#[derive(Clone, Debug, PartialEq, Eq)]
enum CapValue {
    Num(Decimal),
    Ieee(u16, u64),
    Text(u16, String),
    Lang(String, String),
    Date(DateKey),
    Dt(DateTimeKey),
}

impl CapValue {
    fn space(&self) -> u16 {
        match self {
            CapValue::Num(_) => SP_NUM,
            CapValue::Ieee(s, _) | CapValue::Text(s, _) => *s,
            CapValue::Lang(..) => SP_LANG,
            CapValue::Date(_) => SP_DATE,
            CapValue::Dt(_) => SP_DT,
        }
    }
}

/// An `xsd:integer` as the exact decimal it is, in [`Decimal`]'s normalised form.
fn capacity_int(v: i64) -> Decimal {
    Decimal {
        negative: v < 0,
        int: if v == 0 {
            String::new()
        } else {
            v.unsigned_abs().to_string()
        },
        frac: String::new(),
    }
}

/// #645: the values of `key` (in value space `space`), each with how many values it
/// stands for (an IEEE zero member counts two, the safe side), when the key can be
/// listed within `cap`; `None` otherwise.
fn capacity_members(key: &SplitKey<'_>, space: u16, cap: usize) -> Option<Vec<(CapValue, usize)>> {
    let ieee = |v: &crate::data_axioms::OrdF64| {
        let c = crate::data_axioms::OrdF64::new(v.0);
        (
            CapValue::Ieee(space, c.0.to_bits()),
            if v.0 == 0.0 { 2 } else { 1 },
        )
    };
    let small = |n: usize| n <= cap;
    let out: Vec<(CapValue, usize)> = match key {
        SplitKey::Int(s) => enumerate_int_set(s, cap)?
            .into_iter()
            .map(|v| (CapValue::Num(capacity_int(v)), 1))
            .collect(),
        SplitKey::IntPts(s) if small(s.len()) => s
            .iter()
            .map(|v| (CapValue::Num(capacity_int(*v)), 1))
            .collect(),
        SplitKey::DecPts(s) if small(s.len()) => {
            s.iter().map(|v| (CapValue::Num(v.clone()), 1)).collect()
        }
        SplitKey::FloatPts(s) if small(s.len()) => s.iter().map(ieee).collect(),
        SplitKey::DatePts(s) if small(s.len()) => {
            s.iter().map(|v| (CapValue::Date(*v), 1)).collect()
        }
        SplitKey::DtPts(s) if small(s.len()) => s.iter().map(|v| (CapValue::Dt(*v), 1)).collect(),
        SplitKey::Str(StrSet::Set(s)) if small(s.len()) => s
            .iter()
            .map(|v| (CapValue::Text(space, v.clone()), 1))
            .collect(),
        SplitKey::Lang(LangSet::Set(s)) if small(s.len()) => s
            .iter()
            .map(|(v, t)| (CapValue::Lang(v.clone(), t.to_ascii_lowercase()), 1))
            .collect(),
        _ if key.is_empty() => Vec::new(),
        SplitKey::Dec(r) => vec![(CapValue::Num(decimal_point(r)?.clone()), 1)],
        SplitKey::Float(r, _) => float_range_point_value(r, 1)?.iter().map(ieee).collect(),
        SplitKey::Date(r) => vec![(CapValue::Date(ord_range_point(r, 1)?.pop()?), 1)],
        SplitKey::Dt(r) => vec![(CapValue::Dt(ord_range_point(r, 1)?.pop()?), 1)],
        _ => return None,
    };
    Some(out)
}

/// #645: whether the filter key may admit value `v`. `false` only when it provably does
/// not (the value spaces share nothing, the filter lists its values and `v` is not
/// among them, or an integer filter's intervals miss `v`); anything unknown admits.
fn capacity_admits(filter: Option<&SplitKey<'_>>, fspace: u16, v: &CapValue) -> bool {
    if fspace & v.space() == 0 {
        return false;
    }
    let Some(key) = filter else { return true };
    if let Some(members) = capacity_members(key, fspace, CAPACITY_FOLD_CAP) {
        return members.iter().any(|(m, _)| m == v);
    }
    if let (SplitKey::Int(s), CapValue::Num(d)) = (key, v) {
        if !d.frac.is_empty() {
            return false;
        }
        let Ok(mag) = (if d.int.is_empty() {
            Ok(0)
        } else {
            d.int.parse::<i128>()
        }) else {
            return true;
        };
        let x = if d.negative { -mag } else { mag };
        return s.ranges().iter().any(|r| {
            r.min.is_none_or(|lo| x >= i128::from(lo)) && r.max.is_none_or(|hi| x <= i128::from(hi))
        });
    }
    true
}

/// #589: whether some data key of `out` may need reasoning by cases that no engine
/// does (`InternalOntology::dkey_split_risk_keys` is non-zero): a key that is not a
/// single value meets another key of its value space without a seeded `⊑` edge into it.
/// The engines treat data keys as atoms, so an entailment that needs the value-level
/// split (`∃d.{1,2}`, `hasValue(d,1) ⊑ E`, `hasValue(d,2) ⊑ E` ⟹ `∃d.{1,2} ⊑ E`) is
/// missed, while the pure-EL gate would certify the closure complete. Every surface
/// that reports `dropped` voids its completeness claim on it. Since #589 D a key counts
/// only on a property group where a split can matter (see `SplitRelevance`): a value not
/// fixed to a literal with a negative read, a broadcast, a merge or counting, or a literal
/// whose membership no told edge decides. Also set where counting the values of a data
/// range can matter and no engine may do it (`counted_condition_risk`).
#[must_use]
pub fn data_case_split_risk(out: &InternalOntology) -> bool {
    out.dkey_split_risk_keys > 0
        || disjoint_data_value_risk(out)
        || uncounted_filter_risk(out)
        || counted_condition_risk(out)
}

/// #896: how an axiom uses a concept.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Use {
    /// As a condition: what follows from it, or what must not hold.
    Asked,
    /// Demanded of a named class or an individual, by itself or as a conjunct.
    Told,
    /// Demanded in any other way: as one case of several, of the filler of a restriction,
    /// or of whatever meets a complex condition.
    Loose,
}

impl Use {
    /// The use of a member of a union or the filler of a restriction.
    fn inside(self) -> Self {
        if self == Use::Asked {
            Use::Asked
        } else {
            Use::Loose
        }
    }
}

/// #896: what [`counted_condition_risk`] collects about one property and all that the
/// property hierarchy connects it to.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)]
struct CountFacts {
    /// Some restriction has a data range as its filler.
    data: bool,
    /// The `≤n r.F` in a condition: a class that holds of whoever has few values.
    asked: std::collections::HashSet<(crate::ir::RoleId, ConceptId)>,
    /// The `≤n r.F` the ontology demands of something.
    demanded: std::collections::HashSet<(crate::ir::RoleId, ConceptId)>,
    /// Of those, the ones in [`Use::Loose`].
    loose: std::collections::HashSet<(crate::ir::RoleId, ConceptId)>,
    /// The values are limited by their kind: a range, or a demanded `∀`.
    filtered: bool,
    /// The fillers of those.
    filters: std::collections::HashSet<ConceptId>,
    /// They are limited in another way: a functional property, a domain, a condition
    /// `∃` or `≥n` (whoever must not meet it has no such value), or an axiom not read here.
    limited: bool,
    /// The `≥n r.F` in a condition, and those demanded.
    asked_least: std::collections::HashSet<(crate::ir::RoleId, ConceptId)>,
    demanded_least: std::collections::HashSet<(crate::ir::RoleId, ConceptId)>,
    /// The data ranges `F` of the `≥n r.F` demanded in [`Use::Loose`].
    loose_least: std::collections::HashSet<ConceptId>,
    /// Something follows from having a value: a condition `∃` or `≥n`, an unqualified `≤n`
    /// in [`Use::Loose`], or a domain that is not just named classes or a union of them.
    asked_value: bool,
    /// Something else demands a value: an `∃`, an assertion, or a condition `∀` or `≤n`.
    given: bool,
}

/// #896: whether a condition that counts data values (left of an inclusion, in an
/// equivalence, or wherever else its negation is demanded) may hold without being found.
///
/// `≤n d.K` may follow from what limits `d`'s values: `U ⊑ ∀d.¬K` with `≤0 d.K ⊑ T` gives
/// `U ⊑ T`. `≥n d.K` may follow from the values demanded: so does `U ⊑ ∃d.K` with
/// `≥1 d.K ⊑ T`. The wedge has neither count, and the main tableau compares only some limits.
/// The same question comes up without a condition where `≤n d.K` is one case of several, or
/// demanded of a filler or a complex class: `U ⊑ ∃d.K` with `⊤ ⊑ T ⊔ ≤0 d.K` gives `U ⊑ T`.
/// And the wedge has no `≥n d.K` at all, so it misses what follows from having a value where
/// the demand is one case of several or on a filler: `U ⊑ A ⊔ B`, `A` and `B` each below
/// some `≥n d.K`, `∃d.⊤ ⊑ T`. So it does what follows from a value in `K` where a `∀d.J` or
/// a range `J` allows others only. A demand on an individual counts as one on a filler: `a`
/// has a `≥n d.K`, `U ⊑ ∃r.{a}`.
/// Not reported, since they are found: a `DataPropertyDomain` in that place that is a named
/// class or a union of them, a `∀d.K` for the same `K`, the same count demanded over the
/// same property and range, and an unqualified count that no data range bears on.
fn counted_condition_risk(out: &InternalOntology) -> bool {
    use crate::ir::Visit;
    use std::collections::{HashMap, HashSet};

    let pool = &out.concepts;
    let counts = |e| matches!(e, &ConceptExpr::Max(..) | &ConceptExpr::Min(..));
    if !pool.iter_exprs().any(counts) {
        return false;
    }
    // A data range is its keys under `¬`, `⊓` and `⊔`.
    let keyed = |f: ConceptId| {
        let mut found = false;
        pool.visit_subconcepts(f, |e| match e {
            ConceptExpr::Atomic(id) if is_dkey_iri(out.vocabulary.class_iri(*id)) => {
                found = true;
                Visit::Stop
            }
            ConceptExpr::Not(_) | ConceptExpr::And(_) | ConceptExpr::Or(_) => Visit::Operands,
            _ => Visit::Skip,
        });
        found
    };
    let ri = |r: Role| r.role_id().index() as usize;
    let mut uf = crate::locality::UnionFind::new(out.vocabulary.num_roles().max(1));
    let mut facts: HashMap<usize, CountFacts> = HashMap::new();
    // Concepts to read, and how they are used.
    let mut todo: Vec<(ConceptId, Use)> = Vec::new();
    let named = |c: ConceptId| match pool.get(c) {
        ConceptExpr::Atomic(id) => Some(*id),
        _ => None,
    };
    // What each named class is told to be, and the named classes used in `Use::Loose`.
    let mut told: HashMap<crate::ir::ClassId, Vec<ConceptId>> = HashMap::new();
    for ax in &out.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                todo.push((*sub, Use::Asked));
                if let Some(id) = named(*sub) {
                    told.entry(id).or_default().push(*sup);
                    todo.push((*sup, Use::Told));
                } else {
                    todo.push((*sup, Use::Loose));
                }
            }
            Axiom::EquivalentClasses(cs) => {
                let name = cs.iter().find_map(|&c| named(c));
                for &c in cs {
                    let how = name.map_or(Use::Loose, |_| Use::Told);
                    todo.extend([(c, Use::Asked), (c, how)]);
                    if let Some(id) = name {
                        told.entry(id).or_default().push(c);
                    }
                }
            }
            Axiom::DisjointUnion { members, .. } => {
                todo.extend((members.iter()).flat_map(|&c| [(c, Use::Asked), (c, Use::Loose)]));
            }
            Axiom::DisjointClasses(cs) => todo.extend(cs.iter().map(|&c| (c, Use::Asked))),
            // Not told of a class: it is reached by way of the individual.
            Axiom::ClassAssertion { class, .. } => todo.push((*class, Use::Loose)),
            Axiom::ObjectPropertyDomain { role, domain } => {
                let plain = match pool.get(*domain) {
                    ConceptExpr::Atomic(_) | ConceptExpr::Top => true,
                    ConceptExpr::Or(cs) => cs.iter().all(|&c| named(c).is_some()),
                    _ => false,
                };
                let f = facts.entry(ri(*role)).or_default();
                f.limited = true;
                f.asked_value |= !plain;
                todo.push((*domain, Use::Loose));
            }
            Axiom::ObjectPropertyRange { role, range } => {
                let f = facts.entry(ri(*role)).or_default();
                f.filtered = true;
                f.filters.insert(*range);
                f.data |= keyed(*range);
                todo.push((*range, Use::Loose));
            }
            Axiom::SubObjectPropertyOf { sub, sup } => match sub {
                SubRolePath::Role(r) => uf.union(ri(*r), ri(*sup)),
                SubRolePath::Chain(parts) => {
                    for p in parts {
                        uf.union(ri(*p), ri(*sup));
                    }
                }
            },
            Axiom::EquivalentObjectProperties(rs) => {
                for w in rs.windows(2) {
                    uf.union(ri(w[0]), ri(w[1]));
                }
            }
            Axiom::InverseObjectProperties(p, q) => uf.union(ri(*p), ri(*q)),
            Axiom::DisjointObjectProperties(rs) => {
                for r in rs {
                    facts.entry(ri(*r)).or_default().limited = true;
                }
            }
            Axiom::FunctionalRole(r)
            | Axiom::InverseFunctionalRole(r)
            | Axiom::TransitiveRole(r)
            | Axiom::SymmetricRole(r)
            | Axiom::AsymmetricRole(r)
            | Axiom::ReflexiveRole(r)
            | Axiom::IrreflexiveRole(r)
            | Axiom::NegativeObjectPropertyAssertion { role: r, .. } => {
                facts.entry(ri(*r)).or_default().limited = true;
            }
            Axiom::ObjectPropertyAssertion { role, .. } => {
                facts.entry(ri(*role)).or_default().given = true;
            }
            Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_)
            | Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_) => {}
        }
    }
    let mut seen: HashSet<(ConceptId, Use)> = HashSet::new();
    while let Some((c, how)) = todo.pop() {
        if !seen.insert((c, how)) {
            continue;
        }
        let asked = how == Use::Asked;
        let e = pool.get(c);
        if let ConceptExpr::Some(r, f)
        | ConceptExpr::All(r, f)
        | ConceptExpr::Min(_, r, f)
        | ConceptExpr::Max(_, r, f) = e
        {
            let facts = facts.entry(ri(*r)).or_default();
            facts.data |= keyed(*f);
            match e {
                ConceptExpr::Max(..) if asked => {
                    facts.asked.insert((r.role_id(), *f));
                    facts.given = true;
                }
                ConceptExpr::Max(..) => {
                    facts.demanded.insert((r.role_id(), *f));
                    if how == Use::Loose {
                        facts.loose.insert((r.role_id(), *f));
                        facts.asked_value |= !keyed(*f);
                    }
                }
                ConceptExpr::Min(..) if asked => {
                    facts.asked_least.insert((r.role_id(), *f));
                    facts.limited = true;
                    facts.asked_value = true;
                }
                ConceptExpr::Min(..) => {
                    facts.demanded_least.insert((r.role_id(), *f));
                    if how == Use::Loose && keyed(*f) {
                        facts.loose_least.insert(*f);
                    }
                }
                ConceptExpr::All(..) => {
                    facts.filtered |= !asked;
                    if !asked {
                        facts.filters.insert(*f);
                    }
                    facts.given |= asked;
                }
                _ => {
                    facts.limited |= asked;
                    facts.asked_value |= asked;
                    facts.given |= !asked;
                }
            }
        }
        match e {
            ConceptExpr::Not(d) | ConceptExpr::Max(_, _, d) => {
                todo.push((*d, if asked { Use::Loose } else { Use::Asked }));
            }
            ConceptExpr::And(ds) => todo.extend(ds.iter().map(|&d| (d, how))),
            ConceptExpr::Or(ds) => todo.extend(ds.iter().map(|&d| (d, how.inside()))),
            ConceptExpr::Some(_, d) | ConceptExpr::All(_, d) | ConceptExpr::Min(_, _, d) => {
                todo.push((*d, how.inside()));
            }
            // What a class is told holds wherever it is used.
            ConceptExpr::Atomic(id) if how == Use::Loose => {
                let sups = told.get(id).into_iter().flatten();
                todo.extend(sups.map(|&c| (c, Use::Loose)));
            }
            ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Atomic(_)
            | ConceptExpr::Nominal(_)
            | ConceptExpr::SelfRestriction(_) => {}
        }
    }
    // Above every data property without an axiom that says so.
    let top = crate::top_bottom_roles::OWL_TOP_DATA_PROPERTY;
    if let Some(top) = out.vocabulary.role_id(top) {
        for (&r, f) in &facts {
            if f.data {
                uf.union(r, top.index() as usize);
            }
        }
    }
    let mut joined: HashMap<usize, CountFacts> = HashMap::new();
    for (r, f) in facts {
        let all = joined.entry(uf.find(r)).or_default();
        all.data |= f.data;
        all.asked.extend(f.asked);
        all.demanded.extend(f.demanded);
        all.loose.extend(f.loose);
        all.filtered |= f.filtered;
        all.limited |= f.limited;
        all.asked_least.extend(f.asked_least);
        all.demanded_least.extend(f.demanded_least);
        all.given |= f.given;
        all.loose_least.extend(f.loose_least);
        all.filters.extend(f.filters);
        all.asked_value |= f.asked_value;
    }
    let least = |p: &CountFacts| {
        p.asked_least.iter().any(|least| {
            keyed(least.1) && (p.given || p.demanded_least.iter().any(|other| other != least))
        })
    };
    let loose = |p: &CountFacts| {
        p.loose.iter().any(|most| {
            keyed(most.1) && (p.given || p.demanded_least.iter().any(|other| other != most))
        })
    };
    joined.values().any(|p| {
        least(p)
            || loose(p)
            || !p.loose_least.is_empty() && p.asked_value
            || (p.loose_least.iter()).any(|least| p.filters.iter().any(|f| f != least))
            || p.data
                && p.asked.iter().any(|&(r, f)| {
                    let unqualified = !keyed(f);
                    p.filtered
                        || p.limited && !unqualified
                        || (p.demanded.iter())
                            .any(|&(q, g)| (q, g) != (r, f) && (!unqualified || keyed(g)))
                })
    })
}

/// #651: a data filter the main tableau cannot count against (a `plain:` or `lang:`
/// key, which have no counting range, or the complement of a data range) on a role
/// that also carries a qualified count (`≥n r.K` with `n ≥ 1`, or `¬≤k r.K`).
/// `Range(d, rdf:PlainLiteral)` with `≥2 d.{1, 2}` is inconsistent (`HermiT`), and
/// nothing refutes it: the count creates no successor and the filter is no bucket.
/// The reverse counts too: a count over an uncounted key (`≥2 d.{"a"@en, "b"@en}`) on a
/// role with any data filter. A role is filtered when it or a super-role carries the
/// filter.
fn uncounted_filter_risk(out: &InternalOntology) -> bool {
    use crate::ir::RoleId;
    use std::collections::HashSet;
    let key_iri = |c: ConceptId| match out.concepts.get(c) {
        ConceptExpr::Atomic(id) => Some(out.vocabulary.class_iri(*id)),
        _ => None,
    };
    // #760: the `xsd:dateTimeStamp` key `S` has no counting range either, alone or in
    // the conjunction a restricted or intersected `dateTimeStamp` lowers to.
    let dts = dts_dkey_iri();
    let is_dts = |c: ConceptId| key_iri(c).is_some_and(|iri| iri == dts);
    let uncounted = |f: ConceptId| match out.concepts.get(f) {
        ConceptExpr::Not(inner) => key_iri(*inner).is_some_and(is_dkey_iri),
        ConceptExpr::Atomic(_) => key_iri(f).is_some_and(|iri| {
            iri == plain_dkey_iri() || parse_lang_dkey_iri(iri).is_some() || iri == dts
        }),
        ConceptExpr::And(args) => args.iter().any(|a| is_dts(*a)),
        _ => false,
    };
    let mut filtered: HashSet<RoleId> = HashSet::new();
    for e in out.concepts.iter_exprs() {
        if let ConceptExpr::All(Role::Named(r), f) = e
            && uncounted(*f)
        {
            filtered.insert(*r);
        }
    }
    for ax in &out.axioms {
        if let Axiom::ObjectPropertyRange {
            role: Role::Named(r),
            range,
        } = ax
            && uncounted(*range)
        {
            filtered.insert(*r);
        }
    }
    loop {
        let before = filtered.len();
        for ax in &out.axioms {
            if let Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(Role::Named(q)),
                sup: Role::Named(p),
            } = ax
                && filtered.contains(p)
            {
                filtered.insert(*q);
            }
        }
        if filtered.len() == before {
            break;
        }
    }
    let is_key = |f: ConceptId| key_iri(f).is_some_and(is_dkey_iri);
    let counted = |r: &RoleId, f: &ConceptId| filtered.contains(r) && is_key(*f);
    // The reverse: a count over an uncounted key (`≥2 d.{"a"@en, "b"@en}`) on a role
    // with any data filter (`Range(d, xsd:string)`); the count is no bucket either.
    let any_filtered = |r: &RoleId| {
        filtered.contains(r)
            || out.concepts.iter_exprs().any(|e| {
                matches!(e, ConceptExpr::All(Role::Named(x), f) if x == r && is_key(*f))
            })
            || out.axioms.iter().any(|ax| {
                matches!(ax, Axiom::ObjectPropertyRange { role: Role::Named(x), range } if x == r && is_key(*range))
            })
    };
    let demand = |r: &RoleId, f: &ConceptId| counted(r, f) || (uncounted(*f) && any_filtered(r));
    out.concepts.iter_exprs().any(|e| match e {
        ConceptExpr::Min(n, Role::Named(r), f) => *n >= 1 && demand(r, f),
        ConceptExpr::Not(inner) => matches!(out.concepts.get(*inner),
            ConceptExpr::Max(_, Role::Named(r), f) if demand(r, f)),
        _ => false,
    })
}

/// #645: a `DisjointDataProperties` (lowered to `DisjointObjectProperties`) over data
/// roles. The main tableau decides a shared SINGLE value of one bucket on such a pair,
/// but not a pigeonhole (`≥2 d.{1,2}` or `≥2 d` over booleans beside `∃e`), a value
/// compared across buckets (integer `1` vs decimal `1.0`, an IEEE point vs an
/// enumeration), a language-tagged value (no counting range), the IEEE zero point
/// (two values since #590), or a filter that reaches a member through another
/// super-property. Any such pair therefore sets the case-split signal: a negative
/// answer about it ("satisfiable", "consistent") may be wrong. A role counts as a data
/// role when the property hierarchy connects it, up or down, to a role carrying a
/// `DKey`, so `d1 ⊑ d`, `d1 ⊑ p`, `Range(p, {1})` makes `d` one.
fn disjoint_data_value_risk(out: &InternalOntology) -> bool {
    use crate::ir::RoleId;
    use std::collections::HashSet;
    let groups: Vec<&Vec<Role>> = out
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::DisjointObjectProperties(rs) => Some(rs),
            _ => None,
        })
        .collect();
    if groups.is_empty() {
        return false;
    }
    let is_key = |c: ConceptId| {
        matches!(out.concepts.get(c), ConceptExpr::Atomic(id)
            if is_dkey_iri(out.vocabulary.class_iri(*id)))
    };
    let mut data: HashSet<RoleId> = HashSet::new();
    for e in out.concepts.iter_exprs() {
        if let ConceptExpr::Some(Role::Named(r), f)
        | ConceptExpr::All(Role::Named(r), f)
        | ConceptExpr::Min(_, Role::Named(r), f)
        | ConceptExpr::Max(_, Role::Named(r), f) = e
            && is_key(*f)
        {
            data.insert(*r);
        }
    }
    for ax in &out.axioms {
        if let Axiom::ObjectPropertyRange {
            role: Role::Named(r),
            range,
        } = ax
            && is_key(*range)
        {
            data.insert(*r);
        }
    }
    if data.is_empty() {
        return false;
    }
    // Close over the property hierarchy in both directions.
    loop {
        let before = data.len();
        for ax in &out.axioms {
            match ax {
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Role(Role::Named(q)),
                    sup: Role::Named(p),
                } if data.contains(q) || data.contains(p) => {
                    data.insert(*q);
                    data.insert(*p);
                }
                Axiom::EquivalentObjectProperties(rs)
                    if rs
                        .iter()
                        .any(|r| matches!(r, Role::Named(x) if data.contains(x))) =>
                {
                    for r in rs {
                        if let Role::Named(x) = r {
                            data.insert(*x);
                        }
                    }
                }
                _ => {}
            }
        }
        if data.len() == before {
            break;
        }
    }
    groups.iter().any(|rs| {
        rs.iter()
            .filter(|r| matches!(r, Role::Named(x) if data.contains(x)))
            .count()
            >= 2
    })
}

/// #589: the typed `DKey` buckets of one ontology, as `seed_dkey_subsumptions` built them.
struct SplitBuckets<'a> {
    int: &'a [(ClassId, IntSet)],
    int_oneof: &'a [(ClassId, std::collections::BTreeSet<i64>)],
    dec: &'a [(ClassId, OrdRange<Decimal>)],
    dec_oneof: &'a [(ClassId, std::collections::BTreeSet<Decimal>)],
    float: &'a [(ClassId, FloatRange)],
    float_oneof: &'a [(
        ClassId,
        std::collections::BTreeSet<crate::data_axioms::OrdF64>,
    )],
    double: &'a [(ClassId, FloatRange)],
    double_oneof: &'a [(
        ClassId,
        std::collections::BTreeSet<crate::data_axioms::OrdF64>,
    )],
    date: &'a [(ClassId, OrdRange<DateKey>)],
    date_oneof: &'a [(ClassId, std::collections::BTreeSet<DateKey>)],
    dt: &'a [(ClassId, OrdRange<DateTimeKey>)],
    dt_oneof: &'a [(ClassId, std::collections::BTreeSet<DateTimeKey>)],
    str: &'a [(ClassId, StrSet)],
    lang: &'a [(ClassId, LangSet)],
    bool: &'a [(ClassId, StrSet)],
    uri: &'a [(ClassId, StrSet)],
    plain: &'a [ClassId],
}

/// #589: one key of a value space, as the split-risk detector sees it.
enum SplitKey<'a> {
    Int(&'a IntSet),
    IntPts(&'a std::collections::BTreeSet<i64>),
    Dec(&'a OrdRange<Decimal>),
    DecPts(&'a std::collections::BTreeSet<Decimal>),
    /// The range, and whether it is `xsd:float` (single precision) rather than double.
    Float(FloatRange, bool),
    FloatPts(&'a std::collections::BTreeSet<crate::data_axioms::OrdF64>),
    Date(&'a OrdRange<DateKey>),
    DatePts(&'a std::collections::BTreeSet<DateKey>),
    Dt(&'a OrdRange<DateTimeKey>),
    DtPts(&'a std::collections::BTreeSet<DateTimeKey>),
    Str(&'a StrSet),
    Lang(&'a LangSet),
    /// `rdf:PlainLiteral`: every string and every language-tagged string.
    Plain,
}

impl SplitKey<'_> {
    /// One value exactly. Signed zero by the OWL 2 rules (#590): a literal zero point
    /// and a sign-exact enumeration member are one value each, while the degenerate
    /// facet range `[0, 0]` (written `[-0, +0]`) holds both zeros, so it is not a point
    /// and a key meeting it can be flagged.
    fn is_point(&self) -> bool {
        match self {
            SplitKey::Int(s) => enumerate_int_set(s, 1).is_some_and(|v| v.len() == 1),
            SplitKey::IntPts(s) => s.len() == 1,
            SplitKey::Dec(r) => decimal_point(r).is_some(),
            SplitKey::DecPts(s) => s.len() == 1,
            SplitKey::Float(r, _) => float_range_point_value(r, 1).is_some(),
            SplitKey::FloatPts(s) => s.len() == 1,
            SplitKey::Date(r) => ord_range_point(r, 1).is_some(),
            SplitKey::DatePts(s) => s.len() == 1,
            SplitKey::Dt(r) => ord_range_point(r, 1).is_some(),
            SplitKey::DtPts(s) => s.len() == 1,
            SplitKey::Str(StrSet::Set(s)) => s.len() == 1,
            SplitKey::Lang(LangSet::Set(s)) => s.len() == 1,
            SplitKey::Str(StrSet::Top | StrSet::Lang(_))
            | SplitKey::Lang(LangSet::Top)
            | SplitKey::Plain => false,
        }
    }

    /// #645: how many values the key holds, when that is exact and at most `cap`;
    /// `None` otherwise. Errs only upward (an IEEE zero member counts as two), because
    /// the capacity fold reads it as a bound and a count too small would fold a
    /// satisfiable count to `⊥`. Nothing is counted for string, language-tagged or plain
    /// `Top` keys, decimal or IEEE intervals (dense or huge), or ranged dates.
    fn value_count(&self, cap: usize) -> Option<usize> {
        let small = |n: usize| (n <= cap).then_some(n);
        match self {
            SplitKey::Int(s) => enumerate_int_set(s, cap).map(|v| v.len()),
            SplitKey::IntPts(s) => small(s.len()),
            SplitKey::DecPts(s) => small(s.len()),
            SplitKey::DatePts(s) => small(s.len()),
            SplitKey::DtPts(s) => small(s.len()),
            SplitKey::FloatPts(s) => small(s.len() + s.iter().filter(|v| v.0 == 0.0).count()),
            SplitKey::Str(StrSet::Set(s)) => small(s.len()),
            SplitKey::Lang(LangSet::Set(s)) => small(s.len()),
            _ if self.is_empty() => Some(0),
            SplitKey::Dec(r) => decimal_point(r).map(|_| 1),
            SplitKey::Float(r, _) => {
                float_range_point_value(r, 1).map(|v| v.len() + usize::from(v[0].0 == 0.0))
            }
            SplitKey::Date(r) => ord_range_point(r, 1).map(|_| 1),
            SplitKey::Dt(r) => ord_range_point(r, 1).map(|_| 1),
            SplitKey::Str(StrSet::Top | StrSet::Lang(_))
            | SplitKey::Lang(LangSet::Top)
            | SplitKey::Plain => None,
        }
    }

    /// No value at all: `int[5,1]`, an exclusive `(1,2)`, `decimal(1.0, 1.0]`, or float
    /// bounds with no representable value strictly between them. Such a key needs no
    /// split, but the engines treat it as an atom like any other, so `C ⊑ ∃d.int[5,1]`
    /// leaves `C` satisfiable where it is not: the same certified miss, so it counts.
    fn is_empty(&self) -> bool {
        match self {
            SplitKey::Int(s) => s
                .ranges()
                .iter()
                .all(|r| matches!((r.min, r.max), (Some(lo), Some(hi)) if lo > hi)),
            SplitKey::IntPts(s) => s.is_empty(),
            SplitKey::Dec(r) => r.is_empty(),
            SplitKey::DecPts(s) => s.is_empty(),
            SplitKey::Float(r, single) => float_range_holds_nothing(*r, *single),
            SplitKey::FloatPts(s) => s.is_empty(),
            SplitKey::Date(r) => r.is_empty(),
            SplitKey::DatePts(s) => s.is_empty(),
            SplitKey::Dt(r) => r.is_empty(),
            SplitKey::DtPts(s) => s.is_empty(),
            SplitKey::Str(StrSet::Set(s)) => s.is_empty(),
            SplitKey::Lang(LangSet::Set(s)) => s.is_empty(),
            SplitKey::Str(StrSet::Top | StrSet::Lang(_))
            | SplitKey::Lang(LangSet::Top)
            | SplitKey::Plain => false,
        }
    }

    /// Whether the two keys may share a value. `true` wherever it is not decided
    /// exactly: a wrong `true` only flags one key too many.
    fn may_meet(&self, other: &Self) -> bool {
        use SplitKey as K;
        let int_hull_meets = |s: &IntSet, d: &OrdRange<Decimal>| {
            s.ranges().iter().any(|r| {
                let hull = OrdRange {
                    min: r.min.and_then(int_as_decimal),
                    min_incl: true,
                    max: r.max.and_then(int_as_decimal),
                    max_incl: true,
                };
                // An unparseable bound reads as unbounded: wider, so "meets" errs safe.
                !hull.disjoint(d)
            })
        };
        match (self, other) {
            (K::Int(a), K::Int(b)) => !a.disjoint(b),
            (K::Int(a), K::IntPts(p)) | (K::IntPts(p), K::Int(a)) => {
                p.iter().any(|v| a.contains(*v))
            }
            (K::Int(a), K::Dec(d)) | (K::Dec(d), K::Int(a)) => int_hull_meets(a, d),
            // Exact since #641: a fractional decimal is no integer, a whole one is compared
            // as an `i128`, and one past `i128` lies beyond every `i64` bound
            // (`int_set_holds_decimal`). Before, a whole decimal past `i64` counted as
            // meeting every integer key (Fable review of #639, `pBa`).
            (K::Int(a), K::DecPts(p)) | (K::DecPts(p), K::Int(a)) => {
                p.iter().any(|v| int_set_holds_decimal(a, v))
            }
            (K::IntPts(a), K::IntPts(b)) => !a.is_disjoint(b),
            (K::IntPts(a), K::Dec(d)) | (K::Dec(d), K::IntPts(a)) => a
                .iter()
                .any(|v| int_as_decimal(*v).is_none_or(|x| d.contains(&x))),
            (K::IntPts(a), K::DecPts(p)) | (K::DecPts(p), K::IntPts(a)) => a
                .iter()
                .any(|v| int_as_decimal(*v).is_none_or(|x| p.contains(&x))),
            (K::Dec(a), K::Dec(b)) => !a.disjoint(b),
            (K::Dec(a), K::DecPts(p)) | (K::DecPts(p), K::Dec(a)) => {
                p.iter().any(|v| a.contains(v))
            }
            (K::DecPts(a), K::DecPts(b)) => !a.is_disjoint(b),
            (K::Float(a, _), K::Float(b, _)) => !a.disjoint(*b),
            (K::Float(a, _), K::FloatPts(p)) | (K::FloatPts(p), K::Float(a, _)) => {
                p.iter().any(|v| a.contains(v.0))
            }
            (K::FloatPts(a), K::FloatPts(b)) => !a.is_disjoint(b),
            (K::Date(a), K::Date(b)) => !a.disjoint(b),
            (K::Date(a), K::DatePts(p)) | (K::DatePts(p), K::Date(a)) => {
                p.iter().any(|v| a.contains(v))
            }
            (K::DatePts(a), K::DatePts(b)) => !a.is_disjoint(b),
            (K::Dt(a), K::Dt(b)) => !a.disjoint(b),
            (K::Dt(a), K::DtPts(p)) | (K::DtPts(p), K::Dt(a)) => p.iter().any(|v| a.contains(v)),
            (K::DtPts(a), K::DtPts(b)) => !a.is_disjoint(b),
            (K::Str(a), K::Str(b)) => !a.disjoint(b),
            (K::Lang(a), K::Lang(b)) => !a.disjoint(b),
            // Undecided pairs (only the plain key here): assume they meet.
            _ => true,
        }
    }
}

/// #589: count the `DKey` classes that may need reasoning by cases. A key `K` is
/// counted when it is not a single value and some other key `K'` of the same value
/// space may meet it while no `K ⊑ K'` edge was seeded. "Seeded", not semantic
/// inclusion: a true inclusion `seed_dkey_subsumptions` leaves out (#588's zero at an
/// IEEE bound, ordered ranges finite only as points) is the same gap and must count.
///
/// Every miss of #589 and its plan review needs such a pair: a key covered by others
/// (`∃d.{1,2}`, `hasValue(d,1)`, `hasValue(d,2)`), a range narrowing a filler
/// (`Range(d, ≥0)`, `∃d.(≤1)`), a boolean or string set against its points, float
/// neighbours. The pair scans are role-blind and polarity-blind; [`SplitRelevance`]
/// then keeps only the keys on a role component where a split can matter (#589 D), so a
/// cover on another property, or ranges against asserted literals, no longer count. It
/// still over-flags, and it never changes an answer, only the certificate.
fn count_dkey_split_risks(
    out: &mut InternalOntology,
    seeded_from: usize,
    b: &SplitBuckets<'_>,
    extended: &[ClassId],
    stamp: Option<ClassId>,
) -> usize {
    use SplitKey as K;
    let ids: std::collections::HashSet<ClassId> = [
        b.int.iter().map(|(c, _)| *c).collect::<Vec<_>>(),
        b.int_oneof.iter().map(|(c, _)| *c).collect(),
        b.dec.iter().map(|(c, _)| *c).collect(),
        b.dec_oneof.iter().map(|(c, _)| *c).collect(),
        b.float.iter().map(|(c, _)| *c).collect(),
        b.float_oneof.iter().map(|(c, _)| *c).collect(),
        b.double.iter().map(|(c, _)| *c).collect(),
        b.double_oneof.iter().map(|(c, _)| *c).collect(),
        b.date.iter().map(|(c, _)| *c).collect(),
        b.date_oneof.iter().map(|(c, _)| *c).collect(),
        b.dt.iter().map(|(c, _)| *c).collect(),
        b.dt_oneof.iter().map(|(c, _)| *c).collect(),
        b.str.iter().map(|(c, _)| *c).collect(),
        b.lang.iter().map(|(c, _)| *c).collect(),
        b.bool.iter().map(|(c, _)| *c).collect(),
        b.uri.iter().map(|(c, _)| *c).collect(),
        b.plain.to_vec(),
    ]
    .into_iter()
    .flatten()
    .collect();
    // The `DKey ⊑ DKey` edges `seed_dkey_subsumptions` emitted: only its own axioms are
    // read (an ontology can hold millions of others; `ore_ont_5368` has 18.6 M). A
    // hand-written edge between synthetic `DKey` IRIs is not a seeded one, so ignoring
    // it only flags more.
    let mut told: std::collections::HashSet<(ClassId, ClassId)> = std::collections::HashSet::new();
    for ax in &out.axioms[seeded_from.min(out.axioms.len())..] {
        if let Axiom::SubClassOf { sub, sup } = ax
            && let (ConceptExpr::Atomic(a), ConceptExpr::Atomic(c)) =
                (out.concepts.get(*sub), out.concepts.get(*sup))
            && ids.contains(a)
            && ids.contains(c)
        {
            told.insert((*a, *c));
        }
    }
    let mut flagged: std::collections::HashSet<ClassId> = std::collections::HashSet::new();
    let mut numeric: Vec<(ClassId, K<'_>)> = Vec::new();
    numeric.extend(b.int.iter().map(|(c, r)| (*c, K::Int(r))));
    numeric.extend(b.int_oneof.iter().map(|(c, s)| (*c, K::IntPts(s))));
    numeric.extend(b.dec.iter().map(|(c, r)| (*c, K::Dec(r))));
    numeric.extend(b.dec_oneof.iter().map(|(c, s)| (*c, K::DecPts(s))));
    scan_ordered(&numeric, numeric_hull, &told, &mut flagged);
    for (ranges, oneofs, single) in [
        (b.float, b.float_oneof, true),
        (b.double, b.double_oneof, false),
    ] {
        let mut space: Vec<(ClassId, K<'_>)> = ranges
            .iter()
            .map(|(c, r)| (*c, K::Float(*r, single)))
            .collect();
        space.extend(oneofs.iter().map(|(c, s)| (*c, K::FloatPts(s))));
        scan_ordered(&space, float_hull, &told, &mut flagged);
    }
    let mut date: Vec<(ClassId, K<'_>)> = b.date.iter().map(|(c, r)| (*c, K::Date(r))).collect();
    date.extend(b.date_oneof.iter().map(|(c, s)| (*c, K::DatePts(s))));
    scan_ordered(&date, date_hull, &told, &mut flagged);
    let mut dt: Vec<(ClassId, K<'_>)> = b.dt.iter().map(|(c, r)| (*c, K::Dt(r))).collect();
    dt.extend(b.dt_oneof.iter().map(|(c, s)| (*c, K::DtPts(s))));
    scan_ordered(&dt, datetime_hull, &told, &mut flagged);
    // Strings and language-tagged strings, with `rdf:PlainLiteral` over both. A bare
    // `rdf:langString` (`LangSet::Top`) joins the string space too: `HermiT` reads it as
    // holding plain strings (RDF 1.1 does not; the type is outside the OWL 2 map, see the
    // family-disjointness note above), and
    // no `str ⊑ lang` edge is seeded, so `hasValue(d,"a")` against `∃d.rdf:langString`
    // is a miss relative to them. Undecided `Str`/`Lang` pairs count as meeting.
    let mut text: Vec<(ClassId, K<'_>)> = b.str.iter().map(|(c, s)| (*c, K::Str(s))).collect();
    text.extend(b.plain.iter().map(|c| (*c, K::Plain)));
    text.extend(
        b.lang
            .iter()
            .filter(|(_, s)| matches!(s, LangSet::Top))
            .map(|(c, s)| (*c, K::Lang(s))),
    );
    scan_text(&text, &told, &mut flagged);
    let mut lang: Vec<(ClassId, K<'_>)> = b.lang.iter().map(|(c, s)| (*c, K::Lang(s))).collect();
    lang.extend(b.plain.iter().map(|c| (*c, K::Plain)));
    scan_text(&lang, &told, &mut flagged);
    for bucket in [b.bool, b.uri] {
        let space: Vec<(ClassId, K<'_>)> = bucket.iter().map(|(c, s)| (*c, K::Str(s))).collect();
        scan_text(&space, &told, &mut flagged);
    }
    if flagged.is_empty() && extended.is_empty() {
        return 0;
    }
    // D: keep only the flagged keys a split can matter for (`SplitRelevance`). A filter
    // on the set above, so it never counts a key the scans did not.
    let keys = split_key_index(b);
    let relevance = SplitRelevance::build(out, seeded_from, &keys, &told);
    flagged.retain(|k| relevance.counts(*k, &keys));
    if !extended.is_empty() {
        datetime::flag_combinations(out, &relevance, b, extended, stamp, &mut flagged);
    }
    flagged.len()
}

/// #589 D: the value spaces a key's values may lie in, one bit each. Two keys whose sets
/// share no bit share no value.
const SP_NUM: u16 = 1;
const SP_FLOAT: u16 = 1 << 1;
const SP_DOUBLE: u16 = 1 << 2;
const SP_DATE: u16 = 1 << 3;
const SP_DT: u16 = 1 << 4;
const SP_TEXT: u16 = 1 << 5;
const SP_LANG: u16 = 1 << 6;
const SP_BOOL: u16 = 1 << 7;
const SP_URI: u16 = 1 << 8;

/// #589 D: every bucketed key, with its value spaces and its [`SplitKey`]. A key found in
/// two buckets (not expected) gets every space and no `SplitKey`, so it reads as meeting
/// everything, never as a point and never as empty: the safe reading on each use.
type SplitKeyIndex<'a> = std::collections::HashMap<ClassId, (u16, Option<SplitKey<'a>>)>;

fn split_key_index<'a>(b: &SplitBuckets<'a>) -> SplitKeyIndex<'a> {
    use SplitKey as K;
    let mut index: SplitKeyIndex<'a> = std::collections::HashMap::new();
    let mut put = |c: ClassId, space: u16, key: K<'a>| {
        index
            .entry(c)
            .and_modify(|e| *e = (u16::MAX, None))
            .or_insert((space, Some(key)));
    };
    for (c, r) in b.int {
        put(*c, SP_NUM, K::Int(r));
    }
    for (c, s) in b.int_oneof {
        put(*c, SP_NUM, K::IntPts(s));
    }
    for (c, r) in b.dec {
        put(*c, SP_NUM, K::Dec(r));
    }
    for (c, s) in b.dec_oneof {
        put(*c, SP_NUM, K::DecPts(s));
    }
    for (c, r) in b.float {
        put(*c, SP_FLOAT, K::Float(*r, true));
    }
    for (c, s) in b.float_oneof {
        put(*c, SP_FLOAT, K::FloatPts(s));
    }
    for (c, r) in b.double {
        put(*c, SP_DOUBLE, K::Float(*r, false));
    }
    for (c, s) in b.double_oneof {
        put(*c, SP_DOUBLE, K::FloatPts(s));
    }
    for (c, r) in b.date {
        put(*c, SP_DATE, K::Date(r));
    }
    for (c, s) in b.date_oneof {
        put(*c, SP_DATE, K::DatePts(s));
    }
    for (c, r) in b.dt {
        put(*c, SP_DT, K::Dt(r));
    }
    for (c, s) in b.dt_oneof {
        put(*c, SP_DT, K::DtPts(s));
    }
    for (c, s) in b.str {
        put(*c, SP_TEXT, K::Str(s));
    }
    // A bare `rdf:langString` joins the string space, as in the Step 1 text scan.
    for (c, s) in b.lang {
        let space = if matches!(s, LangSet::Top) {
            SP_LANG | SP_TEXT
        } else {
            SP_LANG
        };
        put(*c, space, K::Lang(s));
    }
    for c in b.plain {
        put(*c, SP_TEXT | SP_LANG, K::Plain);
    }
    for (c, s) in b.bool {
        put(*c, SP_BOOL, K::Str(s));
    }
    for (c, s) in b.uri {
        put(*c, SP_URI, K::Str(s));
    }
    index
}

/// #589 D: whether keys `a` and `b` may share a value. Unknown keys meet everything.
fn index_may_meet(keys: &SplitKeyIndex<'_>, a: ClassId, b: ClassId) -> bool {
    match (keys.get(&a), keys.get(&b)) {
        (Some((sa, Some(ka))), Some((sb, Some(kb)))) => sa & sb != 0 && ka.may_meet(kb),
        _ => true,
    }
}

/// #589 D: what the polarity walk learns about one role. The flags are independent facts
/// the relevance test combines, not a state, so they stay plain booleans.
#[derive(Default, Clone)]
#[allow(clippy::struct_excessive_bools)]
struct SplitRoleFacts {
    /// A data successor whose value is not one fixed literal: `∃`/`≥n` in positive NNF
    /// polarity with anything but a single point key as its filler.
    unpinned_generator: bool,
    /// The point keys of successors pinned to one literal (`hasValue`, a data assertion).
    pinned: Vec<ClassId>,
    /// Keys read in negative NNF polarity: these can land in a label as `¬K`, and making
    /// them true can break a model.
    negative: Vec<ClassId>,
    /// Keys a broadcast puts in every successor's label (a range, a positive `∀`, the
    /// choice of a `≤n`).
    broadcast_keys: Vec<ClassId>,
    /// A range or positive-NNF `∀`, whatever its filler: a nominal filler collapses
    /// successors without naming a key (`dkey_components`, 2026-07-30).
    broadcast: bool,
    /// Successors may be merged: functional, inverse-functional or a `≤n` in NNF.
    merge: bool,
    /// A generator whose filler names two keys or more.
    multi_key: bool,
    /// A generator of two successors or more (`≥n`, n ≥ 2): they need distinct values,
    /// which the one-node argument above does not cover (#645). Read as relevant.
    counting: bool,
    /// The role occurs in an axiom the walk does not model (disjoint, transitive,
    /// reflexive, `Self`, a role assertion): read as relevant.
    unmodelled: bool,
}

impl SplitRoleFacts {
    fn absorb(&mut self, o: &Self) {
        self.unpinned_generator |= o.unpinned_generator;
        self.pinned.extend_from_slice(&o.pinned);
        self.negative.extend_from_slice(&o.negative);
        self.broadcast_keys.extend_from_slice(&o.broadcast_keys);
        self.broadcast |= o.broadcast;
        self.merge |= o.merge;
        self.multi_key |= o.multi_key;
        self.counting |= o.counting;
        self.unmodelled |= o.unmodelled;
    }
}

/// #589 D: one step of the polarity walk. The walk is memoised on the whole visit, not
/// on the concept alone: interning makes one `∃d.{1}` both a generator (positive) and a
/// read (negative), and skipping the second visit would hide one of them.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct SplitVisit {
    cid: ConceptId,
    /// Negative NNF polarity.
    neg: bool,
    /// The role of the innermost restriction, range or `≤n` around this position.
    role: Option<crate::ir::RoleId>,
    /// A broadcast position on `role` (a range, a positive `∀`, a `≤n` filler).
    broadcast: bool,
}

/// #589 D: which Step 1 keys a value-level split can matter for.
///
/// A data node's label is a set S of keys asserted and a set N refuted. The engines treat
/// keys as atoms, so an answer is wrong only when an atom-level model holds a node with
/// no value in `⋂S ∖ ⋃N` (or one that forces a key whose truth breaks the model). Three
/// shapes, and what each needs on the node's role component:
///
/// - **cover** (`s_resid`): `⋂S ⊆ ⋃N`. Needs a key read in negative NNF polarity; a key
///   read only positively is monotone, so making it true never breaks a model.
/// - **joint emptiness** (`r_range_inter`, `{1,3}`/`{3,5}`/`{1,5}`): needs two positive
///   keys on one node, through a broadcast, a merge or a two-key filler.
/// - **single emptiness** (`em_*`): an empty key, counted wherever it is.
///
/// Counting (`≥3 d.{1,2}`: successors needing distinct values) is outside this argument,
/// so a component with a `≥n` generator, n ≥ 2, is relevant whatever else it holds.
///
/// A node exists only through a generator. A node pinned to a literal `p` is safe when
/// every key it meets has a told `p ⊑ K`; otherwise it counts. Components are an
/// undirected union over the role hierarchy, never directed: a merge on an ancestor
/// joins siblings' successors (Fable review of the D plan, `subread`, `supfun`).
///
/// A flagged key counts when it is empty, unanchored (reached outside any restriction,
/// range or `≤n`), never seen by the walk at all (fail closed), or seen on a relevant
/// component.
struct SplitRelevance {
    /// Per key, the role components (union-find roots) it occurs on.
    occurs: std::collections::HashMap<ClassId, Vec<usize>>,
    unanchored: std::collections::HashSet<ClassId>,
    relevant: std::collections::HashSet<usize>,
}

/// #589 D: a pinned-point check larger than this many pairs reads as relevant.
const SPLIT_PIN_PAIR_CAP: usize = 1 << 20;

impl SplitRelevance {
    fn counts(&self, k: ClassId, keys: &SplitKeyIndex<'_>) -> bool {
        let empty = keys
            .get(&k)
            .is_none_or(|(_, s)| s.as_ref().is_none_or(SplitKey::is_empty));
        empty
            || self.unanchored.contains(&k)
            || self
                .occurs
                .get(&k)
                .is_none_or(|cs| cs.iter().any(|c| self.relevant.contains(c)))
    }

    #[allow(clippy::too_many_lines)]
    fn build(
        out: &InternalOntology,
        seeded_from: usize,
        keys: &SplitKeyIndex<'_>,
        told: &ToldEdges,
    ) -> Self {
        use std::collections::{HashMap, HashSet};

        use crate::locality::UnionFind;

        let pool = &out.concepts;
        let num_roles = out.vocabulary.num_roles();
        let dkeys: HashSet<ClassId> = out
            .vocabulary
            .classes()
            .filter(|(_, iri)| is_dkey_iri(iri))
            .map(|(c, _)| c)
            .collect();
        let mut facts = vec![SplitRoleFacts::default(); num_roles];
        let mut occurs_role: HashMap<ClassId, Vec<usize>> = HashMap::new();
        let mut unanchored: HashSet<ClassId> = HashSet::new();
        let mut uf = UnionFind::new(num_roles.max(1));
        let ri = |r: Role| r.role_id().index() as usize;
        let mut seen: HashSet<SplitVisit> = HashSet::new();
        let mut stack: Vec<SplitVisit> = Vec::new();
        let top = |cid: ConceptId, neg: bool| SplitVisit {
            cid,
            neg,
            role: None,
            broadcast: false,
        };
        let axioms = &out.axioms[..seeded_from.min(out.axioms.len())];
        for ax in axioms {
            match ax {
                Axiom::SubClassOf { sub, sup } => {
                    stack.push(top(*sub, true));
                    stack.push(top(*sup, false));
                }
                Axiom::EquivalentClasses(cs) | Axiom::DisjointUnion { members: cs, .. } => {
                    for &c in cs {
                        stack.push(top(c, true));
                        stack.push(top(c, false));
                    }
                }
                Axiom::DisjointClasses(cs) => {
                    for &c in cs {
                        stack.push(top(c, true));
                    }
                }
                Axiom::ClassAssertion { class, .. } => stack.push(top(*class, false)),
                // `∃r.⊤ ⊑ F`: F applies to the subject, at positive polarity. A data
                // domain can hide a generator (`DataPropertyDomain(:e ∃d.{1,2})`).
                Axiom::ObjectPropertyDomain { domain, .. } => stack.push(top(*domain, false)),
                Axiom::ObjectPropertyRange { role, range } => {
                    facts[ri(*role)].broadcast = true;
                    stack.push(SplitVisit {
                        cid: *range,
                        neg: false,
                        role: Some(role.role_id()),
                        broadcast: true,
                    });
                }
                Axiom::SubObjectPropertyOf { sub, sup } => match sub {
                    SubRolePath::Role(r) => uf.union(ri(*r), ri(*sup)),
                    SubRolePath::Chain(parts) => {
                        for p in parts {
                            uf.union(ri(*p), ri(*sup));
                        }
                    }
                },
                Axiom::EquivalentObjectProperties(rs) => {
                    for w in rs.windows(2) {
                        uf.union(ri(w[0]), ri(w[1]));
                    }
                }
                Axiom::InverseObjectProperties(p, q) => uf.union(ri(*p), ri(*q)),
                Axiom::FunctionalRole(r) | Axiom::InverseFunctionalRole(r) => {
                    facts[ri(*r)].merge = true;
                }
                Axiom::DisjointObjectProperties(rs) => {
                    for r in rs {
                        facts[ri(*r)].unmodelled = true;
                    }
                }
                Axiom::TransitiveRole(r)
                | Axiom::SymmetricRole(r)
                | Axiom::AsymmetricRole(r)
                | Axiom::ReflexiveRole(r)
                | Axiom::IrreflexiveRole(r)
                | Axiom::ObjectPropertyAssertion { role: r, .. }
                | Axiom::NegativeObjectPropertyAssertion { role: r, .. } => {
                    facts[ri(*r)].unmodelled = true;
                }
                Axiom::SameIndividual(_)
                | Axiom::DifferentIndividuals(_)
                | Axiom::DeclareClass(_)
                | Axiom::DeclareObjectProperty(_)
                | Axiom::DeclareNamedIndividual(_) => {}
            }
            if let Axiom::DisjointUnion { class, .. } = ax
                && dkeys.contains(class)
            {
                unanchored.insert(*class);
            }
            while let Some(v) = stack.pop() {
                if !seen.insert(v) {
                    continue;
                }
                Self::step(
                    pool,
                    keys,
                    &dkeys,
                    v,
                    &mut facts,
                    &mut occurs_role,
                    &mut unanchored,
                    &mut stack,
                );
            }
        }
        // `owl:topDataProperty` is a super-property of every data property without a
        // told edge: wherever it occurs, every role joins one component.
        if let Some(t) = out
            .vocabulary
            .role_id(crate::top_bottom_roles::OWL_TOP_DATA_PROPERTY)
        {
            let t = t.index() as usize;
            for r in 0..num_roles {
                uf.union(r, t);
            }
        }
        let mut comps: HashMap<usize, SplitRoleFacts> = HashMap::new();
        for (r, f) in facts.iter().enumerate() {
            comps.entry(uf.find(r)).or_default().absorb(f);
        }
        let relevant: HashSet<usize> = comps
            .iter()
            .filter(|(_, f)| Self::component_relevant(f, keys, told))
            .map(|(c, _)| *c)
            .collect();
        let occurs = occurs_role
            .into_iter()
            .map(|(k, rs)| {
                let mut cs: Vec<usize> = rs.into_iter().map(|r| uf.find(r)).collect();
                cs.sort_unstable();
                cs.dedup();
                (k, cs)
            })
            .collect();
        Self {
            occurs,
            unanchored,
            relevant,
        }
    }

    /// (a) an unpinned successor with a negative read, a broadcast (a positive broadcast key,
    /// or any range or positive `∀`), a merge or a two-key filler; (b) a pinned literal meeting a negatively read or broadcast key with no
    /// told edge into it; (c) an axiom the walk does not model, or counting.
    fn component_relevant(f: &SplitRoleFacts, keys: &SplitKeyIndex<'_>, told: &ToldEdges) -> bool {
        if f.unmodelled || f.counting {
            return true;
        }
        // A positive key broadcast to every successor counts whatever produced it: a range,
        // a positive `∀`, or `¬∃d.¬K` (a negative `∃` over a complement, which `broadcast`
        // leaves unset because its filler is pure keys; Fable review of D, `notsome`).
        if f.unpinned_generator
            && (!f.negative.is_empty()
                || !f.broadcast_keys.is_empty()
                || f.broadcast
                || f.merge
                || f.multi_key)
        {
            return true;
        }
        if f.pinned.is_empty() {
            return false;
        }
        let mut pins = f.pinned.clone();
        pins.sort_unstable();
        pins.dedup();
        let mut read: Vec<ClassId> = f
            .negative
            .iter()
            .chain(&f.broadcast_keys)
            .copied()
            .collect();
        read.sort_unstable();
        read.dedup();
        if pins.len().saturating_mul(read.len()) > SPLIT_PIN_PAIR_CAP {
            return true;
        }
        pins.iter().any(|&p| {
            read.iter()
                .any(|&k| p != k && index_may_meet(keys, p, k) && !told.contains(&(p, k)))
        })
    }

    /// The point key a generator's filler pins its successor to, if any: the filler, in
    /// NNF at the generator's polarity, is one positive key holding exactly one value
    /// (`SplitKey::is_point`, so the zero range `[0, 0]` is not one, #640).
    fn pinned_point(
        pool: &ConceptPool,
        keys: &SplitKeyIndex<'_>,
        filler: ConceptId,
        filler_neg: bool,
    ) -> Option<ClassId> {
        let atom = match (pool.get(filler), filler_neg) {
            (ConceptExpr::Atomic(c), false) => *c,
            (ConceptExpr::Not(i), true) => match pool.get(*i) {
                ConceptExpr::Atomic(c) => *c,
                _ => return None,
            },
            _ => return None,
        };
        matches!(keys.get(&atom), Some((_, Some(k))) if k.is_point()).then_some(atom)
    }

    #[allow(clippy::too_many_arguments)]
    fn generator(
        pool: &ConceptPool,
        keys: &SplitKeyIndex<'_>,
        dkeys: &std::collections::HashSet<ClassId>,
        facts: &mut SplitRoleFacts,
        filler: ConceptId,
        filler_neg: bool,
        one: bool,
    ) {
        match Self::pinned_point(pool, keys, filler, filler_neg) {
            Some(p) if one => facts.pinned.push(p),
            _ => facts.unpinned_generator = true,
        }
        let mut named = std::collections::HashSet::new();
        collect_direct_dkeys(pool, filler, dkeys, &mut |c| {
            named.insert(c);
        });
        if named.len() >= 2 {
            facts.multi_key = true;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn step(
        pool: &ConceptPool,
        keys: &SplitKeyIndex<'_>,
        dkeys: &std::collections::HashSet<ClassId>,
        v: SplitVisit,
        facts: &mut [SplitRoleFacts],
        occurs_role: &mut std::collections::HashMap<ClassId, Vec<usize>>,
        unanchored: &mut std::collections::HashSet<ClassId>,
        stack: &mut Vec<SplitVisit>,
    ) {
        let at = |cid: ConceptId, neg: bool, r: Role, broadcast: bool| SplitVisit {
            cid,
            neg,
            role: Some(r.role_id()),
            broadcast,
        };
        let ri = |r: Role| r.role_id().index() as usize;
        match pool.get(v.cid) {
            ConceptExpr::Atomic(c) if dkeys.contains(c) => match v.role {
                None => {
                    unanchored.insert(*c);
                }
                Some(r) => {
                    let r = r.index() as usize;
                    occurs_role.entry(*c).or_default().push(r);
                    if v.neg {
                        facts[r].negative.push(*c);
                    } else if v.broadcast {
                        facts[r].broadcast_keys.push(*c);
                    }
                }
            },
            ConceptExpr::Not(i) => stack.push(SplitVisit {
                cid: *i,
                neg: !v.neg,
                ..v
            }),
            ConceptExpr::And(items) | ConceptExpr::Or(items) => {
                for &i in items {
                    stack.push(SplitVisit { cid: i, ..v });
                }
            }
            // Positive: a generator. Negative: NNF `∀r.¬f`, which puts `¬f` on every
            // successor: its keys are negative reads, recorded below. It counts as a
            // broadcast only when `f` is something other than `⊤` or keys (which no data
            // lowering produces), so the polarity check is not shadowed by it.
            ConceptExpr::Some(r, f) => {
                if v.neg {
                    if !matches!(pool.get(*f), ConceptExpr::Top)
                        && !filler_is_pure_dkey(pool, *f, dkeys)
                    {
                        facts[ri(*r)].broadcast = true;
                    }
                    stack.push(at(*f, true, *r, true));
                } else {
                    Self::generator(pool, keys, dkeys, &mut facts[ri(*r)], *f, false, true);
                    stack.push(at(*f, false, *r, false));
                }
            }
            // Positive: a broadcast. Negative: NNF `∃r.¬f`, a generator.
            ConceptExpr::All(r, f) => {
                if v.neg {
                    Self::generator(pool, keys, dkeys, &mut facts[ri(*r)], *f, true, true);
                    stack.push(at(*f, true, *r, false));
                } else {
                    facts[ri(*r)].broadcast = true;
                    stack.push(at(*f, false, *r, true));
                }
            }
            // Positive: `≥n`, a generator (pinned only for n ≤ 1). Negative: NNF
            // `≤(n-1) r.f`, a merge whose choice puts `f` or `¬f` on every successor.
            ConceptExpr::Min(n, r, f) => {
                if v.neg {
                    facts[ri(*r)].merge = true;
                    stack.push(at(*f, true, *r, true));
                    stack.push(at(*f, false, *r, true));
                } else {
                    facts[ri(*r)].counting |= *n >= 2;
                    Self::generator(pool, keys, dkeys, &mut facts[ri(*r)], *f, false, *n <= 1);
                    stack.push(at(*f, false, *r, false));
                }
            }
            // Positive: `≤n`, a merge with the choice. Negative: NNF `≥(n+1) r.f`, a
            // generator of at least one successor, never pinned.
            ConceptExpr::Max(n, r, f) => {
                if v.neg {
                    facts[ri(*r)].counting |= *n >= 1;
                    Self::generator(pool, keys, dkeys, &mut facts[ri(*r)], *f, false, false);
                    stack.push(at(*f, false, *r, false));
                } else {
                    facts[ri(*r)].merge = true;
                    stack.push(at(*f, true, *r, true));
                    stack.push(at(*f, false, *r, true));
                }
            }
            ConceptExpr::SelfRestriction(r) => facts[ri(*r)].unmodelled = true,
            ConceptExpr::Atomic(_)
            | ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Nominal(_) => {}
        }
    }
}

/// #589: the keys of one value space and the seeded edges, as both scans read them.
type SplitSpace<'a, 'k> = &'a [(ClassId, SplitKey<'k>)];
type ToldEdges = std::collections::HashSet<(ClassId, ClassId)>;

/// #589: whether `space[i]` meets `space[j]` with no seeded edge from it: the counting
/// rule, decided exactly once a scan has proposed the pair.
fn splits_against(space: SplitSpace<'_, '_>, told: &ToldEdges, i: usize, j: usize) -> bool {
    let ((ki, a), (kj, c)) = (&space[i], &space[j]);
    i != j && ki != kj && a.may_meet(c) && !told.contains(&(*ki, *kj))
}

/// #589: the keys `space` counts before any pair is looked at: an empty key always, a
/// point never. Returns the indices left to test against their partners.
fn split_candidates(
    space: SplitSpace<'_, '_>,
    flagged: &mut std::collections::HashSet<ClassId>,
) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, (k, a)) in space.iter().enumerate() {
        if flagged.contains(k) {
            continue;
        }
        if a.is_empty() {
            flagged.insert(*k);
        } else if !a.is_point() {
            out.push(i);
        }
    }
    out
}

/// A closed hull `(lo, hi)` of a key's values; `None` is unbounded on that side.
type Hull<T> = (Option<T>, Option<T>);

/// #589: the counting rule over an ordered value space, indexed. Every pair that may meet
/// has overlapping hulls, so a candidate is tested only against the keys whose hull
/// overlaps its own, found by binary search over the keys sorted by lower bound (those
/// starting inside the candidate's hull) and a walk back while the prefix maximum of the
/// upper bounds still reaches it (those starting before). The exact test then decides,
/// so 20,000 disjoint integer ranges no longer cost 20,000² comparisons (Fable review of
/// #639).
///
/// It flags every key the all-pairs scan flags, except against an empty partner (not
/// indexed, and flagged itself), which shares no value with the key. (A second corner,
/// an integer key against whole decimals past `i64`, closed when that arm became exact
/// with #641.) It never flags a key the all-pairs scan does not. Pinned on seeded random spaces against
/// a reference all-pairs scan (`split_scan_differential`).
fn scan_ordered<T: Ord + Clone>(
    space: SplitSpace<'_, '_>,
    hull: fn(&SplitKey<'_>) -> Option<Hull<T>>,
    told: &ToldEdges,
    flagged: &mut std::collections::HashSet<ClassId>,
) {
    let candidates = split_candidates(space, flagged);
    if candidates.is_empty() {
        return;
    }
    let hulls: Vec<Option<Hull<T>>> = space.iter().map(|(_, k)| hull(k)).collect();
    // A missing lower bound is -∞, a missing upper bound +∞; `x` is always finite here.
    let lo_lt = |lo: &Option<T>, x: &T| lo.as_ref().is_none_or(|v| v < x);
    let lo_le = |lo: &Option<T>, x: &T| lo.as_ref().is_none_or(|v| v <= x);
    let reaches = |hi: &Option<T>, x: &T| hi.as_ref().is_none_or(|v| v >= x);
    let mut order: Vec<usize> = (0..space.len()).filter(|&j| hulls[j].is_some()).collect();
    let lo_of = |j: usize| &hulls[j].as_ref().expect("indexed keys have a hull").0;
    let hi_of = |j: usize| &hulls[j].as_ref().expect("indexed keys have a hull").1;
    order.sort_by(|&x, &y| match (lo_of(x), lo_of(y)) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (Some(_), None) => std::cmp::Ordering::Greater,
        (Some(a), Some(b)) => a.cmp(b),
    });
    // prefix_hi[k]: the largest upper bound among order[..=k] (`None` = +∞).
    let mut prefix_hi: Vec<Option<T>> = Vec::with_capacity(order.len());
    for &j in &order {
        let next = match (prefix_hi.last(), hi_of(j)) {
            (None, h) => h.clone(),
            (Some(None), _) | (_, None) => None,
            (Some(Some(a)), Some(b)) => Some(if b > a { b.clone() } else { a.clone() }),
        };
        prefix_hi.push(next);
    }
    for i in candidates {
        let Some((lo, hi)) = &hulls[i] else {
            // No hull to index by (cannot happen for a non-empty key): test every key.
            if (0..space.len()).any(|j| splits_against(space, told, i, j)) {
                flagged.insert(space[i].0);
            }
            continue;
        };
        let start = lo
            .as_ref()
            .map_or(0, |l| order.partition_point(|&j| lo_lt(lo_of(j), l)));
        let end = hi.as_ref().map_or(order.len(), |h| {
            order.partition_point(|&j| lo_le(lo_of(j), h))
        });
        let mut hit = order[start..end.max(start)]
            .iter()
            .any(|&j| splits_against(space, told, i, j));
        if !hit && let Some(l) = lo {
            for k in (0..start).rev() {
                if !reaches(&prefix_hi[k], l) {
                    break;
                }
                let j = order[k];
                if reaches(hi_of(j), l) && splits_against(space, told, i, j) {
                    hit = true;
                    break;
                }
            }
        }
        if hit {
            flagged.insert(space[i].0);
        }
    }
}

/// #589: the counting rule over a string-like value space, indexed by value: a candidate
/// set is tested against the keys that share one of its values and against the keys that
/// hold every value (`xsd:string`, `rdf:PlainLiteral`, bare `rdf:langString`). Main's
/// string seeding is size-indexed for the same reason (Fable review of #639: 20,000
/// two-string enumerations cost 8.6× without it). Its flagged keys are exactly the
/// all-pairs scan's (`split_scan_differential`).
fn scan_text(
    space: SplitSpace<'_, '_>,
    told: &ToldEdges,
    flagged: &mut std::collections::HashSet<ClassId>,
) {
    let candidates = split_candidates(space, flagged);
    if candidates.is_empty() {
        return;
    }
    let values = |k: &SplitKey<'_>| -> Option<Vec<String>> {
        match k {
            SplitKey::Str(StrSet::Set(s)) => Some(s.iter().cloned().collect()),
            SplitKey::Lang(LangSet::Set(s)) => {
                Some(s.iter().map(|(lex, tag)| format!("{lex}@{tag}")).collect())
            }
            _ => None,
        }
    };
    let mut by_value: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();
    let mut universal: Vec<usize> = Vec::new();
    for (j, (_, k)) in space.iter().enumerate() {
        match values(k) {
            Some(vs) => {
                for v in vs {
                    by_value.entry(v).or_default().push(j);
                }
            }
            None => universal.push(j),
        }
    }
    for i in candidates {
        let hit = match values(&space[i].1) {
            None => (0..space.len()).any(|j| splits_against(space, told, i, j)),
            Some(vs) => {
                universal.iter().any(|&j| splits_against(space, told, i, j))
                    || vs.iter().any(|v| {
                        by_value
                            .get(v)
                            .is_some_and(|js| js.iter().any(|&j| splits_against(space, told, i, j)))
                    })
            }
        };
        if hit {
            flagged.insert(space[i].0);
        }
    }
}

/// #589: hulls of the integer/decimal space, in decimals (an integer bound that does not
/// convert reads as unbounded, which only widens the hull).
fn numeric_hull(k: &SplitKey<'_>) -> Option<Hull<Decimal>> {
    match k {
        SplitKey::Int(s) => {
            let comps: Vec<_> = s
                .ranges()
                .iter()
                .filter(|r| !matches!((r.min, r.max), (Some(lo), Some(hi)) if lo > hi))
                .collect();
            if comps.is_empty() {
                return None;
            }
            let lo = if comps.iter().any(|r| r.min.is_none()) {
                None
            } else {
                comps
                    .iter()
                    .filter_map(|r| r.min)
                    .min()
                    .and_then(int_as_decimal)
            };
            let hi = if comps.iter().any(|r| r.max.is_none()) {
                None
            } else {
                comps
                    .iter()
                    .filter_map(|r| r.max)
                    .max()
                    .and_then(int_as_decimal)
            };
            Some((lo, hi))
        }
        SplitKey::IntPts(p) => Some((
            p.first().and_then(|v| int_as_decimal(*v)),
            p.last().and_then(|v| int_as_decimal(*v)),
        )),
        SplitKey::Dec(r) => Some((r.min.clone(), r.max.clone())),
        SplitKey::DecPts(p) => Some((p.first().cloned(), p.last().cloned())),
        _ => Some((None, None)),
    }
}

/// #589: hulls of an IEEE space (float or double).
fn float_hull(k: &SplitKey<'_>) -> Option<Hull<crate::data_axioms::OrdF64>> {
    use crate::data_axioms::OrdF64;
    match k {
        SplitKey::Float(r, _) => Some((r.min.map(OrdF64::new), r.max.map(OrdF64::new))),
        SplitKey::FloatPts(p) => Some((p.first().copied(), p.last().copied())),
        _ => Some((None, None)),
    }
}

/// #589: hulls of the `xsd:date` space.
fn date_hull(k: &SplitKey<'_>) -> Option<Hull<DateKey>> {
    match k {
        SplitKey::Date(r) => Some((r.min, r.max)),
        SplitKey::DatePts(p) => Some((p.first().copied(), p.last().copied())),
        _ => Some((None, None)),
    }
}

/// #589: hulls of the `xsd:dateTime` space.
fn datetime_hull(k: &SplitKey<'_>) -> Option<Hull<DateTimeKey>> {
    match k {
        SplitKey::Dt(r) => Some((r.min, r.max)),
        SplitKey::DtPts(p) => Some((p.first().copied(), p.last().copied())),
        _ => Some((None, None)),
    }
}

/// Seed `DisjointClasses` between a RANGE bucket and an ENUMERATION bucket of the
/// SAME datatype (#42 item 2).
///
/// `DataHasValue` and facet restrictions land in the range bucket; `DataOneOf`
/// lands in a separate set bucket. Disjointness was seeded WITHIN each bucket and
/// never ACROSS, so `∃p.{5}` never clashed with `∀p.{1,2}` even though 5 ∉ {1,2}.
///
/// `xsd:string` was unaffected and that is the tell: for strings BOTH forms lower
/// to a `StrSet` in one bucket, so `StrSet::disjoint` already compared them. The
/// numeric and temporal datatypes split into two buckets and lost the comparison.
///
/// FP-CRITICAL DIRECTION, as for every `DisjointClasses` seeding: a wrong
/// "disjoint" is a false UNSAT. `disjoint` here means "no member of the set lies in
/// the range", decided by an exact `contains` per key.
///
/// The precondition that makes `contains` exact is that BOTH operands of a call
/// reached their `DKey` through the same datatype's parse path, so equal values are
/// bit-identical keys. That holds because the caller pairs each range bucket with
/// the enumeration bucket of the SAME datatype: `xsd:float` ranges and `xsd:float`
/// enumerations are both f32-parsed-then-widened, `xsd:double` is f64 on both
/// sides, `xsd:decimal` is the exact normalized-lexical `Decimal` on both, and
/// `date`/`dateTime` are timezone-free component tuples on both. This is the same
/// invariant the sibling `seed_disjoint_bucket` calls above already rely on — NOT
/// the weaker one that DP-1's value-membership path lacks, where the two lexicals
/// are independently authored and `xsd:float` must therefore be dropped.
///
/// Pairing ACROSS datatypes would break it and is not done here; the cross-datatype
/// direction is `seed_cross_bucket_disjoint`'s (#86), and it covers range-vs-range
/// only, so `∃p.{5}^^integer ⊓ ∀p.{1.0,2.0}^^double` stays a sound MISS.
///
/// ORACLES: `HermiT` confirms every same-datatype clash this seeds. Konclude confirms
/// all but the `xsd:date` one, where it reports `A ⊑ owl:Thing` — a further instance
/// of the under-reporting recorded elsewhere in this repo, not a semantic dispute.
/// That verdict is safe to rely on because `HermiT`'s own `xsd:date` pair is
/// DISCRIMINATING: value-outside-the-enumeration is unsatisfiable and
/// value-inside-it is satisfiable, so `HermiT` is reasoning about the dates rather
/// than refusing them. (`seed_cross_bucket_disjoint`'s note that `HermiT` throws
/// `UnsupportedDatatypeException` on `xsd:date` is about the CROSS-datatype
/// `date` × `dateTime` construction, and does not extend to this same-datatype
/// case — measured, not assumed.)
fn seed_range_oneof_disjoint<R, V>(
    out: &mut InternalOntology,
    ranges: &[(ClassId, R)],
    oneofs: &[(ClassId, std::collections::BTreeSet<V>)],
    contains: impl Fn(&R, &V) -> bool,
    components: Option<&DkeyComponents>,
) {
    if ranges.is_empty() || oneofs.is_empty() {
        return;
    }
    let reach = |k: &ClassId| -> Option<Option<&Vec<usize>>> {
        components.map_or(Some(None), |c| {
            if c.unanchored.contains(k) {
                return Some(None);
            }
            c.components.get(k).map(Some)
        })
    };
    let mut emitted: std::collections::HashSet<(ClassId, ClassId)> =
        std::collections::HashSet::new();
    for (r_cid, r) in ranges {
        let Some(rr) = reach(r_cid) else { continue };
        for (o_cid, set) in oneofs {
            let Some(ro) = reach(o_cid) else { continue };
            let shares = match (rr, ro) {
                (None, _) | (_, None) => true,
                (Some(a), Some(b)) => a.iter().any(|c| b.contains(c)),
            };
            if !shares {
                continue;
            }
            // Disjoint iff NO member of the enumeration lies in the range.
            if set.iter().any(|v| contains(r, v)) {
                continue;
            }
            let pair = if r_cid.index() <= o_cid.index() {
                (*r_cid, *o_cid)
            } else {
                (*o_cid, *r_cid)
            };
            if emitted.insert(pair) {
                let a = out.concepts.atomic(*r_cid);
                let b = out.concepts.atomic(*o_cid);
                out.axioms.push(Axiom::DisjointClasses(vec![a, b]));
            }
        }
    }
}

/// #556: told `DKey ⊑ DKey` edges between a RANGE bucket and an ENUMERATION bucket
/// of the SAME datatype, the subsumption half of [`seed_range_oneof_disjoint`].
///
/// - `oneof ⊑ range` when every member of the enumeration lies in the range.
/// - `range ⊑ oneof` when the range is finite (`values` lists it, capped at the
///   enumeration's size, since a larger range cannot fit) and every value in it is
///   a member.
///
/// Both are exact set inclusions over the bucket's exact key type, so an edge is
/// never claimed for sets that are not nested. A key with no listed value (empty)
/// gets no edge. Only a POINT range counts as finite for the IEEE and ordered
/// buckets (a sound miss otherwise). `O(ranges × enumerations)`; 7 of the 1,920 ORE
/// files carry a numeric enumeration (1 to 12 edges each, #556), and
/// `RUSTDL_DKEY_ONEOF_SEED=0` empties the enumeration buckets, which makes this a
/// no-op.
fn seed_range_oneof_subsumptions<R, V: Ord>(
    out: &mut InternalOntology,
    ranges: &[(ClassId, R)],
    oneofs: &[(ClassId, std::collections::BTreeSet<V>)],
    contains: impl Fn(&R, &V) -> bool,
    values: impl Fn(&R, usize) -> Option<Vec<V>>,
) {
    let push = |out: &mut InternalOntology, a: ClassId, b: ClassId| {
        let sub = out.concepts.atomic(a);
        let sup = out.concepts.atomic(b);
        out.axioms.push(Axiom::SubClassOf { sub, sup });
    };
    for (o_cid, set) in oneofs {
        if set.is_empty() {
            continue;
        }
        for (r_cid, r) in ranges {
            if set.iter().all(|v| contains(r, v)) {
                push(out, *o_cid, *r_cid);
            }
            if let Some(vals) = values(r, set.len())
                && !vals.is_empty()
                && vals.iter().all(|v| set.contains(v))
            {
                push(out, *r_cid, *o_cid);
            }
        }
    }
}

/// `v ∈ r` for the IEEE buckets, with signed zero by the OWL 2 rules (#590). A literal
/// zero point ([`FloatRange::zero_point_sign`]) holds one zero, by identity; every
/// other key is a facet range, which holds both zeros whenever it holds 0 (facets
/// compare by equality). Enumeration members are sign-exact (`parse_*_oneof_iri`).
#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "matches the `Fn(&R, &V)` shape every bucket's `contains` takes"
)]
#[allow(
    clippy::float_cmp,
    reason = "`== 0.0` is the intended test for either zero"
)]
fn float_range_holds_member(r: &FloatRange, v: &crate::data_axioms::OrdF64) -> bool {
    match r.zero_point_sign() {
        Some(negative) => v.0 == 0.0 && v.0.is_sign_negative() == negative,
        None => r.contains(v.0),
    }
}

/// The single value of a point IEEE range (`[p, p]`, both ends inclusive), with its
/// sign for a literal zero point. The degenerate facet range `[0, 0]` holds both
/// zeros; it lists nothing, so `[0, 0] ⊑ {+0, -0}` is not claimed (a sound miss that
/// `HermiT` shares). NaN never parses.
fn float_range_point_value(r: &FloatRange, _cap: usize) -> Option<Vec<crate::data_axioms::OrdF64>> {
    if let Some(negative) = r.zero_point_sign() {
        return Some(vec![crate::data_axioms::OrdF64(if negative {
            -0.0
        } else {
            0.0
        })]);
    }
    match (r.min, r.max) {
        (Some(lo), Some(hi))
            if lo.total_cmp(&hi).is_eq()
                && r.min_incl
                && r.max_incl
                && lo.total_cmp(&0.0).is_ne()
                && lo.total_cmp(&-0.0).is_ne() =>
        {
            Some(vec![crate::data_axioms::OrdF64::new(lo)])
        }
        _ => None,
    }
}

/// The single value of a point ordered range (`[p, p]`, both ends inclusive).
fn ord_range_point<T: Clone + PartialEq>(r: &OrdRange<T>, _cap: usize) -> Option<Vec<T>> {
    match (&r.min, &r.max) {
        (Some(lo), Some(hi)) if lo == hi && r.min_incl && r.max_incl => Some(vec![lo.clone()]),
        _ => None,
    }
}

/// The `DKey` classes of one bucket, without their decoded ranges or sets.
fn key_ids<T>(bucket: &[(ClassId, T)]) -> Vec<ClassId> {
    bucket.iter().map(|(c, _)| *c).collect()
}

/// One numeric-`DataOneOf` bucket: the `DKey` classes of that datatype paired
/// with their decoded value SETS. Empty when `RUSTDL_DKEY_ONEOF_SEED` is off.
type OneofBucket<T> = Vec<(ClassId, std::collections::BTreeSet<T>)>;

/// Collect every numeric-`DataOneOf` `DKey` class whose IRI `decode` recognizes,
/// paired with its decoded value set. Returns EMPTY when `enabled` is false, so
/// the flag-off path feeds `seed_bucket` / `seed_disjoint_bucket` nothing and is
/// byte-identical to not calling them at all.
fn collect_oneof_dkeys<T: Ord>(
    out: &InternalOntology,
    enabled: bool,
    decode: impl Fn(&str) -> Option<std::collections::BTreeSet<T>>,
) -> OneofBucket<T> {
    if !enabled {
        return Vec::new();
    }
    out.vocabulary
        .classes()
        .filter_map(|(cid, iri)| decode(iri).map(|r| (cid, r)))
        .collect()
}

/// Numeric-`DataOneOf` `DKey` seeding (2026-08-01). **Default ON since
/// 2026-08-03** (`=0` reverts) — seeds told `DKey ⊑ DKey` edges and
/// `DisjointClasses(DKey, DKey)` entries for the six numeric enumeration
/// buckets (`io:` / `fo:` / `dbo:` / `deo:` / `dao:` / `dto:`), which were
/// minted but never collected into `seed_dkey_subsumptions` — the sixth
/// D10-class bug (the gate certifies the closure complete while the engine
/// drops the axiom).
///
/// # Why it shipped OFF, and what changed
///
/// It was held back solely for a volume measurement: the disjointness half is
/// `O(k²)` per component, the shape that caused the v0.3.29 conversion DNFs.
/// That scan is now done — `rustdl tbox-stats` over all 1,920 ORE ontologies in
/// four arms (neither / `EMIT_ORDER` / `ONEOF_SEED` / both), recording
/// `concept_rules`, told-subsumer edges, told-disjoint pairs AND conversion
/// wall, and counting timeouts per arm so a flag-induced one could not be
/// dropped as an unparseable row.
///
/// **Result: this flag moves NOTHING on the ORE corpus** — zero ontologies
/// change any of the three counts, zero gain a conversion timeout, and the
/// `ore_ont_5368` discriminator is unmoved at 18,620,251. The numeric
/// `DataOneOf` pattern simply does not occur there. So the corpus establishes
/// only that the flip is free; the evidence that it is *right* is its canaries
/// plus a Konclude ∪ `HermiT` adjudication of the fixture where it does fire
/// (rustdl ON reproduces the oracle union exactly; OFF misses three
/// subsumptions).
///
/// See `docs/2026-08-03-dkey-volume-scan.md`.
fn dkey_oneof_seed_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_ONEOF_SEED").is_none_or(|v| v != "0")
}

/// #180: seed `DKey(int) ⊑ DKey(decimal)` across the two buckets. Default **ON**;
/// `RUSTDL_DKEY_INT_WITHIN_DECIMAL=0` reverts. See [`seed_int_within_decimal`].
#[must_use]
pub fn dkey_int_within_decimal_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_INT_WITHIN_DECIMAL").is_none_or(|v| v != "0")
}

/// `DKey(I) ⊑ DKey(D)` for an integer set `I` and a decimal range `D` when every
/// integer in `I` lies in `D`. In OWL 2 the value space of `xsd:integer` is a
/// subset of that of `xsd:decimal` (the integer `12` IS the decimal `12`), so
/// `∃p.{"12"^^xsd:integer} ⊑ ∃p.(xsd:decimal > 0)`: `ore_ont_11647` missed 20
/// pairs of exactly that shape.
///
/// **Exact, not approximate.** `D` is convex and each component `[lo, hi]` of `I`
/// has integer endpoints, so the integers in `[lo, hi]` all lie in `D` iff `lo` and
/// `hi` do (an unbounded end needs `D` unbounded on that side). Integer endpoints
/// convert to `Decimal` losslessly through their lexical form. An empty component
/// is never claimed to fit, so an empty key gets no edge.
///
/// **Direction of risk is a FALSE POSITIVE**, so three things are deliberately
/// NOT done: the reverse `decimal ⊑ int` edge; any edge to or from another
/// bucket (`xsd:float`/`xsd:double` are disjoint from both, and are seeded so);
/// and any `DisjointClasses` between the two buckets. A blanket integer/decimal
/// disjointness (as `seed_cross_bucket_disjoint` does for genuinely disjoint
/// buckets) would make an in-range integer unsatisfiable. Disjointness only
/// between NON-overlapping integer and decimal keys would be sound and would
/// close `{12} ⊓ ∀p.(xsd:decimal < 0)`, which is still a silent miss here; it is
/// left out of this change.
fn seed_int_within_decimal(
    out: &mut InternalOntology,
    ints: &[(ClassId, IntSet)],
    decs: &[(ClassId, OrdRange<Decimal>)],
) {
    if ints.is_empty() || decs.is_empty() {
        return;
    }
    let to_dec = |v: i64| parse_decimal(&v.to_string());
    // Each integer key as its decimal-endpoint components, computed once.
    // `None` for a key with an empty or unconvertible component: no edge.
    type Bound = Option<Decimal>;
    type Components = Option<Vec<(Bound, Bound)>>;
    let int_bounds: Vec<(ClassId, Components)> = ints
        .iter()
        .map(|(cid, set)| {
            let comps: Components = set
                .ranges()
                .iter()
                .map(|r| {
                    if let (Some(lo), Some(hi)) = (r.min, r.max)
                        && lo > hi
                    {
                        return None;
                    }
                    let lo = match r.min {
                        Some(v) => Some(to_dec(v)?),
                        None => None,
                    };
                    let hi = match r.max {
                        Some(v) => Some(to_dec(v)?),
                        None => None,
                    };
                    Some((lo, hi))
                })
                .collect();
            (*cid, comps)
        })
        .collect();
    let above = |d: &OrdRange<Decimal>, lo: &Bound| match (&d.min, lo) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(m), Some(x)) => {
            if d.min_incl {
                x >= m
            } else {
                x > m
            }
        }
    };
    let below = |d: &OrdRange<Decimal>, hi: &Bound| match (&d.max, hi) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(m), Some(x)) => {
            if d.max_incl {
                x <= m
            } else {
                x < m
            }
        }
    };
    let mut edges: Vec<(ClassId, ClassId)> = Vec::new();
    for (icid, comps) in &int_bounds {
        let Some(comps) = comps else { continue };
        if comps.is_empty() {
            continue;
        }
        for (dcid, d) in decs {
            if comps.iter().all(|(lo, hi)| above(d, lo) && below(d, hi)) {
                edges.push((*icid, *dcid));
            }
        }
    }
    for (i, d) in edges {
        let sub = out.concepts.atomic(i);
        let sup = out.concepts.atomic(d);
        out.axioms.push(Axiom::SubClassOf { sub, sup });
    }
}

/// #247: the rest of the integer/decimal relation, beyond the range ⊑ range edge
/// [`seed_int_within_decimal`] seeds. Default **ON**; `RUSTDL_DKEY_INT_DECIMAL_CROSS=0`
/// reverts. See [`seed_int_decimal_cross_subsumptions`] and
/// [`seed_int_decimal_cross_disjoint`].
#[must_use]
pub fn dkey_int_decimal_cross_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_INT_DECIMAL_CROSS").is_none_or(|v| v != "0")
}

/// The decimal value of an integer (`12` IS the decimal `12`). Exact: `i64`
/// prints without an exponent, so the lexical round-trip always parses.
fn int_as_decimal(v: i64) -> Option<Decimal> {
    parse_decimal(&v.to_string())
}

/// The integer value of a whole decimal (`12.0` IS the integer `12`), or `None`
/// for a fractional decimal or one outside `i64`. Read through `i128`, so `i64::MIN`
/// (whose magnitude is not an `i64`) is still an `i64`.
fn decimal_as_int(d: &Decimal) -> Option<i64> {
    match whole_decimal(d) {
        WholeDecimal::Whole(v) => i64::try_from(v).ok(),
        WholeDecimal::Fractional | WholeDecimal::Huge { .. } => None,
    }
}

/// A decimal read as an integer, exactly (#641).
enum WholeDecimal {
    /// Not an integer: no integer key holds it.
    Fractional,
    /// A whole value within `i128`.
    Whole(i128),
    /// A whole value beyond `i128` (more than 38 digits), with its sign. It is beyond
    /// every `i64` bound, so the sign alone decides membership in an integer range.
    Huge { negative: bool },
}

fn whole_decimal(d: &Decimal) -> WholeDecimal {
    if !d.frac.is_empty() {
        return WholeDecimal::Fractional;
    }
    if d.int.is_empty() {
        return WholeDecimal::Whole(0);
    }
    match d.int.parse::<i128>() {
        Ok(mag) => WholeDecimal::Whole(if d.negative { -mag } else { mag }),
        Err(_) => WholeDecimal::Huge {
            negative: d.negative,
        },
    }
}

/// #641: does the integer key `i` hold the decimal `d`? Exact for every decimal: a
/// fractional one is in no integer key, a whole one is compared as an `i128`, and one
/// beyond `i128` lies past every `i64` bound, so it is in a range exactly when that
/// range is unbounded on its side. `decimal_as_int` returns `None` for a whole value
/// beyond `i64`, and reading that `None` as "not a member" made
/// `integer ⊓ {1E20, 2E20}` disjoint, a false unsat with the guarantee set.
fn int_set_holds_decimal(i: &IntSet, d: &Decimal) -> bool {
    let in_range = |r: &IntegerRange| match whole_decimal(d) {
        WholeDecimal::Fractional => false,
        WholeDecimal::Whole(v) => {
            r.min.is_none_or(|lo| v >= i128::from(lo)) && r.max.is_none_or(|hi| v <= i128::from(hi))
        }
        WholeDecimal::Huge { negative: true } => r.min.is_none(),
        WholeDecimal::Huge { negative: false } => r.max.is_none(),
    };
    i.ranges().iter().any(in_range)
}

/// The single value of a decimal range that is a point `[v, v]`, else `None`.
fn decimal_point(d: &OrdRange<Decimal>) -> Option<&Decimal> {
    match (&d.min, &d.max) {
        (Some(lo), Some(hi)) if lo == hi && d.min_incl && d.max_incl => Some(lo),
        _ => None,
    }
}

/// Every integer in `set`, if it is finite and has at most `cap` members.
fn enumerate_int_set(set: &IntSet, cap: usize) -> Option<Vec<i64>> {
    let mut out = Vec::new();
    for r in set.ranges() {
        let (Some(lo), Some(hi)) = (r.min, r.max) else {
            return None;
        };
        if lo > hi {
            continue;
        }
        let n = usize::try_from(hi.checked_sub(lo)?).ok()?.checked_add(1)?;
        if out.len() + n > cap {
            return None;
        }
        out.extend(lo..=hi);
    }
    Some(out)
}

/// #247: subsumptions between integer and decimal keys that
/// [`seed_int_within_decimal`] (range ⊑ range only) leaves out. Each holds iff the
/// value set of the subclass is inside that of the superclass, decided exactly:
///
/// * integer enumeration ⊑ decimal range / decimal enumeration: every member fits;
/// * integer range ⊑ decimal enumeration: the range is finite (at most as many
///   integers as the enumeration has members) and every integer is a member;
/// * decimal point `[v, v]` or decimal enumeration ⊑ integer range / integer
///   enumeration: every value is WHOLE and in the integer key. A decimal range
///   that is not a point is dense, so it is never inside an integer key.
///
/// Only adds subsumptions, so the direction of risk is a false positive; the
/// "every value fits" tests are the whole of it.
fn seed_int_decimal_cross_subsumptions(
    out: &mut InternalOntology,
    int_ranges: &[(ClassId, IntSet)],
    int_oneofs: &[(ClassId, std::collections::BTreeSet<i64>)],
    dec_ranges: &[(ClassId, OrdRange<Decimal>)],
    dec_oneofs: &[(ClassId, std::collections::BTreeSet<Decimal>)],
) {
    let push = |out: &mut InternalOntology, a: ClassId, b: ClassId| {
        let sub = out.concepts.atomic(a);
        let sup = out.concepts.atomic(b);
        out.axioms.push(Axiom::SubClassOf { sub, sup });
    };
    let as_dec = |s: &std::collections::BTreeSet<i64>| -> Option<Vec<Decimal>> {
        s.iter().map(|&v| int_as_decimal(v)).collect()
    };
    // Integer enumeration ⊑ decimal key.
    for (ic, set) in int_oneofs {
        let Some(vals) = as_dec(set).filter(|v| !v.is_empty()) else {
            continue;
        };
        for (dc, d) in dec_ranges {
            if vals.iter().all(|v| d.contains(v)) {
                push(out, *ic, *dc);
            }
        }
        for (dc, t) in dec_oneofs {
            if vals.iter().all(|v| t.contains(v)) {
                push(out, *ic, *dc);
            }
        }
    }
    // Integer range ⊑ decimal enumeration (only a finite range can fit).
    for (ic, set) in int_ranges {
        for (dc, t) in dec_oneofs {
            let Some(ints) = enumerate_int_set(set, t.len()) else {
                continue;
            };
            if !ints.is_empty()
                && ints
                    .iter()
                    .all(|&v| int_as_decimal(v).is_some_and(|d| t.contains(&d)))
            {
                push(out, *ic, *dc);
            }
        }
    }
    // Decimal point / enumeration ⊑ integer key: every value whole and inside.
    let dec_values: Vec<(ClassId, Vec<&Decimal>)> = dec_ranges
        .iter()
        .filter_map(|(c, d)| decimal_point(d).map(|p| (*c, vec![p])))
        .chain(
            dec_oneofs
                .iter()
                .filter(|(_, t)| !t.is_empty())
                .map(|(c, t)| (*c, t.iter().collect())),
        )
        .collect();
    for (dc, vals) in &dec_values {
        // #641: a whole value beyond `i64` is still in an unbounded integer range.
        for (ic, set) in int_ranges {
            if vals.iter().all(|d| int_set_holds_decimal(set, d)) {
                push(out, *dc, *ic);
            }
        }
        // An `i64` enumeration holds only `i64` values.
        let Some(ints) = vals
            .iter()
            .map(|d| decimal_as_int(d))
            .collect::<Option<Vec<i64>>>()
        else {
            continue;
        };
        for (ic, set) in int_oneofs {
            if ints.iter().all(|v| set.contains(v)) {
                push(out, *dc, *ic);
            }
        }
    }
}

/// #247: `DisjointClasses` between an integer key and a decimal key whose value sets
/// do not meet. Before this, integer and decimal keys were never disjoint, so
/// `{12} ⊓ ∀p.(xsd:decimal < 0)` was satisfiable. A blanket integer/decimal
/// disjointness would be WRONG (`xsd:integer ⊂ xsd:decimal`), so each pair is
/// decided on its values:
///
/// * integer range × decimal range: every interval, read as a CONTINUOUS decimal
///   interval, is disjoint from the decimal range. Continuous disjointness implies
///   integer disjointness, so this can only miss (`[1, 2]` vs `(1, 2)`), never
///   claim a shared value is absent;
/// * any key × an enumeration, or an integer enumeration × a decimal range: no
///   member of one is a value of the other, decided exactly per value.
///
/// FP-CRITICAL DIRECTION: a wrong "disjoint" is a false UNSAT. Empty keys are never
/// claimed disjoint (the conservative convention of the within-bucket seeding), and
/// the seeding is restricted to merge-aware role components like every other `DKey`
/// disjointness.
fn seed_int_decimal_cross_disjoint(
    out: &mut InternalOntology,
    int_ranges: &[(ClassId, IntSet)],
    int_oneofs: &[(ClassId, std::collections::BTreeSet<i64>)],
    dec_ranges: &[(ClassId, OrdRange<Decimal>)],
    dec_oneofs: &[(ClassId, std::collections::BTreeSet<Decimal>)],
    components: Option<&DkeyComponents>,
) {
    let as_dec_interval = |r: &IntegerRange| -> Option<OrdRange<Decimal>> {
        if let (Some(lo), Some(hi)) = (r.min, r.max)
            && lo > hi
        {
            return None;
        }
        Some(OrdRange {
            min: match r.min {
                Some(v) => Some(int_as_decimal(v)?),
                None => None,
            },
            min_incl: r.min.is_some(),
            max: match r.max {
                Some(v) => Some(int_as_decimal(v)?),
                None => None,
            },
            max_incl: r.max.is_some(),
        })
    };
    let range_x_range = |i: &IntSet, d: &OrdRange<Decimal>| {
        !i.ranges().is_empty()
            && i.ranges()
                .iter()
                .all(|r| as_dec_interval(r).is_some_and(|c| c.disjoint(d)))
    };
    let int_in = int_set_holds_decimal;
    let range_x_oneof = |i: &IntSet, t: &std::collections::BTreeSet<Decimal>| {
        !t.is_empty()
            && i.ranges()
                .iter()
                .any(|r| r.min.zip(r.max).is_none_or(|(lo, hi)| lo <= hi))
            && !t.iter().any(|d| int_in(i, d))
    };
    let oneof_x_range = |s: &std::collections::BTreeSet<i64>, d: &OrdRange<Decimal>| {
        !s.is_empty()
            && s.iter()
                .all(|&v| int_as_decimal(v).is_some_and(|x| !d.contains(&x)))
    };
    let oneof_x_oneof = |s: &std::collections::BTreeSet<i64>,
                         t: &std::collections::BTreeSet<Decimal>| {
        !s.is_empty()
            && !t.is_empty()
            && s.iter()
                .all(|&v| int_as_decimal(v).is_some_and(|x| !t.contains(&x)))
    };
    seed_pair_disjoint(out, int_ranges, dec_ranges, range_x_range, components);
    seed_pair_disjoint(out, int_ranges, dec_oneofs, range_x_oneof, components);
    seed_pair_disjoint(out, int_oneofs, dec_ranges, oneof_x_range, components);
    seed_pair_disjoint(out, int_oneofs, dec_oneofs, oneof_x_oneof, components);
}

/// `DisjointClasses(a, b)` for every `(a, b)` across two key lists where `disjoint`
/// holds, restricted to keys that can share a node label (the same merge-aware role
/// components [`seed_range_oneof_disjoint`] uses).
fn seed_pair_disjoint<A, B>(
    out: &mut InternalOntology,
    a_keys: &[(ClassId, A)],
    b_keys: &[(ClassId, B)],
    disjoint: impl Fn(&A, &B) -> bool,
    components: Option<&DkeyComponents>,
) {
    if a_keys.is_empty() || b_keys.is_empty() {
        return;
    }
    let reach = |k: &ClassId| -> Option<Option<&Vec<usize>>> {
        components.map_or(Some(None), |c| {
            if c.unanchored.contains(k) {
                return Some(None);
            }
            c.components.get(k).map(Some)
        })
    };
    let mut emitted: std::collections::HashSet<(ClassId, ClassId)> =
        std::collections::HashSet::new();
    for (a_cid, a) in a_keys {
        let Some(ra) = reach(a_cid) else { continue };
        for (b_cid, b) in b_keys {
            let Some(rb) = reach(b_cid) else { continue };
            let shares = match (ra, rb) {
                (None, _) | (_, None) => true,
                (Some(x), Some(y)) => x.iter().any(|c| y.contains(c)),
            };
            if !shares || !disjoint(a, b) {
                continue;
            }
            let pair = if a_cid.index() <= b_cid.index() {
                (*a_cid, *b_cid)
            } else {
                (*b_cid, *a_cid)
            };
            if emitted.insert(pair) {
                let ca = out.concepts.atomic(*a_cid);
                let cb = out.concepts.atomic(*b_cid);
                out.axioms.push(Axiom::DisjointClasses(vec![ca, cb]));
            }
        }
    }
}

/// Bounded DKey-disjointness seeding (2026-07-20). **Default ON** — set
/// `RUSTDL_BOUNDED_DKEY_DISJOINT=0` to restore the unconditional all-pairs
/// seeding (the pre-fix O(k²) behaviour). Read per call so tests can toggle.
fn bounded_dkey_disjoint_enabled() -> bool {
    std::env::var("RUSTDL_BOUNDED_DKEY_DISJOINT").map_or(true, |v| v != "0")
}

/// Non-merging-component gate (2026-07-30). **Default ON** — set
/// `RUSTDL_DKEY_MERGING_GATE=0` to seed disjointness for every role component,
/// including those that contain no merge-inducing role (the pre-2026-07-30
/// behaviour). Read per call so tests can toggle it.
///
/// A component with no merge-inducing role can never force two `DKey`s into one
/// node label, so its pairwise disjointness is unusable — see
/// `docs/superpowers/specs/2026-07-30-dkey-nonmerging-component-gate-design.md`.
/// MEASUREMENT gate for the collapse/broadcast split study. Report-only: when set,
/// conversion counts how many `DKey` disjointness pairs the split WOULD drop, without
/// changing which axioms are emitted.
fn dkey_split_stats_enabled() -> bool {
    std::env::var("RUSTDL_DKEY_SPLIT_STATS").is_ok_and(|v| v != "0")
}

/// Collapse/broadcast split (2026-07-30). **Default ON** since the gates in
/// `docs/superpowers/specs/2026-07-30-dkey-collapse-vs-broadcast-design.md` passed; set
/// `RUSTDL_DKEY_COLLAPSE_SPLIT=0` to revert. Recovered `ore_ont_7607` and `ore_ont_1685`
/// from DNF; answers byte-identical wherever both settings complete.
///
/// Omits a `DKey`-disjointness pair when its component has no COLLAPSE role and BOTH
/// keys are value-only there: a BROADCAST source puts one key on EVERY successor, so a
/// value meets the broadcast key but never another value. Subtractive only — it can
/// never create a false positive; the exposure is a lost clash.
fn dkey_collapse_split_enabled() -> bool {
    std::env::var("RUSTDL_DKEY_COLLAPSE_SPLIT").map_or(true, |v| v != "0")
}

fn dkey_merging_gate_enabled() -> bool {
    std::env::var("RUSTDL_DKEY_MERGING_GATE").map_or(true, |v| v != "0")
}

/// Emit-ordering fix for [`seed_disjoint_bucket`] (2026-08-01). **Default ON
/// since 2026-08-03** (`=0` reverts to the defect).
///
/// # The defect
///
/// A `DKey` pair can belong to SEVERAL role components, and the collapse/broadcast
/// split ([`dkey_collapse_split_enabled`]) is a PER-COMPONENT judgement: the same
/// pair can be unusable in one component (both keys value-only, no collapse role)
/// and genuinely consumable in another (one key broadcast by a `∀`). `try_emit`
/// nevertheless claimed the pair in its `emitted` dedup set BEFORE consulting the
/// split, so the first component the `BTreeMap` reached spent the pair for good; if
/// that component declined it, the component that could have used it was never asked
/// and the `DisjointClasses` axiom was silently never emitted.
///
/// The symptom is NON-MONOTONIC: on `∀p.[0,5] ⊓ ∃p.{9}` rustdl derives `⊥`, but
/// adding an UNRELATED second data property `q` that merely mentions the same two
/// keys in value position makes the class satisfiable again. It is also what made
/// `RUSTDL_DKEY_MERGING_GATE=0` report FEWER entailments than the default — a purely
/// restrictive gate cannot lose entailments by being switched OFF, and it was only
/// "winning" because gating `q`'s component out kept it from eating the pair.
///
/// # Direction of risk
///
/// This lever makes conversion emit MORE `DisjointClasses(DKey, DKey)`, so unlike the
/// surrounding gates its failure mode would be a FALSE POSITIVE. Three properties bound
/// it: every emitted pair still passes the per-pair `disjoint()` value-space test (only
/// provably disjoint ranges); [`seed_disjoint_bucket`] is called once per DATATYPE
/// bucket with only that bucket's keys, so no cross-datatype pair is constructible; and
/// the emitted set is a SUBSET of what `RUSTDL_DKEY_COLLAPSE_SPLIT=0` already emits, so
/// it introduces no axiom the pre-split code did not.
///
/// # Why it shipped OFF, and what changed (2026-08-03)
///
/// It was held back for a volume measurement — it emits MORE axioms, the shape
/// that caused the v0.3.29 conversion DNFs. The scan (`rustdl tbox-stats` over
/// all 1,920 ORE ontologies, four arms, recording `concept_rules`, told-subsumer
/// edges, told-disjoint pairs and conversion wall, with timeouts counted per
/// arm) found **exactly one ontology in 1,920 whose numbers move at all**:
/// `ore_ont_9303`, `concept_rules` 8886 → 8887 and told-disjoint pairs
/// 6669 → 6670. One extra axiom. No ontology grew past the >2× / >100k
/// threshold, none gained a conversion timeout, none slowed >2×, and the
/// `ore_ont_5368` discriminator is unmoved at 18,620,251.
///
/// Because the risk direction here is a FALSE POSITIVE, the mover was
/// adjudicated rather than merely counted: `ore_ont_9303`'s classify output is
/// **byte-identical** ON vs OFF (the pair is emitted but never consumed), and
/// its verdict — inconsistent, all 726 classes unsatisfiable — is confirmed by
/// **both** Konclude (727 of 728 classes ≡ `owl:Nothing`) and `HermiT`
/// (`InconsistentOntologyException`). FP=0.
///
/// Caveat worth carrying: the curated corpus is inert for the `DKey` area by
/// `datatype_value_membership.rs`'s own admission, so the FP=0 net shows
/// non-regression only. The positive evidence is the canaries plus the
/// Konclude ∪ `HermiT` adjudication above.
///
/// See `docs/2026-08-03-dkey-volume-scan.md`.
fn dkey_emit_order_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_EMIT_ORDER").is_none_or(|v| v != "0")
}

/// `RUSTDL_DKEY_CROSS_BUCKET_DISJOINT` — **default ON**, `=0` reverts (#86).
///
/// Seeds `DisjointClasses(DKey_a, DKey_b)` across datatype buckets whose VALUE
/// SPACES are disjoint. Within-bucket disjointness (D11b) has always been seeded;
/// cross-bucket never was, so `DataPropertyRange(p, xsd:double)` +
/// `DataPropertyAssertion(p, a, "1.0"^^xsd:float)` — inconsistent per Konclude AND
/// `HermiT` — was reported CONSISTENT.
///
/// This is the dual of the v0.4.6–v0.4.9 fix. That FP came from folding
/// `xsd:float` and `xsd:double` into ONE f64 bucket, making them EQUIVALENT; the
/// fix split the buckets, which removed the false equivalence but never added the
/// disjointness the split implies.
///
/// **FP-CRITICAL, and the guard is a NEGATIVE:** `xsd:integer` is a SUBSET of
/// `xsd:decimal`, so that pair is deliberately NOT seeded. Declaring "different
/// numeric bucket ⇒ disjoint" would turn a MISS into a false UNSAT. See
/// `integer_value_in_decimal_range_is_consistent` in
/// `crates/owl-dl-reasoner/tests/dkey_cross_bucket_disjointness.rs`.
/// #315: seed disjointness between datatype families (numeric, `xsd:string`,
/// `rdf:langString`, `xsd:dateTime`). See [`seed_family_disjoint`]. Default **ON**;
/// `RUSTDL_DKEY_FAMILY_DISJOINT=0` reverts.
#[must_use]
pub fn dkey_family_disjoint_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_FAMILY_DISJOINT").is_none_or(|v| v != "0")
}

/// IRI tag of a datatype family's synthetic class, `urn:rustdl-dkey:family:<name>`.
/// Under [`DKEY_IRI_PREFIX`], so it is never reported; no `DKey` decoder parses it.
pub const DKEY_FAMILY_TAG: &str = "family:";

/// For the families that have keys, when at least two do: `DKey ⊑ Family` for every
/// key and `DisjointClasses(Familyₐ, Family_b)` for every pair. Sound because the
/// families' value spaces are pairwise disjoint and each key's values lie in its own
/// family.
fn seed_family_disjoint(out: &mut InternalOntology, families: &[(&str, Vec<ClassId>)]) {
    let present: Vec<&(&str, Vec<ClassId>)> = families
        .iter()
        .filter(|(_, keys)| !keys.is_empty())
        .collect();
    if present.len() < 2 {
        return;
    }
    let mut family_ids: Vec<ClassId> = Vec::with_capacity(present.len());
    for (name, keys) in &present {
        let fam = out
            .vocabulary
            .intern_class(&format!("{DKEY_IRI_PREFIX}{DKEY_FAMILY_TAG}{name}"));
        let sup = out.concepts.atomic(fam);
        for &k in keys {
            let sub = out.concepts.atomic(k);
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
        family_ids.push(fam);
    }
    for (i, &a) in family_ids.iter().enumerate() {
        for &b in &family_ids[i + 1..] {
            let ca = out.concepts.atomic(a);
            let cb = out.concepts.atomic(b);
            out.axioms.push(Axiom::DisjointClasses(vec![ca, cb]));
        }
    }
}

/// IRI tag of a coded family's bit class, `urn:rustdl-dkey:code:<family>:<bit>:<0|1>`.
/// Under [`DKEY_IRI_PREFIX`], so every output filter that hides `DKey`s hides it too;
/// no `DKey` decoder parses it (pinned in `parser_matrix_mutual_exclusivity`).
pub const DKEY_CODE_TAG: &str = "code:";

/// The smallest number of distinct single-value keys in one role component and bucket
/// for which [`seed_disjoint_bucket`] seeds their pairwise disjointness through a binary
/// code instead of one `DisjointClasses` per pair: `RUSTDL_DKEY_DISJOINT_CODE_MIN`,
/// default 64. Below it the pairwise axioms are emitted exactly as before. `0` codes
/// every family of at least two values (tests use it to reach the coded path on small
/// inputs). Garbage falls back to the default.
#[must_use]
pub fn dkey_disjoint_code_min() -> usize {
    std::env::var("RUSTDL_DKEY_DISJOINT_CODE_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(64)
}

/// Backstop on the pairwise `DKey`-disjointness candidates the within-bucket seeding
/// enumerates over one conversion: `RUSTDL_DKEY_DISJOINT_PAIR_CAP`, default 16,000,000.
/// A role component whose remaining pairwise volume would cross it is skipped, and the
/// skip is recorded in `dropped` (so `completeness_guaranteed` is false), never silent.
/// Not tuned to the memory wall: the coded path leaves no file in the ORE pool near it,
/// and it exists so an unseen shape (e.g. thousands of single-value decimals, which are
/// not coded) degrades to a signalled miss instead of an allocation abort. Garbage
/// falls back to the default.
#[must_use]
pub fn dkey_disjoint_pair_cap() -> u64 {
    std::env::var("RUSTDL_DKEY_DISJOINT_PAIR_CAP")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(16_000_000)
}

/// The `dropped` kind recorded once per role component the pair cap skips.
pub const DKEY_PAIR_CAP_DROP_KIND: &str = "DKey disjointness: component over pair cap";

thread_local! {
    /// Pairwise candidates enumerated so far in this conversion's within-bucket
    /// disjointness seeding; reset by `seed_dkey_subsumptions`.
    static DKEY_PAIRS_SPENT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Seed the pairwise disjointness of `family` — keys of one bucket, each standing for a
/// single value, indexed by value (`family[i].1`; equal indices mean the same value) —
/// in `O(k log k)` axioms instead of `k(k−1)/2`.
///
/// Mint `⌈log₂ n⌉` pairs of bit classes `B_j⁰`, `B_j¹` (n distinct values), seed
/// `DisjointClasses(B_j⁰, B_j¹)`, and `key ⊑ B_j^{bit j of its index}` for every key and
/// every j.
///
/// EXACT, both directions. *Entailed*: two keys with distinct indices differ in some
/// bit j, so their conjunction is `⊑ B_j⁰ ⊓ B_j¹ ⊑ ⊥`. *Conservative*: in any model
/// where distinct values' keys are pairwise disjoint, interpret `B_j^b` as the union of
/// the keys whose index has bit b at j; two such unions differ in bit j, so they are
/// disjoint, and every new axiom holds. So the encoding entails exactly the pairwise
/// axioms over the original signature: it can add no FP and lose no clash. Keys with an
/// EQUAL index get the same code and no disjointness, which is right because they are
/// the same value. The axioms are atomic `⊑` and binary atomic disjointness, the shape
/// [`seed_family_disjoint`] already seeds, so no fragment gate changes.
fn seed_coded_family(out: &mut InternalOntology, family: &[(ClassId, usize)], n: usize) {
    if n < 2 {
        return;
    }
    let bits = usize::BITS - (n - 1).leading_zeros();
    // The class count at minting time is unique per family and deterministic.
    let fam = out.vocabulary.num_classes();
    let mut bit_classes: Vec<(ConceptId, ConceptId)> = Vec::with_capacity(bits as usize);
    for j in 0..bits {
        let mut mint = |b: u32| {
            let cid = out
                .vocabulary
                .intern_class(&format!("{DKEY_IRI_PREFIX}{DKEY_CODE_TAG}{fam}:{j}:{b}"));
            out.concepts.atomic(cid)
        };
        let pair = (mint(0), mint(1));
        out.axioms
            .push(Axiom::DisjointClasses(vec![pair.0, pair.1]));
        bit_classes.push(pair);
    }
    for &(key, idx) in family {
        let sub = out.concepts.atomic(key);
        for (j, &(zero, one)) in bit_classes.iter().enumerate() {
            let sup = if (idx >> j) & 1 == 0 { zero } else { one };
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        }
    }
}

/// Single-value test for the `StrSet` buckets (`xsd:string`, `xsd:boolean`,
/// `xsd:anyURI`): a one-member set is a point, and two one-member sets are disjoint
/// under [`StrSet::disjoint`] iff their members differ.
fn str_point(s: &StrSet) -> Option<String> {
    match s {
        // #728 review N1: a member outside XML `Char` is never concluded from, so it is
        // not a point (distinct points are coded as pairwise disjoint); its pairs go
        // through `StrSet::disjoint`, which declines them.
        StrSet::Set(m) if m.len() == 1 => m
            .iter()
            .next()
            .filter(|v| owl_dl_strings::class::str_in_sigma(v))
            .cloned(),
        _ => None,
    }
}

/// [`str_point`] for `rdf:langString`; the member is the (lexical, lowercased tag) pair.
fn lang_point(s: &LangSet) -> Option<(String, String)> {
    match s {
        LangSet::Set(m) if m.len() == 1 => m.iter().next().cloned(),
        _ => None,
    }
}

fn dkey_cross_bucket_disjoint_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_CROSS_BUCKET_DISJOINT").is_none_or(|v| v != "0")
}

/// See a role restriction that only exists **after NNF** when classifying roles for
/// the bounded `DKey`-disjointness seeding. **Default ON since 0.4.8**;
/// `RUSTDL_DKEY_POST_NNF=0` reverts. (This header said "Default OFF" until
/// 2026-08-03 — stale since the 0.4.8 flip; the predicate below has been the
/// default-ON idiom throughout, so the doc was wrong, not the code.)
///
/// # The D10 bug this closes
///
/// [`seed_dkey_subsumptions`] — hence [`dkey_components`] — runs inside
/// `convert_ontology`, i.e. **before NNF**, and its three role classifications
/// (`merge_inducing`, `collapse`, `broadcast_in`) match only syntactic `All` / `Max`
/// pool entries. A universal restriction that comes into existence *only* through
/// NNF is therefore invisible. The reachable OWL 2 DL shape is the double negation
///
/// ```text
/// ObjectComplementOf(DataSomeValuesFrom(q, DataComplementOf(r)))   -- NNF -->   ∀q.DKey(r)
/// ```
///
/// Pre-NNF the pool holds `Not(Some(q, Not(DKey)))`, so `q` is marked neither
/// merge-inducing nor collapse/broadcast, its component is gated out, and the
/// disjointness pair `DKey(9) ⟂ DKey([0,5])` is never emitted — after which the
/// post-NNF `∀q.DKey([0,5])` has nothing to clash against. rustdl reports the class
/// satisfiable under **every** engine flag while the banner certifies
/// `Horn (hyper Horn fixpoint is complete)`; Konclude and `HermiT` both report it
/// `≡ owl:Nothing`. The directly-written control `∀p.[0,5] ⊓ ∃p.{9}` is caught at
/// every setting, so this is the gate's role classification failing, not the calculus.
///
/// This is a completeness **REGRESSION** introduced by the two `DKey` gates:
/// `RUSTDL_BOUNDED_DKEY_DISJOINT=0` (pre-v0.3.29 behaviour) still catches it, and
/// **either gate alone is enough to lose it** — so it is not attributable to one of
/// the 2026-07-20 / 2026-07-30 changes.
///
/// # Why NOT simply run the pass post-NNF
///
/// The sibling `RUSTDL_NEG_TO_BOT_GCI` pass runs pre-NNF *deliberately*, because it
/// needs to see `¬Y` before NNF turns `¬∃R.C` into `∀R.¬C`. This pass wants the
/// opposite, and the two must coexist in one `convert_ontology`. Moving
/// `seed_dkey_subsumptions` after NNF would also mean its emitted `DisjointClasses`
/// axioms bypass normalization, and NNF lives in a later pass in a different module.
/// So instead the SCAN is made NNF-aware: `Not(…)` pool entries are walked at
/// negative polarity and each `∃`/`≥n` found there is recorded as the `∀`/`≤n` it
/// will become. The dual direction needs nothing — a negative-polarity `All`/`Max`
/// weakens to `Some`/`Min`, and the existing positive scan already treats every
/// `All`/`Max` pool entry as merge-inducing regardless of polarity.
///
/// **Purely additive, so it can never lose a pair that is emitted today**: it only
/// ever sets more `merge_inducing` / `collapse` / `broadcast_in` bits, which only
/// ever admits more components and drops fewer pairs. FP-safety is untouched — the
/// per-pair `disjoint()` value-space check is the entire FP surface and is unchanged.
fn dkey_post_nnf_enabled() -> bool {
    // DEFAULT ON since 0.4.8 (`=0` reverts). Closes a completeness REGRESSION from the
    // 07-20/07-30 DKey gates: a `∀p.DKey` that only exists post-NNF was invisible here.
    std::env::var_os("RUSTDL_DKEY_POST_NNF").is_none_or(|v| v != "0")
}

/// A role restriction that will exist after NNF but does not exist in the pool yet.
#[derive(Clone, Copy)]
enum NnfDual {
    /// A negative-polarity `∃r.f`, which NNF turns into `∀r.¬f` — a BROADCAST
    /// position, merge-inducing, and COLLAPSE unless the filler is pure-`DKey`.
    Forall,
    /// A negative-polarity `≥n r.f`, which NNF turns into `≤(n-1) r.¬f` — a VALUE
    /// position, merge-inducing, and unconditionally COLLAPSE (like any `Max`).
    Max,
}

/// Collect the [`NnfDual`] occurrences: every `∃`/`≥n` reachable at NEGATIVE
/// polarity from a `Not(…)` pool entry.
///
/// Enumerating `Not` entries via `iter_exprs` (rather than walking axiom roots)
/// means no axiom kind can be forgotten — interning guarantees every `Not` node in
/// the ontology is its own pool entry. A nested `Not` flips polarity back to
/// positive, and that region is already covered by the caller's plain positive
/// scans, so the walk stops there.
///
/// `filler` is returned UN-negated. Both consumers see through `Not`
/// ([`filler_is_pure_dkey`] and [`collect_direct_dkeys`] both recurse into it), so
/// `¬f` and `f` yield the same `DKey` set and the same purity verdict.
fn collect_nnf_duals(pool: &ConceptPool) -> Vec<(NnfDual, Role, ConceptId)> {
    fn walk(
        pool: &ConceptPool,
        cid: ConceptId,
        seen: &mut std::collections::HashSet<ConceptId>,
        out: &mut Vec<(NnfDual, Role, ConceptId)>,
    ) {
        crate::nesting::deep(|| {
            if !seen.insert(cid) {
                return;
            }
            match pool.get(cid) {
                ConceptExpr::Some(r, f) => {
                    out.push((NnfDual::Forall, *r, *f));
                    walk(pool, *f, seen, out);
                }
                ConceptExpr::Min(_, r, f) => {
                    out.push((NnfDual::Max, *r, *f));
                    walk(pool, *f, seen, out);
                }
                // Dual is `∃`/`≥n`, strictly weaker than what the positive scan
                // already asserts for these entries. Only recurse.
                ConceptExpr::All(_, f) | ConceptExpr::Max(_, _, f) => walk(pool, *f, seen, out),
                // De Morgan: polarity carries through both, and `⊓`/`⊔` swap.
                ConceptExpr::And(items) | ConceptExpr::Or(items) => {
                    for &i in items {
                        walk(pool, i, seen, out);
                    }
                }
                // Back to positive polarity — the plain scans cover it.
                _ => {}
            }
        });
    }
    let mut out = Vec::new();
    if !dkey_post_nnf_enabled() {
        return out;
    }
    let mut seen = std::collections::HashSet::new();
    for expr in pool.iter_exprs() {
        if let ConceptExpr::Not(inner) = expr {
            walk(pool, *inner, &mut seen, &mut out);
        }
    }
    out
}

/// Merge-aware role-component map for bounded DKey-disjointness seeding.
///
/// `components[dkey_class]` = the set of role-component roots the `DKey` is
/// reachable under (a `DKey` may appear under several roles). `unanchored` =
/// `DKeys` that occur in a class position OUTSIDE any role restriction /
/// `ObjectPropertyRange` (cannot arise from the data lowering — every lowered
/// `DKey` is a restriction filler or a range — but handled conservatively:
/// an unanchored `DKey` pairs with every key in its bucket).
struct DkeyComponents {
    components: std::collections::HashMap<ClassId, Vec<usize>>,
    unanchored: std::collections::HashSet<ClassId>,
    /// MEASUREMENT: component ids containing a COLLAPSE role (spec R4-closed).
    collapse_comps: std::collections::HashSet<usize>,
    /// MEASUREMENT: per key, the component ids where it occurs in a BROADCAST
    /// position (a range or `∀` filler). A key may be both value and broadcast
    /// in one component; if broadcast here, it is not "value-only" here (spec R2).
    broadcast_in: std::collections::HashMap<ClassId, Vec<usize>>,
}

/// MEASUREMENT (2026-07-30, report-only): is `cid` provably incapable of collapsing
/// two successors onto one node? True only when the filler consists EXCLUSIVELY of
/// `DKey` atomics under `And`/`Or`/`Not`. Anything else may be, or be subsumed by, a
/// nominal and therefore collapse via the o-rule (spec R5) — so it must be treated as
/// a COLLAPSE source. Note the polarity: this asks ALL, whereas the deleted
/// `filler_mentions_dkey` asked ANY.
fn filler_is_pure_dkey(
    pool: &ConceptPool,
    cid: ConceptId,
    dkeys: &std::collections::HashSet<ClassId>,
) -> bool {
    crate::nesting::deep(|| match pool.get(cid) {
        ConceptExpr::Atomic(c) => dkeys.contains(c),
        ConceptExpr::Not(inner) => filler_is_pure_dkey(pool, *inner, dkeys),
        ConceptExpr::And(items) | ConceptExpr::Or(items) => {
            !items.is_empty() && items.iter().all(|&i| filler_is_pure_dkey(pool, i, dkeys))
        }
        _ => false,
    })
}

/// MEASUREMENT counters for the collapse/broadcast split (`RUSTDL_DKEY_SPLIT_STATS=1`).
/// Report-only: nothing here changes which axioms are emitted.
pub static DKEY_SPLIT_TOTAL: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
pub static DKEY_SPLIT_WOULD_DROP: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

// REMOVED 2026-07-30: `filler_mentions_dkey`. It gated whether an
// `ObjectPropertyRange` / `∀` marked its role merge-inducing, on the theory that
// only a `DKey`-bearing filler can put a key into every successor label. Adversarial
// review found the counterexample: a filler that forces successors to be the SAME
// individual (`ObjectOneOf(o)`, or any class subsumed by one) collapses them via the
// o-rule, so two distinct VALUE keys share a label without the filler mentioning a
// `DKey` at all. That is not syntactically detectable, so the test was replaced by
// treating ANY range / `∀` as merge-inducing. Regression:
// `crates/owl-dl-reasoner/tests/dkey_nominal_range_merge.rs`.

/// Invoke `f` on every `DKey` atomic reachable from `cid` through
/// `Not`/`And`/`Or` only (stopping at nested role restrictions — those are
/// anchored by their own pool entry).
fn collect_direct_dkeys(
    pool: &ConceptPool,
    cid: ConceptId,
    dkeys: &std::collections::HashSet<ClassId>,
    f: &mut impl FnMut(ClassId),
) {
    crate::nesting::deep(|| match pool.get(cid) {
        ConceptExpr::Atomic(c) if dkeys.contains(c) => {
            f(*c);
        }
        ConceptExpr::Not(inner) => collect_direct_dkeys(pool, *inner, dkeys, f),
        ConceptExpr::And(items) | ConceptExpr::Or(items) => {
            for &i in items {
                collect_direct_dkeys(pool, i, dkeys, f);
            }
        }
        _ => {}
    });
}

/// Build the merge-aware role components + `DKey` anchoring map.
///
/// Soundness/completeness fact (the spec's §2.1): a
/// `DisjointClasses(DKey_a, DKey_b)` axiom is only ever CONSUMED when both
/// `DKeys` land in one node's label, which requires their carrier roles to be
/// (transitive) sub-roles of a common **merge-inducing** role `f`:
/// functional / inverse-functional / occurring in a `≤n` restriction /
/// carrying a `∀f.DKey` filler or a `DKey` `ObjectPropertyRange` (a range acts
/// as a global `∀`). Two `DKeys` under roles NOT so connected can never share
/// a label, so their disjointness is dead weight. The component bound is
/// deliberately COARSE in the safe direction (over-union / over-anchor only
/// reduces the perf win; it can never drop a consumable pair):
/// - `M*` closes merge-inducing-ness DOWNWARD through the role hierarchy
///   (a sub-role of a functional role relays the merge to its fillers);
/// - `EquivalentObjectProperties` / `InverseObjectProperties` are treated as
///   mutual sub-edges;
/// - `DKeys` in non-restriction positions (can't arise from the lowering) are
///   returned `unanchored` and pair with everything.
///
/// Load-bearing (dead-end #3): the union is gated on `M*` supers ONLY —
/// unioning on every `SubObjectPropertyOf` collapses all data properties
/// under an `owl:topDataProperty`-style root into one O(k²) component.
fn dkey_components(out: &InternalOntology) -> DkeyComponents {
    use std::collections::{HashMap, HashSet};

    use crate::locality::UnionFind;

    let dkeys: HashSet<ClassId> = out
        .vocabulary
        .classes()
        .filter(|(_, iri)| is_dkey_iri(iri))
        .map(|(cid, _)| cid)
        .collect();
    let num_roles = out.vocabulary.num_roles();
    if dkeys.is_empty() || num_roles == 0 {
        return DkeyComponents {
            components: HashMap::new(),
            unanchored: HashSet::new(),
            collapse_comps: HashSet::new(),
            broadcast_in: HashMap::new(),
        };
    }

    // (a) merge-inducing roles M. `role_id()` ignores inverse polarity —
    // a `≤n r⁻` merge is anchored on the same named role (over-approx, safe).
    let mut merge_inducing = vec![false; num_roles];
    for axiom in &out.axioms {
        match axiom {
            Axiom::FunctionalRole(r) | Axiom::InverseFunctionalRole(r) => {
                merge_inducing[r.role_id().index() as usize] = true;
            }
            // ANY range makes the role merge-inducing — deliberately NOT gated on
            // `filler_mentions_dkey`. Two reasons, the second discovered by
            // adversarial review on 2026-07-30:
            //  1. a `DKey` range puts the range key into EVERY successor label of
            //     the role — the same consumption shape as `∀role.DKey`;
            //  2. a range whose filler forces successors to be the SAME individual
            //     collapses them via the o-rule, so two distinct value keys share
            //     one label. `ObjectPropertyRange(p, ObjectOneOf(o))` does this, and
            //     so does `ObjectPropertyRange(p, C)` with `C ⊑ ObjectOneOf(o)` —
            //     which is NOT syntactically local, so no filler test can catch it.
            //     Gating on `filler_mentions_dkey` here made
            //     `tests/dkey_nominal_range_merge.rs`'s fixture a MISS.
            Axiom::ObjectPropertyRange { role, .. } => {
                merge_inducing[role.role_id().index() as usize] = true;
            }
            _ => {}
        }
    }
    for expr in out.concepts.iter_exprs() {
        match expr {
            // `Max` collapses two successors onto one node. `All` is merge-inducing
            // for the same two reasons as `ObjectPropertyRange` above, and is NOT
            // gated on the filler mentioning a `DKey`: a filler that forces
            // successors to coincide (a nominal, or any class subsumed by one)
            // collapses them via the o-rule, and that is not syntactically
            // detectable. Same body, so one arm.
            ConceptExpr::Max(_, r, _) | ConceptExpr::All(r, _) => {
                merge_inducing[r.role_id().index() as usize] = true;
            }
            _ => {}
        }
    }
    // `RUSTDL_DKEY_POST_NNF` (default ON): the `∀`/`≤n` restrictions that only
    // come into existence at NNF. Both duals are merge-inducing for exactly the
    // reasons the syntactic arm above lists. See [`dkey_post_nnf_enabled`].
    let nnf_duals = collect_nnf_duals(&out.concepts);
    for &(_, r, _) in &nnf_duals {
        merge_inducing[r.role_id().index() as usize] = true;
    }

    // (b) role-hierarchy edges (sub ⊑ sup), incl. chain parts and
    // equivalence / declared-inverse pairs (both directions).
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for axiom in &out.axioms {
        match axiom {
            Axiom::SubObjectPropertyOf { sub, sup } => {
                let sup_id = sup.role_id().index() as usize;
                match sub {
                    SubRolePath::Role(r) => edges.push((r.role_id().index() as usize, sup_id)),
                    SubRolePath::Chain(parts) => {
                        for p in parts {
                            edges.push((p.role_id().index() as usize, sup_id));
                        }
                    }
                }
            }
            Axiom::EquivalentObjectProperties(roles) => {
                for w in roles.windows(2) {
                    let a = w[0].role_id().index() as usize;
                    let b = w[1].role_id().index() as usize;
                    edges.push((a, b));
                    edges.push((b, a));
                }
            }
            Axiom::InverseObjectProperties(p, q) => {
                let a = p.role_id().index() as usize;
                let b = q.role_id().index() as usize;
                edges.push((a, b));
                edges.push((b, a));
            }
            _ => {}
        }
    }

    // (c) M* = downward closure of M along sub-edges: a role with a
    // (transitive) merge-inducing super relays the merge/∀ to its fillers.
    let mut subs_of: Vec<Vec<usize>> = vec![Vec::new(); num_roles];
    for &(sub, sup) in &edges {
        subs_of[sup].push(sub);
    }
    let mut m_star = merge_inducing;
    let mut queue: Vec<usize> = (0..num_roles).filter(|&r| m_star[r]).collect();
    while let Some(sup) = queue.pop() {
        for &sub in &subs_of[sup] {
            if !m_star[sub] {
                m_star[sub] = true;
                queue.push(sub);
            }
        }
    }

    // MEASUREMENT (report-only): the COLLAPSE subset — sources that force two
    // DISTINCT successors onto ONE node, as opposed to BROADCAST sources which put
    // one key on EVERY successor. Per spec R5 a range/`∀` counts as COLLAPSE unless
    // its filler is provably pure-`DKey`, because a nominal-forcing filler collapses
    // via the o-rule and that is not syntactically detectable. Closed DOWNWARD
    // through the role hierarchy exactly as `m_star` is (spec R4).
    let mut collapse = vec![false; num_roles];
    for axiom in &out.axioms {
        match axiom {
            Axiom::FunctionalRole(r) | Axiom::InverseFunctionalRole(r) => {
                collapse[r.role_id().index() as usize] = true;
            }
            Axiom::ObjectPropertyRange { role, range }
                if !filler_is_pure_dkey(&out.concepts, *range, &dkeys) =>
            {
                collapse[role.role_id().index() as usize] = true;
            }
            _ => {}
        }
    }
    for expr in out.concepts.iter_exprs() {
        match expr {
            ConceptExpr::Max(_, r, _) => {
                collapse[r.role_id().index() as usize] = true;
            }
            ConceptExpr::All(r, f) if !filler_is_pure_dkey(&out.concepts, *f, &dkeys) => {
                collapse[r.role_id().index() as usize] = true;
            }
            _ => {}
        }
    }
    // NNF duals, matching the arms just above: a `∀` counts as COLLAPSE unless its
    // filler is provably pure-`DKey`; a `≤n` always does.
    for &(kind, r, f) in &nnf_duals {
        let is_collapse = match kind {
            NnfDual::Forall => !filler_is_pure_dkey(&out.concepts, f, &dkeys),
            NnfDual::Max => true,
        };
        if is_collapse {
            collapse[r.role_id().index() as usize] = true;
        }
    }
    let mut cqueue: Vec<usize> = (0..num_roles).filter(|&r| collapse[r]).collect();
    while let Some(sup) = cqueue.pop() {
        for &sub in &subs_of[sup] {
            if !collapse[sub] {
                collapse[sub] = true;
                cqueue.push(sub);
            }
        }
    }

    // (d) union roles connected via an M*-super ONLY (dead-end #3).
    let mut uf = UnionFind::new(num_roles);
    for &(sub, sup) in &edges {
        if m_star[sup] {
            uf.union(sub, sup);
        }
    }

    // Components containing at least one merge-inducing role. A component with
    // none can never force two `DKey`s into ONE node label (`∃p.A ⊓ ∃p.B` has two
    // distinct successors), so seeding its pairs is dead weight. `None` ⟹ gate
    // off ⟹ every component is treated as merging (pre-2026-07-30 behaviour).
    let merging_comps: Option<HashSet<usize>> = if dkey_merging_gate_enabled() {
        let mut s = HashSet::new();
        for (r, &is_merging) in m_star.iter().enumerate().take(num_roles) {
            if is_merging {
                s.insert(uf.find(r));
            }
        }
        Some(s)
    } else {
        None
    };

    // (e) DKey → component set, from every role-restriction pool expr plus
    // DKey-bearing `ObjectPropertyRange` axioms (range key rides the role).
    // MEASUREMENT: components holding a COLLAPSE role, computed AFTER the union so
    // it reflects merged components.
    let collapse_comps: HashSet<usize> = {
        let mut set = HashSet::new();
        for (r, &is_collapse) in collapse.iter().enumerate() {
            if is_collapse {
                set.insert(uf.find(r));
            }
        }
        set
    };
    let mut broadcast_in: HashMap<ClassId, Vec<usize>> = HashMap::new();
    let mut components: HashMap<ClassId, Vec<usize>> = HashMap::new();
    let anchor = |uf: &mut UnionFind,
                  components: &mut HashMap<ClassId, Vec<usize>>,
                  broadcast_in: &mut HashMap<ClassId, Vec<usize>>,
                  is_broadcast: bool,
                  role: Role,
                  filler: ConceptId| {
        let comp = uf.find(role.role_id().index() as usize);
        if merging_comps.as_ref().is_some_and(|m| !m.contains(&comp)) {
            // Gate ON and this component has no merge-inducing role: the keys
            // under it can never be co-labelled, so leave them unanchored-and-
            // uncomponented. `seed_disjoint_bucket` already skips such keys
            // ("can never reach a node label"); this extends that skip to
            // "can never be CO-labelled".
            return;
        }
        collect_direct_dkeys(&out.concepts, filler, &dkeys, &mut |c| {
            let v = components.entry(c).or_default();
            if !v.contains(&comp) {
                v.push(comp);
            }
            if is_broadcast {
                let b = broadcast_in.entry(c).or_default();
                if !b.contains(&comp) {
                    b.push(comp);
                }
            }
        });
    };
    for expr in out.concepts.iter_exprs() {
        match expr {
            // `Some`/`Min`/`Max` fillers are VALUE positions: the key lands on the
            // generated successor, not on every successor.
            ConceptExpr::Some(r, f) | ConceptExpr::Min(_, r, f) | ConceptExpr::Max(_, r, f) => {
                anchor(&mut uf, &mut components, &mut broadcast_in, false, *r, *f);
            }
            // `∀` is a BROADCAST position: its filler's keys land on EVERY successor.
            ConceptExpr::All(r, f) => {
                anchor(&mut uf, &mut components, &mut broadcast_in, true, *r, *f);
            }
            _ => {}
        }
    }
    // NNF duals: `∀` is a BROADCAST position, `≤n` a VALUE one — same split as the
    // syntactic arms above.
    for &(kind, r, f) in &nnf_duals {
        let is_broadcast = matches!(kind, NnfDual::Forall);
        anchor(
            &mut uf,
            &mut components,
            &mut broadcast_in,
            is_broadcast,
            r,
            f,
        );
    }
    for axiom in &out.axioms {
        // A range is a BROADCAST position, same shape as `∀`.
        if let Axiom::ObjectPropertyRange { role, range } = axiom {
            anchor(
                &mut uf,
                &mut components,
                &mut broadcast_in,
                true,
                *role,
                *range,
            );
        }
    }

    // (f) unanchored scan: DKeys reachable (through Not/And/Or only) from a
    // top-level class position of any axiom — a label placement NOT mediated
    // by a role. Cannot arise from the data lowering; conservative safety net.
    let mut unanchored: HashSet<ClassId> = HashSet::new();
    let mut tops: Vec<ConceptId> = Vec::new();
    for axiom in &out.axioms {
        match axiom {
            Axiom::SubClassOf { sub, sup } => {
                tops.push(*sub);
                tops.push(*sup);
            }
            Axiom::EquivalentClasses(cs) | Axiom::DisjointClasses(cs) => {
                tops.extend(cs.iter().copied());
            }
            Axiom::DisjointUnion { class, members } => {
                if dkeys.contains(class) {
                    unanchored.insert(*class);
                }
                tops.extend(members.iter().copied());
            }
            Axiom::ObjectPropertyDomain { domain, .. } => tops.push(*domain),
            Axiom::ClassAssertion { class, .. } => tops.push(*class),
            _ => {}
        }
    }
    for cid in tops {
        collect_direct_dkeys(&out.concepts, cid, &dkeys, &mut |c| {
            unanchored.insert(c);
        });
    }

    DkeyComponents {
        components,
        unanchored,
        collapse_comps,
        broadcast_in,
    }
}

/// Emit `DisjointClasses([DKey(r_i), DKey(r_j)])` for UNORDERED pairs of
/// distinct keys in one bucket where `disjoint(r_i, r_j)` holds. Uses the
/// native `DisjointClasses` axiom (the shape the D10 ∀-clash probe proved
/// the tableau handles), not a synthetic `And ⊑ ⊥`.
///
/// With `components == None` (`RUSTDL_BOUNDED_DKEY_DISJOINT=0`): every
/// provably-disjoint pair, O(k²). With `Some`: only pairs within one
/// merge-aware role component (see [`dkey_components`]) — the pairs are
/// GROUPED by component first (dead-end #2: a per-pair filter over the
/// O(k²) walk still stalls), so cost is `O(Σ_component` values²). The
/// per-pair `disjoint` range check is kept in both paths (FP-safety: the
/// bounded set is a subset of the sound all-pairs set by construction).
/// Cross-bucket sibling of [`seed_disjoint_bucket`] (#86). Every `a × b` pair is
/// disjoint UNCONDITIONALLY — the two buckets' datatypes have disjoint value
/// spaces, so no per-pair range test applies and none is taken. Each side holds a
/// datatype's range keys AND its enumeration keys (#650: an enumeration key had no
/// cross-datatype disjointness, a certified miss).
///
/// Uses the same merge-aware component gating: a `DisjointClasses` is only ever
/// CONSUMED when both `DKey`s can land in one node label, which needs their data
/// roles connected through a merge-inducing super-role. Cross-component pairs
/// provably never share a label, so skipping them drops zero consumable clash and
/// keeps the volume in the same class as the within-bucket seeding.
///
/// The caller is responsible for passing only genuinely disjoint bucket pairs.
/// Two pairs that look like gaps and are NOT:
///
/// * **`xsd:integer` / `xsd:decimal`** — `integer ⊆ decimal`, so they overlap.
///   `DataPropertyRange(p, xsd:integer)` + `"1.5"^^xsd:decimal` IS inconsistent,
///   but by VALUE MEMBERSHIP (`1.5 ∉ integer`), not by datatype disjointness;
///   rustdl misses it and no rule here can close it. Seeding this pair to catch
///   the `1.5` case would make `"1"^^xsd:integer` in a decimal range a false
///   UNSAT.
/// * **`date:` / `dt:`** — rustdl has both buckets, which makes them inviting.
///   Measured: Konclude reports `date` × `dateTime` CONSISTENT in both
///   directions, and `HermiT` refuses the input entirely with
///   `UnsupportedDatatypeException` because `xsd:date` is not in the OWL 2
///   datatype map (it accepts `dateTime` × `dateTime`, which is what isolates
///   the cause). No peer supports the entailment, so seeding it would
///   manufacture a false positive.
fn seed_cross_bucket_disjoint(
    out: &mut InternalOntology,
    a_keys: &[ClassId],
    b_keys: &[ClassId],
    components: Option<&DkeyComponents>,
) {
    let emit = |out: &mut InternalOntology, a: ClassId, b: ClassId| {
        let ca = out.concepts.atomic(a);
        let cb = out.concepts.atomic(b);
        out.axioms.push(Axiom::DisjointClasses(vec![ca, cb]));
    };
    let Some(comp) = components else {
        for a in a_keys {
            for b in b_keys {
                emit(out, *a, *b);
            }
        }
        return;
    };
    // `reach(k)` = the components k participates in, or None when k is
    // unanchored (pairs with everything). A key that is neither anchored nor
    // unanchored appears under no role restriction, can never reach a node
    // label, and is skipped — same rule as `seed_disjoint_bucket`.
    let reach = |k: &ClassId| -> Option<Option<&Vec<usize>>> {
        if comp.unanchored.contains(k) {
            return Some(None);
        }
        comp.components.get(k).map(Some)
    };
    let mut emitted: std::collections::HashSet<(ClassId, ClassId)> =
        std::collections::HashSet::new();
    for a in a_keys {
        let Some(ra) = reach(a) else { continue };
        for b in b_keys {
            let Some(rb) = reach(b) else { continue };
            let shares = match (ra, rb) {
                // an unanchored key pairs with every key in the other bucket
                (None, _) | (_, None) => true,
                // component lists are short (a key sits in few components), so a
                // nested scan beats building a set per pair
                (Some(sa), Some(sb)) => sa.iter().any(|c| sb.contains(c)),
            };
            if !shares {
                continue;
            }
            let pair = if a.index() <= b.index() {
                (*a, *b)
            } else {
                (*b, *a)
            };
            if emitted.insert(pair) {
                emit(out, *a, *b);
            }
        }
    }
}

fn seed_disjoint_bucket<R>(
    out: &mut InternalOntology,
    keys: &[(ClassId, R)],
    disjoint: impl Fn(&R, &R) -> bool,
    components: Option<&DkeyComponents>,
) {
    seed_disjoint_bucket_coded(
        out,
        keys,
        disjoint,
        components,
        None::<fn(&R) -> Option<()>>,
    );
}

/// [`seed_disjoint_bucket`], plus the coded path: when `point` is given, it names the
/// keys that stand for a single value, and must satisfy, for any two keys `a`, `b` it
/// maps to `Some`: `disjoint(a, b)` iff `point(a) != point(b)`. In a role component
/// whose pairs are never dropped by the collapse/broadcast split, a family of at least
/// [`dkey_disjoint_code_min`] distinct such values is seeded by [`seed_coded_family`]
/// in `O(k log k)`; the other keys of the component still pair with everything
/// pairwise. Smaller families, and every bucket without `point`, emit exactly the
/// pairwise axioms they always did.
fn seed_disjoint_bucket_coded<R, P: Ord>(
    out: &mut InternalOntology,
    keys: &[(ClassId, R)],
    disjoint: impl Fn(&R, &R) -> bool,
    components: Option<&DkeyComponents>,
    point: Option<fn(&R) -> Option<P>>,
) {
    let Some(comp) = components else {
        for (i, (a_cid, a_r)) in keys.iter().enumerate() {
            if conversion_cut() {
                return;
            }
            for (b_cid, b_r) in keys.iter().skip(i + 1) {
                if disjoint(a_r, b_r) {
                    let a = out.concepts.atomic(*a_cid);
                    let b = out.concepts.atomic(*b_cid);
                    out.axioms.push(Axiom::DisjointClasses(vec![a, b]));
                }
            }
        }
        return;
    };
    // Group bucket entries by role component. BTreeMap ⟹ deterministic
    // iteration ⟹ deterministic axiom order across runs (byte-identical
    // conversion output matters to the identity gates).
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    // Unanchored keys pair with every anchored/unanchored key in the bucket.
    let mut global: Vec<usize> = Vec::new();
    let mut anchored: Vec<usize> = Vec::new();
    for (idx, (cid, _)) in keys.iter().enumerate() {
        if comp.unanchored.contains(cid) {
            global.push(idx);
            continue;
        }
        if let Some(cs) = comp.components.get(cid) {
            anchored.push(idx);
            for &c in cs {
                groups.entry(c).or_default().push(idx);
            }
        }
        // Neither anchored nor unanchored: the DKey appears under no role
        // restriction at all — it can never reach a node label, so its
        // disjointness is dead weight; skip it entirely.
    }
    // A key can sit in several groups (several components) and `global`
    // overlaps every group — dedup emitted pairs.
    let mut emitted: std::collections::HashSet<(ClassId, ClassId)> =
        std::collections::HashSet::new();
    // ORDERING LEVER (2026-08-01, `RUSTDL_DKEY_EMIT_ORDER`, default ON since 2026-08-03).
    // Pairs the collapse/broadcast split DECLINED in some component. With the
    // lever on, declining no longer SPENDS the pair, so a pair recorded here may
    // still be emitted from a later component; only `deferred \ emitted` was
    // genuinely dropped. STATS-ONLY (populated when `RUSTDL_DKEY_SPLIT_STATS=1`).
    let mut deferred: std::collections::HashSet<(ClassId, ClassId)> =
        std::collections::HashSet::new();
    let emit_order = dkey_emit_order_enabled();
    let code_min = dkey_disjoint_code_min();
    let pair_cap = dkey_disjoint_pair_cap();
    // Coded families, emitted once the pairwise walk has released `out`.
    let mut families: Vec<(Vec<(ClassId, usize)>, usize)> = Vec::new();
    let InternalOntology {
        concepts,
        axioms,
        dropped,
        ..
    } = &mut *out;
    // The backstop: charge `work` candidate pairs to this conversion's budget, or
    // record the component as dropped and tell the caller to skip it.
    let mut spend = |work: u64| -> bool {
        let spent = DKEY_PAIRS_SPENT.get();
        if spent.saturating_add(work) > pair_cap {
            dropped.record(DKEY_PAIR_CAP_DROP_KIND.to_string());
            return false;
        }
        DKEY_PAIRS_SPENT.set(spent + work);
        true
    };
    let tri = |n: usize| (n as u64) * (n as u64).saturating_sub(1) / 2;
    // MEASUREMENT (report-only, `RUSTDL_DKEY_SPLIT_STATS=1`): `in_comp` is `Some(c)`
    // for a same-component pair and `None` for the unanchored (`global`) pairings,
    // which are unconditional (spec R6) and therefore never scored as droppable.
    let stats = dkey_split_stats_enabled();
    let split = dkey_collapse_split_enabled();
    let mut try_emit = |a_idx: usize, b_idx: usize, in_comp: Option<usize>| {
        let (a_cid, a_r) = &keys[a_idx];
        let (b_cid, b_r) = &keys[b_idx];
        if !disjoint(a_r, b_r) {
            return;
        }
        let pair = if a_cid.index() <= b_cid.index() {
            (*a_cid, *b_cid)
        } else {
            (*b_cid, *a_cid)
        };
        // DEDUP, two spellings of the same job.
        //
        // OFF (historical): claim the pair HERE, before the droppable test. A pair
        // that spans two role components is therefore spent by whichever component
        // the `BTreeMap` reaches first — and if the split declines it THERE, the
        // component where it is consumable never gets a turn. That is a silent
        // completeness defect, not a dedup: it drops an entailed axiom.
        //
        // ON (`RUSTDL_DKEY_EMIT_ORDER=1`): only LOOK here; the pair is claimed at
        // the emit site below. Dedup is preserved exactly — the `contains` guard
        // rejects any pair already emitted, and the single-threaded walk visits
        // each (pair, component) at most once, so a pair is pushed at most once.
        if emit_order {
            if emitted.contains(&pair) {
                return;
            }
        } else if !emitted.insert(pair) {
            return;
        }
        // Would the collapse/broadcast split drop this pair? Only when the component
        // has NO collapse role AND BOTH keys are value-only there. `in_comp` is
        // `None` for the unanchored `global` pairings, which are unconditional
        // (spec R6) and therefore never droppable.
        let droppable = in_comp.is_some_and(|c| {
            let value_only =
                |cid: &ClassId| !comp.broadcast_in.get(cid).is_some_and(|v| v.contains(&c));
            !comp.collapse_comps.contains(&c) && value_only(a_cid) && value_only(b_cid)
        });
        // Lever ON: a per-(pair, component) tally would double-count a multi-component
        // pair, so the counters are settled once after the walk, from the sets.
        if stats && !emit_order {
            use std::sync::atomic::Ordering;
            DKEY_SPLIT_TOTAL.fetch_add(1, Ordering::Relaxed);
            if droppable {
                DKEY_SPLIT_WOULD_DROP.fetch_add(1, Ordering::Relaxed);
            }
        }
        if split && droppable {
            if stats && emit_order {
                deferred.insert(pair);
            }
            return;
        }
        if emit_order {
            emitted.insert(pair);
        }
        let a = concepts.atomic(*a_cid);
        let b = concepts.atomic(*b_cid);
        axioms.push(Axiom::DisjointClasses(vec![a, b]));
    };
    // COMPONENT-LEVEL SKIP (`RUSTDL_DKEY_GROUP_SKIP`, default ON; see `dkey_group_skip_enabled`).
    //
    // `droppable` above is `!collapse_comps.contains(c) && value_only(a) && value_only(b)`.
    // The first conjunct is a property of the COMPONENT, and `value_only` is a property of
    // ONE key in that component — none of it is per-PAIR. So when a component has no
    // collapse role and EVERY key in it is value-only there, every one of its C(k,2) pairs
    // is droppable, and the whole group can be skipped in O(k) instead of enumerated in
    // O(k²).
    //
    // Measured: this is the entire cost of two DNF-tail members. `ore_ont_10929` enumerates
    // **248,465,112** pairs and drops **100%** of them; `ore_ont_15635` **294,744,041**, also
    // 100%. That is ~543 M pair-visits at ~0.39 µs each — `ore_ont_10929` spends 96 s of a
    // 97.6 s `tbox-stats` inside conversion, with **12 classes** to reason about.
    // See `docs/benchmarks/2026-08-20-dkey-residual-class-unpark-case.md`.
    //
    // EQUIVALENT to the per-pair path when `split` is on: a skipped pair would have hit the
    // `split && droppable` early-return anyway. It is gated on `split` for exactly that
    // reason — with the split off nothing is droppable and the skip must not fire. Under
    // `emit_order` (default ON) a pair spanning two components is still enumerated in the
    // OTHER component, so skipping one cannot drop an axiom that was consumable elsewhere.
    // GATED ON `emit_order` TOO, and that is a CORRECTNESS precondition, not tidiness.
    //
    // The skip is equivalent to the per-pair path only because a pair spanning two
    // components is still enumerated in the OTHER component. That holds under
    // `emit_order` (declining only LOOKS, it does not claim the pair). With `emit_order`
    // OFF, declining SPENDS the pair — so eliding a group changes WHICH component spends
    // it, and the skip stops being behaviour-preserving: it incidentally repairs the
    // ordering defect that `RUSTDL_DKEY_EMIT_ORDER` exists to fix, which four in-tree
    // canaries detect (`dkey_emit_order.rs`, `dkey_flag_defaults.rs`). Those canaries
    // found this; the comment above previously ASSERTED the `emit_order` dependency
    // without enforcing it.
    let group_skip = dkey_group_skip_enabled() && split && emit_order;
    for (&c, group) in &groups {
        // CODED PATH. Only where no pair of the component is droppable (a collapse
        // component, or the split off), so the code stands for exactly the pairs the
        // walk below would have emitted.
        if let Some(point) = point.filter(|_| !split || comp.collapse_comps.contains(&c)) {
            let mut index: std::collections::BTreeMap<P, usize> = std::collections::BTreeMap::new();
            let mut family: Vec<(ClassId, usize)> = Vec::new();
            let mut pts: Vec<usize> = Vec::new();
            let mut rest: Vec<usize> = Vec::new();
            for &k in group {
                if let Some(p) = point(&keys[k].1) {
                    let next = index.len();
                    family.push((keys[k].0, *index.entry(p).or_insert(next)));
                    pts.push(k);
                } else {
                    rest.push(k);
                }
            }
            let n = index.len();
            if n >= 2 && n >= code_min {
                if !spend(tri(rest.len()) + (rest.len() as u64) * (pts.len() as u64)) {
                    // The cap skips only the pairwise remainder (recorded in `dropped`);
                    // the code is O(k log k) and exact, so it is still emitted.
                    families.push((family, n));
                    continue;
                }
                for (i, &a_idx) in rest.iter().enumerate() {
                    if conversion_cut() {
                        break;
                    }
                    for &b_idx in &rest[i + 1..] {
                        try_emit(a_idx, b_idx, Some(c));
                    }
                    for &b_idx in &pts {
                        try_emit(a_idx, b_idx, Some(c));
                    }
                }
                families.push((family, n));
                continue;
            }
        }
        if group_skip && !comp.collapse_comps.contains(&c) {
            // PARTITION, rather than an all-or-nothing test. `droppable` needs BOTH keys of
            // a pair value-only, so the droppable block is exactly value-only × value-only.
            // Requiring the WHOLE group to be value-only was measured to never fire (95.5 s
            // → 94.2 s on `ore_ont_10929`): a single broadcast key that forms no disjoint
            // pair defeats it while the drop rate is still 100%. So skip the vo×vo block and
            // still enumerate anything touching a broadcast key.
            let (vo, rest): (Vec<usize>, Vec<usize>) = group.iter().partition(|&&idx| {
                let (cid, _) = &keys[idx];
                !comp.broadcast_in.get(cid).is_some_and(|v| v.contains(&c))
            });
            if !vo.is_empty() {
                if !spend(tri(rest.len()) + (rest.len() as u64) * (vo.len() as u64)) {
                    continue;
                }
                for (i, &a_idx) in rest.iter().enumerate() {
                    if conversion_cut() {
                        break;
                    }
                    for &b_idx in &rest[i + 1..] {
                        try_emit(a_idx, b_idx, Some(c));
                    }
                    for &b_idx in &vo {
                        try_emit(a_idx, b_idx, Some(c));
                    }
                }
                // vo × vo is entirely droppable — skipped, O(|rest|·k) instead of O(k²).
                continue;
            }
            if false {
                // Every pair here is droppable; do not pay O(k²) to rediscover that.
                //
                // STATS CONSEQUENCE, deliberate: `RUSTDL_DKEY_SPLIT_STATS` counters
                // UNDERCOUNT when this fires, because tallying the skipped pairs would
                // require the very enumeration the skip exists to avoid. So compare
                // `dkey_pairs_total` only between runs with the same setting of this flag.
                continue;
            }
        }
        if !spend(tri(group.len())) {
            continue;
        }
        for (i, &a_idx) in group.iter().enumerate() {
            if conversion_cut() {
                break;
            }
            for &b_idx in &group[i + 1..] {
                try_emit(a_idx, b_idx, Some(c));
            }
        }
    }
    for (i, &a_idx) in global.iter().enumerate() {
        if conversion_cut() {
            break;
        }
        for &b_idx in &global[i + 1..] {
            try_emit(a_idx, b_idx, None);
        }
        for &b_idx in &anchored {
            try_emit(a_idx, b_idx, None);
        }
    }
    // MEASUREMENT, lever ON: settle the counters per UNIQUE pair now that every
    // component has had its turn. A pair in `deferred` that also reached `emitted`
    // was declined somewhere and emitted elsewhere — NOT dropped, so it must not
    // score as `would_drop`. `total` = |emitted ∪ deferred|.
    if stats && emit_order {
        use std::sync::atomic::Ordering;
        let dropped = deferred.difference(&emitted).count();
        DKEY_SPLIT_TOTAL.fetch_add(emitted.len() + dropped, Ordering::Relaxed);
        DKEY_SPLIT_WOULD_DROP.fetch_add(dropped, Ordering::Relaxed);
    }
    for (family, n) in &families {
        seed_coded_family(out, family, *n);
    }
}

/// Size-indexed `xsd:string` subsumption seeding — EXACT, not an approximation.
///
/// `seed_bucket` is `O(k²)` in the bucket, and for strings that is the dominant cost of
/// conversion on data-heavy inputs: measured on `ore_ont_10929` the string bucket holds
/// **57,342** keys, so the walk is ~3.29 × 10⁹ ordered pairs and takes **73.9 s** of that
/// ontology's ~94 s `convert_ms` (the disjointness seeding is the other 20.5 s).
///
/// **Every one of those tests is provably futile there**, and the exactness argument is the
/// call site's own: distinct keys imply a STRICT subset, because equal ranges share one
/// `ClassId`. So for two distinct `Set`s, `a ⊆ b` requires `|a| < |b|` — and every string
/// key minted from a `DataPropertyAssertion` is a SINGLETON, so no `Set ⊆ Set` edge can
/// exist at all.
///
/// This enumerates only what can succeed:
/// * `Set ⊆ Top` for every finite set and every `Top` (`(_, Top) => true`);
/// * `Top ⊆ Set` never (`(Top, Set) => false`);
/// * `Set(a) ⊆ Set(b)` only across strictly increasing cardinalities.
///
/// Emission ORDER differs from `seed_bucket`, which is immaterial — `out.axioms` is sorted
/// downstream.
fn seed_str_bucket_indexed(out: &mut InternalOntology, keys: &[(ClassId, StrSet)]) {
    use std::collections::BTreeMap;
    let mut tops: Vec<ClassId> = Vec::new();
    // cardinality -> keys of that size
    let mut by_size: BTreeMap<usize, Vec<(ClassId, &std::collections::BTreeSet<String>)>> =
        BTreeMap::new();
    // #722 PR2a: string-language keys bypass the size index (their size is not a
    // member count) and are related below by exact membership and products.
    let mut langs: Vec<(ClassId, &StrSet)> = Vec::new();
    for (cid, r) in keys {
        match r {
            StrSet::Top => tops.push(*cid),
            StrSet::Set(set) => by_size.entry(set.len()).or_default().push((*cid, set)),
            StrSet::Lang(_) => langs.push((*cid, r)),
        }
    }
    if !langs.is_empty() {
        let edge = |out: &mut InternalOntology, a: ClassId, b: ClassId| {
            let sub = out.concepts.atomic(a);
            let sup = out.concepts.atomic(b);
            out.axioms.push(Axiom::SubClassOf { sub, sup });
        };
        for &(l_cid, l) in &langs {
            if conversion_cut() {
                break;
            }
            // `Lang ⊆ Top` always; `Top ⊆ Lang` never (a key is never every string).
            for &t in &tops {
                edge(out, l_cid, t);
            }
            // Sets against the language: membership per member (no product), and the
            // language inside a large finite set.
            let set_wrap = |set: &std::collections::BTreeSet<String>| StrSet::Set(set.clone());
            for group in by_size.values() {
                for &(s_cid, set) in group {
                    if set.iter().all(|m| l.contains(m)) {
                        edge(out, s_cid, l_cid);
                    }
                    if set.len() > crate::string_lang::ENUMERATE_LIMIT && l.subset(&set_wrap(set)) {
                        edge(out, l_cid, s_cid);
                    }
                }
            }
            for &(m_cid, m) in &langs {
                if m_cid != l_cid && l.subset(m) {
                    edge(out, l_cid, m_cid);
                }
            }
        }
    }
    // Every finite set is below every `Top`.
    for group in by_size.values() {
        for &(sub_cid, _) in group {
            for &top_cid in &tops {
                let sub = out.concepts.atomic(sub_cid);
                let sup = out.concepts.atomic(top_cid);
                out.axioms.push(Axiom::SubClassOf { sub, sup });
            }
        }
    }
    // `Set ⊆ Set` only STRICTLY upward in cardinality.
    let sizes: Vec<usize> = by_size.keys().copied().collect();
    for (i, &m) in sizes.iter().enumerate() {
        for &n in &sizes[i + 1..] {
            for &(sub_cid, sub_set) in &by_size[&m] {
                for &(sup_cid, sup_set) in &by_size[&n] {
                    if sub_set.is_subset(sup_set) {
                        let sub = out.concepts.atomic(sub_cid);
                        let sup = out.concepts.atomic(sup_cid);
                        out.axioms.push(Axiom::SubClassOf { sub, sup });
                    }
                }
            }
        }
    }
}

/// Emit `SubClassOf(DKey(r_i), DKey(r_j))` for every ordered pair of
/// distinct keys in one datatype bucket where `subset(r_i, r_j)` holds.
/// O(k²) in the bucket size (small — bounded by the count of distinct
/// facet/value combinations of that datatype in the ontology).
fn seed_bucket<R>(
    out: &mut InternalOntology,
    keys: &[(ClassId, R)],
    subset: impl Fn(&R, &R) -> bool,
) {
    for (i, (sub_cid, sub_r)) in keys.iter().enumerate() {
        if conversion_cut() {
            return;
        }
        for (j, (sup_cid, sup_r)) in keys.iter().enumerate() {
            if i == j {
                continue;
            }
            if subset(sub_r, sup_r) {
                let sub = out.concepts.atomic(*sub_cid);
                let sup = out.concepts.atomic(*sup_cid);
                out.axioms.push(Axiom::SubClassOf { sub, sup });
            }
        }
    }
}

impl<A: ForIRI> TryFrom<&SetOntology<A>> for InternalOntology {
    type Error = ConversionError;

    fn try_from(src: &SetOntology<A>) -> Result<Self, Self::Error> {
        convert_ontology(src)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::ir::ConceptExpr;
    use horned_owl::model::{Build, RcStr};

    fn b() -> Build<RcStr> {
        Build::new_rc()
    }

    fn ctx() -> (Vocabulary, ConceptPool) {
        (Vocabulary::new(), ConceptPool::new())
    }

    /// A list of references converts to the same as the ontology they come from, whatever their
    /// order, and with the same limit on the depth.
    #[test]
    fn a_list_of_axioms_converts_like_their_ontology() {
        let parse = |body: &str| -> SetOntology<RcStr> {
            let src = format!("Prefix(:=<urn:t#>) Ontology(<urn:t> {body})");
            let config = horned_owl::io::ParserConfiguration::default();
            horned_owl::io::ofn::reader::read(&mut src.as_bytes(), config)
                .expect("parse")
                .0
        };
        let onto = parse(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :A :B) ClassAssertion(:A :a)
             SubClassOf(:A DataMinCardinality(2 :d)) DataPropertyDomain(:d ObjectUnionOf(:C :D))
             DataPropertyRange(:d <http://www.w3.org/2001/XMLSchema#boolean>) Declaration(Class(:E))",
        );
        let whole = convert_ontology(&onto).expect("convert");
        let mut axioms: Vec<_> = onto.iter().collect();
        for _ in 0..2 {
            let listed = convert_axioms(&axioms).expect("convert");
            assert_eq!(listed.axioms, whole.axioms);
            assert_eq!(listed.collapsed_operands, whole.collapsed_operands);
            assert!(listed.vocabulary.class_id("urn:t#E").is_some());
            axioms.reverse();
        }
        let deep = crate::nesting::max_nesting() + 1;
        let onto = parse("SubClassOf(:A :B)");
        let ax = onto
            .iter()
            .find_map(|ac| match &ac.component {
                Component::SubClassOf(ax) => Some(ax),
                _ => None,
            })
            .expect("one axiom");
        let mut sup = ax.sup.clone();
        for _ in 0..deep {
            sup = ClassExpression::ObjectComplementOf(Box::new(sup));
        }
        let ac: AnnotatedComponent<RcStr> =
            horned_owl::model::SubClassOf::new(sup, ax.sub.clone()).into();
        let refused = convert_axioms(&[&ac]);
        assert!(matches!(refused, Err(ConversionError::TooDeep { .. })));
        // Its derived `Drop` recurses.
        std::mem::forget(ac);
    }

    #[test]
    fn class() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::Class(b().class("http://example.org/A"));
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::Atomic(c) = p.get(id) else {
            panic!("expected Atomic")
        };
        assert_eq!(v.class_iri(*c), "http://example.org/A");
    }

    #[test]
    fn intersection() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectIntersectionOf(vec![
            ClassExpression::Class(b().class("A")),
            ClassExpression::Class(b().class("B")),
        ]);
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::And(args) = p.get(id) else {
            panic!("expected And")
        };
        assert_eq!(args.len(), 2);
    }

    #[test]
    fn empty_intersection_is_top() {
        let (mut v, mut p) = ctx();
        let ce: ClassExpression<RcStr> = ClassExpression::ObjectIntersectionOf(vec![]);
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::Top));
    }

    #[test]
    fn union() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectUnionOf(vec![
            ClassExpression::Class(b().class("A")),
            ClassExpression::Class(b().class("B")),
        ]);
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::Or(_)));
    }

    #[test]
    fn empty_union_is_bot() {
        let (mut v, mut p) = ctx();
        let ce: ClassExpression<RcStr> = ClassExpression::ObjectUnionOf(vec![]);
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::Bot));
    }

    #[test]
    fn complement() {
        let (mut v, mut p) = ctx();
        let ce =
            ClassExpression::ObjectComplementOf(Box::new(ClassExpression::Class(b().class("A"))));
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::Not(_)));
    }

    #[test]
    fn some_values_from() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectSomeValuesFrom {
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            bce: Box::new(ClassExpression::Class(b().class("A"))),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::Some(_, _)));
    }

    #[test]
    fn all_values_from() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectAllValuesFrom {
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            bce: Box::new(ClassExpression::Class(b().class("A"))),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::All(_, _)));
    }

    #[test]
    fn has_value_encodes_as_some_of_nominal() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectHasValue {
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            i: Individual::Named(b().named_individual("a")),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::Some(_, inner) = p.get(id) else {
            panic!("expected Some(_, _)")
        };
        assert!(matches!(p.get(*inner), ConceptExpr::Nominal(_)));
    }

    #[test]
    fn has_self() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectHasSelf(ObjectPropertyExpression::ObjectProperty(
            b().object_property("r"),
        ));
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        assert!(matches!(p.get(id), ConceptExpr::SelfRestriction(_)));
    }

    #[test]
    fn min_cardinality() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectMinCardinality {
            n: 3,
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            bce: Box::new(ClassExpression::Class(b().class("A"))),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::Min(n, _, _) = p.get(id) else {
            panic!("expected Min")
        };
        assert_eq!(*n, 3);
    }

    #[test]
    fn max_cardinality() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectMaxCardinality {
            n: 5,
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            bce: Box::new(ClassExpression::Class(b().class("A"))),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::Max(n, _, _) = p.get(id) else {
            panic!("expected Max")
        };
        assert_eq!(*n, 5);
    }

    #[test]
    fn exact_cardinality_encodes_as_and_of_min_max() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectExactCardinality {
            n: 2,
            ope: ObjectPropertyExpression::ObjectProperty(b().object_property("r")),
            bce: Box::new(ClassExpression::Class(b().class("A"))),
        };
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::And(args) = p.get(id) else {
            panic!("expected And(Min, Max)")
        };
        assert_eq!(args.len(), 2);
        // One of the conjuncts is Min, the other Max.
        let kinds: Vec<&'static str> = args
            .iter()
            .map(|a| match p.get(*a) {
                ConceptExpr::Min(..) => "Min",
                ConceptExpr::Max(..) => "Max",
                _ => "other",
            })
            .collect();
        assert!(kinds.contains(&"Min"));
        assert!(kinds.contains(&"Max"));
    }

    #[test]
    fn one_of_encodes_as_or_of_nominals() {
        let (mut v, mut p) = ctx();
        let ce = ClassExpression::ObjectOneOf(vec![
            Individual::Named(b().named_individual("a")),
            Individual::Named(b().named_individual("b")),
        ]);
        let id = convert_class_expression(&ce, &mut v, &mut p).unwrap();
        let ConceptExpr::Or(args) = p.get(id) else {
            panic!("expected Or")
        };
        assert_eq!(args.len(), 2);
        for a in args {
            assert!(matches!(p.get(*a), ConceptExpr::Nominal(_)));
        }
    }

    #[test]
    fn inverse_object_property_lowers_to_inverse_role() {
        let mut v = Vocabulary::new();
        let ope =
            ObjectPropertyExpression::<RcStr>::InverseObjectProperty(b().object_property("r"));
        let role = convert_object_property(&ope, &mut v).unwrap();
        assert!(role.is_inverse());
        // The named id should match the forward use's id.
        let forward = b().object_property("r");
        let forward_ope = ObjectPropertyExpression::<RcStr>::ObjectProperty(forward);
        let forward_role = convert_object_property(&forward_ope, &mut v).unwrap();
        assert_eq!(role.role_id(), forward_role.role_id());
    }

    #[test]
    fn anonymous_individual_is_interned_under_reserved_prefix() {
        use horned_owl::model::AnonymousIndividual;
        use std::rc::Rc;
        let mut vocab = Vocabulary::new();
        let a: Individual<RcStr> = Individual::Anonymous(AnonymousIndividual(Rc::from("blank-0")));
        let id_a = convert_individual(&a, &mut vocab).expect("anon individual interns");
        // same label → same id (blank-node identity within a document)
        let id_a2 = convert_individual(&a, &mut vocab).expect("anon individual interns");
        assert_eq!(
            id_a, id_a2,
            "same anon label must intern to the same IndividualId"
        );
        // distinct label → distinct id
        let b: Individual<RcStr> = Individual::Anonymous(AnonymousIndividual(Rc::from("blank-1")));
        let id_b = convert_individual(&b, &mut vocab).expect("anon individual interns");
        assert_ne!(
            id_a, id_b,
            "distinct anon labels must intern to distinct IndividualIds"
        );
        // interned under the reserved prefix
        assert!(vocab.individual_iri(id_a).starts_with(ANON_IRI_PREFIX));
    }

    #[test]
    fn data_some_values_rejected() {
        let (mut v, mut p) = ctx();
        let ce: ClassExpression<RcStr> = ClassExpression::DataSomeValuesFrom {
            dp: b().data_property("dp"),
            dr: horned_owl::model::DataRange::Datatype(b().datatype("dt")),
        };
        let err = convert_class_expression(&ce, &mut v, &mut p).unwrap_err();
        assert_eq!(err, ConversionError::UnsupportedDataRange);
    }

    #[test]
    fn shared_subexpressions_share_ids() {
        let (mut v, mut p) = ctx();
        let ce1 = ClassExpression::Class(b().class("A"));
        let ce2 = ClassExpression::Class(b().class("A"));
        let id1 = convert_class_expression(&ce1, &mut v, &mut p).unwrap();
        let id2 = convert_class_expression(&ce2, &mut v, &mut p).unwrap();
        assert_eq!(id1, id2);
        assert_eq!(p.len(), 1);
        assert_eq!(v.num_classes(), 1);
    }

    // ──────────────────────────────────────────────────────────────────
    // Day 11: per-Component axiom conversion tests
    // ──────────────────────────────────────────────────────────────────

    use horned_owl::model as ho;
    use horned_owl::model::MutableOntology;

    fn ce_class(name: &str) -> ClassExpression<RcStr> {
        ClassExpression::Class(b().class(name))
    }

    fn ope(name: &str) -> ObjectPropertyExpression<RcStr> {
        ObjectPropertyExpression::ObjectProperty(b().object_property(name))
    }

    fn named_ind(name: &str) -> Individual<RcStr> {
        Individual::Named(b().named_individual(name))
    }

    fn convert_one(c: &Component<RcStr>) -> (InternalOntology, Option<Axiom>) {
        let mut o = InternalOntology::new();
        let ax = convert_component(c, &mut o.vocabulary, &mut o.concepts).unwrap();
        (o, ax)
    }

    #[test]
    fn sub_class_of_axiom() {
        let c = Component::SubClassOf(ho::SubClassOf {
            sub: ce_class("A"),
            sup: ce_class("B"),
        });
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::SubClassOf { .. })));
    }

    #[test]
    fn equivalent_classes_axiom_keeps_vec() {
        let c = Component::EquivalentClasses(ho::EquivalentClasses(vec![
            ce_class("A"),
            ce_class("B"),
            ce_class("C"),
        ]));
        let (_, ax) = convert_one(&c);
        let Some(Axiom::EquivalentClasses(v)) = ax else {
            panic!()
        };
        assert_eq!(v.len(), 3);
    }

    #[test]
    fn disjoint_classes_axiom() {
        let c = Component::DisjointClasses(ho::DisjointClasses(vec![ce_class("A"), ce_class("B")]));
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::DisjointClasses(_))));
    }

    #[test]
    fn disjoint_union_axiom() {
        let c = Component::DisjointUnion(ho::DisjointUnion(
            b().class("Parent"),
            vec![ce_class("Child1"), ce_class("Child2")],
        ));
        let (_, ax) = convert_one(&c);
        let Some(Axiom::DisjointUnion { members, .. }) = ax else {
            panic!()
        };
        assert_eq!(members.len(), 2);
    }

    #[test]
    fn sub_object_property_of_single() {
        let c = Component::SubObjectPropertyOf(ho::SubObjectPropertyOf {
            sub: SubObjectPropertyExpression::ObjectPropertyExpression(ope("r")),
            sup: ope("s"),
        });
        let (_, ax) = convert_one(&c);
        let Some(Axiom::SubObjectPropertyOf { sub, .. }) = ax else {
            panic!()
        };
        assert!(matches!(sub, SubRolePath::Role(_)));
    }

    #[test]
    fn sub_object_property_of_chain() {
        let c = Component::SubObjectPropertyOf(ho::SubObjectPropertyOf {
            sub: SubObjectPropertyExpression::ObjectPropertyChain(vec![ope("r"), ope("s")]),
            sup: ope("t"),
        });
        let (_, ax) = convert_one(&c);
        let Some(Axiom::SubObjectPropertyOf { sub, .. }) = ax else {
            panic!()
        };
        let SubRolePath::Chain(chain) = sub else {
            panic!()
        };
        assert_eq!(chain.len(), 2);
    }

    #[test]
    fn equivalent_object_properties() {
        let c = Component::EquivalentObjectProperties(ho::EquivalentObjectProperties(vec![
            ope("r"),
            ope("s"),
        ]));
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::EquivalentObjectProperties(_))));
    }

    #[test]
    fn inverse_object_properties_axiom() {
        let c = Component::InverseObjectProperties(ho::InverseObjectProperties(
            b().object_property("r"),
            b().object_property("s"),
        ));
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::InverseObjectProperties(_, _))));
    }

    #[test]
    fn object_property_domain_and_range() {
        let domain_c = Component::ObjectPropertyDomain(ho::ObjectPropertyDomain {
            ope: ope("r"),
            ce: ce_class("A"),
        });
        let range_c = Component::ObjectPropertyRange(ho::ObjectPropertyRange {
            ope: ope("r"),
            ce: ce_class("B"),
        });
        assert!(matches!(
            convert_one(&domain_c).1,
            Some(Axiom::ObjectPropertyDomain { .. })
        ));
        assert!(matches!(
            convert_one(&range_c).1,
            Some(Axiom::ObjectPropertyRange { .. })
        ));
    }

    #[test]
    fn role_characteristics() {
        type AxiomCheck = (Component<RcStr>, fn(&Axiom) -> bool);
        let cases: Vec<AxiomCheck> = vec![
            (
                Component::TransitiveObjectProperty(ho::TransitiveObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::TransitiveRole(_)),
            ),
            (
                Component::FunctionalObjectProperty(ho::FunctionalObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::FunctionalRole(_)),
            ),
            (
                Component::InverseFunctionalObjectProperty(ho::InverseFunctionalObjectProperty(
                    ope("r"),
                )),
                |a| matches!(a, Axiom::InverseFunctionalRole(_)),
            ),
            (
                Component::ReflexiveObjectProperty(ho::ReflexiveObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::ReflexiveRole(_)),
            ),
            (
                Component::IrreflexiveObjectProperty(ho::IrreflexiveObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::IrreflexiveRole(_)),
            ),
            (
                Component::SymmetricObjectProperty(ho::SymmetricObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::SymmetricRole(_)),
            ),
            (
                Component::AsymmetricObjectProperty(ho::AsymmetricObjectProperty(ope("r"))),
                |a| matches!(a, Axiom::AsymmetricRole(_)),
            ),
        ];
        for (c, pred) in cases {
            let (_, ax) = convert_one(&c);
            let ax = ax.expect("expected an axiom");
            assert!(pred(&ax), "wrong axiom: {ax:?}");
        }
    }

    #[test]
    fn class_assertion() {
        let c = Component::ClassAssertion(ho::ClassAssertion {
            ce: ce_class("A"),
            i: named_ind("a"),
        });
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::ClassAssertion { .. })));
    }

    #[test]
    fn object_property_assertion_positive_and_negative() {
        let pos = Component::ObjectPropertyAssertion(ho::ObjectPropertyAssertion {
            ope: ope("r"),
            from: named_ind("a"),
            to: named_ind("b"),
        });
        let neg = Component::NegativeObjectPropertyAssertion(ho::NegativeObjectPropertyAssertion {
            ope: ope("r"),
            from: named_ind("a"),
            to: named_ind("b"),
        });
        assert!(matches!(
            convert_one(&pos).1,
            Some(Axiom::ObjectPropertyAssertion { .. })
        ));
        assert!(matches!(
            convert_one(&neg).1,
            Some(Axiom::NegativeObjectPropertyAssertion { .. })
        ));
    }

    #[test]
    fn same_and_different_individuals() {
        let same =
            Component::SameIndividual(ho::SameIndividual(vec![named_ind("a"), named_ind("b")]));
        let diff = Component::DifferentIndividuals(ho::DifferentIndividuals(vec![
            named_ind("a"),
            named_ind("c"),
        ]));
        assert!(matches!(
            convert_one(&same).1,
            Some(Axiom::SameIndividual(_))
        ));
        assert!(matches!(
            convert_one(&diff).1,
            Some(Axiom::DifferentIndividuals(_))
        ));
    }

    #[test]
    fn declarations() {
        assert!(matches!(
            convert_one(&Component::DeclareClass(ho::DeclareClass(b().class("A")))).1,
            Some(Axiom::DeclareClass(_))
        ));
        assert!(matches!(
            convert_one(&Component::DeclareObjectProperty(
                ho::DeclareObjectProperty(b().object_property("r"))
            ))
            .1,
            Some(Axiom::DeclareObjectProperty(_))
        ));
        assert!(matches!(
            convert_one(&Component::DeclareNamedIndividual(
                ho::DeclareNamedIndividual(b().named_individual("a"))
            ))
            .1,
            Some(Axiom::DeclareNamedIndividual(_))
        ));
    }

    #[test]
    fn metadata_and_annotations_silently_skipped() {
        // OntologyID with no IRIs is the default.
        let id = ho::OntologyID::default();
        let (_, ax) = convert_one(&Component::<RcStr>::OntologyID(id));
        assert!(ax.is_none());
        // AnnotationProperty declaration is dropped (not reasoning-load-bearing).
        let ap = Component::<RcStr>::DeclareAnnotationProperty(ho::DeclareAnnotationProperty(
            b().annotation_property("p"),
        ));
        assert!(convert_one(&ap).1.is_none());
    }

    /// Phase D1 (2026-06-03): data-axiom declarations no longer hard-
    /// error — they're silently dropped as sound under-approximation
    /// so the 4 erroring fixtures (family, ro, sio, shoiq-knowledge)
    /// parse + classify. Phase D2 measures FP/MISSED vs Konclude to
    /// decide if real cardinality reasoning (Tier B) is needed.
    #[test]
    fn data_axiom_declarations_silently_dropped() {
        let c = Component::<RcStr>::DeclareDataProperty(ho::DeclareDataProperty(
            b().data_property("dp"),
        ));
        let mut o = InternalOntology::new();
        let result = convert_component(&c, &mut o.vocabulary, &mut o.concepts).unwrap();
        assert!(
            result.is_none(),
            "Phase D1: data-property declarations drop silently (Ok(None))"
        );
    }

    /// Phase D1 / P3: a `SubClassOf` whose SUP is data cardinality.
    /// INTEGER-qualified cardinality LOWERS (P3) to an object `Max`/`Min`
    /// over the integer `DKey` filler; STRING-qualified cardinality now also
    /// LOWERS (P3 string extension) to an object `Max` over the string `DKey`
    /// filler. Both are wired into the concrete-domain solver; only other
    /// datatype buckets still drop (`UnsupportedDataRange` → `Ok(None)`).
    #[test]
    fn subclass_with_data_cardinality_lowering() {
        use horned_owl::model::{DataProperty, DataRange, Datatype, Literal};
        let dp = DataProperty::<RcStr>(b().iri("http://t/dp"));

        // (a) integer-qualified ≤1 → lowers to a `Max` concept.
        let int_card = Component::<RcStr>::SubClassOf(ho::SubClassOf {
            sub: ce_class("A"),
            sup: ClassExpression::DataMaxCardinality {
                n: 1,
                dp: dp.clone(),
                dr: DataRange::Datatype(Datatype(
                    b().iri("http://www.w3.org/2001/XMLSchema#integer"),
                )),
            },
        });
        let mut o = InternalOntology::new();
        let result = convert_component(&int_card, &mut o.vocabulary, &mut o.concepts).unwrap();
        let axiom = result.expect("P3: integer data cardinality lowers (not dropped)");
        let crate::ontology::Axiom::SubClassOf { sup, .. } = axiom else {
            panic!("expected SubClassOf");
        };
        assert!(
            matches!(o.concepts.get(sup), ConceptExpr::Max(1, _, _)),
            "expected the SUP to lower to Max(1, dp, DKey(int))"
        );

        // (b) string-DataOneOf cardinality now LOWERS (string bucket wired in P3 extension).
        let str_card = Component::<RcStr>::SubClassOf(ho::SubClassOf {
            sub: ce_class("A"),
            sup: ClassExpression::DataMaxCardinality {
                n: 1,
                dp: dp.clone(),
                dr: DataRange::DataOneOf(vec![Literal::Simple {
                    literal: "x".to_string(),
                }]),
            },
        });
        let mut o2 = InternalOntology::new();
        let result2 = convert_component(&str_card, &mut o2.vocabulary, &mut o2.concepts).unwrap();
        let axiom2 = result2.expect("P3 string: string DataOneOf cardinality now lowers");
        let crate::ontology::Axiom::SubClassOf { sup: sup2, .. } = axiom2 else {
            panic!("expected SubClassOf");
        };
        assert!(
            matches!(o2.concepts.get(sup2), ConceptExpr::Max(1, _, _)),
            "expected the SUP to lower to Max(1, dp, DKey(str))"
        );

        // (c) gate-OFF: rdfs:Literal (unqualified) still drops — but as of
        // issue #43, "drop" at the `convert_component` level is now signaled
        // via `Err(UnsupportedDataRange)` (the `ce_or_skip!` macro no longer
        // intercepts it and downgrades to `Ok(None)`); `convert_ontology` is
        // what turns that `Err` into a recorded, non-aborting drop.
        {
            let _lock = DP_ENV_MUTEX
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _g = DpGuard::off();
            let other_card = Component::<RcStr>::SubClassOf(ho::SubClassOf {
                sub: ce_class("A"),
                sup: ClassExpression::DataMaxCardinality {
                    n: 1,
                    dp: dp.clone(),
                    dr: DataRange::Datatype(Datatype(
                        b().iri("http://www.w3.org/2000/01/rdf-schema#Literal"),
                    )),
                },
            });
            let mut o3 = InternalOntology::new();
            assert_eq!(
                convert_component(&other_card, &mut o3.vocabulary, &mut o3.concepts),
                Err(ConversionError::UnsupportedDataRange),
                "gate OFF: unqualified rdfs:Literal cardinality still drops (now via Err)"
            );
        }

        // (d) gate-ON: rdfs:Literal lowers to Max over ⊤ filler.
        {
            let _lock = DP_ENV_MUTEX
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _g = DpGuard::on();
            let unqual_card = Component::<RcStr>::SubClassOf(ho::SubClassOf {
                sub: ce_class("A"),
                sup: ClassExpression::DataMaxCardinality {
                    n: 1,
                    dp,
                    dr: DataRange::Datatype(Datatype(
                        b().iri("http://www.w3.org/2000/01/rdf-schema#Literal"),
                    )),
                },
            });
            let mut o4 = InternalOntology::new();
            let ax4 = convert_component(&unqual_card, &mut o4.vocabulary, &mut o4.concepts)
                .unwrap()
                .expect("gate ON: unqualified rdfs:Literal cardinality lowers");
            let crate::ontology::Axiom::SubClassOf { sup: sup4, .. } = ax4 else {
                panic!("expected SubClassOf");
            };
            assert!(
                matches!(o4.concepts.get(sup4), ConceptExpr::Max(1, _, _)),
                "gate ON: rdfs:Literal cardinality lowers to Max(1, dp, ⊤)"
            );
        }
    }

    #[test]
    fn convert_ontology_smoke() {
        let mut o = SetOntology::<RcStr>::new();
        o.insert(ho::AnnotatedComponent::from(Component::SubClassOf(
            ho::SubClassOf {
                sub: ce_class("A"),
                sup: ce_class("B"),
            },
        )));
        o.insert(ho::AnnotatedComponent::from(Component::DeclareClass(
            ho::DeclareClass(b().class("A")),
        )));
        let internal = convert_ontology(&o).unwrap();
        assert_eq!(internal.num_axioms(), 2);
        assert_eq!(internal.vocabulary.num_classes(), 2); // A, B
    }

    #[test]
    fn try_from_set_ontology() {
        let mut o = SetOntology::<RcStr>::new();
        o.insert(ho::AnnotatedComponent::from(Component::SubClassOf(
            ho::SubClassOf {
                sub: ce_class("A"),
                sup: ce_class("B"),
            },
        )));
        let internal = InternalOntology::try_from(&o).unwrap();
        assert_eq!(internal.num_axioms(), 1);
    }

    // ── Issue #43: graceful degradation (drop + record) ──────────────────

    /// Parse an OFN-functional-syntax string into a `SetOntology`, mirroring
    /// the `parse_str` helper in `data_axioms.rs`'s test module. The prefix
    /// mapping `read_ofn` also returns isn't needed by these tests, so it's
    /// discarded here.
    fn read_ofn_str(src: &str) -> SetOntology<RcStr> {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read as read_ofn;
        use std::io::Cursor;
        let mut r = Cursor::new(src);
        let (onto, _prefixes) =
            read_ofn(&mut r, ParserConfiguration::default()).expect("test fixture parses");
        onto
    }

    /// Gate-level observable for `inv_func_merge_consumable` (#207): whether
    /// `IF(p)` gets its derived `≤1 p⁻` GCI. The reasoner-level canaries cannot
    /// see an over-broad admission, because the GCI is entailed either way.
    fn emits_inverse_functional_max(body: &str) -> bool {
        let src = format!(
            "Prefix(:=<http://ex/#>)\nOntology(<http://ex/>\n\
             Declaration(Class(:A)) Declaration(Class(:D))\n\
             Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
             Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))\n\
             InverseFunctionalObjectProperty(:p)\n{body}\n)"
        );
        let internal = convert_ontology(&read_ofn_str(&src)).expect("converts");
        internal.axioms.iter().any(|ax| {
            matches!(ax, Axiom::SubClassOf { sup, .. }
                if matches!(internal.concepts.get(*sup),
                    ConceptExpr::Max(1, r, _) if r.is_inverse()))
        })
    }

    #[test]
    fn inverse_functional_gate_resolves_declared_inverses_for_min_two() {
        let inv = "InverseObjectProperties(:p :q)";
        // `≥2 q` with `q = p⁻` is `≥2 p⁻`: admitted.
        assert!(emits_inverse_functional_max(&format!(
            "{inv} SubClassOf(:A ObjectMinCardinality(2 :q :D))"
        )));
        // `≥2 q⁻` is `≥2 p`, which `IF(p)` does not bound: not admitted.
        assert!(!emits_inverse_functional_max(&format!(
            "{inv} SubClassOf(:A ObjectMinCardinality(2 ObjectInverseOf(:q) :D))"
        )));
        // A forward `≥2 p` without any declared inverse: not admitted.
        assert!(!emits_inverse_functional_max(
            "SubClassOf(:A ObjectMinCardinality(2 :p :D))"
        ));
        // Self-inverse, both spellings: `p = p⁻`, admitted.
        for decl in [
            "InverseObjectProperties(:p :p)",
            "SymmetricObjectProperty(:p)",
        ] {
            assert!(
                emits_inverse_functional_max(&format!(
                    "{decl} SubClassOf(:A ObjectMinCardinality(2 :p :D))"
                )),
                "{decl}"
            );
        }
        // A SINGLE `∃q` through the partner stays excluded (the declined
        // widening that re-admits the SIO blockers).
        assert!(!emits_inverse_functional_max(&format!(
            "{inv} SubClassOf(:A ObjectSomeValuesFrom(:q :D))"
        )));
    }

    /// #209: the `≥2` arm follows the signed sub-role closure of `p⁻`. Each
    /// admitted row is a role provably below `p⁻`; each refused row is a role
    /// equal to or above `p` (or above `p⁻`), which `IF(p)` does not bound.
    #[test]
    fn inverse_functional_gate_follows_the_signed_sub_role_closure() {
        let min2 = |role: &str| format!("SubClassOf(:A ObjectMinCardinality(2 {role} :D))");
        let admitted = [
            // inverse chain: q = p⁻, s = q⁻ = p, t = s⁻ = p⁻
            "InverseObjectProperties(:p :q) InverseObjectProperties(:q :s) \
             InverseObjectProperties(:s :t) {t}",
            // inverse of an inverse-chain end: s = p, so s⁻ = p⁻
            "InverseObjectProperties(:p :q) InverseObjectProperties(:q :s) {s-}",
            "EquivalentObjectProperties(:p :s) {s-}",
            "InverseObjectProperties(:p :q) EquivalentObjectProperties(:q :s) {s}",
            "InverseObjectProperties(:p :q) SubObjectPropertyOf(:s :q) {s}",
            "SubObjectPropertyOf(:s :p) {s-}",
            // inverse-spelled roles inside the role axioms (polarity)
            "SubObjectPropertyOf(ObjectInverseOf(:s) :p) {s}",
            "SubObjectPropertyOf(:s ObjectInverseOf(:p)) {s}",
            "EquivalentObjectProperties(:q ObjectInverseOf(:p)) {q}",
            "SymmetricObjectProperty(ObjectInverseOf(:p)) {p}",
            // a sub-role cycle
            "InverseObjectProperties(:p :q) SubObjectPropertyOf(:s :q) \
             SubObjectPropertyOf(:q :s) {s}",
            // `ObjectExactCardinality` lowers through `Min`
            "InverseObjectProperties(:p :q) SubObjectPropertyOf(:s :q) \
             SubClassOf(:A ObjectExactCardinality(2 :s :D))",
        ];
        let refused = [
            "InverseObjectProperties(:p :q) SubObjectPropertyOf(:q :s) {s}",
            "EquivalentObjectProperties(:p :s) {s}",
            "InverseObjectProperties(:p :q) InverseObjectProperties(:q :s) {s}",
            "SubObjectPropertyOf(:s :p) {s}",
            // `p ⊑ s⁻` gives `p⁻ ⊑ s`: `s` is ABOVE `p⁻`, not below
            "SubObjectPropertyOf(:p ObjectInverseOf(:s)) {s}",
            // a chain is not a sub-role: `s` alone is not below `q`. Structural
            // only: with IF(p) this ontology is outside OWL 2 DL (non-simple
            // role under a cardinality), so no oracle adjudicates its verdict.
            "InverseObjectProperties(:p :q) \
             SubObjectPropertyOf(ObjectPropertyChain(:s :t) :q) {s}",
        ];
        let fill = |t: &str| {
            t.replace("{t}", &min2(":t"))
                .replace("{q}", &min2(":q"))
                .replace("{p}", &min2(":p"))
                .replace("{s-}", &min2("ObjectInverseOf(:s)"))
                .replace("{s}", &min2(":s"))
        };
        let mut wrong: Vec<String> = Vec::new();
        for t in admitted {
            if !emits_inverse_functional_max(&fill(t)) {
                wrong.push(format!("should admit: {t}"));
            }
        }
        for t in refused {
            if emits_inverse_functional_max(&fill(t)) {
                wrong.push(format!("should refuse: {t}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// #211: whether conversion emits `∃s.⊤ ⊑ ≤1 s` for role `s` (forward).
    fn emits_max_one_on(body: &str, role_iri: &str) -> bool {
        let src = format!(
            "Prefix(:=<http://ex/#>)\nOntology(<http://ex/>\n\
             Declaration(Class(:A)) Declaration(Class(:D))\n\
             Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
             Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))\n{body}\n)"
        );
        let internal = convert_ontology(&read_ofn_str(&src)).expect("converts");
        let want = internal
            .vocabulary
            .role_id(&format!("http://ex/#{role_iri}"));
        internal.axioms.iter().any(|ax| {
            matches!(ax, Axiom::SubClassOf { sup, .. }
                if matches!(internal.concepts.get(*sup),
                    ConceptExpr::Max(1, r, _) if !r.is_inverse() && Some(r.role_id()) == want))
        })
    }

    #[test]
    fn a_sub_role_with_min_two_of_a_bounded_role_gets_its_own_max_one() {
        let min2 = "SubClassOf(:A ObjectMinCardinality(2 :s :D))";
        let mut wrong: Vec<String> = Vec::new();
        for (body, want) in [
            // s ⊑ p, p functional: s is functional.
            (
                format!("FunctionalObjectProperty(:p) SubObjectPropertyOf(:s :p) {min2}"),
                true,
            ),
            // s ⊑ p⁻, p inverse-functional (p⁻ functional): s is functional.
            (
                format!(
                    "InverseFunctionalObjectProperty(:p) \
                     SubObjectPropertyOf(ObjectInverseOf(:s) :p) {min2}"
                ),
                true,
            ),
            // No `≥2` on s: nothing to gain, and it must not cost routing.
            (
                "FunctionalObjectProperty(:p) SubObjectPropertyOf(:s :p) \
                 SubClassOf(:A ObjectSomeValuesFrom(:s :D))"
                    .to_owned(),
                false,
            ),
            // s ABOVE the functional role: not entailed functional.
            (
                format!("FunctionalObjectProperty(:p) SubObjectPropertyOf(:p :s) {min2}"),
                false,
            ),
            // s ⊑ p⁻ with p functional (not p⁻): s is not bounded.
            (
                format!(
                    "FunctionalObjectProperty(:p) \
                     SubObjectPropertyOf(ObjectInverseOf(:s) :p) {min2}"
                ),
                false,
            ),
        ] {
            if emits_max_one_on(&body, "s") != want {
                wrong.push(format!("want {want}: {body}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn convert_records_dropped_unsupported_axiom_and_continues() {
        // NOTE (deviation from the design brief, VERIFIED against this
        // codebase's current state): the brief's canonical "aborts today"
        // example was an anonymous-individual `ClassAssertion`
        // (`ConversionError::AnonymousIndividual`). That is no longer true
        // here — `convert_individual` (see `ANON_IRI_PREFIX` docs above)
        // already interns anonymous individuals as first-class
        // `IndividualId`s, so `AnonymousIndividual` is dead code (never
        // constructed). The one LIVE `Err(ConversionError::UnsupportedAxiom
        // { .. })` path in `convert_component` is `HasKey` (deferred
        // advanced feature — see its match arm). Before this fix, a
        // `HasKey` component aborted the whole `convert_ontology` call via
        // `?`; after the fix, it converts, the axiom is recorded as
        // dropped, and the supported axioms survive.
        let src = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B))
            Declaration(ObjectProperty(:r))
            SubClassOf(:A :B)
            HasKey(:A (:r) ()))";
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("must not abort");
        assert!(
            internal
                .axioms
                .iter()
                .any(|a| matches!(a, Axiom::SubClassOf { .. })),
            "supported axiom survives"
        );
        assert_eq!(
            internal.dropped.total(),
            1,
            "one dropped axiom recorded, got {:?}",
            internal.dropped.by_kind()
        );
        assert!(
            internal
                .dropped
                .by_kind()
                .keys()
                .any(|k| k.contains("HasKey"))
        );
    }

    #[test]
    fn convert_records_each_unresolved_import_as_dropped() {
        // #579: an `Import` was `Ok(None)` like ontology metadata, so a file that
        // imports anything kept every completeness claim that reads `dropped`.
        let src = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Import(<http://example.org/not-loaded>)
            Import(<http://example.org/also-not-loaded>)
            Declaration(Class(:A)) Declaration(Class(:B))
            SubClassOf(:A :B))";
        let internal = convert_ontology(&read_ofn_str(src)).expect("must not abort");
        assert_eq!(
            internal
                .dropped
                .by_kind()
                .get("Import: unsupported axiom (unresolved import)"),
            Some(&2),
            "{:?}",
            internal.dropped.by_kind()
        );
        assert_eq!(internal.dropped.total(), 2);
        let control = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/> Declaration(Class(:A)) SubClassOf(:A :A))";
        assert!(
            convert_ontology(&read_ofn_str(control))
                .unwrap()
                .dropped
                .is_empty()
        );
    }

    #[test]
    fn convert_records_each_swrl_rule_it_cannot_apply_as_dropped() {
        // #557: a SWRL rule was `Ok(None)`, i.e. skipped without a trace, so every
        // completeness claim that reads `dropped` stayed true on a ruled ontology. Rules are
        // applied now (`crate::rules`); one that cannot be is still counted.
        let src = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
            SubClassOf(:A :C) ClassAssertion(:A :a)
            DLSafeRule(Body(ClassAtom(:A Variable(<urn:swrl:var#x>)))
                       Head(ClassAtom(:B Variable(<urn:swrl:var#x>))))
            DLSafeRule(Body(BuiltInAtom(<http://www.w3.org/2003/11/swrlb#add>
                                        Variable(<urn:swrl:var#v>)))
                       Head(ClassAtom(:B :a)))
            DLSafeRule(Body(BuiltInAtom(<http://www.w3.org/2003/11/swrlb#add>
                                        Variable(<urn:swrl:var#v>)))
                       Head(ClassAtom(:C :a))))";
        let internal = convert_ontology(&read_ofn_str(src)).expect("must not abort");
        assert!(
            internal
                .axioms
                .iter()
                .any(|a| matches!(a, Axiom::SubClassOf { .. })),
            "supported axiom survives"
        );
        assert_eq!(
            internal.dropped.by_kind().get("Rule: SWRL built-in atom"),
            Some(&2),
            "each rule is counted: {:?}",
            internal.dropped.by_kind()
        );
        assert_eq!(internal.dropped.total(), 2);
        assert_eq!(internal.rules.applied, 1);
    }

    #[test]
    fn convert_records_dropped_data_range_axiom() {
        // A SubClassOf whose filler is an unsupported nested composite data
        // range: silently dropped today (ce_or_skip → Ok(None)); now recorded.
        let src = r"Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(DataProperty(:p))
            SubClassOf(:A DataSomeValuesFrom(:p DataComplementOf(DataUnionOf(xsd:integer xsd:string)))))";
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("must not abort");
        assert_eq!(internal.dropped.total(), 1);
        assert!(
            internal
                .dropped
                .by_kind()
                .keys()
                .any(|k| k.contains("data range"))
        );
    }

    #[test]
    fn convert_benign_drops_not_recorded() {
        // Metadata / annotations must NOT count as dropped.
        let src = r#"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B)) SubClassOf(:A :B)
            AnnotationAssertion(<http://x/lbl> :A "hi"))"#;
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("ok");
        assert!(
            internal.dropped.is_empty(),
            "benign drops not recorded, got {:?}",
            internal.dropped.by_kind()
        );
    }

    // ── #43 whole-branch review: data-property CONTENT drops must be
    // RECORDED (not silently benign) ─────────────────────────────────────

    #[test]
    fn convert_records_dropped_data_property_assertion_unrecognized_literal() {
        // A DataPropertyAssertion whose literal datatype (xsd:hexBinary) is not
        // DKey-recognized used to be silently dropped as `Ok(None)` — the
        // review found this is CONTENT (an ABox assertion), so it must now
        // be a RECORDED drop, and the axiom must NOT appear in `axioms`.
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let src = r#"Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(DataProperty(:dp))
            Declaration(NamedIndividual(:a))
            ClassAssertion(:A :a)
            DataPropertyAssertion(:dp :a "0F"^^xsd:hexBinary))"#;
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("must not abort");
        assert_eq!(
            internal.dropped.total(),
            1,
            "one dropped axiom recorded, got {:?}",
            internal.dropped.by_kind()
        );
        assert!(
            internal
                .dropped
                .by_kind()
                .keys()
                .any(|k| k.starts_with("DataPropertyAssertion:")),
            "expected a DataPropertyAssertion drop kind, got {:?}",
            internal.dropped.by_kind()
        );
        // Only the supported `ClassAssertion(:A :a)` survives as a
        // ClassAssertion; the dropped DataPropertyAssertion (which would
        // otherwise also lower to a ClassAssertion) contributes none of
        // its own.
        let class_assertions = internal
            .axioms
            .iter()
            .filter(|a| matches!(a, Axiom::ClassAssertion { .. }))
            .count();
        assert_eq!(
            class_assertions, 1,
            "the unsupported data-property assertion must not surface as an axiom, got {:?}",
            internal.axioms
        );
    }

    #[test]
    fn convert_records_dropped_data_property_assertion_gate_off() {
        // RUSTDL_DATA_PROPERTIES=0: the gate-off fall-through used to drop
        // ALL data-property axioms silently (`Ok(None)`); the review found
        // this is CONTENT too, so it must now be recorded.
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::off();
        let src = r#"Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(DataProperty(:dp))
            Declaration(NamedIndividual(:a))
            ClassAssertion(:A :a)
            DataPropertyAssertion(:dp :a "5"^^xsd:integer))"#;
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("must not abort");
        assert_eq!(
            internal.dropped.total(),
            1,
            "gate-off data-property assertion recorded, got {:?}",
            internal.dropped.by_kind()
        );
        assert!(
            internal
                .dropped
                .by_kind()
                .keys()
                .any(|k| k.starts_with("DataPropertyAssertion:")),
            "expected a DataPropertyAssertion drop kind, got {:?}",
            internal.dropped.by_kind()
        );
    }

    #[test]
    fn convert_declare_data_property_alone_not_recorded() {
        // Benign check: a bare DeclareDataProperty (no assertions/ranges)
        // must stay an un-recorded Ok(None) — declarations are metadata,
        // not reasoning content.
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let src = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B))
            Declaration(DataProperty(:dp))
            SubClassOf(:A :B))";
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("ok");
        assert!(
            internal.dropped.is_empty(),
            "a bare DeclareDataProperty must not be recorded, got {:?}",
            internal.dropped.by_kind()
        );
    }

    #[test]
    fn convert_fully_supported_ontology_is_inert() {
        // A fully-supported ontology must yield an EMPTY `dropped` and the
        // expected axiom set unchanged by this refactor.
        let src = r"Prefix(:=<http://ex/#>)
          Ontology(<http://ex/>
            Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
            SubClassOf(:A :B)
            EquivalentClasses(:B :C))";
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("ok");
        assert!(
            internal.dropped.is_empty(),
            "fully-supported ontology drops nothing, got {:?}",
            internal.dropped.by_kind()
        );
        assert!(
            internal
                .axioms
                .iter()
                .any(|a| matches!(a, Axiom::SubClassOf { .. })),
            "SubClassOf axiom present"
        );
        assert!(
            internal
                .axioms
                .iter()
                .any(|a| matches!(a, Axiom::EquivalentClasses(_))),
            "EquivalentClasses axiom present"
        );
    }

    // ── Phase D8: DKey codec + parser-matrix + ordering unit tests ───────

    fn dec(s: &str) -> Decimal {
        parse_decimal(s).unwrap_or_else(|| panic!("parse_decimal({s:?})"))
    }

    /// Sample IRI from each of the `DKey` interval/string buckets (a bounded
    /// range so the encoding is exercised, not just `*`). Now includes the
    /// separate `xsd:double` (`db:`) bucket alongside the `xsd:float` (`f:`)
    /// bucket — the two must be mutually exclusive.
    fn sample_iris() -> Vec<(&'static str, String)> {
        vec![
            (
                "int",
                dkey_iri(IntegerRange {
                    min: Some(3),
                    max: Some(9),
                }),
            ),
            ("float", float_dkey_iri(FloatRange::point(1.5))),
            ("double", double_dkey_iri(FloatRange::point(1.5))),
            (
                "dec",
                ord_dkey_iri(DKEY_DECIMAL_TAG, &OrdRange::point(dec("1.5")), decimal_key),
            ),
            (
                "date",
                ord_dkey_iri(DKEY_DATE_TAG, &OrdRange::point((2020, 1, 15)), date_key),
            ),
            (
                "dt",
                ord_dkey_iri(
                    DKEY_DATETIME_TAG,
                    &OrdRange::point((2020, 1, 15, 12, 30, 0)),
                    datetime_key,
                ),
            ),
            (
                "str",
                str_dkey_iri(&StrSet::Set(
                    ["FULL-TIME".to_string(), "PART-TIME".to_string()]
                        .into_iter()
                        .collect(),
                )),
            ),
            (
                "lang",
                lang_dkey_iri(&LangSet::Set(
                    [
                        ("bonjour".to_string(), "fr".to_string()),
                        ("bonjour".to_string(), "de".to_string()),
                    ]
                    .into_iter()
                    .collect(),
                )),
            ),
            // #42 item 1: the `iset:` multi-interval form. Two components, so it
            // cannot degenerate to the untagged encoding.
            ("iset", int_set_dkey_iri(&sample_int_set())),
            // #314: `bool:` and `uri:` reuse the `StrSet` encoding, so these
            // pin that the string decoder and each other reject them. Members
            // the string sample could also hold make a mixed-up tag show.
            (
                "bool",
                strset_dkey_iri(DKEY_BOOL_TAG, &StrSet::singleton("true".to_string())),
            ),
            ("uri", strset_dkey_iri(DKEY_ANYURI_TAG, &StrSet::Top)),
            // #322: the single `rdf:PlainLiteral` key.
            ("plain", plain_dkey_iri()),
        ]
    }

    /// The interval set `[0,5] ⊔ [10,15]` used by both parser matrices.
    fn sample_int_set() -> IntSet {
        let Some(set) = IntSet::normalized(vec![
            IntegerRange {
                min: Some(0),
                max: Some(5),
            },
            IntegerRange {
                min: Some(10),
                max: Some(15),
            },
        ]) else {
            panic!("two non-empty components normalize to a non-empty set")
        };
        set
    }

    /// THE matrix: each decoder must return `Some` for EXACTLY its own
    /// bucket's IRI and `None` for all others. A single off-diagonal `Some`
    /// = a cross-datatype edge seeded with mismatched semantics = false
    /// positive. Now covers 7 interval/string buckets (int, float, double,
    /// dec, date, dt, str) — float and double must reject each other.
    #[test]
    fn parser_matrix_mutual_exclusivity() {
        let iris = sample_iris();
        let probe = |bucket: &str, iri: &str| -> bool {
            match bucket {
                "int" => parse_dkey_iri(iri).is_some(),
                "float" => parse_float_dkey_iri(iri).is_some(),
                "double" => parse_double_dkey_iri(iri).is_some(),
                "dec" => parse_decimal_dkey_iri(iri).is_some(),
                "date" => parse_date_dkey_iri(iri).is_some(),
                "dt" => parse_datetime_dkey_iri(iri).is_some(),
                "str" => parse_string_dkey_iri(iri).is_some(),
                "lang" => parse_lang_dkey_iri(iri).is_some(),
                "iset" => parse_int_set_dkey_iri(iri).is_some(),
                "bool" => parse_bool_dkey_iri(iri).is_some(),
                "uri" => parse_anyuri_dkey_iri(iri).is_some(),
                "plain" => is_plain_dkey_iri(iri),
                _ => unreachable!(),
            }
        };
        for (decoder, _) in &iris {
            for (bucket, iri) in &iris {
                let accepted = probe(decoder, iri);
                // ONE deliberate off-diagonal cell, and only one: `iset` is a
                // SUPERSET of `int` BY DESIGN — the interval-set decoder must accept
                // the untagged single-interval IRI, because that is how every key
                // written before #42 item 1 still reaches the integer bucket (as a
                // one-component set, whose ops are exact lifts of the scalar ones).
                // The REVERSE cell stays strict and is the FP-critical one: `int`
                // accepting an `iset:` IRI would decode a multi-interval key as a
                // truncated single range and seed edges with the wrong semantics.
                let expected = decoder == bucket || (*decoder == "iset" && *bucket == "int");
                assert_eq!(
                    accepted, expected,
                    "decoder {decoder} on {bucket} IRI {iri:?}: expected {expected}"
                );
            }
        }
    }

    /// #315: a datatype family's class lives under `DKEY_IRI_PREFIX` but is NOT a key.
    /// Every decoder must reject it, or the family class would be read as a value range
    /// (the untagged integer decoder is the risky one: it does no tag check).
    /// The coded-disjointness bit classes (`code:<family>:<bit>:<0|1>`) are the same kind
    /// of non-key class and get the same check; `code:5:0` would otherwise be a fine
    /// shape for an untagged integer interval.
    #[test]
    fn no_dkey_decoder_parses_a_family_iri() {
        let families = [
            "numeric",
            "string",
            "langstring",
            "datetime",
            "boolean",
            "anyuri",
        ]
        .map(|name| format!("{DKEY_IRI_PREFIX}{DKEY_FAMILY_TAG}{name}"));
        let codes = ["0:0:0", "5:0:1", "12345:13:1", "7:0"]
            .map(|body| format!("{DKEY_IRI_PREFIX}{DKEY_CODE_TAG}{body}"));
        for iri in families.iter().chain(codes.iter()) {
            assert!(parse_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_int_set_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_float_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_double_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_decimal_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_date_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_datetime_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_string_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_lang_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_int_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_float_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_double_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_decimal_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_date_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_datetime_oneof_iri(iri).is_none(), "{iri}");
            assert!(parse_bool_dkey_iri(iri).is_none(), "{iri}");
            assert!(parse_anyuri_dkey_iri(iri).is_none(), "{iri}");
            assert!(!is_plain_dkey_iri(iri), "{iri}");
        }
    }

    /// The coded path's precondition: on single-value keys, `point` equality is exactly
    /// non-disjointness. A violation would give one value two codes (a false clash) or two
    /// values one code (a lost clash). Includes the near-collisions: case, whitespace, the
    /// empty string, and a language tag that differs only by case (lowercased at parse).
    #[test]
    fn point_equality_is_exactly_non_disjointness() {
        let strs: Vec<StrSet> = [
            "", "a", "A", "a ", " a", "ab", "1", "01", "true", "http://x",
        ]
        .iter()
        .map(|s| StrSet::singleton((*s).to_string()))
        .collect();
        for a in &strs {
            for b in &strs {
                assert_eq!(
                    str_point(a) != str_point(b),
                    a.disjoint(b),
                    "{a:?} vs {b:?}"
                );
            }
        }
        let langs: Vec<LangSet> = [("x", "en"), ("x", "fr"), ("y", "en"), ("", "en")]
            .iter()
            .map(|(l, t)| LangSet::singleton((*l).to_string(), (*t).to_string()))
            .collect();
        for a in &langs {
            for b in &langs {
                assert_eq!(
                    lang_point(a) != lang_point(b),
                    a.disjoint(b),
                    "{a:?} vs {b:?}"
                );
            }
        }
        // Only one-member sets are points.
        assert_eq!(str_point(&StrSet::Top), None);
        let two = StrSet::Set(["a".to_string(), "b".to_string()].into_iter().collect());
        assert_eq!(str_point(&two), None);
        assert_eq!(
            str_point(&StrSet::Set(std::collections::BTreeSet::new())),
            None
        );
        assert_eq!(lang_point(&LangSet::Top), None);
    }

    /// `seed_coded_family` gives every two distinct indices some bit on which they
    /// differ, and equal indices identical codes; the bit count is ⌈log₂ n⌉.
    #[test]
    fn coded_family_separates_exactly_the_distinct_indices() {
        for n in [2usize, 3, 4, 5, 64, 65, 100] {
            let mut out = InternalOntology::default();
            // Two extra keys repeat indices 0 and n−1: distinct keys, same value.
            let keys: Vec<(ClassId, usize)> = (0..n)
                .chain([0, n - 1])
                .enumerate()
                .map(|(j, i)| (out.vocabulary.intern_class(&format!("urn:k{j}")), i))
                .collect();
            seed_coded_family(&mut out, &keys, n);
            // ⌈log₂ n⌉ for n ≥ 2.
            let bits = (usize::BITS - (n - 1).leading_zeros()) as usize;
            let disj = out
                .axioms
                .iter()
                .filter(|a| matches!(a, Axiom::DisjointClasses(_)))
                .count();
            assert_eq!(disj, bits, "n={n}");
            // code of each key = the set of bit classes it is told to be under
            let concepts: Vec<(ConceptId, usize)> = keys
                .iter()
                .map(|&(k, i)| (out.concepts.atomic(k), i))
                .collect();
            let code = |ck: ConceptId| -> std::collections::BTreeSet<ConceptId> {
                out.axioms
                    .iter()
                    .filter_map(|a| match a {
                        Axiom::SubClassOf { sub, sup } if *sub == ck => Some(*sup),
                        _ => None,
                    })
                    .collect()
            };
            for &(ka, ia) in &concepts {
                assert_eq!(code(ka).len(), bits);
                for &(kb, ib) in &concepts {
                    assert_eq!(code(ka) == code(kb), ia == ib, "n={n} {ia} vs {ib}");
                }
            }
        }
        // n < 2: nothing to separate, nothing emitted.
        let mut out = InternalOntology::default();
        let k = out.vocabulary.intern_class("urn:k");
        seed_coded_family(&mut out, &[(k, 0), (k, 0)], 1);
        assert!(out.axioms.is_empty());
    }

    /// Companion matrix for the six numeric-`DataOneOf` buckets (`io:` / `fo:` /
    /// `dbo:` / `deo:` / `dao:` / `dto:`). Each oneof decoder must return `Some` for
    /// EXACTLY its own oneof IRI and `None` for every other oneof IRI AND for
    /// every interval/string IRI — and, conversely, every interval/string decoder
    /// (including the untagged integer-interval `parse_dkey_iri`, the riskiest
    /// because it does no tag check) must REJECT every oneof IRI. A single
    /// off-diagonal `Some` = a cross-bucket decode → wrong `CardRange` → wrong
    /// capacity → potential false-positive subsumption (FP-critical).
    #[test]
    fn numeric_oneof_parser_matrix_exclusivity() {
        // Bounded oneof IRIs (one per bucket) built via the real encoders.
        let oneof: Vec<(&str, String)> = vec![
            ("io", int_oneof_iri(&[1_i64, 2].into_iter().collect())),
            (
                "fo",
                float_oneof_iri(
                    &[
                        crate::data_axioms::OrdF64::new(1.5),
                        crate::data_axioms::OrdF64::new(2.5),
                    ]
                    .into_iter()
                    .collect(),
                ),
            ),
            (
                "dbo",
                double_oneof_iri(
                    &[
                        crate::data_axioms::OrdF64::new(1.5),
                        crate::data_axioms::OrdF64::new(2.5),
                    ]
                    .into_iter()
                    .collect(),
                ),
            ),
            (
                "deo",
                decimal_oneof_iri(&[dec("1.5"), dec("2.5")].into_iter().collect()),
            ),
            (
                "dao",
                date_oneof_iri(&[(2020, 1, 1), (2020, 1, 2)].into_iter().collect()),
            ),
            (
                "dto",
                datetime_oneof_iri(
                    &[(2020, 1, 1, 0, 0, 0), (2020, 1, 1, 1, 0, 0)]
                        .into_iter()
                        .collect(),
                ),
            ),
        ];
        // Every IRI in the system: the 7 interval/string samples + the 6 oneof.
        let mut all = sample_iris();
        all.extend(oneof.iter().cloned());

        // Decoders for ALL fourteen buckets (8 interval/string/lang + 6 oneof).
        // `db:` (double interval) vs `dbo:` (double oneof) is one
        // near-collision the matrix has to rule out; `lang:` vs `str:`
        // (issue #72) is the other, and the FP it prevents is concrete —
        // a shared bucket would make `"x"` and `"x"@fr` subsume each other.
        let probe = |bucket: &str, iri: &str| -> bool {
            match bucket {
                "int" => parse_dkey_iri(iri).is_some(),
                "float" => parse_float_dkey_iri(iri).is_some(),
                "double" => parse_double_dkey_iri(iri).is_some(),
                "dec" => parse_decimal_dkey_iri(iri).is_some(),
                "date" => parse_date_dkey_iri(iri).is_some(),
                "dt" => parse_datetime_dkey_iri(iri).is_some(),
                "str" => parse_string_dkey_iri(iri).is_some(),
                "lang" => parse_lang_dkey_iri(iri).is_some(),
                "io" => parse_int_oneof_iri(iri).is_some(),
                "fo" => parse_float_oneof_iri(iri).is_some(),
                "dbo" => parse_double_oneof_iri(iri).is_some(),
                "deo" => parse_decimal_oneof_iri(iri).is_some(),
                "dao" => parse_date_oneof_iri(iri).is_some(),
                "dto" => parse_datetime_oneof_iri(iri).is_some(),
                "iset" => parse_int_set_dkey_iri(iri).is_some(),
                "bool" => parse_bool_dkey_iri(iri).is_some(),
                "uri" => parse_anyuri_dkey_iri(iri).is_some(),
                "plain" => is_plain_dkey_iri(iri),
                _ => unreachable!(),
            }
        };
        for (decoder, _) in &all {
            for suffix in [
                "real",
                "infinity:float:negative",
                "infinity:double:positive",
                "xml:45",
            ] {
                assert!(
                    !probe(decoder, &format!("{DKEY_IRI_PREFIX}{suffix}")),
                    "{decoder}: {suffix}"
                );
            }
            for (bucket, iri) in &all {
                let accepted = probe(decoder, iri);
                // ONE deliberate off-diagonal cell, and only one: `iset` is a
                // SUPERSET of `int` BY DESIGN — the interval-set decoder must accept
                // the untagged single-interval IRI, because that is how every key
                // written before #42 item 1 still reaches the integer bucket (as a
                // one-component set, whose ops are exact lifts of the scalar ones).
                // The REVERSE cell stays strict and is the FP-critical one: `int`
                // accepting an `iset:` IRI would decode a multi-interval key as a
                // truncated single range and seed edges with the wrong semantics.
                let expected = decoder == bucket || (*decoder == "iset" && *bucket == "int");
                assert_eq!(
                    accepted, expected,
                    "decoder {decoder} on {bucket} IRI {iri:?}: expected {expected}"
                );
            }
        }
    }

    /// A ONE-COMPONENT interval set keys to the HISTORICAL UNTAGGED IRI, byte-identical.
    ///
    /// This is half the non-regression argument for #42 item 1's residual (the other
    /// half is that every `IntSet` op is a quantified lift of the scalar op): every key
    /// any pre-change ontology could produce still interns to the same `ClassId`, so the
    /// integer bucket is provably unmoved and only genuinely multi-interval keys use the
    /// new form. Break this and the bucket silently splits in two.
    #[test]
    fn a_one_component_interval_set_keys_identically_to_a_bare_range() {
        for r in [
            IntegerRange {
                min: Some(0),
                max: Some(10),
            },
            IntegerRange {
                min: None,
                max: Some(5),
            },
            IntegerRange::unbounded(),
            // The empty range, which `IntSet::single` deliberately does not normalise
            // away — see its docs.
            IntegerRange {
                min: Some(5),
                max: Some(0),
            },
        ] {
            assert_eq!(int_set_dkey_iri(&IntSet::single(r)), dkey_iri(r));
        }
    }

    /// The `iset:` form round-trips, uses the documented spelling, and normalises: the
    /// components come back sorted, merged across a touching seam, and with unbounded
    /// ends preserved.
    #[test]
    fn interval_set_iri_round_trips_and_canonicalises() {
        let two = sample_int_set();
        assert_eq!(int_set_dkey_iri(&two), "urn:rustdl-dkey:iset:0:5;10:15");
        // #343: the public decoder returns the tagged form's intervals and leaves the
        // untagged single-interval form to `decode_integer_dkey`.
        assert_eq!(
            decode_int_set_dkey(&int_set_dkey_iri(&two)),
            Some(vec![(Some(0), Some(5)), (Some(10), Some(15))])
        );
        assert_eq!(decode_int_set_dkey(&dkey_iri(IntegerRange::point(3))), None);
        let unb = IntSet::normalized(vec![
            IntegerRange {
                min: None,
                max: Some(5),
            },
            IntegerRange {
                min: Some(10),
                max: None,
            },
        ])
        .expect("two components");
        assert_eq!(
            decode_int_set_dkey(&int_set_dkey_iri(&unb)),
            Some(vec![(None, Some(5)), (Some(10), None)])
        );
        assert_eq!(parse_int_set_dkey_iri(&int_set_dkey_iri(&two)), Some(two));

        // Unbounded ends on both sides.
        let Some(unb) = IntSet::normalized(vec![
            IntegerRange {
                min: None,
                max: Some(5),
            },
            IntegerRange {
                min: Some(10),
                max: None,
            },
        ]) else {
            panic!("two non-empty components normalize");
        };
        assert_eq!(int_set_dkey_iri(&unb), "urn:rustdl-dkey:iset:*:5;10:*");
        assert_eq!(parse_int_set_dkey_iri(&int_set_dkey_iri(&unb)), Some(unb));

        // Out-of-order, touching components collapse to ONE — so the canonical
        // encoding is the untagged single-interval form, not a two-component `iset:`.
        let Some(merged) = IntSet::normalized(vec![
            IntegerRange {
                min: Some(6),
                max: Some(10),
            },
            IntegerRange {
                min: Some(0),
                max: Some(5),
            },
        ]) else {
            panic!("two non-empty components normalize");
        };
        assert_eq!(int_set_dkey_iri(&merged), "urn:rustdl-dkey:0:10");
    }

    /// A one-component `iset:` IRI is REJECTED. The encoder never emits one (a single
    /// interval takes the untagged form), so accepting it would admit a second spelling
    /// of a set that already has a canonical `ClassId` — two classes for one range,
    /// with no edge between them.
    #[test]
    fn a_degenerate_one_component_iset_iri_is_rejected() {
        assert_eq!(parse_int_set_dkey_iri("urn:rustdl-dkey:iset:0:5"), None);
        // …and the untagged decoder must not accept it either, which is what keeps the
        // rejection from being a silent reinterpretation.
        assert_eq!(parse_dkey_iri("urn:rustdl-dkey:iset:0:5"), None);
    }

    /// ORDERING PIN. `data_range_dkey` runs `flatten_union_of_oneofs` BEFORE the
    /// interval-set arm, so a union whose members are ALL enumerations still lands in
    /// the `io:` bucket — even though the interval-set parser would happily accept it
    /// (an integer enumeration is a set of point intervals).
    ///
    /// This is not cosmetic. The `io:` bucket seeds subsumption with the EXACT
    /// `BTreeSet::is_subset`; the interval bucket uses `IntSet::subset`, a `∀∃` lift
    /// that is an under-approximation on un-normalised operands. Reordering the two arms
    /// would silently downgrade every enumeration union's subsumption seeding — a
    /// completeness regression with no other symptom.
    #[test]
    fn an_all_enumeration_union_still_lands_in_the_enumeration_bucket() {
        use horned_owl::model::{Build, DataRange, Literal};

        let b = Build::<std::rc::Rc<str>>::new();
        let int_lit = |v: &str| Literal::Datatype {
            literal: v.to_string(),
            datatype_iri: b.iri("http://www.w3.org/2001/XMLSchema#integer"),
        };
        let union_of_oneofs: DataRange<std::rc::Rc<str>> = DataRange::DataUnionOf(vec![
            DataRange::DataOneOf(vec![int_lit("1")]),
            DataRange::DataOneOf(vec![int_lit("2")]),
        ]);

        // BOTH parsers accept it — so ORDER, not matching, is what decides the bucket.
        assert!(crate::data_axioms::parse_integer_interval_set(&union_of_oneofs).is_some());
        assert!(flatten_union_of_oneofs(&union_of_oneofs).is_some());

        let mut vocab = Vocabulary::default();
        let mut pool = ConceptPool::default();
        let Some((_, filler)) =
            data_range_dkey(&union_of_oneofs, "http://ex.org/p", &mut vocab, &mut pool)
        else {
            panic!("an all-enumeration union must lower");
        };
        let ConceptExpr::Atomic(cid) = pool.get(filler) else {
            panic!("the filler is the DKey class")
        };
        let iri = vocab.class_iri(*cid);
        assert!(
            parse_int_oneof_iri(iri).is_some(),
            "expected the exact `io:` enumeration bucket, got {iri:?} — the interval-set \
             arm must stay AFTER `flatten_union_of_oneofs`"
        );
    }

    #[test]
    fn dkey_iri_round_trips_all_buckets() {
        // decimal: exact lexical round-trip (incl. negative + sub-1).
        let dr = OrdRange {
            min: Some(dec("-0.5")),
            min_incl: false,
            max: Some(dec("12.34")),
            max_incl: true,
        };
        assert_eq!(
            parse_decimal_dkey_iri(&ord_dkey_iri(DKEY_DECIMAL_TAG, &dr, decimal_key)),
            Some(dr)
        );
        // date: bounded, with an unbounded upper end.
        let dtr = OrdRange {
            min: Some((1999, 12, 31)),
            min_incl: true,
            max: None,
            max_incl: false,
        };
        assert_eq!(
            parse_date_dkey_iri(&ord_dkey_iri(DKEY_DATE_TAG, &dtr, date_key)),
            Some(dtr)
        );
        // dateTime: full six-component round-trip.
        let dttr = OrdRange::point((2020, 6, 9, 8, 15, 45));
        assert_eq!(
            parse_datetime_dkey_iri(&ord_dkey_iri(DKEY_DATETIME_TAG, &dttr, datetime_key)),
            Some(dttr)
        );
    }

    /// The public concrete-domain-solver decode (`is_dkey_iri` +
    /// `decode_integer_dkey`): integer `DKey`s round-trip to primitive bounds;
    /// non-integer-bucket and non-`DKey` IRIs decode to `None`.
    #[test]
    fn public_integer_dkey_decode() {
        let iri = dkey_iri(IntegerRange {
            min: Some(0),
            max: Some(10),
        });
        assert!(is_dkey_iri(&iri));
        assert_eq!(decode_integer_dkey(&iri), Some((Some(0), Some(10))));
        // unbounded-below integer DKey.
        let iri2 = dkey_iri(IntegerRange {
            min: None,
            max: Some(5),
        });
        assert_eq!(decode_integer_dkey(&iri2), Some((None, Some(5))));
        // a float-bucket DKey is NOT an integer DKey (tag fails i64 parse).
        let f = float_dkey_iri(FloatRange {
            min: Some(0.0),
            min_incl: true,
            max: None,
            max_incl: false,
        });
        assert!(is_dkey_iri(&f));
        assert_eq!(decode_integer_dkey(&f), None);
        // a plain class IRI is not a DKey at all.
        assert!(!is_dkey_iri("http://example.org/C"));
        assert_eq!(decode_integer_dkey("http://example.org/C"), None);
    }

    #[test]
    fn decimal_ordering_is_exact() {
        // The FP trap: distinct decimals must never compare equal.
        assert!(dec("0.1") < dec("0.2"));
        assert!(dec("0.45") < dec("0.5")); // pad-to-equal-length, not lex-raw
        assert!(dec("-0.5") < dec("0.5"));
        assert!(dec("-2") < dec("-1")); // larger magnitude ⟹ smaller
        assert_eq!(dec("1.0"), dec("1.00")); // trailing-zero normalization
        assert_eq!(dec("-0"), dec("0")); // signed-zero collapse
        assert_eq!(dec("007.50"), dec("7.5")); // leading + trailing zeros
        assert!(dec("10") > dec("9")); // length-then-lex, not raw lex
        // subset boundary semantics on the real-ish decimal line.
        let open = OrdRange {
            min: Some(dec("0")),
            min_incl: false,
            max: Some(dec("1")),
            max_incl: false,
        };
        assert!(OrdRange::point(dec("0.5")).subset(&open));
        assert!(!OrdRange::point(dec("0")).subset(&open)); // excluded endpoint
        assert!(!OrdRange::point(dec("1")).subset(&open));
    }

    #[test]
    fn temporal_parse_drops_timezone_and_fraction() {
        // Unzoned forms parse.
        assert_eq!(parse_date("2020-01-15"), Some((2020, 1, 15)));
        assert_eq!(
            parse_datetime("2020-01-15T08:30:00"),
            Some((2020, 1, 15, 8, 30, 0))
        );
        // Any timezone or fractional second → dropped (None): the
        // partial-order / precision soundness guards.
        assert_eq!(parse_date("2020-01-15Z"), None);
        assert_eq!(parse_date("2020-01-15+05:00"), None);
        assert_eq!(parse_datetime("2020-01-15T08:30:00Z"), None);
        assert_eq!(parse_datetime("2020-01-15T08:30:00.5"), None);
        assert_eq!(parse_datetime("2020-01-15T08:30:00-05:00"), None);
        // Out-of-range components → dropped.
        assert_eq!(parse_date("2020-13-01"), None);
        assert_eq!(parse_datetime("2020-01-15T25:00:00"), None);
        // Chronological tuple order.
        assert!(parse_date("2019-12-31") < parse_date("2020-01-01"));
        assert!(parse_datetime("2020-01-15T08:00:00") < parse_datetime("2020-01-15T08:00:01"));
    }

    /// Issue #72: the `lang:` bucket round-trips arbitrary content through
    /// its TWO-level encoding. Both halves are hex, joined by `.`, members by
    /// `:` — so a lexical form containing either delimiter cannot forge a
    /// member boundary. That is the reason for hex, and the reason the pair
    /// key is safe to put in an IRI at all.
    #[test]
    fn lang_dkey_iri_round_trips_including_delimiters() {
        let set = LangSet::Set(
            [
                ("a:b.c".to_string(), "fr".to_string()),
                ("naïve — ünïcode".to_string(), "de-ch".to_string()),
                (String::new(), "en".to_string()),
            ]
            .into_iter()
            .collect(),
        );
        assert_eq!(parse_lang_dkey_iri(&lang_dkey_iri(&set)), Some(set));
        assert_eq!(
            parse_lang_dkey_iri(&lang_dkey_iri(&LangSet::Top)),
            Some(LangSet::Top)
        );
        // A langString IRI must NOT decode as a string IRI, or the two
        // datatypes would cross-seed. (The full matrix is
        // `parser_matrix_mutual_exclusivity`; this is the pair that motivated
        // the separate bucket.)
        let lang_iri = lang_dkey_iri(&LangSet::singleton("bonjour".to_string(), "fr".to_string()));
        assert!(parse_string_dkey_iri(&lang_iri).is_none());
        let str_iri = str_dkey_iri(&StrSet::singleton("bonjour".to_string()));
        assert!(parse_lang_dkey_iri(&str_iri).is_none());
    }

    #[test]
    fn string_dkey_round_trips_and_subsets() {
        // Round-trip through hex encoding, including content that contains
        // the IRI delimiters (`:`/`.`) and unicode — the reason for hex.
        let s = StrSet::Set(
            ["a:b".to_string(), "c.d".to_string(), "é".to_string()]
                .into_iter()
                .collect(),
        );
        assert_eq!(parse_string_dkey_iri(&str_dkey_iri(&s)), Some(s));
        assert_eq!(
            parse_string_dkey_iri(&str_dkey_iri(&StrSet::Top)),
            Some(StrSet::Top)
        );
        // Set-containment semantics.
        // #722 PR2a: the empty set and the set of the empty string are different keys.
        let empty = StrSet::Set(std::collections::BTreeSet::new());
        let eps = StrSet::Set([String::new()].into_iter().collect());
        assert_ne!(str_dkey_iri(&empty), str_dkey_iri(&eps));
        assert_eq!(parse_string_dkey_iri(&str_dkey_iri(&empty)), Some(empty));
        assert_eq!(parse_string_dkey_iri(&str_dkey_iri(&eps)), Some(eps));
        let pair = StrSet::Set(
            ["FULL-TIME".to_string(), "PART-TIME".to_string()]
                .into_iter()
                .collect(),
        );
        assert!(StrSet::singleton("FULL-TIME".to_string()).subset(&pair));
        assert!(!StrSet::singleton("CONTRACT".to_string()).subset(&pair));
        assert!(pair.subset(&StrSet::Top)); // anything ⊆ Top
        assert!(!StrSet::Top.subset(&pair)); // Top ⊄ a finite set
        // A `*`-marked Top can never be confused with a set member: hex is
        // never "*", so a singleton {"*"} encodes distinctly.
        let star = StrSet::singleton("*".to_string());
        assert_eq!(parse_string_dkey_iri(&str_dkey_iri(&star)), Some(star));
    }

    // ---- HF3: long-chain decomposition ----

    /// Collect the 2-leg chain axioms from an ontology as
    /// `(leg0_id, leg1_id, sup_id)` tuples (named roles only).
    fn two_leg_chains(o: &InternalOntology) -> Vec<(u32, u32, u32)> {
        o.axioms
            .iter()
            .filter_map(|ax| match ax {
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Chain(p),
                    sup,
                } if p.len() == 2 => Some((
                    p[0].role_id().index(),
                    p[1].role_id().index(),
                    sup.role_id().index(),
                )),
                _ => None,
            })
            .collect()
    }

    fn has_long_chain(o: &InternalOntology) -> bool {
        o.axioms.iter().any(|ax| {
            matches!(ax, Axiom::SubObjectPropertyOf { sub: SubRolePath::Chain(p), .. } if p.len() > 2)
        })
    }

    #[test]
    fn decompose_three_leg_chain_to_two_two_leg() {
        let mut o = InternalOntology::new();
        let (r0, r1, r2, s) = (
            o.vocabulary.intern_role("http://x/r0"),
            o.vocabulary.intern_role("http://x/r1"),
            o.vocabulary.intern_role("http://x/r2"),
            o.vocabulary.intern_role("http://x/s"),
        );
        let n0 = o.vocabulary.num_roles();
        o.axioms.push(Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(vec![Role::Named(r0), Role::Named(r1), Role::Named(r2)]),
            sup: Role::Named(s),
        });
        decompose_long_chains(&mut o);
        // No long chain remains.
        assert!(!has_long_chain(&o), "3-leg chain must be decomposed away");
        // Exactly one fresh aux role allocated.
        assert_eq!(o.vocabulary.num_roles(), n0 + 1, "one aux role expected");
        let aux = u32::try_from(n0).expect("fits"); // first fresh id after the 4 declared roles
        let chains = two_leg_chains(&o);
        // R0∘R1 ⊑ aux ; aux∘R2 ⊑ S.
        assert!(
            chains.contains(&(r0.index(), r1.index(), aux)),
            "expected R0∘R1⊑aux; chains={chains:?}"
        );
        assert!(
            chains.contains(&(aux, r2.index(), s.index())),
            "expected aux∘R2⊑S; chains={chains:?}"
        );
    }

    #[test]
    fn decompose_four_leg_chain() {
        let mut o = InternalOntology::new();
        let ids: Vec<u32> = (0..4)
            .map(|i| o.vocabulary.intern_role(&format!("http://x/r{i}")).index())
            .collect();
        let s = o.vocabulary.intern_role("http://x/s").index();
        let n0 = o.vocabulary.num_roles();
        o.axioms.push(Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(
                ids.iter()
                    .map(|&i| Role::Named(crate::ir::RoleId::new(i)))
                    .collect(),
            ),
            sup: Role::Named(crate::ir::RoleId::new(s)),
        });
        decompose_long_chains(&mut o);
        assert!(!has_long_chain(&o));
        // 4 legs → 3 two-leg chains → 2 aux roles.
        assert_eq!(o.vocabulary.num_roles(), n0 + 2, "two aux roles expected");
        assert_eq!(two_leg_chains(&o).len(), 3, "4-leg → three 2-leg chains");
    }

    #[test]
    fn decompose_two_distinct_chains_use_disjoint_aux() {
        // Soundness: two different 3-leg chains must NOT share an aux id.
        let mut o = InternalOntology::new();
        let r = |o: &mut InternalOntology, n: &str| o.vocabulary.intern_role(n).index();
        let (a0, a1, a2, sa) = (
            r(&mut o, "http://x/a0"),
            r(&mut o, "http://x/a1"),
            r(&mut o, "http://x/a2"),
            r(&mut o, "http://x/sa"),
        );
        let (b0, b1, b2, sb) = (
            r(&mut o, "http://x/b0"),
            r(&mut o, "http://x/b1"),
            r(&mut o, "http://x/b2"),
            r(&mut o, "http://x/sb"),
        );
        use crate::ir::RoleId;
        o.axioms.push(Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(vec![
                Role::Named(RoleId::new(a0)),
                Role::Named(RoleId::new(a1)),
                Role::Named(RoleId::new(a2)),
            ]),
            sup: Role::Named(RoleId::new(sa)),
        });
        o.axioms.push(Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(vec![
                Role::Named(RoleId::new(b0)),
                Role::Named(RoleId::new(b1)),
                Role::Named(RoleId::new(b2)),
            ]),
            sup: Role::Named(RoleId::new(sb)),
        });
        let n0 = o.vocabulary.num_roles();
        decompose_long_chains(&mut o);
        // Two 3-leg chains → 2 aux roles, distinct.
        assert_eq!(o.vocabulary.num_roles(), n0 + 2, "two distinct aux roles");
        let chains = two_leg_chains(&o);
        // The aux feeding chain A must differ from the aux feeding chain B.
        let aux_a = chains
            .iter()
            .find(|(l0, l1, _)| *l0 == a0 && *l1 == a1)
            .map(|(_, _, sup)| *sup)
            .expect("chain A prefix present");
        let aux_b = chains
            .iter()
            .find(|(l0, l1, _)| *l0 == b0 && *l1 == b1)
            .map(|(_, _, sup)| *sup)
            .expect("chain B prefix present");
        assert_ne!(aux_a, aux_b, "distinct chains must use distinct aux roles");
    }

    // ── DataPropertyAssertion gated-lowering tests (RUSTDL_DATA_PROPERTIES) ─

    static DP_ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct DpGuard {
        prior: Option<std::ffi::OsString>,
    }
    impl DpGuard {
        #[allow(unsafe_code)]
        fn on() -> Self {
            let prior = std::env::var_os("RUSTDL_DATA_PROPERTIES");
            // SAFETY: serialized via DP_ENV_MUTEX; restored on Drop.
            unsafe { std::env::set_var("RUSTDL_DATA_PROPERTIES", "1") };
            Self { prior }
        }

        #[allow(unsafe_code)]
        fn off() -> Self {
            let prior = std::env::var_os("RUSTDL_DATA_PROPERTIES");
            // SAFETY: serialized via DP_ENV_MUTEX; restored on Drop.
            unsafe { std::env::set_var("RUSTDL_DATA_PROPERTIES", "0") };
            Self { prior }
        }
    }
    impl Drop for DpGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: see DpGuard::on.
            unsafe {
                match &self.prior {
                    Some(v) => std::env::set_var("RUSTDL_DATA_PROPERTIES", v),
                    None => std::env::remove_var("RUSTDL_DATA_PROPERTIES"),
                }
            }
        }
    }

    const XSD_INT: &str = "http://www.w3.org/2001/XMLSchema#integer";

    fn int_dp_assertion(dp: &str, ind: &str, lexical: &str, dt: &str) -> Component<RcStr> {
        Component::DataPropertyAssertion(ho::DataPropertyAssertion {
            dp: b().data_property(dp),
            from: named_ind(ind),
            to: ho::Literal::Datatype {
                literal: lexical.to_string(),
                datatype_iri: b().iri(dt),
            },
        })
    }

    #[test]
    fn data_property_assertion_lowers_when_gate_on() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = int_dp_assertion("http://t/dp", "http://t/a", "5", XSD_INT);
        let (_, ax) = convert_one(&c);
        assert!(
            matches!(ax, Some(Axiom::ClassAssertion { .. })),
            "gate ON: data assertion lowers to ClassAssertion; got {ax:?}"
        );
    }

    #[test]
    fn data_property_assertion_dropped_when_gate_off() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::off();
        let c = int_dp_assertion("http://t/dp", "http://t/a", "5", XSD_INT);
        let mut o = InternalOntology::new();
        // Issue #43 review: gate-OFF now drops via a RECORDED Err (content
        // axiom), not a benign Ok(None) — see the `convert_ontology` loop.
        let result = convert_component(&c, &mut o.vocabulary, &mut o.concepts);
        assert_eq!(
            result,
            Err(ConversionError::UnsupportedDataRange),
            "gate OFF: data assertion dropped as a recorded Err; got {result:?}"
        );
    }

    #[test]
    fn data_property_assertion_unrecognized_literal_dropped() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        // hexBinary is not a DKey-recognized datatype ⇒ drop even with gate ON.
        // (This used anyURI until #314 gave anyURI a bucket.)
        // Issue #43 review: this is CONTENT (an ABox assertion), so it's now
        // a recorded Err rather than a benign Ok(None).
        let c = int_dp_assertion(
            "http://t/dp",
            "http://t/a",
            "0F",
            "http://www.w3.org/2001/XMLSchema#hexBinary",
        );
        let mut o = InternalOntology::new();
        let result = convert_component(&c, &mut o.vocabulary, &mut o.concepts);
        assert_eq!(
            result,
            Err(ConversionError::UnsupportedDataRange),
            "unrecognized datatype dropped as a recorded Err; got {result:?}"
        );
    }

    #[test]
    fn negative_data_property_assertion_lowers_to_complement() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::NegativeDataPropertyAssertion(ho::NegativeDataPropertyAssertion {
            dp: b().data_property("http://t/dp"),
            from: named_ind("http://t/a"),
            to: ho::Literal::Datatype {
                literal: "5".into(),
                datatype_iri: b().iri(XSD_INT),
            },
        });
        let (o, ax) = convert_one(&c);
        let Some(Axiom::ClassAssertion { class, .. }) = ax else {
            panic!("expected ClassAssertion, got {ax:?}");
        };
        // ¬∃dp.DKey — a Not concept (pool.not(...)).
        assert!(
            matches!(o.concepts.get(class), ConceptExpr::Not(_)),
            "expected a Not concept"
        );
    }

    #[test]
    fn sub_data_property_lowers_to_role_hierarchy() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::SubDataPropertyOf(ho::SubDataPropertyOf {
            sub: b().data_property("http://t/dp"),
            sup: b().data_property("http://t/dq"),
        });
        let (_, ax) = convert_one(&c);
        assert!(
            matches!(ax, Some(Axiom::SubObjectPropertyOf { .. })),
            "got {ax:?}"
        );
    }

    #[test]
    fn equivalent_data_properties_lowers_to_equivalent_roles() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::EquivalentDataProperties(ho::EquivalentDataProperties(vec![
            b().data_property("http://t/dp"),
            b().data_property("http://t/dq"),
        ]));
        let (_, ax) = convert_one(&c);
        let Some(Axiom::EquivalentObjectProperties(roles)) = ax else {
            panic!("got {ax:?}")
        };
        assert_eq!(roles.len(), 2);
    }

    #[test]
    fn disjoint_data_properties_lowers_to_disjoint_roles() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::DisjointDataProperties(ho::DisjointDataProperties(vec![
            b().data_property("http://t/dp"),
            b().data_property("http://t/dq"),
        ]));
        let (_, ax) = convert_one(&c);
        assert!(
            matches!(ax, Some(Axiom::DisjointObjectProperties(_))),
            "got {ax:?}"
        );
    }

    #[test]
    fn functional_data_property_lowers_to_functional_role() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::FunctionalDataProperty(ho::FunctionalDataProperty(
            b().data_property("http://t/dp"),
        ));
        let (_, ax) = convert_one(&c);
        assert!(matches!(ax, Some(Axiom::FunctionalRole(_))), "got {ax:?}");
    }

    #[test]
    fn data_property_domain_lowers_to_object_domain() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::DataPropertyDomain(ho::DataPropertyDomain {
            dp: b().data_property("http://t/dp"),
            ce: ClassExpression::Class(b().class("http://t/C")),
        });
        let (_, ax) = convert_one(&c);
        assert!(
            matches!(ax, Some(Axiom::ObjectPropertyDomain { .. })),
            "got {ax:?}"
        );
    }

    #[test]
    fn data_property_range_integer_lowers_to_object_range() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let c = Component::DataPropertyRange(ho::DataPropertyRange {
            dp: b().data_property("http://t/dp"),
            dr: DataRange::Datatype(b().datatype("http://www.w3.org/2001/XMLSchema#integer")),
        });
        let (_, ax) = convert_one(&c);
        assert!(
            matches!(ax, Some(Axiom::ObjectPropertyRange { .. })),
            "got {ax:?}"
        );
    }

    // ── Bounded DKey-disjointness seeding (RUSTDL_BOUNDED_DKEY_DISJOINT) ──
    // Merge-aware role-component bound (2026-07-20). All tests hold
    // DP_ENV_MUTEX: they depend on RUSTDL_DATA_PROPERTIES and (the flag-off
    // test) toggle RUSTDL_BOUNDED_DKEY_DISJOINT.

    struct BoundedGuard {
        prior: Option<std::ffi::OsString>,
    }
    impl BoundedGuard {
        #[allow(unsafe_code)]
        fn off() -> Self {
            let prior = std::env::var_os("RUSTDL_BOUNDED_DKEY_DISJOINT");
            // SAFETY: serialized via DP_ENV_MUTEX; restored on Drop.
            unsafe { std::env::set_var("RUSTDL_BOUNDED_DKEY_DISJOINT", "0") };
            Self { prior }
        }
    }
    impl Drop for BoundedGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: see BoundedGuard::off.
            unsafe {
                match &self.prior {
                    Some(v) => std::env::set_var("RUSTDL_BOUNDED_DKEY_DISJOINT", v),
                    None => std::env::remove_var("RUSTDL_BOUNDED_DKEY_DISJOINT"),
                }
            }
        }
    }

    /// Count seeded `DisjointClasses` axioms whose operands are all `DKeys`.
    fn dkey_disjoint_count(o: &InternalOntology) -> usize {
        o.axioms
            .iter()
            .filter(|ax| {
                matches!(ax, Axiom::DisjointClasses(cs) if cs.iter().all(|&c| {
                    matches!(o.concepts.get(c), ConceptExpr::Atomic(cid)
                        if is_dkey_iri(o.vocabulary.class_iri(*cid)))
                }))
            })
            .count()
    }

    fn ins(o: &mut SetOntology<RcStr>, c: Component<RcStr>) {
        o.insert(ho::AnnotatedComponent::from(c));
    }

    fn sub_dp(sub: &str, sup: &str) -> Component<RcStr> {
        Component::SubDataPropertyOf(ho::SubDataPropertyOf {
            sub: b().data_property(sub),
            sup: b().data_property(sup),
        })
    }

    fn functional_dp(dp: &str) -> Component<RcStr> {
        Component::FunctionalDataProperty(ho::FunctionalDataProperty(b().data_property(dp)))
    }

    #[test]
    fn bounded_dkey_disjoint_skips_unrelated_roles() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let mut o = SetOntology::<RcStr>::new();
        // Both properties are FUNCTIONAL, so each is merge-inducing and its own
        // same-role pair is genuinely consumable. Without this the whole fixture
        // is non-merging and the correct answer is 0 — which is what
        // `non_merging_data_property_seeds_no_dkey_disjointness` covers. Making
        // them functional is what keeps THIS test about the property it was
        // written for: unrelated roles do not cross-seed.
        ins(&mut o, functional_dp("http://t/dp1"));
        ins(&mut o, functional_dp("http://t/dp2"));
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "2", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "3", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "4", XSD_INT),
        );
        let out = convert_ontology(&o).unwrap();
        // dp1/dp2 are unconnected: only the same-role pairs (1,2) and (3,4)
        // are seeded; the four cross-role pairs are provably unconsumable.
        // 2, not 6 — that gap IS the bounded-seeding property under test.
        assert_eq!(dkey_disjoint_count(&out), 2);
    }

    #[test]
    fn bounded_dkey_disjoint_unions_via_functional_super() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let mut o = SetOntology::<RcStr>::new();
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "2", XSD_INT),
        );
        ins(&mut o, sub_dp("http://t/dp1", "http://t/f"));
        ins(&mut o, sub_dp("http://t/dp2", "http://t/f"));
        ins(&mut o, functional_dp("http://t/f"));
        let out = convert_ontology(&o).unwrap();
        // dp1 and dp2 share the merge-inducing (functional) super f: their
        // fillers CAN co-occur after the ≤1 merge — the pair must be seeded.
        assert_eq!(dkey_disjoint_count(&out), 1);
    }

    #[test]
    fn bounded_dkey_disjoint_ignores_non_merge_super() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let mut o = SetOntology::<RcStr>::new();
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "2", XSD_INT),
        );
        ins(&mut o, sub_dp("http://t/dp1", "http://t/f"));
        ins(&mut o, sub_dp("http://t/dp2", "http://t/f"));
        let out = convert_ontology(&o).unwrap();
        // Dead-end #3 guard: a shared NON-merge-inducing super (the
        // owl:topDataProperty pattern) must NOT union dp1 with dp2 —
        // that collapse is what re-creates the O(k²) component.
        assert_eq!(dkey_disjoint_count(&out), 0);
    }

    #[test]
    fn bounded_dkey_disjoint_transitive_functional_super() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let mut o = SetOntology::<RcStr>::new();
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "2", XSD_INT),
        );
        // dp1 ⊑ mid ⊑ f (functional), dp2 ⊑ f: merge-inducing-ness must
        // close DOWNWARD through the hierarchy (M*), not just direct supers.
        ins(&mut o, sub_dp("http://t/dp1", "http://t/mid"));
        ins(&mut o, sub_dp("http://t/mid", "http://t/f"));
        ins(&mut o, sub_dp("http://t/dp2", "http://t/f"));
        ins(&mut o, functional_dp("http://t/f"));
        let out = convert_ontology(&o).unwrap();
        assert_eq!(dkey_disjoint_count(&out), 1);
    }

    #[test]
    fn bounded_dkey_disjoint_range_anchors_sub_role() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let mut o = SetOntology::<RcStr>::new();
        // value 1 on dp1, dp1 ⊑ f, and a DKey range [10,∞) on f: the range
        // key lands in every f-successor label (incl. dp1-successors), so
        // the (point, range) pair IS consumable and must be seeded even
        // though nothing is functional.
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(&mut o, sub_dp("http://t/dp1", "http://t/f"));
        ins(
            &mut o,
            Component::DataPropertyRange(ho::DataPropertyRange {
                dp: b().data_property("http://t/f"),
                dr: DataRange::DatatypeRestriction(
                    b().datatype("http://www.w3.org/2001/XMLSchema#integer"),
                    vec![ho::FacetRestriction {
                        f: horned_owl::vocab::Facet::MinInclusive,
                        l: ho::Literal::Datatype {
                            literal: "10".to_string(),
                            datatype_iri: b().iri(XSD_INT),
                        },
                    }],
                ),
            }),
        );
        let out = convert_ontology(&o).unwrap();
        assert_eq!(dkey_disjoint_count(&out), 1);
    }

    #[test]
    fn unbounded_flag_restores_all_pairs() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let _b = BoundedGuard::off();
        let mut o = SetOntology::<RcStr>::new();
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "1", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp1", "http://t/a", "2", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "3", XSD_INT),
        );
        ins(
            &mut o,
            int_dp_assertion("http://t/dp2", "http://t/a", "4", XSD_INT),
        );
        let out = convert_ontology(&o).unwrap();
        // `RUSTDL_BOUNDED_DKEY_DISJOINT=0`: unconditional all-pairs — all
        // C(4,2)=6 pairwise-disjoint point pairs.
        assert_eq!(dkey_disjoint_count(&out), 6);
    }

    // ── Merging-gate boundary tests (RUSTDL_DKEY_MERGING_GATE) ────────────
    // These two fixtures differ in EXACTLY ONE axiom — `FunctionalDataProperty`
    // — isolating the gate from every other property of the input.

    /// GATE BOUNDARY, negative side: three integer data values on data property
    /// `:p` with NO merge-inducing characteristic. Nothing can put two `DKey`s
    /// in one node label, so ZERO disjointness pairs must be seeded.
    ///
    /// Non-vacuity: this test FAILS under `RUSTDL_DKEY_MERGING_GATE=0`
    /// (3 pairs get seeded without the gate).
    #[test]
    fn non_merging_data_property_seeds_no_dkey_disjointness() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let src = r#"Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
          Ontology(<http://ex/>
            Declaration(DataProperty(:p))
            Declaration(NamedIndividual(:a))
            Declaration(NamedIndividual(:b))
            Declaration(NamedIndividual(:c))
            DataPropertyAssertion(:p :a "1"^^xsd:integer)
            DataPropertyAssertion(:p :b "2"^^xsd:integer)
            DataPropertyAssertion(:p :c "3"^^xsd:integer))"#;
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("test fixture converts");
        assert_eq!(
            dkey_disjoint_count(&internal),
            0,
            "a non-merge-inducing data property must seed no `DKey` disjointness"
        );
    }

    /// GATE BOUNDARY, positive side: the same fixture plus one
    /// `FunctionalDataProperty` axiom. `:p` is now merge-inducing, so the three
    /// values CAN be forced onto one node and all 3 pairs must be seeded.
    #[test]
    fn functional_data_property_still_seeds_dkey_disjointness() {
        let _lock = DP_ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = DpGuard::on();
        let src = r#"Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
          Ontology(<http://ex/>
            Declaration(DataProperty(:p))
            FunctionalDataProperty(:p)
            Declaration(NamedIndividual(:a))
            Declaration(NamedIndividual(:b))
            Declaration(NamedIndividual(:c))
            DataPropertyAssertion(:p :a "1"^^xsd:integer)
            DataPropertyAssertion(:p :b "2"^^xsd:integer)
            DataPropertyAssertion(:p :c "3"^^xsd:integer))"#;
        let onto = read_ofn_str(src);
        let internal = convert_ontology(&onto).expect("test fixture converts");
        assert_eq!(
            dkey_disjoint_count(&internal),
            3,
            "a functional data property is merge-inducing: all 3 pairs must be seeded"
        );
    }
}

#[cfg(test)]
mod split_relevance_fails_closed {
    #![allow(clippy::unwrap_used)]
    use super::{
        ClassId, SP_TEXT, SplitKey, SplitKeyIndex, SplitRelevance, SplitRoleFacts, ToldEdges,
    };

    /// Clause (b) on its own, independent of what seeding tells: a pinned literal meeting a
    /// negatively read key makes the component relevant unless a told `p ⊑ K` decides it.
    /// (Seeding decides every ORE-shaped literal today, so only `lg_top2` reaches (b)
    /// end to end.)
    #[test]
    fn a_pinned_literal_needs_a_told_edge_into_a_read_key() {
        let (p, k) = (ClassId::new(1), ClassId::new(2));
        let mut keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        keys.insert(p, (SP_TEXT, Some(SplitKey::Plain)));
        keys.insert(k, (SP_TEXT, Some(SplitKey::Plain)));
        let facts = SplitRoleFacts {
            pinned: vec![p],
            negative: vec![k],
            ..SplitRoleFacts::default()
        };
        let mut told: ToldEdges = std::collections::HashSet::new();
        assert!(SplitRelevance::component_relevant(&facts, &keys, &told));
        told.insert((p, k));
        assert!(!SplitRelevance::component_relevant(&facts, &keys, &told));
        // The same through a broadcast key (a range) instead of a negative read.
        let broadcast = SplitRoleFacts {
            pinned: vec![p],
            broadcast_keys: vec![k],
            ..SplitRoleFacts::default()
        };
        told.clear();
        assert!(SplitRelevance::component_relevant(&broadcast, &keys, &told));
        told.insert((p, k));
        assert!(!SplitRelevance::component_relevant(
            &broadcast, &keys, &told
        ));
    }

    /// A flagged key reached outside any restriction, range or domain (unanchored) counts
    /// even when every component it occurs on is irrelevant. No data lowering produces one
    /// today, so it is pinned here (Fable review of #648).
    #[test]
    fn an_unanchored_key_counts_on_an_irrelevant_component() {
        let k = ClassId::new(9);
        let mut keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        keys.insert(k, (SP_TEXT, Some(SplitKey::Plain)));
        let relevance = SplitRelevance {
            occurs: std::iter::once((k, vec![0])).collect(),
            unanchored: std::iter::once(k).collect(),
            relevant: std::collections::HashSet::new(),
        };
        assert!(relevance.counts(k, &keys));
    }

    /// Clause (a)'s `broadcast` flag: a range or positive `∀` whose filler names no positive
    /// key (a nominal collapses successors without naming one; `dkey_components`,
    /// 2026-07-30). Every data broadcast with a positive key also lands in `broadcast_keys`,
    /// so only this flag covers the keyless one.
    #[test]
    fn a_keyless_broadcast_makes_an_unpinned_successor_relevant() {
        let keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        let told: ToldEdges = std::collections::HashSet::new();
        let facts = SplitRoleFacts {
            unpinned_generator: true,
            broadcast: true,
            ..SplitRoleFacts::default()
        };
        assert!(SplitRelevance::component_relevant(&facts, &keys, &told));
    }

    /// Clause (a)'s two-key filler: no lowering produces one today (`DataIntersectionOf`
    /// fillers are dropped), so it is pinned here. An unpinned successor alone is not
    /// relevant; with a two-key filler it is.
    #[test]
    fn a_two_key_filler_makes_an_unpinned_successor_relevant() {
        let keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        let told: ToldEdges = std::collections::HashSet::new();
        let alone = SplitRoleFacts {
            unpinned_generator: true,
            ..SplitRoleFacts::default()
        };
        assert!(!SplitRelevance::component_relevant(&alone, &keys, &told));
        let multi = SplitRoleFacts {
            multi_key: true,
            ..alone
        };
        assert!(SplitRelevance::component_relevant(&multi, &keys, &told));
    }

    /// Past `SPLIT_PIN_PAIR_CAP` pinned-literal pairs the check reads as relevant without
    /// looking. The pairs here share no value space, so below the cap they decide nothing.
    #[test]
    fn the_pin_pair_cap_reads_as_relevant() {
        use super::{SP_NUM, SPLIT_PIN_PAIR_CAP};
        let mut keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        let side = 1 + SPLIT_PIN_PAIR_CAP.isqrt();
        let id = |i: usize| ClassId::new(u32::try_from(i).unwrap());
        for i in 0..side {
            keys.insert(id(i), (SP_NUM, Some(SplitKey::Plain)));
            keys.insert(id(side + i), (SP_TEXT, Some(SplitKey::Plain)));
        }
        let told: ToldEdges = std::collections::HashSet::new();
        let small = SplitRoleFacts {
            pinned: vec![id(0)],
            negative: vec![id(side)],
            ..SplitRoleFacts::default()
        };
        assert!(!SplitRelevance::component_relevant(&small, &keys, &told));
        let big = SplitRoleFacts {
            pinned: (0..side).map(id).collect(),
            negative: (side..2 * side).map(id).collect(),
            ..SplitRoleFacts::default()
        };
        assert!(SplitRelevance::component_relevant(&big, &keys, &told));
    }

    /// A flagged key the walk never saw counts; one seen only on an irrelevant component
    /// does not. The first is the D plan's fail-closed backstop.
    #[test]
    fn an_unseen_key_counts_and_an_irrelevant_one_does_not() {
        let k = ClassId::new(7);
        let mut keys: SplitKeyIndex<'_> = std::collections::HashMap::new();
        keys.insert(k, (SP_TEXT, Some(SplitKey::Plain)));
        let unseen = SplitRelevance {
            occurs: std::collections::HashMap::new(),
            unanchored: std::collections::HashSet::new(),
            relevant: std::collections::HashSet::new(),
        };
        assert!(unseen.counts(k, &keys));
        let irrelevant = SplitRelevance {
            occurs: std::iter::once((k, vec![0])).collect(),
            ..unseen
        };
        assert!(!irrelevant.counts(k, &keys));
        let relevant = SplitRelevance {
            relevant: std::iter::once(0).collect(),
            ..irrelevant
        };
        assert!(relevant.counts(k, &keys));
    }
}

/// #589 (Fable delta review of #639): the indexed scans against a reference all-pairs
/// scan, on seeded random value spaces, compared as flagged KEY sets (a file-level
/// differential cannot show a key the index skipped while another key kept the file
/// flagged).
#[cfg(test)]
mod split_scan_differential {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::data_axioms::OrdF64;
    use std::collections::{BTreeSet, HashSet};

    /// xorshift64*: deterministic, no dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
        fn int(&mut self, lo: i64, hi: i64) -> i64 {
            lo + i64::try_from(self.below(u64::try_from(hi - lo + 1).unwrap())).unwrap()
        }
        fn chance(&mut self, pct: u64) -> bool {
            self.below(100) < pct
        }
    }

    /// The scan #639 replaced: every candidate against every key.
    fn all_pairs(space: SplitSpace<'_, '_>, told: &ToldEdges) -> HashSet<ClassId> {
        let mut flagged = HashSet::new();
        for i in split_candidates(space, &mut flagged) {
            if (0..space.len()).any(|j| splits_against(space, told, i, j)) {
                flagged.insert(space[i].0);
            }
        }
        flagged
    }

    fn random_told(rng: &mut Rng, n: usize) -> ToldEdges {
        let mut told = HashSet::new();
        for i in 0..n {
            for j in 0..n {
                if i != j && rng.chance(15) {
                    told.insert((cid(i), cid(j)));
                }
            }
        }
        told
    }

    fn cid(i: usize) -> ClassId {
        ClassId::new(u32::try_from(i).unwrap())
    }

    fn overlap<T: Ord>(a: &Hull<T>, b: &Hull<T>) -> bool {
        let le = |lo: &Option<T>, hi: &Option<T>| match (lo, hi) {
            (Some(l), Some(h)) => l <= h,
            _ => true,
        };
        le(&a.0, &b.1) && le(&b.0, &a.1)
    }

    /// Index ⊆ all-pairs, and every key all-pairs flags but the index does not has only
    /// empty partners: the one documented corner (an empty partner is not indexed but is
    /// flagged itself). Since #641 the integer arm is exact, so a whole decimal past `i64`
    /// is no longer a second corner, and the check says so.
    fn check_ordered<T: Ord + Clone>(
        space: SplitSpace<'_, '_>,
        hull: fn(&SplitKey<'_>) -> Option<Hull<T>>,
        told: &ToldEdges,
        what: &str,
    ) {
        let reference = all_pairs(space, told);
        let mut indexed = HashSet::new();
        scan_ordered(space, hull, told, &mut indexed);
        assert!(
            indexed.is_subset(&reference),
            "{what}: the index flagged extra keys"
        );
        for (i, (k, a)) in space.iter().enumerate() {
            if reference.contains(k) && !indexed.contains(k) {
                let hi = hull(a).unwrap();
                for j in 0..space.len() {
                    if splits_against(space, told, i, j) {
                        let hj = hull(&space[j].1);
                        assert!(
                            hj.as_ref().is_none_or(|hj| !overlap(&hi, hj)),
                            "{what}: key {i} skipped with an overlapping partner {j}"
                        );
                        assert!(
                            space[j].1.is_empty(),
                            "{what}: key {i} skipped with a non-empty partner {j}"
                        );
                    }
                }
            }
        }
    }

    fn check_text(space: SplitSpace<'_, '_>, told: &ToldEdges, what: &str) {
        let reference = all_pairs(space, told);
        let mut indexed = HashSet::new();
        scan_text(space, told, &mut indexed);
        assert_eq!(indexed, reference, "{what}");
    }

    fn decimal(rng: &mut Rng) -> Decimal {
        let s = match rng.below(4) {
            0 => format!("{}", rng.int(-12, 12)),
            1 => format!("{}.5", rng.int(-12, 12)),
            2 => format!("{}00000000000000000000", rng.int(1, 3)),
            _ => format!("-{}00000000000000000000", rng.int(1, 3)),
        };
        parse_decimal(&s).unwrap()
    }

    fn bound<T>(rng: &mut Rng, v: T) -> Option<T> {
        (!rng.chance(10)).then_some(v)
    }

    #[test]
    fn the_numeric_index_misses_no_overlapping_pair() {
        let mut rng = Rng(0x589_639);
        for round in 0..3000 {
            let n = usize::try_from(rng.int(2, 10)).unwrap();
            let mut ints = Vec::new();
            let mut int_pts = Vec::new();
            let mut decs = Vec::new();
            let mut dec_pts = Vec::new();
            for _ in 0..n {
                match rng.below(4) {
                    0 => {
                        let lo = rng.int(-12, 12);
                        let hi = lo + rng.int(-2, 8);
                        let (min, max) = (bound(&mut rng, lo), bound(&mut rng, hi));
                        ints.push(IntSet::single(IntegerRange { min, max }));
                    }
                    1 => int_pts.push((0..rng.int(1, 3)).map(|_| rng.int(-12, 12)).collect()),
                    2 => {
                        let (a, b) = (decimal(&mut rng), decimal(&mut rng));
                        let (lo, hi) = if a <= b || rng.chance(10) {
                            (a, b)
                        } else {
                            (b, a)
                        };
                        decs.push(OrdRange {
                            min: bound(&mut rng, lo),
                            min_incl: rng.chance(50),
                            max: bound(&mut rng, hi),
                            max_incl: rng.chance(50),
                        });
                    }
                    _ => {
                        let set: BTreeSet<Decimal> =
                            (0..rng.int(1, 3)).map(|_| decimal(&mut rng)).collect();
                        dec_pts.push(set);
                    }
                }
            }
            let mut space: Vec<(ClassId, SplitKey<'_>)> = Vec::new();
            space.extend(
                ints.iter()
                    .enumerate()
                    .map(|(k, s)| (cid(k), SplitKey::Int(s))),
            );
            let base = space.len();
            space.extend(
                int_pts
                    .iter()
                    .enumerate()
                    .map(|(k, s)| (cid(base + k), SplitKey::IntPts(s))),
            );
            let base = space.len();
            space.extend(
                decs.iter()
                    .enumerate()
                    .map(|(k, r)| (cid(base + k), SplitKey::Dec(r))),
            );
            let base = space.len();
            space.extend(
                dec_pts
                    .iter()
                    .enumerate()
                    .map(|(k, s)| (cid(base + k), SplitKey::DecPts(s))),
            );
            let told = random_told(&mut rng, space.len());
            check_ordered(
                &space,
                numeric_hull,
                &told,
                &format!("numeric round {round}"),
            );
        }
    }

    #[test]
    fn the_float_index_misses_no_overlapping_pair() {
        let mut rng = Rng(0x589_640);
        let pool = [-2.0, -1.0, -0.0, 0.0, 0.5, 1.0, 1.000_000_1, 2.0, 3.5];
        let pick = |rng: &mut Rng| pool[usize::try_from(rng.below(pool.len() as u64)).unwrap()];
        for round in 0..3000 {
            let n = usize::try_from(rng.int(2, 10)).unwrap();
            let single = rng.chance(50);
            let mut ranges = Vec::new();
            let mut pts: Vec<BTreeSet<OrdF64>> = Vec::new();
            for _ in 0..n {
                if rng.chance(60) {
                    let (a, b) = (pick(&mut rng), pick(&mut rng));
                    let (lo, hi) = if a <= b || rng.chance(10) {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    ranges.push(FloatRange {
                        min: bound(&mut rng, lo),
                        min_incl: rng.chance(50),
                        max: bound(&mut rng, hi),
                        max_incl: rng.chance(50),
                    });
                } else {
                    pts.push(
                        (0..rng.int(1, 3))
                            .map(|_| OrdF64::new(pick(&mut rng)))
                            .collect(),
                    );
                }
            }
            let mut space: Vec<(ClassId, SplitKey<'_>)> = ranges
                .iter()
                .enumerate()
                .map(|(k, r)| (cid(k), SplitKey::Float(*r, single)))
                .collect();
            let base = space.len();
            space.extend(
                pts.iter()
                    .enumerate()
                    .map(|(k, s)| (cid(base + k), SplitKey::FloatPts(s))),
            );
            let told = random_told(&mut rng, space.len());
            check_ordered(&space, float_hull, &told, &format!("float round {round}"));
        }
    }

    #[test]
    fn the_text_index_misses_no_pair() {
        let mut rng = Rng(0x589_641);
        let words = ["a", "b", "c", "d"];
        for round in 0..3000 {
            let n = usize::try_from(rng.int(2, 10)).unwrap();
            let mut strs: Vec<StrSet> = Vec::new();
            let mut langs: Vec<LangSet> = Vec::new();
            let mut plain = 0usize;
            for _ in 0..n {
                match rng.below(6) {
                    0 => strs.push(StrSet::Top),
                    1 => langs.push(LangSet::Top),
                    2 => plain += 1,
                    3 => langs.push(LangSet::Set(
                        (0..rng.int(0, 2))
                            .map(|_| {
                                let w = words[usize::try_from(rng.below(4)).unwrap()];
                                (
                                    w.to_owned(),
                                    if rng.chance(50) { "en" } else { "fr" }.to_owned(),
                                )
                            })
                            .collect(),
                    )),
                    _ => strs.push(StrSet::Set(
                        (0..rng.int(0, 3))
                            .map(|_| words[usize::try_from(rng.below(4)).unwrap()].to_owned())
                            .collect(),
                    )),
                }
            }
            // The string space as the detector builds it (bare `langString` joins it), and
            // the language-tagged one.
            let mut text: Vec<(ClassId, SplitKey<'_>)> = strs
                .iter()
                .enumerate()
                .map(|(k, s)| (cid(k), SplitKey::Str(s)))
                .collect();
            let base = text.len();
            text.extend((0..plain).map(|k| (cid(base + k), SplitKey::Plain)));
            let base = text.len();
            text.extend(
                langs
                    .iter()
                    .filter(|s| matches!(s, LangSet::Top))
                    .enumerate()
                    .map(|(k, s)| (cid(base + k), SplitKey::Lang(s))),
            );
            let told = random_told(&mut rng, text.len());
            check_text(&text, &told, &format!("text round {round}"));
            let mut lang: Vec<(ClassId, SplitKey<'_>)> = langs
                .iter()
                .enumerate()
                .map(|(k, s)| (cid(k), SplitKey::Lang(s)))
                .collect();
            let base = lang.len();
            lang.extend((0..plain).map(|k| (cid(base + k), SplitKey::Plain)));
            let told = random_told(&mut rng, lang.len());
            check_text(&lang, &told, &format!("lang round {round}"));
        }
    }
}

#[cfg(test)]
mod capacity_fold {
    //! #645: the data-capacity fold at conversion. FP direction: a count folded to `⊥`
    //! that the range can meet. The end-to-end `HermiT` canaries are in the reasoner's
    //! `tests/data_capacity_fold.rs`; these pin what is folded, where, and with what.
    #![allow(clippy::unwrap_used)]

    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;

    fn conv(body: &str) -> InternalOntology {
        let src = format!(
            "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
             Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
             Ontology(<http://t/o>\n\
             Declaration(DataProperty(:d)) Declaration(DataProperty(:d1)) \
             Declaration(Class(:C)) Declaration(Class(:A))\n{body}\n)\n"
        );
        let (o, _): (horned_owl::ontology::set::SetOntology<RcStr>, _) = read(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .unwrap();
        convert_ontology(&o).unwrap()
    }

    fn folds(body: &str) -> usize {
        conv(body).capacity_folds.len()
    }

    const BOOL: &str = "DataPropertyRange(:d xsd:boolean)";
    const ONE_TWO: &str = r#"DataPropertyRange(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))"#;

    #[test]
    fn a_count_over_the_range_folds_to_bottom_with_its_premises() {
        let o = conv(&format!(
            "{BOOL} SubDataPropertyOf(:d1 :d) SubClassOf(:C DataMinCardinality(3 :d1))"
        ));
        assert_eq!(o.capacity_folds.len(), 1);
        let f = &o.capacity_folds[0];
        let Axiom::SubClassOf { sup, .. } = &f.folded else {
            panic!("{f:?}")
        };
        assert!(matches!(o.concepts.get(*sup), ConceptExpr::Bot), "{f:?}");
        assert!(o.axioms.contains(&f.folded) && !o.axioms.contains(&f.original));
        // The range on the super-property and the inclusion that carries it.
        assert_eq!(f.premises.len(), 2, "{f:?}");
        assert!(
            f.premises
                .iter()
                .any(|a| matches!(a, Axiom::ObjectPropertyRange { .. }))
        );
        assert!(
            f.premises
                .iter()
                .any(|a| matches!(a, Axiom::SubObjectPropertyOf { .. }))
        );
    }

    /// #900: the two bounds of `= 2 r.C` bring the premises of `C` once, not once each: the
    /// list would double with every nested exact cardinality.
    #[test]
    fn nested_exact_cardinalities_do_not_repeat_the_premises_of_a_fold() {
        let mut pool = ConceptPool::new();
        let r = Role::named(crate::ir::RoleId::new(0));
        let count = pool.atomic(ClassId::new(0));
        let depth = 12;
        let sup = (0..depth).fold(count, |c, _| {
            let (least, most) = (pool.min(2, r, c), pool.max(2, r, c));
            pool.and([least, most])
        });
        let sub = pool.atomic(ClassId::new(1));
        let folded = std::collections::HashMap::from([(count, (true, vec![7, 3]))]);
        let mut memo = CapacityMemo::new();
        let axiom = Axiom::SubClassOf { sub, sup };
        let (new, acc) = capacity_fold_axiom(&mut pool, &axiom, true, &folded, &mut memo);
        assert_ne!(new, axiom);
        assert_eq!(acc.premises, [3, 7]);
    }

    /// Negatives first: what the range allows is never folded to `⊥`.
    #[test]
    fn a_count_the_range_can_meet_is_not_folded() {
        for body in [
            format!("{BOOL} SubClassOf(:C DataMinCardinality(2 :d))"),
            format!("{BOOL} SubDataPropertyOf(:d1 :d) SubClassOf(:C DataMinCardinality(2 :d1))"),
            format!("{ONE_TWO} SubClassOf(:C DataExactCardinality(2 :d))"),
            // A sub-property's range never bounds the super-property.
            "DataPropertyRange(:d1 xsd:boolean) SubDataPropertyOf(:d1 :d) \
             SubClassOf(:C DataMinCardinality(3 :d))"
                .to_string(),
            // Unbounded or uncounted ranges.
            "DataPropertyRange(:d xsd:string) SubClassOf(:C DataMinCardinality(3 :d))".to_string(),
            r#"DataPropertyRange(:d DatatypeRestriction(xsd:decimal xsd:minInclusive "1"^^xsd:decimal xsd:maxInclusive "2"^^xsd:decimal)) SubClassOf(:C DataMinCardinality(3 :d))"#.to_string(),
            // The facet range [0, 0] holds both zeros.
            r#"DataPropertyRange(:d DatatypeRestriction(xsd:float xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive "0.0"^^xsd:float)) SubClassOf(:C DataMinCardinality(2 :d))"#.to_string(),
            // Qualified: the range and the filter share a value (`1` = `1.0`).
            format!(r#"{ONE_TWO} SubClassOf(:C DataMinCardinality(1 :d DataOneOf("1.0"^^xsd:decimal)))"#),
            // Qualified: the filter is wider than the range.
            format!(r#"{ONE_TWO} SubClassOf(:C DataMinCardinality(2 :d DataOneOf("1"^^xsd:integer "2"^^xsd:integer "3"^^xsd:integer)))"#),
        ] {
            assert_eq!(folds(&body), 0, "{body}");
        }
    }

    #[test]
    fn qualified_counts_use_what_the_range_admits() {
        for body in [
            // {1,2} ∩ {2,3} = {2}: two values cannot be met.
            format!(r#"{ONE_TWO} SubClassOf(:C DataMinCardinality(2 :d DataOneOf("2"^^xsd:integer "3"^^xsd:integer)))"#),
            // {1,2} ∩ {1.5} = ∅.
            format!(r#"{ONE_TWO} SubClassOf(:C DataMinCardinality(1 :d DataOneOf("1.5"^^xsd:decimal)))"#),
            // Disjoint value spaces.
            format!("{ONE_TWO} SubClassOf(:C DataMinCardinality(1 :d xsd:string))"),
            // An integer interval filter that misses the range.
            format!(r#"{ONE_TWO} SubClassOf(:C DataMinCardinality(1 :d DatatypeRestriction(xsd:integer xsd:minInclusive "3"^^xsd:integer)))"#),
            // No range: the filter's own count.
            r#"SubClassOf(:C DataMinCardinality(3 :d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))"#.to_string(),
        ] {
            assert_eq!(folds(&body), 1, "{body}");
        }
    }

    /// A positive `≤k` says nothing new but the tableau's pigeonhole reads it: kept. A
    /// negative one folds in place; one that occurs both ways adds its folded twin.
    #[test]
    fn an_at_most_folds_only_where_it_occurs_negatively() {
        assert_eq!(
            folds(&format!("{BOOL} SubClassOf(:C DataMaxCardinality(2 :d))")),
            0
        );
        assert_eq!(
            folds(&format!(
                "{BOOL} SubClassOf(owl:Thing DataMaxCardinality(2 :d))"
            )),
            0
        );
        let neg = format!("{BOOL} DisjointClasses(:C DataMaxCardinality(2 :d))");
        let o = conv(&neg);
        assert_eq!(o.capacity_folds.len(), 1);
        assert!(
            !o.axioms.contains(&o.capacity_folds[0].original),
            "replaced in place"
        );
        // A definition whose member does not collapse keeps its `≤k` (ore_ont_10109's
        // `C ≡ B ⊓ =1 d.{x}`): no fold, no twin.
        let def = r#"EquivalentClasses(:A ObjectIntersectionOf(:C DataExactCardinality(1 :d DataOneOf("x"))))"#;
        assert_eq!(folds(def), 0, "{def}");
        let both = format!("{BOOL} EquivalentClasses(:A DataMaxCardinality(2 :d))");
        let o = conv(&both);
        assert_eq!(o.capacity_folds.len(), 1);
        let f = &o.capacity_folds[0];
        assert!(
            o.axioms.contains(&f.original) && o.axioms.contains(&f.folded),
            "{f:?}"
        );
    }

    #[test]
    fn the_enumeration_cap_is_exact() {
        let vals = |n: usize| {
            (0..n)
                .map(|i| format!(r#""{i}"^^xsd:integer"#))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let r64 = format!("DataPropertyRange(:d DataOneOf({}))", vals(64));
        assert_eq!(
            folds(&format!("{r64} SubClassOf(:C DataMinCardinality(64 :d))")),
            0
        );
        assert_eq!(
            folds(&format!("{r64} SubClassOf(:C DataMinCardinality(65 :d))")),
            1
        );
        let r65 = format!("DataPropertyRange(:d DataOneOf({}))", vals(65));
        assert_eq!(
            folds(&format!("{r65} SubClassOf(:C DataMinCardinality(66 :d))")),
            0
        );
    }

    #[test]
    fn the_abox_count_folds() {
        let o = conv(&format!(
            "{BOOL} Declaration(NamedIndividual(:a)) ClassAssertion(DataMinCardinality(3 :d) :a)"
        ));
        assert_eq!(o.capacity_folds.len(), 1);
        let Axiom::ClassAssertion { class, .. } = &o.capacity_folds[0].folded else {
            panic!()
        };
        assert!(matches!(o.concepts.get(*class), ConceptExpr::Bot));
    }
}
