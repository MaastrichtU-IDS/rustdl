//! `RUSTDL_UNREAD_ROLES` (**default ON**, `=0` turns it off): `classify` leaves out axioms
//! `A ⊑ ∃r.F` that nothing in the ontology can make use of.
//!
//! `O` is the ontology, `D` the axioms left out and `K = O \ D`. The proof is in
//! `docs/superpowers/specs/2026-12-31-unread-existentials.md`; this is the short form.
//!
//! *No wrong positive is possible*: `K ⊆ O`, so what `K` entails, `O` entails. A mistake here
//! costs answers.
//!
//! *Nothing is lost* if every class name `B` in a filler of a left-out axiom of `A` has a
//! member in some model of `K`, or `A` has none. Take a model of `K`, put models with those
//! members beside it, and relate all pairs of elements by the roles that no axiom *reads*. An
//! axiom reads a role if more edges could break it ([`Scan::expression`]). So `K` still holds,
//! and `D` does too, as each filler has a member. Classes did not change.
//!
//! Three things need care:
//!
//! - *Individuals and the universal role* in a class axiom could tell the models apart that
//!   were put side by side. Such an ontology is refused.
//! - *The members.* A missed empty `B` can cost any consequence, also the inconsistency of `O`. So
//!   the result for `K` stands only if every `B` is known to have a member, or its `A` to be empty.
//!   Else `O` is classified. There are two ways to know:
//!   - The EL saturation finds every empty class of `K` ([`saturation_decides_classes`]), and not
//!     `B`. That rests on `K` being consistent. If it is not, neither is `O`, and the result says
//!     whether that was proved or trusted.
//!   - A checked model (`RUSTDL_SHARED_MODEL`) has a member of `B`. It is a model of all of `K`,
//!     so this rests on nothing else. The run stops as soon as one `B` has none.
//! - *Diagnostics* (`dropped`, `data_case_split_risk` and the like) must describe `O`. A
//!   left-out axiom has nothing in it that conversion reports, and an ontology where it could
//!   change what is reported about another axiom is refused. Debug builds convert both and
//!   compare.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use horned_owl::model::{
    AnnotatedComponent, Class, ClassExpression as CE, Component as C, DataProperty, DataRange,
    DeclareClass, ForIRI, Individual, ObjectPropertyExpression as Ope,
    SubObjectPropertyExpression as SubOpe,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::ontology::{CheckConsistency, LeftOut};
use owl_dl_core::rules::is_hidden_class_iri;
use owl_dl_core::top_bottom_roles::{OWL_TOP_DATA_PROPERTY, OWL_TOP_OBJECT_PROPERTY};
use owl_dl_core::{InternalOntology, OWL_NOTHING_IRI, OWL_THING_IRI};
use owl_dl_verify::shared_model::checker::Checker;

use crate::ReasonError;
use crate::classify::{
    Classification, classification_cut, saturation_decides_classes, saturation_fast_path_admits,
};
use crate::shared_model::{Need, Source, shared_model_enabled};

const OWL_BOTTOM_OBJECT_PROPERTY: &str = "http://www.w3.org/2002/07/owl#bottomObjectProperty";
const RDFS_LITERAL: &str = "http://www.w3.org/2000/01/rdf-schema#Literal";

/// Deeper class expressions than this refuse the reduction: the copy for the checker of models is made by
/// recursive code of `horned-owl` on the caller's stack.
const MAX_DEPTH: usize = 100;

/// Fewer axioms than this are not worth a second look at the ontology.
const DEFAULT_MIN_AXIOMS: usize = 300;

/// Nor is less than one in this many. Of 441 ORE files with 300 such axioms, 23 have a smaller
/// part. With the reduction they took over 640 instead of 480 CPU-s, three of them twice as long,
/// since the whole was classified after all; the best gained 4.
const MIN_SHARE: usize = 50;

/// `RUSTDL_UNREAD_ROLES`: `classify` without a global time limit leaves out existentials that
/// nothing reads. **Default ON**; `=0` turns it off. Every other value, also an empty one, is on.
#[must_use]
pub fn unread_roles_enabled() -> bool {
    std::env::var_os("RUSTDL_UNREAD_ROLES").is_none_or(|v| v != "0")
}

/// `RUSTDL_UNREAD_ROLES_MIN` (default 300): how many axioms must go for the reduction to be made.
fn min_axioms() -> usize {
    std::env::var("RUSTDL_UNREAD_ROLES_MIN")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MIN_AXIOMS)
}

/// What `RUSTDL_UNREAD_ROLES` did in one classification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnreadStats {
    /// Axioms left out, annotations ignored. With [`Self::full_run`] they were put back.
    pub left_out: usize,
    /// The result without them did not stand, so the whole ontology was classified. The result and
    /// all its signals are of that run.
    pub full_run: bool,
    /// Why, with [`Self::full_run`].
    pub full_run_reason: Option<String>,
    /// How many axioms were put back before, since a class that they refer to is empty.
    /// [`Self::left_out`] is without them.
    pub put_back: usize,
    /// Why nothing was left out.
    pub not_used: Option<String>,
    /// Time of the search for such axioms, and of the conversion of the others.
    pub scan_ms: u64,
    /// What the runs before the last one added to the counts that this process keeps.
    #[doc(hidden)]
    pub discarded: ProcessCounts,
}

impl UnreadStats {
    pub(crate) fn not_used(why: &str) -> Self {
        Self {
            not_used: Some(why.to_owned()),
            ..Self::default()
        }
    }
}

/// The counts of a process that `classify --json` reports.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessCounts {
    saturation: [u64; 6],
    chain_block_sats: u64,
    wedge_blocks: [u64; 10],
    reverified: u64,
}

impl ProcessCounts {
    pub(crate) const ZERO: Self = Self {
        saturation: [0; 6],
        chain_block_sats: 0,
        wedge_blocks: [0; 10],
        reverified: 0,
    };

    pub(crate) fn plus(&self, more: &Self) -> Self {
        Self {
            saturation: std::array::from_fn(|i| self.saturation[i] + more.saturation[i]),
            chain_block_sats: self.chain_block_sats + more.chain_block_sats,
            wedge_blocks: std::array::from_fn(|i| self.wedge_blocks[i] + more.wedge_blocks[i]),
            reverified: self.reverified + more.reverified,
        }
    }

    pub(crate) fn now() -> Self {
        Self {
            saturation: owl_dl_saturation::cut_counts(),
            chain_block_sats: owl_dl_tableau::unencoded_chain_block_sats(),
            wedge_blocks: owl_dl_tableau::wedge_block_counts(),
            reverified: crate::consistency_wedge_blocks_reverified(),
        }
    }

    pub(crate) fn since(&self, before: &Self) -> Self {
        Self {
            saturation: std::array::from_fn(|i| self.saturation[i] - before.saturation[i]),
            chain_block_sats: self.chain_block_sats - before.chain_block_sats,
            wedge_blocks: std::array::from_fn(|i| self.wedge_blocks[i] - before.wedge_blocks[i]),
            reverified: self.reverified - before.reverified,
        }
    }

    /// Take these counts back. Only for a program that runs one command: elsewhere another
    /// thread may have counted at the same time, and too low a count hides a gap.
    pub fn take_back(&self) {
        owl_dl_saturation::take_back_cut_counts(&self.saturation);
        owl_dl_tableau::take_back_counts(self.chain_block_sats, &self.wedge_blocks);
        crate::take_back_blocks_reverified(self.reverified);
    }
}

fn named<A: ForIRI>(i: &Individual<A>) -> Option<&str> {
    match i {
        Individual::Named(i) => Some(i.0.as_ref()),
        Individual::Anonymous(_) => None,
    }
}

/// An axiom that was left out.
struct LeftAxiom<'a, A: ForIRI> {
    axiom: &'a AnnotatedComponent<A>,
    a: &'a str,
    /// The class names in fillers: an empty one makes `a` empty.
    names: Vec<&'a str>,
    individuals: Vec<&'a str>,
    /// How many `∃` are in it.
    existentials: usize,
}

/// `O` without the axioms that nothing reads.
pub(crate) struct Reduced<'a, A: ForIRI> {
    kept: Vec<&'a AnnotatedComponent<A>>,
    /// The classes of left-out axioms. One that occurs nowhere else still belongs in the taxonomy.
    declared: Vec<AnnotatedComponent<A>>,
    left: Vec<LeftAxiom<'a, A>>,
    /// How many axioms are in `left`, annotations ignored.
    pub(crate) left_out: usize,
    /// How many axioms `O` has.
    whole: usize,
}

/// The same, converted.
pub(crate) struct Converted<'a, A: ForIRI> {
    reduced: Reduced<'a, A>,
    pub(crate) internal: InternalOntology,
    /// The saturation finds every empty class.
    saturation_decides: bool,
    /// Else a model is needed.
    checker: Option<Checker>,
}

/// How often axioms are put back before the whole ontology is classified. What follows from the
/// first ones found is put back with them, so more than one round is rare.
const ROUNDS: usize = 3;

/// Classify without the axioms that nothing reads, by `run`. `None` if the whole ontology has to
/// be classified.
pub(crate) fn classify<A: ForIRI>(
    ontology: &SetOntology<A>,
    run: impl Fn(&InternalOntology, &Source<'_>) -> Result<Classification, ReasonError>,
) -> (Option<Classification>, UnreadStats) {
    let started = Instant::now();
    let mut stats = UnreadStats::default();
    let mut first = reduce(ontology).and_then(Reduced::convert);
    let refusal = match &mut first {
        Ok(first) => first.refused(),
        Err(why) => Some((*why).to_owned()),
    };
    stats.scan_ms = elapsed_ms(started);
    let mut converted = match first {
        Ok(first) if refusal.is_none() => first,
        _ => {
            stats.not_used = refusal;
            return (None, stats);
        }
    };
    let before = ProcessCounts::now();
    for round in 0.. {
        #[cfg(debug_assertions)]
        {
            let copy = converted.reduced.ontology();
            assert_same_diagnostics(ontology, &copy);
            let copy = owl_dl_core::convert::convert_ontology(&copy).expect("converted before");
            assert_eq!(copy.axioms, converted.internal.axioms);
        }
        stats.left_out = converted.reduced.left_out;
        stats.discarded = ProcessCounts::now().since(&before);
        let (again, why) = {
            let checker = converted.checker.take();
            let source = converted.source(checker);
            let c = run(&converted.internal, &source);
            let empty = source.empty();
            if empty.is_empty() {
                match converted.stands(c, &source) {
                    Ok(mut c) => {
                        if source.has_model() {
                            // That model is one of every axiom, the assertions included. Since each
                            // class that is needed has a member, the whole ontology has one too.
                            c.consistency_is_proved();
                        }
                        return (Some(c), stats);
                    }
                    Err(why) => (None, why),
                }
            } else if round == ROUNDS {
                (
                    None,
                    format!("a class that is referred to is empty, after {ROUNDS} rounds"),
                )
            } else {
                (Some(empty), String::new())
            }
        };
        let why = match again {
            None => why,
            Some(empty) => match converted.put_back(&empty) {
                Ok(mut next) => match next.refused() {
                    None => {
                        stats.put_back += stats.left_out - next.reduced.left_out;
                        converted = next;
                        continue;
                    }
                    Some(why) => why,
                },
                Err(why) => format!("a class that is referred to is empty: {why}"),
            },
        };
        stats.full_run = true;
        stats.full_run_reason = Some(why);
        break;
    }
    stats.discarded = ProcessCounts::now().since(&before);
    (None, stats)
}

impl<'a, A: ForIRI> Reduced<'a, A> {
    /// Refused if so few are left out that it does not pay.
    fn new(
        kept: Vec<&'a AnnotatedComponent<A>>,
        declared: Vec<AnnotatedComponent<A>>,
        left: Vec<LeftAxiom<'a, A>>,
        whole: usize,
    ) -> Result<Self, Refusal> {
        // Axioms without annotations are distinct already.
        let (plain, noted): (Vec<_>, Vec<_>) =
            (left.iter().map(|l| l.axiom)).partition(|axiom| axiom.ann.is_empty());
        let mut distinct = plain.len();
        if !noted.is_empty() {
            let mut noted: HashSet<&C<A>> = noted.into_iter().map(|ac| &ac.component).collect();
            for ac in plain {
                noted.remove(&ac.component);
            }
            distinct += noted.len();
        }
        if distinct < min_axioms().max(1) {
            return Err("too few unread existentials");
        }
        if distinct < whole / MIN_SHARE {
            return Err("the unread existentials are too small a part");
        }
        Ok(Self {
            kept,
            declared,
            left,
            left_out: distinct,
            whole,
        })
    }

    fn axioms(&self) -> impl Iterator<Item = &AnnotatedComponent<A>> {
        self.kept.iter().copied().chain(&self.declared)
    }

    /// A copy, for the checker of models.
    pub(crate) fn ontology(&self) -> SetOntology<A> {
        self.axioms().cloned().collect()
    }

    /// Refused if no run could show which fillers have members.
    pub(crate) fn convert(self) -> Result<Converted<'a, A>, Refusal> {
        let mut internal = owl_dl_core::convert::convert_axioms(&self.axioms().collect::<Vec<_>>())
            .map_err(|_| "the rest could not be converted")?;
        let saturation_decides = saturation_decides_classes(&internal);
        // The fast path asks for no model.
        if !saturation_decides
            && (!shared_model_enabled() || saturation_fast_path_admits(&internal))
        {
            return Err("the rest is not in the EL fragment");
        }
        let individuals: HashSet<&str> = (self.left.iter())
            .flat_map(|l| &l.individuals)
            .copied()
            .collect();
        let gone = |a: &&&str| internal.vocabulary.individual_id(a).is_none();
        // Else a checked model shows it.
        let check_consistency = if !saturation_decides {
            CheckConsistency::No
        } else if individuals.is_empty() {
            let id = |l: &LeftAxiom<'_, A>| internal.vocabulary.class_id(l.a);
            CheckConsistency::IfPresent(self.left.iter().filter_map(id).collect())
        } else {
            // Individuals in class axioms change how the wedge blocks.
            CheckConsistency::Yes
        };
        internal.left_out = LeftOut {
            existentials: self.left.iter().map(|l| l.existentials).sum(),
            individuals: individuals.iter().filter(gone).count(),
            check_consistency,
        };
        Ok(Converted {
            reduced: self,
            internal,
            saturation_decides,
            checker: None,
        })
    }
}

impl<'a, A: ForIRI> Converted<'a, A> {
    /// Position of the axiom, `A` and `B`, for each class name `B` in a filler of an axiom of `A`.
    fn need(&self) -> impl Iterator<Item = (usize, &'a str, &'a str)> {
        (self.reduced.left.iter().enumerate())
            .flat_map(|(i, l)| l.names.iter().map(move |&b| (i, l.a, b)))
    }

    fn source(&self, checker: Option<Checker>) -> Source<'_> {
        // `reduce` declares each name, so none is missing.
        let id = |iri| {
            (self.internal.vocabulary.class_id(iri))
                .expect("a class of a left-out axiom is declared")
        };
        Source::needing(
            || Checker::new(&self.reduced.ontology()),
            Need::new(
                self.need().map(|(_, a, b)| (id(a), id(b))).collect(),
                !self.saturation_decides,
            ),
            checker,
        )
    }

    /// Why no checked model can be made, where one is needed. To know it costs milliseconds, and the
    /// run would find out only after a saturation.
    fn refused(&mut self) -> Option<String> {
        if self.saturation_decides {
            return None;
        }
        match Checker::new(&self.reduced.ontology()) {
            Ok(checker) => {
                self.checker = Some(checker);
                None
            }
            Err(why) => Some(format!("no checked model can be made of the rest: {why}")),
        }
    }

    /// The result if it is one for the whole ontology, or why not. Classes that are found empty are
    /// dealt with before.
    fn stands(
        &self,
        c: Result<Classification, ReasonError>,
        source: &Source<'_>,
    ) -> Result<Classification, String> {
        let open = source.open();
        let c = match (c, &open) {
            (Ok(c), _) => c,
            // `classify` stops when it sees this.
            (Err(ReasonError::NoVerdict), Some(why)) => return Err(why.clone()),
            (Err(e), _) => return Err(format!("the run failed: {e}")),
        };
        let stats = c.stats();
        if stats.inconsistent {
            return Ok(c);
        }
        // A checked model proves it, whatever the search made of it.
        if stats.consistency_undetermined && !source.has_model() {
            return Err("the consistency of the rest is undetermined".to_owned());
        }
        if let Some(why) = open {
            return Err(why);
        }
        if self.saturation_decides {
            if !stats.pure_el_mode {
                return Err("the saturation did not answer alone".to_owned());
            }
            if classification_cut(&stats) {
                return Err("a limit cut the run".to_owned());
            }
        }
        Ok(c)
    }

    /// Put back the axioms at these positions of [`Self::need`]. They are axioms of `O`, so what is
    /// left is again `O` without axioms that nothing reads: they have `∃` at the top or in a filler
    /// of one, which reads no role. But an individual in one would be in a class axiom then.
    fn put_back(self, empty: &[usize]) -> Result<Self, Refusal> {
        let need: Vec<usize> = self.need().map(|(i, ..)| i).collect();
        let back: HashSet<usize> = empty.iter().map(|&i| need[i]).collect();
        let Reduced {
            mut kept,
            declared,
            left,
            whole,
            ..
        } = self.reduced;
        let mut rest = Vec::with_capacity(left.len());
        for (i, l) in left.into_iter().enumerate() {
            if !back.contains(&i) {
                rest.push(l);
            } else if l.individuals.is_empty() {
                kept.push(l.axiom);
            } else {
                return Err("its axiom names an individual");
            }
        }
        Reduced::new(kept, declared, rest, whole)?.convert()
    }
}

/// Why an ontology is not reduced.
type Refusal = &'static str;

/// How the truth of an axiom depends on the members of a class expression in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Polarity {
    /// It survives if there are more.
    More,
    /// It survives if there are fewer.
    Fewer,
    /// It survives only if they stay the same.
    Same,
}

impl Polarity {
    fn reversed(self) -> Self {
        match self {
            Polarity::More => Polarity::Fewer,
            Polarity::Fewer => Polarity::More,
            Polarity::Same => Polarity::Same,
        }
    }
}

/// Whether the axiom that is read is about all elements or about one individual.
#[derive(Clone, Copy, PartialEq, Eq)]
enum About {
    Classes,
    Individual,
}

fn iri<A: ForIRI>(c: &Class<A>) -> &str {
    c.0.as_ref()
}

fn is_thing<A: ForIRI>(ce: &CE<A>) -> bool {
    matches!(ce, CE::Class(c) if iri(c) == OWL_THING_IRI)
}

fn role_iri<A: ForIRI>(ope: &Ope<A>) -> &str {
    match ope {
        Ope::ObjectProperty(p) | Ope::InverseObjectProperty(p) => p.0.as_ref(),
    }
}

/// Which roles the axioms read. An inverse counts as its role.
#[derive(Default)]
struct Scan<'a, A: ForIRI> {
    ids: HashMap<&'a str, usize>,
    /// Per role: read by an axiom, or also a data property.
    read: Vec<bool>,
    /// `(s, r)`: if `s` is read, then so is `r`.
    below: Vec<(usize, usize)>,
    todo: Vec<(&'a CE<A>, Polarity)>,
}

impl<'a, A: ForIRI> Scan<'a, A> {
    fn id(&mut self, iri: &'a str) -> usize {
        if let Some(&id) = self.ids.get(iri) {
            return id;
        }
        let id = self.read.len();
        self.ids.insert(iri, id);
        self.read.push(iri == OWL_BOTTOM_OBJECT_PROPERTY);
        id
    }

    fn role(&mut self, ope: &'a Ope<A>) -> Result<usize, Refusal> {
        let iri = role_iri(ope);
        if iri == OWL_TOP_OBJECT_PROPERTY {
            return Err("owl:topObjectProperty is used");
        }
        Ok(self.id(iri))
    }

    fn read(&mut self, ope: &'a Ope<A>) -> Result<(), Refusal> {
        let r = self.role(ope)?;
        self.read[r] = true;
        Ok(())
    }

    fn read_if(&mut self, ope: &'a Ope<A>, yes: bool) -> Result<(), Refusal> {
        let r = self.role(ope)?;
        self.read[r] |= yes;
        Ok(())
    }

    /// A data property. Conversion has one name space for both kinds, and there
    /// `owl:topDataProperty` connects all properties, which can change `data_case_split_risk`.
    fn data(&mut self, dp: &'a DataProperty<A>) -> Result<(), Refusal> {
        let iri: &str = dp.0.as_ref();
        if iri == OWL_TOP_DATA_PROPERTY {
            return Err("owl:topDataProperty is used");
        }
        let r = self.id(iri);
        self.read[r] = true;
        Ok(())
    }

    /// A count of data values. Whether it needs reasoning by cases (`data_case_split_risk`)
    /// can depend on a left-out axiom that asks for a member of its class.
    fn data_count(&mut self, dp: &'a DataProperty<A>, dr: &DataRange<A>) -> Result<(), Refusal> {
        self.data(dp)?;
        match dr {
            DataRange::Datatype(d) if <_ as AsRef<str>>::as_ref(&d.0) == RDFS_LITERAL => Ok(()),
            DataRange::Datatype(_)
            | DataRange::DataIntersectionOf(_)
            | DataRange::DataUnionOf(_)
            | DataRange::DataComplementOf(_)
            | DataRange::DataOneOf(_)
            | DataRange::DatatypeRestriction(..) => {
                Err("a data cardinality with a data range is used")
            }
        }
    }

    /// Read a class expression that stands at `polarity`. The rows are those of the table C1 of
    /// the design note.
    fn expression(
        &mut self,
        ce: &'a CE<A>,
        polarity: Polarity,
        about: About,
    ) -> Result<(), Refusal> {
        use Polarity::{Fewer, More, Same};
        self.todo.clear();
        self.todo.push((ce, polarity));
        while let Some((ce, p)) = self.todo.pop() {
            match ce {
                CE::Class(_) => {}
                CE::ObjectComplementOf(x) => self.todo.push((x, p.reversed())),
                CE::ObjectIntersectionOf(xs) | CE::ObjectUnionOf(xs) => {
                    self.todo.extend(xs.iter().map(|x| (x, p)));
                }
                CE::ObjectSomeValuesFrom { ope, bce }
                | CE::ObjectMinCardinality { ope, bce, .. } => {
                    self.read_if(ope, p != More)?;
                    self.todo.push((bce, p));
                }
                CE::ObjectAllValuesFrom { ope, bce } => {
                    self.read_if(ope, p != Fewer)?;
                    self.todo.push((bce, p));
                }
                CE::ObjectMaxCardinality { ope, bce, .. } => {
                    self.read_if(ope, p != Fewer)?;
                    self.todo.push((bce, p.reversed()));
                }
                CE::ObjectExactCardinality { ope, bce, .. } => {
                    self.read(ope)?;
                    self.todo.push((bce, Same));
                }
                CE::ObjectHasSelf(ope) => self.read_if(ope, p != More)?,
                CE::ObjectHasValue { ope, i: _ } => {
                    self.read_if(ope, p != More)?;
                    Self::individual(about)?;
                }
                CE::ObjectOneOf(_) => Self::individual(about)?,
                CE::DataSomeValuesFrom { dp, .. }
                | CE::DataAllValuesFrom { dp, .. }
                | CE::DataHasValue { dp, .. } => self.data(dp)?,
                CE::DataMinCardinality { dp, dr, .. }
                | CE::DataMaxCardinality { dp, dr, .. }
                | CE::DataExactCardinality { dp, dr, .. } => self.data_count(dp, dr)?,
            }
        }
        Ok(())
    }

    /// An individual in a class expression. An assertion speaks about one of the models that
    /// are put side by side, a class axiom about all of them.
    fn individual(about: About) -> Result<(), Refusal> {
        match about {
            About::Classes => Err("a class axiom names an individual"),
            About::Individual => Ok(()),
        }
    }

    /// Read an axiom that stays.
    #[allow(clippy::too_many_lines)]
    fn axiom(&mut self, component: &'a C<A>) -> Result<(), Refusal> {
        use About::{Classes, Individual};
        use Polarity::{Fewer, More, Same};
        match component {
            C::SubClassOf(ax) => {
                self.expression(&ax.sub, Fewer, Classes)?;
                self.expression(&ax.sup, More, Classes)?;
            }
            C::EquivalentClasses(ax) => {
                for ce in &ax.0 {
                    self.expression(ce, Same, Classes)?;
                }
            }
            C::DisjointUnion(ax) => {
                for ce in &ax.1 {
                    self.expression(ce, Same, Classes)?;
                }
            }
            C::DisjointClasses(ax) => {
                for ce in &ax.0 {
                    self.expression(ce, Fewer, Classes)?;
                }
            }
            C::ClassAssertion(ax) => self.expression(&ax.ce, More, Individual)?,
            C::ObjectPropertyDomain(ax) => {
                self.read_if(&ax.ope, !is_thing(&ax.ce))?;
                self.expression(&ax.ce, More, Classes)?;
            }
            C::ObjectPropertyRange(ax) => {
                self.read_if(&ax.ope, !is_thing(&ax.ce))?;
                self.expression(&ax.ce, More, Classes)?;
            }
            C::DataPropertyDomain(ax) => {
                self.data(&ax.dp)?;
                self.expression(&ax.ce, More, Classes)?;
            }
            C::SubObjectPropertyOf(ax) => {
                // Every role is below the universal one, so that says nothing.
                let sup = (role_iri(&ax.sup) != OWL_TOP_OBJECT_PROPERTY)
                    .then(|| self.role(&ax.sup))
                    .transpose()?;
                let subs = match &ax.sub {
                    SubOpe::ObjectPropertyExpression(r) => std::slice::from_ref(r),
                    SubOpe::ObjectPropertyChain(rs) => rs,
                };
                for r in subs {
                    let r = self.role(r)?;
                    self.below.extend(sup.map(|s| (s, r)));
                }
            }
            C::EquivalentObjectProperties(ax) => {
                let mut roles = Vec::with_capacity(ax.0.len());
                for r in &ax.0 {
                    roles.push(self.role(r)?);
                }
                for w in roles.windows(2) {
                    self.below.extend([(w[0], w[1]), (w[1], w[0])]);
                }
            }
            C::InverseObjectProperties(ax) => {
                let [r, s] = [&ax.0, &ax.1].map(|p| p.0.as_ref());
                if [r, s].contains(&OWL_TOP_OBJECT_PROPERTY) {
                    return Err("owl:topObjectProperty is used");
                }
                let (r, s) = (self.id(r), self.id(s));
                self.below.extend([(r, s), (s, r)]);
            }
            C::DisjointObjectProperties(ax) => {
                for r in &ax.0 {
                    self.read(r)?;
                }
            }
            C::FunctionalObjectProperty(ax) => self.read(&ax.0)?,
            C::InverseFunctionalObjectProperty(ax) => self.read(&ax.0)?,
            C::IrreflexiveObjectProperty(ax) => self.read(&ax.0)?,
            C::AsymmetricObjectProperty(ax) => self.read(&ax.0)?,
            C::NegativeObjectPropertyAssertion(ax) => self.read(&ax.ope)?,
            // True of all pairs.
            C::ReflexiveObjectProperty(ax) => self.read_if(&ax.0, false)?,
            C::SymmetricObjectProperty(ax) => self.read_if(&ax.0, false)?,
            C::TransitiveObjectProperty(ax) => self.read_if(&ax.0, false)?,
            C::ObjectPropertyAssertion(ax) => self.read_if(&ax.ope, false)?,
            C::DeclareDataProperty(ax) => self.data(&ax.0)?,
            C::SubDataPropertyOf(ax) => {
                self.data(&ax.sub)?;
                self.data(&ax.sup)?;
            }
            C::EquivalentDataProperties(ax) => {
                for dp in &ax.0 {
                    self.data(dp)?;
                }
            }
            C::DisjointDataProperties(ax) => {
                for dp in &ax.0 {
                    self.data(dp)?;
                }
            }
            C::DataPropertyRange(ax) => self.data(&ax.dp)?,
            C::FunctionalDataProperty(ax) => self.data(&ax.0)?,
            C::DataPropertyAssertion(ax) => self.data(&ax.dp)?,
            C::NegativeDataPropertyAssertion(ax) => self.data(&ax.dp)?,
            // Conversion takes a key only in an ontology without class axioms, and its
            // class expression reads roles.
            C::HasKey(_) => return Err("a key is used"),
            C::Rule(_) => return Err("a rule is used"),
            C::Import(_) => return Err("an import is not resolved"),
            C::SameIndividual(_)
            | C::DifferentIndividuals(_)
            | C::DatatypeDefinition(_)
            | C::DeclareClass(_)
            | C::DeclareObjectProperty(_)
            | C::DeclareNamedIndividual(_)
            | C::DeclareDatatype(_)
            | C::DeclareAnnotationProperty(_)
            | C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_) => {}
        }
        Ok(())
    }

    /// Pass "read" down to the roles whose edges end up in a role that is read.
    fn close(&mut self) {
        let mut below: Vec<Vec<usize>> = vec![Vec::new(); self.read.len()];
        for &(s, r) in &self.below {
            below[s].push(r);
        }
        let mut todo: Vec<usize> = (0..self.read.len()).filter(|&r| self.read[r]).collect();
        while let Some(s) = todo.pop() {
            for &r in &below[s] {
                if !std::mem::replace(&mut self.read[r], true) {
                    todo.push(r);
                }
            }
        }
    }

    fn unread(&self, role: &Ope<A>) -> bool {
        self.ids.get(role_iri(role)).is_some_and(|&r| !self.read[r])
    }
}

/// An axiom `A ⊑ E` that may go if the roles in it are unread (C2 of the design note).
#[derive(Default)]
struct Existential<'a, A: ForIRI> {
    roles: Vec<&'a Ope<A>>,
    /// The class names in fillers, `owl:Thing` left out.
    names: Vec<&'a Class<A>>,
    /// The individuals in fillers.
    individuals: Vec<&'a Individual<A>>,
}

/// `A` and the parts of `E`, if the component has the right shape: `A` is a named class, and
/// `E` is `∃r.F` or `HasValue(r a)`, where `F` is a class name, one or more named individuals,
/// again an `E`, or an intersection of `E`s with at most one class name. So `F` has a member
/// as soon as its class names have, if all pairs are in `r`.
///
/// `owl:Nothing` in a filler is not admitted: such an `A` is empty, and the axiom says so best
/// itself.
fn existential<A: ForIRI>(component: &C<A>) -> Option<(&Class<A>, Existential<'_, A>)> {
    let C::SubClassOf(ax) = component else {
        return None;
    };
    let CE::Class(a) = &ax.sub else {
        return None;
    };
    if [OWL_THING_IRI, OWL_NOTHING_IRI].contains(&iri(a)) {
        return None;
    }
    let mut out = Existential {
        roles: Vec::new(),
        names: Vec::new(),
        individuals: Vec::new(),
    };
    let mut fillers = Vec::new();
    out.restriction(&ax.sup, &mut fillers)?;
    while let Some(f) = fillers.pop() {
        match f {
            CE::Class(c) => out.name(c)?,
            CE::ObjectOneOf(v) => {
                let named = |i: &Individual<A>| matches!(i, Individual::Named(_));
                if v.is_empty() || !v.iter().all(named) {
                    return None;
                }
                out.individuals.extend(v);
            }
            CE::ObjectIntersectionOf(_) => out.intersection(f, &mut fillers)?,
            // `restriction` refuses all but the first two.
            CE::ObjectSomeValuesFrom { .. }
            | CE::ObjectHasValue { .. }
            | CE::ObjectUnionOf(_)
            | CE::ObjectComplementOf(_)
            | CE::ObjectAllValuesFrom { .. }
            | CE::ObjectHasSelf(_)
            | CE::ObjectMinCardinality { .. }
            | CE::ObjectMaxCardinality { .. }
            | CE::ObjectExactCardinality { .. }
            | CE::DataSomeValuesFrom { .. }
            | CE::DataAllValuesFrom { .. }
            | CE::DataHasValue { .. }
            | CE::DataMinCardinality { .. }
            | CE::DataMaxCardinality { .. }
            | CE::DataExactCardinality { .. } => out.restriction(f, &mut fillers)?,
        }
    }
    Some((a, out))
}

impl<'a, A: ForIRI> Existential<'a, A> {
    fn restriction(&mut self, e: &'a CE<A>, fillers: &mut Vec<&'a CE<A>>) -> Option<()> {
        match e {
            CE::ObjectSomeValuesFrom { ope, bce } => {
                self.roles.push(ope);
                fillers.push(bce);
                Some(())
            }
            CE::ObjectHasValue {
                ope,
                i: i @ Individual::Named(_),
            } => {
                self.roles.push(ope);
                self.individuals.push(i);
                Some(())
            }
            CE::ObjectHasValue {
                i: Individual::Anonymous(_),
                ..
            }
            | CE::Class(_)
            | CE::ObjectOneOf(_)
            | CE::ObjectIntersectionOf(_)
            | CE::ObjectUnionOf(_)
            | CE::ObjectComplementOf(_)
            | CE::ObjectAllValuesFrom { .. }
            | CE::ObjectHasSelf(_)
            | CE::ObjectMinCardinality { .. }
            | CE::ObjectMaxCardinality { .. }
            | CE::ObjectExactCardinality { .. }
            | CE::DataSomeValuesFrom { .. }
            | CE::DataAllValuesFrom { .. }
            | CE::DataHasValue { .. }
            | CE::DataMinCardinality { .. }
            | CE::DataMaxCardinality { .. }
            | CE::DataExactCardinality { .. } => None,
        }
    }

    fn name(&mut self, c: &'a Class<A>) -> Option<()> {
        match iri(c) {
            OWL_NOTHING_IRI => None,
            OWL_THING_IRI => Some(()),
            _ => {
                self.names.push(c);
                Some(())
            }
        }
    }

    /// The members of an intersection, nested ones included. Two different names may have no
    /// common member, nor may a name and an individual.
    fn intersection(&mut self, f: &'a CE<A>, fillers: &mut Vec<&'a CE<A>>) -> Option<()> {
        let mut name: Option<&Class<A>> = None;
        let mut parts = vec![f];
        while let Some(part) = parts.pop() {
            match part {
                CE::ObjectIntersectionOf(xs) if xs.len() >= 2 => parts.extend(xs),
                CE::Class(c) if name.is_none_or(|n| n == c) => name = Some(c),
                // Refuses all but the restrictions.
                _ => self.restriction(part, fillers)?,
            }
        }
        name.map_or(Some(()), |c| self.name(c))
    }
}

/// `ontology` without the existentials that nothing reads, or why there is none.
pub(crate) fn reduce<A: ForIRI>(ontology: &SetOntology<A>) -> Result<Reduced<'_, A>, Refusal> {
    let mut scan = Scan {
        ids: HashMap::new(),
        read: Vec::new(),
        below: Vec::new(),
        todo: Vec::new(),
    };
    // The iteration order of an unchanged ontology is fixed, so a position names an axiom.
    let mut candidates: Vec<(usize, &AnnotatedComponent<A>)> = Vec::new();
    for (at, ac) in ontology.iter().enumerate() {
        if let Some((_, e)) = existential(&ac.component) {
            // Reads nothing, whether it goes or stays.
            for r in e.roles {
                scan.role(r)?;
            }
            candidates.push((at, ac));
        } else {
            scan.axiom(&ac.component)?;
        }
    }
    let min = min_axioms();
    if candidates.len() < min {
        return Err("too few existentials");
    }
    scan.close();

    let mut left_out: Vec<usize> = Vec::new();
    let mut left: Vec<LeftAxiom<'_, A>> = Vec::new();
    let mut classes: HashSet<&Class<A>> = HashSet::new();
    for (at, ac) in candidates {
        let Some((a, e)) = existential(&ac.component) else {
            continue;
        };
        if e.roles.iter().all(|r| scan.unread(r)) {
            left_out.push(at);
            classes.insert(a);
            classes.extend(&e.names);
            // Such a name is left out of the list of classes, and of the empty ones.
            if e.names.iter().any(|b| is_hidden_class_iri(iri(b))) {
                return Err("a name of rustdl's own is used");
            }
            left.push(LeftAxiom {
                axiom: ac,
                a: iri(a),
                names: e.names.iter().map(|b| iri(b)).collect(),
                individuals: e.individuals.iter().filter_map(|i| named(i)).collect(),
                existentials: e.roles.len(),
            });
        } else if !e.individuals.is_empty() {
            // It stays, so it is a class axiom of the reduced ontology.
            return Err("a class axiom names an individual");
        }
    }
    let mut reduced = Reduced::new(Vec::new(), Vec::new(), left, ontology.iter().len())?;
    if owl_dl_core::nesting::nesting_depth(ontology) > MAX_DEPTH {
        return Err("a class expression is nested too deeply");
    }

    let mut skip = left_out.iter().copied().peekable();
    reduced.kept = (ontology.iter().enumerate())
        .filter(|(at, _)| skip.next_if_eq(at).is_none())
        .map(|(_, ac)| ac)
        .collect();
    reduced.declared = (classes.into_iter())
        .map(|c| DeclareClass(c.clone()).into())
        .collect();
    Ok(reduced)
}

/// Panics if conversion reports something else about the two ontologies.
#[cfg(any(debug_assertions, test))]
pub(crate) fn assert_same_diagnostics<A: ForIRI>(full: &SetOntology<A>, reduced: &SetOntology<A>) {
    let of = |o| {
        owl_dl_core::convert::convert_ontology(o).ok().map(|o| {
            (
                o.dropped.clone(),
                owl_dl_core::top_bottom_roles::universal_role_ordinary(&o),
                owl_dl_core::convert::data_case_split_risk(&o),
                o.nonsimple_out_of_profile,
                (
                    o.collapsed_operands.axioms,
                    o.collapsed_operands.vacuous,
                    o.collapsed_operands.class_disjointness,
                ),
            )
        })
    };
    assert_eq!(
        of(full),
        of(reduced),
        "RUSTDL_UNREAD_ROLES changed the diagnostics"
    );
}

/// Milliseconds since `started`.
pub(crate) fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests;
