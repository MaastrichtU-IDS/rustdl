//! [`InternalOntology`] — the workspace's in-memory representation of an OWL
//! ontology after conversion from `horned-owl`.
//!
//! Design choice (advisor-reviewed Phase 0): the container is **faithful**, not
//! pre-normalized. `EquivalentClasses`, `DisjointUnion`, and other multi-way
//! axioms are kept as first-class variants here; decomposition to atomic
//! `SubClassOf` form is a Phase 1 normalization pass, not a parse-time
//! concern. This preserves source-axiom semantics and lets the normalizer
//! own the choice of how to break them apart.

use crate::ConceptPool;
use crate::DroppedAxioms;
use crate::Vocabulary;
use crate::ir::{ClassId, ConceptId, IndividualId, Role, RoleId};

/// A sub-role *expression* on the LHS of a `SubObjectPropertyOf` axiom.
///
/// The chain variant supports SROIQ's `R₁ ∘ ... ∘ Rₙ ⊑ S` axioms. The
/// converter accepts chains now so they survive into the IR; the reasoner
/// will error on them until Phase 5 lands the automaton machinery.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum SubRolePath {
    Role(Role),
    Chain(Vec<Role>),
}

/// An OWL axiom in our internal representation.
///
/// Variants are kept faithful to the source: multi-way axioms like
/// `EquivalentClasses` are not exploded into pairwise `SubClassOf` here —
/// that's normalization (Phase 1). Concept-level isomorphic encodings
/// (`ObjectHasValue` → `Some-of-Nominal`, `ObjectExactCardinality` →
/// `Min ⊓ Max`) happen during conversion because our IR has no direct
/// counterpart for those source constructors.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub enum Axiom {
    // --- TBox ---
    SubClassOf {
        sub: ConceptId,
        sup: ConceptId,
    },
    EquivalentClasses(Vec<ConceptId>),
    DisjointClasses(Vec<ConceptId>),
    DisjointUnion {
        class: ClassId,
        members: Vec<ConceptId>,
    },

    // --- RBox ---
    SubObjectPropertyOf {
        sub: SubRolePath,
        sup: Role,
    },
    EquivalentObjectProperties(Vec<Role>),
    DisjointObjectProperties(Vec<Role>),
    InverseObjectProperties(Role, Role),
    ObjectPropertyDomain {
        role: Role,
        domain: ConceptId,
    },
    ObjectPropertyRange {
        role: Role,
        range: ConceptId,
    },
    TransitiveRole(Role),
    SymmetricRole(Role),
    AsymmetricRole(Role),
    ReflexiveRole(Role),
    IrreflexiveRole(Role),
    FunctionalRole(Role),
    InverseFunctionalRole(Role),

    // --- ABox ---
    ClassAssertion {
        class: ConceptId,
        individual: IndividualId,
    },
    ObjectPropertyAssertion {
        role: Role,
        subject: IndividualId,
        object: IndividualId,
    },
    NegativeObjectPropertyAssertion {
        role: Role,
        subject: IndividualId,
        object: IndividualId,
    },
    SameIndividual(Vec<IndividualId>),
    DifferentIndividuals(Vec<IndividualId>),

    // --- Declarations ---
    DeclareClass(ClassId),
    DeclareObjectProperty(RoleId),
    DeclareNamedIndividual(IndividualId),
}

/// The in-memory ontology produced by conversion.
///
/// Holds the IRI vocabulary, the concept pool (so all `ConceptId`s in
/// `axioms` are valid in `concepts`), and the axiom list in source order.
/// The role hierarchy and other derived structures are computed in Phase 1.
#[derive(Default, Clone, Debug)]
pub struct InternalOntology {
    pub vocabulary: Vocabulary,
    pub concepts: ConceptPool,
    pub axioms: Vec<Axiom>,
    /// Axioms dropped during conversion (issue #43), tallied by diagnostic
    /// kind. Empty for a fully-supported ontology — the refactor that
    /// introduced this field is inert (produces the identical `axioms` set)
    /// when nothing is dropped.
    pub dropped: DroppedAxioms,
    /// Axioms that conversion added because the OWL 2 Direct Semantics makes them
    /// hold in every interpretation, not because the source states them (#539,
    /// `top_bottom_roles`): `∃owl:bottomObjectProperty.⊤ ⊑ ⊥`, the same for
    /// `owl:bottomDataProperty`, and `⊤ ⊑ ⊥` when a universal role is told empty or
    /// negatively asserted. Each one is also in `axioms`. A surface that reports or
    /// cites the SOURCE's axioms must not present these as the user's: `prove` leaves
    /// them out of its axiom count and labels them, `prove --json` lists them under
    /// `builtin_axioms`, and `verify-el` labels a violation on one. (`verify-el`'s
    /// `axioms_checked` is a count of IR axioms checked against the model, built-ins
    /// included, like every other derived axiom conversion adds.) `convert_back` writes
    /// them as ordinary axioms; re-converting its output would fold them into the
    /// source's (it has no non-test caller today). Empty unless the source mentions
    /// `owl:bottomObjectProperty` / `owl:bottomDataProperty`, or tells a universal role
    /// empty, or negates an assertion on one.
    pub builtin: Vec<Axiom>,
    /// #543 (S+F): for a built-in that holds only GIVEN a source axiom (a fold of a
    /// universal-role use licensed by a `ClassAssertion`, an `ObjectPropertyDomain` /
    /// `Range`, an `IrreflexiveRole` / `AsymmetricRole` or a
    /// `DisjointObjectProperties`), the pair (built-in, licensing source axioms): the
    /// axiom itself, or a `ClassAssertion` with the told `SubClassOf` /
    /// `EquivalentClasses` path from its class. A surface citing the built-in cites those
    /// axioms with it, so a step is never credited to "OWL semantics" alone when user
    /// axioms are responsible. One licence per built-in: the first one found, though
    /// other source axioms may license it too. A built-in with no entry holds in every
    /// interpretation.
    pub builtin_licenses: Vec<(Axiom, Vec<Axiom>)>,
    /// #543 (S+F): how many axioms the universal-role fold added (`unlowered`'s
    /// `universal_role_folds`; the zero-fold check of the no-sweep argument reads it).
    pub universal_role_folds: usize,
    /// #692: source axioms that restrict a non-simple role outside OWL 2 DL
    /// (`nonsimple::flag_out_of_profile_uses`; `≤0` excluded), counted before any drop.
    /// Non-zero voids every completeness guarantee: the saturator does not merge on a
    /// non-simple functional role (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`), and with
    /// `RUSTDL_NONSIMPLE_DROP=1` the axioms are dropped.
    pub nonsimple_out_of_profile: usize,
    /// #589: data keys (`DKey` classes) that may need reasoning by cases. A key that
    /// is not a single value and that meets another key of the same value space
    /// without a seeded `⊑` edge into it: the engines treat keys as atoms, so the
    /// value-level case split this pair can need (`∃d.{1,2}` against `hasValue(d,1)`
    /// and `hasValue(d,2)`) is never made. Coarse in the safe direction: role- and
    /// polarity-blind, and "meets" is assumed wherever it is not decided. Set by
    /// `seed_dkey_subsumptions`; 0 when it did not run (a conversion cut, which voids
    /// completeness on its own).
    pub dkey_split_risk_keys: usize,
    /// #538: n-ary axioms whose repeated operands were collapsed while reading (their
    /// operands are a set). Kept apart from `dropped`: no content is lost under the set
    /// reading. Repeated members of class disjointness axioms withhold the classification
    /// guarantee because list readers infer that those members are empty.
    pub collapsed_operands: crate::CollapsedOperands,
    /// #645: axioms the data-capacity fold rewrote (`seed_dkey_subsumptions`): a data count
    /// that the property's range cannot meet (`≥n d` with more than the range's `m`
    /// values) became `⊥`, and one it always meets (`≤k d` with `k ≥ m`) became `⊤`. Each
    /// entry keeps the axiom as converted and the axioms the fold relied on, so a
    /// surface that cites source axioms (`prove`) can cite them for the folded form.
    pub capacity_folds: Vec<CapacityFold>,
    /// #613: the wedge clausifier's complex-disjointness mode for THIS ontology,
    /// overriding `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` when `Some`. The reasoner's
    /// two-tier run (#613) clausifies one copy without the #600 fallback (`Some(false)`,
    /// main's weaker clause set) and one with it (`Some(true)`); `None` reads the flag.
    pub complex_disjoint: Option<bool>,
    /// What conversion did with the SWRL rules. The axioms of the applied ones are in
    /// `axioms`, over names under [`crate::rules::RULE_IRI_PREFIX`].
    pub rules: crate::rules::RuleSummary,
    /// The ontology converted without its rules, when rules were applied and cannot change a
    /// class subsumption unless they make the ontology inconsistent (no nominal in the `TBox`
    /// but in a harmless listing, no universal role; see [`crate::rules`]). `classify` and the
    /// named class queries answer from it once the ontology with the rules has passed the
    /// consistency check. Read it through [`Self::beside_rules`] or
    /// [`Self::beside_rules_for`].
    pub beside: Option<std::sync::Arc<InternalOntology>>,
    /// Classes whose own superclasses `beside` may miss.
    pub beside_except: Vec<ClassId>,
    /// The applied SWRL rules, to be checked on a model of the ontology without them.
    pub rule_check: Option<std::sync::Arc<crate::rules::RuleCheck>>,
    /// #915: which roles lead to data values, on which no axiom about `owl:Thing` holds.
    pub values: std::sync::Arc<crate::ValueSort>,
    /// What this ontology has less than the one the user gave.
    pub left_out: LeftOut,
}

/// What `RUSTDL_UNREAD_ROLES` left out of an ontology. Limits that follow the size of an ontology add
/// it, so that the rest does not reach one where the whole would not. Zero otherwise.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Restrictions `∃r.F`, nested ones included.
    pub existentials: usize,
    /// Individuals that occur nowhere else.
    pub individuals: usize,
    /// When a trusted model of the consistency wedge is checked on the main tableau.
    pub check_consistency: CheckConsistency,
}

/// When to check a model of the consistency wedge that would be trusted otherwise. The whole ontology
/// may get that check because of an axiom that was left out (#661), and the rest must not claim less.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CheckConsistency {
    /// Not because of what was left out.
    #[default]
    No,
    /// If a node of it is in one of these classes: `A` of the axioms `A ⊑ ∃r.F` left out. If none is,
    /// those axioms do nothing in the wedge, which then makes the same graph of the whole.
    IfPresent(std::sync::Arc<[ClassId]>),
    Yes,
}

/// #645: one axiom the data-capacity fold rewrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapacityFold {
    /// The axiom as stored after the fold (before the later in-place rewrites).
    pub folded: Axiom,
    /// The axiom as converted, before the fold.
    pub original: Axiom,
    /// The axioms the fold relied on: the range axiom that bounds the property, and the
    /// property inclusions from the counted property up to the ranged one. Empty when
    /// the count's own filter alone bounds it (`≥3 d.{1,2}`).
    pub premises: Vec<Axiom>,
}

impl InternalOntology {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The ontology without its rules, if that has the same class subsumptions, provided this
    /// one is consistent.
    #[must_use]
    pub fn beside_rules(&self) -> Option<&std::sync::Arc<Self>> {
        self.beside
            .as_ref()
            .filter(|_| self.beside_except.is_empty())
    }

    /// As [`Self::beside_rules`], for the superclasses (and satisfiability) of `sub` alone.
    /// `None` stands for `⊤` or `⊥`.
    #[must_use]
    pub fn beside_rules_for(&self, sub: Option<ClassId>) -> Option<&std::sync::Arc<Self>> {
        self.beside
            .as_ref()
            .filter(|_| sub.is_none_or(|c| !self.beside_except.contains(&c)))
    }

    #[must_use]
    pub fn num_axioms(&self) -> usize {
        self.axioms.len()
    }
}
