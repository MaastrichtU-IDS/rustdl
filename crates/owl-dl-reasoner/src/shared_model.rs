//! `RUSTDL_SHARED_MODEL=1` (experimental, **default OFF**): `classify` asks
//! [`owl_dl_verify::shared_model`] for checked finite models of the ontology and refutes
//! class pairs with them, instead of building a wedge model per class.
//!
//! # Why a refuted pair is a non-subsumption
//!
//! Let `O` be the input ontology, `ABox` and rules included, and `O'` its conversion, on
//! which `classify` works. The checker reads the axioms of `O`, not of `O'`. A certificate
//! rests on interpretations with a non-empty domain that satisfy every axiom of `O`
//! (`owl_dl_verify::shared_model::checker` states and proves this). For a certified class
//! `C` and every class `D` outside its label set, one of them, `M`, has an `x ∈ C \ D`.
//!
//! 1. *`C ⊑ D` does not follow from `O`, and `C` is satisfiable in `O`*: `M` is a model of
//!    `O` with `x ∈ C`, `x ∉ D`.
//! 2. *Nor from `O'`.* Conversion drops or weakens an axiom, adds what follows, or defines a
//!    fresh name. So `M`, extended to the fresh names, satisfies `O'`. The same holds for
//!    what `classify` makes of `O'` on the way: the tiers of `complex_disjoint`, equalities
//!    added by `derive_nominal_same`, a conversion cut at the deadline (a subset of the
//!    axioms).
//! 3. *Hence it contradicts nothing `classify` may report.* A reported subsumption, empty
//!    class or inconsistency is a consequence of `O'`. By 2 none of them is about a refuted
//!    pair or empties a certified class. This is where a certificate is stronger than a wedge
//!    `Sat`, which is trusted: a refuted pair needs no verification.
//!
//! *Individuals.* `M` interprets every individual of `O` and satisfies all assertions, so 1
//! covers subsumptions that hold only because of the `ABox`. *Inconsistent ontologies* have
//! no model, so nothing is certified for them; `classify` goes on as without the flag.
//! *Operand lists* are sets on both sides (#538). *Rules* are read as DL-safe by the checker;
//! `classify` drops them, which 2 allows.
//!
//! The converse is not claimed. A pair that is not refuted is *open* and goes to the same
//! per-pair test as a wedge label; a class that is not certified gets its wedge search. The
//! construction's clash candidates are leads: the wedge or the tableau first tries to prove
//! them unsatisfiable from the axioms that the construction used on the way to the clash
//! ([`unsatisfiable_by`]). What follows from these axioms follows from `O'`, so a proof is
//! final. A candidate without one is searched before the other classes, so that a deadline
//! does not cut it, and is otherwise treated like any class.
//!
//! `completeness_guaranteed` is not raised, also when no pair is open.
//!
//! # Safeguards against a defect
//!
//! A certified fact that contradicts the saturation closure refuses the whole certificate
//! ([`SharedModel::read`]), and so does a reported class that the checker does not know.

use std::cell::OnceCell;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::ClassId;
use owl_dl_core::ontology::InternalOntology;
use owl_dl_saturation::Subsumers;
use owl_dl_verify::shared_model::checker::{Checker, Refusal};
use owl_dl_verify::shared_model::{Limits, Report, run_on};

use crate::{LabelOracle, LabelOrigin, PreparedOntology};

/// `RUSTDL_SHARED_MODEL=1`: refute class pairs with a checked model shared by all classes.
/// Experimental, **default OFF**. It does not affect `completeness_guaranteed`.
#[must_use]
pub fn shared_model_enabled() -> bool {
    std::env::var_os("RUSTDL_SHARED_MODEL").is_some_and(|v| v == "1")
}

/// The model pays only when it replaces enough searches: at most this many axioms per class
/// that would need one. It costs 15 to 45 µs per axiom, so at most about 2 ms per search at
/// this bound, where an easy search takes about 0.2 ms and a hard one up to seconds. Of 83
/// ORE ontologies that the checker supports, all that gained had at most 15 axioms per
/// search, and those above 50 lost up to 2.9 CPU-s.
const MAX_AXIOMS_PER_SEARCH: usize = 50;

/// What `RUSTDL_SHARED_MODEL=1` did in one classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SharedModelStats {
    /// Classes with an element in a checked model: satisfiable, and most of their pairs
    /// refuted.
    pub certified: usize,
    /// Pairs of a certified class and a possible superclass that the models do not refute
    /// and the saturation closure does not prove.
    pub open_pairs: usize,
    /// Classes with a clash in the construction that the wedge or the tableau proves
    /// unsatisfiable from the axioms used on the way to it.
    pub proved_empty: usize,
    /// The others of these: searched first.
    pub clash_candidates: usize,
    /// Why nothing was certified: what the checker does not support, which bound or deadline
    /// stopped the construction, or why it was not tried.
    pub not_used: Option<String>,
    /// Wall time of the construction, the checks and the proofs.
    pub wall_ms: u64,
}

/// The source ontology, and the certificate once it is made. `classify` can run twice on one
/// source (`complex_disjoint`); the certificate serves both.
pub(crate) struct Source<'a> {
    read: Box<dyn Fn() -> Result<Checker, Refusal> + 'a>,
    made: OnceCell<SharedModel>,
}

impl<'a> Source<'a> {
    /// `None` with the flag off.
    pub(crate) fn new<A: ForIRI>(source: &'a SetOntology<A>) -> Option<Self> {
        shared_model_enabled().then(|| Self {
            read: Box::new(|| Checker::new(source)),
            made: OnceCell::new(),
        })
    }

    /// The certificate for a run in which `searches` classes would need a search of their
    /// own. The first call makes it, within half of the time left until `deadline`.
    pub(crate) fn model(
        &self,
        internal: &InternalOntology,
        closure: &Subsumers,
        searches: usize,
        deadline: Option<Instant>,
    ) -> &SharedModel {
        self.made.get_or_init(|| {
            if internal.axioms.len() > searches.saturating_mul(MAX_AXIOMS_PER_SEARCH) {
                return SharedModel::unused("too few classes need a search");
            }
            let started = Instant::now();
            let limits = Limits {
                deadline: deadline.map(|d| started + d.saturating_duration_since(started) / 2),
                ..Limits::default()
            };
            let made = (self.read)()
                .map_err(|refusal| format!("refused: {refusal}"))
                .and_then(|checker| {
                    run_on(checker, internal, closure, &limits).map_err(|e| e.to_string())
                });
            let mut out = match made {
                Ok(report) => {
                    SharedModel::read(&report, internal).prove(&report, internal, limits.deadline)
                }
                Err(why) => SharedModel::unused(&why),
            };
            out.stats.wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            out
        })
    }

    /// What to report: the certificate's numbers, or that `classify` never asked for one.
    pub(crate) fn stats(&self) -> SharedModelStats {
        self.made.get().map_or_else(
            || SharedModel::unused("no class needed a search").stats,
            |made| made.stats.clone(),
        )
    }
}

/// Longest search for one class in [`unsatisfiable_by`], for each engine.
const PROOF_BUDGET: Duration = Duration::from_secs(5);

/// The axioms at `positions` (sorted) of `internal` by themselves, ready for a search.
fn part(
    internal: &InternalOntology,
    positions: &[u32],
    deadline: Option<Instant>,
) -> Option<PreparedOntology> {
    let all = std::iter::zip(0u32.., &internal.axioms);
    let used = all.filter(|(i, _)| positions.binary_search(i).is_ok());
    let part = InternalOntology {
        axioms: used.map(|(_, axiom)| axiom.clone()).collect(),
        ..internal.clone()
    };
    let prepared = PreparedOntology::from_internal_with_deadline(part, deadline, None);
    prepared.ok().flatten()
}

/// Which of the classes in `clashes` the wedge or the tableau proves unsatisfiable from the
/// axioms given with them (sorted positions in `internal.axioms`) alone. What follows from
/// some of the axioms follows from all of them, so each class returned is unsatisfiable in
/// `internal`. Nothing is said about the others: a model of some of the axioms need not be
/// one of the rest.
///
/// The wedge first tries every class with the axioms of all; the classes that are left are
/// tried with their own.
#[must_use]
pub fn unsatisfiable_by(
    internal: &InternalOntology,
    clashes: &[(ClassId, &[u32])],
    deadline: Option<Instant>,
) -> Vec<ClassId> {
    let stop = || {
        let latest = Instant::now() + PROOF_BUDGET;
        deadline.map_or(latest, |d| d.min(latest))
    };
    let wedge = |prepared: &PreparedOntology, c| {
        let labels = prepared.classify_labels(c, Some(stop()));
        matches!(labels, LabelOracle::Unsat { .. })
    };
    let mut union: Vec<u32> = clashes.iter().flat_map(|z| z.1).copied().collect();
    union.sort_unstable();
    union.dedup();
    let together = part(internal, &union, deadline);
    let empty = |&&(c, axioms): &&(ClassId, &[u32])| {
        together.as_ref().is_some_and(|all| wedge(all, c))
            || part(internal, axioms, deadline).is_some_and(|own| {
                let search = |own: &PreparedOntology| {
                    own.decide_classify_with_deadline(stop(), |pool| pool.atomic(c))
                };
                wedge(&own, c) || matches!(search(&own), Ok(Some(false)))
            })
    };
    clashes.iter().filter(empty).map(|z| z.0).collect()
}

/// The clash candidates of a report with the axioms behind each.
#[must_use]
pub fn clashes<'a>(report: &'a Report, internal: &InternalOntology) -> Vec<(ClassId, &'a [u32])> {
    let class = |i: u32| internal.vocabulary.class_id(&report.classes[i as usize]);
    let all = report.clash_axioms.iter();
    all.filter_map(|(&i, axioms)| Some((class(i)?, &axioms[..])))
        .collect()
}

/// What the certificate says, by class id.
#[derive(Default)]
pub(crate) struct SharedModel {
    /// Per certified class, the superclasses that are not refuted, itself included.
    labels: BTreeMap<ClassId, HashSet<ClassId>>,
    /// Classes that an engine proves unsatisfiable from the axioms behind a clash.
    empty: HashSet<ClassId>,
    /// Classes to search first.
    pub(crate) clashing: Vec<ClassId>,
    pub(crate) stats: SharedModelStats,
}

impl SharedModel {
    fn unused(why: &str) -> Self {
        Self {
            stats: SharedModelStats {
                not_used: Some(why.to_owned()),
                ..SharedModelStats::default()
            },
            ..Self::default()
        }
    }

    fn read(report: &Report, internal: &InternalOntology) -> Self {
        if !report.contradictions.is_empty() {
            return Self::unused("the certificate contradicts the saturation closure");
        }
        // An absent label is read as refuted, so every class that `classify` reports has to
        // be one the checker knows.
        let known: HashSet<&str> = report.classes.iter().map(String::as_str).collect();
        if internal
            .vocabulary
            .classes()
            .any(|(_, iri)| !known.contains(iri))
        {
            return Self::unused("a class the checker does not know");
        }
        let id = |i: u32| internal.vocabulary.class_id(&report.classes[i as usize]);
        let mut out = Self::default();
        for i in 0..u32::try_from(report.classes.len()).expect("class count fits in u32") {
            if let (Some(c), Some(supers)) = (id(i), report.certificate.supers(i)) {
                let labels = supers.iter().filter_map(|&d| id(d)).collect();
                out.labels.insert(c, labels);
                out.stats.open_pairs += report.open.get(&i).map_or(0, Vec::len);
            }
        }
        out.clashing = report.clashing.iter().filter_map(|&i| id(i)).collect();
        out.stats.certified = out.labels.len();
        out.stats.clash_candidates = out.clashing.len();
        if out.labels.is_empty() {
            out.stats.not_used = Some("no class has an element in a checked model".to_owned());
        }
        out
    }

    /// Prove clash candidates unsatisfiable from the axioms that the construction used on the
    /// way to the clash.
    fn prove(
        mut self,
        report: &Report,
        internal: &InternalOntology,
        deadline: Option<Instant>,
    ) -> Self {
        if !self.clashing.is_empty() {
            let empty = unsatisfiable_by(internal, &clashes(report, internal), deadline);
            self.empty = empty.into_iter().collect();
            self.clashing.retain(|c| !self.empty.contains(c));
            self.stats.clash_candidates = self.clashing.len();
            self.stats.proved_empty = self.empty.len();
        }
        self
    }

    /// The label set of a certified class: an absent class is refuted, a present one is open
    /// or in the closure.
    pub(crate) fn oracle(&self, c: ClassId) -> Option<LabelOracle> {
        if self.empty.contains(&c) {
            // What requires `c` may be left to do, as after a wedge `Unsat` of that kind.
            return Some(LabelOracle::Unsat {
                guard_refused: true,
            });
        }
        Some(LabelOracle::Sat {
            labels: self.labels.get(&c)?.clone(),
            derived_sups: Vec::new(),
            abox_blind: false,
            block_flagged: false,
            origin: LabelOrigin::SharedModel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::model::RcStr;
    use owl_dl_core::convert::convert_ontology;

    fn report(body: &str) -> (Report, InternalOntology) {
        let text = format!(
            "Prefix(:=<urn:t#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
             Ontology(<urn:t>\n{body}\n)"
        );
        let mut reader = std::io::Cursor::new(text);
        let (onto, _): (SetOntology<RcStr>, _) =
            horned_owl::io::ofn::reader::read(&mut reader, ParserConfiguration::default())
                .expect("the fixture parses");
        let internal = convert_ontology(&onto).expect("converts");
        let closure = owl_dl_saturation::saturate(&internal);
        let checker = Checker::new(&onto).expect("supported");
        let made = run_on(checker, &internal, &closure, &Limits::default());
        (made.expect("a model"), internal)
    }

    const BODY: &str = "SubClassOf(:A :B) SubClassOf(:B ObjectUnionOf(:C :D)) SubClassOf(:B :G)
                        SubClassOf(ObjectIntersectionOf(:C :G) :E)
                        SubClassOf(ObjectIntersectionOf(:D :G) :E)";

    #[test]
    fn labels_are_the_superclasses_left() {
        let (report, internal) = report(BODY);
        let model = SharedModel::read(&report, &internal);
        assert_eq!(model.stats.not_used, None);
        assert_eq!(model.stats.certified, 6);
        // `A ⊑ E` and `B ⊑ E`: no saturation rule, no countermodel.
        assert_eq!(model.stats.open_pairs, 2);
        let id = |c: &str| {
            internal
                .vocabulary
                .class_id(&format!("urn:t#{c}"))
                .expect("known")
        };
        let Some(LabelOracle::Sat { labels, origin, .. }) = model.oracle(id("A")) else {
            panic!("A is certified");
        };
        assert_eq!(labels, HashSet::from(["A", "B", "E", "G"].map(id)));
        assert!(origin.is_proved() && origin == LabelOrigin::SharedModel);
    }

    /// A clash in the construction decides nothing.
    #[test]
    fn a_clash_candidate_has_no_labels_and_no_verdict() {
        let (report, internal) = report(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :C)
             SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C))",
        );
        let model = SharedModel::read(&report, &internal);
        let a = internal.vocabulary.class_id("urn:t#A").expect("known");
        assert_eq!(model.clashing, [a]);
        assert!(model.oracle(a).is_none());
    }

    /// Only an engine's proof counts, and only from the axioms given to it.
    #[test]
    fn a_clash_candidate_is_empty_once_proved_from_the_axioms_behind_it() {
        let (report, internal) = report(
            "SubClassOf(:X :Y) SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :C)
             SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C)) SubClassOf(:Y :Z)",
        );
        let id = |c: &str| {
            internal
                .vocabulary
                .class_id(&format!("urn:t#{c}"))
                .expect("known")
        };
        let (a, b) = (id("A"), id("B"));
        let all = clashes(&report, &internal);
        let &[(class, axioms)] = &all[..] else {
            panic!("one clash");
        };
        assert_eq!(
            (class, axioms.len()),
            (a, 3),
            "{axioms:?} of {:?}",
            internal.axioms
        );
        let prove = |axioms: &[u32]| unsatisfiable_by(&internal, &[(a, axioms), (b, axioms)], None);
        assert_eq!(prove(axioms), [a]);
        for left_out in axioms {
            let rest: Vec<u32> = axioms.iter().copied().filter(|i| i != left_out).collect();
            assert_eq!(prove(&rest), []);
        }
        // The other class's axioms count too.
        let halves = [(a, &axioms[..1]), (b, &axioms[1..])];
        assert_eq!(unsatisfiable_by(&internal, &halves, None), [a]);
        let proved = SharedModel::read(&report, &internal).prove(&report, &internal, None);
        assert!(proved.clashing.is_empty() && proved.stats.proved_empty == 1);
        assert!(matches!(proved.oracle(a), Some(LabelOracle::Unsat { .. })));
        assert!(matches!(proved.oracle(b), Some(LabelOracle::Sat { .. })));
        let mut less = report.clone();
        for axioms in less.clash_axioms.values_mut() {
            axioms.pop();
        }
        let open = SharedModel::read(&less, &internal).prove(&less, &internal, None);
        assert_eq!((&open.clashing[..], open.stats.proved_empty), (&[a][..], 0));
        assert!(open.oracle(a).is_none());
    }

    #[test]
    fn the_axioms_behind_a_clash_suffice_for_a_proof() {
        for (body, used) in [
            // At a successor that a functional role merges, and told upwards.
            (
                "SubClassOf(:A ObjectSomeValuesFrom(:f :B)) SubClassOf(:A ObjectSomeValuesFrom(:g :C))
                 SubObjectPropertyOf(:f :h) SubObjectPropertyOf(:g :h) FunctionalObjectProperty(:h)
                 SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:h) :D)) DisjointClasses(:D :E)
                 SubClassOf(:C ObjectAllValuesFrom(ObjectInverseOf(:g) :E))",
                8,
            ),
            // The other way round: the child's successor is its creator.
            (
                "SubClassOf(:A ObjectSomeValuesFrom(:f :B)) DisjointClasses(:A :C)
                 InverseFunctionalObjectProperty(:f)
                 SubClassOf(:B ObjectSomeValuesFrom(ObjectInverseOf(:f) :C))",
                4,
            ),
            // Along a transitive role and a chain, and told downwards.
            (
                "SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubClassOf(:B ObjectSomeValuesFrom(:p :C))
                 TransitiveObjectProperty(:p) SubObjectPropertyOf(ObjectPropertyChain(:p :q) :q)
                 SubClassOf(:C ObjectSomeValuesFrom(:q :D))
                 DisjointClasses(:A ObjectSomeValuesFrom(:q :D))",
                6,
            ),
            (
                "SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubClassOf(:B ObjectSomeValuesFrom(:p :C))
                 TransitiveObjectProperty(:p) SubClassOf(:A :T)
                 SubClassOf(:T ObjectAllValuesFrom(:p :N)) DisjointClasses(:N :C)",
                6,
            ),
        ] {
            let rest = "SubClassOf(:B :X) SubClassOf(:X ObjectSomeValuesFrom(:s :Y))
                        SubClassOf(:A ObjectSomeValuesFrom(:s :Y)) SubClassOf(:X :Z)";
            let (report, internal) = report(&format!("{body} {rest}"));
            let a = internal.vocabulary.class_id("urn:t#A").expect("known");
            assert_eq!(report.closure_unsatisfiable, [], "{body}");
            let all = clashes(&report, &internal);
            assert_eq!((all.len(), all[0].1.len()), (1, used), "{body}");
            assert_eq!(unsatisfiable_by(&internal, &all, None), [a]);
        }
    }

    #[test]
    fn every_clash_has_its_own_axioms() {
        let one = |i: u32| {
            format!(
                "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :B{i})) DisjointClasses(:A{i} :C{i})
                 SubClassOf(:B{i} ObjectAllValuesFrom(ObjectInverseOf(:r) :C{i}))"
            )
        };
        let (report, internal) = report(&(one(1) + &one(2)));
        let all = clashes(&report, &internal);
        let sizes: Vec<usize> = all.iter().map(|z| z.1.len()).collect();
        assert_eq!(sizes, [3, 3]);
        assert!(all[0].1.iter().all(|i| !all[1].1.contains(i)));
        for clash in all {
            assert_eq!(unsatisfiable_by(&internal, &[clash], None), [clash.0]);
        }
    }

    #[test]
    fn a_certificate_against_the_closure_is_not_used() {
        let (mut report, internal) = report(BODY);
        report.contradictions.push((0, 1));
        let model = SharedModel::read(&report, &internal);
        assert_eq!(model.stats.certified, 0);
        assert!(model.labels.is_empty() && model.stats.not_used.is_some());
    }

    #[test]
    fn a_class_the_checker_does_not_know_refuses_the_certificate() {
        // An absent label would be read as a refuted pair.
        let (report, _) = report(BODY);
        let (_, larger) = self::report(&format!("{BODY} SubClassOf(:A :New)"));
        let model = SharedModel::read(&report, &larger);
        assert_eq!(model.stats.certified, 0);
        assert!(model.labels.is_empty() && model.stats.not_used.is_some());
    }
}
