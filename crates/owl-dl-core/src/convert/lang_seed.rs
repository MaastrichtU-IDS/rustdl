//! `⊑` seeding between the `rdf:langString` keys: what [`seed_bucket`](super::seed_bucket)
//! emits, without testing every pair.
use super::{ClassId, InternalOntology, conversion_cut};
use crate::data_axioms::LangSet;
use crate::ontology::Axiom;
use std::collections::HashMap;

/// Emits exactly the axioms of `seed_bucket(out, keys, LangSet::subset)`, in its order: by
/// subkey, then by superkey, both by position in `keys`. So the ids of concepts first
/// interned here are the same too, and so is the number of deadline polls.
///
/// Only a key that holds every value of a finite set can contain it. So the superkeys of a
/// finite set are among the `Top` keys and the keys that hold one of its members, and the
/// member that the fewest keys hold is used. `LangSet::subset` then decides, as in the walk.
/// Almost every key is a single value that few others hold, which makes this near-linear; the
/// walk cost 0.8 × 10⁸ tests for the 8,976 values of `ore_ont_4049`.
pub(super) fn seed_lang_bucket(out: &mut InternalOntology, keys: &[(ClassId, LangSet)]) {
    let mut tops: Vec<usize> = Vec::new();
    let mut holders: HashMap<&(String, String), Vec<usize>> = HashMap::new();
    for (i, (_, set)) in keys.iter().enumerate() {
        match set {
            LangSet::Top => tops.push(i),
            LangSet::Set(values) => {
                for v in values {
                    holders.entry(v).or_default().push(i);
                }
            }
        }
    }
    for (i, (sub_cid, sub_set)) in keys.iter().enumerate() {
        if conversion_cut() {
            return;
        }
        let mut supers: Vec<usize> = match sub_set {
            LangSet::Top => tops.clone(),
            LangSet::Set(values) => {
                match values.iter().map(|v| &holders[v]).min_by_key(|h| h.len()) {
                    Some(rarest) => tops.iter().chain(rarest).copied().collect(),
                    // The empty set is in every key.
                    None => (0..keys.len()).collect(),
                }
            }
        };
        supers.sort_unstable();
        for j in supers {
            let (sup_cid, sup_set) = &keys[j];
            if i != j && sub_set.subset(sup_set) {
                let sub = out.concepts.atomic(*sub_cid);
                let sup = out.concepts.atomic(*sup_cid);
                out.axioms.push(Axiom::SubClassOf { sub, sup });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::convert::{ConvertCutState, seed_bucket};

    type Seeded = (Vec<Axiom>, Vec<String>);

    fn seeded(seed: impl Fn(&mut InternalOntology)) -> Seeded {
        let mut out = InternalOntology::new();
        seed(&mut out);
        let pool = out.concepts.iter_with_ids();
        let pool = pool.map(|(id, c)| format!("{id:?} {c:?}")).collect();
        (out.axioms, pool)
    }

    /// Random buckets with single values, larger and empty sets, equal sets and `Top` keys,
    /// against the walk over every pair; the same when the deadline cuts it.
    #[test]
    fn indexed_lang_seeding_emits_what_the_pairwise_walk_emits() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from((state >> 11) % n as u64).unwrap()
        };
        let mut emitted = 0;
        for round in 0..600 {
            let keys: Vec<(ClassId, LangSet)> = (0..below(25))
                .map(|i| {
                    let size = [0, 1, 1, 1, 2, 3, 5][below(7)];
                    let values = (0..size)
                        .map(|_| {
                            let tag = ["de", "en"][below(2)];
                            (format!("v{}", below(6)), tag.to_string())
                        })
                        .collect();
                    let set = if below(8) == 0 {
                        LangSet::Top
                    } else {
                        LangSet::Set(values)
                    };
                    // Ids that do not follow the positions.
                    (ClassId::new(u32::try_from(100 - i).unwrap()), set)
                })
                .collect();
            let polls = (round % 3 == 0).then(|| below(25));
            let run = |seed: &dyn Fn(&mut InternalOntology)| {
                let _cut = ConvertCutState::arm(None, polls);
                seeded(seed)
            };
            let expected = run(&|out| seed_bucket(out, &keys, LangSet::subset));
            let got = run(&|out| seed_lang_bucket(out, &keys));
            assert_eq!(got, expected, "{keys:?}");
            emitted += got.0.len();
        }
        assert!(emitted > 5000, "{emitted}");
    }
}
