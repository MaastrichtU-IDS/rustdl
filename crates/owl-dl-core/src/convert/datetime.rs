//! #768: exact fractional and zoned dateTime points and restrictions (OWL 2 §4.7).
//! Keep the existing whole-second local keys for the counting solver. A single
//! total order cannot encode both the partial order and OWL value identity.

use super::{
    ClassId, DKEY_IRI_PREFIX, DataRange, DateTimeKey, ForIRI, InternalOntology, Literal, OrdRange,
    ord_dkey_iri, parse_ord_dkey_iri,
};
use crate::data_axioms::{XSD_DATETIME, datetime_parts, datetime_seconds};
use horned_owl::vocab::Facet;

// Normalized digits sort exactly as fractions, including for negative epoch seconds.
type Instant = (i128, String);
const TAG: &str = "dtx:";
const HORIZON: i128 = 14 * 3600;

fn instant(l: &Literal<impl ForIRI>) -> Option<(Instant, Option<i16>)> {
    let Literal::Datatype {
        literal,
        datatype_iri,
    } = l
    else {
        return None;
    };
    if datatype_iri.as_ref() != XSD_DATETIME {
        return None;
    }
    let (date, fraction, zone) = datetime_parts(literal)?;
    let seconds = datetime_seconds(&date)? - 60 * i128::from(zone.unwrap_or(0));
    Some(((seconds, fraction.to_owned()), zone))
}

pub(super) struct Key {
    local: OrdRange<Instant>,
    utc: OrdRange<Instant>,
    // Only zoned literal points constrain the offset. Facets compare instants.
    offset: Option<i16>,
}

fn empty() -> OrdRange<Instant> {
    let mut r = OrdRange::point((0, String::new()));
    r.min_incl = false;
    r
}

pub(super) fn point(l: &Literal<impl ForIRI>) -> Option<String> {
    let (t, offset) = instant(l)?;
    let (local, utc) = if offset.is_some() {
        (empty(), OrdRange::point(t))
    } else {
        (OrdRange::point(t), empty())
    };
    Some(Key { local, utc, offset }.iri())
}

pub(super) fn restriction(dr: &DataRange<impl ForIRI>) -> Option<Key> {
    let DataRange::DatatypeRestriction(dt, facets) = dr else {
        return None;
    };
    if dt.0.as_ref() != XSD_DATETIME {
        return None;
    }
    let mut key = Key::unbounded();
    for fr in facets {
        let (t, zone) = instant(&fr.l)?;
        let (min, incl) = match fr.f {
            Facet::MinInclusive => (true, true),
            Facet::MinExclusive => (true, false),
            Facet::MaxInclusive => (false, true),
            Facet::MaxExclusive => (false, false),
            _ => return None,
        };
        key.bound(t, zone.is_some(), min, incl);
    }
    Some(key)
}

impl Key {
    fn unbounded() -> Self {
        Self {
            local: OrdRange::unbounded(),
            utc: OrdRange::unbounded(),
            offset: None,
        }
    }

    // Across timezone presence the bound must hold for every possible offset,
    // strictly even at ±14 hours (incomparable values are never equal).
    fn bound(&mut self, t: Instant, zoned: bool, min: bool, incl: bool) {
        let (same, other) = if zoned {
            (&mut self.utc, &mut self.local)
        } else {
            (&mut self.local, &mut self.utc)
        };
        let mut shifted = t.clone();
        if min {
            same.tighten_min(t, incl);
            shifted.0 += HORIZON;
            other.tighten_min(shifted, false);
        } else {
            same.tighten_max(t, incl);
            shifted.0 -= HORIZON;
            other.tighten_max(shifted, false);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.utc.is_empty() && self.local.is_empty()
    }

    fn subset(&self, b: &Self) -> bool {
        (self.local.is_empty() || self.local.subset(&b.local))
            && (self.utc.is_empty()
                || (self.utc.subset(&b.utc) && (b.offset.is_none() || self.offset == b.offset)))
    }

    fn disjoint(&self, b: &Self) -> bool {
        (self.local.is_empty() || b.local.is_empty() || self.local.disjoint(&b.local))
            && (self.utc.is_empty()
                || b.utc.is_empty()
                || self.utc.disjoint(&b.utc)
                || matches!((self.offset, b.offset), (Some(x), Some(y)) if x != y))
    }

    pub(super) fn iri(&self) -> String {
        let encode = |t: &Instant| format!("{}.{}", t.0, t.1);
        let local = ord_dkey_iri(TAG, &self.local, encode);
        let utc = ord_dkey_iri(TAG, &self.utc, encode);
        let zone = self
            .offset
            .map_or_else(|| "*".to_string(), |v| v.to_string());
        format!("{local}~{utc}~{zone}")
    }

    fn decode(iri: &str) -> Option<Self> {
        let (local, rest) = iri.split_once('~')?;
        let (utc, zone) = rest.split_once('~')?;
        let decode = |s: &str| {
            let (sec, frac) = s.split_once('.')?;
            Some((sec.parse().ok()?, frac.to_owned()))
        };
        Some(Self {
            local: parse_ord_dkey_iri(local, TAG, decode)?,
            utc: parse_ord_dkey_iri(utc, TAG, decode)?,
            offset: if zone == "*" {
                None
            } else {
                Some(zone.parse().ok()?)
            },
        })
    }
}

/// Compare the additional keys with existing local intervals and dateTimeStamp.
/// Keep the original pairs on their existing seeding path.
pub(super) fn seed(
    out: &mut InternalOntology,
    local: &[(ClassId, OrdRange<DateTimeKey>)],
    enumerations: &super::OneofBucket<DateTimeKey>,
    stamp: Option<ClassId>,
    comp: Option<&super::DkeyComponents>,
) -> (Vec<ClassId>, Vec<ClassId>) {
    let extended: Vec<_> = out
        .vocabulary
        .classes()
        .filter_map(|(id, iri)| {
            iri.strip_prefix(DKEY_IRI_PREFIX)?.strip_prefix(TAG)?;
            Some((id, Key::decode(iri)?))
        })
        .collect();
    if extended.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let mut existing = Vec::new();
    for (id, r) in local {
        let mut key = Key::unbounded();
        if let Some(t) = r.min.and_then(|t| datetime_seconds(&t)) {
            key.bound((t, String::new()), false, true, r.min_incl);
        }
        if let Some(t) = r.max.and_then(|t| datetime_seconds(&t)) {
            key.bound((t, String::new()), false, false, r.max_incl);
        }
        existing.push((*id, key));
    }
    if let Some(id) = stamp {
        existing.push((
            id,
            Key {
                local: empty(),
                ..Key::unbounded()
            },
        ));
    }
    // Distinct zoned literal keys cannot contain each other. Avoid an all-pairs
    // subset scan over timestamp-heavy assertion data.
    for (sup_id, sup_key) in extended.iter().filter(|(_, key)| key.offset.is_none()) {
        if super::conversion_cut() {
            break;
        }
        for (sub_id, sub_key) in &extended {
            if sub_id != sup_id && sub_key.subset(sup_key) {
                let sub = out.concepts.atomic(*sub_id);
                let sup = out.concepts.atomic(*sup_id);
                out.axioms.push(super::Axiom::SubClassOf { sub, sup });
            }
        }
    }
    super::seed_disjoint_bucket(out, &extended, Key::disjoint, comp);
    super::seed_pair_disjoint(out, &extended, &existing, Key::disjoint, comp);
    for (a, x) in &extended {
        if super::conversion_cut() {
            break;
        }
        for (b, y) in &existing {
            for (sub, sup, l, r) in [(*a, *b, x, y), (*b, *a, y, x)] {
                if l.subset(r) {
                    let sub = out.concepts.atomic(sub);
                    let sup = out.concepts.atomic(sup);
                    out.axioms.push(super::Axiom::SubClassOf { sub, sup });
                }
            }
        }
    }
    // dto: members are local whole seconds. A zoned point has no local
    // projection, even when its instant matches the written wall time.
    let contains = |key: &Key, t: &DateTimeKey| {
        datetime_seconds(t).is_some_and(|s| key.local.contains(&(s, String::new())))
    };
    super::seed_range_oneof_disjoint(out, &extended, enumerations, contains, comp);
    super::seed_range_oneof_subsumptions(out, &extended, enumerations, contains, |_, _| None);
    let ranges = extended
        .iter()
        .filter_map(|(id, k)| {
            let local_point =
                k.utc.is_empty() && k.local.min.is_some() && k.local.min == k.local.max;
            (k.offset.is_none() && !local_point).then_some(*id)
        })
        .collect();
    (extended.into_iter().map(|(id, _)| id).collect(), ranges)
}

/// Two interval projections need not have a common witness even when every
/// pair intersects. Include the stamp filter and old ranges in the same
/// role component. A point pins the witness and cannot itself need a split.
pub(super) fn flag_combinations(
    out: &mut InternalOntology,
    roles: &super::SplitRelevance,
    buckets: &super::SplitBuckets<'_>,
    extended: &[ClassId],
    stamp: Option<ClassId>,
    flagged: &mut std::collections::HashSet<ClassId>,
) {
    let mut ids = extended.to_vec();
    ids.extend(
        buckets
            .dt
            .iter()
            .filter_map(|(id, r)| (r.min != r.max).then_some(*id)),
    );
    ids.extend(
        buckets
            .dt_oneof
            .iter()
            .filter_map(|(id, s)| (s.len() > 1).then_some(*id)),
    );
    if ids.len() < 2 {
        return;
    }
    ids.extend(stamp);
    let mut groups = std::collections::HashMap::<usize, Vec<ClassId>>::new();
    let mut unknown = Vec::new();
    for id in ids {
        if let Some(cs) = roles.occurs.get(&id)
            && !roles.unanchored.contains(&id)
        {
            for c in cs {
                groups.entry(*c).or_default().push(id);
            }
        } else {
            unknown.push(id);
        }
    }
    let new: std::collections::HashSet<_> = extended.iter().copied().collect();
    let mut mixed = false;
    let mut stamped = false;
    // Unanchored keys may meet every component, including each other.
    for group in groups
        .values()
        .map(Vec::as_slice)
        .chain(std::iter::once(&[][..]))
    {
        let keys = group.iter().chain(&unknown);
        if !keys.clone().any(|id| new.contains(id)) {
            continue;
        }
        let has_stamp = stamp.is_some_and(|s| keys.clone().any(|id| *id == s));
        let ranges = group.len() + unknown.len() - usize::from(has_stamp);
        if ranges >= 2 {
            flagged.extend(keys.copied().filter(|id| Some(*id) != stamp));
            stamped |= has_stamp;
            mixed |= ranges >= 3;
        }
    }
    if stamped {
        out.dropped
            .record(super::DTS_RANGE_COMBINATION_LABEL.to_string());
    }
    if mixed {
        out.dropped.record(
            "xsd:dateTime: approximated (combinations of fractional or zoned ranges)".to_string(),
        );
    }
}
