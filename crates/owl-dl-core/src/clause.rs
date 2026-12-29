//! DL-clause representation and clausifier — hypertableau Phase H0.
//!
//! See [`docs/hypertableau-scoping.md`](../../docs/hypertableau-scoping.md).
//! This module produces DL-clauses from an ontology but performs
//! **no reasoning** — Phase H0 ships the clausifier and a
//! statistics aggregator only, so the clause-shape distribution of
//! the corpus can be measured before the hypertableau engine
//! (H1+) is built. The existing absorb/saturate/tableau path is
//! untouched.
//!
//! ## Form
//!
//! A DL-clause is `U1 ∧ … ∧ Um → V1 ∨ … ∨ Vn`: a conjunctive body
//! of [`Atom`]s implying a disjunctive head of [`Atom`]s. An empty
//! head is `⊥` (a clash); an empty body is `⊤` (the head holds
//! universally). Hyperresolution (H1+) fires a clause only when
//! its *entire* body matches — that's what makes branching
//! demand-driven rather than eager.
//!
//! ## Clausifying from the absorbed `TBox`
//!
//! Rather than re-derive the structural transformation from
//! scratch, Phase H0 clausifies the [`crate::absorb::AbsorbedTBox`]:
//! absorption has already split each axiom into a single trigger
//! (`ConceptRule`), a universal body (`residual_gcis`), or a
//! role-propagation (`RoleRule`). Only the *head* concept needs
//! clausifying, which keeps the polarity handling local. Compound
//! head sub-concepts that don't map to a single atom (nested `∃`,
//! `Or`) get a fresh structural name and an auxiliary clause —
//! standard Tseitin naming, which the saturation engine already
//! uses in limited form.

use crate::ir::{ClassId, ConceptExpr, ConceptId, ConceptPool, Role, RoleId};
use crate::normalize::nnf_axioms;
use crate::ontology::{Axiom, InternalOntology};
use std::collections::{HashMap, HashSet};

/// A clause variable. `X` (0) is the central individual; 1.. are
/// successors introduced by role atoms.
pub type Var = u32;

/// The central individual variable `x`.
pub const X: Var = 0;

/// Cap on the number of alternative bodies an antecedent may
/// distribute into (DNF cross-product). Antecedents that would
/// exceed it are deferred rather than blow up the clause set. Real
/// ontologies have at most one or two `Or`s per antecedent; this is
/// a guard against pathological inputs, not a normal-case limit.
const ANTECEDENT_DNF_CAP: usize = 64;

/// The hypertableau wedge's cap on the variables of a clause body (#353 moved it
/// here from `owl-dl-tableau`'s `hyper.rs`, so the clausifier and the wedge share
/// one definition). The wedge's matcher refuses a body over the cap, and a refused
/// clause never fires. [`clausify_with_stats`] therefore splits an over-cap body
/// into named branches (see [`body_decompose_enabled`]), and counts what it cannot
/// split in [`ClauseStats::refused`].
pub const MAX_BODY_VARS: usize = 8;

/// Distinct variables among the `(u, v)` endpoints of a body's role atoms,
/// counting `X`. This is what the wedge's `eval_order` binds, so a body is over the
/// cap iff this exceeds [`MAX_BODY_VARS`] (for a body connected to `X`).
#[must_use]
pub fn distinct_vars(pairs: impl IntoIterator<Item = (Var, Var)>) -> usize {
    let mut seen: Vec<Var> = vec![X];
    for (u, v) in pairs {
        for w in [u, v] {
            if !seen.contains(&w) {
                seen.push(w);
            }
        }
    }
    seen.len()
}

/// [`distinct_vars`] over a clause body's role atoms.
#[must_use]
pub fn body_var_count(body: &[Atom]) -> usize {
    distinct_vars(body.iter().filter_map(|a| match a {
        Atom::Role(_, u, v) => Some((*u, *v)),
        _ => None,
    }))
}

/// Whether the clausifier splits a clause body over [`MAX_BODY_VARS`] into named
/// branches (#353, `RUSTDL_WEDGE_BODY_DECOMPOSE`, **default ON**, `=0` reverts).
///
/// A body over the cap made the wedge refuse the clause, so its constraint was
/// silently never enforced: a wedge `Sat` that `trust_sat` turned into a missed
/// subsumption with `incomplete: false` (`ore_ont_16461`). A clausifier body is a
/// tree rooted at `X`, so each child subtree of `X` is matched independently of the
/// others. The pass names each one with a fresh class `E`, adding
/// `R(X,y) ∧ subtree(y) → E(X)`, and rewrites the clause over `E(X)`. That is an
/// exact rewrite: `E` holds at a node iff its branch matches there. Matching then
/// costs the sum of the branches, not their product, which is what made raising the
/// cap blow up. A branch that mentions a head variable stays inline, since the head
/// needs its binding.
#[must_use]
pub fn body_decompose_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_BODY_DECOMPOSE").is_none_or(|v| v != "0")
}

/// An atom in a DL-clause body or head.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Atom {
    /// `A(v)` — variable `v` is an instance of class `A`.
    Class(ClassId, Var),
    /// `R(u, v)` — `u` is related to `v` by role `R` (named
    /// polarity; inverse handled by the role's own polarity at
    /// match time in H1+).
    Role(Role, Var, Var),
    /// Head-only: `v` must have an `R`-successor in class `A`
    /// (`∃R.A(v)`). The hypertableau generation step (H1) realises
    /// it by creating a successor.
    Exists(Role, ClassId, Var),
    /// Head-only: `v` has at most `n` `R`-successors (in class `A`
    /// when the qualifier is `Some`, else unqualified). The `≤n`
    /// constraint for cardinality (H3c); enforced by the merge rule.
    AtMost(Role, Option<ClassId>, u32, Var),
    /// Head-only: `v` has at least `n` `R`-successors (in class `A`
    /// when the qualifier is `Some`). The `≥n` constraint; realised by
    /// the generation rule (HF3). `n ≥ 1`.
    AtLeast(Role, Option<ClassId>, u32, Var),
    /// `u ≈ v` — equality, for `≤n` / functional reasoning (H3).
    Equal(Var, Var),
}

/// A DL-clause: `body (∧) → head (∨)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DlClause {
    pub body: Vec<Atom>,
    pub head: Vec<Atom>,
}

impl DlClause {
    /// A clause with an empty head encodes `body → ⊥` (a clash
    /// when the body matches).
    #[must_use]
    pub fn is_bottom_headed(&self) -> bool {
        self.head.is_empty()
    }

    /// A clause with at most one head atom is Horn — it fires
    /// deterministically (no branching) in hyperresolution.
    #[must_use]
    pub fn is_horn(&self) -> bool {
        self.head.len() <= 1
    }
}

/// Clausifier state. Allocates fresh structural-name [`ClassId`]s
/// starting past the vocabulary's real classes; these have no IRI
/// (internal Tseitin names) but are valid clause atoms.
struct Clausifier {
    /// Owned (clone of the input pool) so the clausifier can *intern*
    /// new concepts — needed by the upcoming absorption sub-phase for
    /// hard-antecedent GCIs (`∀`/`¬`/cardinality on the sub-side).
    pool: ConceptPool,
    clauses: Vec<DlClause>,
    next_fresh: u32,
    /// Base id of the nominal-class region: a nominal `{a}` is treated
    /// as the atomic class `nominal_base + a.index()`. Reserved
    /// `[num_classes, num_classes + num_individuals)`, before structural
    /// names. Treating a nominal as a plain class is a sound
    /// under-approximation for the refutation direction (it only loses
    /// the singleton-equality constraint, which can only *add* clashes).
    nominal_base: u32,
    /// Next fresh clause variable, reset per axiom (X is always 0;
    /// successors introduced by nested `∃`/`∀` take 1, 2, …).
    next_var: Var,
    /// Constructs not yet handled (antecedent `∀`/`Or`/`Not`,
    /// cardinality, deep shapes). Counted, not clausified — surfaced
    /// by [`ClauseStats`] so coverage is measurable.
    deferred: usize,
    /// Per-category deferral counts, for the HF1 coverage census
    /// (which constructs the sound clausifier must still handle).
    deferred_kinds: std::collections::BTreeMap<&'static str, usize>,
    /// HF2 `RBox` inverse pairs: `InverseObjectProperties(R, S)` means
    /// `S ≡ R⁻`, so role `S` is rewritten to `R⁻` (and `S⁻` to `R`)
    /// wherever it enters a clause. This makes named inverses reuse the
    /// engine's polarity-aware (flip) matching — an `S`-edge then counts
    /// as an `R⁻`-edge. Keyed by the rewritten role's id.
    inverse_canon: HashMap<RoleId, Role>,
    /// `DKey` (datatype-range synthetic) filler classes. Cardinality
    /// heads (`AtLeast`/`AtMost`) over these are **not** emitted: the
    /// hypertableau wedge's `generate_at_least` would materialise `n`
    /// fresh successors, so a large data cardinality (`≥10⁶ p.[0,2]`)
    /// would hang the wedge. The concrete-domain count is done instead by
    /// the main tableau's `concrete_domain_clash` (`card_sat`). Dropping
    /// the head only *removes* a wedge constraint, so it is sound
    /// (refute-only — the wedge can never gain a false clash from a
    /// missing constraint).
    dkey_classes: std::collections::HashSet<ClassId>,
    /// #896: how many cardinality heads were left out because of [`Self::dkey_classes`].
    uncounted: usize,
    /// `RUSTDL_CARD_DISJUNCT_ATOMS` (**default ON**, `=0` reverts): emit a
    /// `Min`/`Max` head *disjunct* as a first-class evaluatable
    /// `AtLeast`/`AtMost` atom instead of an opaque structural class `Q`. An
    /// opaque `Q` is never recognized as already-satisfied
    /// (`head_atom_satisfied` checks `node.has(Q)`), so a `¬cardinality`
    /// disjunct in a defined class's sufficient-direction clause keeps the
    /// clause perpetually "open" and the search branches spuriously — the
    /// dense-SROIQ over-branching (`ore_ont_10019`: bare `CarbonAtom` stalls at
    /// 7000 branches). An `AtMost` atom IS satisfaction-checked, so the
    /// `≤`-part reads as satisfied on a node with too few successors → no
    /// branch; when the node genuinely has the cardinality, `D` is still
    /// derived (completeness preserved). Representation-faithful ⟹ sound. See
    /// `docs/superpowers/specs/2026-07-16-cardinality-disjunct-atoms-design.md`.
    card_disjunct_atoms: bool,
    /// [`max_qualifier_fix_enabled`], read once per clausification (#554).
    max_qualifier_cover: bool,
    /// [`complex_disjoint_clausify_enabled`], read once per clausification (#600).
    complex_disjoint: bool,
    /// #600: how many more trigger-less fallback GCIs this clausification may emit
    /// ([`TRIGGERLESS_FALLBACK_CAP`]); see [`Self::fallback_admitted`].
    triggerless_left: usize,
    /// #693: how many more soft-disjunct GCIs [`Self::clausify_fallback`]'s split may
    /// emit in this clausification ([`SPLIT_SOFT_BUDGET`]).
    split_soft_left: usize,
    /// #613: [`ClauseStats::complex_disjoint_sites`].
    complex_disjoint_sites: usize,
    /// The structural names made for the current implication ([`Self::atomic_name_of`], #900).
    names: HashMap<ConceptId, ClassId>,
    /// Normal forms of the complements taken so far (#900).
    nnf: crate::normalize::NnfMemo,
}

impl Clausifier {
    fn new(
        pool: ConceptPool,
        first_fresh: u32,
        nominal_base: u32,
        inverse_canon: HashMap<RoleId, Role>,
        dkey_classes: std::collections::HashSet<ClassId>,
        complex_disjoint: bool,
    ) -> Self {
        Self {
            pool,
            clauses: Vec::new(),
            next_fresh: first_fresh,
            nominal_base,
            next_var: X + 1,
            deferred: 0,
            deferred_kinds: std::collections::BTreeMap::new(),
            inverse_canon,
            dkey_classes,
            uncounted: 0,
            card_disjunct_atoms: std::env::var_os("RUSTDL_CARD_DISJUNCT_ATOMS")
                .is_none_or(|v| v != "0" && !v.is_empty()),
            max_qualifier_cover: max_qualifier_fix_enabled(),
            complex_disjoint,
            triggerless_left: TRIGGERLESS_FALLBACK_CAP,
            split_soft_left: SPLIT_SOFT_BUDGET,
            complex_disjoint_sites: 0,
            names: HashMap::new(),
            nnf: crate::normalize::NnfMemo::default(),
        }
    }

    /// Rewrite a role to its canonical form under the `RBox` inverse-pair
    /// map (HF2). A role with no inverse declaration is returned
    /// unchanged; a declared `S` (≡ `R⁻`) becomes `R⁻`, and `S⁻`
    /// becomes `R`.
    fn canon_role(&self, r: Role) -> Role {
        match self.inverse_canon.get(&r.role_id()) {
            None => r,
            Some(&canon) => {
                if r.is_inverse() {
                    canon.flip()
                } else {
                    canon
                }
            }
        }
    }

    /// Record a deferral, categorised for the HF1 census.
    fn defer(&mut self, kind: &'static str) {
        self.deferred += 1;
        *self.deferred_kinds.entry(kind).or_insert(0) += 1;
    }

    fn fresh_class(&mut self) -> ClassId {
        let id = ClassId::new(self.next_fresh);
        self.next_fresh = self
            .next_fresh
            .checked_add(1)
            .expect("fresh class id overflow");
        id
    }

    /// The atomic class naming `c` directly: `c` itself if atomic, or
    /// the reserved nominal class for a nominal `{a}`. `None` for
    /// compound concepts (which need a structural name instead).
    fn class_id_of(&self, c: ConceptId) -> Option<ClassId> {
        match self.pool.get(c) {
            ConceptExpr::Atomic(a) => Some(*a),
            ConceptExpr::Nominal(i) => Some(ClassId::new(self.nominal_base + i.index())),
            _ => None,
        }
    }

    fn fresh_var(&mut self) -> Var {
        let v = self.next_var;
        self.next_var = self.next_var.checked_add(1).expect("fresh var overflow");
        v
    }

    /// Clausify one (NNF) axiom via structural transformation.
    /// This is the H1c entry — it works from the GCI structure
    /// directly (not the absorbed `TBox`), so an antecedent `∃`
    /// becomes a body role+class pair (`∃R.E ⊑ F` →
    /// `R(x,y) ∧ E(y) → F(x)`), the shape the absorbed route lost.
    fn clausify_axiom(&mut self, ax: &Axiom) {
        self.names.clear();
        match ax {
            Axiom::SubClassOf { sub, sup } => self.clausify_gci(*sub, *sup),
            Axiom::EquivalentClasses(ids) => {
                // Every ordered pair `A ⊑ B`.
                for (i, &a) in ids.iter().enumerate() {
                    for (j, &b) in ids.iter().enumerate() {
                        if i != j {
                            self.clausify_gci(a, b);
                        }
                    }
                }
            }
            Axiom::DisjointClasses(ids) => {
                // Pairwise `Ai ⊓ Aj ⊑ ⊥`. Each antecedent may now be
                // a DNF; emit a ⊥-clause per alternative-pair.
                for i in 0..ids.len() {
                    for j in (i + 1)..ids.len() {
                        self.next_var = X + 1;
                        let (Some(alts_a), Some(alts_b)) = (
                            self.encode_antecedent(ids[i], X),
                            self.encode_antecedent(ids[j], X),
                        ) else {
                            self.complex_disjoint_sites += 1;
                            // #600: a member the body encoder rejects (`∀`, `≤n`, …)
                            // goes through the GCI path, `Ai ⊓ Aj ⊑ ⊥`, whose partial
                            // absorption handles hard antecedents. Only this fallback:
                            // routing every pair through `And` would put the pair's
                            // cross-product under the DNF cap.
                            if !(self.complex_disjoint
                                && self.clausify_disjoint_pair(ids[i], ids[j]))
                            {
                                self.defer("disjoint-antecedent");
                            }
                            continue;
                        };
                        for a in &alts_a {
                            for b in &alts_b {
                                let mut body = a.clone();
                                body.extend_from_slice(b);
                                self.clauses.push(DlClause {
                                    body,
                                    head: Vec::new(),
                                });
                            }
                        }
                    }
                }
            }
            Axiom::DisjointUnion { class, members } => {
                // class ≡ ⊔members: pairwise disjoint members, each
                // member ⊑ class (Horn), and the covering half
                // class ⊑ ⊔members (a genuine disjunctive-head
                // clause — see the design doc for #40).
                for i in 0..members.len() {
                    for j in (i + 1)..members.len() {
                        self.next_var = X + 1;
                        if let (Some(alts_a), Some(alts_b)) = (
                            self.encode_antecedent(members[i], X),
                            self.encode_antecedent(members[j], X),
                        ) {
                            for a in &alts_a {
                                for b in &alts_b {
                                    let mut body = a.clone();
                                    body.extend_from_slice(b);
                                    self.clauses.push(DlClause {
                                        body,
                                        head: Vec::new(),
                                    });
                                }
                            }
                        } else {
                            self.complex_disjoint_sites += 1;
                            // #600: as for `DisjointClasses`. Before, this pair was
                            // skipped silently (not even counted as deferred); past the
                            // trigger-less cap it is now deferred and counted. (Flag
                            // off, it is still skipped uncounted, byte-identical.)
                            if self.complex_disjoint
                                && !self.clausify_disjoint_pair(members[i], members[j])
                            {
                                self.defer("disjoint-union-pair");
                            }
                        }
                    }
                }
                // member ⊑ class (each member implies the union class)
                for &m in members {
                    self.next_var = X + 1;
                    if let Some(bodies) = self.encode_antecedent(m, X) {
                        for body in bodies {
                            self.clauses.push(DlClause {
                                body,
                                head: vec![Atom::Class(*class, X)],
                            });
                        }
                    } else {
                        self.complex_disjoint_sites += 1;
                        // #600: `member ⊑ class` through the GCI path.
                        let admitted = self.complex_disjoint && {
                            let class_c = self.pool.atomic(*class);
                            self.clausify_fallback(m, class_c)
                        };
                        if !admitted {
                            self.defer("disjoint-union-member");
                        }
                    }
                }
                // class ⊑ ⊔members (the previously-deferred covering
                // half): C(X) → D1(X) ∨ … ∨ Dn(X). Sound — a genuine
                // DisjointUnion entailment, so it can only add true
                // subsumptions, never an FP.
                self.next_var = X + 1;
                let mut head = Vec::with_capacity(members.len());
                let mut all_atomic = true;
                for &m in members {
                    if let Some(cid) = self.class_id_of(m) {
                        head.push(Atom::Class(cid, X));
                    } else {
                        // Complex member: sound under-approximation —
                        // defer the covering clause rather than emit
                        // it with a missing disjunct (which would be
                        // an unsound *narrower* union).
                        all_atomic = false;
                        break;
                    }
                }
                if all_atomic {
                    // Empty members ⇒ head == [] ⇒ `C ⊑ ⊥` (empty
                    // union), matching the ⊥-clause convention.
                    self.clauses.push(DlClause {
                        body: vec![Atom::Class(*class, X)],
                        head,
                    });
                } else {
                    self.complex_disjoint_sites += 1;
                    if self.complex_disjoint {
                        // #600: `class ⊑ ⊔members` through the GCI path, whose
                        // `emit_head` names each compound disjunct with `Q ⊑ D` (the
                        // head direction). Never a head with a disjunct missing: that
                        // would be a narrower union, an unsound positive.
                        let class_c = self.pool.atomic(*class);
                        let cover = self.pool.or(members.iter().copied());
                        self.clausify_gci(class_c, cover);
                    } else {
                        self.defer("disjoint-union-covering");
                    }
                }
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                // ∃role.⊤ ⊑ domain  →  role(x,y) → domain(x)
                self.next_var = X + 1;
                let y = self.fresh_var();
                let role = self.canon_role(*role);
                self.clausify_consequent(vec![Atom::Role(role, X, y)], *domain, X);
            }
            Axiom::ObjectPropertyRange { role, range } => {
                // ⊤ ⊑ ∀role.range  →  role(x,y) → range(y)
                self.next_var = X + 1;
                let y = self.fresh_var();
                let role = self.canon_role(*role);
                self.clausify_consequent(vec![Atom::Role(role, X, y)], *range, y);
            }
            // HF3 role chains: a length-2 chain `R₁ ∘ R₂ ⊑ R₃` becomes
            // the DL-clause `R₁(X,y) ∧ R₂(y,z) → R₃(X,z)` (body = a
            // two-leg path rooted at X; head = a Role atom on the
            // endpoints). The engine derives the `R₃` edge when both
            // legs match. Roles are `canon_role`'d so a declared inverse
            // leg/super-role reuses the engine's polarity-aware matching.
            // Length-N (N > 2) chains never reach here — they are
            // decomposed into length-2 chains + fresh aux roles by
            // `convert::decompose_long_chains`; a residual non-2 chain is
            // deferred (sound: a dropped role axiom only weakens the
            // theory ⇒ can only MISS, never FP).
            Axiom::SubObjectPropertyOf {
                sub: crate::ontology::SubRolePath::Chain(parts),
                sup,
            } => {
                if parts.len() == 2 {
                    self.next_var = X + 1;
                    let y = self.fresh_var();
                    let z = self.fresh_var();
                    let r1 = self.canon_role(parts[0]);
                    let r2 = self.canon_role(parts[1]);
                    let r3 = self.canon_role(*sup);
                    self.clauses.push(DlClause {
                        body: vec![Atom::Role(r1, X, y), Atom::Role(r2, y, z)],
                        head: vec![Atom::Role(r3, X, z)],
                    });
                } else {
                    self.defer("role-chain-len-ne-2");
                }
            }
            // Transitivity `R ∘ R ⊑ R` → `R(X,y) ∧ R(y,z) → R(X,z)`.
            Axiom::TransitiveRole(role) => {
                self.next_var = X + 1;
                let y = self.fresh_var();
                let z = self.fresh_var();
                let r = self.canon_role(*role);
                self.clauses.push(DlClause {
                    body: vec![Atom::Role(r, X, y), Atom::Role(r, y, z)],
                    head: vec![Atom::Role(r, X, z)],
                });
            }
            // Irreflexivity `¬R(x,x)` → `R(X,X) → ⊥`. The body is a self-loop,
            // which the matcher evaluates as an edge check (`filters`).
            Axiom::IrreflexiveRole(role) => {
                let r = self.canon_role(*role);
                self.clauses.push(DlClause {
                    body: vec![Atom::Role(r, X, X)],
                    head: Vec::new(),
                });
            }
            // Asymmetry `R(x,y) → ¬R(y,x)` → `R(X,y) ∧ R(y,X) → ⊥`. The second
            // atom has both endpoints bound, so it is an edge check too. With
            // `y = X` it also covers the irreflexivity asymmetry entails.
            Axiom::AsymmetricRole(role) => {
                self.next_var = X + 1;
                let y = self.fresh_var();
                let r = self.canon_role(*role);
                self.clauses.push(DlClause {
                    body: vec![Atom::Role(r, X, y), Atom::Role(r, y, X)],
                    head: Vec::new(),
                });
            }
            // Role disjointness `¬(R(x,y) ∧ S(x,y))`, pairwise →
            // `R(X,y) ∧ S(X,y) → ⊥`. The second atom has both endpoints bound,
            // so it is an edge check (`filters`). With a reflexive `R` and `S`,
            // contraction reduces it to the empty clause (#198).
            Axiom::DisjointObjectProperties(roles) => {
                for i in 0..roles.len() {
                    for j in (i + 1)..roles.len() {
                        // A repeated operand (`Disjoint(r r)`) is a set-collapse,
                        // vacuous to HermiT, Konclude and the main tableau; as a
                        // clause it would empty `r`. Compare BEFORE `canon_role`:
                        // `Disjoint(s, r⁻)` with `s ≡ r⁻` canonicalises to equal
                        // roles and is a genuine constraint.
                        if roles[i] == roles[j] {
                            continue;
                        }
                        self.next_var = X + 1;
                        let y = self.fresh_var();
                        let r = self.canon_role(roles[i]);
                        let s = self.canon_role(roles[j]);
                        self.clauses.push(DlClause {
                            body: vec![Atom::Role(r, X, y), Atom::Role(s, X, y)],
                            head: Vec::new(),
                        });
                    }
                }
            }
            // RBox role hierarchy (`SubObjectPropertyOf{ Role }`),
            // characteristics other than transitivity, ABox,
            // declarations: not handled here. `SubObjectPropertyOf{ Role }`
            // is handled by `build_role_hierarchy` / `role_matches`
            // (do not duplicate). `InverseObjectProperties` is consumed
            // up front by `build_inverse_canon` (role canonicalization).
            // `ReflexiveObjectProperty` is applied after all axioms are
            // clausified, by `apply_reflexive_roles`; it used to vanish here
            // without being counted as deferred.
            _ => {}
        }
    }

    /// #600: `a ⊓ b ⊑ ⊥` through the GCI path, for a disjointness pair whose member
    /// the body encoder rejects. `false` (nothing emitted) when the pair is
    /// trigger-less and the cap is spent: the caller defers it.
    fn clausify_disjoint_pair(&mut self, a: ConceptId, b: ConceptId) -> bool {
        let both = self.pool.and([a, b]);
        let bot = self.pool.bot();
        self.clausify_fallback(both, bot)
    }

    /// #600 / #693: the fallback GCI `sub ⊑ sup` for a disjointness site whose member
    /// the body encoder rejects. `false` when (part of) it was trigger-less and the cap
    /// was spent: the caller defers the site.
    ///
    /// A trigger-less `sub` is first distributed into its top-level disjuncts
    /// ([`Self::top_disjuncts`]: `(A ⊔ ∀r.B) ⊓ ∀s.C` gives `A ⊓ ∀s.C` and
    /// `∀r.B ⊓ ∀s.C`). Each disjunct with a soft trigger is emitted as its own GCI,
    /// uncapped, since its clauses have a body; the trigger-less rest goes through the
    /// cap as one GCI `⊔rest ⊑ sup`, so the site takes at most the one slot it took
    /// before. Sound: each disjunct implies `sub`, so each emitted GCI is entailed by
    /// `sub ⊑ sup`. Before #693 the whole of `(C2 ⊔ ∀s1.C2) ⊑ C4` was deferred past
    /// the cap, and `C2 ⊑ C4` with it.
    ///
    /// The split is bounded: at most [`SPLIT_SOFT_PER_SITE`] soft disjuncts per site and
    /// [`SPLIT_SOFT_BUDGET`] per clausification. A site past either bound takes the
    /// whole-axiom path (`sub` through the cap), exactly as before #693.
    fn clausify_fallback(&mut self, sub: ConceptId, sup: ConceptId) -> bool {
        let mut rest = sub;
        if !self.has_soft_trigger(sub)
            && let Some(disjuncts) = self.top_disjuncts(sub)
            && disjuncts.len() > 1
        {
            let (soft, hard): (Vec<ConceptId>, Vec<ConceptId>) = disjuncts
                .into_iter()
                .partition(|&d| self.has_soft_trigger(d));
            // #711 review: bounded. Past either bound the site takes the whole-axiom
            // path below, as before #693.
            if !soft.is_empty()
                && soft.len() <= SPLIT_SOFT_PER_SITE
                && soft.len() <= self.split_soft_left
            {
                self.split_soft_left -= soft.len();
                for d in soft {
                    self.clausify_gci(d, sup);
                }
                if hard.is_empty() {
                    return true;
                }
                rest = self.pool.or(hard);
                if matches!(self.pool.get(rest), ConceptExpr::Bot) {
                    return true; // only `⊥` products were left: nothing to emit.
                }
            }
        }
        if !self.fallback_admitted(rest) {
            return false;
        }
        self.clausify_gci(rest, sup);
        true
    }

    /// #693: the top-level disjunctive normal form of `c` as concepts: an `Or` gives
    /// its disjuncts', an `And` the cross-product of its conjuncts' (each product
    /// re-interned as an `And`), anything else `[c]`. `None` past
    /// [`ANTECEDENT_DNF_CAP`] disjuncts.
    fn top_disjuncts(&mut self, c: ConceptId) -> Option<Vec<ConceptId>> {
        crate::nesting::deep(|| match self.pool.get(c) {
            ConceptExpr::Or(parts) => {
                let parts: Vec<ConceptId> = parts.to_vec();
                let mut out = Vec::new();
                for p in parts {
                    out.extend(self.top_disjuncts(p)?);
                    if out.len() > ANTECEDENT_DNF_CAP {
                        return None;
                    }
                }
                Some(out)
            }
            ConceptExpr::And(parts) => {
                let parts: Vec<ConceptId> = parts.to_vec();
                let mut acc: Vec<Vec<ConceptId>> = vec![Vec::new()];
                for p in parts {
                    let child = self.top_disjuncts(p)?;
                    if acc.len() * child.len() > ANTECEDENT_DNF_CAP {
                        return None;
                    }
                    let mut next = Vec::with_capacity(acc.len() * child.len());
                    for a in &acc {
                        for &d in &child {
                            let mut combo = a.clone();
                            combo.push(d);
                            next.push(combo);
                        }
                    }
                    acc = next;
                }
                Some(acc.into_iter().map(|combo| self.pool.and(combo)).collect())
            }
            _ => Some(vec![c]),
        })
    }

    /// #600 review: whether the fallback GCI `sub ⊑ _` may be clausified. Always when
    /// `sub` has a soft trigger (it encodes as a body, or one of its top-level conjuncts
    /// does: the partition [`Self::absorb_hard_antecedent`] makes). A trigger-less
    /// `sub` (`∀r.B`, `≤1 s.C`, `∀r.B ⊓ ∀s.C`, …) becomes a `⊤`-bodied disjunctive
    /// clause that fires at every node, and classify cost grew exponentially in their
    /// number (5 such axioms: 1 s, 8: a cut, 32: a timeout, against 0.02 s without).
    /// So at most [`TRIGGERLESS_FALLBACK_CAP`] of them per clausification; the rest are
    /// deferred as before #600 and counted.
    fn fallback_admitted(&mut self, sub: ConceptId) -> bool {
        if self.has_soft_trigger(sub) {
            return true;
        }
        if self.triggerless_left == 0 {
            return false;
        }
        self.triggerless_left -= 1;
        true
    }

    /// Whether `clausify_gci(sub, _)` would emit clauses with a non-empty body: `sub`
    /// encodes, or [`Self::absorb_hard_antecedent`]'s partition finds a soft conjunct.
    fn has_soft_trigger(&mut self, sub: ConceptId) -> bool {
        self.next_var = X + 1;
        if self.encode_antecedent(sub, X).is_some() {
            return true;
        }
        let parts: Vec<ConceptId> = match self.pool.get(sub) {
            ConceptExpr::And(ps) => ps.to_vec(),
            _ => vec![sub],
        };
        parts.into_iter().any(|p| {
            self.next_var = X + 1;
            self.encode_antecedent(p, X).is_some()
        })
    }

    /// Clausify a GCI `sub ⊑ sup`. A top-level antecedent `Or`
    /// splits into one clause per disjunct (`(A ⊔ B) ⊑ D` ≡
    /// `A ⊑ D ∧ B ⊑ D`). Otherwise encode the antecedent into a
    /// body and recurse into the consequent.
    fn clausify_gci(&mut self, sub: ConceptId, sup: ConceptId) {
        self.names.clear();
        self.next_var = X + 1;
        match self.encode_antecedent(sub, X) {
            // The antecedent is a disjunction of conjunctions (DNF):
            // `(c11⊓…) ⊔ (c21⊓…) ⊑ sup` ≡ one GCI per disjunct, each
            // `(ci1⊓…) ⊑ sup`. Emit a consequent clause per body.
            Some(bodies) => {
                for body in bodies {
                    self.clausify_consequent(body, sup, X);
                }
            }
            // Hard antecedent (`∀`/`¬`/cardinality/`Self`): partial
            // absorption. Split the antecedent conjuncts into *soft*
            // (encodable as body atoms — a trigger) and *hard*, then
            // emit `soft ⊑ ¬hard ⊔ sup` (the contrapositive of
            // `soft ⊓ hard ⊑ sup`). The soft trigger keeps the clause
            // from firing at every node — the eager `⊤ ⊑ ¬sub ⊔ sup`
            // internalization without it exploded the search (SIO
            // 0.45 s → did-not-finish). With no soft trigger (a
            // purely-hard antecedent) it falls back to `⊤ ⊑ ¬sub ⊔ sup`;
            // #600's disjointness fallback caps how many of those it adds
            // (`fallback_admitted`).
            None => self.absorb_hard_antecedent(sub, sup),
        }
    }

    /// Partial absorption for a GCI `sub ⊑ sup` whose antecedent
    /// `encode_antecedent` rejected (a hard `∀`/`¬`/cardinality/`Self`
    /// conjunct). Splits `sub`'s top-level conjuncts into soft (body
    /// trigger) and hard, emitting `soft ⊑ (⊔ ¬hard) ⊔ sup`.
    fn absorb_hard_antecedent(&mut self, sub: ConceptId, sup: ConceptId) {
        let parts: Vec<ConceptId> = match self.pool.get(sub) {
            ConceptExpr::And(ps) => ps.to_vec(),
            _ => vec![sub],
        };
        // Partition: a conjunct is *soft* iff it encodes to a body
        // (`encode_antecedent` is side-effect-free bar `next_var`).
        let mut soft = Vec::new();
        let mut hard = Vec::new();
        for &p in &parts {
            self.next_var = X + 1;
            if self.encode_antecedent(p, X).is_some() {
                soft.push(p);
            } else {
                hard.push(p);
            }
        }
        if soft.is_empty() {
            // No soft trigger: fall back to full internalization
            // `⊤ ⊑ ¬sub ⊔ sup` (a `⊤`-headed clause). Eager and a
            // blow-up risk in bulk, but purely-hard antecedents are
            // rare (a handful in the corpus); measured not to explode
            // there. Still sound.
            let neg_sub = self.nnf.complement(sub, &mut self.pool);
            let head = self.pool.or(vec![neg_sub, sup]);
            self.next_var = X + 1;
            self.emit_head(Vec::new(), head, X);
            return;
        }
        // Head = (¬hard_1 ⊔ … ⊔ ¬hard_k) ⊔ sup.
        let mut head_parts: Vec<ConceptId> = hard
            .iter()
            .map(|&h| self.nnf.complement(h, &mut self.pool))
            .collect();
        head_parts.push(sup);
        let head = self.pool.or(head_parts);
        let soft_and = if soft.len() == 1 {
            soft[0]
        } else {
            self.pool.and(soft)
        };
        self.next_var = X + 1;
        match self.encode_antecedent(soft_and, X) {
            Some(bodies) => {
                for body in bodies {
                    self.emit_head(body, head, X);
                }
            }
            None => self.defer("antecedent"),
        }
    }

    /// Encode an antecedent concept `c` (which must hold at `var`)
    /// into **disjunctive normal form**: a list of alternative bodies,
    /// each a conjunction of atoms. `A ⊓ (B ⊔ C)` yields `[[A,B],
    /// [A,C]]`; the caller emits one clause per alternative. `None`
    /// when the shape isn't supported yet (antecedent `∀`/`Not`/
    /// cardinality/nominal — deferred) or the cross-product exceeds
    /// [`ANTECEDENT_DNF_CAP`] (deferred rather than blow up).
    fn encode_antecedent(&mut self, c: ConceptId, var: Var) -> Option<Vec<Vec<Atom>>> {
        crate::nesting::deep(|| {
            // Atomic / nominal antecedent atom: a single one-literal body.
            if let Some(cls) = self.class_id_of(c) {
                return Some(vec![vec![Atom::Class(cls, var)]]);
            }
            match self.pool.get(c) {
                // `⊤`: a single empty-conjunction alternative.
                ConceptExpr::Top => Some(vec![Vec::new()]),
                // `⊥`: no alternative, so no clause. As a hard antecedent it would use up
                // a slot of `TRIGGERLESS_FALLBACK_CAP` for a vacuous axiom.
                ConceptExpr::Bot => Some(Vec::new()),
                // `Atomic`/`Nominal` handled by the early return above.
                ConceptExpr::And(parts) => {
                    // Cross-product: each conjunct contributes alternatives;
                    // the And's alternatives are all combinations.
                    let parts: Vec<ConceptId> = parts.to_vec();
                    let mut acc: Vec<Vec<Atom>> = vec![Vec::new()];
                    for p in parts {
                        let child = self.encode_antecedent(p, var)?;
                        let mut next = Vec::with_capacity(acc.len() * child.len());
                        for a in &acc {
                            for b in &child {
                                let mut combined = a.clone();
                                combined.extend_from_slice(b);
                                next.push(combined);
                            }
                        }
                        if next.len() > ANTECEDENT_DNF_CAP {
                            return None;
                        }
                        acc = next;
                    }
                    Some(acc)
                }
                ConceptExpr::Or(parts) => {
                    // Union: each disjunct's alternatives, concatenated.
                    let parts: Vec<ConceptId> = parts.to_vec();
                    let mut out = Vec::new();
                    for p in parts {
                        out.extend(self.encode_antecedent(p, var)?);
                        if out.len() > ANTECEDENT_DNF_CAP {
                            return None;
                        }
                    }
                    Some(out)
                }
                ConceptExpr::Some(role, inner) => {
                    // ∃role.inner in the antecedent → role(var, y) plus
                    // inner's body atoms at the fresh successor y. One
                    // fresh `y` for this occurrence, shared across the
                    // occurrence's alternatives (each alternative becomes
                    // a *separate* clause, so a shared id is clause-local
                    // and sound). The H1b-gap shape, now also distributed.
                    let (role, inner) = (self.canon_role(*role), *inner);
                    let y = self.fresh_var();
                    let inner_alts = self.encode_antecedent(inner, y)?;
                    let mut out = Vec::with_capacity(inner_alts.len());
                    for alt in inner_alts {
                        let mut body = vec![Atom::Role(role, var, y)];
                        body.extend(alt);
                        out.push(body);
                    }
                    Some(out)
                }
                // Antecedent `∀`/`Not`/cardinality: deferred to later
                // phases (H3 ∀-in-body / cardinality). `Atomic`/`Nominal`
                // are handled by the early return above.
                ConceptExpr::All(_, _)
                | ConceptExpr::Not(_)
                | ConceptExpr::Min(_, _, _)
                | ConceptExpr::Max(_, _, _)
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => None,
            }
        })
    }

    /// Clausify `body → sup(var)` (the consequent side). Renamed
    /// from the H0 `emit_head`; unchanged in behaviour but now uses
    /// per-clause fresh variables for nested `∀`.
    fn clausify_consequent(&mut self, body: Vec<Atom>, sup: ConceptId, var: Var) {
        self.emit_head(body, sup, var);
    }

    /// Emit clause(s) for `body → head_concept(var)`. Splits `And`
    /// heads into multiple clauses, encodes `Or` as a disjunctive
    /// head, names nested compounds.
    fn emit_head(&mut self, body: Vec<Atom>, head_concept: ConceptId, var: Var) {
        crate::nesting::deep(|| {
            match self.pool.get(head_concept) {
                ConceptExpr::Top => { /* trivially true; no clause */ }
                ConceptExpr::Bot => {
                    // body → ⊥
                    self.clauses.push(DlClause {
                        body,
                        head: Vec::new(),
                    });
                }
                ConceptExpr::Atomic(_) | ConceptExpr::Nominal(_) => {
                    let cls = self.class_id_of(head_concept).expect("atomic/nominal");
                    self.clauses.push(DlClause {
                        body,
                        head: vec![Atom::Class(cls, var)],
                    });
                }
                ConceptExpr::And(parts) => {
                    // body → (P1 ⊓ … ⊓ Pn): one clause per conjunct.
                    // Copy out (the owned pool means the scrutinee borrow
                    // would otherwise block the `&mut self` recursion).
                    let parts: Vec<ConceptId> = parts.to_vec();
                    for p in parts {
                        self.emit_head(body.clone(), p, var);
                    }
                }
                ConceptExpr::Or(parts) => {
                    // body → (D1 ∨ … ∨ Dn): a single disjunctive-head
                    // clause. Each disjunct must map to a single head
                    // atom; compound disjuncts get a structural name.
                    let parts: Vec<ConceptId> = parts.to_vec();
                    let mut head: Vec<Atom> = Vec::with_capacity(parts.len());
                    for p in parts {
                        if let Some(atom) = self.head_atom_for(p, var) {
                            head.push(atom);
                        } else {
                            self.defer("head-or-disjunct");
                            return;
                        }
                    }
                    self.clauses.push(DlClause { body, head });
                }
                ConceptExpr::Some(role, inner) => {
                    // body → ∃role.inner(var). Name `inner` if compound.
                    let (role, inner) = (self.canon_role(*role), *inner);
                    if let Some(cls) = self.atomic_name_of(inner) {
                        self.clauses.push(DlClause {
                            body,
                            head: vec![Atom::Exists(role, cls, var)],
                        });
                    } else {
                        self.defer("head-exists-inner");
                    }
                }
                ConceptExpr::All(role, inner) => {
                    // body ∧ role(var, y) → inner(y).
                    let (role, inner) = (self.canon_role(*role), *inner);
                    let y = self.fresh_var();
                    let mut b = body;
                    b.push(Atom::Role(role, var, y));
                    self.emit_head(b, inner, y);
                }
                ConceptExpr::Not(inner) => {
                    // body → ¬C  ≡  body ∧ C → ⊥. Only handled when
                    // `C` is atomic (the common disjointness shape) or is
                    // `∃R.Self`; a nested negation under NNF shouldn't occur.
                    if let Some(a) = self.class_id_of(*inner) {
                        let mut b = body;
                        b.push(Atom::Class(a, var));
                        self.clauses.push(DlClause {
                            body: b,
                            head: Vec::new(),
                        });
                    } else if let ConceptExpr::SelfRestriction(role) = *self.pool.get(*inner) {
                        // `body → ¬∃R.Self`  ≡  `body ∧ R(var,var) → ⊥`: a node
                        // satisfying `body` must carry no `R`-self-loop (#90).
                        //
                        // This arm was MISSING, and its absence deferred the whole
                        // clause — so the axiom left the wedge theory entirely.
                        // `head_atom_for` already had the disjunct-position
                        // equivalent, which is why `∀p.(¬∃r.Self ⊔ ¬Z)` clausified
                        // completely while the SINGLE-LITERAL `∀p.¬∃r.Self` did not:
                        // an `Or` routes per-disjunct through `head_atom_for`, a
                        // single literal comes here.
                        //
                        // Appended to the ENCLOSING body rather than named with a
                        // fresh `Q`, exactly as the atomic case above does. That is
                        // the #78 lesson: `body` already carries `Class(C,X)` (and
                        // `Role(p,X,y)` under a `∀`), so the clause is anchored by
                        // construction and the matcher can bind `var`. A separately
                        // emitted `Q ∧ R(var,var) → ⊥` on a successor variable is
                        // precisely the unanchored shape #78 had to fix.
                        let role = self.canon_role(role);
                        let mut b = body;
                        b.push(Atom::Role(role, var, var));
                        self.clauses.push(DlClause {
                            body: b,
                            head: Vec::new(),
                        });
                    } else {
                        self.defer("head-not-nonatomic");
                    }
                }
                // Head cardinality (HF1): `body → ≥n R.C` / `≤n R.C`.
                // `≥0` is trivially true; otherwise emit the constraint
                // atom (the engine's generation/merge rules are HF3 — until
                // then an unprocessed atom only weakens the theory, so
                // `Unsat` stays sound). `ExactCardinality` arrives already
                // split into `Min ⊓ Max` by conversion, handled via `And`.
                ConceptExpr::Min(n, role, inner) => {
                    let (n, role, inner) = (*n, self.canon_role(*role), *inner);
                    if n == 0 {
                        return; // ≥0: trivially satisfied.
                    }
                    let qual = self.cardinality_qualifier(inner);
                    // DKey (datatype) filler: don't emit the wedge cardinality
                    // head — the main tableau counts it via `card_sat`. See
                    // `dkey_classes`. Sound (refute-only): drops a constraint.
                    if matches!(qual, Some(c) if self.dkey_classes.contains(&c)) {
                        self.uncounted += 1;
                        return;
                    }
                    self.clauses.push(DlClause {
                        body,
                        head: vec![Atom::AtLeast(role, qual, n, var)],
                    });
                }
                ConceptExpr::Max(n, role, inner) => {
                    let (n, role, inner) = (*n, self.canon_role(*role), *inner);
                    let qual = match self.max_qualifier(inner) {
                        MaxQualifier::Named(qual) => qual,
                        MaxQualifier::Vacuous => return, // `≤n R.⊥` = ⊤.
                        MaxQualifier::NotHorn(inner) => {
                            // #554: `C ⊑ Q` has no Horn body here, so state it only
                            // where the bound is: every `R`-neighbour `y` of a node
                            // satisfying `body` gets `nnf(¬C)(y) ∨ Q(y)` (the
                            // hypertableau choose rule). `≤n R.Q ⊓ ∀R.(¬C ⊔ Q)` entails
                            // `≤n R.C`, and with `Q := C` it is entailed by it.
                            let q = self.fresh_class();
                            let y = self.fresh_var();
                            let mut b = body.clone();
                            b.push(Atom::Role(role, var, y));
                            if !self.emit_choose(b, inner, q, y) {
                                return; // deferred: the whole `≤n` stays out.
                            }
                            Some(q)
                        }
                    };
                    // DKey filler — see the `Min` arm. Only an atomic qualifier can be a
                    // DKey class: conversion lowers every data filler to one atomic DKey
                    // class (or `⊤`), never a compound, so a fresh `Q` is never DKey.
                    if matches!(qual, Some(c) if self.dkey_classes.contains(&c)) {
                        self.uncounted += 1;
                        return;
                    }
                    self.clauses.push(DlClause {
                        body,
                        head: vec![Atom::AtMost(role, qual, n, var)],
                    });
                }
                // `body → ∃R.Self`: assert the self-loop `R(x,x)`. The
                // engine's self-edge handling is HF3.
                ConceptExpr::SelfRestriction(role) => {
                    let role = self.canon_role(*role);
                    self.clauses.push(DlClause {
                        body,
                        head: vec![Atom::Role(role, var, var)],
                    });
                }
            }
        });
    }

    /// The qualifier class for a cardinality restriction's filler:
    /// `None` for `⊤` (unqualified), `Some(named)` for atomic/nominal,
    /// `Some(fresh)` naming a compound filler (`Q ⊑ filler`).
    /// `atomic_name_of` always names, so a non-`⊤` filler is always
    /// `Some`.
    fn cardinality_qualifier(&mut self, filler: ConceptId) -> Option<ClassId> {
        match self.pool.get(filler) {
            ConceptExpr::Top => None,
            _ => self.atomic_name_of(filler),
        }
    }

    /// The qualifier class for a `≤n R.C` (#554). A `≤`-bound must count every
    /// `R`-neighbour satisfying `C`, so a compound `C` needs a name `Q` with
    /// `C ⊑ Q`: the reverse of the `Q ⊑ C` that [`Self::cardinality_qualifier`]
    /// gives `≥n`. With only `Q ⊑ C`, a neighbour that satisfies `C` without
    /// carrying `Q` went uncounted, and an `ABox` (or class) violating the bound
    /// read `Sat`.
    ///
    /// When `C` has a Horn antecedent encoding (atomic/nominal parts under
    /// `⊓`/`⊔`/`∃`), `C ⊑ Q` is emitted globally as Horn clauses `alt(X) → Q(X)`,
    /// so no branching is added. Otherwise the caller gets
    /// [`MaxQualifier::NotHorn`] and anchors the choose rule itself.
    fn max_qualifier(&mut self, filler: ConceptId) -> MaxQualifier {
        if !self.max_qualifier_cover {
            // Pre-#554 behaviour (`Q ⊑ C` only), unchanged: the sabotage switch.
            return MaxQualifier::Named(self.cardinality_qualifier(filler));
        }
        if matches!(self.pool.get(filler), ConceptExpr::Top) {
            return MaxQualifier::Named(None);
        }
        if matches!(self.pool.get(filler), ConceptExpr::Bot) {
            return MaxQualifier::Vacuous;
        }
        if let Some(cls) = self.class_id_of(filler) {
            return MaxQualifier::Named(Some(cls));
        }
        let saved_var = self.next_var;
        if let Some(alts) = self.encode_antecedent(filler, X) {
            let q = self.fresh_class();
            for body in alts {
                self.clauses.push(DlClause {
                    body,
                    head: vec![Atom::Class(q, X)],
                });
            }
            return MaxQualifier::Named(Some(q));
        }
        self.next_var = saved_var;
        MaxQualifier::NotHorn(filler)
    }

    /// Emit `body → nnf(¬C)(y) ∨ Q(y)`, the choose-rule half of a non-Horn `≤n`
    /// qualifier (see the `Max` arm of [`Self::emit_head`]). `false` (and a
    /// deferral) if a disjunct of `nnf(¬C)` has no head atom.
    fn emit_choose(&mut self, body: Vec<Atom>, filler: ConceptId, q: ClassId, y: Var) -> bool {
        let neg = self.nnf.complement(filler, &mut self.pool);
        let parts: Vec<ConceptId> = match self.pool.get(neg) {
            ConceptExpr::Or(parts) => parts.to_vec(),
            // `C = ⊤` is `Named(None)` and `C = ⊥` is `Vacuous`, so `¬C` is
            // never `⊤`/`⊥` at the top; a `⊥` disjunct is dropped below.
            _ => vec![neg],
        };
        let mut head = vec![Atom::Class(q, y)];
        for p in parts {
            match self.pool.get(p) {
                ConceptExpr::Bot => continue,
                ConceptExpr::Top => return true, // `¬C ⊒ ⊤`: nothing to state.
                _ => {}
            }
            if let Some(atom) = self.head_atom_for(p, y) {
                head.push(atom);
            } else {
                self.defer("max-qualifier-choose");
                return false;
            }
        }
        self.clauses.push(DlClause { body, head });
        true
    }

    /// Map a head disjunct to a single head atom, naming compounds.
    /// Returns `None` if the disjunct can't be expressed as one
    /// atom yet (caller defers).
    fn head_atom_for(&mut self, c: ConceptId, var: Var) -> Option<Atom> {
        if let Some(cls) = self.class_id_of(c) {
            return Some(Atom::Class(cls, var));
        }
        // Copy out the role/inner ids (the owned pool means the
        // scrutinee borrow would otherwise block the `&mut self` calls).
        let expr = self.pool.get(c).clone();
        match expr {
            ConceptExpr::Some(role, inner) => {
                let cls = self.atomic_name_of(inner)?;
                Some(Atom::Exists(self.canon_role(role), cls, var))
            }
            ConceptExpr::Not(inner) => {
                // ¬A as a disjunct: name it with a fresh class Q
                // and the auxiliary clause Q ⊓ A → ⊥, i.e. Q means
                // "¬A". (H1 treats Q as the negative literal.)
                //
                // The auxiliary clause is emitted on `X`, NOT on `var`
                // (issue #78). It states a UNIVERSAL property of the fresh
                // `Q` — `∀z. ¬(Q(z) ∧ A(z))` — so `X` is both correct and
                // the only matchable choice. On `var` it was a soundness-
                // preserving but INERT clause whenever `var != X`: with the
                // disjunct inside a `∀` body, `var` is the successor `y`, so
                // the clause had NO `X` atom and NO `Role` atom, leaving the
                // matcher nothing to anchor it to and no join to bind `y`
                // through. It could therefore never fire, and a branch whose
                // only route to closure was this clash stayed open — the
                // wedge reported `Sat` for a subsumed pair.
                //
                // Only reachable for `var != X` via a DISJUNCTIVE `∀` body:
                // a single-literal `∀p.¬A` goes through `emit_head`'s `Not`
                // arm instead, which appends to the enclosing body (already
                // carrying `Class(C,X)` and `Role(p,X,y)`) and so was always
                // anchored. That is exactly why the defect needed BOTH a
                // disjunction and a negated atomic to appear.
                //
                // The returned head atom stays on `var` — that one really is
                // about this node.
                if let Some(a) = self.class_id_of(inner) {
                    let q = self.fresh_class();
                    self.clauses.push(DlClause {
                        body: vec![Atom::Class(q, X), Atom::Class(a, X)],
                        head: Vec::new(),
                    });
                    Some(Atom::Class(q, var))
                } else if let ConceptExpr::SelfRestriction(role) = *self.pool.get(inner) {
                    // ¬∃R.Self: name it `Q` with `Q ∧ R(x,x) → ⊥`
                    // (a `Q`-node must have no `R`-self-loop).
                    let role = self.canon_role(role);
                    let q = self.fresh_class();
                    self.clauses.push(DlClause {
                        // ANCHORED ON `X`, not `var` (#90). This states a
                        // UNIVERSAL property of `Q` — no `Q`-node carries an
                        // `R`-self-loop — so it must be emitted on the clause
                        // root, exactly as #78 established for the atomic
                        // sibling above. Emitted on `var` it named a successor
                        // variable that no other atom binds, and `eval_order`
                        // rejected the body as `Disconnected`: the clause got no
                        // match plan and the constraint was silently unenforced.
                        //
                        // Anchoring alone is NOT sufficient — on `X` the body
                        // becomes the self-loop `R(X,X)`, which `eval_order`
                        // used to reject as `NotTree`. Both had to be fixed, and
                        // that is why anchoring was measured as a no-op before.
                        body: vec![Atom::Class(q, X), Atom::Role(role, X, X)],
                        head: Vec::new(),
                    });
                    Some(Atom::Class(q, var))
                } else {
                    None
                }
            }
            // SPIKE (RUSTDL_SPIKE_CARD_ATOM): emit a cardinality DISJUNCT as a
            // first-class evaluatable AtMost/AtLeast atom (mirroring emit_head's
            // top-level handling) instead of an opaque structural class Q. An
            // opaque Q is never recognized as already-satisfied by
            // head_atom_satisfied (it just checks node.has(Q)), so a
            // `soft → ¬(=n r.C) ⊔ D` clause stays perpetually open — even on a
            // node with no matching successor (where ≤0 holds vacuously) — and
            // branches spuriously. AtMost IS satisfaction-checked, so the ≤-part
            // of ¬(=n) reads as satisfied on such nodes → no branch. Sound
            // (representation-faithful, not a semantics change) + complete
            // (clause not dropped; D still derived when the node has the card).
            // Degenerate cases fall through to the opaque-`Q` `_` arm below —
            // NOT `None`, which would make the caller defer the WHOLE clause
            // (a silent MISS if the clause has other contentful disjuncts):
            //   - `DKey` filler: keep the pre-fix behavior (opaque `Q`, clause
            //     retained, wedge-inert; the main tableau's `card_sat` counts
            //     it). Returning `None` here regressed data ontologies.
            //   - `Min(0)` = `≥0` = ⊤: leave to `atomic_name_of` (`Q ⊑ ≥0` is
            //     vacuous, so the `Q` disjunct is trivially assertable — clause
            //     retained, effectively tautological, no drop).
            // Only the common non-degenerate cardinality disjunct gets the new
            // evaluatable `AtMost`/`AtLeast` atom (the actual over-branching fix).
            ConceptExpr::Max(n, role, inner) if self.card_disjunct_atoms => {
                // DKey filler → fall back to the opaque-`Q` path (clause
                // retained, wedge-inert; `card_sat` counts it). `class_id_of`
                // is non-interning, so the guard has no side effect.
                if matches!(self.class_id_of(inner), Some(cid) if self.dkey_classes.contains(&cid))
                {
                    return self.atomic_name_of(c).map(|q| Atom::Class(q, var));
                }
                let role = self.canon_role(role);
                match self.max_qualifier(inner) {
                    MaxQualifier::Named(qual) => Some(Atom::AtMost(role, qual, n, var)),
                    // A non-Horn qualifier needs a body to anchor its choose rule
                    // (#554), which a disjunct lacks: name the disjunct `P` and let
                    // `P ⊑ ≤n R.C` go through `emit_head` (anchored on `P`).
                    // `Vacuous` (`≤n R.⊥` = ⊤) takes the same opaque path.
                    MaxQualifier::Vacuous | MaxQualifier::NotHorn(_) => {
                        self.atomic_name_of(c).map(|q| Atom::Class(q, var))
                    }
                }
            }
            ConceptExpr::Min(n, role, inner) if self.card_disjunct_atoms => {
                // `≥0` = ⊤ (`Q ⊑ ≥0` vacuous → trivially assertable disjunct) or
                // a `DKey` filler → opaque-`Q` path, keeping the clause. Never
                // `None` (which would defer the WHOLE clause = silent MISS).
                if n == 0
                    || matches!(self.class_id_of(inner), Some(cid) if self.dkey_classes.contains(&cid))
                {
                    return self.atomic_name_of(c).map(|q| Atom::Class(q, var));
                }
                let role = self.canon_role(role);
                let qual = self.cardinality_qualifier(inner);
                Some(Atom::AtLeast(role, qual, n, var))
            }
            // Any other compound disjunct (`∀`/`≥n`/`≤n`/`Self`/nested
            // `Or`): name it with a fresh `Q ⊑ disjunct` and use `Q` as
            // the head atom. `atomic_name_of` clausifies `Q ⊑ disjunct`
            // (via `emit_head`), which now covers all these shapes.
            _ => self.atomic_name_of(c).map(|q| Atom::Class(q, var)),
        }
    }

    /// Return the [`ClassId`] naming `c`: itself if already atomic,
    /// else a fresh structural name `Q` with `Q ⊑ c` clausified so
    /// the successor seeded with `Q` carries `c`'s consequences.
    ///
    /// One name per concept within an implication (#900). `= n R.C` needs the name of `C` for its
    /// `≥n` half and, when `C` is itself an exact cardinality, again below its `≤n` half; a
    /// new name each time clausified `C` twice per nesting level. One name is enough: only
    /// `Q ⊑ c` is ever stated about it, so any model of the axioms extends to one with
    /// `Q = c`, whatever number of clauses use `Q`. The names of a `≤n` qualifier
    /// ([`Self::max_qualifier`]), which state the other direction, are not in this map.
    fn atomic_name_of(&mut self, c: ConceptId) -> Option<ClassId> {
        if let Some(cls) = self.class_id_of(c) {
            return Some(cls);
        }
        if let Some(&q) = self.names.get(&c) {
            return Some(q);
        }
        // Fresh Q with Q(x) → c(x). Bounded recursion via emit_head.
        let q = self.fresh_class();
        self.names.insert(c, q);
        self.emit_head(vec![Atom::Class(q, X)], c, X);
        Some(q)
    }
}

/// What [`Clausifier::max_qualifier`] found for a `≤n R.C` filler.
enum MaxQualifier {
    /// Count neighbours in this class (`None`: unqualified), with `C ⊑ Q` already
    /// emitted when `Q` is a fresh name.
    Named(Option<ClassId>),
    /// `C = ⊥`: the bound holds trivially.
    Vacuous,
    /// `C` has no Horn antecedent encoding; the caller must emit the choose rule.
    NotHorn(ConceptId),
}

/// `RUSTDL_MAX_QUALIFIER_COVER` (**default ON**, `=0` reverts, #554): name a
/// compound `≤n R.C` qualifier `Q` with `C ⊑ Q` (see
/// [`Clausifier::max_qualifier`]). Off restores the old `Q ⊑ C`, under which the
/// wedge did not count a neighbour satisfying `C` and could report a trusted `Sat`
/// for an inconsistent `ABox` or an unsatisfiable class.
#[must_use]
pub fn max_qualifier_fix_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_QUALIFIER_COVER").is_none_or(|v| v != "0")
}

/// #600 review: the most trigger-less fallback GCIs (a `DisjointClasses` /
/// `DisjointUnion` pair or member with no body-encodable conjunct) one clausification
/// emits; the rest are deferred and counted. Measured on Fable's K-scaling generator
/// (release, quiet core, 5 reps): K = 2 such axioms cost 0.06–0.10 CPU-s (main
/// 0.02–0.03), K = 3 cost 0.3–0.5 s and the classify was cut. A fallback with a soft
/// trigger is not capped. Which two are admitted depends on axiom order (the order
/// the clausifier visits the normalized axioms in), not on which matter most. #693: a
/// site whose top-level DNF has a disjunct with a soft trigger emits that disjunct
/// uncapped, and only its trigger-less rest takes the slot (or is deferred), within
/// [`SPLIT_SOFT_PER_SITE`] and [`SPLIT_SOFT_BUDGET`].
pub const TRIGGERLESS_FALLBACK_CAP: usize = 2;

/// #693 / #711 review: the most soft disjuncts one trigger-less disjointness site may be
/// split into ([`Clausifier::clausify_fallback`]); a site with more takes the
/// whole-axiom path. Each soft disjunct with a hard conjunct becomes a triggered
/// *disjunctive* clause, and an `And` of `k` unions distributes into `2^k − 1` of them on
/// shared triggers. Measured (release, CPU s, 32 sites sharing the soft classes, main →
/// unbounded split): an `And` of 3 to 5 unions 0.12 → 20–24 and a `DisjointClasses`
/// pair of 3 + 3 unions beside a 200-class chain 0.26 → 29, both cut by the full tier's
/// budget; with this bound they cost main's. Three covers the shapes #693 needs: a union
/// member with a Horn disjunct (1), such a union under one more hard conjunct (1), and a
/// `DisjointUnion` pair of two such members, `(B ⊔ ∀r.C) ⊓ (D ⊔ ∀s.E)` (3). Its price:
/// an `And` of 2 unions on 32 sites costs 0.10 → 0.7 CPU s, with the same answers.
pub const SPLIT_SOFT_PER_SITE: usize = 3;

/// #693 / #711 review: the most soft-disjunct GCIs the split may emit across one
/// clausification; past it, sites take the whole-axiom path. 32 sites of one soft
/// disjunct each (a union member with a Horn disjunct) cost 0.08 → 1.4 CPU s and gain 32
/// subsumptions.
pub const SPLIT_SOFT_BUDGET: usize = 64;

/// `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` (**default ON** since #613; `=0` reverts, #600):
/// a `DisjointClasses` / `DisjointUnion` member that the body encoder rejects (`∀`,
/// `≤n`, `¬`, …), and a `DisjointUnion` covering with a complex member, are
/// clausified through the GCI path (`a ⊓ b ⊑ ⊥`, `member ⊑ class`,
/// `class ⊑ ⊔members`) instead of being deferred. Without it the wedges never see
/// those axioms, and their trusted `Sat` misses inconsistencies, unsatisfiable classes
/// and subsumptions the main tableau finds; `wedge_clauses_deferred` reports the
/// deferrals.
///
/// The fallback's `⊤`-bodied clauses can be costly (one trigger-less axiom beside a
/// 200-class chain: classify 24.4 CPU-s and cut, against 0.06 s without), so the
/// reasoner does not simply clausify with it (#613). It runs the weaker clause set
/// first (`InternalOntology::complex_disjoint = Some(false)`, main's answers at main's
/// cost) and then, only on an ontology with a fallback site
/// (`ClauseStats::complex_disjoint_sites`), the full one under its own budget
/// (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`). A verdict the full run did not reach keeps
/// the weaker run's and is counted in `complex_disjoint_unverified`. The
/// clausifier itself reads this flag only when `InternalOntology::complex_disjoint`
/// is `None`.
#[must_use]
pub fn complex_disjoint_clausify_enabled() -> bool {
    std::env::var_os("RUSTDL_CLAUSIFY_COMPLEX_DISJOINT").is_none_or(|v| v != "0")
}

/// #613: [`ClauseStats::complex_disjoint_sites`] for `internal`, the number of places
/// where #600's fallback applies (0: clausifying with or without it gives the same
/// clauses). A syntactic pre-check skips the clausification when no `DisjointClasses` /
/// `DisjointUnion` axiom has a member that is not a class name or a nominal, which is
/// necessary for a site; only an ontology that passes it pays a clausification.
#[must_use]
pub fn complex_disjoint_sites(internal: &InternalOntology) -> usize {
    let compound = |c: &ConceptId| {
        !matches!(
            internal.concepts.get(*c),
            ConceptExpr::Atomic(_) | ConceptExpr::Nominal(_)
        )
    };
    let candidate = internal.axioms.iter().any(|ax| match ax {
        Axiom::DisjointClasses(ids) => ids.iter().any(compound),
        Axiom::DisjointUnion { members, .. } => members.iter().any(compound),
        _ => false,
    });
    if !candidate {
        return 0;
    }
    let mut weak = internal.clone();
    weak.complex_disjoint = Some(false);
    clausify_with_stats(&weak).1.complex_disjoint_sites
}

/// Clausify an ontology into DL-clauses. Runs NNF then a
/// structural transformation over the GCI axioms (H1c). Returns
/// the clauses; does **not** reason.
#[must_use]
pub fn clausify(internal: &InternalOntology) -> Vec<DlClause> {
    clausify_with_stats(internal).0
}

/// Build the HF2 `RBox` inverse-pair canonicalization map from
/// `InverseObjectProperties(R, S)` axioms: `S ≡ R⁻`, so rewrite role
/// `S` to `R⁻`. Only the common both-named case is handled; cycles
/// and re-declarations are skipped (first declaration wins).
fn build_inverse_canon(axioms: &[Axiom]) -> HashMap<RoleId, Role> {
    let mut m: HashMap<RoleId, Role> = HashMap::new();
    for ax in axioms {
        if let Axiom::InverseObjectProperties(a, b) = ax {
            if a.is_inverse() || b.is_inverse() {
                continue;
            }
            // Self-inverse: InverseObjectProperties(p, p). The semantic content is
            // `p ≡ p⁻` (symmetric role), which is captured by `mark_symmetric` in
            // `build_role_hierarchy`. Adding `p → Inverse(p)` to the canon rewrite
            // map would make every mention of `p` in clauses an inverse atom and
            // BLOCK a subsequent `InverseObjectProperties(p, q)` axiom from mapping
            // `q → Inverse(p)` (the `m.contains_key(&r.role_id())` guard fires).
            // Skip self-inverse axioms here; the symmetric-set path handles them.
            let (r, s) = (*a, *b);
            if r.role_id() == s.role_id() {
                continue;
            }
            // S ≡ R⁻ : map S's id to R⁻. Skip if either role is already
            // a key or value-base, to avoid rewrite cycles.
            if m.contains_key(&r.role_id()) || m.contains_key(&s.role_id()) {
                continue;
            }
            m.insert(s.role_id(), r.flip());
        }
    }
    m
}

/// Directed simple inclusions. Inverting both ends preserves inclusion.
/// A chain cannot justify lifting a single edge.
fn simple_role_inclusions(c: &Clausifier, axioms: &[Axiom]) -> HashMap<Role, Vec<Role>> {
    let mut supers = HashMap::<_, Vec<_>>::new();
    let mut include = |sub, sup| {
        let (a, b) = (c.canon_role(sub), c.canon_role(sup));
        supers.entry(a).or_default().push(b);
        supers.entry(a.flip()).or_default().push(b.flip());
    };
    for ax in axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: crate::ontology::SubRolePath::Role(sub),
                sup,
            } => include(*sub, *sup),
            // #883: canon_role is a one-step spelling rewrite. Keep every
            // declaration in the graph, including pairs it skipped. a ≡ b⁻.
            Axiom::InverseObjectProperties(a, b) => {
                include(*a, b.flip());
                include(b.flip(), *a);
            }
            Axiom::EquivalentObjectProperties(roles) => {
                for pair in roles.windows(2) {
                    include(pair[0], pair[1]);
                    include(pair[1], pair[0]);
                }
            }
            _ => {}
        }
    }
    supers
}

fn reachable<T: Copy + Eq + std::hash::Hash>(start: T, graph: &HashMap<T, Vec<T>>) -> HashSet<T> {
    let mut seen = HashSet::from([start]);
    let mut pending = vec![start];
    while let Some(node) = pending.pop() {
        for &next in graph.get(&node).into_iter().flatten() {
            if seen.insert(next) {
                pending.push(next);
            }
        }
    }
    seen
}

/// #765: for a generated R(x,y) with D(y), prove D(x) only if two
/// successors of y coincide under a common unqualified maximum of one.
/// One is x via inverse(R). The other is y itself or a required D successor.
/// Keep the original generator and copy all its premises.
fn add_functional_self_consequences(clausifier: &mut Clausifier, axioms: &[Axiom]) {
    // A ⊑ D and D ⊑ ∃r.A can supply a return without a direct A loop.
    // Only the reachability check below can establish that inheritance.
    let mut inheritance = false;
    let mut typed_edge = false;
    let has_return =
        clausifier
            .clauses
            .iter()
            .any(|cl| match (cl.body.as_slice(), cl.head.as_slice()) {
                ([Atom::Class(_, node)], [Atom::Role(_, left, right)]) => {
                    node == left && left == right
                }
                ([Atom::Class(_, node)], [Atom::Class(_, target)]) => {
                    inheritance |= node == target;
                    inheritance && typed_edge
                }
                (
                    [Atom::Class(class, node)],
                    [
                        Atom::Exists(_, filler, source)
                        | Atom::AtLeast(_, Some(filler), 1.., source),
                    ],
                ) => {
                    typed_edge |= node == source;
                    node == source && (class == filler || inheritance)
                }
                _ => false,
            });
    if !has_return {
        return;
    }
    let mut functional: HashSet<_> = axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(role) => Some(clausifier.canon_role(*role)),
            Axiom::InverseFunctionalRole(role) => Some(clausifier.canon_role(role.flip())),
            _ => None,
        })
        .collect();
    let mut classes = HashMap::<_, Vec<_>>::new();
    let mut edges = HashMap::<_, Vec<_>>::new();
    let mut scoped = HashMap::<_, Vec<_>>::new();
    let mut domains = HashMap::<_, Vec<_>>::new();
    for cl in &clausifier.clauses {
        match (cl.body.as_slice(), cl.head.as_slice()) {
            ([Atom::Class(class, source)], [Atom::Class(filler_class, target_node)])
                if source == target_node =>
            {
                classes.entry(*class).or_default().push(*filler_class);
            }
            ([Atom::Class(class, source)], [Atom::Role(role, left, right)])
                if source == left && left == right =>
            {
                edges
                    .entry(*class)
                    .or_default()
                    .extend([(*role, None, true), (role.flip(), None, true)]);
            }
            ([Atom::Class(class, source)], [Atom::Exists(role, filler_class, target_node)])
                if source == target_node =>
            {
                edges
                    .entry(*class)
                    .or_default()
                    .push((*role, Some(*filler_class), false));
            }
            (
                [Atom::Class(class, source)],
                [Atom::AtLeast(role, filler_class, 1.., target_node)],
            ) if source == target_node => {
                edges
                    .entry(*class)
                    .or_default()
                    .push((*role, *filler_class, false));
            }
            ([], [Atom::AtMost(role, None, 1, _)]) => {
                functional.insert(*role);
            }
            ([Atom::Class(class, source)], [Atom::AtMost(role, None, 1, target_node)])
                if source == target_node =>
            {
                scoped.entry(*class).or_default().push(*role);
            }
            (
                [Atom::Role(edge_role, source, target_node)],
                [Atom::AtMost(role, None, 1, bound_node)],
            ) if source != target_node && (bound_node == source || bound_node == target_node) => {
                let outward = if bound_node == source {
                    *edge_role
                } else {
                    edge_role.flip()
                };
                domains.entry(outward).or_default().push((None, *role));
            }
            (
                [
                    Atom::Role(edge_role, source, target_node),
                    Atom::Class(filler_class, member),
                ],
                [Atom::AtMost(role, None, 1, bound_node)],
            ) if source != target_node && bound_node == source && member == target_node => {
                domains
                    .entry(*edge_role)
                    .or_default()
                    .push((Some(*filler_class), *role));
            }
            _ => {}
        }
    }
    if functional.is_empty() && scoped.is_empty() && domains.is_empty() {
        return;
    }
    let roles = simple_role_inclusions(clausifier, axioms);
    // Only traverse class paths for roles that could have a usable maximum.
    let bound_roles: HashSet<_> = functional
        .iter()
        .copied()
        .chain(scoped.values().flatten().copied())
        .chain(domains.values().flatten().map(|&(_, bound)| bound))
        .collect();
    let mut targets = HashMap::new();
    let mut proven = HashMap::new();
    let mut extra = Vec::new();
    for cl in &clausifier.clauses {
        let [Atom::Exists(role, class, source) | Atom::AtLeast(role, Some(class), 1.., source)] =
            cl.head.as_slice()
        else {
            continue;
        };
        if cl.body.contains(&Atom::Class(*class, *source)) {
            continue;
        }
        let target = targets.entry(*role).or_insert_with(|| {
            let mut candidates = reachable(role.flip(), &roles);
            candidates.retain(|r| bound_roles.contains(r));
            candidates
        });
        if target.is_empty() {
            continue;
        }
        if *proven.entry((*class, *role)).or_insert_with(|| {
            let types = reachable(*class, &classes);

            let mut bounds: HashSet<_> = types
                .iter()
                .filter_map(|t| scoped.get(t))
                .flatten()
                .copied()
                .collect();
            let mut returns = HashSet::new();
            for &(edge, filler, is_loop) in types.iter().filter_map(|t| edges.get(t)).flatten() {
                for sup in reachable(edge, &roles) {
                    if (is_loop || filler == Some(*class)) && target.contains(&sup) {
                        returns.insert(sup);
                    }
                    for &(required, bound) in domains.get(&sup).into_iter().flatten() {
                        if required.is_none()
                            || required == filler
                            || (is_loop
                                && required
                                    .is_some_and(|filler_class| types.contains(&filler_class)))
                        {
                            bounds.insert(bound);
                        }
                    }
                }
            }
            returns
                .iter()
                .any(|edge_role| functional.contains(edge_role) || bounds.contains(edge_role))
        }) {
            extra.push(DlClause {
                body: cl.body.clone(),
                head: vec![Atom::Class(*class, *source)],
            });
        }
    }
    clausifier.clauses.extend(extra);
}

/// What the clauses leave out (#896): each axiom with a deferred part or a cardinality of
/// data values, over `pool`.
#[derive(Debug, Default)]
pub struct Deferred {
    pub pool: ConceptPool,
    pub axioms: Vec<Axiom>,
    /// Something was deferred that belongs to no single axiom.
    pub other: bool,
}

/// Clausify and also return the coverage [`ClauseStats`].
#[must_use]
pub fn clausify_with_stats(internal: &InternalOntology) -> (Vec<DlClause>, ClauseStats) {
    let (clauses, stats, _) = clausify_with_deferred(internal);
    (clauses, stats)
}

/// [`clausify_with_stats`] and the axioms behind [`ClauseStats::deferred`], with those that
/// lose a cardinality of data values, which the statistics do not count.
#[must_use]
pub fn clausify_with_deferred(
    internal: &InternalOntology,
) -> (Vec<DlClause>, ClauseStats, Deferred) {
    let mut internal = internal.clone();
    let normalized = nnf_axioms(&mut internal);
    let num_classes =
        u32::try_from(internal.vocabulary.num_classes()).expect("class count fits in u32");
    let num_individuals =
        u32::try_from(internal.vocabulary.num_individuals()).expect("individual count fits in u32");
    // Reserve `[num_classes, num_classes + num_individuals)` for the
    // nominal classes; structural names start after them.
    let nominal_base = num_classes;
    let first_fresh = num_classes
        .checked_add(num_individuals)
        .expect("class+individual count fits in u32");
    let inverse_canon = build_inverse_canon(&normalized);
    let dkey_classes: std::collections::HashSet<ClassId> = internal
        .vocabulary
        .classes()
        .filter(|(_, iri)| crate::is_dkey_iri(iri))
        .map(|(id, _)| id)
        .collect();
    let complex_disjoint = internal
        .complex_disjoint
        .unwrap_or_else(complex_disjoint_clausify_enabled);
    let mut c = Clausifier::new(
        internal.concepts,
        first_fresh,
        nominal_base,
        inverse_canon,
        dkey_classes,
        complex_disjoint,
    );
    let mut left_out = Vec::new();
    for ax in &normalized {
        let before = c.deferred + c.uncounted;
        c.clausify_axiom(ax);
        if c.deferred + c.uncounted > before {
            left_out.push(ax.clone());
        }
    }
    let by_axiom = c.deferred;
    add_functional_self_consequences(&mut c, &normalized);
    let reflexive = reflexive_role_ids(&normalized, &c);
    if !reflexive.is_empty() {
        apply_reflexive_roles(&mut c, &reflexive);
        add_counted_self_loops(&mut c, &reflexive);
    }
    // Last, so it sees every body the passes above produce (`add_counted_self_loops`
    // appends role atoms).
    let decomposed = if body_decompose_enabled() {
        decompose_wide_bodies(&mut c)
    } else {
        0
    };
    let mut stats = ClauseStats::of(&c.clauses, c.deferred);
    stats.decomposed = decomposed;
    stats.complex_disjoint_sites = c.complex_disjoint_sites;
    let deferred = Deferred {
        other: c.deferred > by_axiom,
        pool: c.pool,
        axioms: left_out,
    };
    (c.clauses, stats, deferred)
}

/// Split every clause body over [`MAX_BODY_VARS`] into named branches (#353; see
/// [`body_decompose_enabled`]). Returns how many clauses were rewritten. A body
/// that cannot be split stays as it is and is counted in [`ClauseStats::refused`].
fn decompose_wide_bodies(c: &mut Clausifier) -> usize {
    let mut memo: HashMap<Vec<Atom>, ClassId> = HashMap::new();
    let mut named: Vec<DlClause> = Vec::new();
    let mut rewritten = 0;
    let clauses = std::mem::take(&mut c.clauses);
    let mut out = Vec::with_capacity(clauses.len());
    for cl in clauses {
        if body_var_count(&cl.body) <= MAX_BODY_VARS
            || cl
                .body
                .iter()
                .any(|a| !matches!(a, Atom::Class(..) | Atom::Role(..)))
        {
            out.push(cl);
            continue;
        }
        let keep = head_vars(&cl.head);
        if let Some(body) = name_branches(&cl.body, X, &keep, c, &mut memo, &mut named) {
            rewritten += 1;
            out.push(DlClause {
                body,
                head: cl.head,
            });
        } else {
            out.push(cl);
        }
    }
    out.extend(named);
    c.clauses = out;
    rewritten
}

/// The non-`X` variables a head mentions. A body branch binding one of them must
/// stay inline, or the head would lose the binding.
fn head_vars(head: &[Atom]) -> Vec<Var> {
    let mut vars = Vec::new();
    let mut add = |v: Var| {
        if v != X && !vars.contains(&v) {
            vars.push(v);
        }
    };
    for a in head {
        match *a {
            Atom::Class(_, v)
            | Atom::Exists(_, _, v)
            | Atom::AtMost(_, _, _, v)
            | Atom::AtLeast(_, _, _, v) => add(v),
            Atom::Role(_, u, v) | Atom::Equal(u, v) => {
                add(u);
                add(v);
            }
        }
    }
    vars
}

/// Replace each child subtree of `root` in `atoms` (a body whose role atoms form a
/// tree rooted at `root`) by one atom `E(root)`, emitting `subtree → E(X)` into
/// `named`, with `root` renamed to `X`. A subtree still over the cap is first split
/// the same way one level down. A subtree that mentions a `keep` variable stays
/// inline. Returns `None`, and leaves the caller's clause untouched, when the body
/// is not a tree from `root`, when an atom spans two subtrees, or when nothing was
/// named.
///
/// Not every over-cap body ends under the cap. An inline (head-variable) subtree is
/// not split further, nor is a subtree whose root has a second edge from `root` or
/// whose atoms mention `root` below its first level. Such a clause is still pushed;
/// the wedge refuses it, and it is counted in [`ClauseStats::refused`], a MISS, never
/// a false positive.
fn name_branches(
    atoms: &[Atom],
    root: Var,
    keep: &[Var],
    c: &mut Clausifier,
    memo: &mut HashMap<Vec<Atom>, ClassId>,
    named: &mut Vec<DlClause>,
) -> Option<Vec<Atom>> {
    crate::nesting::deep(|| {
        // Tree edges, discovered as `eval_order` does: an atom whose source is bound
        // and whose target is not binds the target; one with both ends bound is a
        // filter.
        let mut parent: HashMap<Var, Var> = HashMap::new();
        let mut bound: Vec<Var> = vec![root];
        let mut placed = vec![false; atoms.len()];
        loop {
            let mut progressed = false;
            for (i, a) in atoms.iter().enumerate() {
                if let Atom::Role(_, u, v) = *a
                    && !placed[i]
                    && bound.contains(&u)
                {
                    placed[i] = true;
                    progressed = true;
                    if !bound.contains(&v) {
                        bound.push(v);
                        parent.insert(v, u);
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        if atoms
            .iter()
            .zip(&placed)
            .any(|(a, p)| matches!(a, Atom::Role(..)) && !p)
        {
            return None; // disconnected from `root`
        }
        // The child of `root` whose subtree contains `v` (`None` for `root` itself).
        let top = |v: Var| -> Option<Var> {
            if v == root {
                return None;
            }
            let mut w = v;
            while let Some(&p) = parent.get(&w) {
                if p == root {
                    return Some(w);
                }
                w = p;
            }
            // A variable no role atom binds (a class atom on an unbound variable):
            // not a tree body.
            Some(Var::MAX)
        };
        let mut root_atoms: Vec<Atom> = Vec::new();
        let mut groups: Vec<(Var, Vec<Atom>)> = Vec::new();
        for a in atoms {
            let vars: Vec<Var> = match *a {
                Atom::Class(_, v) => vec![v],
                Atom::Role(_, u, v) => vec![u, v],
                _ => return None,
            };
            let mut tops = vars.iter().filter_map(|&v| top(v));
            let first = tops.next();
            if tops.any(|t| Some(t) != first) {
                return None; // spans two subtrees
            }
            match first {
                None => root_atoms.push(*a),
                Some(Var::MAX) => return None,
                Some(t) => match groups.iter_mut().find(|(g, _)| *g == t) {
                    Some((_, g)) => g.push(*a),
                    None => groups.push((t, vec![*a])),
                },
            }
        }
        let mut any_named = false;
        let mut result = root_atoms;
        for (t, group) in groups {
            let group_vars: Vec<Var> = group
                .iter()
                .flat_map(|a| match *a {
                    Atom::Class(_, v) => vec![v],
                    Atom::Role(_, u, v) => vec![u, v],
                    _ => vec![],
                })
                .collect();
            if group_vars.iter().any(|v| keep.contains(v)) {
                result.extend(group);
                continue;
            }
            let mut sub = group;
            if body_var_count_from(&sub, root) > MAX_BODY_VARS {
                // Split one level down: below `t`, every atom must avoid `root`.
                let (edge, inner): (Vec<Atom>, Vec<Atom>) = sub
                    .iter()
                    .partition(|a| matches!(a, Atom::Role(_, u, v) if *u == root && *v == t));
                let inner_mentions_root = inner.iter().any(|a| match *a {
                    Atom::Class(_, v) => v == root,
                    Atom::Role(_, u, v) => u == root || v == root,
                    _ => false,
                });
                if edge.len() == 1
                    && !inner_mentions_root
                    && let Some(reduced) = name_branches(&inner, t, &[], c, memo, named)
                {
                    sub = edge.into_iter().chain(reduced).collect();
                }
            }
            let body = renumber(&sub, root);
            let e = if let Some(&e) = memo.get(&body) {
                e
            } else {
                let e = c.fresh_class();
                memo.insert(body.clone(), e);
                named.push(DlClause {
                    body,
                    head: vec![Atom::Class(e, X)],
                });
                e
            };
            result.push(Atom::Class(e, root));
            any_named = true;
        }
        any_named.then_some(result)
    })
}

/// [`distinct_vars`] over `atoms`' role atoms, counting `root` in place of `X`.
fn body_var_count_from(atoms: &[Atom], root: Var) -> usize {
    distinct_vars(atoms.iter().filter_map(|a| match *a {
        Atom::Role(_, u, v) => Some((if u == root { X } else { u }, if v == root { X } else { v })),
        _ => None,
    }))
}

/// `atoms` with `root` renamed to `X` and every other variable renumbered `1..` in
/// order of first appearance, so equal branches get equal bodies (the memo key).
fn renumber(atoms: &[Atom], root: Var) -> Vec<Atom> {
    let mut map: Vec<(Var, Var)> = vec![(root, X)];
    let mut var = |v: Var| -> Var {
        if let Some(&(_, w)) = map.iter().find(|(o, _)| *o == v) {
            w
        } else {
            let w = Var::try_from(map.len()).expect("var count fits u32");
            map.push((v, w));
            w
        }
    };
    atoms
        .iter()
        .map(|a| match *a {
            Atom::Class(k, v) => Atom::Class(k, var(v)),
            Atom::Role(r, u, v) => {
                let u = var(u);
                Atom::Role(r, u, var(v))
            }
            other => other,
        })
        .collect()
}

/// Canonical ids of every reflexive role: those declared
/// `ReflexiveObjectProperty`, closed through inverse declarations,
/// equivalences and upward through `SubObjectPropertyOf` (a super-role of a reflexive role is
/// reflexive). Keyed by role id, because
/// `r` is reflexive iff `r⁻` is.
fn reflexive_role_ids(axioms: &[Axiom], c: &Clausifier) -> std::collections::HashSet<RoleId> {
    let mut set: std::collections::HashSet<RoleId> = axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::ReflexiveRole(r) => Some(c.canon_role(*r).role_id()),
            _ => None,
        })
        .collect();
    if set.is_empty() {
        return set;
    }
    let supers = simple_role_inclusions(c, axioms);
    let mut pending: Vec<_> = set.iter().copied().collect();
    while let Some(id) = pending.pop() {
        // Every inclusion has its inverse mirror, so one polarity suffices
        // for loops. Only the loop proof may discard the target polarity.
        for sup in supers.get(&Role::named(id)).into_iter().flatten() {
            if set.insert(sup.role_id()) {
                pending.push(sup.role_id());
            }
        }
    }
    set
}

/// Cap on clauses derived by [`apply_reflexive_roles`]; past it the remaining
/// derivations are deferred (sound: a missing clause only weakens the theory).
const REFLEXIVE_DERIVED_CAP: usize = 4096;

/// Apply reflexivity of each role in `reflexive` to the clause set without
/// materialising self-loop edges. A body atom `R(a, b)` on a reflexive `R` is
/// always satisfiable with `b = a` (every node is its own `R`-successor), so
/// for each such atom the clause is copied with `b` replaced by `a` and the atom
/// dropped — e.g. `Range(r, C)`'s `r(X,y) → C(y)` also yields `→ C(X)`, i.e.
/// `⊤ ⊑ C`. Derived clauses are processed in turn, so several reflexive atoms in
/// one body are all covered.
///
/// An earlier version emitted the empty-body clause `→ R(X,X)` instead, which
/// is exact but put a self-loop on every node and cost 3–5× wall on
/// reflexive-bearing ORE ontologies for no change in their answers. This form
/// gives up two effects of a real self-loop, both in the MISS direction only:
/// a node does not count itself toward a `≤n` on `R`, and is never its own
/// `∃R` witness. The first is restored where it can matter by
/// [`add_counted_self_loops`].
fn apply_reflexive_roles(cz: &mut Clausifier, reflexive: &std::collections::HashSet<RoleId>) {
    let is_reflexive =
        |atom: &Atom| matches!(atom, Atom::Role(role, _, _) if reflexive.contains(&role.role_id()));
    let mut seen: Vec<DlClause> = Vec::new();
    let mut queue: Vec<DlClause> = cz
        .clauses
        .iter()
        .filter(|clause| clause.body.iter().any(is_reflexive))
        .cloned()
        .collect();
    let mut derived = 0usize;
    while let Some(clause) = queue.pop() {
        for (idx, atom) in clause.body.iter().enumerate() {
            let Atom::Role(role, src, tgt) = *atom else {
                continue;
            };
            if !reflexive.contains(&role.role_id()) {
                continue;
            }
            // Contract `b` into `a`, keeping `X` as the central variable.
            let (keep, drop) = if tgt == X { (tgt, src) } else { (src, tgt) };
            let sub = |var: Var| if var == drop { keep } else { var };
            let body: Vec<Atom> = clause
                .body
                .iter()
                .enumerate()
                .filter(|&(other, _)| other != idx)
                .map(|(_, at)| substitute_atom(*at, &sub))
                .collect();
            let head: Vec<Atom> = clause
                .head
                .iter()
                .map(|at| substitute_atom(*at, &sub))
                .collect();
            // A derived clause that always holds adds nothing, and two kinds
            // occur: a tautology (a head atom is also in the body — what
            // contracting transitivity `r(X,y) ∧ r(y,z) → r(X,z)` produces) and
            // a head that is a reflexive self-loop `R(v,v)`, already true.
            // Contracting the tautology `r(X,z) → r(X,z)` once more would emit
            // `→ r(X,X)` and reintroduce the self-loop on every node by a side
            // route, which is what this encoding exists to avoid.
            if head.iter().any(|atom| body.contains(atom))
                || head
                    .iter()
                    .any(|atom| matches!(atom, Atom::Role(role, u, v) if u == v && reflexive.contains(&role.role_id())))
            {
                continue;
            }
            let new = DlClause { body, head };
            if seen.contains(&new) {
                continue;
            }
            if derived == REFLEXIVE_DERIVED_CAP {
                cz.defer("reflexive-derived-cap");
                return;
            }
            derived += 1;
            seen.push(new.clone());
            if new.body.iter().any(is_reflexive) {
                queue.push(new.clone());
            }
            cz.clauses.push(new);
        }
    }
}

/// `RUSTDL_REFLEXIVE_MAX_ZERO_LOOP` (**default ON**, `=0` reverts, #535): whether
/// [`add_counted_self_loops`] puts the self-loop under a `≤0` bound on a reflexive
/// role without waiting for an `R`-edge.
#[must_use]
pub fn reflexive_max_zero_loop_enabled() -> bool {
    std::env::var_os("RUSTDL_REFLEXIVE_MAX_ZERO_LOOP").is_none_or(|v| v != "0")
}

/// Materialise the self-loop `R(v,v)` where a node can count it: wherever a
/// clause asserts `≤n R` (functional included) on a reflexive `R` at `v` and
/// `v` already has an `R`-edge, and, for `n = 0`, wherever the clause's body
/// holds, with no edge needed (#535, `RUSTDL_REFLEXIVE_MAX_ZERO_LOOP`). [`apply_reflexive_roles`] never builds the
/// self-loop, so without this a node is not its own `R`-successor under the
/// bound, and `Reflexive(r)` + `Functional(r)` + `A ⊑ ∃r.B` misses `A ⊑ B`
/// (#192 gap 1): the `B`-witness must be `A` itself.
///
/// Each emitted clause, `body ∧ R(v,z) → R(v,v)` or (for `≤0`) `body → R(v,v)`,
/// is entailed, since `R(v,v)` holds of every element. For `n ≥ 1` the `R(v,z)`
/// guard keeps the loop off nodes with no `R`-edge, where it cannot change a
/// count; the every-node `→ R(X,X)` is what cost 3–5× (see
/// [`apply_reflexive_roles`]). A `≤0` node needs no other edge to be violated, so
/// its loop is unguarded; it fires only where the `≤0` clause's body does.
/// Only the loop is added; a compound `C` in `≤n R.C` is checked against it (and
/// against any `R`-successor) through the `C ⊑ Q` cover of
/// [`Clausifier::max_qualifier`] (#554), whose choose-rule clause `body ∧ R(x,y) →
/// …` [`apply_reflexive_roles`] contracts onto `x`. An `R`-predecessor, which
/// `distinct_role_succ` also counts, does not trigger the guard; that case
/// stays a miss.
fn add_counted_self_loops(cz: &mut Clausifier, reflexive: &std::collections::HashSet<RoleId>) {
    let mut new: Vec<DlClause> = Vec::new();
    for clause in &cz.clauses {
        for atom in &clause.head {
            let Atom::AtMost(role, _, n, v) = *atom else {
                continue;
            };
            if !reflexive.contains(&role.role_id()) {
                continue;
            }
            // #535: a `≤0 R` bound needs no other edge to be violated: `v` is its
            // own `R`-successor. The guard below waits for an `R`-edge that a `≤0`
            // node never gets, so `Reflexive(r)` + `a : ≤0 r` read consistent.
            // Emit the self-loop on the clause's own body instead (still entailed;
            // `≤0` heads are rare, so this is not the every-node loop that cost
            // 3–5×).
            if n == 0 && reflexive_max_zero_loop_enabled() {
                let derived = DlClause {
                    body: clause.body.clone(),
                    head: vec![Atom::Role(role, v, v)],
                };
                if !new.contains(&derived) {
                    new.push(derived);
                }
                continue;
            }
            let fresh = clause
                .body
                .iter()
                .chain(&clause.head)
                .flat_map(atom_vars)
                .max()
                .map_or(X + 1, |m| m + 1);
            let mut body = clause.body.clone();
            body.push(Atom::Role(role, v, fresh));
            let derived = DlClause {
                body,
                head: vec![Atom::Role(role, v, v)],
            };
            if !new.contains(&derived) {
                new.push(derived);
            }
        }
    }
    cz.clauses.extend(new);
}

/// The variables `atom` mentions.
fn atom_vars(atom: &Atom) -> Vec<Var> {
    match *atom {
        Atom::Class(_, v)
        | Atom::Exists(_, _, v)
        | Atom::AtMost(_, _, _, v)
        | Atom::AtLeast(_, _, _, v) => vec![v],
        Atom::Role(_, u, v) | Atom::Equal(u, v) => vec![u, v],
    }
}

/// `atom` with every variable mapped through `sub`.
fn substitute_atom(atom: Atom, sub: &impl Fn(Var) -> Var) -> Atom {
    match atom {
        Atom::Class(k, v) => Atom::Class(k, sub(v)),
        Atom::Role(r, u, v) => Atom::Role(r, sub(u), sub(v)),
        Atom::Exists(r, k, v) => Atom::Exists(r, k, sub(v)),
        Atom::AtMost(r, q, n, v) => Atom::AtMost(r, q, n, sub(v)),
        Atom::AtLeast(r, q, n, v) => Atom::AtLeast(r, q, n, sub(v)),
        Atom::Equal(u, v) => Atom::Equal(sub(u), sub(v)),
    }
}

/// Per-category breakdown of what the clausifier still defers — the
/// HF1 coverage census (the exact constructs the sound clausifier must
/// learn to handle). Returns `(kind, count)` sorted by kind.
#[must_use]
pub fn deferred_census(internal: &InternalOntology) -> Vec<(&'static str, usize)> {
    let mut internal = internal.clone();
    let normalized = nnf_axioms(&mut internal);
    let num_classes =
        u32::try_from(internal.vocabulary.num_classes()).expect("class count fits in u32");
    let num_individuals =
        u32::try_from(internal.vocabulary.num_individuals()).expect("individual count fits in u32");
    let first_fresh = num_classes
        .checked_add(num_individuals)
        .expect("class+individual count fits in u32");
    let inverse_canon = build_inverse_canon(&normalized);
    // Census is a coverage count, not a wedge run — `dkey_classes`
    // (cardinality-head suppression) is irrelevant here.
    let complex_disjoint = internal
        .complex_disjoint
        .unwrap_or_else(complex_disjoint_clausify_enabled);
    let mut c = Clausifier::new(
        internal.concepts,
        first_fresh,
        num_classes,
        inverse_canon,
        std::collections::HashSet::new(),
        complex_disjoint,
    );
    for ax in &normalized {
        c.clausify_axiom(ax);
    }
    let reflexive = reflexive_role_ids(&normalized, &c);
    if !reflexive.is_empty() {
        apply_reflexive_roles(&mut c, &reflexive);
        add_counted_self_loops(&mut c, &reflexive);
    }
    c.deferred_kinds.into_iter().collect()
}

/// Shape histogram of a clause set, for the `rustdl clause-stats`
/// diagnostic. `deferred` counts head constructs the H0 clausifier
/// doesn't yet handle (cardinality, nominals, deep shapes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClauseStats {
    pub total: usize,
    pub horn: usize,
    pub disjunctive: usize,
    pub bottom_headed: usize,
    pub with_exists_head: usize,
    pub deferred: usize,
    /// Clauses whose over-cap body was split into named branches (#353).
    pub decomposed: usize,
    /// Clauses whose body is still over [`MAX_BODY_VARS`] after that pass. The
    /// wedge refuses them, so their constraint is not enforced. A clause the pass
    /// rewrote but could not bring under the cap counts in both fields. This uses
    /// the shipped cap even under `RUSTDL_WIDE_BODY_VARS=1`, which lets the wedge
    /// accept up to 16 variables.
    pub refused: usize,
    /// #613: `DisjointClasses` / `DisjointUnion` parts whose member the body encoder
    /// rejects (a pair, a `member ⊑ class`, a covering): the places where #600's
    /// fallback applies. Counted whatever the mode, so a run without the fallback can
    /// tell whether a run with it would see a different clause set (0: identical).
    pub complex_disjoint_sites: usize,
}

impl ClauseStats {
    #[must_use]
    fn of(clauses: &[DlClause], deferred: usize) -> Self {
        let mut s = ClauseStats {
            total: clauses.len(),
            deferred,
            ..ClauseStats::default()
        };
        for cl in clauses {
            if cl.is_bottom_headed() {
                s.bottom_headed += 1;
            }
            if cl.is_horn() {
                s.horn += 1;
            } else {
                s.disjunctive += 1;
            }
            if cl.head.iter().any(|a| matches!(a, Atom::Exists(..))) {
                s.with_exists_head += 1;
            }
            if body_var_count(&cl.body) > MAX_BODY_VARS {
                s.refused += 1;
            }
        }
        s
    }
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod tests {
    use super::*;
    use crate::convert::convert_ontology;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::io::Cursor;

    // Normalisation can remove a zero minimum before the rewrite sees it.
    // Pin the positive-edge premise on the actual clause shapes.
    #[test]
    fn zero_minimum_cannot_discharge_a_witness_domain() {
        let [a, b, e] = [0, 1, 2].map(ClassId::new);
        let [r, s] = [0, 1].map(|i| Role::Named(RoleId::new(i)));
        for n in [0, 1] {
            let mut c = Clausifier::new(
                ConceptPool::new(),
                3,
                3,
                HashMap::new(),
                std::collections::HashSet::new(),
                false,
            );
            let rule = |body, head| DlClause {
                body: vec![body],
                head: vec![head],
            };
            c.clauses = vec![
                rule(Atom::Class(e, X), Atom::Exists(r.flip(), a, X)),
                rule(Atom::Class(a, X), Atom::Role(r, X, X)),
                rule(Atom::Class(a, X), Atom::AtLeast(s, Some(b), n, X)),
                rule(Atom::Role(s, X, X + 1), Atom::AtMost(r, None, 1, X)),
            ];
            add_functional_self_consequences(&mut c, &[]);
            assert_eq!(
                c.clauses
                    .contains(&rule(Atom::Class(e, X), Atom::Class(a, X))),
                n == 1
            );
        }
    }

    #[test]
    fn one_edge_cannot_discharge_a_chain_domain() {
        for (sub, expected) in [("ObjectPropertyChain(:s :s)", false), (":s", true)] {
            let src = format!(
                "{HEADER}Ontology(
                SubObjectPropertyOf({sub} :u)
                ObjectPropertyDomain(:u ObjectMaxCardinality(1 :r))
                SubClassOf(:A ObjectSomeValuesFrom(:s :B))
                SubClassOf(:A ObjectHasSelf(:r))
                SubClassOf(:E ObjectSomeValuesFrom(ObjectInverseOf(:r) :A)))"
            );
            let (onto, _): (SetOntology<RcStr>, _) =
                read(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
            let internal = convert_ontology(&onto).expect("convert");
            let class = |iri| Atom::Class(internal.vocabulary.class_id(iri).expect("class"), X);
            let consequence = DlClause {
                body: vec![class("http://x/E")],
                head: vec![class("http://x/A")],
            };
            assert_eq!(
                clausify(&internal).contains(&consequence),
                expected,
                "{sub}"
            );
        }
    }

    #[test]
    fn functional_return_does_not_repeat_a_body_atom() {
        let (clauses, _) = clausify_ofn(&format!(
            "{HEADER}Ontology(
            FunctionalObjectProperty(:r)
            SubClassOf(:A ObjectHasSelf(:r))
            SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :A)))"
        ));
        assert!(
            clauses
                .iter()
                .any(|cl| matches!(cl.head.as_slice(), [Atom::Exists(..)]))
        );
        assert!(!clauses.iter().any(
            |cl| matches!(cl.head.as_slice(), [atom @ Atom::Class(..)] if cl.body.contains(atom))
        ));
    }

    fn clausify_ofn(src: &str) -> (Vec<DlClause>, ClauseStats) {
        let mut reader = Cursor::new(src);
        let (onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parse");
        let internal = convert_ontology(&onto).expect("convert");
        clausify_with_stats(&internal)
    }

    const HEADER: &str = "Prefix(:=<http://x/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// #353: `(∃s₁.S₁ ⊓ … ⊓ ∃sₙ.Sₙ) ⊑ G`, plus a second GCI sharing its first
    /// `shared` branches.
    fn wide_star(n: u32, shared: u32) -> String {
        use std::fmt::Write as _;
        let mut lhs = String::new();
        for i in 1..=n {
            write!(lhs, " ObjectSomeValuesFrom(:s{i} :S{i})").expect("write to String");
        }
        let mut other = String::new();
        for i in 1..=shared {
            write!(other, " ObjectSomeValuesFrom(:s{i} :S{i})").expect("write to String");
        }
        for i in shared + 1..=n {
            write!(other, " ObjectSomeValuesFrom(:t{i} :T{i})").expect("write to String");
        }
        format!(
            "{HEADER}Ontology(<http://x/o>\n\
             SubClassOf(ObjectIntersectionOf({lhs}) :G)\n\
             SubClassOf(ObjectIntersectionOf({other}) :H)\n)\n"
        )
    }

    /// Every body ends at or under the cap, both over-cap clauses are rewritten,
    /// and the rewritten clauses are `E₁(X) ∧ … ∧ Eₙ(X) → head`, each `Eᵢ` the head
    /// of a one-branch clause `sᵢ(X,y) ∧ Sᵢ(y) → Eᵢ(X)`.
    #[test]
    fn an_over_cap_body_is_split_into_named_branches() {
        let (clauses, stats) = clausify_ofn(&wide_star(9, 0));
        assert_eq!(stats.decomposed, 2);
        assert_eq!(stats.refused, 0);
        assert!(
            clauses
                .iter()
                .all(|c| body_var_count(&c.body) <= MAX_BODY_VARS)
        );
        let rewritten: Vec<&DlClause> = clauses
            .iter()
            .filter(|c| c.body.len() == 9 && c.body.iter().all(|a| matches!(a, Atom::Class(_, X))))
            .collect();
        assert_eq!(rewritten.len(), 2, "{clauses:?}");
        let branch_heads: std::collections::HashSet<ClassId> = clauses
            .iter()
            .filter(|c| c.body.len() == 2)
            .filter_map(|c| match c.head.as_slice() {
                [Atom::Class(e, X)] => Some(*e),
                _ => None,
            })
            .collect();
        for c in rewritten {
            for a in &c.body {
                let Atom::Class(e, _) = a else { unreachable!() };
                assert!(branch_heads.contains(e), "{e:?} names no branch");
            }
        }
    }

    /// Identical branches across clauses share one name: 9 + 9 branches with 4 in
    /// common give 14 branch clauses, not 18.
    #[test]
    fn identical_branches_share_one_name() {
        let (clauses, stats) = clausify_ofn(&wide_star(9, 4));
        assert_eq!(stats.decomposed, 2);
        let branches = clauses
            .iter()
            .filter(|c| c.body.len() == 2 && matches!(c.head.as_slice(), [Atom::Class(_, X)]))
            .count();
        assert_eq!(branches, 14);
    }

    /// Under the cap nothing changes.
    #[test]
    fn under_the_cap_nothing_is_split() {
        let (_, stats) = clausify_ofn(&wide_star(7, 0));
        assert_eq!((stats.decomposed, stats.refused), (0, 0));
    }

    #[test]
    fn told_subsumption_is_a_horn_clause() {
        // A ⊑ B  →  A(x) → B(x)
        let (clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
SubClassOf(:A :B)\n)\n"
        ));
        assert!(stats.horn >= 1);
        assert!(
            clauses
                .iter()
                .any(|c| c.body.len() == 1 && c.head.len() == 1)
        );
    }

    #[test]
    fn covering_axiom_yields_a_disjunctive_clause() {
        // A ⊑ B ⊔ C  →  A(x) → B(x) ∨ C(x)
        let (_clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
SubClassOf(:A ObjectUnionOf(:B :C))\n)\n"
        ));
        assert!(
            stats.disjunctive >= 1,
            "expected a disjunctive clause, stats={stats:?}"
        );
    }

    #[test]
    fn disjointness_yields_a_bottom_headed_clause() {
        // DisjointClasses(A, B) → A(x) ∧ B(x) → ⊥
        let (_clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
DisjointClasses(:A :B)\n)\n"
        ));
        assert!(
            stats.bottom_headed >= 1,
            "expected a ⊥-headed clause, stats={stats:?}"
        );
    }

    #[test]
    fn existential_yields_an_exists_head() {
        // A ⊑ ∃R.B  →  A(x) → ∃R.B(x)
        let (_clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(ObjectProperty(:r))\n\
SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n)\n"
        ));
        assert!(
            stats.with_exists_head >= 1,
            "expected an ∃-head clause, stats={stats:?}"
        );
    }

    #[test]
    fn universal_moves_role_into_body() {
        // A ⊑ ∀R.B  →  A(x) ∧ R(x,y) → B(y)
        let (clauses, _stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(ObjectProperty(:r))\n\
SubClassOf(:A ObjectAllValuesFrom(:r :B))\n)\n"
        ));
        // Some clause has a Role atom in its body and a Class head
        // on a non-X variable.
        assert!(clauses.iter().any(|c| {
            c.body.iter().any(|a| matches!(a, Atom::Role(..)))
                && c.head
                    .iter()
                    .any(|a| matches!(a, Atom::Class(_, v) if *v != X))
        }));
    }

    // ---- H3a: antecedent DNF-distribution ----

    /// `A ⊓ (B ⊔ C) ⊑ D` distributes to two Horn clauses
    /// `A⊓B → D` and `A⊓C → D` (the `VegetarianTopping` shape: a
    /// covering union nested inside an antecedent conjunction).
    #[test]
    fn antecedent_conjunction_with_or_distributes_to_horn() {
        let (clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\n\
Declaration(Class(:C))\nDeclaration(Class(:D))\n\
SubClassOf(ObjectIntersectionOf(:A ObjectUnionOf(:B :C)) :D)\n)\n"
        ));
        // No deferral — this used to bail (nested Or in And antecedent).
        assert_eq!(stats.deferred, 0, "should no longer defer; stats={stats:?}");
        // Two Horn clauses, both with head D and a 2-atom body.
        let body_classes = |c: &DlClause| -> Vec<u32> {
            let mut v: Vec<u32> = c
                .body
                .iter()
                .filter_map(|a| match a {
                    Atom::Class(id, _) => Some(id.index()),
                    _ => None,
                })
                .collect();
            v.sort_unstable();
            v
        };
        let d_clauses: Vec<&DlClause> = clauses
            .iter()
            .filter(|c| c.head.len() == 1 && c.body.len() == 2)
            .collect();
        let bodies: Vec<Vec<u32>> = d_clauses.iter().map(|c| body_classes(c)).collect();
        // A=0,B=1,C=2,D=3 in declaration order ⇒ {A,B} and {A,C}.
        assert!(
            bodies.contains(&vec![0, 1]),
            "expected A⊓B body; got {bodies:?}"
        );
        assert!(
            bodies.contains(&vec![0, 2]),
            "expected A⊓C body; got {bodies:?}"
        );
        assert!(
            clauses.iter().all(DlClause::is_horn),
            "distributed clauses must be Horn"
        );
    }

    /// The cross-product cap: an antecedent with more `Or`-branches
    /// than [`ANTECEDENT_DNF_CAP`] would expand to is deferred, not
    /// exploded. Seven binary `Or`s ⇒ 2⁷ = 128 > 64 ⇒ defer.
    #[test]
    fn antecedent_cross_product_over_cap_defers() {
        use std::fmt::Write;
        let mut decls = String::new();
        let mut ors = String::new();
        for i in 0..7 {
            let (l, r) = (format!("L{i}"), format!("R{i}"));
            let _ = write!(
                decls,
                "Declaration(Class(:{l}))\nDeclaration(Class(:{r}))\n"
            );
            let _ = write!(ors, "ObjectUnionOf(:{l} :{r}) ");
        }
        let src = format!(
            "{HEADER}Ontology(\nDeclaration(Class(:D))\n{decls}\
SubClassOf(ObjectIntersectionOf({ors}) :D)\n)\n"
        );
        let (_clauses, stats) = clausify_ofn(&src);
        assert!(
            stats.deferred >= 1,
            "over-cap antecedent must defer; stats={stats:?}"
        );
    }

    // #600: the opt-in fallback's own tests (nothing deferred with the flag on, the
    // trigger-less cap) set `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` and so live in
    // `owl-dl-core/tests/complex_disjoint_flag.rs`, under its env lock.

    /// #600 keeps the fast path: pairs whose members encode as bodies are emitted as
    /// their cross-product, uncapped. Routing them through `A ⊓ B ⊑ ⊥` would put the
    /// product under [`ANTECEDENT_DNF_CAP`]: a 9×9 union pair is 81 clauses, over 64.
    #[test]
    fn encodable_disjoint_pairs_keep_the_uncapped_cross_product() {
        use std::fmt::Write as _;
        let (mut decls, mut a, mut b) = (String::new(), String::new(), String::new());
        for i in 0..9 {
            let _ = write!(
                decls,
                "Declaration(Class(:A{i})) Declaration(Class(:B{i})) "
            );
            let _ = write!(a, ":A{i} ");
            let _ = write!(b, ":B{i} ");
        }
        let src = format!(
            "{HEADER}Ontology(\n{decls}\n\
             DisjointClasses(ObjectUnionOf({a}) ObjectUnionOf({b}))\n)\n"
        );
        let (clauses, stats) = clausify_ofn(&src);
        assert_eq!(stats.deferred, 0, "{stats:?}");
        let bottoms = clauses.iter().filter(|c| c.head.is_empty()).count();
        assert_eq!(bottoms, 81, "one ⊥-clause per alternative pair");
    }

    #[test]
    fn inverse_chain_self_inclusions() {
        use crate::ontology::SubRolePath;
        use Axiom::{EquivalentObjectProperties as EqRoles, InverseObjectProperties as Inv};
        let [p, r, s, u, v, w, t, other] =
            [0, 1, 2, 3, 4, 5, 6, 7].map(|i| Role::named(RoleId::new(i)));
        let sub = |a, b| Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Role(a),
            sup: b,
        };
        let mut axioms = vec![
            Axiom::ReflexiveRole(p),
            Inv(r, p),
            Inv(s, r),
            EqRoles(vec![s, u.flip()]),
            sub(u, v),
            Inv(w, v),
            Inv(t, w),
            sub(other, t),
        ];
        for _ in 0..2 {
            let c = Clausifier::new(
                ConceptPool::new(),
                0,
                0,
                build_inverse_canon(&axioms),
                HashSet::new(),
                false,
            );
            let reflexive = reflexive_role_ids(&axioms, &c);
            for role in [p, r, s, u, v, w, t] {
                assert!(
                    reflexive.contains(&c.canon_role(role).role_id()),
                    "{role:?}"
                );
            }
            assert!(!reflexive.contains(&c.canon_role(other).role_id()));
            axioms.reverse();
        }
    }

    #[test]
    fn inverse_chain_functional_return_preserves_direction() {
        for (edge, expected) in [("ObjectInverseOf(:t)", true), (":t", false)] {
            let (clauses, _) = clausify_ofn(&format!(
                "{HEADER}Ontology(
                InverseObjectProperties(:r :p) InverseObjectProperties(:t :r)
                FunctionalObjectProperty(:p)
                SubClassOf(:A ObjectHasSelf(:t))
                SubClassOf(:E ObjectSomeValuesFrom({edge} :A)))"
            ));
            assert_eq!(
                clauses.iter().any(|c| matches!(
                    (c.body.as_slice(), c.head.as_slice()),
                    ([Atom::Class(_, X)], [Atom::Class(_, X)])
                )),
                expected,
                "{edge}: {clauses:?}"
            );
        }
    }

    /// `ReflexiveObjectProperty(r)` + `ObjectPropertyRange(r, C)` (+ transitivity,
    /// whose contraction must not reintroduce a self-loop): reflexivity is
    /// applied by contracting `r(X,y)` to `y = X`, so the range clause
    /// `r(X,y) → C(y)` also yields the empty-body clause `→ C(X)` (`⊤ ⊑ C`).
    /// Reflexivity used to fall into `clausify_axiom`'s catch-all and vanish.
    #[test]
    fn reflexive_role_contracts_role_bodies() {
        let (clauses, _stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:C))\nDeclaration(ObjectProperty(:r))\n\
ReflexiveObjectProperty(:r)\nTransitiveObjectProperty(:r)\n\
ObjectPropertyRange(:r :C)\n)\n"
        ));
        assert!(
            clauses.iter().any(|c| c.body.is_empty()
                && matches!(c.head.as_slice(), [Atom::Class(_, v)] if *v == X)),
            "expected `→ C(X)`; got {clauses:?}"
        );
        assert!(
            !clauses.iter().any(|c| c
                .head
                .iter()
                .any(|a| matches!(a, Atom::Role(_, v, w) if v == w))),
            "reflexivity must not materialise self-loops; got {clauses:?}"
        );
        // Contracting transitivity yields only tautologies, which are dropped.
        assert!(
            !clauses
                .iter()
                .any(|c| c.head.iter().any(|h| c.body.contains(h))),
            "tautological derived clauses must be dropped; got {clauses:?}"
        );
    }

    // ---- HF1: head cardinality + self ----

    /// `A ⊑ ≥2 R.B` / `A ⊑ ≤1 R.B` / `A ⊑ ∃R.Self` clausify to
    /// `AtLeast` / `AtMost` / self-loop `Role(x,x)` head atoms (no
    /// longer deferred).
    #[test]
    fn head_cardinality_and_self_are_clausified() {
        let (clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:C))\n\
Declaration(ObjectProperty(:r))\n\
SubClassOf(:A ObjectMinCardinality(2 :r :B))\n\
SubClassOf(:A ObjectMaxCardinality(1 :r :B))\n\
SubClassOf(:C ObjectHasSelf(:r))\n)\n"
        ));
        assert_eq!(stats.deferred, 0, "no deferral expected; stats={stats:?}");
        assert!(
            clauses.iter().any(|c| c
                .head
                .iter()
                .any(|a| matches!(a, Atom::AtLeast(_, Some(_), 2, _)))),
            "expected an AtLeast(_,Some,2,_) head"
        );
        assert!(
            clauses.iter().any(|c| c
                .head
                .iter()
                .any(|a| matches!(a, Atom::AtMost(_, Some(_), 1, _)))),
            "expected an AtMost(_,Some,1,_) head"
        );
        assert!(
            clauses.iter().any(|c| c
                .head
                .iter()
                .any(|a| matches!(a, Atom::Role(_, v, w) if v == w))),
            "expected a self-loop Role(x,x) head"
        );
    }

    /// `RUSTDL_CARD_DISJUNCT_ATOMS` (default ON): the sufficient (⇐) direction
    /// of a defined class `D ≡ A ⊓ =1 r.B` — `A ⊓ =1 r.B ⊑ D` — clausifies to a
    /// disjunctive clause `A → ¬(=1 r.B) ⊔ D`, where `¬(=1 r.B) = ≤0 r.B ⊔ ≥2 r.B`.
    /// Those cardinality disjuncts must be first-class evaluatable `AtMost`/
    /// `AtLeast` head atoms (NOT opaque structural classes), so
    /// `head_atom_satisfied` recognizes the `≤0` part as satisfied on a node with
    /// no `r`-successors and does not branch spuriously (the dense-SROIQ
    /// over-branching fix). See the cardinality-disjunct-atoms design.
    #[test]
    fn defined_class_sufficient_direction_uses_cardinality_disjunct_atoms() {
        let (clauses, _stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:B))\nDeclaration(Class(:D))\n\
Declaration(ObjectProperty(:r))\n\
EquivalentClasses(:D ObjectIntersectionOf(:A ObjectExactCardinality(1 :r :B)))\n)\n"
        ));
        // A disjunctive (≥2-head) clause carrying an `AtMost(_, Some, 0, _)` atom
        // — the `≤0` part of `¬(=1 r.B)`. Under the opaque-Q path this would be a
        // `Class(Q, _)` and this assertion would fail.
        assert!(
            clauses.iter().any(|c| c.head.len() >= 2
                && c.head
                    .iter()
                    .any(|a| matches!(a, Atom::AtMost(_, Some(_), 0, _)))),
            "expected a disjunctive clause with an AtMost(_,Some,0,_) disjunct \
             (the ≤0 part of ¬(=1 r.B)); heads={:?}",
            clauses.iter().map(|c| &c.head).collect::<Vec<_>>()
        );
        // And the `≥2` part as an `AtLeast(_, Some, 2, _)` disjunct.
        assert!(
            clauses.iter().any(|c| c.head.len() >= 2
                && c.head
                    .iter()
                    .any(|a| matches!(a, Atom::AtLeast(_, Some(_), 2, _)))),
            "expected an AtLeast(_,Some,2,_) disjunct (the ≥2 part of ¬(=1 r.B))"
        );
    }

    /// REGRESSION (wedge-hang): a `DataMin/MaxCardinality` over a
    /// `DKey` (datatype-range synthetic) filler must NOT emit a
    /// cardinality head. The wedge's `generate_at_least` would otherwise
    /// materialise `n` fresh successors — a large data cardinality
    /// (`≥10⁶ p.[0,2]`) hung `classify` (the main tableau already
    /// suppresses it and counts via `card_sat`). Sound: dropping the
    /// head only removes a wedge constraint (refute-only).
    #[test]
    fn dkey_data_cardinality_emits_no_cardinality_head() {
        let src = "Prefix(:=<http://x/>)\n\
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
Ontology(\nDeclaration(Class(:C))\nDeclaration(DataProperty(:p))\n\
SubClassOf(:C DataMinCardinality(1000000 :p DatatypeRestriction(xsd:integer \
xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"2\"^^xsd:integer)))\n)\n";
        let (clauses, _stats) = clausify_ofn(src);
        assert!(
            !clauses.iter().any(|c| c
                .head
                .iter()
                .any(|a| matches!(a, Atom::AtLeast(..) | Atom::AtMost(..)))),
            "DKey data cardinality must emit no AtLeast/AtMost head (wedge-hang guard); \
             clauses={clauses:?}"
        );
    }

    /// Antecedent absorption: `A ⊓ ∀R.C ⊑ D` keeps `A` as a body
    /// trigger and moves `∀R.C` to the head negated (`∃R.¬C`), giving
    /// `A(x) → ∃R.¬C(x) ⊔ D(x)` — triggered (non-`⊤`) so it doesn't
    /// fire everywhere. No deferral.
    #[test]
    fn hard_antecedent_is_absorbed_with_trigger() {
        let (clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(Class(:C))\nDeclaration(Class(:D))\n\
Declaration(ObjectProperty(:r))\n\
SubClassOf(ObjectIntersectionOf(:A ObjectAllValuesFrom(:r :C)) :D)\n)\n"
        ));
        assert_eq!(stats.deferred, 0, "absorbed, not deferred; stats={stats:?}");
        // The emitted clause is triggered: a non-empty body mentioning
        // A on X, and a disjunctive head (∃R.¬C ⊔ D) — i.e. not Horn,
        // not ⊤-headed.
        assert!(
            clauses.iter().any(|c| {
                !c.body.is_empty()
                    && c.body
                        .iter()
                        .any(|a| matches!(a, Atom::Class(_, v) if *v == X))
                    && c.head.len() >= 2
            }),
            "expected a triggered disjunctive clause; clauses={clauses:?}"
        );
    }

    /// `≥0 R` is trivially true ⇒ no clause, no deferral.
    #[test]
    fn min_zero_cardinality_is_trivial() {
        let (clauses, stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(Class(:A))\nDeclaration(ObjectProperty(:r))\n\
SubClassOf(:A ObjectMinCardinality(0 :r))\n)\n"
        ));
        assert_eq!(stats.deferred, 0);
        assert!(
            !clauses
                .iter()
                .any(|c| c.head.iter().any(|a| matches!(a, Atom::AtLeast(..)))),
            "≥0 must emit no AtLeast"
        );
    }

    // ---- HF3: role chains / transitivity ----

    /// A clause whose body is two role atoms `R₁(X,y) ∧ R₂(y,z)` and
    /// whose head is a single role atom on the endpoints `R₃(X,z)`.
    fn is_two_leg_chain_clause(c: &DlClause) -> bool {
        if c.head.len() != 1 || c.body.len() != 2 {
            return false;
        }
        let Atom::Role(_, hu, hv) = c.head[0] else {
            return false;
        };
        let (Atom::Role(_, b0u, b0v), Atom::Role(_, b1u, b1v)) = (c.body[0], c.body[1]) else {
            return false;
        };
        // Body must form a path X → y → z; head on X, z.
        b0u == X && b0v == b1u && b1v != X && hu == X && hv == b1v
    }

    #[test]
    fn chain_two_leg_emits_role_head_clause() {
        // SubObjectPropertyOf(ObjectPropertyChain(:r0 :r1) :r2)
        // → {Role(r0,X,y), Role(r1,y,z)} → {Role(r2,X,z)}
        let (clauses, _stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(ObjectProperty(:r0))\nDeclaration(ObjectProperty(:r1))\nDeclaration(ObjectProperty(:r2))\n\
SubObjectPropertyOf(ObjectPropertyChain(:r0 :r1) :r2)\n)\n"
        ));
        assert!(
            clauses.iter().any(is_two_leg_chain_clause),
            "expected a two-leg chain clause; clauses={clauses:?}"
        );
    }

    #[test]
    fn transitive_emits_role_chain_clause() {
        // TransitiveObjectProperty(:r0) → {Role(r0,X,y),Role(r0,y,z)}→{Role(r0,X,z)}
        let (clauses, _stats) = clausify_ofn(&format!(
            "{HEADER}Ontology(\n\
Declaration(ObjectProperty(:r0))\n\
TransitiveObjectProperty(:r0)\n)\n"
        ));
        assert!(
            clauses.iter().any(|c| {
                is_two_leg_chain_clause(c)
                    && matches!(
                        (c.body[0], c.body[1], c.head[0]),
                        (Atom::Role(a, ..), Atom::Role(b, ..), Atom::Role(d, ..))
                            if a == b && b == d
                    )
            }),
            "expected a transitivity chain clause; clauses={clauses:?}"
        );
    }

    #[test]
    fn chain_three_leg_not_emitted_by_clausifier_directly() {
        // A bare 3-leg chain, clausified WITHOUT the convert decomposition
        // pass, must NOT produce a (mis-encoded) two-leg chain clause. We
        // build the InternalOntology by hand to bypass convert_ontology.
        use crate::ir::Role;
        use crate::ontology::SubRolePath;
        let mut onto = InternalOntology::new();
        let mut r = |i| onto.vocabulary.intern_role(&format!("http://x/r{i}"));
        let (r0, r1, r2, s) = (r(0), r(1), r(2), r(3));
        onto.axioms.push(Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(vec![Role::Named(r0), Role::Named(r1), Role::Named(r2)]),
            sup: Role::Named(s),
        });
        let (clauses, _stats) = clausify_with_stats(&onto);
        assert!(
            !clauses.iter().any(is_two_leg_chain_clause),
            "3-leg chain must not be mis-encoded as a 2-leg clause; clauses={clauses:?}"
        );
    }

    /// The clauses of `:A` ⊑ (or ≡) `= 2 r.(= 2 r.( … B))`, `depth` levels. Built directly:
    /// the OFN reader stops at 128 levels.
    fn nested_exact_clauses(equivalent: bool, depth: usize) -> usize {
        let mut o = InternalOntology::new();
        let [a, b] = ["A", "B"].map(|n| o.vocabulary.intern_class(n));
        let r = Role::named(o.vocabulary.intern_role("r"));
        let (sub, b) = (o.concepts.atomic(a), o.concepts.atomic(b));
        let sup = (0..depth).fold(b, |c, _| {
            let (least, most) = (o.concepts.min(2, r, c), o.concepts.max(2, r, c));
            o.concepts.and([least, most])
        });
        o.axioms.push(if equivalent {
            Axiom::EquivalentClasses(vec![sub, sup])
        } else {
            Axiom::SubClassOf { sub, sup }
        });
        let (clauses, stats) = clausify_with_stats(&o);
        assert_eq!(stats.deferred, 0, "equivalent: {equivalent}, depth {depth}");
        clauses.len()
    }

    /// #900: the filler of a nested exact cardinality is clausified once, not once for each
    /// bound: each level adds the same number of clauses.
    #[test]
    fn nested_exact_cardinalities_clausify_to_linearly_many_clauses() {
        for axiom in [false, true] {
            let [a, b, c] = [4, 5, 6].map(|d| nested_exact_clauses(axiom, d));
            let step = b - a;
            assert_eq!(c - b, step, "{axiom}: {a}, {b}, {c}");
            assert!(step <= 12, "{axiom}: {step} clauses a level");
            for depth in [12, 30, 300] {
                assert_eq!(
                    nested_exact_clauses(axiom, depth),
                    a + (depth - 4) * step,
                    "{axiom}, depth {depth}"
                );
            }
        }
    }

    /// The names are per implication (#900): two that share a filler clausify as each would
    /// alone. Shared more widely, they made the search of `A ≡ = 1 r.(= 1 r.( … ))` longer.
    #[test]
    fn a_structural_name_stays_within_its_implication() {
        let count = |classes: &[&str]| {
            let mut o = InternalOntology::new();
            let b = o.vocabulary.intern_class("B");
            let r = Role::named(o.vocabulary.intern_role("r"));
            let c = o.concepts.atomic(b);
            let not = o.concepts.not(c);
            let filler = o.concepts.all(r, not);
            let sup = o.concepts.some(r, filler);
            for class in classes {
                let id = o.vocabulary.intern_class(class);
                let sub = o.concepts.atomic(id);
                o.axioms.push(Axiom::SubClassOf { sub, sup });
            }
            clausify_with_stats(&o).0.len()
        };
        assert_eq!(count(&["A", "D"]), 2 * count(&["A"]));
    }
}
