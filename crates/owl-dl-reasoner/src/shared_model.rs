//! `RUSTDL_SHARED_MODEL` (**default ON**, `=0` turns it off): `classify` asks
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
//! *`RUSTDL_UNREAD_ROLES=1`.* `O` is then the ontology without the axioms that nothing reads
//! (`src/unread.rs`). Outside the EL fragment its result is used only if the models have a member
//! of each class that these axioms ask for, and then it has the consequences of the whole one.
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
//! With `RUSTDL_SAT_INVERSE` (also default ON) the saturation proves more of the subsumptions
//! that no model can refute, so fewer pairs stay open (on `ore_ont_1066` none instead of 66). The two flags are
//! independent: neither turns the other on.
//!
//! # Safeguards against a defect
//!
//! A certified fact that contradicts the saturation closure refuses the whole certificate
//! ([`SharedModel::read`]), and so does a reported class that the checker does not know.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::ClassId;
use owl_dl_core::ir::{ConceptExpr, ConceptId, IndividualId, Role, RoleId};
use owl_dl_core::ontology::{Axiom, InternalOntology, SubRolePath};
use owl_dl_saturation::Subsumers;
use owl_dl_verify::shared_model::checker::{CheckFailure, Checker, Refusal};
use owl_dl_verify::shared_model::{Attempt, GaveUp, Limits, Report, run_on};

use crate::{LabelOracle, LabelOrigin, PreparedOntology};

/// `RUSTDL_SHARED_MODEL`: refute class pairs with a checked model shared by all classes.
/// **Default ON**; `=0` turns it off. It does not affect `completeness_guaranteed`.
#[must_use]
pub fn shared_model_enabled() -> bool {
    std::env::var_os("RUSTDL_SHARED_MODEL").is_none_or(|v| v != "0")
}

/// Longest construction where the run has no limit of its own that ends it earlier: 6 ms for
/// each class that would need a search, and at least two minutes. `RUSTDL_SHARED_MODEL_MAX_MS` sets
/// another time in milliseconds, `0` none.
///
/// It is for building and checking models, also for [`Checker::new`] before that, which itself
/// is not interrupted (it reads the axioms once). Not in it are the proofs for clash
/// candidates that follow: at most as long again as all before them, or 10 s if that is longer
/// ([`proofs_until`]). A global budget holds for both together: they get half of what is left.
///
/// The bounds of [`Limits`] are for one attempt, not for all. `ore_ont_11085` (22,642 classes,
/// 9,486 individuals) takes 171 CPU-s without the model. With it and no limit it did not finish
/// in 450, and with this one it takes 234.
/// What is certified by then is used, and the other classes are searched as without the model.
/// Constructions that succeed took up to 3.3 ms for a class (`ore_ont_1066`, 38 to 43 s), and up to
/// 164 s in all (`ore_ont_4208`, 83,036 classes).
fn longest(searches: usize) -> Option<Duration> {
    let set = std::env::var("RUSTDL_SHARED_MODEL_MAX_MS").ok();
    let usual = || {
        u64::try_from(searches)
            .unwrap_or(u64::MAX)
            .saturating_mul(6)
            .max(120_000)
    };
    let ms = set.and_then(|v| v.parse().ok()).unwrap_or_else(usual);
    (ms > 0).then(|| Duration::from_millis(ms))
}

/// Classes and individuals, those that `RUSTDL_UNREAD_ROLES` left out included.
pub(crate) fn size(internal: &InternalOntology) -> usize {
    internal.vocabulary.num_classes()
        + internal.vocabulary.num_individuals()
        + internal.left_out.individuals
}

impl Need {
    pub(crate) fn new(pairs: Vec<(ClassId, ClassId)>, by_model: bool) -> Self {
        Self {
            pairs,
            by_model,
            ..Self::default()
        }
    }
}

/// Largest construction for an ontology with this many classes and individuals.
///
/// An ontology of 30 classes can have millions of contexts, and took a minute and 1.5 GB to reach
/// the bounds of [`Limits`], where `classify` without the model takes a second. So smaller ones
/// get fewer contexts. Of the ORE ontologies that are far enough from the bound of a million,
/// `ore_ont_5769` comes closest to this one: 54,827 contexts of 190,100.
fn largest(size: usize) -> Limits {
    let most = Limits::default();
    Limits {
        max_contexts: size.saturating_mul(100).clamp(20_000, most.max_contexts),
        ..most
    }
}

/// The model pays only when it replaces enough searches: at most this many axioms per class
/// that would need one. It costs 15 to 45 µs per axiom, so at most about 2 ms per search at
/// this bound, where an easy search takes about 0.2 ms and a hard one up to seconds. Of 83
/// ORE ontologies that the checker supports, all that gained had at most 15 axioms per
/// search, and those above 50 lost up to 2.9 CPU-s.
const MAX_AXIOMS_PER_SEARCH: usize = 50;

/// What `RUSTDL_SHARED_MODEL` did in one classification.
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
    /// The first limit (on time, contexts, memory…) that stopped an attempt, if something was
    /// certified and some classes were left. These are searched as without the model.
    pub cut: Option<String>,
    /// Wall time of the construction, the checks and the proofs.
    pub wall_ms: u64,
}

/// The source ontology, and the certificate once it is made. `classify` can run twice on one
/// source (`complex_disjoint`); the certificate serves both.
pub(crate) struct Source<'a> {
    read: Box<dyn Fn() -> Result<Checker, Refusal> + 'a>,
    checker: RefCell<Option<Checker>>,
    made: OnceCell<SharedModel>,
    /// Whether to make a model (`RUSTDL_SHARED_MODEL`).
    on: bool,
    need: Need,
}

/// `RUSTDL_UNREAD_ROLES`: for each pair the second class must have a member, or the first be
/// empty. Empty without that flag.
#[derive(Default)]
pub(crate) struct Need {
    pairs: Vec<(ClassId, ClassId)>,
    /// A checked model has to show it, since the saturation cannot.
    by_model: bool,
    /// The positions of the pairs that are known to fail.
    empty: RefCell<Vec<usize>>,
    /// Why the models do not show it, from the last time they were asked.
    open: RefCell<Option<String>>,
}

impl<'a> Source<'a> {
    /// `None` with the flag off.
    pub(crate) fn new<A: ForIRI>(source: &'a SetOntology<A>) -> Option<Self> {
        shared_model_enabled().then(|| Self::needing(source, Need::default(), None))
    }

    /// Also with the flag off. `checker` is one of `source`, if it is made already.
    pub(crate) fn needing<A: ForIRI>(
        source: &'a SetOntology<A>,
        need: Need,
        checker: Option<Checker>,
    ) -> Self {
        Self {
            read: Box::new(|| Checker::new(source)),
            checker: RefCell::new(checker),
            made: OnceCell::new(),
            on: shared_model_enabled(),
            need,
        }
    }

    /// Whether to ask for a [`Self::model`].
    pub(crate) fn on(&self) -> bool {
        self.on
    }

    /// Whether the run is still of use after this model ([`Need`]).
    pub(crate) fn fill(&self, model: &SharedModel, closure: &Subsumers) -> bool {
        if !self.need.by_model {
            return true;
        }
        if self.note_empty(closure, |c| {
            closure.is_unsatisfiable(c) || model.empty.contains(&c)
        }) {
            return false;
        }
        let filled = (self.need.pairs.iter())
            .all(|(a, b)| model.labels.contains_key(b) || closure.is_unsatisfiable(*a));
        let why = (!filled).then(|| match &model.stats.not_used {
            Some(why) => format!("no checked model was made: {why}"),
            None => "a class that is referred to was not shown to have a member".to_owned(),
        });
        self.need.open.replace(why);
        filled
    }

    /// The certificate for a run in which `searches` classes would need a search of their
    /// own. The first call makes it, within [`longest`] and half of the time left until
    /// `deadline`.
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
            let half = deadline.map(|d| d.saturating_duration_since(started) / 2);
            let limits = Limits {
                deadline: half
                    .into_iter()
                    .chain(longest(searches))
                    .min()
                    .map(|t| started + t),
                ..largest(size(internal))
            };
            let checker = self.checker.take().map_or_else(|| (self.read)(), Ok);
            let made = checker
                .map_err(|refusal| format!("refused: {refusal}"))
                .and_then(|checker| {
                    run_on(checker, internal, closure, &limits).map_err(|e| e.to_string())
                });
            let mut out = match made {
                Ok(report) => {
                    let until = proofs_until(started, half.map(|t| started + t));
                    SharedModel::read(&report, internal).prove(&report, internal, until)
                }
                Err(why) => SharedModel::unused(&why),
            };
            out.stats.wall_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            out
        })
    }

    /// Whether the saturation shows that the run is of no use: a class that is needed is empty
    /// and the one that needs it is not. Then [`Self::empty`] has all that follow from it.
    pub(crate) fn finds_empty(&self, closure: &Subsumers) -> bool {
        if closure.globally_inconsistent() || closure.top_is_unsat() {
            return false;
        }
        self.note_empty(closure, |c| closure.is_unsatisfiable(c))
    }

    fn note_empty(&self, closure: &Subsumers, empty: impl Fn(ClassId) -> bool) -> bool {
        let pairs = &self.need.pairs;
        let mut found: Vec<usize> = (0..pairs.len())
            .filter(|&i| empty(pairs[i].1) && !empty(pairs[i].0))
            .collect();
        if !found.is_empty() {
            // `A ⊑ ∃r.B` makes `A` empty once it is put back, and so all below `A`.
            let mut below: HashMap<ClassId, Vec<ClassId>> = HashMap::new();
            let mut users: HashMap<ClassId, Vec<usize>> = HashMap::new();
            for (i, &(_, b)) in pairs.iter().enumerate() {
                users.entry(b).or_default().push(i);
            }
            for &b in users.keys() {
                below.entry(b).or_default().push(b);
                for sup in closure.subsumers_of(b) {
                    below.entry(sup).or_default().push(b);
                }
            }
            let mut seen: HashSet<usize> = found.iter().copied().collect();
            let mut at = 0;
            while let Some(&i) = found.get(at) {
                at += 1;
                // Once per class.
                for b in below.remove(&pairs[i].0).unwrap_or_default() {
                    let new = users[&b].iter().copied();
                    found.extend(new.filter(|&j| !empty(pairs[j].0) && seen.insert(j)));
                }
            }
        }
        let any = !found.is_empty();
        self.need.empty.replace(found);
        any
    }

    /// The positions of the pairs of [`Need`] whose second class is empty.
    pub(crate) fn empty(&self) -> Vec<usize> {
        self.need.empty.take()
    }

    /// Why the pairs of [`Need`] are not all settled by a model, if they have to be.
    pub(crate) fn open(&self) -> Option<String> {
        let not_asked = || "no checked model was asked for".to_owned();
        (self.need.by_model && self.made.get().is_none())
            .then(not_asked)
            .or_else(|| self.need.open.take())
    }

    /// Whether a checked model was made: then the source is consistent.
    pub(crate) fn has_model(&self) -> bool {
        (self.made.get()).is_some_and(|model| !model.labels.is_empty())
    }

    /// What to report: the certificate's numbers, or that `classify` never asked for one.
    /// `None` with the flag off.
    pub(crate) fn stats(&self) -> Option<SharedModelStats> {
        let stats = || {
            self.made.get().map_or_else(
                || SharedModel::unused("no class needed a search").stats,
                |made| made.stats.clone(),
            )
        };
        self.on.then(stats)
    }
}

/// Whether more time or memory could have helped.
fn stopped_by_a_limit(attempt: &Attempt) -> bool {
    match attempt {
        Attempt::Checked => false,
        Attempt::GaveUp(why) => match why {
            GaveUp::Contexts | GaveUp::Facts | GaveUp::Bytes | GaveUp::Deadline | GaveUp::Rules => {
                true
            }
            GaveUp::Cardinality | GaveUp::SameIndividual | GaveUp::IndividualClash => false,
        },
        Attempt::Failed(why) => match why {
            CheckFailure::TooLarge
            | CheckFailure::RuleBound
            | CheckFailure::Deadline
            | CheckFailure::WorkBound
            | CheckFailure::RoundBound => true,
            CheckFailure::Malformed(_)
            | CheckFailure::MissingIndividual
            | CheckFailure::IndividualRemoved => false,
        },
    }
}

/// Longest search for one class in [`unsatisfiable_by`], for each engine.
const PROOF_BUDGET: Duration = Duration::from_secs(5);
/// The same for the first search, with the axioms behind all clashes together.
const TOGETHER_BUDGET: Duration = Duration::from_secs(1);
/// All proofs together may take as long as the construction did, but at least this.
const ALL_PROOFS_BUDGET: Duration = Duration::from_secs(10);

/// Until when to look for proofs after a construction that began at `started`.
#[must_use]
pub fn proofs_until(started: Instant, deadline: Option<Instant>) -> Instant {
    let now = Instant::now();
    let latest = now + now.duration_since(started).max(ALL_PROOFS_BUDGET);
    deadline.map_or(latest, |d| d.min(latest))
}

/// Copies axioms to an ontology that has only the names and concepts they use, so that the
/// cost of a search does not depend on the size of the rest.
struct Part<'a> {
    from: &'a InternalOntology,
    to: InternalOntology,
    concepts: HashMap<ConceptId, ConceptId>,
}

impl<'a> Part<'a> {
    /// The axioms at `positions`. Positions past the end are ignored.
    fn new(from: &'a InternalOntology, positions: &[u32]) -> Self {
        let to = InternalOntology {
            complex_disjoint: from.complex_disjoint,
            ..InternalOntology::new()
        };
        let mut part = Self {
            from,
            to,
            concepts: HashMap::new(),
        };
        for &i in positions {
            if let Some(axiom) = from.axioms.get(i as usize) {
                let axiom = part.axiom(axiom);
                part.to.axioms.push(axiom);
            }
        }
        part
    }

    fn class(&mut self, c: ClassId) -> ClassId {
        let iri = self.from.vocabulary.class_iri(c);
        self.to.vocabulary.intern_class(iri)
    }

    fn individual(&mut self, i: IndividualId) -> IndividualId {
        let iri = self.from.vocabulary.individual_iri(i);
        self.to.vocabulary.intern_individual(iri)
    }

    fn role_id(&mut self, r: RoleId) -> RoleId {
        let iri = self.from.vocabulary.role_iri(r);
        self.to.vocabulary.intern_role(iri)
    }

    fn role(&mut self, r: Role) -> Role {
        match r {
            Role::Named(r) => Role::Named(self.role_id(r)),
            Role::Inverse(r) => Role::Inverse(self.role_id(r)),
        }
    }

    fn concept(&mut self, c: ConceptId) -> ConceptId {
        if let Some(&known) = self.concepts.get(&c) {
            return known;
        }
        let from = self.from;
        let new = match from.concepts.get(c) {
            ConceptExpr::Top => self.to.concepts.top(),
            ConceptExpr::Bot => self.to.concepts.bot(),
            ConceptExpr::Atomic(a) => {
                let a = self.class(*a);
                self.to.concepts.atomic(a)
            }
            ConceptExpr::Nominal(i) => {
                let i = self.individual(*i);
                self.to.concepts.nominal(i)
            }
            ConceptExpr::SelfRestriction(r) => {
                let r = self.role(*r);
                self.to.concepts.self_restriction(r)
            }
            ConceptExpr::Not(x) => {
                let x = self.concept(*x);
                self.to.concepts.not(x)
            }
            ConceptExpr::And(v) => {
                let v = self.concepts(v);
                self.to.concepts.and(v)
            }
            ConceptExpr::Or(v) => {
                let v = self.concepts(v);
                self.to.concepts.or(v)
            }
            ConceptExpr::Some(r, x) => {
                let (r, x) = (self.role(*r), self.concept(*x));
                self.to.concepts.some(r, x)
            }
            ConceptExpr::All(r, x) => {
                let (r, x) = (self.role(*r), self.concept(*x));
                self.to.concepts.all(r, x)
            }
            ConceptExpr::Min(n, r, x) => {
                let (r, x) = (self.role(*r), self.concept(*x));
                self.to.concepts.min(*n, r, x)
            }
            ConceptExpr::Max(n, r, x) => {
                let (r, x) = (self.role(*r), self.concept(*x));
                self.to.concepts.max(*n, r, x)
            }
        };
        self.concepts.insert(c, new);
        new
    }

    fn concepts(&mut self, v: &[ConceptId]) -> Vec<ConceptId> {
        v.iter().map(|&c| self.concept(c)).collect()
    }

    fn roles(&mut self, v: &[Role]) -> Vec<Role> {
        v.iter().map(|&r| self.role(r)).collect()
    }

    fn individuals(&mut self, v: &[IndividualId]) -> Vec<IndividualId> {
        v.iter().map(|&i| self.individual(i)).collect()
    }

    fn axiom(&mut self, axiom: &Axiom) -> Axiom {
        match axiom {
            Axiom::SubClassOf { sub, sup } => Axiom::SubClassOf {
                sub: self.concept(*sub),
                sup: self.concept(*sup),
            },
            Axiom::EquivalentClasses(v) => Axiom::EquivalentClasses(self.concepts(v)),
            Axiom::DisjointClasses(v) => Axiom::DisjointClasses(self.concepts(v)),
            Axiom::DisjointUnion { class, members } => Axiom::DisjointUnion {
                class: self.class(*class),
                members: self.concepts(members),
            },
            Axiom::SubObjectPropertyOf { sub, sup } => Axiom::SubObjectPropertyOf {
                sub: match sub {
                    SubRolePath::Role(r) => SubRolePath::Role(self.role(*r)),
                    SubRolePath::Chain(v) => SubRolePath::Chain(self.roles(v)),
                },
                sup: self.role(*sup),
            },
            Axiom::EquivalentObjectProperties(v) => {
                Axiom::EquivalentObjectProperties(self.roles(v))
            }
            Axiom::DisjointObjectProperties(v) => Axiom::DisjointObjectProperties(self.roles(v)),
            Axiom::InverseObjectProperties(r, s) => {
                Axiom::InverseObjectProperties(self.role(*r), self.role(*s))
            }
            Axiom::ObjectPropertyDomain { role, domain } => Axiom::ObjectPropertyDomain {
                role: self.role(*role),
                domain: self.concept(*domain),
            },
            Axiom::ObjectPropertyRange { role, range } => Axiom::ObjectPropertyRange {
                role: self.role(*role),
                range: self.concept(*range),
            },
            Axiom::TransitiveRole(r) => Axiom::TransitiveRole(self.role(*r)),
            Axiom::SymmetricRole(r) => Axiom::SymmetricRole(self.role(*r)),
            Axiom::AsymmetricRole(r) => Axiom::AsymmetricRole(self.role(*r)),
            Axiom::ReflexiveRole(r) => Axiom::ReflexiveRole(self.role(*r)),
            Axiom::IrreflexiveRole(r) => Axiom::IrreflexiveRole(self.role(*r)),
            Axiom::FunctionalRole(r) => Axiom::FunctionalRole(self.role(*r)),
            Axiom::InverseFunctionalRole(r) => Axiom::InverseFunctionalRole(self.role(*r)),
            Axiom::ClassAssertion { class, individual } => Axiom::ClassAssertion {
                class: self.concept(*class),
                individual: self.individual(*individual),
            },
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => Axiom::ObjectPropertyAssertion {
                role: self.role(*role),
                subject: self.individual(*subject),
                object: self.individual(*object),
            },
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => Axiom::NegativeObjectPropertyAssertion {
                role: self.role(*role),
                subject: self.individual(*subject),
                object: self.individual(*object),
            },
            Axiom::SameIndividual(v) => Axiom::SameIndividual(self.individuals(v)),
            Axiom::DifferentIndividuals(v) => Axiom::DifferentIndividuals(self.individuals(v)),
            Axiom::DeclareClass(c) => Axiom::DeclareClass(self.class(*c)),
            Axiom::DeclareObjectProperty(r) => Axiom::DeclareObjectProperty(self.role_id(*r)),
            Axiom::DeclareNamedIndividual(i) => Axiom::DeclareNamedIndividual(self.individual(*i)),
        }
    }

    fn prepare(mut self, until: Instant) -> Option<PreparedOntology> {
        let values = (self.from.values).renamed(&self.from.vocabulary, &self.to.vocabulary);
        self.to.values = std::sync::Arc::new(values);
        let prepared = PreparedOntology::from_internal_with_deadline(self.to, Some(until), None);
        prepared.ok().flatten()
    }
}

/// Which of the classes in `clashes` the wedge or the tableau proves unsatisfiable, by
/// `until`, from the axioms given with them (positions in `internal.axioms`) alone. What
/// follows from some of the axioms follows from all of them, so each class returned is
/// unsatisfiable in `internal`. Nothing is said about the others: a model of some of the
/// axioms need not be one of the rest, and a search may end without a verdict. A class
/// without axioms is not tried.
///
/// The wedge first tries every class with the axioms of all; the classes that are left are
/// tried with their own.
#[must_use]
pub fn unsatisfiable_by(
    internal: &InternalOntology,
    clashes: &[(ClassId, &[u32])],
    until: Instant,
) -> Vec<ClassId> {
    proved(internal, clashes, until, [TOGETHER_BUDGET, PROOF_BUDGET])
}

/// [`unsatisfiable_by`] with the time for one search with the axioms of all, and with a
/// class's own.
fn proved(
    internal: &InternalOntology,
    clashes: &[(ClassId, &[u32])],
    until: Instant,
    [together, own]: [Duration; 2],
) -> Vec<ClassId> {
    let over = || Instant::now() >= until;
    let stop = |longest| until.min(Instant::now() + longest);
    let wedge = |prepared: &PreparedOntology, c, longest| {
        let labels = prepared.classify_labels(c, Some(stop(longest)));
        matches!(labels, LabelOracle::Unsat { .. })
    };
    let known = clashes.iter().filter(|z| !z.1.is_empty());
    let known: Vec<(ClassId, &[u32])> = known.copied().collect();
    if known.is_empty() || over() {
        return Vec::new();
    }
    let mut union: Vec<u32> = known.iter().flat_map(|z| z.1).copied().collect();
    union.sort_unstable();
    union.dedup();
    let mut all = Part::new(internal, &union);
    let ids: Vec<ClassId> = known.iter().map(|z| all.class(z.0)).collect();
    let all = all.prepare(until);
    let mut empty = vec![false; known.len()];
    for (found, &c) in empty.iter_mut().zip(&ids) {
        if over() {
            break;
        }
        *found = all.as_ref().is_some_and(|all| wedge(all, c, together));
    }
    for (found, &(c, axioms)) in empty.iter_mut().zip(&known) {
        if over() {
            break;
        }
        if *found {
            continue;
        }
        let mut part = Part::new(internal, axioms);
        let c = part.class(c);
        *found = part.prepare(until).is_some_and(|part| {
            let search = || part.decide_classify_with_deadline(stop(own), |pool| pool.atomic(c));
            // `Ok(None)` and an error are no verdict.
            wedge(&part, c, own) || matches!(search(), Ok(Some(false)))
        });
    }
    let found = std::iter::zip(&known, empty).filter(|z| z.1);
    found.map(|z| z.0.0).collect()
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
        let settled = report.certificate.certified()
            + report.clashing.len()
            + report.closure_unsatisfiable.len();
        if !out.labels.is_empty() && settled < report.classes.len() {
            let limit = report.attempts.iter().find(|a| stopped_by_a_limit(a));
            out.stats.cut = limit.map(ToString::to_string);
        }
        if out.labels.is_empty() {
            let failed = report.attempts.iter().filter(|&&a| a != Attempt::Checked);
            let why = failed.fold("no model:".to_owned(), |why, a| format!("{why} {a};"));
            out.stats.not_used = Some(why);
        }
        out
    }

    /// Prove clash candidates unsatisfiable from the axioms that the construction used on the
    /// way to the clash.
    fn prove(mut self, report: &Report, internal: &InternalOntology, until: Instant) -> Self {
        if !self.clashing.is_empty() {
            let empty = unsatisfiable_by(internal, &clashes(report, internal), until);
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

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(600)
    }

    fn read(body: &str) -> (SetOntology<RcStr>, InternalOntology) {
        let text = format!(
            "Prefix(:=<urn:t#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
             Ontology(<urn:t>\n{body}\n)"
        );
        let mut reader = std::io::Cursor::new(text);
        let (onto, _): (SetOntology<RcStr>, _) =
            horned_owl::io::ofn::reader::read(&mut reader, ParserConfiguration::default())
                .expect("the fixture parses");
        let internal = convert_ontology(&onto).expect("converts");
        (onto, internal)
    }

    fn report(body: &str) -> (Report, InternalOntology) {
        let (onto, internal) = read(body);
        // While proofs are recorded, the saturation has no contexts for inverse roles
        // (`RUSTDL_SAT_INVERSE`), which would prove the clashes these tests are about.
        let no_contexts = owl_dl_saturation::SaturateConfig {
            record_proofs: true,
        };
        let (closure, _) = owl_dl_saturation::saturate_with_config(&internal, &no_contexts);
        let checker = Checker::new(&onto).expect("supported");
        let made = run_on(checker, &internal, &closure, &Limits::default());
        (made.expect("a model"), internal)
    }

    /// `B ⊑ E` takes the cases of both unions together: the saturation joins each on its own.
    const BODY: &str = "SubClassOf(:A :B) SubClassOf(:B ObjectUnionOf(:C :D)) SubClassOf(:B :G)
                        SubClassOf(:B ObjectUnionOf(:P :Q))
                        SubClassOf(ObjectIntersectionOf(:C :G) :E)
                        SubClassOf(ObjectIntersectionOf(:D :P) :E)
                        SubClassOf(ObjectIntersectionOf(:D :Q) :E)";

    #[test]
    fn the_construction_has_a_time_limit() {
        assert_eq!(longest(10), Some(Duration::from_secs(120)));
        assert_eq!(longest(83_036), Some(Duration::from_millis(498_216)));
    }

    #[test]
    fn labels_are_the_superclasses_left() {
        let (report, internal) = report(BODY);
        let model = SharedModel::read(&report, &internal);
        assert_eq!(model.stats.not_used, None);
        assert_eq!(model.stats.certified, 8);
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

    #[test]
    fn a_limit_after_a_partial_success_is_told() {
        let (mut report, internal) = report(BODY);
        let cut = |report: &Report| SharedModel::read(report, &internal).stats.cut;
        report.attempts.push(Attempt::GaveUp(GaveUp::Contexts));
        assert_eq!(cut(&report), None, "every class is certified");
        // A class more that nobody certified.
        report.classes.push("urn:t#More".to_owned());
        let why = cut(&report).expect("told");
        assert!(why.contains("the bound on contexts"), "{why}");
        report.attempts = vec![Attempt::Checked, Attempt::GaveUp(GaveUp::Cardinality)];
        assert_eq!(cut(&report), None, "no limit");
        report.attempts = vec![Attempt::Failed(CheckFailure::Deadline)];
        assert!(cut(&report).is_some());
        report.certificate = owl_dl_verify::shared_model::checker::Certificate::default();
        let model = SharedModel::read(&report, &internal).stats;
        assert!(model.cut.is_none() && model.not_used.is_some());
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
        let prove =
            |axioms: &[u32]| unsatisfiable_by(&internal, &[(a, axioms), (b, axioms)], later());
        assert_eq!(prove(axioms), [a]);
        for left_out in axioms {
            let rest: Vec<u32> = axioms.iter().copied().filter(|i| i != left_out).collect();
            assert_eq!(prove(&rest), []);
        }
        // The other class's axioms count too.
        let halves = [(a, &axioms[..1]), (b, &axioms[1..])];
        assert_eq!(unsatisfiable_by(&internal, &halves, later()), [a]);
        let proved = SharedModel::read(&report, &internal).prove(&report, &internal, later());
        assert!(proved.clashing.is_empty() && proved.stats.proved_empty == 1);
        // Classes that need `A` may still have to be emptied.
        let verdict = proved.oracle(a);
        let guard_refused = true;
        assert!(
            matches!(verdict, Some(LabelOracle::Unsat { guard_refused: g }) if g == guard_refused)
        );
        assert!(matches!(proved.oracle(b), Some(LabelOracle::Sat { .. })));
        let mut less = report.clone();
        for axioms in less.clash_axioms.values_mut() {
            axioms.pop();
        }
        let open = SharedModel::read(&less, &internal).prove(&less, &internal, later());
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
            assert_eq!(unsatisfiable_by(&internal, &all, later()), [a]);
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
            assert_eq!(unsatisfiable_by(&internal, &[clash], later()), [clash.0]);
        }
    }

    /// Fault 1 of the review: a search that ends without a verdict proves nothing.
    #[test]
    fn an_undecided_search_is_no_proof() {
        // Unsatisfiable or not: with no time for a search, neither is known to be.
        let (_, internal) = report(
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :C)
             SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C))",
        );
        let every: Vec<u32> = (0u32..).zip(&internal.axioms).map(|z| z.0).collect();
        let classes = internal.vocabulary.classes();
        let clashes: Vec<(ClassId, &[u32])> = classes.map(|z| (z.0, &every[..])).collect();
        assert_eq!(clashes.len(), 3);
        let search = |time| proved(&internal, &clashes, later(), [time; 2]);
        assert_eq!(search(Duration::ZERO), []);
        assert_eq!(search(PROOF_BUDGET), [clashes[0].0]);
    }

    #[test]
    fn a_small_ontology_gets_fewer_contexts() {
        let contexts = |size| largest(size).max_contexts;
        assert_eq!([0, 30, 200].map(contexts), [20_000; 3]);
        assert_eq!(contexts(2_000), 200_000);
        assert_eq!([10_000, 1_000_000].map(contexts), [1_000_000; 2]);
        assert_eq!(largest(30).max_bytes, Limits::default().max_bytes);
    }

    #[test]
    fn nothing_is_tried_after_the_deadline_or_without_axioms() {
        let (_, internal) = report("SubClassOf(:A :B)");
        let mut internal = internal;
        // Contradicting axioms: a search that is made proves everything.
        let top = internal.concepts.top();
        let bot = internal.concepts.bot();
        internal
            .axioms
            .push(Axiom::SubClassOf { sub: top, sup: bot });
        let last = u32::try_from(internal.axioms.len() - 1).expect("few");
        let a = internal.vocabulary.class_id("urn:t#A").expect("known");
        assert_eq!(unsatisfiable_by(&internal, &[(a, &[last])], later()), [a]);
        assert_eq!(
            unsatisfiable_by(&internal, &[(a, &[last])], Instant::now()),
            []
        );
        assert_eq!(unsatisfiable_by(&internal, &[(a, &[])], later()), []);
        let b = internal.vocabulary.class_id("urn:t#B").expect("known");
        let both: [(ClassId, &[u32]); 2] = [(a, &[last]), (b, &[])];
        assert_eq!(unsatisfiable_by(&internal, &both, later()), [a]);
        // The time for all proofs ends with the deadline, and without one in any case.
        let now = Instant::now();
        assert_eq!(proofs_until(now, Some(now)), now);
        assert!(proofs_until(now, None) <= Instant::now() + ALL_PROOFS_BUDGET);
    }

    /// Fault 2 of the review: a report counts the classes of the source, not those of the
    /// conversion.
    #[test]
    fn clashes_have_the_class_ids_of_the_conversion() {
        let (mut report, internal) = report(
            "SubClassOf(:Z :Y) SubClassOf(:X ObjectSomeValuesFrom(:r :B)) DisjointClasses(:X :C)
             SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C)) SubClassOf(:W :Z)",
        );
        let x = internal.vocabulary.class_id("urn:t#X").expect("known");
        // Often both count alike, but nothing says so.
        report.classes.reverse();
        let last = u32::try_from(report.classes.len()).expect("few") - 1;
        let turned = report.clash_axioms.into_iter().map(|(i, v)| (last - i, v));
        report.clash_axioms = turned.collect();
        assert!(!report.clash_axioms.contains_key(&x.index()));
        let all = clashes(&report, &internal);
        assert_eq!(all.iter().map(|z| z.0).collect::<Vec<_>>(), [x]);
    }

    /// A part says what the axioms say in the whole, whatever they are.
    #[test]
    fn a_part_has_the_axioms_unchanged() {
        let (_, internal) = read(
            "SubClassOf(:X ObjectIntersectionOf(:A ObjectComplementOf(ObjectHasSelf(:r))))
             SubClassOf(:A ObjectUnionOf(ObjectSomeValuesFrom(:r :B)
                 ObjectAllValuesFrom(ObjectInverseOf(:s) ObjectOneOf(:i :j))))
             SubClassOf(:B ObjectMinCardinality(2 :t :A)) SubClassOf(ObjectMaxCardinality(3 :t :B) :X)
             EquivalentClasses(:C :D owl:Nothing) DisjointClasses(:A :B :C) DisjointUnion(:U :A :B)
             SubObjectPropertyOf(:t :s) SubObjectPropertyOf(ObjectPropertyChain(:p :q) :q)
             EquivalentObjectProperties(:p :p2) DisjointObjectProperties(:t :u)
             InverseObjectProperties(:p :pi) ObjectPropertyDomain(:p :A) ObjectPropertyRange(:p :B)
             TransitiveObjectProperty(:p) SymmetricObjectProperty(:u) AsymmetricObjectProperty(:t)
             ReflexiveObjectProperty(:v) IrreflexiveObjectProperty(:t) FunctionalObjectProperty(:t)
             InverseFunctionalObjectProperty(:t) ClassAssertion(:A :i)
             ObjectPropertyAssertion(:p :i :j) NegativeObjectPropertyAssertion(:u :j :i)
             DifferentIndividuals(:i :j)",
        );
        let every: Vec<u32> = (0u32..).zip(&internal.axioms).map(|z| z.0).collect();
        let kinds: HashSet<_> = internal.axioms.iter().map(std::mem::discriminant).collect();
        assert_eq!(
            kinds.len(),
            21,
            "every kind but the declarations and `SameIndividual`"
        );
        let back = owl_dl_core::convert_back::convert_back;
        assert_eq!(back(&Part::new(&internal, &every).to), back(&internal));
        assert_ne!(back(&Part::new(&internal, &every[1..]).to), back(&internal));
    }

    /// #915: a part, whose ids are its own, still knows which nodes are data values.
    #[test]
    fn a_part_tells_values_from_individuals() {
        let two = "SubClassOf(owl:Thing ObjectOneOf(:a)) SubClassOf(:X :Y)
            SubClassOf(:X DataHasValue(:d \"0\"^^<http://www.w3.org/2001/XMLSchema#integer>))
            SubClassOf(:X DataHasValue(:d \"text\"))";
        let one = format!("{two} FunctionalDataProperty(:d)");
        for (body, empty) in [(two, false), (&one, true)] {
            let (_, internal) = read(body);
            let x = internal.vocabulary.class_id("urn:t#X").expect("known");
            let every: Vec<u32> = (0u32..).zip(&internal.axioms).map(|z| z.0).collect();
            let until = Instant::now() + Duration::from_secs(600);
            let found = unsatisfiable_by(&internal, &[(x, &every)], until);
            assert_eq!(found, if empty { vec![x] } else { vec![] });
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
