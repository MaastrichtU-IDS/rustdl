//! #671 PR 2: the rewrite. It replaces every `∀` over a non-simple role with a run of the
//! role's automaton, one edge per step (Horrocks, Kutz and Sattler 2006, §4). PR 3 wires it
//! into the wedge behind `RUSTDL_NONSIMPLE_ENCODE` ([`super::encode_enabled`], default on since PR 5);
//! PR 4 wires the tableau.
//!
//! **The contract.** After [`encode`] with [`Marker::Applied`], in the NNF of every axiom
//! (read as `⊤ ⊑ ¬sub ⊔ sup`):
//! - a `∀` over a non-simple role occurs only as a state transition `X^q ⊑ ∀s.X^{q'}`;
//! - no `∃` (or `≥1`) over a non-simple role occurs negatively.
//!
//! Positive `∃R.C` and `≥n R.C` over a non-simple role are left as they are: a fresh direct
//! edge is a sound and complete witness. `ObjectPropertyDomain` / `ObjectPropertyRange` over
//! a letter of `R`'s automaton are kept too, since an engine applies them per edge (see
//! [`Encoder::domain`]).
//!
//! **The positions.**
//! - Positive `∀R.C` becomes `X⁰_{R,C}`, with `X^q ⊑ ∀s.X^{q'}` per transition and
//!   `X^q ⊑ C` per final state.
//! - Negative `∃R.C` becomes `Y_{R,C}`, with `C ⊑ ∀R⁻.Y_{R,C}` (encoded with `B_{R⁻}`).
//! - An `EquivalentClasses` or `DisjointUnion` member that would need a name read both ways
//!   is split into its two `SubClassOf` halves instead (#671 PR 5): `A ≡ C` becomes `A ⊑ C⁺`
//!   and `C⁻ ⊑ A`, so it uses only the two rules above. This is what `HermiT` does for every
//!   equivalence. A both-ways name cost a reasoner either way: a `∀` one adds
//!   `⊤ ⊑ Z ⊔ ∃R.¬C`, a disjunction at every node, where the input's own reverse half is
//!   absorbed on the member's other conjuncts; an `∃` one adds `Z ⊑ ∃R.C`, which builds a
//!   fresh witness at every node the back run reaches. Members that need no name keep their
//!   equivalence, so definitions stay definitions.
//! - In a position still read both ways (`≤` qualifiers, and the qualifier of a negative
//!   `≥ n` with `n ≥ 2`, which is `≤ n-1` in NNF), `∃R.C` and `∀R.C` become an exact name `Z`:
//!   - `Z ⊑ ∃R.C⁺` and `C⁻ ⊑ ∀R⁻.Z` for `∃`;
//!   - `Z ⊑ ∀R.C⁺` (encoded) and `⊤ ⊑ Z ⊔ ∃R.¬C⁻` for `∀`.
//!
//! **Why this is sound.** A model of the original extends to a model of the encoding: give
//! `X^q` the meaning `∀L_q.C` (`L_q` the words from `q` to a final state), `Y` the meaning
//! `∃R.C` and `Z` its concept. Under that reading every rewritten concept has the original's
//! extension, and every added axiom holds. The finite-model property test in `tests.rs`
//! checks exactly this. The other direction (no misses) needs the fresh names to occur only
//! with the polarity their side axioms bound: states positively, `Y` negatively. The
//! invariant check in the same file pins that.
//!
//! **The id contract.** Fresh classes are appended after every class the input has, so
//! `[0, num_user_classes)` is the input's classes and nothing else changes: no role or
//! individual is added, so the clausifier's nominal base moves only by the fresh classes,
//! and every consumer must read it from the same [`Encoded`]. "Is this a user class" is
//! [`Encoded::is_user_class`], a boundary compare. The IRI prefix [`FRESH_PREFIX`] is
//! for printing only.
//!
//! **What is not rewritten.** Only `axioms` is. `builtin`, `builtin_licenses` and
//! `capacity_folds` are provenance: they cite axioms as the conversion wrote them, for
//! `prove` and `verify-el`, so they keep describing the input. In an encoded ontology the
//! `InternalOntology` invariant "each built-in is also in `axioms`" therefore does not hold
//! when a built-in mentions a rewritten concept; read provenance from the input, not from
//! [`Encoded::ontology`] (Fable's review of #679, F4).

use std::borrow::Cow;
use std::collections::HashMap;

use crate::ir::{ClassId, ConceptExpr, ConceptId, IndividualId, Role, RoleId};
use crate::ontology::{Axiom, InternalOntology};
use crate::{ConceptPool, Vocabulary};

use super::{AUX_ROLE_PREFIX, Comp, Fallback, Nfa, RBoxAnalysis, id, max_added_axioms, signed};

/// The IRI prefix of the classes [`encode`] adds (printing only; see the id contract).
pub const FRESH_PREFIX: &str = "urn:rustdl-nfa:";

/// What [`encode`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Marker {
    /// Every `∀` over a non-simple role is a state run.
    Applied,
    /// No named role is non-simple; the ontology is unchanged.
    NotNeeded,
    /// The ontology is unchanged, for this reason.
    Fallback(Fallback),
    /// The caller did not ask for the encoding ([`Encoded::disabled`]): the ontology is
    /// unchanged and no analysis ran.
    Disabled,
}

/// The intended meaning of one fresh class (the model extension in the module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fresh {
    /// State `state` of component `comp`'s automaton over `filler` (rewritten positively):
    /// `∀L_state.filler`.
    State {
        comp: Comp,
        filler: ConceptId,
        state: u32,
    },
    /// `Y`: `∃comp.filler`, `filler` rewritten negatively.
    Exists { comp: Comp, filler: ConceptId },
    /// `Z`: exactly the input concept `expr` (an id of the input's pool, which the encoded
    /// pool extends).
    Exact { expr: ConceptId },
    /// `N_R`, the probe marker of `role`: empty in the intended model.
    ProbeMarker { role: RoleId },
}

/// The state family `property_values`' entailment probe uses for `¬R(a, b)` (§3, M5):
/// assert `marker(b)` and `initial(a)`; a clash means `R(a, b)` is entailed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbeFamily {
    /// `N_R`.
    pub marker: ClassId,
    /// `X⁰` of `∀R.¬N_R`.
    pub initial: ClassId,
}

/// Counts of what [`encode`] added.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EncodeStats {
    /// State families (one per `(component, filler)`).
    pub families: usize,
    /// State classes over every family.
    pub state_classes: usize,
    /// `Y` names.
    pub exists_names: usize,
    /// `Z` names.
    pub exact_names: usize,
    /// `EquivalentClasses` and `DisjointUnion` axioms split into `SubClassOf` halves because a
    /// member would have needed a `Z` (#671 PR 5).
    pub split_axioms: usize,
    /// Domain axioms, and back runs from `⊤`, written on first letters.
    pub domains_on_letters: usize,
    /// Range axioms moved to last letters.
    pub ranges_on_letters: usize,
    /// Universal states (`⊤ ⊑ X⁰`): a range, or a back run from `⊤` (a domain, a `Y` or `Z`
    /// over `∃R.⊤`), where the letter rule is not sound.
    pub universal_states: usize,
    /// `N_R` probe families.
    pub probe_families: usize,
    /// Axioms added over the input's (side axioms and lowered negative assertions); capped by
    /// [`max_added_axioms`](super::max_added_axioms).
    pub added_axioms: usize,
    /// Transitions whose letter has only auxiliary roles (expected 0; a chain leg
    /// reconstruction gap if not).
    pub aux_letters: usize,
}

/// An ontology after [`encode`]. Constructible only by [`encode`], [`encode_with`],
/// [`encode_ref`] and [`Encoded::disabled`], so a function taking `&Encoded` cannot be handed
/// an ontology that skipped the decision. It borrows its input unless the encoding applied.
#[derive(Clone, Debug)]
pub struct Encoded<'a> {
    ontology: Cow<'a, InternalOntology>,
    marker: Marker,
    num_user_classes: usize,
    analysis: Option<RBoxAnalysis>,
    fresh: Vec<Fresh>,
    probes: HashMap<RoleId, ProbeFamily>,
    stats: EncodeStats,
}

impl<'a> Encoded<'a> {
    /// `o` as it is, with [`Marker::Disabled`]: for a caller whose flag is off.
    #[must_use]
    pub fn disabled(o: &'a InternalOntology) -> Self {
        Self {
            ontology: Cow::Borrowed(o),
            marker: Marker::Disabled,
            num_user_classes: o.vocabulary.num_classes(),
            analysis: None,
            fresh: Vec::new(),
            probes: HashMap::new(),
            stats: EncodeStats::default(),
        }
    }

    /// The encoded ontology (the input itself unless [`Marker::Applied`]). Only its `axioms`
    /// are rewritten; `builtin`, `builtin_licenses` and `capacity_folds` describe the input
    /// (see the module doc).
    #[must_use]
    pub fn ontology(&self) -> &InternalOntology {
        &self.ontology
    }

    /// The ontology alone (a copy only when it borrowed one).
    #[must_use]
    pub fn into_ontology(self) -> InternalOntology {
        self.ontology.into_owned()
    }

    /// This encoding, owning its ontology (a copy only when it borrowed one).
    #[must_use]
    pub fn into_owned(self) -> Encoded<'static> {
        Encoded {
            ontology: Cow::Owned(self.ontology.into_owned()),
            marker: self.marker,
            num_user_classes: self.num_user_classes,
            analysis: self.analysis,
            fresh: self.fresh,
            probes: self.probes,
            stats: self.stats,
        }
    }

    /// When the encoding applied, remove transitivity and property chains (length ≥ 2), as
    /// `HermiT` does: every `∀` that read their edges is now a state run, one edge at a time.
    /// Sub-role axioms stay, since the letters are read through them. Returns how many
    /// axioms were removed (0 unless [`Marker::Applied`]).
    ///
    /// A chain also gives edges between named individuals; with the chains gone only the
    /// encoded `∀` sees them. So this is for an engine that reads edges through `∀` alone
    /// (the wedge), not for one that answers role-assertion queries from its edges.
    pub fn drop_chains(&mut self) -> usize {
        if self.marker != Marker::Applied {
            return 0;
        }
        drop_chain_axioms(&mut self.ontology.to_mut().axioms)
    }

    /// Whether the encoding applied with the per-query retry's minimised automata (#674).
    #[must_use]
    pub fn minimised(&self) -> bool {
        self.marker == Marker::Applied && self.analysis.as_ref().is_some_and(|a| a.minimised)
    }

    /// Whether `ax` is `⊤ ⊑ X` with `X` a state class: one of the encoding's universal states,
    /// put where a range or a `∃R.⊤` domain cannot go on letters (#674).
    #[must_use]
    pub fn is_universal_state_axiom(&self, ax: &Axiom) -> bool {
        let Axiom::SubClassOf { sub, sup } = ax else {
            return false;
        };
        let pool = &self.ontology.concepts;
        *pool.get(*sub) == ConceptExpr::Top
            && matches!(pool.get(*sup), ConceptExpr::Atomic(c)
                if matches!(self.fresh(*c), Some(Fresh::State { .. })))
    }

    /// Whether `r` is non-simple (always false without an analysis).
    #[must_use]
    pub fn is_non_simple(&self, r: Role) -> bool {
        self.analysis.as_ref().is_some_and(|a| a.is_non_simple(r))
    }

    /// What [`encode`] did.
    #[must_use]
    pub const fn marker(&self) -> Marker {
        self.marker
    }

    /// The number of classes the input had: every class below it is the input's.
    #[must_use]
    pub const fn num_user_classes(&self) -> usize {
        self.num_user_classes
    }

    /// Whether `c` is one of the input's classes (the boundary compare of the id contract).
    #[must_use]
    pub fn is_user_class(&self, c: ClassId) -> bool {
        (c.index() as usize) < self.num_user_classes
    }

    /// The intended meaning of a fresh class, `None` for an input class.
    #[must_use]
    pub fn fresh(&self, c: ClassId) -> Option<Fresh> {
        (c.index() as usize)
            .checked_sub(self.num_user_classes)
            .and_then(|k| self.fresh.get(k).copied())
    }

    /// The analysis the encoding was built from (`None` when [`Marker::Disabled`]).
    #[must_use]
    pub const fn analysis(&self) -> Option<&RBoxAnalysis> {
        self.analysis.as_ref()
    }

    /// The probe family for `¬R(a, b)`, `R` named and non-simple and used in an object
    /// property assertion. An inverse `R⁻(a, b)` is `R(b, a)`.
    #[must_use]
    pub fn probe(&self, role: RoleId) -> Option<ProbeFamily> {
        self.probes.get(&role).copied()
    }

    /// What was added.
    #[must_use]
    pub const fn stats(&self) -> EncodeStats {
        self.stats
    }
}

/// Remove `TransitiveObjectProperty` and property chains of length ≥ 2 from `axioms`; returns
/// how many. Only sound next to an applied encoding (see [`Encoded::drop_chains`]).
pub fn drop_chain_axioms(axioms: &mut Vec<Axiom>) -> usize {
    use crate::ontology::SubRolePath;
    let before = axioms.len();
    axioms.retain(|ax| match ax {
        Axiom::TransitiveRole(_) => false,
        Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(p),
            ..
        } => p.len() < 2,
        _ => true,
    });
    before - axioms.len()
}

/// The one lowering of `NegativeObjectPropertyAssertion(R a b)`: `{a} ⊑ ∀R.¬{b}`; this is
/// its right side. The tableau's `collect_abox` (as a label of `a`) and the consistency
/// wedge's `inject_wedge_abox_coverage` (as a GCI) read it, and [`encode`] applies it
/// (encoded) for a non-simple `R`, so the three cannot drift apart. It interns only
/// `{b}`, `¬{b}` and the `∀`, in that order, as both callers did before.
pub fn negative_assertion_filler(
    pool: &mut ConceptPool,
    role: Role,
    object: IndividualId,
) -> ConceptId {
    let target = pool.nominal(object);
    let not_target = pool.not(target);
    pool.all(role, not_target)
}

/// Encode `o` with the default caps.
#[must_use]
pub fn encode(o: InternalOntology) -> Encoded<'static> {
    let analysis = RBoxAnalysis::build(&o);
    encode_with(o, analysis)
}

/// Encode `o` with an analysis already built from it, and the default output cap.
#[must_use]
pub fn encode_with(o: InternalOntology, analysis: RBoxAnalysis) -> Encoded<'static> {
    let num_user_classes = o.vocabulary.num_classes();
    let (marker, parts) = encode_parts(&o, &analysis, max_added_axioms());
    assemble(Cow::Owned(o), marker, num_user_classes, analysis, parts)
}

/// Encode a borrowed `o` with the default caps and the given output cap. The result borrows
/// `o` unless the encoding applied, so a caller pays for a copy only then.
#[must_use]
pub fn encode_ref(o: &InternalOntology, output_cap: usize) -> Encoded<'_> {
    let analysis = RBoxAnalysis::build(o);
    let (marker, parts) = encode_parts(o, &analysis, output_cap);
    assemble(
        Cow::Borrowed(o),
        marker,
        o.vocabulary.num_classes(),
        analysis,
        parts,
    )
}

/// What an applied encoding produced.
struct Parts {
    o: InternalOntology,
    fresh: Vec<Fresh>,
    probes: HashMap<RoleId, ProbeFamily>,
    stats: EncodeStats,
}

/// The marker, and the encoding when it applied. The encoder works on a copy, so an output
/// past `output_cap` falls back with the input untouched (F2).
fn encode_parts(
    o: &InternalOntology,
    analysis: &RBoxAnalysis,
    output_cap: usize,
) -> (Marker, Option<Parts>) {
    let marker = match analysis.fallback() {
        Some(f) => Marker::Fallback(f),
        None if analysis.non_simple_roles == 0 => Marker::NotNeeded,
        None => Marker::Applied,
    };
    if marker != Marker::Applied {
        return (marker, None);
    }
    let mut enc = Encoder::new(o.clone(), analysis, output_cap);
    if !enc.run() {
        return (Marker::Fallback(Fallback::OutputCap), None);
    }
    let Encoder {
        o,
        fresh,
        probes,
        stats,
        ..
    } = enc;
    (
        marker,
        Some(Parts {
            o,
            fresh,
            probes,
            stats,
        }),
    )
}

/// `unchanged` is the input; it is dropped when the encoding applied.
fn assemble(
    unchanged: Cow<'_, InternalOntology>,
    marker: Marker,
    num_user_classes: usize,
    analysis: RBoxAnalysis,
    parts: Option<Parts>,
) -> Encoded<'_> {
    match parts {
        None => Encoded {
            ontology: unchanged,
            marker,
            num_user_classes,
            analysis: Some(analysis),
            fresh: Vec::new(),
            probes: HashMap::new(),
            stats: EncodeStats::default(),
        },
        Some(p) => Encoded {
            ontology: Cow::Owned(p.o),
            marker,
            num_user_classes,
            analysis: Some(analysis),
            fresh: p.fresh,
            probes: p.probes,
            stats: p.stats,
        },
    }
}

/// The polarity of a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Pol {
    Pos,
    Neg,
    Both,
}

impl Pol {
    const fn flip(self) -> Self {
        match self {
            Self::Pos => Self::Neg,
            Self::Neg => Self::Pos,
            Self::Both => Self::Both,
        }
    }
}

struct Encoder<'a> {
    o: InternalOntology,
    a: &'a RBoxAnalysis,
    /// One role per component: named before inverse, user before auxiliary.
    reps: Vec<Option<Role>>,
    aux_comp: Vec<bool>,
    num_user_classes: usize,
    memo: HashMap<(ConceptId, Pol), ConceptId>,
    /// [`Self::needs_exact`]'s answers.
    needs_memo: HashMap<(ConceptId, Pol), bool>,
    /// `(component, filler)` → the family's classes, by state.
    families: HashMap<(Comp, ConceptId), Vec<ClassId>>,
    exists: HashMap<(Comp, ConceptId), ClassId>,
    exact: HashMap<ConceptId, ClassId>,
    fresh: Vec<Fresh>,
    probes: HashMap<RoleId, ProbeFamily>,
    side: Vec<Axiom>,
    stats: EncodeStats,
    /// [`EncodeStats::added_axioms`] past this stops the run (F2).
    output_cap: usize,
}

impl<'a> Encoder<'a> {
    fn new(o: InternalOntology, a: &'a RBoxAnalysis, output_cap: usize) -> Self {
        let nc = a.components.len();
        let mut reps: Vec<Option<Role>> = vec![None; nc];
        let mut best: Vec<(bool, bool, usize)> = vec![(true, true, usize::MAX); nc];
        let mut aux_comp = vec![true; nc];
        for i in 0..o.vocabulary.num_roles() {
            let rid = RoleId::new(id(i));
            let aux = o.vocabulary.role_iri(rid).starts_with(AUX_ROLE_PREFIX);
            for r in [Role::Named(rid), Role::Inverse(rid)] {
                let c = a.components.of(r) as usize;
                let rank = (aux, r.is_inverse(), signed(r));
                if rank < best[c] {
                    best[c] = rank;
                    reps[c] = Some(r);
                }
                if !aux {
                    aux_comp[c] = false;
                }
            }
        }
        let num_user_classes = o.vocabulary.num_classes();
        Self {
            o,
            a,
            reps,
            aux_comp,
            num_user_classes,
            memo: HashMap::new(),
            needs_memo: HashMap::new(),
            families: HashMap::new(),
            exists: HashMap::new(),
            exact: HashMap::new(),
            fresh: Vec::new(),
            probes: HashMap::new(),
            side: Vec::new(),
            stats: EncodeStats::default(),
            output_cap,
        }
    }

    /// Rewrite every axiom. `false` when the output passed the cap: the caller then drops the
    /// half-built copy.
    fn run(&mut self) -> bool {
        let axioms = std::mem::take(&mut self.o.axioms);
        let n_in = axioms.len();
        let mut out = Vec::with_capacity(n_in);
        let mut assertion_roles: Vec<RoleId> = Vec::new();
        for (k, ax) in axioms.into_iter().enumerate() {
            self.axiom(ax, &mut out, &mut assertion_roles);
            // Output so far over input so far. A domain over an empty language writes
            // nothing, hence the saturation.
            self.stats.added_axioms = (out.len() + self.side.len()).saturating_sub(k + 1);
            if self.stats.added_axioms > self.output_cap {
                return false;
            }
        }
        assertion_roles.sort_unstable();
        assertion_roles.dedup();
        for rid in assertion_roles {
            self.probe_family(rid);
        }
        out.append(&mut self.side);
        self.o.axioms = out;
        self.stats.added_axioms = self.o.axioms.len().saturating_sub(n_in);
        self.stats.added_axioms <= self.output_cap
    }

    /// Whether rewriting `c` at `pol` would make an exact name `Z`, i.e. reach a `∀` or `∃`
    /// over a non-simple role at [`Pol::Both`]. Mirrors [`Self::rw`]'s polarity rules.
    fn needs_exact(&mut self, c: ConceptId, pol: Pol) -> bool {
        crate::nesting::deep(|| {
            if let Some(&b) = self.needs_memo.get(&(c, pol)) {
                return b;
            }
            let b = match self.o.concepts.get(c).clone() {
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => false,
                ConceptExpr::Not(d) => self.needs_exact(d, pol.flip()),
                ConceptExpr::And(xs) | ConceptExpr::Or(xs) => {
                    xs.iter().any(|&x| self.needs_exact(x, pol))
                }
                ConceptExpr::Some(r, d) | ConceptExpr::Min(1, r, d) if self.ns(r) => {
                    // Read both ways it is a `Z`; otherwise the filler is rewritten at `pol`
                    // (positive) or `Neg` (a `Y`'s filler).
                    pol == Pol::Both || self.needs_exact(d, pol)
                }
                ConceptExpr::Some(_, d) => self.needs_exact(d, pol),
                ConceptExpr::Min(n, _, d) => {
                    let q = if n >= 2 && pol == Pol::Neg {
                        Pol::Both
                    } else {
                        pol
                    };
                    self.needs_exact(d, q)
                }
                ConceptExpr::All(r, d) => {
                    (pol == Pol::Both && self.ns(r)) || self.needs_exact(d, pol)
                }
                ConceptExpr::Max(_, _, d) => self.needs_exact(d, Pol::Both),
            };
            self.needs_memo.insert((c, pol), b);
            b
        })
    }

    /// `EquivalentClasses(cs)`. Members that need no `Z` stay one equivalence; each member that
    /// would need one is tied to a kept member by `pivot ⊑ M⁺` and `M⁻ ⊑ pivot`. With no kept
    /// member, the cycle `M₁⁻ ⊑ M₂⁺, …, Mₙ⁻ ⊑ M₁⁺` says the same.
    fn equivalence(&mut self, cs: &[ConceptId], out: &mut Vec<Axiom>) {
        let need: Vec<bool> = cs.iter().map(|&c| self.needs_exact(c, Pol::Both)).collect();
        if !need.contains(&true) {
            let cs = cs.iter().map(|&c| self.rw(c, Pol::Both)).collect();
            out.push(Axiom::EquivalentClasses(cs));
            return;
        }
        self.stats.split_axioms += 1;
        let keep: Vec<ConceptId> = cs
            .iter()
            .zip(&need)
            .filter(|(_, n)| !**n)
            .map(|(&c, _)| c)
            .collect();
        let split: Vec<ConceptId> = cs
            .iter()
            .zip(&need)
            .filter(|(_, n)| **n)
            .map(|(&c, _)| c)
            .collect();
        if let Some(&pivot) = keep.first() {
            // A kept member needs no name, so its rewriting at either polarity is itself.
            let p = self.rw(pivot, Pol::Both);
            if keep.len() >= 2 {
                let ks = keep.iter().map(|&c| self.rw(c, Pol::Both)).collect();
                out.push(Axiom::EquivalentClasses(ks));
            }
            for m in split {
                let sup = self.rw(m, Pol::Pos);
                out.push(Axiom::SubClassOf { sub: p, sup });
                let sub = self.rw(m, Pol::Neg);
                out.push(Axiom::SubClassOf { sub, sup: p });
            }
        } else if split.len() >= 2 {
            for (i, &m) in split.iter().enumerate() {
                let next = split[(i + 1) % split.len()];
                let sub = self.rw(m, Pol::Neg);
                let sup = self.rw(next, Pol::Pos);
                out.push(Axiom::SubClassOf { sub, sup });
            }
        }
    }

    /// `DisjointUnion(A, Ms)`, split as [`Self::equivalence`] when a member would need a `Z`:
    /// `A ⊑ ⊔Mᵢ⁺`, each `Mᵢ⁻ ⊑ A`, and `DisjointClasses(Mᵢ⁻)` (disjointness reads its members
    /// negatively, as for `DisjointClasses`).
    fn disjoint_union(&mut self, class: ClassId, members: &[ConceptId], out: &mut Vec<Axiom>) {
        if !members.iter().any(|&c| self.needs_exact(c, Pol::Both)) {
            let members = members.iter().map(|&c| self.rw(c, Pol::Both)).collect();
            out.push(Axiom::DisjointUnion { class, members });
            return;
        }
        self.stats.split_axioms += 1;
        let a = self.o.concepts.atomic(class);
        let pos: Vec<ConceptId> = members.iter().map(|&c| self.rw(c, Pol::Pos)).collect();
        let neg: Vec<ConceptId> = members.iter().map(|&c| self.rw(c, Pol::Neg)).collect();
        let sup = self.o.concepts.or(pos);
        out.push(Axiom::SubClassOf { sub: a, sup });
        for &m in &neg {
            out.push(Axiom::SubClassOf { sub: m, sup: a });
        }
        if neg.len() >= 2 {
            out.push(Axiom::DisjointClasses(neg));
        }
    }

    fn comp(&self, r: Role) -> Comp {
        self.a.components.of(r)
    }

    fn ns(&self, r: Role) -> bool {
        self.a.non_simple[self.comp(r) as usize]
    }

    fn rep(&self, c: Comp) -> Role {
        self.reps[c as usize].expect("every component has a role")
    }

    fn nfa(&self, c: Comp) -> &'a Nfa {
        self.a
            .automata
            .get(&c)
            .expect("Applied: every non-simple component has an automaton")
    }

    /// The exhaustive axiom match (m1): a new axiom kind fails to compile here.
    #[allow(clippy::too_many_lines)]
    fn axiom(&mut self, ax: Axiom, out: &mut Vec<Axiom>, assertion_roles: &mut Vec<RoleId>) {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                let sub = self.rw(sub, Pol::Neg);
                let sup = self.rw(sup, Pol::Pos);
                out.push(Axiom::SubClassOf { sub, sup });
            }
            Axiom::EquivalentClasses(cs) => self.equivalence(&cs, out),
            Axiom::DisjointClasses(cs) => {
                let cs = cs.into_iter().map(|c| self.rw(c, Pol::Neg)).collect();
                out.push(Axiom::DisjointClasses(cs));
            }
            Axiom::DisjointUnion { class, members } => self.disjoint_union(class, &members, out),
            Axiom::ObjectPropertyDomain { role, domain } => {
                let domain = self.rw(domain, Pol::Pos);
                if self.ns(role) {
                    self.domain(role, domain, out);
                } else {
                    out.push(Axiom::ObjectPropertyDomain { role, domain });
                }
            }
            Axiom::ObjectPropertyRange { role, range } => {
                let range = self.rw(range, Pol::Pos);
                if self.ns(role) {
                    self.range(role, range, out);
                } else {
                    out.push(Axiom::ObjectPropertyRange { role, range });
                }
            }
            Axiom::ClassAssertion { class, individual } => {
                let class = self.rw(class, Pol::Pos);
                out.push(Axiom::ClassAssertion { class, individual });
            }
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                // Kept for the `ABox` pre-check (P3). For a non-simple role the lowering is
                // emitted here, encoded; PRs 3 and 4 make the two consumers skip it then.
                if self.ns(role) {
                    let sub = self.o.concepts.nominal(subject);
                    let sup = negative_assertion_filler(&mut self.o.concepts, role, object);
                    let sup = self.rw(sup, Pol::Pos);
                    out.push(Axiom::SubClassOf { sub, sup });
                }
                out.push(Axiom::NegativeObjectPropertyAssertion {
                    role,
                    subject,
                    object,
                });
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                if self.ns(role) {
                    assertion_roles.push(role.role_id());
                }
                out.push(Axiom::ObjectPropertyAssertion {
                    role,
                    subject,
                    object,
                });
            }
            ax @ (Axiom::SubObjectPropertyOf { .. }
            | Axiom::EquivalentObjectProperties(_)
            | Axiom::DisjointObjectProperties(_)
            | Axiom::InverseObjectProperties(..)
            | Axiom::TransitiveRole(_)
            | Axiom::SymmetricRole(_)
            | Axiom::AsymmetricRole(_)
            | Axiom::ReflexiveRole(_)
            | Axiom::IrreflexiveRole(_)
            | Axiom::FunctionalRole(_)
            | Axiom::InverseFunctionalRole(_)
            | Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_)
            | Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_)) => out.push(ax),
        }
    }

    /// `ObjectPropertyDomain(R, D)` for a non-simple `R` (m3): `∃R.⊤ ⊑ D`.
    ///
    /// If every first letter `s` of `L(R)` is itself in `L(R)`, then `x` has an
    /// `R`-successor exactly when it has a direct edge read by a first letter, and every
    /// such edge is an `R`-edge. So `Domain(s, D)` per first letter is equivalent, and an
    /// engine applies it per edge. `ε ∈ L(R)` makes every element an `R`-source: `⊤ ⊑ D`.
    /// Otherwise the general `Y` rule, with a universal state.
    fn domain(&mut self, role: Role, domain: ConceptId, out: &mut Vec<Axiom>) {
        let c = self.comp(role);
        if self.domain_on_letters(c, domain, out) {
            return;
        }
        // `Y_{R,⊤}`, whose back run from `⊤` is the universal state.
        let top = self.o.concepts.top();
        let y = self.exists_name(c, top);
        out.push(Axiom::SubClassOf {
            sub: y,
            sup: domain,
        });
    }

    /// `∃R.⊤ ⊑ target` (`R` in component `c`) without a state, when that is sound: `⊤ ⊑ target`
    /// if `ε ∈ L(R)`, else `Domain(s, target)` per first letter `s` if every first letter is
    /// in `L(R)` (see [`Self::domain`]). `false` (nothing written) otherwise.
    fn domain_on_letters(&mut self, c: Comp, target: ConceptId, out: &mut Vec<Axiom>) -> bool {
        let nfa = self.nfa(c);
        if nfa.finals[nfa.initial as usize] {
            let top = self.o.concepts.top();
            out.push(Axiom::SubClassOf {
                sub: top,
                sup: target,
            });
            return true;
        }
        let firsts = letters(nfa, |p, _| p == nfa.initial);
        if !self.all_in_language(nfa, &firsts) {
            return false;
        }
        for l in firsts {
            out.push(on_letter(self.rep(l), target, true));
            self.stats.domains_on_letters += 1;
        }
        true
    }

    /// `d ⊑ ∀R⁻.target` (`R` in component `c`), encoded with `B_{R⁻}`: the back run of a `Y`
    /// or an `∃`-`Z`. From `d = ⊤` it is `∃R.⊤ ⊑ target`, a domain, so it takes the first-letter
    /// rule when that is sound rather than a universal state on every node (Fable's review of
    /// #679, F3: `SubClassOf(∃t.⊤ D)` and the bottom-role built-in).
    fn back_edge(&mut self, c: Comp, d: ConceptId, target: ConceptId) {
        if *self.o.concepts.get(d) == ConceptExpr::Top {
            let mut side = std::mem::take(&mut self.side);
            let done = self.domain_on_letters(c, target, &mut side);
            side.append(&mut self.side);
            self.side = side;
            if done {
                return;
            }
            self.stats.universal_states += 1;
        }
        let ic = self.a.components.inverse(c);
        let back = self.forall_states(ic, target);
        self.side.push(Axiom::SubClassOf { sub: d, sup: back });
    }

    /// `ObjectPropertyRange(R, C)` for a non-simple `R` (m3): `⊤ ⊑ ∀R.C`. The mirror of
    /// [`Self::domain`] on last letters (transitions into a final state).
    fn range(&mut self, role: Role, range: ConceptId, out: &mut Vec<Axiom>) {
        let c = self.comp(role);
        let nfa = self.nfa(c);
        if nfa.finals[nfa.initial as usize] {
            let top = self.o.concepts.top();
            out.push(Axiom::SubClassOf {
                sub: top,
                sup: range,
            });
            return;
        }
        let lasts = letters(nfa, |_, q| nfa.finals[q as usize]);
        if self.all_in_language(nfa, &lasts) {
            for l in lasts {
                out.push(on_letter(self.rep(l), range, false));
                self.stats.ranges_on_letters += 1;
            }
            return;
        }
        let top = self.o.concepts.top();
        let x0 = self.forall_states(c, range);
        self.stats.universal_states += 1;
        out.push(Axiom::SubClassOf { sub: top, sup: x0 });
    }

    fn all_in_language(&self, nfa: &Nfa, ls: &[Comp]) -> bool {
        ls.iter()
            .all(|&l| nfa.accepts(&[l], |t, w| self.a.sub_comp(w, t)))
    }

    /// The rewritten form of `c` at polarity `pol` (memoised).
    fn rw(&mut self, c: ConceptId, pol: Pol) -> ConceptId {
        crate::nesting::deep(|| {
            if let Some(&r) = self.memo.get(&(c, pol)) {
                return r;
            }
            let out = match self.o.concepts.get(c).clone() {
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => c,
                ConceptExpr::Not(d) => {
                    let d2 = self.rw(d, pol.flip());
                    if d2 == d { c } else { self.o.concepts.not(d2) }
                }
                ConceptExpr::And(xs) => {
                    let ys: Vec<ConceptId> = xs.iter().map(|&x| self.rw(x, pol)).collect();
                    if *ys == *xs {
                        c
                    } else {
                        self.o.concepts.and(ys)
                    }
                }
                ConceptExpr::Or(xs) => {
                    let ys: Vec<ConceptId> = xs.iter().map(|&x| self.rw(x, pol)).collect();
                    if *ys == *xs {
                        c
                    } else {
                        self.o.concepts.or(ys)
                    }
                }
                ConceptExpr::Some(r, d) => self.some_like(c, r, d, pol, None),
                ConceptExpr::Min(n, r, d) if n == 1 && self.ns(r) => {
                    self.some_like(c, r, d, pol, Some(1))
                }
                ConceptExpr::Min(n, r, d) => {
                    // `n ≥ 2` over a non-simple role is out of profile (no encoding then). A
                    // negative `≥ n` with `n ≥ 2` is `≤ n-1` in NNF, whose qualifier the choose
                    // rule reads both ways, as `Max` below (Fable's review of #679, F1).
                    let qpol = if n >= 2 && pol == Pol::Neg {
                        Pol::Both
                    } else {
                        pol
                    };
                    let d2 = self.rw(d, qpol);
                    if d2 == d {
                        c
                    } else {
                        self.o.concepts.min(n, r, d2)
                    }
                }
                ConceptExpr::All(r, d) => {
                    if self.ns(r) {
                        match pol {
                            Pol::Pos => {
                                let d2 = self.rw(d, Pol::Pos);
                                self.forall_states(self.comp(r), d2)
                            }
                            // Negative: `∃R.¬D` in NNF, a positive `∃`; nothing to encode.
                            Pol::Neg => {
                                let d2 = self.rw(d, Pol::Neg);
                                if d2 == d {
                                    c
                                } else {
                                    self.o.concepts.all(r, d2)
                                }
                            }
                            Pol::Both => self.exact_all(c, r, d),
                        }
                    } else {
                        let d2 = self.rw(d, pol);
                        if d2 == d {
                            c
                        } else {
                            self.o.concepts.all(r, d2)
                        }
                    }
                }
                ConceptExpr::Max(n, r, d) => {
                    // A `≤` qualifier is read both ways (the choose rule). `≤` over a
                    // non-simple role is out of profile.
                    let d2 = self.rw(d, Pol::Both);
                    if d2 == d {
                        c
                    } else {
                        self.o.concepts.max(n, r, d2)
                    }
                }
            };
            self.memo.insert((c, pol), out);
            out
        })
    }

    /// `∃R.D` or `≥1 R.D` (`min = Some(1)`).
    fn some_like(
        &mut self,
        expr: ConceptId,
        role: Role,
        filler: ConceptId,
        pol: Pol,
        min: Option<u32>,
    ) -> ConceptId {
        if !self.ns(role) || pol == Pol::Pos {
            let d2 = self.rw(filler, pol);
            return if d2 == filler {
                expr
            } else if let Some(n) = min {
                self.o.concepts.min(n, role, d2)
            } else {
                self.o.concepts.some(role, d2)
            };
        }
        if pol == Pol::Neg {
            let d2 = self.rw(filler, Pol::Neg);
            return self.exists_name(self.comp(role), d2);
        }
        // Both: `Z ⊑ ∃R.D⁺`, `D⁻ ⊑ ∀R⁻.Z`.
        if let Some(&z) = self.exact.get(&expr) {
            return self.o.concepts.atomic(z);
        }
        let z = self.fresh_class(Fresh::Exact { expr });
        self.exact.insert(expr, z);
        self.stats.exact_names += 1;
        let zc = self.o.concepts.atomic(z);
        let dp = self.rw(filler, Pol::Pos);
        let pos = match min {
            Some(n) => self.o.concepts.min(n, role, dp),
            None => self.o.concepts.some(role, dp),
        };
        self.side.push(Axiom::SubClassOf { sub: zc, sup: pos });
        let dn = self.rw(filler, Pol::Neg);
        self.back_edge(self.comp(role), dn, zc);
        zc
    }

    /// `∀R.D` read both ways: `Z ⊑ X⁰_{R,D⁺}`, `⊤ ⊑ Z ⊔ ∃R.¬D⁻`.
    fn exact_all(&mut self, c: ConceptId, r: Role, d: ConceptId) -> ConceptId {
        if let Some(&z) = self.exact.get(&c) {
            return self.o.concepts.atomic(z);
        }
        let z = self.fresh_class(Fresh::Exact { expr: c });
        self.exact.insert(c, z);
        self.stats.exact_names += 1;
        let zc = self.o.concepts.atomic(z);
        let dp = self.rw(d, Pol::Pos);
        let x0 = self.forall_states(self.comp(r), dp);
        self.side.push(Axiom::SubClassOf { sub: zc, sup: x0 });
        let dn = self.rw(d, Pol::Neg);
        let not_dn = self.o.concepts.not(dn);
        let witness = self.o.concepts.some(r, not_dn);
        let top = self.o.concepts.top();
        let either = self.o.concepts.or([zc, witness]);
        self.side.push(Axiom::SubClassOf {
            sub: top,
            sup: either,
        });
        zc
    }

    /// `Y_{R,D}` with `D ⊑ ∀R⁻.Y` (encoded). `d` is already rewritten negatively.
    fn exists_name(&mut self, comp: Comp, d: ConceptId) -> ConceptId {
        if let Some(&y) = self.exists.get(&(comp, d)) {
            return self.o.concepts.atomic(y);
        }
        let y = self.fresh_class(Fresh::Exists { comp, filler: d });
        self.exists.insert((comp, d), y);
        self.stats.exists_names += 1;
        let yc = self.o.concepts.atomic(y);
        self.back_edge(comp, d, yc);
        yc
    }

    /// `X⁰_{comp,filler}` and its family's axioms. `filler` is already rewritten.
    fn forall_states(&mut self, comp: Comp, filler: ConceptId) -> ConceptId {
        if let Some(cls) = self.families.get(&(comp, filler)) {
            let x0 = cls[self.nfa(comp).initial as usize];
            return self.o.concepts.atomic(x0);
        }
        let nfa = self.nfa(comp);
        let cls: Vec<ClassId> = (0..nfa.num_states)
            .map(|state| {
                self.fresh_class(Fresh::State {
                    comp,
                    filler,
                    state,
                })
            })
            .collect();
        self.stats.families += 1;
        self.stats.state_classes += cls.len();
        for &(p, l, q) in &nfa.transitions {
            if self.aux_comp[l as usize] {
                self.stats.aux_letters += 1;
            }
            let xp = self.o.concepts.atomic(cls[p as usize]);
            let xq = self.o.concepts.atomic(cls[q as usize]);
            let step = self.o.concepts.all(self.rep(l), xq);
            self.side.push(Axiom::SubClassOf { sub: xp, sup: step });
        }
        for (p, &fin) in nfa.finals.iter().enumerate() {
            if fin {
                let xp = self.o.concepts.atomic(cls[p]);
                self.side.push(Axiom::SubClassOf {
                    sub: xp,
                    sup: filler,
                });
            }
        }
        let x0 = cls[nfa.initial as usize];
        self.families.insert((comp, filler), cls);
        self.o.concepts.atomic(x0)
    }

    /// The `N_R` family for a named non-simple role used in an assertion (M5).
    fn probe_family(&mut self, role: RoleId) {
        let marker = self.fresh_class(Fresh::ProbeMarker { role });
        let mc = self.o.concepts.atomic(marker);
        let not_m = self.o.concepts.not(mc);
        let x0 = self.forall_states(self.comp(Role::Named(role)), not_m);
        let ConceptExpr::Atomic(initial) = *self.o.concepts.get(x0) else {
            unreachable!("forall_states returns a state class")
        };
        self.probes.insert(role, ProbeFamily { marker, initial });
        self.stats.probe_families += 1;
    }

    /// A new class after every existing one, recorded with its meaning.
    fn fresh_class(&mut self, meaning: Fresh) -> ClassId {
        let k = self.fresh.len();
        let base = match meaning {
            Fresh::State {
                comp,
                filler,
                state,
            } => format!("{FRESH_PREFIX}x{comp}_{}_{state}", filler.index()),
            Fresh::Exists { comp, filler } => {
                format!("{FRESH_PREFIX}y{comp}_{}", filler.index())
            }
            Fresh::Exact { expr } => format!("{FRESH_PREFIX}z{}", expr.index()),
            Fresh::ProbeMarker { role } => format!("{FRESH_PREFIX}n{}", role.index()),
        };
        let cls = intern_unused(&mut self.o.vocabulary, &base);
        assert_eq!(
            cls.index() as usize,
            self.num_user_classes + k,
            "#671: fresh classes are appended after the input's"
        );
        self.fresh.push(meaning);
        cls
    }
}

/// Intern a class IRI that the vocabulary does not have yet (an input could use the prefix).
fn intern_unused(v: &mut Vocabulary, base: &str) -> ClassId {
    if v.class_id(base).is_none() {
        return v.intern_class(base);
    }
    (1u32..=u32::MAX)
        .map(|k| format!("{base}.{k}"))
        .find(|iri| v.class_id(iri).is_none())
        .map(|iri| v.intern_class(&iri))
        .expect("an unused IRI exists")
}

/// The letters of the transitions `(p, l, q)` with `pick(p, q)`, sorted and deduplicated.
fn letters(nfa: &Nfa, pick: impl Fn(u32, u32) -> bool) -> Vec<Comp> {
    let mut ls: Vec<Comp> = nfa
        .transitions
        .iter()
        .filter(|&&(p, _, q)| pick(p, q))
        .map(|&(_, l, _)| l)
        .collect();
    ls.sort_unstable();
    ls.dedup();
    ls
}

/// `Domain(s, C)` (`domain`) or `Range(s, C)` on a letter's role, written on the named
/// role: `Domain(s'⁻, C)` is `Range(s', C)` and the reverse.
fn on_letter(r: Role, c: ConceptId, domain: bool) -> Axiom {
    let named = Role::Named(r.role_id());
    if domain == r.is_inverse() {
        Axiom::ObjectPropertyRange {
            role: named,
            range: c,
        }
    } else {
        Axiom::ObjectPropertyDomain {
            role: named,
            domain: c,
        }
    }
}

#[cfg(test)]
mod tests;
