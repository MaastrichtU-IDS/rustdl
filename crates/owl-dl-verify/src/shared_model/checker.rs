//! The checker: which classes does a candidate interpretation certify?
//!
//! This module is the only part of [`super`] that has to be right. It reads the axioms of the
//! source ontology (`horned-owl` components, not the converted ontology), shares no rule
//! with the construction, and uses nothing the construction says except the candidate
//! interpretation itself.
//!
//! # What is proved
//!
//! Let `O` be the ontology given to [`Checker::new`], and let [`Checker::certify`] return a
//! certificate. Then for every class `C` that [`Certificate::supers`] answers:
//!
//! 1. `C` is satisfiable with respect to `O` (so `O` is consistent);
//! 2. `O` does not entail `C ⊑ D` for any class name `D` of `O` missing from `supers(C)`.
//!
//! Nothing is claimed about a class without an answer, about the classes that *are* in
//! `supers(C)`, or about `O` when the checker refuses.
//!
//! # Proof
//!
//! It is enough that one interpretation `I` satisfies every axiom of `O`: an element `e` in
//! `C` shows 1, and if `e` is not in `D` it shows 2. `supers(C)` is the intersection of the
//! labels of all elements in `C`, so each `D` outside it has such an `e`. Certificates of two
//! interpretations may be combined ([`Certificate::merge`]) because each stands alone.
//!
//! **The interpretation.** The domain is the finite set of candidate elements. A class name
//! holds the elements that carry it as a label. The candidate also gives *base edges*
//! `x -a-> y`, where `a` is a letter (a set of roles that include each other). An edge can be
//! walked both ways: `x -a-> y` also counts as `y -a⁻-> x`. Every role `r`, named or
//! inverse, has a regular language `L(r)` over the letters, and
//!
//! > `(x, y) ∈ rᴵ` iff some walk from `x` to `y` over base edges spells a word of `L(r)`.
//!
//! An individual that occurs in an assertion or in an `ObjectOneOf` (or, when there are
//! rules, is declared or occurs in one) denotes its candidate element; every other
//! declared individual may denote any element.
//!
//! **Role inclusions** (automata lemma). Suppose `L(r₁)·…·L(rₙ) ⊆ L(s)`. If
//! `(x₀, x₁) ∈ r₁ᴵ, …, (xₙ₋₁, xₙ) ∈ rₙᴵ`, the walks concatenate to a walk from `x₀` to `xₙ`
//! that spells a word of the product, hence of `L(s)`: so `r₁ ∘ … ∘ rₙ ⊑ s` holds in `I`,
//! whatever the base edges are. Likewise, if `L(r⁻)` is the set of words of `L(r)` read
//! backwards with inverted letters, then `(r⁻)ᴵ` is the converse of `rᴵ`, because walks can
//! be reversed. [`Checker::new`] decides these language inclusions for *every* inclusion,
//! equivalence, inverse, symmetry and transitivity axiom and for every letter, by a search of
//! the product automaton, and refuses the ontology if one fails. Reflexivity of `r` is
//! `ε ∈ L(r)`. So the automata need not be trusted. The builder aims at the least such
//! languages, which makes `rᴵ` the least relations over the base edges closed under the role
//! axioms; the proof does not need that, only the number of certified classes does.
//!
//! **Class expressions** are evaluated exactly, by structural recursion, into the set of
//! elements they denote ([`Set`]: a list or the complement of a list):
//! - `⊤`, `⊥`, names, `¬`, `⊓`, `⊔`: set operations;
//! - `{a, b, …}`: the elements of these individuals;
//! - `∃r.X`: the elements from which a walk spelling a word of `L(r)` ends in `X`, computed
//!   backwards from `X` × accepting states to the initial state; `∀r.X` is `¬∃r.¬X`;
//! - `≥n r.X`, `∃r.Self`: allowed only when `L(r)` has no word longer than one letter. Then
//!   the `r`-successors of `x` are its neighbours over the one-letter words, and `x` itself if
//!   `ε ∈ L(r)`; distinct ones in `X` are counted. `≤n` is `¬≥(n+1)`, `=n` is both.
//!
//! **Axioms.** For a class inclusion the violating elements are `C ⊓ ¬D`; for an equivalence
//! those in one member and not another; for disjointness those in two different members; the
//! members of an axiom are a set (structural repeats are dropped, as conversion does, #538);
//! a disjoint union is an equivalence with a union, and a disjointness. Domain,
//! range and functionality are inclusions with `∃r.⊤`, `∀r.C` and `≤1 r.⊤`. Irreflexive,
//! asymmetric and disjoint roles (one-letter roles only) are tested on the listed pairs.
//! Class, property and negative property assertions are tested at the elements of their
//! individuals; different individuals must have different elements.
//!
//! **Rules** (SWRL) are read as DL-safe: a variable stands for a named individual of the
//! ontology, one that an axiom, a declaration or a rule names. Anonymous individuals are no
//! values of variables. A rule holds iff every assignment that makes all body atoms true
//! makes all head atoms true; an empty body is true and an empty head is false (SWRL,
//! section 3). Class, object property, same and different individual atoms are evaluated at
//! the elements of the individuals as above, so all of them
//! exactly; a rule with any other atom is refused. The whole space of assignments is
//! searched, skipping only those that a false body atom excludes.
//!
//! **Removing and rechecking.** If elements violate an axiom, they are removed together with
//! every element that reaches them by base edges in the candidate's direction. This is a
//! guess at what can be saved, not an argument: the smaller structure is a new
//! interpretation and is checked from the start, all axioms at all elements. Only a round
//! without any violation yields a certificate. If an asserted individual's element would be
//! removed, nothing is certified.
//!
//! # Fail closed
//!
//! Every `match` over the kinds of source axioms and class expressions is exhaustive, without
//! a wildcard. A kind that is not evaluated exactly makes [`Checker::new`] return a
//! [`Refusal`], and no class is certified. That covers everything about data, `ObjectHasValue`,
//! `SameIndividual`, keys, rules with data atoms, unresolved imports, what the RDF/XML reader
//! could not map, the bottom role, and the universal role
//! except as the right side of an inclusion, where it is true in every interpretation.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;
use std::time::Instant;

use hashbrown::{HashMap, HashSet};
use horned_owl::model::{
    Atom, ClassExpression, Component, ForIRI, IArgument, Individual, ObjectPropertyExpression,
    SubObjectPropertyExpression,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::set_operands::canonical;
use owl_dl_core::top_bottom_roles::{OWL_BOTTOM_OBJECT_PROPERTY, OWL_TOP_OBJECT_PROPERTY};

use super::automata::{BuildError, Inclusion, RoleAutomata, Signed, Work, at};

const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
/// Vocabulary whose terms have a fixed meaning this checker does not implement.
const RESERVED: [&str; 4] = [
    "http://www.w3.org/2002/07/owl#",
    "http://www.w3.org/2000/01/rdf-schema#",
    "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
    "http://www.w3.org/2001/XMLSchema#",
];
/// Deepest class expression accepted (evaluation recurses).
const MAX_NESTING: usize = 200;
/// Evaluated sets are forgotten and recomputed past this many list entries.
const MAX_CACHED: usize = 60_000_000;
/// Entries of one intermediate list, and of the superclass lists of one certificate.
const MAX_ENTRIES: usize = 60_000_000;

/// Why an ontology is not checked at all. No class is certified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// A kind of axiom or class expression that is not evaluated.
    Unsupported(&'static str),
    /// `owl:topObjectProperty` other than as the right side of an inclusion.
    UniversalRole,
    /// The parser left something out, of this kind.
    ParserGap(&'static str),
    /// `owl:bottomObjectProperty`.
    BottomRole,
    /// Another term of the OWL, RDF, RDFS or XSD vocabulary used as a class or role.
    ReservedName(String),
    /// A class expression nested too deeply.
    TooDeep(usize),
    /// The role hierarchy is not regular.
    IrregularRoles,
    /// Too many roles or automaton states.
    RolesTooLarge,
    /// A role axiom does not hold in the automata (a defect of the builder).
    AutomataDisagree(&'static str),
    /// A role with chains or transitivity below it, where a simple role is needed.
    CompositeRole(&'static str),
}

impl From<BuildError> for Refusal {
    fn from(e: BuildError) -> Self {
        match e {
            BuildError::Irregular => Self::IrregularRoles,
            BuildError::TooLarge => Self::RolesTooLarge,
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(kind) => write!(f, "unsupported: {kind}"),
            Self::UniversalRole => write!(f, "owl:topObjectProperty is used"),
            Self::ParserGap(kind) => write!(f, "the parser left something out: {kind}"),
            Self::BottomRole => write!(f, "owl:bottomObjectProperty is used"),
            Self::ReservedName(iri) => write!(f, "reserved name used as a class or role: {iri}"),
            Self::TooDeep(n) => write!(f, "class expressions nested {n} deep"),
            Self::IrregularRoles => write!(f, "the role hierarchy is not regular"),
            Self::RolesTooLarge => write!(f, "too many roles or automaton states"),
            Self::AutomataDisagree(kind) => {
                write!(f, "the role automata do not satisfy an axiom ({kind})")
            }
            Self::CompositeRole(place) => write!(f, "composite role in {place}"),
        }
    }
}

/// Why a candidate certified nothing although the ontology is supported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckFailure {
    /// The candidate refers to a class, role or element it does not have.
    Malformed(&'static str),
    /// Too much memory for intermediate results or for the certificate.
    TooLarge,
    /// The element of an asserted individual is missing from the candidate.
    MissingIndividual,
    /// The element of an asserted individual violates an axiom, or needs one that does.
    IndividualRemoved,
    /// The bound on the steps of the searches for a broken rule was reached.
    RuleBound,
    /// The deadline passed.
    Deadline,
    /// The work bound was reached.
    WorkBound,
    /// The bound on remove-and-recheck rounds was reached.
    RoundBound,
}

impl fmt::Display for CheckFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed(what) => return write!(f, "malformed candidate: {what}"),
            Self::TooLarge => "the checker's memory bound was reached",
            Self::MissingIndividual => "an individual has no element",
            Self::IndividualRemoved => "an individual's element violates an axiom",
            Self::RuleBound => "the bound on work for the rules was reached",
            Self::Deadline => "the deadline passed",
            Self::WorkBound => "the checker's work bound was reached",
            Self::RoundBound => "the bound on recheck rounds was reached",
        })
    }
}

/// An interpretation to be checked. Names are IRIs; a name the ontology does not have is
/// ignored. Nothing about it is trusted: indices out of range make the check fail.
#[derive(Clone, Debug, Default)]
pub struct Candidate {
    pub classes: Vec<String>,
    pub roles: Vec<String>,
    /// The classes of each element, as indices into `classes`.
    pub labels: Vec<Vec<u32>>,
    pub edges: Vec<Edge>,
    /// Individuals (as [`individual_name`] writes them) and their elements.
    pub individuals: Vec<(String, u32)>,
}

/// `from -role-> to`, or `to -role-> from` if `inverse`. `from` is the element that needs
/// the edge: it is removed when `to` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Edge {
    pub from: u32,
    /// Index into [`Candidate::roles`].
    pub role: u32,
    pub inverse: bool,
    pub to: u32,
}

/// The name of an individual in [`Candidate::individuals`]: its IRI, or `_:` and its label.
/// An anonymous individual is an existential variable, so naming an element for it is enough.
pub fn individual_name<A: ForIRI>(i: &Individual<A>) -> String {
    match i {
        Individual::Named(n) => n.0.to_string(),
        Individual::Anonymous(a) => format!("_:{}", &*a.0),
    }
}

/// What one or more checked models show. See the module documentation for the claim.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Certificate {
    /// Per class of the checker: the possible superclasses, sorted, itself included.
    supers: Vec<Option<Vec<u32>>>,
    /// Elements of the final model.
    pub elements: usize,
    /// Base edges of the final model.
    pub edges: usize,
    /// Rounds of checking, the last one without a violation.
    pub rounds: usize,
    /// Elements removed on the way.
    pub removed: usize,
    /// Violations of the first round: axiom kind, number of (axiom, element) pairs.
    pub first_violations: BTreeMap<&'static str, usize>,
    /// The candidate's elements that failed in the first round: a hint for the construction.
    pub first_failing: Vec<u32>,
}

impl Certificate {
    /// The classes that `class` may still be below, itself included; all others are refuted.
    /// `None`: nothing is certified for `class`.
    #[must_use]
    pub fn supers(&self, class: u32) -> Option<&[u32]> {
        self.supers.get(class as usize)?.as_deref()
    }

    /// The number of certified classes.
    #[must_use]
    pub fn certified(&self) -> usize {
        self.supers.iter().flatten().count()
    }

    /// The number of superclasses that are not refuted, over all certified classes.
    #[must_use]
    pub fn unrefuted(&self) -> usize {
        self.supers.iter().flatten().map(Vec::len).sum()
    }

    /// Add what a certificate for the same checker shows.
    pub fn merge(&mut self, other: Self) {
        for (mine, theirs) in self.supers.iter_mut().zip(other.supers) {
            match (mine.as_mut(), theirs) {
                (Some(a), Some(b)) => a.retain(|x| b.binary_search(x).is_ok()),
                (None, theirs) => *mine = theirs,
                (Some(_), None) => {}
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Concept {
    Top,
    Bot,
    Name(u32),
    Not(u32),
    And(Vec<u32>),
    Or(Vec<u32>),
    Some(Signed, u32),
    AtLeast(u64, Signed, u32),
    HasSelf(Signed),
    /// The elements of these individuals.
    OneOf(Vec<u32>),
}

#[derive(Clone, Debug)]
enum Check {
    Sub(u32, u32),
    Equal(Vec<u32>),
    Disjoint(Vec<u32>),
    Irreflexive(Signed),
    Asymmetric(Signed),
    DisjointRoles(Vec<Signed>),
    Instance(u32, u32),
    Related(Signed, u32, u32),
    Unrelated(Signed, u32, u32),
    Different(Vec<u32>),
    Rule(Rule),
}

/// An argument of a rule atom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Term {
    Variable(usize),
    Individual(u32),
}

#[derive(Clone, Debug)]
enum RuleAtom {
    In(u32, Term),
    Related(Signed, Term, Term),
    Same(Term, Term),
    Different(Term, Term),
}

/// Body implies head, for every assignment of named individuals to the variables.
#[derive(Clone, Debug)]
struct Rule {
    variables: usize,
    body: Vec<RuleAtom>,
    head: Vec<RuleAtom>,
}

/// The axioms of one ontology, ready to be tested on candidates.
#[derive(Clone, Debug)]
pub struct Checker {
    classes: Vec<String>,
    class_index: HashMap<String, u32>,
    roles: Vec<String>,
    role_index: HashMap<String, u32>,
    individuals: Vec<String>,
    individual_index: HashMap<String, u32>,
    /// The number of rules read.
    rules: usize,
    concepts: Vec<Concept>,
    concept_index: HashMap<Concept, u32>,
    checks: Vec<(Check, &'static str)>,
    inclusions: Vec<(Inclusion, &'static str)>,
    automata: RoleAutomata,
    deadline: Option<Instant>,
    /// What is left of [`MAX_RULE_STEPS`].
    rule_steps: Cell<u64>,
}

fn intern(names: &mut Vec<String>, index: &mut HashMap<String, u32>, name: &str) -> u32 {
    if let Some(&i) = index.get(name) {
        return i;
    }
    let i = small(names.len());
    names.push(name.to_owned());
    index.insert(name.to_owned(), i);
    i
}

const NO_OPERANDS: Refusal = Refusal::Unsupported("a list without operands");

/// Every role axiom, and the inverse of every letter, on the languages. This is what makes
/// the automata trustworthy (see the module documentation).
pub(super) fn verify_automata(
    m: &RoleAutomata,
    inclusions: &[(Inclusion, &'static str)],
) -> Result<(), Refusal> {
    for (r, &a) in (0u32..).zip(&m.letter) {
        if m.inverse[a as usize] != m.of(r ^ 1) {
            return Err(Refusal::AutomataDisagree("letters"));
        }
    }
    let mut work = Work::full();
    for a in 0..small(m.letters()) {
        if !m.mirrored(a, &mut work)? {
            return Err(Refusal::AutomataDisagree("inverse"));
        }
    }
    for ((word, sup), kind) in inclusions {
        let word: Vec<u32> = word.iter().map(|&r| m.of(r)).collect();
        if !m.contains(&word, m.of(*sup), &mut work)? {
            return Err(Refusal::AutomataDisagree(kind));
        }
    }
    Ok(())
}

fn small(n: usize) -> u32 {
    u32::try_from(n).expect("fewer than 2³² items")
}

fn reserved(iri: &str) -> bool {
    RESERVED.iter().any(|p| iri.starts_with(p))
}

impl Checker {
    /// Read the ontology, or refuse it.
    pub fn new<A: ForIRI>(source: &SetOntology<A>) -> Result<Self, Refusal> {
        let depth = owl_dl_core::nesting::nesting_depth(source);
        if depth > MAX_NESTING {
            return Err(Refusal::TooDeep(depth));
        }
        let mut out = Self {
            classes: Vec::new(),
            class_index: HashMap::new(),
            roles: Vec::new(),
            role_index: HashMap::new(),
            individuals: Vec::new(),
            individual_index: HashMap::new(),
            rules: 0,
            concepts: Vec::new(),
            concept_index: HashMap::new(),
            checks: Vec::new(),
            inclusions: Vec::new(),
            automata: RoleAutomata::default(),
            deadline: None,
            rule_steps: Cell::new(MAX_RULE_STEPS),
        };
        // The source is a hash set: order it, so that every run numbers names alike.
        let mut components: Vec<&Component<A>> = source.iter().map(|c| &c.component).collect();
        components.sort_unstable();
        // Only rules quantify over the declared individuals.
        let rules = components.iter().any(|c| matches!(c, Component::Rule(_)));
        for component in components {
            if let Some((kind, _)) = owl_dl_core::rdf::diagnostic(component) {
                return Err(Refusal::ParserGap(kind));
            }
            if let (true, Component::DeclareNamedIndividual(d)) = (rules, component) {
                out.individual(&Individual::Named(d.0.clone()));
            }
            // Operands of n-ary axioms are a set (#538): structural repeats are dropped, and
            // different expressions that denote the same set are kept.
            match canonical(component) {
                Some(component) => out.read(&component)?,
                None => out.read(component)?,
            }
        }
        let inclusions: Vec<Inclusion> = out.inclusions.iter().map(|z| z.0.clone()).collect();
        out.automata = RoleAutomata::build(out.roles.len(), &inclusions)?;
        verify_automata(&out.automata, &out.inclusions)?;
        out.check_simple_roles()?;
        Ok(out)
    }

    /// The class names of the ontology (without `owl:Thing` and `owl:Nothing`); certificates
    /// use their positions.
    #[must_use]
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// The verified role automata, for the roles with these IRIs in this order.
    pub(super) fn automata<'a>(&self, roles: impl Iterator<Item = &'a str>) -> RoleAutomata {
        self.automata
            .renumbered(roles.map(|iri| self.role_index.get(iri).copied()))
    }

    /// The names of the individuals that need an element.
    pub(super) fn individuals(&self) -> &[String] {
        &self.individuals
    }

    /// The position of a class name.
    #[must_use]
    pub fn class(&self, iri: &str) -> Option<u32> {
        self.class_index.get(iri).copied()
    }

    /// Give up on a candidate once `deadline` has passed.
    pub fn set_deadline(&mut self, deadline: Option<Instant>) {
        self.deadline = deadline;
    }

    /// The number of rules, all of them among the tested axioms.
    #[must_use]
    pub fn rules(&self) -> usize {
        self.rules
    }

    /// The number of axioms tested per candidate, role inclusions not included.
    #[must_use]
    pub fn axioms(&self) -> usize {
        self.checks.len()
    }

    fn concept(&mut self, c: Concept) -> u32 {
        if let Some(&i) = self.concept_index.get(&c) {
            return i;
        }
        let i = small(self.concepts.len());
        self.concepts.push(c.clone());
        self.concept_index.insert(c, i);
        i
    }

    fn class_name(&mut self, iri: &str) -> Result<u32, Refusal> {
        let c = match iri {
            THING => Concept::Top,
            NOTHING => Concept::Bot,
            _ if reserved(iri) => return Err(Refusal::ReservedName(iri.to_owned())),
            _ => Concept::Name(intern(&mut self.classes, &mut self.class_index, iri)),
        };
        Ok(self.concept(c))
    }

    fn role<A: ForIRI>(&mut self, r: &ObjectPropertyExpression<A>) -> Result<Signed, Refusal> {
        let (name, sign) = match r {
            ObjectPropertyExpression::ObjectProperty(p) => (p, 0),
            ObjectPropertyExpression::InverseObjectProperty(p) => (p, 1),
        };
        let iri: &str = &name.0;
        match iri {
            OWL_TOP_OBJECT_PROPERTY => Err(Refusal::UniversalRole),
            OWL_BOTTOM_OBJECT_PROPERTY => Err(Refusal::BottomRole),
            _ if reserved(iri) => Err(Refusal::ReservedName(iri.to_owned())),
            _ => Ok(2 * intern(&mut self.roles, &mut self.role_index, iri) + sign),
        }
    }

    fn individual<A: ForIRI>(&mut self, i: &Individual<A>) -> u32 {
        let name = individual_name(i);
        intern(&mut self.individuals, &mut self.individual_index, &name)
    }

    /// The operands of an n-ary constructor or axiom; OWL has none without operands.
    fn all_of<A: ForIRI>(&mut self, v: &[ClassExpression<A>]) -> Result<Vec<u32>, Refusal> {
        if v.is_empty() {
            return Err(NO_OPERANDS);
        }
        v.iter().map(|c| self.expression(c)).collect()
    }

    fn not(&mut self, c: u32) -> u32 {
        self.concept(Concept::Not(c))
    }

    fn at_most(&mut self, n: u32, r: Signed, c: u32) -> u32 {
        let more = self.concept(Concept::AtLeast(u64::from(n) + 1, r, c));
        self.not(more)
    }

    fn only(&mut self, r: Signed, c: u32) -> u32 {
        let not = self.not(c);
        let some = self.concept(Concept::Some(r, not));
        self.not(some)
    }

    fn expression<A: ForIRI>(&mut self, c: &ClassExpression<A>) -> Result<u32, Refusal> {
        use ClassExpression as E;
        let c = match c {
            E::Class(name) => return self.class_name(&name.0),
            E::ObjectIntersectionOf(v) => Concept::And(self.all_of(v)?),
            E::ObjectUnionOf(v) => Concept::Or(self.all_of(v)?),
            E::ObjectComplementOf(x) => Concept::Not(self.expression(x)?),
            E::ObjectSomeValuesFrom { ope, bce } => {
                Concept::Some(self.role(ope)?, self.expression(bce)?)
            }
            E::ObjectAllValuesFrom { ope, bce } => {
                let (r, x) = (self.role(ope)?, self.expression(bce)?);
                return Ok(self.only(r, x));
            }
            E::ObjectHasSelf(ope) => Concept::HasSelf(self.role(ope)?),
            E::ObjectMinCardinality { n, ope, bce } => {
                Concept::AtLeast(u64::from(*n), self.role(ope)?, self.expression(bce)?)
            }
            E::ObjectMaxCardinality { n, ope, bce } => {
                let (r, x) = (self.role(ope)?, self.expression(bce)?);
                return Ok(self.at_most(*n, r, x));
            }
            E::ObjectExactCardinality { n, ope, bce } => {
                let (r, x) = (self.role(ope)?, self.expression(bce)?);
                let most = self.at_most(*n, r, x);
                let least = self.concept(Concept::AtLeast(u64::from(*n), r, x));
                Concept::And(vec![least, most])
            }
            E::ObjectOneOf(v) if v.is_empty() => return Err(NO_OPERANDS),
            E::ObjectOneOf(v) => Concept::OneOf(v.iter().map(|i| self.individual(i)).collect()),
            E::ObjectHasValue { .. } => return Err(Refusal::Unsupported("ObjectHasValue")),
            E::DataSomeValuesFrom { .. } => return Err(Refusal::Unsupported("DataSomeValuesFrom")),
            E::DataAllValuesFrom { .. } => return Err(Refusal::Unsupported("DataAllValuesFrom")),
            E::DataHasValue { .. } => return Err(Refusal::Unsupported("DataHasValue")),
            E::DataMinCardinality { .. } => return Err(Refusal::Unsupported("DataMinCardinality")),
            E::DataMaxCardinality { .. } => return Err(Refusal::Unsupported("DataMaxCardinality")),
            E::DataExactCardinality { .. } => {
                return Err(Refusal::Unsupported("DataExactCardinality"));
            }
        };
        Ok(self.concept(c))
    }

    fn include(&mut self, word: Vec<Signed>, sup: Signed, kind: &'static str) {
        self.inclusions.push(((word, sup), kind));
    }

    fn sub(&mut self, c: u32, d: u32, kind: &'static str) {
        self.checks.push((Check::Sub(c, d), kind));
    }

    /// One source component. Exhaustive on purpose: a new kind must be decided here.
    fn read<A: ForIRI>(&mut self, component: &Component<A>) -> Result<(), Refusal> {
        use Component as C;
        match component {
            // No effect on the models.
            C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::DeclareAnnotationProperty(_)
            | C::DeclareDataProperty(_)
            | C::DeclareDatatype(_)
            | C::DeclareObjectProperty(_)
            | C::DeclareNamedIndividual(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_) => {}
            // Only makes the name known, so that it can be certified.
            C::DeclareClass(d) => {
                self.class_name(&d.0.0)?;
            }

            C::SubClassOf(ax) => {
                let (c, d) = (self.expression(&ax.sub)?, self.expression(&ax.sup)?);
                self.sub(c, d, "SubClassOf");
            }
            C::EquivalentClasses(ax) => {
                let v = self.all_of(&ax.0)?;
                self.checks.push((Check::Equal(v), "EquivalentClasses"));
            }
            C::DisjointClasses(ax) => {
                let v = self.all_of(&ax.0)?;
                self.checks.push((Check::Disjoint(v), "DisjointClasses"));
            }
            C::DisjointUnion(ax) => {
                let whole = self.class_name(&ax.0.0)?;
                let v = self.all_of(&ax.1)?;
                let union = self.concept(Concept::Or(v.clone()));
                self.checks
                    .push((Check::Equal(vec![whole, union]), "DisjointUnion"));
                self.checks.push((Check::Disjoint(v), "DisjointUnion"));
            }

            C::SubObjectPropertyOf(ax) => {
                let word = match &ax.sub {
                    // An empty chain would mean reflexivity here; OWL has no such axiom.
                    SubObjectPropertyExpression::ObjectPropertyChain(v) if v.is_empty() => {
                        return Err(NO_OPERANDS);
                    }
                    SubObjectPropertyExpression::ObjectPropertyChain(v) => {
                        v.iter().map(|r| self.role(r)).collect::<Result<_, _>>()?
                    }
                    SubObjectPropertyExpression::ObjectPropertyExpression(r) => {
                        vec![self.role(r)?]
                    }
                };
                match self.role(&ax.sup) {
                    // `r ⊑ owl:topObjectProperty` holds in every interpretation.
                    Err(Refusal::UniversalRole) => {}
                    sup => self.include(word, sup?, "SubObjectPropertyOf"),
                }
            }
            C::EquivalentObjectProperties(ax) => {
                let v: Vec<Signed> =
                    ax.0.iter()
                        .map(|r| self.role(r))
                        .collect::<Result<_, _>>()?;
                for w in v.windows(2) {
                    self.include(vec![w[0]], w[1], "EquivalentObjectProperties");
                    self.include(vec![w[1]], w[0], "EquivalentObjectProperties");
                }
            }
            C::InverseObjectProperties(ax) => {
                let r = self.role(&ObjectPropertyExpression::ObjectProperty(ax.0.clone()))?;
                let s = self.role(&ObjectPropertyExpression::ObjectProperty(ax.1.clone()))?;
                self.include(vec![r], s ^ 1, "InverseObjectProperties");
                self.include(vec![s ^ 1], r, "InverseObjectProperties");
            }
            C::SymmetricObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.include(vec![r], r ^ 1, "SymmetricObjectProperty");
            }
            C::TransitiveObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.include(vec![r, r], r, "TransitiveObjectProperty");
            }
            C::ReflexiveObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.include(vec![], r, "ReflexiveObjectProperty");
            }
            C::DisjointObjectProperties(ax) => {
                let v =
                    ax.0.iter()
                        .map(|r| self.role(r))
                        .collect::<Result<_, _>>()?;
                self.checks
                    .push((Check::DisjointRoles(v), "DisjointObjectProperties"));
            }
            C::IrreflexiveObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.checks
                    .push((Check::Irreflexive(r), "IrreflexiveObjectProperty"));
            }
            C::AsymmetricObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.checks
                    .push((Check::Asymmetric(r), "AsymmetricObjectProperty"));
            }
            C::FunctionalObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.functional(r, "FunctionalObjectProperty");
            }
            C::InverseFunctionalObjectProperty(ax) => {
                let r = self.role(&ax.0)?;
                self.functional(r ^ 1, "InverseFunctionalObjectProperty");
            }
            C::ObjectPropertyDomain(ax) => {
                let (r, c) = (self.role(&ax.ope)?, self.expression(&ax.ce)?);
                let top = self.concept(Concept::Top);
                let some = self.concept(Concept::Some(r, top));
                self.sub(some, c, "ObjectPropertyDomain");
            }
            C::ObjectPropertyRange(ax) => {
                let (r, c) = (self.role(&ax.ope)?, self.expression(&ax.ce)?);
                let top = self.concept(Concept::Top);
                let only = self.only(r, c);
                self.sub(top, only, "ObjectPropertyRange");
            }

            C::DifferentIndividuals(ax) => {
                let v = ax.0.iter().map(|i| self.individual(i)).collect();
                self.checks
                    .push((Check::Different(v), "DifferentIndividuals"));
            }
            C::ClassAssertion(ax) => {
                let (c, i) = (self.expression(&ax.ce)?, self.individual(&ax.i));
                self.checks.push((Check::Instance(i, c), "ClassAssertion"));
            }
            C::ObjectPropertyAssertion(ax) => {
                let r = self.role(&ax.ope)?;
                let (x, y) = (self.individual(&ax.from), self.individual(&ax.to));
                self.checks
                    .push((Check::Related(r, x, y), "ObjectPropertyAssertion"));
            }
            C::NegativeObjectPropertyAssertion(ax) => {
                let r = self.role(&ax.ope)?;
                let (x, y) = (self.individual(&ax.from), self.individual(&ax.to));
                self.checks
                    .push((Check::Unrelated(r, x, y), "NegativeObjectPropertyAssertion"));
            }

            C::Import(_) => return Err(Refusal::Unsupported("Import")),
            C::SameIndividual(_) => return Err(Refusal::Unsupported("SameIndividual")),
            C::HasKey(_) => return Err(Refusal::Unsupported("HasKey")),
            C::Rule(ax) => {
                let mut variables = Vec::new();
                let body = self.atoms(&ax.body, &mut variables)?;
                let head = self.atoms(&ax.head, &mut variables)?;
                let variables = variables.len();
                let rule = Rule {
                    variables,
                    body,
                    head,
                };
                self.rules += 1;
                self.checks.push((Check::Rule(rule), "DLSafeRule"));
            }
            C::SubDataPropertyOf(_) => return Err(Refusal::Unsupported("SubDataPropertyOf")),
            C::EquivalentDataProperties(_) => {
                return Err(Refusal::Unsupported("EquivalentDataProperties"));
            }
            C::DisjointDataProperties(_) => {
                return Err(Refusal::Unsupported("DisjointDataProperties"));
            }
            C::DataPropertyDomain(_) => return Err(Refusal::Unsupported("DataPropertyDomain")),
            C::DataPropertyRange(_) => return Err(Refusal::Unsupported("DataPropertyRange")),
            C::FunctionalDataProperty(_) => {
                return Err(Refusal::Unsupported("FunctionalDataProperty"));
            }
            C::DatatypeDefinition(_) => return Err(Refusal::Unsupported("DatatypeDefinition")),
            C::DataPropertyAssertion(_) => {
                return Err(Refusal::Unsupported("DataPropertyAssertion"));
            }
            C::NegativeDataPropertyAssertion(_) => {
                return Err(Refusal::Unsupported("NegativeDataPropertyAssertion"));
            }
        }
        Ok(())
    }

    /// Rule atoms. Exhaustive on purpose, like [`Self::read`]. `variables`: those of the
    /// rule so far.
    fn atoms<A: ForIRI>(
        &mut self,
        atoms: &[Atom<A>],
        variables: &mut Vec<String>,
    ) -> Result<Vec<RuleAtom>, Refusal> {
        let mut term = |out: &mut Self, arg: &IArgument<A>| match arg {
            IArgument::Individual(i) => Term::Individual(out.individual(i)),
            IArgument::Variable(v) => {
                let name: &str = &v.0;
                Term::Variable(variables.iter().position(|w| w == name).unwrap_or_else(|| {
                    variables.push(name.to_owned());
                    variables.len() - 1
                }))
            }
        };
        let mut out = Vec::new();
        for atom in atoms {
            out.push(match atom {
                Atom::ClassAtom { pred, arg } => {
                    RuleAtom::In(self.expression(pred)?, term(self, arg))
                }
                Atom::ObjectPropertyAtom { pred, args } => {
                    let r = self.role(pred)?;
                    RuleAtom::Related(r, term(self, &args.0), term(self, &args.1))
                }
                Atom::SameIndividualAtom(x, y) => RuleAtom::Same(term(self, x), term(self, y)),
                Atom::DifferentIndividualsAtom(x, y) => {
                    RuleAtom::Different(term(self, x), term(self, y))
                }
                Atom::BuiltInAtom { .. } => return Err(Refusal::Unsupported("BuiltInAtom")),
                Atom::DataPropertyAtom { .. } => {
                    return Err(Refusal::Unsupported("DataPropertyAtom"));
                }
                Atom::DataRangeAtom { .. } => return Err(Refusal::Unsupported("DataRangeAtom")),
            });
        }
        Ok(out)
    }

    fn functional(&mut self, r: Signed, kind: &'static str) {
        let top = self.concept(Concept::Top);
        let one = self.at_most(1, r, top);
        self.sub(top, one, kind);
    }

    fn check_simple_roles(&self) -> Result<(), Refusal> {
        let simple = |r: Signed, place| {
            let short = self.automata.short_words(self.automata.of(r)).is_some();
            short.then_some(()).ok_or(Refusal::CompositeRole(place))
        };
        for c in &self.concepts {
            match c {
                Concept::AtLeast(_, r, _) => simple(*r, "a number restriction")?,
                Concept::HasSelf(r) => simple(*r, "ObjectHasSelf")?,
                Concept::Top
                | Concept::Bot
                | Concept::Name(_)
                | Concept::Not(_)
                | Concept::And(_)
                | Concept::Or(_)
                | Concept::OneOf(_)
                | Concept::Some(..) => {}
            }
        }
        for (check, kind) in &self.checks {
            match check {
                Check::Irreflexive(r) | Check::Asymmetric(r) => simple(*r, kind)?,
                Check::DisjointRoles(v) => {
                    for &r in v {
                        simple(r, kind)?;
                    }
                }
                Check::Sub(..)
                | Check::Equal(_)
                | Check::Disjoint(_)
                | Check::Instance(..)
                | Check::Related(..)
                | Check::Unrelated(..)
                | Check::Different(_)
                | Check::Rule(_) => {}
            }
        }
        Ok(())
    }

    /// Test `candidate`, removing what fails until the rest is a model. `max_work` bounds the
    /// steps of the evaluation (counted, so a run is reproducible), `max_rounds` the rounds.
    pub fn certify(
        &self,
        candidate: &Candidate,
        max_work: u64,
        max_rounds: usize,
    ) -> Result<Certificate, CheckFailure> {
        self.settle(candidate, max_work, max_rounds).map(|z| z.1)
    }

    /// The model that is left, and what it certifies.
    fn settle(
        &self,
        candidate: &Candidate,
        max_work: u64,
        max_rounds: usize,
    ) -> Result<(Model<'_>, Certificate), CheckFailure> {
        let mut model = Model::new(self, candidate)?;
        let mut work = Steps::new(self, max_work);
        let mut out = Certificate {
            supers: Vec::new(),
            elements: 0,
            edges: 0,
            rounds: 0,
            removed: 0,
            first_violations: BTreeMap::new(),
            first_failing: Vec::new(),
        };
        loop {
            if out.rounds == max_rounds {
                return Err(CheckFailure::RoundBound);
            }
            out.rounds += 1;
            let found = model.violations(&mut work)?;
            if found.axioms.is_empty() {
                break;
            }
            if std::env::var_os("O1066_DEBUG").is_some() {
                eprintln!("== round {} size {}", out.rounds, model.size);
                let mut ax = found.axioms.clone();
                ax.sort_by_key(|z| std::cmp::Reverse(z.1));
                for &(check, n) in ax.iter().take(25) {
                    eprintln!("  {n} x {:?}", self.checks[check as usize]);
                }
                for (e, _) in found.elements.iter().enumerate().filter(|z| *z.1).take(4) {
                    let l: Vec<&str> = model.labels[e]
                        .iter()
                        .map(|&c| self.classes[c as usize].rsplit('/').next().unwrap_or(""))
                        .collect();
                    eprintln!("  at {e}: {l:?}");
                    for &(x, r, y) in model.edges.iter().filter(|z| z.0 as usize == e || z.2 as usize == e).take(40) {
                        eprintln!("     {x} -{}{}-> {y}", self.roles[(r / 2) as usize].rsplit('/').next().unwrap_or(""), if r % 2 == 1 { "^-" } else { "" });
                    }
                }
            }
            if out.rounds == 1 {
                let failing = (0u32..).zip(&found.elements).filter(|z| *z.1);
                out.first_failing = failing.map(|z| z.0).collect();
                for &(check, n) in &found.axioms {
                    *out.first_violations
                        .entry(self.checks[check as usize].1)
                        .or_default() += n;
                }
            }
            let before = model.size;
            model = model.without(&found.elements)?;
            out.removed += before - model.size;
        }
        out.elements = model.size;
        out.edges = model.edges.len();
        out.supers = model.supers(&mut work)?;
        Ok((model, out))
    }
}

/// Access for the tests that compare with an independent evaluation.
#[cfg(test)]
impl Checker {
    /// The kinds of axioms that fail in `candidate` as it is, and the elements where they do.
    pub(super) fn failing(
        &self,
        candidate: &Candidate,
    ) -> Result<(std::collections::BTreeSet<&'static str>, Vec<bool>), CheckFailure> {
        let model = Model::new(self, candidate)?;
        let found = model.violations(&mut Steps::new(self, u64::MAX))?;
        let kinds = found.axioms.iter().map(|z| self.checks[z.0 as usize].1);
        Ok((kinds.collect(), found.elements))
    }

    /// The model behind the certificate of `candidate`.
    pub(super) fn final_model(&self, candidate: &Candidate) -> Result<Candidate, CheckFailure> {
        let model = self.settle(candidate, u64::MAX, usize::MAX)?.0;
        Ok(Candidate {
            classes: self.classes.clone(),
            roles: self.roles.clone(),
            edges: model
                .edges
                .iter()
                .map(|&(from, r, to)| Edge {
                    from,
                    role: r / 2,
                    inverse: r % 2 == 1,
                    to,
                })
                .collect(),
            individuals: self
                .individuals
                .iter()
                .cloned()
                .zip(model.individuals.iter().copied())
                .collect(),
            labels: model.labels,
        })
    }
}

/// A set of elements: the listed ones, or all but the listed ones. Lists are sorted.
#[derive(Clone, Debug)]
struct Set {
    outside: bool,
    list: Rc<Vec<u32>>,
}

impl Set {
    fn of(list: Vec<u32>) -> Self {
        let list = Rc::new(list);
        Self {
            outside: false,
            list,
        }
    }

    fn not(&self) -> Self {
        Self {
            outside: !self.outside,
            list: Rc::clone(&self.list),
        }
    }

    fn all() -> Self {
        Self::of(Vec::new()).not()
    }

    fn has(&self, e: u32) -> bool {
        self.list.binary_search(&e).is_ok() != self.outside
    }

    fn and(&self, other: &Self) -> Self {
        let pick =
            |a: &Self, b: &Self| Self::of(a.list.iter().copied().filter(|&e| b.has(e)).collect());
        match (self.outside, other.outside) {
            (false, false) if other.list.len() < self.list.len() => pick(other, self),
            (false, _) => pick(self, other),
            (true, false) => pick(other, self),
            (true, true) => {
                let mut list = [&self.list[..], &other.list[..]].concat();
                list.sort_unstable();
                list.dedup();
                Self::of(list).not()
            }
        }
    }

    fn or(&self, other: &Self) -> Self {
        self.not().and(&other.not()).not()
    }

    /// The members, given the number of elements.
    fn members(&self, size: usize) -> Vec<u32> {
        if self.outside {
            let mut skip = self.list.iter().copied().peekable();
            (0..small(size))
                .filter(|&e| skip.next_if_eq(&e).is_none())
                .collect()
        } else {
            self.list.to_vec()
        }
    }
}

/// A candidate read against a checker's names.
struct Model<'a> {
    checker: &'a Checker,
    size: usize,
    /// The sorted classes of each element.
    labels: Vec<Vec<u32>>,
    edges: Vec<(u32, Signed, u32)>,
    /// The element of each individual that occurs in an assertion.
    individuals: Vec<u32>,
    /// The sorted elements of each class.
    members: Vec<Set>,
    /// At `y`: `(a, x)` for every step `x -a-> y`, edges walked both ways; sorted.
    into: Vec<Vec<(u32, u32)>>,
}

/// Every index of the candidate is in range. Everything after this relies on it: an
/// individual outside the domain would satisfy each complement.
fn well_formed(candidate: &Candidate) -> Result<(), CheckFailure> {
    let below = |i: u32, n: usize| (i as usize) < n;
    let size = candidate.labels.len();
    let mut labels = candidate.labels.iter().flatten();
    let mut individuals = candidate.individuals.iter();
    if u32::try_from(size).is_err() {
        Err(CheckFailure::TooLarge)
    } else if !labels.all(|&c| below(c, candidate.classes.len())) {
        Err(CheckFailure::Malformed("a label outside the class list"))
    } else if !candidate
        .edges
        .iter()
        .all(|e| below(e.role, candidate.roles.len()))
    {
        Err(CheckFailure::Malformed("an edge outside the role list"))
    } else if !candidate
        .edges
        .iter()
        .all(|e| below(e.from, size) && below(e.to, size))
    {
        Err(CheckFailure::Malformed("an edge outside the domain"))
    } else if !individuals.all(|z| below(z.1, size)) {
        Err(CheckFailure::Malformed("an individual outside the domain"))
    } else {
        Ok(())
    }
}

/// Where axioms fail. Per element, not per pair, so its size is bounded.
struct Violations {
    /// Each violated axiom with the number of failures found, in order.
    axioms: Vec<(u32, usize)>,
    /// Whether some axiom fails at the element.
    elements: Vec<bool>,
}

/// Steps between two looks at the clock: well under a millisecond's worth.
const STEPS_PER_LOOK: u64 = 1 << 14;
/// Steps of the searches for a broken rule, over all candidates of a checker: about a
/// second. The assignments of a rule whose variables nothing joins are a power of the number of
/// individuals, and such a rule costs as much for the next candidate.
const MAX_RULE_STEPS: u64 = 1 << 24;

/// The steps left for a candidate, and the deadline.
struct Steps<'a> {
    left: u64,
    /// Steps until the next look at the clock.
    look: u64,
    checker: &'a Checker,
}

impl<'a> Steps<'a> {
    fn new(checker: &'a Checker, left: u64) -> Self {
        Self {
            left,
            look: 0,
            checker,
        }
    }

    fn spend(&mut self, steps: usize) -> Result<(), CheckFailure> {
        let steps = steps as u64;
        self.left = self
            .left
            .checked_sub(steps)
            .ok_or(CheckFailure::WorkBound)?;
        if let Some(look) = self.look.checked_sub(steps) {
            self.look = look;
            return Ok(());
        }
        self.look = STEPS_PER_LOOK;
        if self.checker.deadline.is_some_and(|d| Instant::now() >= d) {
            return Err(CheckFailure::Deadline);
        }
        Ok(())
    }

    /// [`Self::spend`] on the search for a broken rule.
    fn spend_on_rule(&mut self, steps: usize) -> Result<(), CheckFailure> {
        let left = &self.checker.rule_steps;
        // What does not fit empties it, so that the next candidate fails at once.
        let rest = left.get().checked_sub(steps as u64);
        left.set(rest.unwrap_or(0));
        rest.ok_or(CheckFailure::RuleBound)?;
        self.spend(steps)
    }
}

struct Evaluation {
    sets: Vec<Option<Set>>,
    cached: usize,
    seen: Vec<u64>,
}

impl<'a> Model<'a> {
    fn new(checker: &'a Checker, candidate: &Candidate) -> Result<Self, CheckFailure> {
        well_formed(candidate)?;
        let classes: Vec<Option<u32>> = candidate
            .classes
            .iter()
            .map(|iri| checker.class_index.get(iri).copied())
            .collect();
        let roles: Vec<Option<u32>> = candidate
            .roles
            .iter()
            .map(|iri| checker.role_index.get(iri).copied())
            .collect();
        let labels = candidate
            .labels
            .iter()
            .map(|v| {
                let mut v: Vec<u32> = v.iter().filter_map(|&c| classes[c as usize]).collect();
                v.sort_unstable();
                v.dedup();
                v
            })
            .collect();
        let edges = candidate
            .edges
            .iter()
            .filter_map(|e| {
                let role = 2 * roles[e.role as usize]? + u32::from(e.inverse);
                Some((e.from, role, e.to))
            })
            .collect();
        let mut individuals = vec![None; checker.individuals.len()];
        for (name, e) in &candidate.individuals {
            if let Some(&i) = checker.individual_index.get(name) {
                individuals[i as usize] = Some(*e);
            }
        }
        let individuals = individuals
            .into_iter()
            .collect::<Option<Vec<u32>>>()
            .ok_or(CheckFailure::MissingIndividual)?;
        Ok(Self::assemble(checker, labels, edges, individuals))
    }

    fn assemble(
        checker: &'a Checker,
        labels: Vec<Vec<u32>>,
        edges: Vec<(u32, Signed, u32)>,
        individuals: Vec<u32>,
    ) -> Self {
        let size = labels.len();
        let mut members = vec![Vec::new(); checker.classes.len()];
        for (e, label) in (0u32..).zip(&labels) {
            for &c in label {
                members[c as usize].push(e);
            }
        }
        let m = &checker.automata;
        let mut into = vec![Vec::new(); size];
        for &(x, r, y) in &edges {
            into[y as usize].push((m.of(r), x));
            into[x as usize].push((m.of(r ^ 1), y));
        }
        for list in &mut into {
            list.sort_unstable();
            list.dedup();
        }
        Self {
            checker,
            size,
            labels,
            edges,
            individuals,
            members: members.into_iter().map(Set::of).collect(),
            into,
        }
    }

    /// The structure left when `bad` and every element that reaches it by base edges go.
    fn without(self, bad: &[bool]) -> Result<Self, CheckFailure> {
        let mut needed_by = vec![Vec::new(); self.size];
        for &(x, _, y) in &self.edges {
            needed_by[y as usize].push(x);
        }
        let mut gone = vec![false; self.size];
        let mut stack: Vec<u32> = (0u32..).zip(bad).filter(|z| *z.1).map(|z| z.0).collect();
        while let Some(e) = stack.pop() {
            if !std::mem::replace(&mut gone[e as usize], true) {
                stack.extend(&needed_by[e as usize]);
            }
        }
        let mut fresh = 0;
        let number: Vec<Option<u32>> = gone
            .iter()
            .map(|&g| {
                (!g).then(|| {
                    fresh += 1;
                    fresh - 1
                })
            })
            .collect();
        let individuals = self
            .individuals
            .iter()
            .map(|&e| number[e as usize])
            .collect::<Option<Vec<u32>>>()
            .ok_or(CheckFailure::IndividualRemoved)?;
        let labels = self
            .labels
            .into_iter()
            .zip(&gone)
            .filter_map(|(v, &g)| (!g).then_some(v))
            .collect();
        let edges = self
            .edges
            .iter()
            .filter_map(|&(x, r, y)| Some((number[x as usize]?, r, number[y as usize]?)))
            .collect();
        Ok(Self::assemble(self.checker, labels, edges, individuals))
    }

    /// Every axiom that fails, and where; none iff this is a model.
    fn violations(&self, work: &mut Steps<'_>) -> Result<Violations, CheckFailure> {
        let mut out = Violations {
            axioms: Vec::new(),
            elements: vec![false; self.size],
        };
        let mut ev = Evaluation {
            sets: vec![None; self.checker.concepts.len()],
            cached: 0,
            seen: Vec::new(),
        };
        for (i, (check, _)) in (0u32..).zip(&self.checker.checks) {
            work.spend(1)?;
            let bad = self.failures(&mut ev, check, work)?;
            if !bad.is_empty() {
                out.axioms.push((i, bad.len()));
                for e in bad {
                    out.elements[e as usize] = true;
                }
            }
        }
        Ok(out)
    }

    /// The elements at which one axiom fails, possibly repeated.
    fn failures(
        &self,
        ev: &mut Evaluation,
        check: &Check,
        work: &mut Steps<'_>,
    ) -> Result<Vec<u32>, CheckFailure> {
        let mut bad = Vec::new();
        match check {
            Check::Sub(c, d) => {
                let sub = self.evaluate(ev, *c, work)?;
                let sup = self.evaluate(ev, *d, work)?;
                work.spend(sub.list.len() + sup.list.len())?;
                bad = sub.and(&sup.not()).members(self.size);
            }
            Check::Equal(v) => {
                for w in v.windows(2) {
                    let a = self.evaluate(ev, w[0], work)?;
                    let b = self.evaluate(ev, w[1], work)?;
                    work.spend(a.list.len() + b.list.len())?;
                    bad.extend(a.and(&b.not()).members(self.size));
                    bad.extend(b.and(&a.not()).members(self.size));
                }
            }
            Check::Disjoint(v) => {
                let mut earlier = Set::of(Vec::new());
                for &c in v {
                    let set = self.evaluate(ev, c, work)?;
                    work.spend(earlier.list.len() + set.list.len())?;
                    bad.extend(earlier.and(&set).members(self.size));
                    earlier = earlier.or(&set);
                }
            }
            Check::Irreflexive(r) => {
                let pairs = self.pairs(*r, &Set::all(), work)?;
                bad.extend(pairs.iter().filter(|p| p.0 == p.1).map(|p| p.0));
            }
            Check::Asymmetric(r) => {
                let pairs = self.pairs(*r, &Set::all(), work)?;
                let back = |p: &&(u32, u32)| pairs.binary_search(&(p.1, p.0)).is_ok();
                bad.extend(pairs.iter().filter(back).map(|p| p.0));
            }
            Check::DisjointRoles(v) => {
                // The pairs of every earlier member, whatever the number of members.
                let mut earlier: HashSet<(u32, u32)> = HashSet::new();
                for &r in v {
                    let pairs = self.pairs(r, &Set::all(), work)?;
                    bad.extend(pairs.iter().filter(|p| earlier.contains(*p)).map(|p| p.0));
                    earlier.extend(pairs);
                    bounded(earlier.len())?;
                }
            }
            Check::Instance(x, c) => {
                let e = self.individuals[*x as usize];
                if !self.evaluate(ev, *c, work)?.has(e) {
                    bad.push(e);
                }
            }
            Check::Related(r, x, y) | Check::Unrelated(r, x, y) => {
                let (x, y) = (self.individuals[*x as usize], self.individuals[*y as usize]);
                let related = self.some(ev, *r, &Set::of(vec![y]), work)?.has(x);
                if related != matches!(check, Check::Related(..)) {
                    bad.push(x);
                }
            }
            Check::Different(v) => {
                let mut earlier = HashSet::new();
                for &x in v {
                    let e = self.individuals[x as usize];
                    if !earlier.insert(e) {
                        bad.push(e);
                    }
                }
            }
            Check::Rule(rule) => bad = self.broken_rule(ev, rule, work)?,
        }
        Ok(bad)
    }

    /// The elements of an assignment that breaks the rule; none iff the rule holds.
    fn broken_rule(
        &self,
        ev: &mut Evaluation,
        rule: &Rule,
        work: &mut Steps<'_>,
    ) -> Result<Vec<u32>, CheckFailure> {
        let mut all: Vec<u32> = self.individuals.clone();
        all.sort_unstable();
        all.dedup();
        let named = self.checker.individuals.iter().zip(&self.individuals);
        let named = named.filter(|(name, _)| !name.starts_with("_:"));
        let mut named: Vec<u32> = named.map(|z| *z.1).collect();
        named.sort_unstable();
        named.dedup();
        // Each atom's extension over the elements of individuals.
        let mut extend = |atoms: &[RuleAtom]| -> Result<Vec<Extension>, CheckFailure> {
            let extension = |atom: &RuleAtom| {
                Ok(match *atom {
                    RuleAtom::In(c, _) => Extension::Set(self.evaluate(ev, c, work)?),
                    RuleAtom::Related(r, ..) => {
                        let (mut from, mut to) = (HashMap::new(), HashMap::new());
                        for &y in &all {
                            let sources = self.some(ev, r, &Set::of(vec![y]), work)?;
                            for &x in all.iter().filter(|&&x| sources.has(x)) {
                                from.entry(x).or_insert_with(Vec::new).push(y);
                                to.entry(y).or_insert_with(Vec::new).push(x);
                            }
                            work.spend(all.len())?;
                        }
                        Extension::Pairs { from, to }
                    }
                    RuleAtom::Same(..) => Extension::Identity(true),
                    RuleAtom::Different(..) => Extension::Identity(false),
                })
            };
            atoms.iter().map(extension).collect()
        };
        let search = RuleSearch {
            rule,
            individuals: &self.individuals,
            body: extend(&rule.body)?,
            head: extend(&rule.head)?,
            named,
        };
        let mut values = vec![None; rule.variables];
        if !search.breaks(&mut values, work)? {
            return Ok(Vec::new());
        }
        let terms = rule.body.iter().chain(&rule.head).flat_map(RuleAtom::terms);
        let mut bad: Vec<u32> = terms.filter_map(|t| search.value(t, &values)).collect();
        if bad.is_empty() {
            // A rule without arguments fails everywhere.
            bad = Set::all().members(self.size);
        }
        Ok(bad)
    }

    /// The elements in concept `c`.
    fn evaluate(
        &self,
        ev: &mut Evaluation,
        c: u32,
        work: &mut Steps<'_>,
    ) -> Result<Set, CheckFailure> {
        if let Some(set) = &ev.sets[c as usize] {
            return Ok(set.clone());
        }
        let set = match &self.checker.concepts[c as usize] {
            Concept::Top | Concept::AtLeast(0, _, _) => Set::all(),
            Concept::Bot => Set::of(Vec::new()),
            Concept::OneOf(v) => {
                work.spend(v.len())?;
                let mut list: Vec<u32> = v.iter().map(|&i| self.individuals[i as usize]).collect();
                list.sort_unstable();
                list.dedup();
                Set::of(list)
            }
            Concept::Name(a) => return Ok(self.members[*a as usize].clone()),
            Concept::Not(x) => return Ok(self.evaluate(ev, *x, work)?.not()),
            Concept::And(v) => {
                let mut set = Set::all();
                for &x in v {
                    set = set.and(&self.evaluate(ev, x, work)?);
                    work.spend(set.list.len())?;
                }
                set
            }
            Concept::Or(v) => {
                let mut set = Set::of(Vec::new());
                for &x in v {
                    set = set.or(&self.evaluate(ev, x, work)?);
                    work.spend(set.list.len())?;
                }
                set
            }
            Concept::Some(r, x) => {
                let x = self.evaluate(ev, *x, work)?;
                self.some(ev, *r, &x, work)?
            }
            Concept::AtLeast(n, r, x) => {
                let x = self.evaluate(ev, *x, work)?;
                let pairs = self.pairs(*r, &x, work)?;
                let runs = pairs.chunk_by(|p, q| p.0 == q.0);
                Set::of(
                    runs.filter(|run| run.len() as u64 >= *n)
                        .map(|run| run[0].0)
                        .collect(),
                )
            }
            Concept::HasSelf(r) => {
                let mut pairs = self.pairs(*r, &Set::all(), work)?;
                pairs.retain(|p| p.0 == p.1);
                Set::of(pairs.into_iter().map(|p| p.0).collect())
            }
        };
        work.spend(1 + set.list.len())?;
        ev.cached += set.list.len();
        if ev.cached > MAX_CACHED {
            ev.sets.fill(None);
            ev.cached = set.list.len();
        }
        ev.sets[c as usize] = Some(set.clone());
        Ok(set)
    }

    /// `∃r.X`: backwards from `X` in accepting states to the initial state.
    #[allow(clippy::many_single_char_names)]
    fn some(
        &self,
        ev: &mut Evaluation,
        r: Signed,
        x: &Set,
        work: &mut Steps<'_>,
    ) -> Result<Set, CheckFailure> {
        let m = &self.checker.automata;
        let a = m.of(r);
        let states = m.states(a);
        let width = states.len();
        // Before anything is allocated: a bit per element and state.
        bounded(self.size.saturating_mul(width) / 32)?;
        let slot = |e: u32, q: u32| e as usize * width + (q - states.start) as usize;
        ev.seen
            .resize(ev.seen.len().max((self.size * width).div_ceil(64)), 0);
        let accepting: Vec<u32> = states.clone().filter(|&q| m.accepts[q as usize]).collect();
        // `visited` doubles as the queue and as the list of bits to clear.
        let mut visited: Vec<(u32, u32)> = Vec::new();
        let targets = x.members(self.size);
        let products = targets.len().saturating_mul(accepting.len());
        work.spend(targets.len().max(products))?;
        bounded(products)?;
        for e in targets {
            for &q in &accepting {
                mark(&mut ev.seen, slot(e, q));
                visited.push((e, q));
            }
        }
        let mut next = 0;
        let mut spent = Ok(());
        while let Some(&(y, q)) = visited.get(next) {
            next += 1;
            let into = &self.into[y as usize];
            let prev = &m.prev[q as usize];
            // Both lists are sorted by letter: look the longer one up from the shorter one.
            spent = work.spend(1 + prev.len().min(into.len()));
            spent = spent.and_then(|()| bounded(visited.len()));
            if spent.is_err() {
                break;
            }
            let mut visit = |z: u32, p: u32| {
                if mark(&mut ev.seen, slot(z, p)) {
                    visited.push((z, p));
                }
            };
            if into.len() < prev.len() {
                for &(l, z) in into {
                    for &(_, p) in at(prev, l) {
                        visit(z, p);
                    }
                }
            } else {
                for &(l, p) in prev {
                    for &(_, z) in at(into, l) {
                        visit(z, p);
                    }
                }
            }
        }
        let start = m.start[a as usize];
        let mut found = Vec::new();
        for &(e, q) in &visited {
            let i = slot(e, q);
            ev.seen[i / 64] &= !(1 << (i % 64));
            if q == start {
                found.push(e);
            }
        }
        spent?;
        found.sort_unstable();
        Ok(Set::of(found))
    }

    /// The pairs `(x, y)` of a role without long words, `y` in `to`; sorted, distinct.
    fn pairs(
        &self,
        r: Signed,
        to: &Set,
        work: &mut Steps<'_>,
    ) -> Result<Vec<(u32, u32)>, CheckFailure> {
        let m = &self.checker.automata;
        let (empty, letters) = m
            .short_words(m.of(r))
            .expect("Checker::new refuses composite roles here");
        let mut out = Vec::new();
        for y in to.members(self.size) {
            if empty {
                out.push((y, y));
            }
            for &l in &letters {
                out.extend(at(&self.into[y as usize], l).iter().map(|&(_, x)| (x, y)));
            }
            work.spend(1 + letters.len())?;
            bounded(out.len())?;
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// Per class: the classes that all its elements share.
    fn supers(&self, work: &mut Steps<'_>) -> Result<Vec<Option<Vec<u32>>>, CheckFailure> {
        let mut out: Vec<Option<Vec<u32>>> = vec![None; self.checker.classes.len()];
        let mut entries = 0;
        for label in &self.labels {
            for &c in label {
                match &mut out[c as usize] {
                    Some(v) => {
                        work.spend(v.len())?;
                        entries -= v.len();
                        v.retain(|d| label.binary_search(d).is_ok());
                        entries += v.len();
                    }
                    none => {
                        work.spend(label.len())?;
                        entries += label.len();
                        bounded(entries)?;
                        *none = Some(label.clone());
                    }
                }
            }
        }
        Ok(out)
    }
}

impl RuleAtom {
    fn terms(&self) -> Vec<Term> {
        match *self {
            Self::In(_, x) => vec![x],
            Self::Related(_, x, y) | Self::Same(x, y) | Self::Different(x, y) => vec![x, y],
        }
    }
}

/// What a rule atom's predicate holds of, over the elements of individuals. `from[x]` lists
/// the `y` of the pairs `(x, y)`, `to[y]` the `x`; sorted.
enum Extension {
    Set(Set),
    Pairs {
        from: HashMap<u32, Vec<u32>>,
        to: HashMap<u32, Vec<u32>>,
    },
    Identity(bool),
}

/// The search for an assignment that makes the body true and the head false.
struct RuleSearch<'a> {
    rule: &'a Rule,
    individuals: &'a [u32],
    body: Vec<Extension>,
    head: Vec<Extension>,
    /// The elements a variable can stand for.
    named: Vec<u32>,
}

impl RuleSearch<'_> {
    fn value(&self, t: Term, values: &[Option<u32>]) -> Option<u32> {
        match t {
            Term::Variable(v) => values[v],
            Term::Individual(i) => Some(self.individuals[i as usize]),
        }
    }

    /// `None` while an argument has no value.
    fn holds(&self, atom: &RuleAtom, ext: &Extension, values: &[Option<u32>]) -> Option<bool> {
        let mut args = atom.terms().into_iter().map(|t| self.value(t, values));
        let x = args.next()??;
        Some(match ext {
            Extension::Set(set) => set.has(x),
            Extension::Pairs { from, .. } => {
                let y = args.next()??;
                from.get(&x).is_some_and(|v| v.binary_search(&y).is_ok())
            }
            Extension::Identity(same) => (args.next()?? == x) == *same,
        })
    }

    fn breaks(
        &self,
        values: &mut Vec<Option<u32>>,
        work: &mut Steps<'_>,
    ) -> Result<bool, CheckFailure> {
        let body = self.rule.body.iter().zip(&self.body);
        work.spend_on_rule(1 + self.rule.body.len())?;
        if body
            .clone()
            .any(|(atom, ext)| self.holds(atom, ext, values) == Some(false))
        {
            return Ok(false);
        }
        let Some(first) = values.iter().position(Option::is_none) else {
            let head = self.rule.head.iter().zip(&self.head);
            let mut head = head.map(|(atom, ext)| self.holds(atom, ext, values));
            return Ok(self.rule.head.is_empty() || head.any(|h| h != Some(true)));
        };
        // A variable next to a value, if there is one: its atom leaves few choices.
        let mut next = (first, &self.named[..]);
        for (atom, ext) in body {
            let (RuleAtom::Related(_, x, y), Extension::Pairs { from, to }) = (atom, ext) else {
                continue;
            };
            let choices = |t: Term, other: Term, list: &'_ HashMap<u32, Vec<u32>>| match t {
                Term::Variable(v) if values[v].is_none() => {
                    let other = self.value(other, values)?;
                    Some((v, list.get(&other).map_or(0, Vec::len)))
                }
                Term::Variable(_) | Term::Individual(_) => None,
            };
            for (t, other, list) in [(*y, *x, from), (*x, *y, to)] {
                if let Some((v, n)) = choices(t, other, list)
                    && n < next.1.len()
                {
                    let other = self.value(other, values).expect("it has a value");
                    next = (v, list.get(&other).map_or(&[], Vec::as_slice));
                }
            }
        }
        let (v, choices) = next;
        work.spend_on_rule(choices.len())?;
        for &e in choices {
            if self.named.binary_search(&e).is_err() {
                continue;
            }
            values[v] = Some(e);
            if self.breaks(values, work)? {
                return Ok(true);
            }
        }
        values[v] = None;
        Ok(false)
    }
}

fn mark(bits: &mut [u64], i: usize) -> bool {
    let (word, bit) = (&mut bits[i / 64], 1 << (i % 64));
    let new = *word & bit == 0;
    *word |= bit;
    new
}

fn bounded(entries: usize) -> Result<(), CheckFailure> {
    (entries <= MAX_ENTRIES)
        .then_some(())
        .ok_or(CheckFailure::TooLarge)
}
