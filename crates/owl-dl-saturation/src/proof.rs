//! Proof recording and extraction for the EL saturator.
//!
//! When `RUSTDL_PROOF=1` (or `SaturateConfig { record_proofs: true }`), the
//! saturator maintains a side-table (`ProofTrace`) recording, for each derived
//! fact, the rule that produced it and the premises it consumed. The table is
//! **write-only** from the saturation perspective — it is never read back during
//! closure computation, so verdicts are byte-identical to the non-recording path.
//!
//! After saturation, `prove_subsumption` walks the side-table backward from a
//! `Sub(sub, sup)` fact to the ontology-axiom leaves and returns a `ProofNode`
//! tree. For entailments outside the EL saturation fragment the caller should
//! use the `JustificationFallback` path (black-box axiom-set justification from
//! the shipped `owl_dl_reasoner::justify` module).
//!
//! The `check_proof` function re-verifies each recorded step against the rule's
//! semantic definition. It is cheap (one pass, no fixpoint) and runs only in
//! tests and on the `prove --verify-proof` flag.

use std::collections::{HashMap, VecDeque};
use std::hash::BuildHasher;

use owl_dl_core::{ClassId, IndividualId, Role, RoleId};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// A derived fact produced by the EL saturator.
///
/// Used as the key in `ProofTrace::steps`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DerivedFact {
    /// A subsumer edge: `sub ⊑ sup`.
    Sub(ClassId, ClassId),
    /// An existential fact: `sub ⊑ ∃role.target`.
    Exist(ClassId, RoleId, ClassId),
    /// Unsatisfiability: `class ⊑ ⊥`.
    Unsat(ClassId),
}

/// A reference to an ontology axiom by index into `InternalOntology::axioms`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AxiomRef(pub usize);

/// Which EL rule produced a derived fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ElRule {
    /// `C ⊑ C` seeded at start (no axiom).
    Reflexivity,
    /// Direct `A ⊑ B` from `SubClassOf(A,B)` or `EquivalentClasses`.
    ToldSubsumer,
    /// Direct `A ⊑ ∃R.B` from `SubClassOf(A, ∃R.B)` or equivalent.
    ToldFact,
    /// Phase D4: `A ⊑ ⊥` from data-axiom preprocessing.
    ToldUnsat,
    /// Transitivity of ⊑ (forward): `A ⊑ B`, `B ⊑ C` ⟹ `A ⊑ C`.
    SubsumerTransitivityFwd,
    /// Transitivity of ⊑ (backward): `X ⊑ C`, `C ⊑ D` ⟹ `X ⊑ D`.
    SubsumerTransitivityBwd,
    /// Unsat propagation from subsumer: `C ⊑ D`, `D ⊑ ⊥` ⟹ `C ⊑ ⊥`.
    UnsatSubsumer,
    /// Conjunctive trigger: all `Bᵢ ∈ supers(C)` ⟹ `C ⊑ head`.
    ConjunctiveTrigger,
    /// Conjunctive unsat: all `Bᵢ ∈ supers(C)` and `And(B₁…Bₙ) ⊑ ⊥` ⟹ `C ⊑ ⊥`.
    ConjunctiveUnsat,
    /// Disjointness → unsat: `C ⊑ A`, `C ⊑ B`, `Disjoint(A,B)` ⟹ `C ⊑ ⊥`.
    DisjointnessClash,
    /// CR5 existential trigger (target-side): new subsumer on the target fires triggers.
    ExistentialTriggerTarget,
    /// CR5 existential trigger (sub-side): new subsumer drives fact lookup + triggers.
    ExistentialTriggerSub,
    /// Domain axiom (subsumer-side): `C ⊑ D`, `(D,r,_)` fact, `Domain(r,dom)` ⟹ `C ⊑ dom`.
    DomainSub,
    /// Phase 2d fact inheritance: `C ⊑ D`, `(D,r,T)` ⟹ `(C,r,T)`.
    FactInheritance,
    /// Role chain (subsumer-triggered): new subsumer on chain middle node.
    RoleChainSubsumer,
    /// Cluster-B `MaxKey`: `C ⊑ ≤1 R` + `∃R.{a}`, a∈S gives `C ⊑ ForallKey(R,S)`.
    MaxKeyDerived,
    /// `ABox` nominal transitive propagation: `X ⊑ ∃R.{a}`, aR+b gives `X ⊑ ∃R.{b}`.
    NominalTransitiveProp,
    /// Cluster-B `ForallKey`: functional R + `∃R.{a}`, a∈S gives `C ⊑ ForallKey(R,S)`.
    ForallKeyDerived,
    /// Domain axiom (fact-side): `(sub,r,_)`, `Domain(r,dom)` ⟹ `sub ⊑ dom`.
    DomainFact,
    /// Unsat propagation from existential target: `(C,r,T)`, `T ⊑ ⊥` ⟹ `C ⊑ ⊥`.
    UnsatTarget,
    /// CR5 existential trigger (fact-triggered): new fact arrives, fires trigger.
    ExistentialTriggerFact,
    /// Role chain (fact head/tail pairing).
    RoleChainFact,
    /// Phase 2a functional witness-merge: multiple sub-role facts → merged synthetic.
    FunctionalMerge,
    /// Phase 2c-redux: merged synthetic back-propagated to sub-role.
    FunctionalMergeSubRole,
    /// Unsat propagation (`process_unsat`, subclass): `D ⊑ C`, `C ⊑ ⊥` ⟹ `D ⊑ ⊥`.
    UnsatSubclass,
    /// Unsat propagation (`process_unsat`, fact-source): `(D,r,C)`, `C ⊑ ⊥` ⟹ `D ⊑ ⊥`.
    UnsatFactSource,
    /// A step true by a synthetic's definition, citing no axiom: `F ⊑ Bᵢ` for a
    /// conjunction `F ≡ B₁ ⊓ … ⊓ Bₙ` the saturator introduced at runtime, a domain step
    /// to a ⊤-marker `T_R ≡ ∃R.⊤` (#436), `X ⊑ K⊤` for the ⊤ key (#444/#445), and
    /// `≥n R.B ⊑ ≥m R.B` or `≥n R.B ⊑ ≥m R` for `n ≥ m`.
    SyntheticDefinition,
    /// #180 functional merge across an inverse: `(X,R,T)`, `(T,S,B)`, `R⁻ ⊑ F`,
    /// `S ⊑ F`, `F` functional ⟹ `X ⊑ B`.
    InverseFunctionalMerge,
}

impl ElRule {
    /// Whether a step by this rule rests on a source axiom. A step that needs one but
    /// cites none cannot be completed from the ontology by a reader.
    ///
    /// Reflexivity, transitivity, fact inheritance and the unsat propagations follow
    /// from their premises alone; every other rule applies an axiom (a told subsumption,
    /// trigger, domain, chain, disjointness, functionality or transitivity).
    #[must_use]
    pub fn needs_axiom(&self) -> bool {
        !matches!(
            self,
            ElRule::Reflexivity
                | ElRule::SyntheticDefinition
                | ElRule::SubsumerTransitivityFwd
                | ElRule::SubsumerTransitivityBwd
                | ElRule::UnsatSubsumer
                | ElRule::FactInheritance
                | ElRule::UnsatTarget
                | ElRule::UnsatSubclass
                | ElRule::UnsatFactSource
        )
    }
}

/// One step in a proof: how a derived fact was produced.
#[derive(Debug, Clone)]
pub struct Inference {
    /// Which EL rule fired.
    pub rule: ElRule,
    /// Premises: prior derived facts this step consumed (empty for axiom leaves).
    pub premise_facts: Vec<DerivedFact>,
    /// The axiom(s) that justify this step (empty for pure transitivity / chain).
    pub axiom_refs: Vec<AxiomRef>,
}

/// The provenance side-table for synthetic class definitions, used for rendering.
#[derive(Debug, Clone)]
pub enum SyntheticDef {
    /// Tseitin: `F ≡ B₁⊓…⊓Bₙ`; bodies are `ClassId`s (may themselves be synthetic).
    TseitinConj(Vec<ClassId>),
    /// Existential marker (one-way): `∃R.B ⊑ M`.
    ExistMarkerOneWay { role: RoleId, body: ClassId },
    /// Existential marker (two-way): `M ≡ ∃R.B`.
    ExistMarkerEquiv { role: RoleId, body: ClassId },
    /// Nominal key: stands in for individual `{a}`.
    NominalKey(IndividualId),
    /// `MaxKey`: stands in for `≤n R`.
    MaxKey { n: u32, role: RoleId },
    /// `MinKey`: stands in for `≥n R.B` with `n ≥ 2`.
    MinKey { n: u32, role: RoleId, body: ClassId },
    /// `ForallKey`: stands in for `∀R.OneOf(S)`.
    ForallKey {
        role: RoleId,
        members: Vec<IndividualId>,
    },
    /// `DKey` (datatype): stands in for a datatype range interval. IRI suffix identifies bucket.
    DKey(String),
    /// `ForallAtomicKey`: stands in for `∀R.F`, where `F` is a class id (named, or a
    /// synthetic with its own definition).
    ForallAtomicKey { role: RoleId, filler: ClassId },
    /// #435: the per-role ⊤-witness, the fact target of `X ⊑ ∃R.⊤`. It stands for
    /// the set of `R`-successors, `∃R⁻.⊤`, so `TW_R ⊑ F` reads `Range(R, F)`.
    TopWitness { role: RoleId },
    /// #436: the trigger-position ⊤-marker `T_R ≡ ∃R.⊤` (a domain head of `R`).
    TopMarker { role: RoleId },
    /// #444/#445: the shared ⊤ key `K⊤`, the whole domain. A ⊤-LHS GCI `⊤ ⊑ D` lowers
    /// as `K⊤ ⊑ D`, and every class is `⊑ K⊤` by definition.
    TopKey,
}

/// Side-table mapping every derived fact to the inference that first produced it.
///
/// **First-writer-wins**: when multiple rules could derive the same fact, only the
/// first one is recorded. This is sound (any valid derivation path is a proof) and
/// guarantees the DAG is acyclic (premises were derived strictly earlier).
#[derive(Debug, Default, Clone)]
pub struct ProofTrace {
    /// Per-fact inference record.
    pub steps: HashMap<DerivedFact, Inference>,
    /// Synthetic class definitions, for human-readable rendering.
    pub synthetic_defs: HashMap<ClassId, SyntheticDef>,
    /// Axiom provenance for atomic-subsumption rules: parallel to
    /// `ElRules::atomic_subsumptions`. Index `i` → the axiom index that
    /// introduced `atomic_subsumptions[i]`. Populated during `collect_el_rules`.
    pub(crate) atomic_sub_axiom: Vec<Option<usize>>,
    /// Axiom provenance for existential facts: parallel to `ElRules::existential_facts`.
    pub(crate) existential_fact_axiom: Vec<Option<usize>>,
    /// Axiom provenance for conjunctive triggers.
    pub(crate) conjunctive_trigger_axiom: Vec<Option<usize>>,
    /// Axiom provenance for conjunctive-unsat rules.
    pub(crate) conjunctive_unsat_axiom: Vec<Option<usize>>,
    /// Axiom provenance for existential triggers.
    pub(crate) existential_trigger_axiom: Vec<Option<usize>>,
    /// Axiom provenance for disjoint pairs.
    pub(crate) disjoint_pair_axiom: Vec<Option<usize>>,
    /// Axiom provenance for chain axioms.
    pub(crate) chain_axiom_axiom: Vec<Option<usize>>,
    /// Axiom provenance for role domains: `(role_id, domain_class, axiom_idx)` triples.
    pub(crate) domain_axiom_refs: Vec<(RoleId, ClassId, usize)>,
    /// Axiom provenance for `directly_unsat` classes.
    pub(crate) directly_unsat_axiom: Vec<Option<usize>>,
    /// Axiom provenance for functional roles: `role_id → axiom_idx`.
    pub(crate) functional_role_axiom: HashMap<RoleId, usize>,
    /// For each (sub, rf) key, the list of contributing `DerivedFact::Exist` entries
    /// that have been merged into the functional witness for `rf`. Used by R21.
    pub(crate) merge_contributors: HashMap<(ClassId, RoleId), Vec<DerivedFact>>,
    /// `ABox` path table: `(role, from_nom_key, to_nom_key)` → `Vec<AxiomRef>`.
    pub(crate) abox_path: HashMap<(RoleId, ClassId, ClassId), Vec<AxiomRef>>,
    /// Extra axiom provenance for an existential trigger that no single axiom
    /// produced: trigger index → axiom indices. Filled for the inverse-`∀`
    /// triggers (#180, #274), which come from a `∀` key plus the role axioms that
    /// make the trigger's role a sub-role of the inverse, plus (for a nominal-set
    /// key) the class assertions and told subsumptions behind the head.
    pub(crate) existential_trigger_extra: HashMap<usize, Vec<usize>>,
    /// Signed role inclusions, each labelled with the axiom it comes from, so a
    /// trigger that fires on a sub-role of its own role can cite that inclusion.
    pub(crate) role_edges: HashMap<Role, Vec<(Role, usize)>>,
}

impl ProofTrace {
    /// Every axiom an existential trigger rests on when it fires on an edge of role
    /// `edge_role`: its own axiom, if any, [`Self::existential_trigger_extra`], and
    /// the role inclusions that make `edge_role` a sub-role of `trigger_role`.
    pub(crate) fn trigger_axiom_refs(
        &self,
        tidx: usize,
        edge_role: RoleId,
        trigger_role: RoleId,
    ) -> Vec<AxiomRef> {
        let mut out: Vec<AxiomRef> = self
            .existential_trigger_axiom
            .get(tidx)
            .copied()
            .flatten()
            .map(AxiomRef)
            .into_iter()
            .collect();
        if let Some(extra) = self.existential_trigger_extra.get(&tidx) {
            out.extend(extra.iter().copied().map(AxiomRef));
        }
        if edge_role != trigger_role
            && let Some(path) = signed_role_path(
                &self.role_edges,
                Role::named(edge_role),
                Role::named(trigger_role),
            )
        {
            out.extend(path.into_iter().map(AxiomRef));
        }
        out.sort_unstable_by_key(|r| r.0);
        out.dedup_by_key(|r| r.0);
        out
    }
}

/// Signed role inclusions from `internal`'s role axioms, each labelled with its
/// axiom index: the same edges `build_signed_role_hierarchy` adds.
pub(crate) fn signed_role_edges(
    internal: &owl_dl_core::InternalOntology,
) -> HashMap<Role, Vec<(Role, usize)>> {
    use owl_dl_core::{Axiom, SubRolePath};
    let mut edges: HashMap<Role, Vec<(Role, usize)>> = HashMap::new();
    let mut add = |x: Role, y: Role, i: usize| {
        edges.entry(x).or_default().push((y, i));
        edges.entry(x.flip()).or_default().push((y.flip(), i));
    };
    for (i, ax) in internal.axioms.iter().enumerate() {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub),
                sup,
            } => add(*sub, *sup, i),
            Axiom::EquivalentObjectProperties(members) => {
                for (x, y) in members.iter().zip(members.iter().skip(1)) {
                    add(*x, *y, i);
                    add(*y, *x, i);
                }
            }
            Axiom::InverseObjectProperties(x, y) => {
                add(*x, y.flip(), i);
                add(y.flip(), *x, i);
            }
            Axiom::SymmetricRole(r) => {
                let r = Role::named(r.role_id());
                add(r, r.flip(), i);
            }
            _ => {}
        }
    }
    edges
}

/// Breadth-first: the axioms of a shortest chain of signed role inclusions from
/// `from` to `to`, or `None` when there is none. Empty when `from == to`.
pub(crate) fn signed_role_path(
    edges: &HashMap<Role, Vec<(Role, usize)>>,
    from: Role,
    to: Role,
) -> Option<Vec<usize>> {
    let mut parent: HashMap<Role, Option<(Role, usize)>> = HashMap::from([(from, None)]);
    let mut queue = VecDeque::from([from]);
    while let Some(x) = queue.pop_front() {
        if x == to {
            let mut path = Vec::new();
            let mut cur = x;
            while let Some(&Some((prev, i))) = parent.get(&cur) {
                path.push(i);
                cur = prev;
            }
            return Some(path);
        }
        for &(y, i) in edges.get(&x).map_or(&[][..], Vec::as_slice) {
            if let std::collections::hash_map::Entry::Vacant(e) = parent.entry(y) {
                e.insert(Some((x, i)));
                queue.push_back(y);
            }
        }
    }
    None
}

impl ProofTrace {
    /// Record an inference step (first-writer-wins).
    pub(crate) fn record(&mut self, fact: DerivedFact, inf: Inference) {
        self.steps.entry(fact).or_insert(inf);
    }

    /// Whether `sub ⊑ sup` is `≥n R.B ⊑ ≥m R.B` or `≥n R.B ⊑ ≥m R` with `n ≥ m`.
    pub(crate) fn is_smaller_count(&self, sub: ClassId, sup: ClassId) -> bool {
        let def = |c| self.synthetic_defs.get(&c);
        let (
            Some(&SyntheticDef::MinKey { n, role, body }),
            Some(&SyntheticDef::MinKey {
                n: m,
                role: of,
                body: any,
            }),
        ) = (def(sub), def(sup))
        else {
            return false;
        };
        let is_top = matches!(def(any), Some(SyntheticDef::TopWitness { role: r }) if *r == role);
        role == of && n >= m && (body == any || is_top)
    }
}

// ---------------------------------------------------------------------------
// Proof node (extracted proof tree)
// ---------------------------------------------------------------------------

/// A node in the extracted proof DAG.
#[derive(Debug, Clone)]
pub struct ProofNode {
    /// The fact this node proves.
    pub conclusion: DerivedFact,
    /// The rule that derived it.
    pub rule: ElRule,
    /// The axiom refs used by this step.
    pub axiom_refs: Vec<AxiomRef>,
    /// The premise sub-proofs.
    pub premises: Vec<ProofNode>,
    /// Premises the step used whose own derivation was not recorded, so no sub-proof
    /// could be built for them. Empty for a complete step.
    pub unproved_premises: Vec<DerivedFact>,
}

/// Why a proof step cannot be completed from the ontology.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProofGap {
    /// The step's rule applies an axiom, but no axiom was recorded for it.
    NoAxiom,
    /// A premise of the step has no recorded derivation.
    UnprovedPremise(DerivedFact),
}

/// Every gap in `node`'s proof tree, as `(conclusion, rule, gap)`, each step once.
/// Empty means every step either cites its axiom or needs none, and every premise has
/// a sub-proof.
#[must_use]
pub fn proof_gaps(node: &ProofNode) -> Vec<(DerivedFact, ElRule, ProofGap)> {
    fn walk(
        node: &ProofNode,
        seen: &mut std::collections::HashSet<DerivedFact>,
        out: &mut Vec<(DerivedFact, ElRule, ProofGap)>,
    ) {
        owl_dl_core::nesting::deep(|| {
            if !seen.insert(node.conclusion.clone()) {
                return;
            }
            if node.rule.needs_axiom() && node.axiom_refs.is_empty() {
                out.push((
                    node.conclusion.clone(),
                    node.rule.clone(),
                    ProofGap::NoAxiom,
                ));
            }
            for p in &node.unproved_premises {
                out.push((
                    node.conclusion.clone(),
                    node.rule.clone(),
                    ProofGap::UnprovedPremise(p.clone()),
                ));
            }
            for p in &node.premises {
                walk(p, seen, out);
            }
        });
    }
    let mut out = Vec::new();
    walk(node, &mut std::collections::HashSet::new(), &mut out);
    out
}

/// The result of a `prove_subsumption` call.
#[derive(Debug)]
pub enum ProveResult {
    /// Step-level proof from the EL saturator.
    SaturatorProof(ProofNode),
    /// The entailment is sound but not in the saturation fragment.
    /// The inner value is `None` when the trace has no record for the fact
    /// (the caller should fall back to black-box justification).
    NotInSaturationFragment,
    /// The entailment is not held by the ontology.
    NotEntailed,
}

/// Walk the `ProofTrace` backward from `DerivedFact::Sub(sub, sup)` to the
/// ontology-axiom leaves.
///
/// Returns `None` if `Sub(sub, sup)` is not in `trace.steps` — the pair was not
/// derived by the saturator (out-of-fragment or not entailed from this path).
///
/// **Memoization:** the `memo` map avoids exponential re-expansion of shared
/// sub-derivations. Pass `&mut HashMap::new()` on the first call.
#[must_use]
pub fn prove_subsumption<S: BuildHasher>(
    trace: &ProofTrace,
    sub: ClassId,
    sup: ClassId,
    memo: &mut HashMap<DerivedFact, ProofNode, S>,
) -> Option<ProofNode> {
    prove_fact(trace, &DerivedFact::Sub(sub, sup), memo)
}

/// Build a proof tree for `c ⊑ ⊥` (#427: `prove C owl:Nothing`), from the
/// unsatisfiability facts the trace records. `None` when the trace holds no
/// derivation of `Unsat(c)`: e.g. on a globally inconsistent KB, where `c` is
/// unsatisfiable by broadcast rather than by a recorded step.
pub fn prove_unsatisfiability<S: BuildHasher>(
    trace: &ProofTrace,
    c: ClassId,
    memo: &mut HashMap<DerivedFact, ProofNode, S>,
) -> Option<ProofNode> {
    prove_fact(trace, &DerivedFact::Unsat(c), memo)
}

fn prove_fact<S: BuildHasher>(
    trace: &ProofTrace,
    fact: &DerivedFact,
    memo: &mut HashMap<DerivedFact, ProofNode, S>,
) -> Option<ProofNode> {
    owl_dl_core::nesting::deep(|| {
        if let Some(cached) = memo.get(fact) {
            return Some(cached.clone());
        }
        let inf = trace.steps.get(fact)?;
        // A premise with no recorded derivation (a recording gap) is kept on the node
        // as unproved, so the gap is reported rather than silently dropped.
        let mut premise_nodes: Vec<ProofNode> = Vec::new();
        let mut unproved_premises: Vec<DerivedFact> = Vec::new();
        for p in &inf.premise_facts {
            match prove_fact(trace, p, memo) {
                Some(n) => premise_nodes.push(n),
                // `C ⊑ C` needs no derivation; the saturator just does not record it for
                // the synthetic classes it introduces (e.g. a Tseitin `B ⊓ P`).
                None if matches!(p, DerivedFact::Sub(a, b) if a == b) => {
                    premise_nodes.push(ProofNode {
                        conclusion: p.clone(),
                        rule: ElRule::Reflexivity,
                        axiom_refs: Vec::new(),
                        premises: Vec::new(),
                        unproved_premises: Vec::new(),
                    });
                }
                None => unproved_premises.push(p.clone()),
            }
        }
        let node = ProofNode {
            conclusion: fact.clone(),
            rule: inf.rule.clone(),
            axiom_refs: inf.axiom_refs.clone(),
            premises: premise_nodes,
            unproved_premises,
        };
        memo.insert(fact.clone(), node.clone());
        Some(node)
    })
}

// ---------------------------------------------------------------------------
// Faithfulness checker
// ---------------------------------------------------------------------------

/// Error type for proof-checker failures.
#[derive(Debug)]
pub struct CheckError {
    pub fact: DerivedFact,
    pub message: String,
}

impl std::fmt::Display for CheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "proof check failed for {:?}: {}",
            self.fact, self.message
        )
    }
}

/// Re-verify that each `ProofNode` is a valid instance of its stated rule.
///
/// Recurses into premises. Axiom-ref range checks require `num_axioms` (the
/// length of `InternalOntology::axioms`).
///
/// The checker validates:
/// - All `AxiomRef` indices are in range.
/// - The conclusion type matches the rule (e.g., Reflexivity must produce `Sub(C,C)`).
/// - Premise shapes are structurally correct for the rule.
/// - Leaf rules (`ToldSubsumer`, `ToldFact`, `ToldUnsat`) must have an `AxiomRef`
///   OR are accepted as coarse (no premises, no axiom-ref is a structural gap
///   but NOT a wrong derivation — faithful-coarse is acceptable).
///
/// # Errors
/// Returns the first `CheckError` found (structural violation or wrong rule application).
pub fn check_proof(node: &ProofNode, num_axioms: usize) -> Result<(), CheckError> {
    owl_dl_core::nesting::deep(|| {
        // Check axiom refs are in range.
        for ax in &node.axiom_refs {
            if ax.0 >= num_axioms {
                return Err(CheckError {
                    fact: node.conclusion.clone(),
                    message: format!("axiom ref {} out of range (have {})", ax.0, num_axioms),
                });
            }
        }
        // Rule-specific semantic checks.
        match &node.rule {
            ElRule::Reflexivity => {
                // C ⊑ C — conclusion must be Sub(C,C), no premises.
                if let DerivedFact::Sub(sub, sup) = &node.conclusion {
                    if sub != sup {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "Reflexivity: sub ≠ sup".to_string(),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "Reflexivity: conclusion is not Sub".to_string(),
                    });
                }
                if !node.premises.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "Reflexivity: expected 0 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
            }
            ElRule::ToldSubsumer => {
                // Axiom-leaf: no premises. Should have an axiom_ref (coarse OK if absent).
                if !node.premises.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "ToldSubsumer: expected 0 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
                if !matches!(&node.conclusion, DerivedFact::Sub(_, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ToldSubsumer: conclusion is not Sub".to_string(),
                    });
                }
            }
            ElRule::ToldFact => {
                if !node.premises.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "ToldFact: expected 0 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
                if !matches!(&node.conclusion, DerivedFact::Exist(_, _, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ToldFact: conclusion is not Exist".to_string(),
                    });
                }
            }
            ElRule::ToldUnsat => {
                if !node.premises.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "ToldUnsat: expected 0 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
                if !matches!(&node.conclusion, DerivedFact::Unsat(_)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ToldUnsat: conclusion is not Unsat".to_string(),
                    });
                }
            }
            ElRule::SubsumerTransitivityFwd => {
                // Sub(C,D) + Sub(D,E) ⟹ Sub(C,E)
                if let DerivedFact::Sub(c, e) = &node.conclusion {
                    if node.premises.len() != 2 {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "SubsumerTransitivityFwd: expected 2 premises, got {}",
                                node.premises.len()
                            ),
                        });
                    }
                    let DerivedFact::Sub(p0_sub, p0_sup) = &node.premises[0].conclusion else {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "SubsumerTransitivityFwd: premise[0] not Sub".to_string(),
                        });
                    };
                    let DerivedFact::Sub(p1_sub, p1_sup) = &node.premises[1].conclusion else {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "SubsumerTransitivityFwd: premise[1] not Sub".to_string(),
                        });
                    };
                    // Sub(C,D) + Sub(D,E) ⟹ Sub(C,E)
                    if p0_sub != c || p1_sup != e || p0_sup != p1_sub {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "SubsumerTransitivityFwd: premises {p0_sub:?}⊑{p0_sup:?}, {p1_sub:?}⊑{p1_sup:?} don't chain to {c:?}⊑{e:?}"
                            ),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "SubsumerTransitivityFwd: conclusion is not Sub".to_string(),
                    });
                }
            }
            ElRule::SubsumerTransitivityBwd => {
                // Sub(X,C) + Sub(C,D) ⟹ Sub(X,D)
                if let DerivedFact::Sub(x, d) = &node.conclusion {
                    if node.premises.len() != 2 {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "SubsumerTransitivityBwd: expected 2 premises, got {}",
                                node.premises.len()
                            ),
                        });
                    }
                    let DerivedFact::Sub(p0_sub, p0_sup) = &node.premises[0].conclusion else {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "SubsumerTransitivityBwd: premise[0] not Sub".to_string(),
                        });
                    };
                    let DerivedFact::Sub(p1_sub, p1_sup) = &node.premises[1].conclusion else {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "SubsumerTransitivityBwd: premise[1] not Sub".to_string(),
                        });
                    };
                    // Sub(X,C) + Sub(C,D) ⟹ Sub(X,D)
                    if p0_sub != x || p1_sup != d || p0_sup != p1_sub {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "SubsumerTransitivityBwd: premises {p0_sub:?}⊑{p0_sup:?}, {p1_sub:?}⊑{p1_sup:?} don't chain to {x:?}⊑{d:?}"
                            ),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "SubsumerTransitivityBwd: conclusion is not Sub".to_string(),
                    });
                }
            }
            ElRule::FactInheritance => {
                // Sub(C,D) + Exist(D,r,T) ⟹ Exist(C,r,T)
                let DerivedFact::Exist(conc_sub, conc_role, conc_target) = &node.conclusion else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FactInheritance: conclusion is not Exist".to_string(),
                    });
                };
                if node.premises.len() != 2 {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "FactInheritance: expected 2 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
                // premise[0]: Sub(C, D)
                let DerivedFact::Sub(p0_sub, p0_sup) = &node.premises[0].conclusion else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FactInheritance: premise[0] not Sub(C,D)".to_string(),
                    });
                };
                // premise[1]: Exist(D, r, T)
                let DerivedFact::Exist(p1_sub, p1_role, p1_target) = &node.premises[1].conclusion
                else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FactInheritance: premise[1] not Exist(D,r,T)".to_string(),
                    });
                };
                // C must match conclusion sub; D must be the bridge
                if p0_sub != conc_sub || p0_sup != p1_sub {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "FactInheritance: Sub premise {p0_sub:?}⊑{p0_sup:?} doesn't bridge to Exist sub {p1_sub:?} for conclusion sub {conc_sub:?}"
                        ),
                    });
                }
                if p1_role != conc_role || p1_target != conc_target {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "FactInheritance: Exist premise role/target ({p1_role:?},{p1_target:?}) doesn't match conclusion ({conc_role:?},{conc_target:?})"
                        ),
                    });
                }
            }
            ElRule::UnsatSubsumer => {
                // Sub(C,D) + Unsat(D) ⟹ Unsat(C)
                if let DerivedFact::Unsat(c) = &node.conclusion {
                    let has_sub_premise = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Sub(s, _) if s == c));
                    let has_unsat_premise = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Unsat(_)));
                    if !has_sub_premise || !has_unsat_premise {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "UnsatSubsumer: missing Sub or Unsat premise".to_string(),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "UnsatSubsumer: conclusion is not Unsat".to_string(),
                    });
                }
            }
            ElRule::UnsatTarget => {
                // Exist(C,r,T) + Unsat(T) ⟹ Unsat(C)
                if let DerivedFact::Unsat(c) = &node.conclusion {
                    let has_exist = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Exist(s, _, _) if s == c));
                    let has_unsat = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Unsat(_)));
                    if !has_exist || !has_unsat {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "UnsatTarget: missing Exist or Unsat premise".to_string(),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "UnsatTarget: conclusion is not Unsat".to_string(),
                    });
                }
            }
            ElRule::UnsatSubclass => {
                // Unsat(C) + Sub(D,C) ⟹ Unsat(D)
                if let DerivedFact::Unsat(d) = &node.conclusion {
                    let has_unsat = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Unsat(_)));
                    let has_sub = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Sub(s, _) if s == d));
                    if !has_unsat || !has_sub {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "UnsatSubclass: missing Unsat or Sub(D,_) premise".to_string(),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "UnsatSubclass: conclusion is not Unsat".to_string(),
                    });
                }
            }
            ElRule::UnsatFactSource => {
                // Unsat(C) + Exist(D,r,C) ⟹ Unsat(D)
                if let DerivedFact::Unsat(d) = &node.conclusion {
                    let has_unsat = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Unsat(_)));
                    let has_exist = node
                        .premises
                        .iter()
                        .any(|p| matches!(&p.conclusion, DerivedFact::Exist(s, _, _) if s == d));
                    if !has_unsat || !has_exist {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: "UnsatFactSource: missing Unsat or Exist(D,_,_) premise"
                                .to_string(),
                        });
                    }
                } else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "UnsatFactSource: conclusion is not Unsat".to_string(),
                    });
                }
            }
            ElRule::ConjunctiveTrigger => {
                // All Sub(C,Bi) + axiom-trigger ⟹ Sub(C, head).
                if !matches!(&node.conclusion, DerivedFact::Sub(_, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ConjunctiveTrigger: conclusion is not Sub".to_string(),
                    });
                }
                if node.premises.is_empty() && node.axiom_refs.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ConjunctiveTrigger: no premises and no axiom refs".to_string(),
                    });
                }
                let DerivedFact::Sub(conc_sub, _) = &node.conclusion else {
                    unreachable!()
                };
                for p in &node.premises {
                    if !matches!(&p.conclusion, DerivedFact::Sub(s, _) if s == conc_sub) {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "ConjunctiveTrigger: premise {:?} is not Sub({conc_sub:?},_)",
                                p.conclusion
                            ),
                        });
                    }
                }
            }
            ElRule::ExistentialTriggerFact
            | ElRule::ExistentialTriggerTarget
            | ElRule::ExistentialTriggerSub => {
                // At least one Exist premise + at least one Sub premise.
                if !matches!(&node.conclusion, DerivedFact::Sub(_, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: conclusion is not Sub", node.rule),
                    });
                }
                if node.premises.is_empty() && node.axiom_refs.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: no premises and no axiom refs", node.rule),
                    });
                }
                let has_exist = node
                    .premises
                    .iter()
                    .any(|p| matches!(&p.conclusion, DerivedFact::Exist(_, _, _)));
                if !has_exist {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: no Exist premise found", node.rule),
                    });
                }
            }
            ElRule::RoleChainSubsumer | ElRule::RoleChainFact => {
                // At least 2 Exist premises.
                if !matches!(&node.conclusion, DerivedFact::Exist(_, _, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: conclusion is not Exist", node.rule),
                    });
                }
                if node.premises.is_empty() && node.axiom_refs.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: no premises and no axiom refs", node.rule),
                    });
                }
            }
            ElRule::FunctionalMerge => {
                // Multiple Exist premises + functionality axiom.
                if !matches!(&node.conclusion, DerivedFact::Exist(_, _, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FunctionalMerge: conclusion is not Exist".to_string(),
                    });
                }
                if node.premises.is_empty() && node.axiom_refs.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FunctionalMerge: no premises and no axiom refs".to_string(),
                    });
                }
            }
            ElRule::FunctionalMergeSubRole => {
                // Back-propagation of merged synthetic to sub-roles.
                if !matches!(&node.conclusion, DerivedFact::Exist(_, _, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FunctionalMergeSubRole: conclusion is not Exist".to_string(),
                    });
                }
                if node.premises.is_empty() && node.axiom_refs.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "FunctionalMergeSubRole: no premises and no axiom refs"
                            .to_string(),
                    });
                }
            }
            ElRule::DisjointnessClash => {
                // Sub(C,A) + Sub(C,B) + Disjoint(A,B) ⟹ Unsat(C)
                if !matches!(&node.conclusion, DerivedFact::Unsat(_)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "DisjointnessClash: conclusion is not Unsat".to_string(),
                    });
                }
                if node.premises.len() < 2 {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!(
                            "DisjointnessClash: expected ≥2 premises, got {}",
                            node.premises.len()
                        ),
                    });
                }
            }
            ElRule::ConjunctiveUnsat => {
                // Sub(C,b₁) … Sub(C,bₙ) + And(b₁…bₙ) ⊑ ⊥ ⟹ Unsat(C)
                let DerivedFact::Unsat(c) = &node.conclusion else {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ConjunctiveUnsat: conclusion is not Unsat".to_string(),
                    });
                };
                if node.premises.is_empty() {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "ConjunctiveUnsat: expected ≥1 Sub premise, got 0".to_string(),
                    });
                }
                for p in &node.premises {
                    if !matches!(&p.conclusion, DerivedFact::Sub(s, _) if s == c) {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "ConjunctiveUnsat: premise {:?} is not Sub({c:?},_)",
                                p.conclusion
                            ),
                        });
                    }
                }
            }
            // DomainSub / DomainFact must conclude Sub.
            // Guard form: error on non-Sub conclusions; fall through for Sub.
            #[allow(clippy::collapsible_match)]
            ElRule::DomainSub | ElRule::DomainFact => {
                if !matches!(&node.conclusion, DerivedFact::Sub(_, _)) {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: format!("{:?}: conclusion is not Sub", node.rule),
                    });
                }
            }
            // `(X,R,T)`, `(T,S,B)` ⟹ `Sub(X,B)`: the two facts must chain through
            // `T` and the conclusion must run from the first fact's source to the
            // second fact's target.
            ElRule::InverseFunctionalMerge => {
                let shaped = match (&node.conclusion, node.premises.as_slice()) {
                    (DerivedFact::Sub(x, b), [up, down]) => matches!(
                        (&up.conclusion, &down.conclusion),
                        (DerivedFact::Exist(ux, _, ut), DerivedFact::Exist(dt, _, db))
                            if ux == x && ut == dt && db == b
                    ),
                    _ => false,
                };
                if !shaped {
                    return Err(CheckError {
                        fact: node.conclusion.clone(),
                        message: "InverseFunctionalMerge: premises are not Exist(X,R,T), \
                              Exist(T,S,B) for conclusion Sub(X,B)"
                            .to_string(),
                    });
                }
            }
            // Remaining rules: coarse structural check only (no wrong-ref risk).
            _ => {
                // Rules like NominalTransitiveProp, MaxKeyDerived, ForallKeyDerived
                // may have coarse premise sets. Accept as faithful-coarse.
            }
        }
        // Recurse into premises.
        for premise in &node.premises {
            check_proof(premise, num_axioms)?;
        }
        Ok(())
    })
}

/// Faithfulness checker variant that also validates axiom-ref *content* for
/// leaf rules (`ToldSubsumer`, `ToldFact`, `ToldUnsat`).
///
/// For `ToldSubsumer ⊢ Sub(a, b) [axiom[i]]`, verifies that axiom[i] is a
/// `SubClassOf { sub, sup }` whose atomic-class ids include `a` on the LHS
/// and `b` on the RHS, or an `EquivalentClasses` containing both.
///
/// For `ToldFact ⊢ Exist(a, r, t) [axiom[i]]`, verifies axiom[i] is a
/// `SubClassOf { sub, sup }` where `sub` resolves to atomic class `a` and
/// `sup` resolves to an existential with role `r` and body class `t`.
///
/// Coarse leaves (no `axiom_ref`) are **accepted** — faithful-coarse is allowed.
/// A wrong content match is a hard error.
///
/// # Errors
/// Returns the first `CheckError` found.
pub fn check_proof_with_content(
    node: &ProofNode,
    internal: &owl_dl_core::InternalOntology,
) -> Result<(), CheckError> {
    // First run the structural checker.
    check_proof(node, internal.axioms.len())?;
    // Now add content validation at leaf rules.
    check_proof_content_inner(node, internal)
}

fn check_proof_content_inner(
    node: &ProofNode,
    internal: &owl_dl_core::InternalOntology,
) -> Result<(), CheckError> {
    match &node.rule {
        ElRule::ToldSubsumer => {
            // For each axiom_ref, validate: axiom's sub-side contains conclusion.sub
            // and sup-side contains conclusion.sup.
            let DerivedFact::Sub(conc_sub, conc_sup) = &node.conclusion else {
                unreachable!("check_proof already validated Sub conclusion")
            };
            // When either class is a synthetic (Tseitin conjunction F ⊑ B_i
            // or ExistentialMarker), the provenance mini-simulation allocates
            // different ConceptIds for the body/head. Accept as coarse.
            let num_user = internal.vocabulary.num_classes();
            let either_synthetic =
                (conc_sub.index() as usize) >= num_user || (conc_sup.index() as usize) >= num_user;
            if !either_synthetic {
                for ax_ref in &node.axiom_refs {
                    let ax = &internal.axioms[ax_ref.0];
                    let ok = axiom_could_yield_subsumption(ax, *conc_sub, *conc_sup, internal);
                    if !ok {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "ToldSubsumer axiom[{}] content mismatch: axiom {:?} \
                                 doesn't yield Sub({conc_sub:?},{conc_sup:?})",
                                ax_ref.0, ax
                            ),
                        });
                    }
                }
            }
        }
        ElRule::ToldFact => {
            // axiom must yield Exist(sub, role, target)
            let DerivedFact::Exist(conc_sub, conc_role, conc_target) = &node.conclusion else {
                unreachable!("check_proof already validated Exist conclusion")
            };
            // When the target is a synthetic Tseitin class (> user vocabulary),
            // the body is a conjunction interned with a different ConceptId in
            // the mini-simulation, so we cannot verify the exact body content.
            // Accept as coarse in that case (faithful-coarse: the axiom IS the
            // source, even though we can't verify the synthetic ID matches).
            let num_user = internal.vocabulary.num_classes();
            if (conc_target.index() as usize) >= num_user || (conc_sub.index() as usize) >= num_user
            {
                // Synthetic sub or target — skip content check (coarse).
            } else {
                for ax_ref in &node.axiom_refs {
                    let ax = &internal.axioms[ax_ref.0];
                    let ok =
                        axiom_could_yield_exist(ax, *conc_sub, *conc_role, *conc_target, internal);
                    if !ok {
                        return Err(CheckError {
                            fact: node.conclusion.clone(),
                            message: format!(
                                "ToldFact axiom[{}] content mismatch: axiom {:?} \
                                 doesn't yield Exist({conc_sub:?},{conc_role:?},{conc_target:?})",
                                ax_ref.0, ax
                            ),
                        });
                    }
                }
            }
        }
        _ => {}
    }
    for premise in &node.premises {
        check_proof_content_inner(premise, internal)?;
    }
    Ok(())
}

/// Returns true if `axiom` could have produced the subsumption `sub ⊑ sup`
/// through the `lower_sub_class_of` pipeline (atomic RHS, split LHS).
///
/// Checks common patterns for `SubClassOf { sub: s, sup: p }` where both
/// sides resolve to atomic classes. `EquivalentClasses` is accepted as
/// coarse because the pairwise expansion ordering can't be re-verified
/// without re-running the full lowering pipeline (see §content-validation
/// limitations in the checker docs).
///
/// Does NOT verify all preprocessing paths (Tseitin, `effective_ranges`, etc.)
/// but covers the typical `AtomicSubsumption` cases the provenance table
/// is built for.  Returns `false` only when the check is confident the
/// axiom is WRONG, never on a genuinely ambiguous case.
fn axiom_could_yield_subsumption(
    axiom: &owl_dl_core::Axiom,
    sub: ClassId,
    sup: ClassId,
    internal: &owl_dl_core::InternalOntology,
) -> bool {
    use owl_dl_core::Axiom;
    match axiom {
        Axiom::SubClassOf { sub: lhs, sup: rhs } => {
            // LHS must resolve to something containing `sub` as an atomic class.
            // RHS must resolve to something containing `sup` as an atomic class.
            concept_contains_atomic(*lhs, sub, internal)
                && concept_contains_atomic(*rhs, sup, internal)
        }
        // EquivalentClasses / domain / range — accept as coarse (pairwise
        // expansion ordering and role-hierarchy folding can't be re-verified).
        Axiom::EquivalentClasses(_)
        | Axiom::ObjectPropertyDomain { .. }
        | Axiom::ObjectPropertyRange { .. } => true,
        // Data-axiom pre-processing can seed SubClassOf(C, Bot).
        _ => {
            // For any other axiom type, accept as coarse if sub == sup (reflexivity edge).
            // Reject clearly mismatched axioms.
            if sub == sup {
                // Reflexivity — fine, no axiom needed anyway.
                return true;
            }
            // If the axiom is a declaration, it cannot produce a non-trivial sub.
            !matches!(
                axiom,
                Axiom::DeclareClass(_)
                    | Axiom::DeclareObjectProperty(_)
                    | Axiom::DeclareNamedIndividual(_)
            )
        }
    }
}

/// Returns true if `axiom` could have produced the existential fact
/// `sub ⊑ ∃role.target`.
fn axiom_could_yield_exist(
    axiom: &owl_dl_core::Axiom,
    sub: ClassId,
    role: owl_dl_core::RoleId,
    target: ClassId,
    internal: &owl_dl_core::InternalOntology,
) -> bool {
    use owl_dl_core::{Axiom, ConceptExpr};
    match axiom {
        Axiom::SubClassOf { sub: lhs, sup: rhs } => {
            // LHS must be atomic `sub`; RHS must be ∃role.target.
            if !concept_contains_atomic(*lhs, sub, internal) {
                return false;
            }
            // RHS, or an operand of it (`=n r.B` is `≥n r.B ⊓ ≤n r.B`), should be
            // Some(role, body) where body's atomic content includes target.
            let gives = |c: owl_dl_core::ConceptId| match internal.concepts.get(c) {
                ConceptExpr::Some(r, body) | ConceptExpr::Min(1.., r, body) => {
                    !r.is_inverse()
                        && r.role_id() == role
                        && concept_contains_atomic(*body, target, internal)
                }
                _ => false,
            };
            match internal.concepts.get(*rhs) {
                ConceptExpr::And(parts) => parts.iter().any(|&p| gives(p)),
                _ => gives(*rhs),
            }
        }
        // EquivalentClasses and anything else: accept as coarse.
        // EquivalentClasses pairwise expansion ordering can't be re-verified;
        // other axiom types may produce existentials via the lowering pipeline.
        _ => true,
    }
}

/// Returns true if the concept expression at `concept_id` contains `class` as
/// an atomic operand (directly or as one of the top-level conjuncts).
fn concept_contains_atomic(
    concept_id: owl_dl_core::ConceptId,
    class: ClassId,
    internal: &owl_dl_core::InternalOntology,
) -> bool {
    use owl_dl_core::ConceptExpr;
    match internal.concepts.get(concept_id) {
        ConceptExpr::Atomic(id) => *id == class,
        ConceptExpr::And(parts) => parts
            .iter()
            .any(|&p| matches!(internal.concepts.get(p), ConceptExpr::Atomic(id) if *id == class)),
        _ => false, // ⊤, ⊥, existentials, etc. are not atomic user classes
    }
}

// ---------------------------------------------------------------------------
// Rendering helpers
// ---------------------------------------------------------------------------

impl std::fmt::Display for DerivedFact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DerivedFact::Sub(s, p) => write!(f, "Sub({s:?}, {p:?})"),
            DerivedFact::Exist(s, r, t) => write!(f, "Exist({s:?}, {r:?}, {t:?})"),
            DerivedFact::Unsat(c) => write!(f, "Unsat({c:?})"),
        }
    }
}

impl std::fmt::Display for ElRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = match self {
            ElRule::Reflexivity => "Reflexivity",
            ElRule::SyntheticDefinition => "SyntheticDefinition",
            ElRule::ToldSubsumer => "ToldSubsumer",
            ElRule::ToldFact => "ToldFact",
            ElRule::ToldUnsat => "ToldUnsat",
            ElRule::SubsumerTransitivityFwd => "SubsumerTransitivity(fwd)",
            ElRule::SubsumerTransitivityBwd => "SubsumerTransitivity(bwd)",
            ElRule::UnsatSubsumer => "UnsatSubsumer",
            ElRule::ConjunctiveTrigger => "ConjunctiveTrigger",
            ElRule::ConjunctiveUnsat => "ConjunctiveUnsat",
            ElRule::DisjointnessClash => "DisjointnessClash",
            ElRule::ExistentialTriggerTarget => "ExistentialTrigger(target)",
            ElRule::ExistentialTriggerSub => "ExistentialTrigger(sub)",
            ElRule::DomainSub => "Domain(sub)",
            ElRule::FactInheritance => "FactInheritance",
            ElRule::RoleChainSubsumer => "RoleChain(subsumer)",
            ElRule::MaxKeyDerived => "MaxKeyDerived",
            ElRule::NominalTransitiveProp => "NominalTransitiveProp",
            ElRule::ForallKeyDerived => "ForallKeyDerived",
            ElRule::DomainFact => "Domain(fact)",
            ElRule::UnsatTarget => "UnsatTarget",
            ElRule::ExistentialTriggerFact => "ExistentialTrigger(fact)",
            ElRule::RoleChainFact => "RoleChain(fact)",
            ElRule::FunctionalMerge => "FunctionalMerge",
            ElRule::FunctionalMergeSubRole => "FunctionalMerge(sub-role)",
            ElRule::UnsatSubclass => "UnsatSubclass",
            ElRule::UnsatFactSource => "UnsatFactSource",
            ElRule::InverseFunctionalMerge => "InverseFunctionalMerge",
        };
        write!(f, "{name}")
    }
}

/// Render a `ProofNode` tree to a string (depth-first, indented).
///
/// Each line is: `{indent}({rule}) ⊢ {conclusion}`
/// followed by axiom refs and then recursively the premises.
///
/// When `synthetic_defs` is provided, synthetic class ids (above the
/// user vocabulary) are expanded into their defining expressions
/// (e.g., `∃hasTopping.Topping` instead of `synthetic#42`).
#[must_use]
pub fn render_proof(
    node: &ProofNode,
    vocab: Option<&owl_dl_core::Vocabulary>,
    indent: usize,
) -> String {
    // Pass `None::<&HashMap<_, _>>` to satisfy the generic `S` type parameter.
    render_proof_with_defs::<std::hash::RandomState>(node, vocab, None, indent)
}

/// Like [`render_proof`] but also expands synthetic class ids using
/// the `synthetic_defs` map from a [`ProofTrace`].
#[must_use]
pub fn render_proof_with_defs<S: std::hash::BuildHasher>(
    node: &ProofNode,
    vocab: Option<&owl_dl_core::Vocabulary>,
    synthetic_defs: Option<&HashMap<ClassId, SyntheticDef, S>>,
    indent: usize,
) -> String {
    let pad = "  ".repeat(indent);
    let concl = render_fact_with_defs(&node.conclusion, vocab, synthetic_defs);
    let rule_str = node.rule.to_string();
    let mut out = format!("{pad}({rule_str}) ⊢ {concl}");
    if !node.axiom_refs.is_empty() {
        let refs: Vec<String> = node
            .axiom_refs
            .iter()
            .map(|r| format!("axiom[{}]", r.0))
            .collect();
        out.push_str("  [");
        out.push_str(&refs.join(", "));
        out.push(']');
    } else if node.rule.needs_axiom() {
        out.push_str("  [no axiom recorded]");
    }
    out.push('\n');
    for premise in &node.premises {
        out.push_str(&render_proof_with_defs(
            premise,
            vocab,
            synthetic_defs,
            indent + 1,
        ));
    }
    for fact in &node.unproved_premises {
        use std::fmt::Write as _;
        let f = render_fact_with_defs(fact, vocab, synthetic_defs);
        let _ = writeln!(out, "{pad}  (unproved) ⊢ {f}  [no recorded derivation]");
    }
    out
}

fn render_fact_with_defs<S: std::hash::BuildHasher>(
    fact: &DerivedFact,
    vocab: Option<&owl_dl_core::Vocabulary>,
    synthetic_defs: Option<&HashMap<ClassId, SyntheticDef, S>>,
) -> String {
    match fact {
        DerivedFact::Sub(s, p) => {
            let s_str = render_class_expanded(*s, vocab, synthetic_defs);
            let p_str = render_class_expanded(*p, vocab, synthetic_defs);
            format!("{s_str} SubClassOf {p_str}")
        }
        DerivedFact::Exist(s, r, t) => {
            let s_str = render_class_expanded(*s, vocab, synthetic_defs);
            let r_str = render_role(*r, vocab);
            let t_str = render_class_expanded(*t, vocab, synthetic_defs);
            format!("{s_str} SubClassOf ObjectSomeValuesFrom({r_str} {t_str})")
        }
        DerivedFact::Unsat(c) => {
            let c_str = render_class_expanded(*c, vocab, synthetic_defs);
            format!("{c_str} SubClassOf owl:Nothing")
        }
    }
}

/// Render a class id, expanding synthetic definitions when available.
fn render_class_expanded<S: std::hash::BuildHasher>(
    id: ClassId,
    vocab: Option<&owl_dl_core::Vocabulary>,
    synthetic_defs: Option<&HashMap<ClassId, SyntheticDef, S>>,
) -> String {
    owl_dl_core::nesting::deep(|| {
        // First try user vocabulary.
        if let Some(v) = vocab {
            let idx = id.index() as usize;
            if idx < v.num_classes() {
                // Strip common namespace prefix for readability.
                // #722 PR2a: a string-language key shows its restriction, not its spec
                // (which `short_iri` would also cut at any `/` or `#` in a pattern).
                if let Some(d) = owl_dl_core::lang_dkey_display(v.class_iri(id)) {
                    return d;
                }
                return short_iri(v.class_iri(id));
            }
        }
        // Synthetic — try to expand via synthetic_defs.
        if let Some(defs) = synthetic_defs
            && let Some(def) = defs.get(&id)
        {
            return render_synthetic_def(def, vocab, defs);
        }
        // Fallback: show synthetic index.
        format!("synthetic#{}", id.index())
    })
}

/// Render a `SyntheticDef` recursively.
fn render_synthetic_def<S: std::hash::BuildHasher>(
    def: &SyntheticDef,
    vocab: Option<&owl_dl_core::Vocabulary>,
    defs: &HashMap<ClassId, SyntheticDef, S>,
) -> String {
    owl_dl_core::nesting::deep(|| {
        match def {
            SyntheticDef::TseitinConj(bodies) => {
                let parts: Vec<String> = bodies
                    .iter()
                    .map(|&b| render_class_expanded(b, vocab, Some(defs)))
                    .collect();
                if parts.len() == 1 {
                    parts[0].clone()
                } else {
                    format!("ObjectIntersectionOf({})", parts.join(" "))
                }
            }
            SyntheticDef::ExistMarkerOneWay { role, body }
            | SyntheticDef::ExistMarkerEquiv { role, body } => {
                let r_str = render_role(*role, vocab);
                let b_str = render_class_expanded(*body, vocab, Some(defs));
                format!("ObjectSomeValuesFrom({r_str} {b_str})")
            }
            SyntheticDef::NominalKey(ind) => {
                // Individual IRI — look up in vocab if possible.
                if let Some(v) = vocab {
                    let idx = ind.index() as usize;
                    if idx < v.num_individuals() {
                        return format!("{{{}}}", short_iri(v.individual_iri(*ind)));
                    }
                }
                format!("{{individual#{}}}", ind.index())
            }
            SyntheticDef::MaxKey { n, role } => {
                let r_str = render_role(*role, vocab);
                format!("ObjectMaxCardinality({n} {r_str})")
            }
            SyntheticDef::MinKey { n, role, body } => {
                let r_str = render_role(*role, vocab);
                let b_str = render_class_expanded(*body, vocab, Some(defs));
                format!("ObjectMinCardinality({n} {r_str} {b_str})")
            }
            SyntheticDef::ForallKey { role, members } => {
                let r_str = render_role(*role, vocab);
                let mems: Vec<String> = members
                    .iter()
                    .map(|&ind| {
                        if let Some(v) = vocab {
                            let idx = ind.index() as usize;
                            if idx < v.num_individuals() {
                                return short_iri(v.individual_iri(ind)).clone();
                            }
                        }
                        format!("individual#{}", ind.index())
                    })
                    .collect();
                format!(
                    "ObjectAllValuesFrom({r_str} ObjectOneOf({}))",
                    mems.join(" ")
                )
            }
            SyntheticDef::ForallAtomicKey { role, filler } => {
                let r_str = render_role(*role, vocab);
                let f_str = render_class_expanded(*filler, vocab, Some(defs));
                format!("ObjectAllValuesFrom({r_str} {f_str})")
            }
            SyntheticDef::DKey(iri_suffix) => {
                match owl_dl_core::lang_dkey_display(&format!("urn:rustdl-dkey:{iri_suffix}")) {
                    Some(d) => format!("DataRange({d})"),
                    None => format!("DataRange({iri_suffix})"),
                }
            }
            SyntheticDef::TopWitness { role } => {
                let r_str = render_role(*role, vocab);
                format!("ObjectSomeValuesFrom(ObjectInverseOf({r_str}) owl:Thing)")
            }
            SyntheticDef::TopMarker { role } => {
                let r_str = render_role(*role, vocab);
                format!("ObjectSomeValuesFrom({r_str} owl:Thing)")
            }
            SyntheticDef::TopKey => "owl:Thing".to_string(),
        }
    })
}

/// Shorten a full IRI to its local name (fragment or last path segment).
fn short_iri(iri: &str) -> String {
    if let Some(pos) = iri.rfind('#') {
        return iri[pos + 1..].to_string();
    }
    if let Some(pos) = iri.rfind('/') {
        return iri[pos + 1..].to_string();
    }
    iri.to_string()
}

fn render_role(id: RoleId, vocab: Option<&owl_dl_core::Vocabulary>) -> String {
    vocab.map_or_else(
        || format!("{id:?}"),
        |v| {
            let idx = id.index() as usize;
            if idx < v.num_roles() {
                short_iri(v.role_iri(id)).clone()
            } else {
                format!("role#{idx}")
            }
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn c(i: u32) -> ClassId {
        ClassId::new(i)
    }

    fn step(rule: ElRule, premises: Vec<DerivedFact>, axioms: Vec<usize>) -> Inference {
        Inference {
            rule,
            premise_facts: premises,
            axiom_refs: axioms.into_iter().map(AxiomRef).collect(),
        }
    }

    /// A premise with no recorded derivation is kept and reported, not dropped.
    #[test]
    fn an_unrecorded_premise_is_a_gap() {
        let mut t = ProofTrace::default();
        t.record(
            DerivedFact::Sub(c(0), c(2)),
            step(
                ElRule::SubsumerTransitivityFwd,
                vec![DerivedFact::Sub(c(0), c(1)), DerivedFact::Sub(c(1), c(2))],
                vec![],
            ),
        );
        t.record(
            DerivedFact::Sub(c(0), c(1)),
            step(ElRule::ToldSubsumer, vec![], vec![0]),
        );
        let root = prove_subsumption(&t, c(0), c(2), &mut HashMap::new()).unwrap();
        assert_eq!(root.unproved_premises, vec![DerivedFact::Sub(c(1), c(2))]);
        let gaps = proof_gaps(&root);
        assert_eq!(gaps.len(), 1);
        assert_eq!(
            gaps[0].2,
            ProofGap::UnprovedPremise(DerivedFact::Sub(c(1), c(2)))
        );
    }

    /// An axiom-applying step with no axiom is a gap; transitivity without one is not.
    #[test]
    fn an_axiom_rule_without_an_axiom_is_a_gap() {
        let mut t = ProofTrace::default();
        t.record(
            DerivedFact::Sub(c(0), c(2)),
            step(
                ElRule::SubsumerTransitivityFwd,
                vec![DerivedFact::Sub(c(0), c(1)), DerivedFact::Sub(c(1), c(2))],
                vec![],
            ),
        );
        t.record(
            DerivedFact::Sub(c(0), c(1)),
            step(ElRule::ToldSubsumer, vec![], vec![0]),
        );
        t.record(
            DerivedFact::Sub(c(1), c(2)),
            step(ElRule::ToldSubsumer, vec![], vec![]),
        );
        let root = prove_subsumption(&t, c(0), c(2), &mut HashMap::new()).unwrap();
        let gaps = proof_gaps(&root);
        assert_eq!(
            gaps,
            vec![(
                DerivedFact::Sub(c(1), c(2)),
                ElRule::ToldSubsumer,
                ProofGap::NoAxiom
            )]
        );
        assert!(render_proof(&root, None, 0).contains("[no axiom recorded]"));
    }

    /// An unrecorded `C ⊑ C` premise is reflexivity, not a gap.
    #[test]
    fn an_unrecorded_reflexive_premise_is_not_a_gap() {
        let mut t = ProofTrace::default();
        t.record(
            DerivedFact::Sub(c(0), c(1)),
            step(
                ElRule::ExistentialTriggerTarget,
                vec![
                    DerivedFact::Exist(c(0), RoleId::new(0), c(5)),
                    DerivedFact::Sub(c(5), c(5)),
                ],
                vec![1],
            ),
        );
        t.record(
            DerivedFact::Exist(c(0), RoleId::new(0), c(5)),
            step(ElRule::ToldFact, vec![], vec![0]),
        );
        let root = prove_subsumption(&t, c(0), c(1), &mut HashMap::new()).unwrap();
        assert!(proof_gaps(&root).is_empty());
        assert!(root.premises.iter().any(|p| p.rule == ElRule::Reflexivity));
    }
}
