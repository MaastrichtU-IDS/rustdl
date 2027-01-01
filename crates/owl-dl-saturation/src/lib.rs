//! Consequence-based saturation engine for the EL fragment.
//!
//! Algorithm follows Kazakov, Krötzsch, Simančík (JAR 2014) "The Incredible
//! ELK". The Rust crate `whelk-rs` is the working reference implementation;
//! we re-implement against our own IR (see `owl-dl-core`) to avoid IR-boundary
//! copies in the hot loop.
//!
//! ## Opt-in proof recording
//!
//! Set `RUSTDL_PROOF=1` or use [`saturate_with_config`] with
//! `record_proofs: true` to enable proof recording. This populates a
//! [`proof::ProofTrace`] side-table mapping each derived fact to the
//! rule that produced it. Zero-cost when off: a single `bool` check per
//! derivation, no allocation.
//!
//! After saturation, [`proof::prove_subsumption`] walks the trace backward
//! to the axiom leaves and returns a [`proof::ProofNode`] tree.
//!
//! ## What this engine covers
//!
//! Subsumer closure over the atomic-class subset of the input
//! ontology, with the supporting EL rules wired into one fixed-point
//! loop:
//!
//! - Atomic `SubClassOf(A, B)` — told subsumption.
//! - `SubClassOf(A, ObjectIntersectionOf([B₁, …, Bₙ]))` distributes
//!   to `A ⊑ Bᵢ` for each atomic operand.
//! - `SubClassOf(ObjectIntersectionOf([B₁, …, Bₙ]), C)` — conjunctive
//!   trigger; any class with all `Bᵢ` as subsumers gains `C`.
//! - `EquivalentClasses(A₁, …, Aₙ)` — decomposed pairwise.
//! - **CR5 existential propagation** for `∃r.Y` on either side of a
//!   `SubClassOf`; the chain rule grows the existential-fact set
//!   in-loop so further hops compose. Facts are indexed by subject
//!   class so the chain inner loop is `O(|subsumers(target)| ·
//!   |facts_per_sub|)` rather than `O(|facts|)`.
//! - **Tseitin introduction** for compound existential bodies
//!   `∃r.(B₁ ⊓ … ⊓ Bₙ)`: a synthetic atomic stand-in is allocated
//!   above the user vocabulary, paired with `F ≡ B₁ ⊓ … ⊓ Bₙ`
//!   clauses, so the rewritten `∃r.F` rides the same CR5 path.
//! - **CR9 role hierarchy** — sub-role / equivalent-role decls + a
//!   reflexive-transitive closure built once, consulted in CR5 and
//!   chain rules.
//! - **Length-2 role chains + `TransitiveObjectProperty`** materialise
//!   derived `(A, sup, C)` existential facts; longer chains and
//!   inverse-role chains are out of scope (rejected upstream).
//! - **`ObjectPropertyDomain` / `Range`** propagate to subject /
//!   target classes through the cached super-role closure.
//! - **`DisjointClasses` → Bot detection** flags classes equivalent
//!   to `⊥`.
//! - Closure under transitivity at every round.
//!
//! Still outside the engine (the orchestrator falls back to the
//! tableau for these): disjunction, complement, cardinality,
//! nominals, inverse roles in any position, role characteristics
//! that expand to cardinality (`Functional`, `InverseFunctional`,
//! etc.), `ABox` assertions, role chains of length ≠ 2.
//!
//! Axioms outside the supported fragment are silently dropped; the
//! reasoner orchestrator decides whether to take the saturation-only
//! fast path (when *every* axiom is in scope) or fall through to
//! tableau on the misses.

mod facts;
mod inverse;
pub mod proof;
mod rows;
pub mod seed_sat;
pub mod unlowered;
pub use unlowered::Unlowered;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicU64;

use fixedbitset::FixedBitSet;
use owl_dl_core::{
    Axiom, ClassId, ConceptExpr, ConceptId, ConceptPool, IndividualId, InternalOntology, Role,
    RoleHierarchy, RoleHierarchyBuilder, RoleId, SubRolePath, ir::Visit,
};

use facts::{FactStore, PairId};
use proof::{AxiomRef, DerivedFact, ElRule, Inference, ProofTrace};
use rows::{Row, RowRef};
use smallvec::SmallVec;

/// Read `RUSTDL_PROOF` once and cache it.  Default OFF.
fn proof_enabled() -> bool {
    std::env::var("RUSTDL_PROOF").as_deref() == Ok("1")
}

/// Push a derived subsumer pair onto `todo_subsumer` at most once.  Default
/// **ON** since #688's flip; `RUSTDL_SAT_ENQUEUE_DEDUP=0` opts out.
///
/// With the flag OFF, `todo_subsumer` has no in-queue membership test: a pair
/// only enters `subsumers` when it is popped, so the transitivity rules re-push
/// the same pair once per intermediate class and a deep backlog grows without
/// bound.  Measured on `ore_ont_11085` (22 642 classes, 732 `⊤ ⊑ C` axioms) the
/// queue reaches 1.07 G entries / 8 GB and the process dies allocating 16 GiB,
/// with 927 M pushes against only 512 M distinct pairs; on #688's 1,600-class
/// `⊑`-chain it passes 4 GB.
///
/// **Main's derivation order, exactly.**  The flag keeps a separate "ever
/// queued" bit matrix (`WorklistEngine::queued`) that `push_subsumer` tests and
/// sets; pairs are still recorded in `subsumers` at POP, as with the flag off.
/// Without the flag, a re-pushed pair is popped again later and rejected by the
/// pop-time `record_subsumer`, a no-op; the flag only drops those no-op copies.
/// So every rule sees `subsumers` in the same state at the same moment, the
/// effective pops come in the same order, and the closure, the proof records and
/// the runtime synthetics are those of the flag-off run.
///
/// #688 measured the alternative, recording at enqueue (ELK's order): it is
/// verdict-preserving too, but it changes the order in which a subject's facts
/// arrive, and the functional witness-merge mints one runtime synthetic per
/// growth step of a subject's merged atom set.  On small random functional-role
/// ontologies that grew the class universe by up to 58% and cost up to 10× the
/// CPU (139 → 220 classes, 7.3 → 78 s).  The price of this form is TWO more
/// matrices, the queued pairs and their transpose, allocated on the first push
/// and stored like the closure itself (see [`IdMatrix`]).
#[must_use]
pub fn enqueue_dedup_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_ENQUEUE_DEDUP").is_none_or(|v| v != "0")
}

/// #688: build the transitivity candidates as a word-parallel row difference
/// instead of scanning every super of `D` and every sub of `C`.  Default
/// **ON** since #688's flip; `RUSTDL_SAT_TRANS_DIFF=0` opts out.
///
/// `process_subsumer(C, D)` used to snapshot all of `supers(D)` and all of
/// `subs(C)` and test each element against the closure, so a `⊑`-chain of `N`
/// classes cost about `N³/3` bit tests (17 of the 18 s of saturation on a
/// 1,600-class chain).  The flag computes `supers(D) \ supers(C)` and
/// `subs(C) \ subs(D)` a word at a time ([`IdMatrix::row_minus`]).
///
/// **Same pairs, same order.**  The difference is exactly the set of elements
/// the scan would have enqueued: during the forward loop `supers(C)` changes
/// only by the pairs `(C, e)` being enqueued, each `e` occurs once, and the
/// backward loop is symmetric on the transpose matrix `subsumed_by` (written
/// only by `record_pair`, together with `subsumers`).  `row_minus` yields its
/// members ascending, the order of `row_ascending`, so the push sequence, the
/// proof records and the fixpoint are unchanged.  With
/// [`enqueue_dedup_enabled`] the difference also drops candidates already queued
/// (its transpose matrix serves the backward direction): the flag-off run would
/// push those again only for the copy to pop as a no-op.  Not while recording
/// proofs: there the subtraction would skip the transitivity step of a pair
/// whose first push recorded none (a `⊤ ⊑ C` seed), so `prove` output would
/// change.  The one visible difference is
/// the [`sat_work_clock_enabled`] stride: candidates already known no longer
/// pass through `push_subsumer`, so they no longer count as work (pops still
/// do).
#[must_use]
pub fn trans_diff_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_TRANS_DIFF").is_none_or(|v| v != "0")
}

/// #688: fire an existential trigger's head on the fact's own subject only, not
/// also on every subclass of it.  Default **ON** since #688's flip;
/// `RUSTDL_SAT_ET_LOCAL=0` opts out.  Ignored while recording proofs (the proof
/// path keeps the old rules).
///
/// Three rule sites (ET-fact in `process_fact`, ET-target and ET-sub in
/// `process_subsumer`) handed a trigger head to every `Y ⊑ S` as well as to the
/// fact's subject `S`, which costs about `N⁴` on the issue's `A ≡ ∃p.B` chains
/// (59 of the 61 s on 400 classes).
///
/// **Why the fixpoint is unchanged: transitivity, not Phase 2d.**  With the flag
/// on, ET-fact (when a fact `(S, r, T)` is processed, every `B ∈ supers(T)`)
/// and ET-target (when `(T, B)` is processed, every fact in
/// `facts.with_target(T)`) still enqueue `(S, head)` for every (fact, body)
/// combination: whichever of "fact created" and "`(T, B)` recorded" happens
/// second sees the other.  Every removed derivation `(Y, head)` with `Y ⊑ S`
/// then follows from `(Y, S)` and `(S, head)` by the forward / backward
/// transitivity rules in `process_subsumer`, which are unconditional.  It does
/// NOT rest on Phase 2d copying the fact onto `Y`: the functional witness-merge
/// pushes its merged fact without the Phase 2d fan-out, and the subclasses of
/// its subject still get the head, by transitivity.  So do not "restore" the
/// fan-out to cover that case, and do not weaken transitivity believing Phase
/// 2d covers it.
///
/// **The two remaining `enqueue_subsumer(fact.sub, head)` calls are the only
/// source of trigger heads under this flag**; the fan-outs no longer mask a
/// defect in either.  Pinned by the #688 fixtures (`issue688_*` tests), each
/// line by its own sabotage.
///
/// Rule ORDER changes, so a deadline-cut run holds a different sound subset
/// (still flagged as cut).  The functional witness-merge and the bound of
/// `fire_distinct_min` read fact arrival order too: see `order_is_free`.
#[must_use]
pub fn et_local_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_ET_LOCAL").is_none_or(|v| v != "0")
}

/// #262: pace the deadline-bounded fixpoint's clock reads by WORK done, not by
/// pops.  Default **ON**; `RUSTDL_SAT_WORK_CLOCK=0` reverts to one clock read per
/// [`DEADLINE_CHECK_STRIDE`] pops.
///
/// A pop is not a unit of cost: `process_subsumer` copies every fact of `d` onto
/// `c` and every subclass of `c` (Phase 2d), so one pop can insert hundreds of
/// facts.  On `ore_ont_15074` the first 4,095 pops took **13.95 s** (longest
/// 159 ms), so under a 1 s hard deadline the clock was first read 13 s late.
/// With the flag on, every subsumer push and every fact insert attempt also
/// counts toward the stride, so the clock is read at the first pop boundary
/// after [`DEADLINE_CHECK_STRIDE`] such operations: the overshoot is at most one
/// pop.
///
/// Only WHEN the fixpoint stops changes, never what it derives; the unbounded
/// [`saturate`] path never reads the counter.
#[must_use]
pub fn sat_work_clock_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_WORK_CLOCK").is_none_or(|v| v != "0")
}

/// Lower a **provably-empty existential filler** (`⊥` under an `∃`/`≥n`) instead of
/// dropping the axiom. Default **ON**; `RUSTDL_EL_BOT_FILLER=0` opts out.
///
/// # The D10 bug this closes
///
/// `is_el_concept` (`owl-dl-reasoner/src/classify.rs`) has a `Bot` arm and recurses
/// through `Some(role, body)` without restriction, so `X ⊑ ∃r.⊥` is certified
/// **pure-EL — saturator alone is complete**. But the engine's existential-body
/// lowering ([`atomic_or_tseitin_body_with_extras`]) has no `Bot` arm: it falls to
/// `_ => return None` and the caller drops the whole axiom. rustdl then reports `X`
/// satisfiable with `incomplete: false`, where Konclude and `HermiT` both report
/// `X ≡ owl:Nothing`. That is the D10 class — the gate certifies a closure complete
/// while the engine silently drops the axiom — and it is the *third* instance of it
/// in this codebase.
///
/// Note the hole is specifically the **syntactic** `⊥` under an `∃`. Every dynamic
/// equivalent already works: `X ⊑ ∃r.C` + `C ⊑ ⊥`, `X ⊑ ∃r.C` + told-disjoint types
/// on `C`, and `X ⊑ ∃r.C` + `Domain(r, ⊥)` all correctly yield `X` unsat, as do
/// `A ⊑ B ⊓ ⊥` and `A ≡ ⊥`.
///
/// # The fix, and why it is total rather than per-shape
///
/// `∃r.⊥ ≡ ⊥` and `⊓` with a `⊥` conjunct is `⊥`, so "the filler denotes the empty
/// class" is decidable syntactically by [`concept_is_provably_bot`]. Every existential
/// body in the engine funnels through the single chokepoint
/// [`atomic_or_tseitin_body_with_extras`] (`atomic_or_tseitin_body` and
/// `existential_body_alternatives` both delegate to it), so ONE test at the top of
/// that function covers every occurrence — RHS `∃`, `≥n`, conjunctive fillers,
/// arbitrary nesting (`∃r.∃s.⊥`), the `EquivalentClasses` sufficient direction and
/// the LHS trigger sites. Handling only some of these is how D10 bugs are born, so
/// the test is deliberately recursive rather than a `Bot` match arm.
///
/// The lowered value is an opaque synthetic ("the bot key") registered once in
/// [`ElRules::directly_unsat`]. It needs no new inference rule: at seed time the key
/// is enqueued unsat, and the two existing propagations in `process_unsat` finish
/// the job — R24 (a fact whose *target* is unsat makes its source unsat) handles
/// `X ⊑ ∃r.⊥`, and R23 (a subclass of an unsat class is unsat) handles the
/// conjunctive filler via the Tseitin `F ⊑ botkey` edge.
///
/// **Sound.** The key is only ever produced for a filler that denotes `⊥` in every
/// model, so every class it marks unsat is genuinely unsatisfiable — the direction
/// is MISS-closing, never FP-creating. Reaching an LHS trigger through it is
/// likewise sound: a class holding an `∃r.botkey` fact is already unsat, and an
/// unsat class is subsumed by everything.
fn el_bot_filler_enabled() -> bool {
    // DEFAULT ON since 0.4.8 (`=0` reverts). Closes a D10 bug: `X ⊑ ∃r.⊥` was certified
    // pure-EL-complete while the lowering dropped it, so `X` read as satisfiable.
    std::env::var_os("RUSTDL_EL_BOT_FILLER").is_none_or(|v| v != "0")
}

/// #180, `ore_ont_778`: key `∀R.F` for any filler `F` the saturator can lower, not only an
/// atomic one, including inside `∃` fillers, and derive `Key(R,F₁) ⊑ Key(R,F₂)` whenever
/// the fixpoint derives `F₁ ⊑ F₂` (`∀` is monotone). Without it a `∀` inside an `∃` filler
/// makes the lowering return `None` and the whole axiom is dropped. **Default ON**;
/// `RUSTDL_SAT_FORALL_KEYS=0` reverts. Flipped on a missed-entailment net (400 ORE
/// ontologies: FP 0, MISSED 15 → 13) and a two-arm sweep, on main after #270, of the 128
/// ontologies with a `∀` or complement inside a filler, with `ore_ont_778` the only answer change. The monotonicity rule
/// is skipped while proofs are recorded (`prove`), so a proof never cites an unrecorded step.
#[must_use]
pub fn sat_forall_keys_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_FORALL_KEYS").is_none_or(|v| v != "0")
}

/// #180: lower a `∀R.K` key through declared inverses and symmetry into an
/// existential trigger `∃S.Key(R,K) ⊑ K` for each named `S ⊑ R⁻`. Default
/// **ON**; `RUSTDL_SAT_INVERSE_FORALL=0` opts out. See
/// [`lower_inverse_forall_triggers`].
fn sat_inverse_forall_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_INVERSE_FORALL").is_none_or(|v| v != "0")
}

/// #274: extend [`lower_inverse_forall_triggers`] to the nominal-set key
/// `ForallKey(R, {a₁…aₙ})`. `∃S.∀R.{a₁…aₙ} ⊑ {a₁…aₙ}` for `S ⊑ R⁻`, and the
/// saturator cannot assert the disjunction, so the trigger is headed by every
/// class each member is asserted to (closed under told subsumption). Default **ON**;
/// `RUSTDL_SAT_INVERSE_FORALL_NOMINAL=0` reverts. It runs inside the
/// `RUSTDL_SAT_INVERSE_FORALL` rule, so `RUSTDL_SAT_INVERSE_FORALL=0` disables it too.
#[must_use]
pub fn sat_inverse_forall_nominal_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_INVERSE_FORALL_NOMINAL").is_none_or(|v| v != "0")
}

/// #279: seed the `ABox` edges of individuals used as nominals into the saturator.
/// See [`seed_nominal_abox_edges`]. Default **ON**; `RUSTDL_SAT_NOMINAL_EDGES=0`
/// reverts.
#[must_use]
pub fn sat_nominal_edges_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_NOMINAL_EDGES").is_none_or(|v| v != "0")
}

/// #297: two `R`-facts of a class whose fillers are provably distinct (disjoint
/// classes, or nominals of `DifferentIndividuals`) give its `≥2 R'.B` key, for a
/// super-role `R'` and a common filler subsumer `B`; `n` pairwise-distinct fillers give
/// `≥n`. A told `≥m R.T` counts `m` times, and a told `≤k R.E` makes a class with `≥k+1 R.E`
/// empty. See [`WorklistEngine::fire_distinct_min`]. Default **ON**;
/// `RUSTDL_SAT_DISTINCT_MIN=0` reverts.
#[must_use]
pub fn sat_distinct_min_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_DISTINCT_MIN").is_none_or(|v| v != "0")
}

/// #307: an unsatisfiable nominal stand-in `N_a` marks the KB inconsistent
/// (`Subsumers::top_is_unsat`), because a named individual exists in every model.
/// Without it `--saturation-only` reported `consistent: true` beside a non-empty
/// `unsatisfiable` list. Default **ON**; `RUSTDL_SAT_UNSAT_NOMINAL_INCONSISTENT=0` reverts.
#[must_use]
pub fn sat_unsat_nominal_inconsistent_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_UNSAT_NOMINAL_INCONSISTENT").is_none_or(|v| v != "0")
}

/// #298: a reverse fact through a role under a transitive role or a role-chain leg
/// (skipped since #289 on cost) is seeded when its SUBJECT is an individual named by a
/// nominal `{a}` in some concept. Those are few, so the closures the saturator then
/// builds start from them only. Default **ON**; `RUSTDL_SAT_NOMINAL_COMPOSING_REVERSE=0`
/// reverts.
#[must_use]
pub fn sat_nominal_composing_reverse_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_NOMINAL_COMPOSING_REVERSE").is_none_or(|v| v != "0")
}

/// #302 item 3: a nominal `{a}` on either side of a class axiom is read through `a`'s
/// stand-in `N_a`: `{a} ⊑ C` as the told `N_a ⊑ C`, and `Y ⊑ {a}` (top-level or `And`
/// operand) as `Y ⊑ N_a`. So `EquivalentClasses({a}, Y)` makes `N_a ≡ Y`. Default **ON**;
/// `RUSTDL_SAT_NOMINAL_EQUIV=0` reverts.
#[must_use]
pub fn sat_nominal_equiv_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_NOMINAL_EQUIV").is_none_or(|v| v != "0")
}

/// #296: an inverse existential `∃S⁻.E` inside a filler gets a stand-in class
/// `InvExKey(S, E) ≡ ∃S⁻.E`, derived for a nominal `a` from a fact `N_c ⊑ ∃S.N_a` of a
/// nominal `c` with `N_c ⊑ E` (`c` exists, so `a` has the `S⁻`-successor `c` in `E`).
/// Without it the filler does not lower and the axiom is dropped. Default **ON**;
/// `RUSTDL_SAT_NOMINAL_INVERSE_EXISTS=0` reverts.
#[must_use]
pub fn sat_nominal_inverse_exists_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_NOMINAL_INVERSE_EXISTS").is_none_or(|v| v != "0")
}

/// #302: a `ClassAssertion(C, a)` of an individual used as a nominal is lowered as the
/// told `N_a ⊑ C`, the same way as `A ⊑ C` for a named `A`: existentials, `≥n`, `∀`
/// keys and negated atomics, not only the atomic operands. Default **ON**;
/// `RUSTDL_SAT_NOMINAL_COMPLEX_TYPES=0` reverts.
#[must_use]
pub fn sat_nominal_complex_types_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_NOMINAL_COMPLEX_TYPES").is_none_or(|v| v != "0")
}

/// At most this many individuals are reached from the `TBox` nominals by
/// [`seed_nominal_abox_edges`]; the closure stops growing past it (fewer facts, so
/// still sound). Each reached individual costs one class in the subsumer matrix.
const NOMINAL_EDGE_REACH_CAP: usize = 10_000;

/// #692 `RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY` (**default ON**; `=0` reverts): the functional
/// witness merge (Phase 2a) and the #180 inverse-functional merge run only on simple roles.
///
/// `Functional` on a non-simple role (transitive, a chain's right side, or above one) is
/// outside OWL 2 DL, and the merge on one ran super-linearly: 313 CPU-s on #692's fixture,
/// 594 on a fuzz seed. Skipping it is a sound under-approximation (fewer consequences);
/// the axiom stays, so the tableau and the wedge, which do not need simplicity for
/// soundness, still reason with it. Conversion counts such axioms in
/// `InternalOntology::nonsimple_out_of_profile`, which voids `completeness_guaranteed`.
#[must_use]
pub fn func_merge_simple_only_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY").is_none_or(|v| v != "0")
}

/// #692: the simple / non-simple split, when [`func_merge_simple_only_enabled`] and some role
/// can be non-simple; `None` otherwise (every role then counts as simple here).
fn non_simple_split(internal: &InternalOntology) -> Option<owl_dl_core::nonsimple::RBoxAnalysis> {
    (func_merge_simple_only_enabled()
        && owl_dl_core::nonsimple::may_have_non_simple_roles(internal))
    .then(|| owl_dl_core::nonsimple::RBoxAnalysis::build_with_caps(internal, 0, 0))
}

/// #180: the functional merge across an inverse edge — `X ⊑ ∃R.T`,
/// `T ⊑ ∃S.B`, `R⁻ ⊑ F`, `S ⊑ F`, `F` functional ⟹ `X ⊑ B`. Default **ON**;
/// `RUSTDL_SAT_INVERSE_FUNC_MERGE=0` opts out. See
/// [`collect_inverse_func_partners`].
fn sat_inverse_func_merge_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_INVERSE_FUNC_MERGE").is_none_or(|v| v != "0")
}

/// `RUSTDL_SAT_INVERSE`: reason with inverse roles, by contexts for successors that depend on
/// their parent (`inverse.rs`). `=1` turns it on for every saturation and `=0` off. By default
/// it is on inside an [`InverseByDefault`] that says so, which is in classification and in the
/// consistency check. Not while proofs are recorded.
#[must_use]
pub fn sat_inverse_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_INVERSE")
        .map_or_else(|| INVERSE_BY_DEFAULT.get() == Some(true), |v| v != "0")
}

/// Whether some saturation of this process could build contexts, so that
/// [`inverse_cuts`] says something.
#[must_use]
pub fn sat_contexts_used() -> bool {
    sat_contexts_enabled()
        || std::env::var_os("RUSTDL_SAT_INVERSE").is_none()
            && INVERSE_ENTERED.load(std::sync::atomic::Ordering::Relaxed)
}

/// `RUSTDL_SAT_UNION`: rule out the members of a union by cases, in the same contexts
/// (`inverse/unions.rs`). Default OFF; `=1` turns it on, and with it all that
/// [`sat_inverse_enabled`] does: the cases need it. Not while proofs are recorded.
#[must_use]
pub fn sat_union_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_UNION").is_some_and(|v| v == "1")
}

/// Whether a saturation builds contexts.
#[must_use]
pub fn sat_contexts_enabled() -> bool {
    sat_inverse_enabled() || sat_union_enabled()
}

/// What one round of `RUSTDL_SAT_INVERSE` may make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ContextLimits {
    contexts: usize,
    /// Memory for them, by the estimate in `inverse::Found::bytes`. The closure they are built
    /// over comes on top.
    bytes: usize,
}

const MOST_CONTEXTS: usize = 4_000_000;
/// These take about a second and 100 MB, but on dense inputs more: one of 30 classes took
/// 12.7 CPU-s and 290 MB.
const FEWEST_CONTEXTS: usize = 100_000;
const CONTEXTS_PER_FACT: usize = 30;

impl ContextLimits {
    /// `RUSTDL_SAT_INVERSE_MAX` contexts of 1,000 bytes, if set.
    fn new(size: usize, unions: bool) -> Self {
        let set = std::env::var("RUSTDL_SAT_INVERSE_MAX").ok();
        match set.and_then(|v| v.parse().ok()) {
            Some(contexts) => Self::of(contexts),
            None => Self::usual(size, unions, INVERSE_FEW.get()),
        }
    }

    fn of(contexts: usize) -> Self {
        Self {
            contexts,
            bytes: contexts.saturating_mul(1_000).max(1 << 20),
        }
    }

    /// For an ontology of `size` classes and existential facts.
    ///
    /// Contexts can grow exponentially with the axioms, also in an ontology of 30 classes, where
    /// 4 million took minutes and gigabytes before they were stopped. So the limit follows the
    /// size. Full Uberon needs 731,518 for 85,867 classes and facts, a third of what it gets.
    /// Of 1,920 ORE files `ore_ont_11553` comes closest, with a fifth.
    ///
    /// With unions, which nobody gets by default, it is the most for any size.
    fn usual(size: usize, unions: bool, aside: bool) -> Self {
        let most = Self::of(if aside {
            MOST_CONTEXTS / 16
        } else {
            MOST_CONTEXTS
        });
        if unions {
            return most;
        }
        let contexts = size.saturating_mul(CONTEXTS_PER_FACT).max(FEWEST_CONTEXTS);
        Self {
            contexts: contexts.min(most.contexts),
            // Where they are few, some are large.
            bytes: contexts.saturating_mul(4_000).min(most.bytes),
        }
    }
}

thread_local! {
    /// The deadline, and whether a saturation may take all the time up to it.
    static INVERSE_DEADLINE: std::cell::Cell<Option<(std::time::Instant, bool)>> =
        const { std::cell::Cell::new(None) };
    /// The contexts a round may make, if fewer than by default.
    static INVERSE_FEW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// See [`InverseByDefault`].
    static INVERSE_BY_DEFAULT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// Whether a saturation has run into the deadline.
    static INVERSE_SPENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
static INVERSE_ENTERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static INVERSE_BOUND_CUTS: AtomicU64 = AtomicU64::new(0);
static INVERSE_DEADLINE_CUTS: AtomicU64 = AtomicU64::new(0);
static UNION_BOUND_CUTS: AtomicU64 = AtomicU64::new(0);
static UNION_DEADLINE_CUTS: AtomicU64 = AtomicU64::new(0);
static UNION_CLASSES_ONLY: AtomicU64 = AtomicU64::new(0);
static COUNT_CUTS: AtomicU64 = AtomicU64::new(0);

fn all_cut_counts() -> [&'static AtomicU64; 6] {
    [
        &INVERSE_BOUND_CUTS,
        &INVERSE_DEADLINE_CUTS,
        &UNION_BOUND_CUTS,
        &UNION_DEADLINE_CUTS,
        &UNION_CLASSES_ONLY,
        &COUNT_CUTS,
    ]
}

/// All counts of saturations of this process that stopped early, for [`take_back_cut_counts`].
#[doc(hidden)]
#[must_use]
pub fn cut_counts() -> [u64; 6] {
    all_cut_counts().map(|n| n.load(std::sync::atomic::Ordering::Relaxed))
}

/// Take back what a run counted whose result is discarded. Only for a process that runs
/// nothing else.
#[doc(hidden)]
pub fn take_back_cut_counts(discarded: &[u64; 6]) {
    for (count, n) in all_cut_counts().into_iter().zip(discarded) {
        count.fetch_sub(*n, std::sync::atomic::Ordering::Relaxed);
    }
}

fn count(n: &AtomicU64, yes: bool) {
    n.fetch_add(u64::from(yes), std::sync::atomic::Ordering::Relaxed);
}

/// While it lives, `RUSTDL_SAT_INVERSE` keeps to a deadline in the saturations of this thread.
/// Unlike with [`saturate_with_deadline`], the rest of a saturation is not bounded. Once a
/// saturation was cut, the later ones do not try again: they would pay for the preparation too.
/// The end of an earlier deadline inside a later one says nothing about the later one.
#[must_use]
pub struct InverseDeadline {
    before: Option<(std::time::Instant, bool)>,
    spent_before: bool,
    // Belongs to its thread.
    _local: std::marker::PhantomData<*const ()>,
}

impl InverseDeadline {
    /// Every saturation may take half of the time that is left, so that some remains for what
    /// follows. An earlier deadline that holds already stays.
    pub fn enter(deadline: Option<std::time::Instant>) -> Self {
        Self::set(deadline.map(|d| (d, false)))
    }

    /// For a caller that answers from one closure alone.
    pub fn whole(deadline: Option<std::time::Instant>) -> Self {
        Self::set(deadline.map(|d| (d, true)))
    }

    /// Until when the saturation of this moment may reason with inverse roles.
    fn limit() -> Option<std::time::Instant> {
        let (deadline, whole) = INVERSE_DEADLINE.get()?;
        let now = std::time::Instant::now();
        let left = deadline.saturating_duration_since(now);
        // The engine still has to draw its own conclusions from the results.
        Some(now + if whole { left / 10 * 9 } else { left / 2 })
    }

    /// Until when it may do that.
    fn limit_after() -> Option<std::time::Instant> {
        let (deadline, whole) = INVERSE_DEADLINE.get()?;
        if whole { Some(deadline) } else { Self::limit() }
    }

    /// Whether there is no point in starting.
    fn spent() -> bool {
        INVERSE_DEADLINE
            .get()
            .is_some_and(|(d, _)| INVERSE_SPENT.get() || std::time::Instant::now() >= d)
    }

    fn set(deadline: Option<(std::time::Instant, bool)>) -> Self {
        let before = INVERSE_DEADLINE.get();
        if before.is_none() {
            INVERSE_SPENT.set(false);
        }
        let spent_before = INVERSE_SPENT.get();
        INVERSE_DEADLINE.set(before.into_iter().chain(deadline).min());
        Self {
            before,
            spent_before,
            _local: std::marker::PhantomData,
        }
    }
}

impl Drop for InverseDeadline {
    fn drop(&mut self) {
        let when = |d: Option<(std::time::Instant, bool)>| d.map(|(at, _)| at);
        if when(INVERSE_DEADLINE.get()) != when(self.before) {
            INVERSE_SPENT.set(self.spent_before);
        }
        INVERSE_DEADLINE.set(self.before);
    }
}

/// While it lives, `RUSTDL_SAT_INVERSE` is on or off in the saturations of this thread, unless
/// the variable itself is set. The outermost one counts: a command that classifies as one of
/// its steps decides for that step too.
#[must_use]
pub struct InverseByDefault {
    outermost: bool,
    // Belongs to its thread.
    _local: std::marker::PhantomData<*const ()>,
}

impl InverseByDefault {
    pub fn enter(on: bool) -> Self {
        let outermost = INVERSE_BY_DEFAULT.get().is_none();
        if outermost {
            INVERSE_BY_DEFAULT.set(Some(on));
            INVERSE_ENTERED.fetch_or(on, std::sync::atomic::Ordering::Relaxed);
        }
        Self {
            outermost,
            _local: std::marker::PhantomData,
        }
    }
}

impl Drop for InverseByDefault {
    fn drop(&mut self) {
        if self.outermost {
            INVERSE_BY_DEFAULT.set(None);
        }
    }
}

/// While it lives, the saturations of this thread may make at most 250,000 contexts, also for a
/// large ontology (and take as much less memory), unless `RUSTDL_SAT_INVERSE_MAX` says how many.
/// For callers to which the closure is only a help.
#[must_use]
pub struct InverseAside {
    before: bool,
    // Belongs to its thread.
    _local: std::marker::PhantomData<*const ()>,
}

impl InverseAside {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            before: INVERSE_FEW.replace(true),
            _local: std::marker::PhantomData,
        }
    }
}

impl Drop for InverseAside {
    fn drop(&mut self) {
        INVERSE_FEW.set(self.before);
    }
}

/// How many saturations of this process `RUSTDL_SAT_INVERSE` left at one of its bounds
/// (contexts, stored facts, compiled classes), and how many at a deadline. What they derived
/// holds, but more may follow from the inverse roles.
#[must_use]
pub fn inverse_cuts() -> (u64, u64) {
    let read = |n: &AtomicU64| n.load(std::sync::atomic::Ordering::Relaxed);
    (read(&INVERSE_BOUND_CUTS), read(&INVERSE_DEADLINE_CUTS))
}

/// How many saturations of this process did less with unions than `RUSTDL_SAT_UNION` can.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UnionCuts {
    /// Stopped at a bound. The answer is the one that `RUSTDL_SAT_INVERSE` alone gives, or
    /// more.
    pub bound: u64,
    /// Stopped at a deadline.
    pub deadline: u64,
    /// Too large for cases in the contexts of successors: only those of classes were split.
    pub classes_only: u64,
}

/// See [`UnionCuts`].
#[must_use]
pub fn union_cuts() -> UnionCuts {
    let read = |n: &AtomicU64| n.load(std::sync::atomic::Ordering::Relaxed);
    UnionCuts {
        bound: read(&UNION_BOUND_CUTS),
        deadline: read(&UNION_DEADLINE_CUTS),
        classes_only: read(&UNION_CLASSES_ONLY),
    }
}

/// How many saturations of this process stopped at a bound while they counted successors that
/// are provably distinct ([`sat_distinct_min_enabled`]). What they derived holds, but a `≥n`
/// or a broken `≤n` may be missing.
#[must_use]
pub fn count_cuts() -> u64 {
    COUNT_CUTS.load(std::sync::atomic::Ordering::Relaxed)
}

/// Configuration for [`saturate_with_config`].
#[derive(Debug, Clone)]
pub struct SaturateConfig {
    /// Whether to record proof steps. Also controlled by the `RUSTDL_PROOF`
    /// environment variable (default OFF). Setting this to `true` overrides
    /// the env var (e.g. for the `rustdl prove` subcommand).
    pub record_proofs: bool,
}

impl Default for SaturateConfig {
    fn default() -> Self {
        Self {
            record_proofs: proof_enabled(),
        }
    }
}

/// What a saturation works on.
struct Input<'a> {
    /// The input as `RUSTDL_SAT_INVERSE` and `RUSTDL_SAT_UNION` rewrite it (`inverse::rewrite`,
    /// `inverse::unions::name`), which may have more classes and roles at the end.
    internal: std::borrow::Cow<'a, InternalOntology>,
    unions: inverse::unions::Unions,
}

/// `run` a saturation on `internal`. If a bound stopped it before all was there that follows
/// without splitting unions, the names for these may be why: then once more without them.
fn with_input<T>(
    internal: &InternalOntology,
    record_proofs: bool,
    run: impl Fn(&Input<'_>) -> T,
    closure: impl Fn(&mut T) -> &mut Subsumers,
) -> T {
    use std::borrow::Cow;
    let rewritten = |input: &InternalOntology| {
        let contexts = !record_proofs && sat_contexts_enabled();
        contexts.then(|| inverse::rewrite(input)).flatten()
    };
    if !record_proofs
        && sat_union_enabled()
        && let Some((named, unions)) = inverse::unions::name(internal)
    {
        let internal = Cow::Owned(rewritten(&named).unwrap_or(named));
        let mut out = run(&Input { internal, unions });
        if !closure(&mut out).unions_in_the_way {
            return out;
        }
    } else {
        let internal = rewritten(internal).map_or(Cow::Borrowed(internal), Cow::Owned);
        let unions = inverse::unions::Unions::default();
        return run(&Input { internal, unions });
    }
    let internal = rewritten(internal).map_or(Cow::Borrowed(internal), Cow::Owned);
    let unions = inverse::unions::Unions::default();
    let mut out = run(&Input { internal, unions });
    closure(&mut out).inverse_cut = true;
    out
}

/// Compute the subsumer closure over the EL-fragment subset of
/// `internal`. The result maps every declared `ClassId` to the set
/// of named classes that subsume it (including itself).
///
/// Implementation: worklist-driven (ELK-style). Each newly-derived
/// fact (new subsumer, new existential edge, or new unsat flag) is
/// pushed onto a worklist; the loop pops and fires *only* the rules
/// that depend on that specific fact. Replaces the previous
/// full-table sweep on each fixed-point iteration.
#[must_use]
pub fn saturate(internal: &InternalOntology) -> Subsumers {
    saturate_with_config(internal, &SaturateConfig::default()).0
}

/// How many units of work happen between two `Instant::now()` reads in
/// [`WorklistEngine::run_until`]: pops, plus (with [`sat_work_clock_enabled`])
/// subsumer pushes and fact insert attempts. Coarse on purpose: a per-pop clock
/// read is a measured cost in this codebase (11.28% self-time on one ontology).
/// Counting pops alone was not enough: one pop can do thousands of inserts, and
/// on `ore_ont_15074` 4,096 pops took 14 s (#262).
const DEADLINE_CHECK_STRIDE: u32 = 4096;

/// Like [`saturate`] but ABANDONS the fixpoint once `deadline` passes.
///
/// Returns `(closure, aborted)`. `aborted == true` means the returned closure is
/// a **partial** fixpoint: every subsumption / unsat flag in it is genuinely
/// entailed (sound), but entailments are missing. Callers MUST report the result
/// as incomplete — see `owl_dl_reasoner::classify`'s prep-deadline path.
///
/// `deadline == None` is exactly [`saturate`] (same code path, no clock reads),
/// so passing `None` cannot perturb the default classify wall.
///
/// `RUSTDL_SAT_INVERSE` takes at most three quarters of the time that the rest leaves, so that
/// the caller keeps some. If it needed more, that alone is no abort: see
/// [`Subsumers::inverse_late`].
#[must_use]
pub fn saturate_with_deadline(
    internal: &InternalOntology,
    deadline: Option<std::time::Instant>,
) -> (Subsumers, bool) {
    let Some(deadline) = deadline else {
        return (saturate(internal), false);
    };
    let run = |input: &Input<'_>| {
        let internal = &*input.internal;
        let n = internal.vocabulary.num_classes();
        let _inverse = InverseDeadline::enter(Some(deadline));
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &input.unions);
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            maybe_trace,
        );
        engine.seed(internal);
        let aborted = engine.run_until(deadline);
        if !aborted {
            engine.run_inverse();
        }
        (engine.subsumers, aborted)
    };
    with_input(internal, false, run, |out| &mut out.0)
}

/// Like [`saturate`] but also returns every derived existential fact
/// `(sub, role, target)` and the `NomKey → individual` reverse map, so a
/// caller can seed a tableau with the saturation's deterministic ∃-structure.
///
/// Sorted by `(sub, role, target)` for determinism.
/// The `nominal_to_ind` map lets the caller convert a `NomKey` synthetic
/// target back to the original [`IndividualId`], which in turn gives the
/// wedge's nominal class id as `ClassId::new(num_named + ind.index())`.
#[must_use]
#[allow(clippy::type_complexity)]
pub fn saturate_with_exists_facts(
    internal: &InternalOntology,
) -> (
    Subsumers,
    Vec<(ClassId, RoleId, ClassId)>,
    std::collections::HashMap<ClassId, IndividualId>,
) {
    // `RUSTDL_SAT_INVERSE` may add roles, which the caller does not know.
    let num_roles = internal.vocabulary.num_roles();
    let run = |input: &Input<'_>| {
        let internal = &*input.internal;
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &input.unions);
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            maybe_trace,
        );
        engine.seed(internal);
        engine.run();
        engine.run_inverse();
        let mut facts: Vec<(ClassId, RoleId, ClassId)> = engine
            .facts
            .iter()
            .filter(|f| (f.role.index() as usize) < num_roles)
            .map(|f| (f.sub, f.role, f.target))
            .collect();
        facts.sort_unstable_by_key(|&(s, r, t)| (s.index(), r.index(), t.index()));
        let nom = engine.rules.nominal_to_ind.clone();
        (engine.subsumers, facts, nom)
    };
    with_input(internal, false, run, |out| &mut out.0)
}

/// Realization-oriented saturation.
///
/// Materializes **every named individual** `a` as an opaque nominal class
/// `N_a` (via `introduce_nominal`) and seeds its `ABox` constraints:
///
/// - `N_a ⊑ C` for each `ClassAssertion(C, a)` (atomic operands of `C`),
/// - `N_a ⊑ ∃r.N_b` for each `ObjectPropertyAssertion(r, a, b)` — a **ground**
///   edge. This gives `Domain(r)` on `a` for free (fact-time domain propagation
///   walks the super-role closure) and lets existential-LHS GCIs fire (e.g.
///   `Person ⊓ ∃hasSex.Male ⊑ Man` with `Male(b)` ⟹ `a:Man`),
/// - `∃r.N_b ⊑ X`, `N_a ⊓ X ⊑ ⊥` for each `NegativeObjectPropertyAssertion(r, a, b)`
///   (#536; polarity normalised, and `N_a` directly unsat when `r` is the top role or a
///   super-role of it), so an `ABox` made inconsistent by one makes a stand-in unsat,
/// - `N_b ⊑ Rng` for each such edge and each effective `Range(r)`. The saturator
///   deliberately omits range propagation through `∃`-facts (unsound for
///   *anonymous* witnesses — a `B` that is nobody's successor escapes the range
///   obligation), but for a **ground** nominal successor `b` the obligation
///   genuinely holds, so we seed it explicitly.
///
/// Runs to fixpoint and returns the subsumer closure plus the `individual → N_a`
/// map. The entailed named types of `a` are then
/// `subsumers_of(N_a) ∩ named-user-classes`.
///
/// **Sound by construction on any input** (every seeded axiom is entailed).
/// **Complete == the tableau only on the saturator-complete EL/Horn fragment**
/// (the fragment `classify` trusts) with `ABox` axioms restricted to atomic/⊓
/// `ClassAssertion` + non-inverse `ObjectPropertyAssertion`; callers must gate
/// accordingly. Off that fragment the saturator is incomplete (`∀`, `≤n`,
/// disjunction, inverse-role *use*, `SameIndividual`, …).
#[must_use]
pub fn saturate_for_realize(
    internal: &InternalOntology,
) -> (Subsumers, HashMap<IndividualId, ClassId>) {
    let run = |input: &Input<'_>| {
        let internal = &*input.internal;
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (mut rules, mut tseitin, _old_total, _trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &input.unions);
        seed_realize_abox(internal, &role_super_map, &mut rules, &mut tseitin);

        let nominal_by_ind = tseitin.nominal_by_ind.clone();
        let num_total_classes = tseitin.next_id as usize;
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            None,
        );
        engine.seed(internal);
        engine.run();
        engine.run_inverse();
        (engine.subsumers, nominal_by_ind)
    };
    with_input(internal, false, run, |out| &mut out.0)
}

/// Run the EL lowering with an [`unlowered`] recorder installed, and return every
/// construct it dropped or weakened. A diagnostic: the lowering is the real one
/// (`collect_el_rules`, as every `saturate*` entry point runs it), nothing saturates,
/// and the result says nothing about whether the input is in a certified fragment; the
/// reasoner's gates decide that.
#[must_use]
pub fn unlowered_el_constructs(internal: &InternalOntology) -> Vec<Unlowered> {
    let role_super_map = build_role_super(internal);
    unlowered::recorded(|| collect_el_rules(internal, &role_super_map)).1
}

/// Like [`unlowered_el_constructs`], for the `ABox` seeding of
/// [`saturate_for_realize`] only: what that seeding drops of a `ClassAssertion` or an
/// `ObjectPropertyAssertion`.
#[must_use]
pub fn unlowered_realize_abox(internal: &InternalOntology) -> Vec<Unlowered> {
    let role_super_map = build_role_super(internal);
    let (mut rules, mut tseitin, _) = collect_el_rules(internal, &role_super_map);
    unlowered::recorded(|| {
        seed_realize_abox(internal, &role_super_map, &mut rules, &mut tseitin);
    })
    .1
}

const OWL_TOP_OBJECT_PROPERTY_IRI: &str = "http://www.w3.org/2002/07/owl#topObjectProperty";

/// [`saturate_for_realize`]'s `ABox` seeding: a nominal class per named individual, its
/// atomic types, its role edges with their effective ranges, and its negative object
/// property assertions (#536).
fn seed_realize_abox(
    internal: &InternalOntology,
    role_super_map: &HashMap<RoleId, HashSet<RoleId>>,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
) {
    // Effective (super-role-closed) ranges: `Range(s)` applies to every `r ⊑ s`,
    // because an `r`-successor is also an `s`-successor.
    let mut effective_ranges: HashMap<RoleId, Vec<ClassId>> = HashMap::new();
    for (&r, supers) in role_super_map {
        let mut union: Vec<ClassId> = supers
            .iter()
            .flat_map(|s| rules.role_ranges.get(s).into_iter().flatten().copied())
            .collect();
        union.sort_unstable_by_key(|c| c.index());
        union.dedup();
        if !union.is_empty() {
            effective_ranges.insert(r, union);
        }
    }

    // Materialize a nominal class for every named individual (so the
    // ClassAssertion/edge seeding below reaches all of them, not just any
    // TBox-nominal fillers already introduced during `collect_el_rules`).
    let num_individuals = internal.vocabulary.num_individuals();
    for i in 0..num_individuals {
        tseitin.introduce_nominal(IndividualId::new(u32::try_from(i).expect("fits u32")));
    }
    let top_role = internal.vocabulary.role_id(OWL_TOP_OBJECT_PROPERTY_IRI);

    for (i, ax) in internal.axioms.iter().enumerate() {
        unlowered::set_axiom(i);
        match ax {
            Axiom::ClassAssertion { class, individual } => {
                let nom = tseitin.introduce_nominal(*individual);
                for sup in atomic_operands_on_right(*class, &internal.concepts) {
                    rules
                        .atomic_subsumptions
                        .push(AtomicSubsumption { sub: nom, sup });
                }
                for op in unlowered::active()
                    .then(|| self_or_conjuncts(*class, &internal.concepts))
                    .into_iter()
                    .flatten()
                {
                    if !matches!(
                        internal.concepts.get(op),
                        ConceptExpr::Atomic(_) | ConceptExpr::Top
                    ) {
                        unlowered::note("abox-class-nonatomic", op);
                    }
                }
            }
            Axiom::ObjectPropertyAssertion { role, .. } if role.is_inverse() => {
                unlowered::note_axiom("abox-inverse-edge");
            }
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } if !role.is_inverse() => {
                let n_a = tseitin.introduce_nominal(*subject);
                let n_b = tseitin.introduce_nominal(*object);
                rules.existential_facts.push(ExistentialFact {
                    sub: n_a,
                    role: role.role_id(),
                    target: n_b,
                });
                if let Some(ranges) = effective_ranges.get(&role.role_id()) {
                    for &rng in ranges {
                        rules
                            .atomic_subsumptions
                            .push(AtomicSubsumption { sub: n_b, sup: rng });
                    }
                }
            }
            // #536: `¬r(a, b)` is `{a} ⊓ ∃r.{b} ⊑ ⊥`. Over the stand-ins: `∃r.N_b ⊑ X`,
            // `N_a ⊓ X ⊑ ⊥`. Sound with `N_x` read as `{x}` (exactly the assertion). On the
            // realize-certified fragment an entailed `r(a, b)` comes only from asserted
            // edges composed through sub-roles, role equivalence, transitivity and chains,
            // and the engine derives `N_a ⊑ ∃r.N_b` for each (the top role is handled only below, as
            // the NPA's own role or a sub-role of it; inside a chain it is not, #539), so `N_a` turns unsat and the
            // callers' "a stand-in is unsat ⟹ inconsistent" check fires. Polarity
            // normalised: `¬r⁻(a, b)` is `¬r(b, a)`. These triggers are pushed after
            // `collect_el_rules`, past `inverse_forall_triggers_from`; that index is read
            // only by proof provenance, which this entry point never records.
            Axiom::NegativeObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (from, to) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                let r = role.role_id();
                let n_a = tseitin.introduce_nominal(from);
                // `owl:topObjectProperty` is an ordinary role in the IR. If `r` is the top
                // role or a super-role of it, every pair is `r`-related and the assertion
                // is contradicted outright (no ground edge would ever fire the trigger).
                if top_role.is_some_and(|top| {
                    top == r || role_super_map.get(&top).is_some_and(|sup| sup.contains(&r))
                }) {
                    rules.directly_unsat.push(n_a);
                    continue;
                }
                let n_b = tseitin.introduce_nominal(to);
                let x = tseitin.introduce_negative_edge_key();
                rules.existential_triggers.push(ExistentialTrigger {
                    role: r,
                    body: n_b,
                    head: x,
                });
                rules.conjunctive_unsat.push(ConjunctiveUnsat {
                    bodies: vec![n_a, x],
                });
            }
            // TBox axioms (lowered by `collect_el_rules`) and `DifferentIndividuals`, which
            // is deliberately unseeded (#536 audit): on the realize-certified fragment no
            // equality between named individuals is derivable (no nominals, `≤1`,
            // `SameIndividual`, or functional role with edges), so `a ≠ b` changes no type
            // and cannot clash. Duplicate operands are vacuous under the OWL 2 set reading
            // (#538).
            _ => {}
        }
    }
}

/// Like [`saturate`] but also supports optional proof recording.
///
/// Returns `(Subsumers, Some(ProofTrace))` when `cfg.record_proofs` is `true`,
/// or `(Subsumers, None)` when proof recording is off (zero extra cost).
///
/// The `ProofTrace` maps each derived fact to the inference step that first
/// produced it. Use [`proof::prove_subsumption`] to extract a backward proof
/// tree.
#[must_use]
pub fn saturate_with_config(
    internal: &InternalOntology,
    cfg: &SaturateConfig,
) -> (Subsumers, Option<ProofTrace>) {
    let run = |input: &Input<'_>| {
        let internal = &*input.internal;
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) = collect_el_rules_with_provenance(
            internal,
            &role_super_map,
            cfg.record_proofs,
            &input.unions,
        );
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            cfg.record_proofs,
            maybe_trace,
        );
        engine.seed(internal);
        engine.run();
        engine.run_inverse();
        let trace = engine.proof_trace;
        (engine.subsumers, trace)
    };
    with_input(internal, cfg.record_proofs, run, |out| &mut out.0)
}

/// Build and fully run the base saturation engine, reserving one extra synthetic
/// class id `X` (above the Tseitin universe) that carries no axioms in the base.
///
/// Returns `(engine, X)`.  The returned engine is the fully-saturated base; the
/// caller can clone it, inject seed facts for `X` into the clone, run it to
/// fixpoint, and read `is_unsat_class(X)` for a per-call "is ⊓seed unsat?"
/// query without mutating the base.
///
/// **Reserved-id approach:** `collect_el_rules` returns
/// `tseitin.next_id == num_total_classes`, so a naïve `reserved_x = ClassId::new(
/// num_total_classes)` would alias the *first runtime synthetic* allocated inside
/// the engine (e.g. by Phase-2a functional-role witness-merge).  We bump
/// `tseitin.next_id` by 1 before handing it to `WorklistEngine::new`, so `X` =
/// `old_next_id` and any runtime synthetics start at `old_next_id + 1`.  The
/// engine is sized at `num_total_classes + 1` so `X`'s index is within bounds of
/// every per-class Vec and bitset.
pub(crate) fn build_run_engine_with_reserved(
    internal: &InternalOntology,
) -> (WorklistEngine, ClassId) {
    let run = |input: &Input<'_>| {
        let internal = &*input.internal;
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, mut tseitin, num_total_classes, maybe_trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &input.unions);
        let role_super = freeze_role_super(&role_super_map);
        // Reserve one id above the static Tseitin universe for the seed query class X.
        // Bumping next_id ensures runtime synthetics start above X (no aliasing).
        let reserved_x = ClassId::new(u32::try_from(num_total_classes).expect("fits u32"));
        tseitin.next_id = u32::try_from(num_total_classes)
            .expect("fits u32")
            .checked_add(1)
            .expect("synthetic id overflow");
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes + 1, // size all per-class Vecs/bitsets to include X
            rules,
            tseitin,
            role_super,
            false,
            maybe_trace,
        );
        engine.seed(internal);
        engine.run();
        engine.run_inverse();
        (engine, reserved_x)
    };
    with_input(internal, false, run, |out| &mut out.0.subsumers)
}

/// Worklist-driven saturation engine. Maintains the running closure
/// plus three event queues; each iteration pops one event, derives
/// its direct consequents, and pushes new events for anything that
/// became newly applicable. Terminates when all three queues are
/// empty.
///
/// Indices the engine maintains for O(1) rule lookup:
/// - `subsumed_by[D] = {C : C ⊑ D}` — reverse of `subsumers`.
///   Used by unsat propagation and trigger firing.
/// - `facts.of_sub(A)` / `facts.with_target(T)` — per-side fact
///   indices, so chain-rule and trigger lookups walk only relevant
///   facts.
/// - `conjunctive_by_body[B]` / `existential_triggers_by_body[B]`
///   — trigger lookup keyed on the body class, so a new subsumer
///   only re-checks the triggers that could possibly fire.
/// - `disjoints_by_class[A] = {B : (A,B) or (B,A) is disjoint}`
///   — disjoint-pair lookup keyed on either operand.
#[derive(Clone)]
// Each bool is an independent, construction-time rule switch (proof recording and
// the #688 levers), not a state machine that an enum would model better.
#[allow(clippy::struct_excessive_bools)]
struct WorklistEngine {
    subsumers: Subsumers,
    /// Reverse index: `subsumed_by[D]` is the bitset of classes
    /// `C` such that `C ⊑ D` is in the closure. Maintained pairwise
    /// with `subsumers.subsumers` (every `(C, D)` pair lives in
    /// both).
    subsumed_by: IdMatrix,
    /// `RUSTDL_SAT_ENQUEUE_DEDUP`: every `(C, D)` ever pushed onto
    /// `todo_subsumer`, and its transpose. Allocated on the first push with the
    /// flag on; never cleared, so it is a superset of `subsumers`: pairs are
    /// recorded only when they pop.
    queued: Option<QueuedPairs>,

    /// The derived existential facts and the queue of those not yet processed.
    facts: FactStore,

    todo_subsumer: VecDeque<(ClassId, ClassId)>,
    todo_unsat: VecDeque<ClassId>,
    chain_lift: ChainLift,
    /// Join role chains at one class only: `(A, r1, c)` with `(c, r2, T)`, not also with
    /// the tails of every subsumer of `c`.
    ///
    /// Same fixpoint: `c` inherits the facts of its subsumers (Phase 2d), at the pop of
    /// `c ⊑ d` or when a fact of `d` is added, so every such tail is a tail of `c` too, and
    /// the later of the two facts to be processed sees the other.
    ///
    /// `c` need not inherit a merged fact of a functional role (it is added without the
    /// fan-out), but then merges the facts behind it itself, to a filler with as many atoms.
    ///
    /// The order of derivation changes, so it is on only if [`order_is_free`].
    chains_local: bool,
    /// Per role: its super-roles (in `role_super` order) that have a domain or are
    /// poisoned, the only ones a fact on the role has to visit.
    role_effects: Vec<Box<[RoleId]>>,
    /// `RUSTDL_SAT_ENQUEUE_DEDUP` — push each subsumer pair at most once (the
    /// `queued` bits), which bounds `todo_subsumer` by the number of
    /// *distinct* pairs; pairs are still recorded at pop.  Read once at construction so the hot loop
    /// never touches the environment.  See [`enqueue_dedup_enabled`].
    enqueue_dedup: bool,
    /// `RUSTDL_SAT_TRANS_DIFF`, read once at construction.  See
    /// [`trans_diff_enabled`].
    trans_diff: bool,
    /// `RUSTDL_SAT_ET_LOCAL`, read once at construction.  See
    /// [`et_local_enabled`].
    et_local: bool,
    /// Subsumer pushes plus fact insert attempts so far: the work measure
    /// [`Self::run_until`] paces its clock reads by (see
    /// [`sat_work_clock_enabled`]).
    work: u64,
    /// #688: transitivity candidates visited by `process_subsumer` (the sizes
    /// of the forward and backward candidate lists). Diagnostic only; read by
    /// the `RUSTDL_SAT_TRANS_DIFF` canary.
    trans_candidates: u64,
    /// [`sat_work_clock_enabled`], read once at construction.
    work_clock: bool,
    /// High-water mark of `todo_subsumer.len()`.  This is the quantity the
    /// enqueue-dedup fix bounds (by the number of *distinct* class pairs), and
    /// the only observable that distinguishes the two paths — the closure they
    /// compute is identical.  Maintained on the push path only; a single
    /// compare-and-store, negligible against the work each push causes.
    peak_todo_subsumer: usize,

    rules: ElRules,
    /// Dense reflexive-transitive super-role closure indexed by `RoleId::index()`.
    /// `role_super[r.index()]` is the sorted slice of all roles `s` with `r ⊑ s`
    /// (including `r` itself). Built once from `build_role_super` via
    /// `freeze_role_super`; enables O(1) Vec indexing in the hot saturation loop.
    role_super: Vec<Box<[RoleId]>>,
    /// Bitset version of `role_super` for O(1) `is_sub_role(r, s)` tests.
    /// `role_super_bitset[r.index()].contains(s.index())` iff `r ⊑ s` (reflexive).
    /// Built once alongside `role_super`; eliminates the O(k) `slice::contains`
    /// call that dominated the profile post-fix1 at ~21% for galen.
    role_super_bitset: Vec<FixedBitSet>,
    /// Indices into `rules.conjunctive_triggers`, by body.
    conjunctive_by_body: ConjunctionIndex,
    /// Indices into `rules.conjunctive_unsat`, by body.
    conjunctive_unsat_by_body: ConjunctionIndex,
    /// Dense per-class indices into `rules.existential_triggers`.
    existential_triggers_by_body: Vec<Vec<usize>>,
    /// Dense per-class list of classes disjoint from each class.
    disjoints_by_class: Vec<Vec<ClassId>>,
    /// The atomic disjunctions, indexed for [`Self::forced_disjuncts`].
    disjunctions: DisjunctionIndex,
    /// Steps of [`Self::forced_disjuncts`] so far: disjunctions, disjuncts and disjoint
    /// classes looked at. Diagnostic only.
    union_work: u64,
    /// #297: the classes known distinct (disjoint classes and `DifferentIndividuals`
    /// nominals), lower id first. Built only when some `MinKey` exists.
    distinct_pairs: hashbrown::HashSet<(ClassId, ClassId)>,
    /// The classes in `distinct_pairs`.
    in_distinct_pair: hashbrown::HashSet<ClassId>,
    /// Class ↦ its subsumers in `in_distinct_pair`, without itself.
    distinct_above: HashMap<ClassId, Vec<ClassId>>,
    /// The groups of [`Self::fillers_distinct_from`] so far, numbered, and the number of the
    /// group of a class, until its classes change.
    groups: hashbrown::HashMap<Vec<ClassId>, usize>,
    group_of: hashbrown::HashMap<ClassId, usize>,
    /// `(x, R, B)` ↦ the largest `n` with `x ⊑ MinKey(n, R, B)`.
    most_told: hashbrown::HashMap<(ClassId, RoleId, ClassId), u32>,
    /// `x` ↦ the largest `n` of its keys in `most_told`.
    most_told_any: hashbrown::HashMap<ClassId, u32>,
    /// Steps of [`Self::fire_distinct_min`] so far: keys, facts and pairs of classes looked at.
    count_work: u64,
    /// Whether [`Self::fire_distinct_min`] stopped at one of its bounds.
    count_cut: bool,

    /// Number of *user-declared* classes (excluding Tseitin
    /// synthetics). The seeder iterates only this range for
    /// reflexive `C ⊑ C` so synthetic classes get their reflexivity
    /// implicitly via the rules that introduce them.
    num_user_classes: usize,
    /// Total class-id universe size (user + Tseitin). Used to size
    /// the bitsets.
    num_total_classes: usize,
    /// Runtime Tseitin allocator for synthetic class IDs introduced
    /// by the Phase 2a functional-role witness-merge rule. Seeded
    /// from (and sharing the `by_body` dedup map of) the
    /// collection-time allocator returned by `collect_el_rules`, so
    /// runtime and static synthetics produced for the same body
    /// `{A, B}` map to the same class id. Pairs `{target_i, target_j}`
    /// are deduplicated by sorted body, just like the static path.
    tseitin_runtime: TseitinAllocator,
    /// Phase 2a EL++ witness-merge — per-`(sub, R_f)` FLAT SET of
    /// atomic class IDs that have been accumulated into a single
    /// `R_f`-witness. Monotonically grows; bounded by the atomic
    /// vocabulary, so the merge rule terminates regardless of how
    /// many sub-property facts feed in. Replaces T4's synthetic-id
    /// tracking which non-terminated on 3+ sub-property fan-in (see
    /// T4.5 commit message + docs/phase2a-results.md when written).
    merged_atom_sets: HashMap<(ClassId, RoleId), std::collections::BTreeSet<ClassId>>,
    /// Atomic-content map for every allocated synthetic (static AND
    /// runtime). For a synthetic `F` with body `{a, b, ...}` where each
    /// operand may itself be a synthetic, `atomic_content_of[F]` is the
    /// transitive flattening into the original atomic vocabulary.
    /// For non-synthetic class IDs, callers default to `{id}`.
    atomic_content_of: HashMap<ClassId, std::collections::BTreeSet<ClassId>>,
    /// Phase 2d: count of facts materialized via subsumer inheritance.
    /// Bumped each time `push_fact` (or its inherit-from-subsumer call
    /// in `process_subsumer`) creates a fact whose `(sub, role, target)`
    /// triple wasn't in `facts` AND whose `sub` differs from the
    /// originating fact's `sub`. Diagnostic only; not gated by a feature.
    /// See `docs/phase2d-design.md`.
    phase2d_facts_inherited: u64,
    /// A rule that the contexts of `RUSTDL_SAT_INVERSE` do not have gave something new.
    beyond_contexts: bool,
    /// The contexts have the rules for unions too (`RUSTDL_SAT_UNION`).
    contexts_have_unions: bool,
    /// Phase 2c-redux: number of sub-role propagations emitted by the
    /// Phase 2c inner loop in `process_fact` (one bump per successful
    /// `push_fact` of a `(X, R_k, synthetic)` emission where `R_k ⊑ R_f`
    /// and X already had a fact on `R_k`). Used by structural canaries /
    /// diagnostics; not consumed by the reasoner output.
    phase2c_sub_role_propagations: u64,

    /// SP-B2a: per-disjunction state for the synthetic-conjunction forced-disjunct.
    /// Each entry holds the class `C`, its atomic disjuncts `Dᵢ`, and the
    /// `Sᵢ = C⊓Dᵢ` synthetics created at seed; `fired` guards re-forcing. The hook
    /// in `process_unsat` recomputes survivors (disjuncts whose `Sᵢ` is not unsat)
    /// when any `Sᵢ` becomes unsat — one survivor ⟹ force `C⊑Dₖ`, none ⟹ `C⊑⊥`.
    /// Empty ⇒ no-op (EL/Horn corpus). Complements B1's cheaper told/derived-disjoint
    /// check; catches deeper `C⊓Dᵢ` unsat (functional-merge, existential, domain, …).
    b2_disjunctions: Vec<B2Disjunction>,
    /// Reverse index: synthetic `Sᵢ` class id → its `b2_disjunctions` entry indices. There can
    /// be several: `A ⊑ B⊔C`, `A ⊑ B⊔D` and `B ⊑ A⊔E` all have the one class for `A⊓B`.
    b2_synth_to_disj: HashMap<ClassId, Vec<usize>>,

    // --- Proof recording (zero-cost when off) ---
    /// Whether proof recording is active. When `false`, every proof-recording
    /// branch is skipped and `proof_trace` stays `None`.
    record_proofs: bool,
    /// The proof trace, populated only when `record_proofs` is `true`.
    proof_trace: Option<ProofTrace>,
}

/// Whether what follows for the classes of the input is the same whatever order the facts
/// arrive in, except for what is recorded above unsatisfiable classes.
///
/// It is if every rule only waits for its premises: it fires once all of them are there,
/// whichever came last, and nothing derived later stops or replaces it.  Then the closure is
/// the least fixpoint.  Two rules look as if they did more than that, and do not matter:
/// - [`WorklistEngine::fire_distinct_min`] counts.  `x ⊑ ≥n R.B` needs a set of fillers of `x`,
///   each under `B` and with an edge by a role below `R`, two by two distinct, that have `n`
///   successors together.  More facts never spoil such a set: a class stays under `B`, two
///   classes stay distinct, and a filler can only come to count for more.  The rule runs for
///   each event that can complete one (a new edge, a filler newly under `B` or under a class
///   that is disjoint from another, a new key that makes a filler count for more), it runs
///   after the event is recorded, and it tries all sets that have the changed filler.  So the
///   last of the premises finds the set, in every order.  The search has a bound, and where it
///   stops there, the order decides what was found; `count_cut` says that it did.
/// - The functional merge mints a class for each step in which the atom set of `(x, R)` grows,
///   so the order decides which conjunctions there are in between.  The last one is the union
///   of the atoms of all fillers of `x` below `R`, in every order: a set only grows, and each
///   filler is added when its fact is processed.  Every role below `R` with an edge of `x` has
///   an edge to that union, or to a filler that has all of its atoms already.  The classes in
///   between have fewer atoms and nothing else, so what follows from them follows from the
///   last one.  For a count too: it can stand in for each of them, and two of them are not
///   distinct unless it is empty, and `x` with it (see the unions below).  The merged fact is not passed on to the
///   subclasses of `x`, but they inherit the facts it comes from and merge them themselves, to
///   a set that has at least the same atoms.  So the facts differ between two orders, and the
///   subsumers of the classes minted here, but nothing about the classes of the input.
///
/// These are the rules for which the order does matter, each with the test that says it is
/// absent:
/// - a poisoned super-role ends `process_fact`'s loop over the domains, while
///   `process_subsumer` applies all of them, so it matters whether a class got the fact
///   before or after its superclass did (`poisoned_roles`);
/// - an atomic disjunction forces the disjunct that is left when all others are excluded,
///   which is a different one, or none, if the exclusions come in another order. Only if in
///   the end all are excluded, though: then the class is empty in every order. So the
///   orders differ in what they record above empty classes, and one rule carries that to
///   other classes: `∀R.C ⊑ ∀R.D` from `C ⊑ D` (`disjunctions_by_class`, the source of
///   both the disjointness form and the `Sᵢ` form, together with `forall_keys_by_filler`).
///   The other rules conclude about `C` itself, or about a class below `C` or with a
///   successor in `C`, which is then empty too; what a nominal passes on is the exception,
///   but an empty nominal makes the ontology inconsistent.  Outside the engine, a reader of
///   the closure must not use what is recorded above an empty class either: the sweep for
///   `C ≡ D₁ ⊔ … ⊔ Dₙ` in `classify` intersects the subsumers of the `Dᵢ`, and leaves the
///   empty ones out. [`WorklistEngine::join_cases`] does the same inside the engine: at the
///   end it has given `C` what the `C ⊓ Dᵢ` that are not empty have in common, and nothing
///   more, because what it gave earlier was common to more of them.
/// - A count over the classes of a functional merge differs above empty classes too, so it is
///   kept apart from `forall_keys_by_filler` in the same way.
///
/// The list is complete for `process_subsumer`, `process_fact`, `process_unsat` and what
/// they call: the other rules (transitivity, conjunctions, disjointness, unsatisfiability,
/// existential triggers, domains, chains, inheritance, nominal reach, `∀` / `≤1` / inverse
/// keys, inverse-functional merge) test derived facts only positively, and are tried from
/// each premise as it is processed.  Their early exits skip repeats of the same conclusion.
/// Extend it with any new rule that reads the absence, the number or the order of facts.
fn order_is_free(rules: &ElRules) -> bool {
    let merges = rules.functional_supers_of.iter().any(|s| !s.is_empty());
    let differs_above_empty =
        !rules.disjunctions_by_class.is_empty() || (merges && !rules.min_keys_by_role.is_empty());
    rules.poisoned_roles.is_empty()
        && (!differs_above_empty || rules.forall_keys_by_filler.is_empty())
}

/// `class ⊑ D₁ ⊔ … ⊔ Dₙ`, all atomic.
#[derive(Clone)]
struct Disjunction {
    class: ClassId,
    disjuncts: Box<[ClassId]>,
    /// The number of classes disjoint from a disjunct, summed over the disjuncts.
    scan_steps: usize,
}

/// The disjunctions with a disjunct that a class is disjoint from, ascending.
#[derive(Clone)]
enum ExcludedFrom {
    Few(Box<[usize]>),
    /// More than [`DisjunctionIndex::FEW_MAX`]: not listed, to bound the memory.
    Many,
}

/// The atomic disjunctions, in the order of their classes, and which of them the
/// disjointness of a class bears on.
#[derive(Clone)]
struct DisjunctionIndex {
    all: Vec<Disjunction>,
    by_class: HashMap<ClassId, std::ops::Range<usize>>,
    /// Per class; empty if there are no disjunctions.
    excluded_by: Vec<Option<ExcludedFrom>>,
}

/// What the subsumers of a class exclude from the affected disjunctions, marked at the
/// first use.
struct MarkedExclusions {
    by: Vec<ClassId>,
    steps: usize,
    excluded: Option<hashbrown::HashSet<ClassId>>,
}

impl DisjunctionIndex {
    /// Up to so many steps, look for the disjoint classes without asking if marking is less.
    const SCAN_MAX: usize = 256;
    const FEW_MAX: usize = 256;

    fn new(
        by_class: &HashMap<ClassId, Vec<Box<[ClassId]>>>,
        disjoints_by_class: &[Vec<ClassId>],
    ) -> Self {
        let mut classes: Vec<ClassId> = by_class.keys().copied().collect();
        classes.sort_unstable_by_key(|c| c.index());
        let mut index = Self {
            all: Vec::new(),
            by_class: HashMap::new(),
            excluded_by: Vec::new(),
        };
        if classes.is_empty() {
            return index;
        }
        let mut excluding: Vec<Vec<usize>> = vec![Vec::new(); disjoints_by_class.len()];
        for class in classes {
            let start = index.all.len();
            for disjuncts in &by_class[&class] {
                let u = index.all.len();
                let mut scan_steps = 0;
                for di in disjuncts {
                    let others = &disjoints_by_class[di.index() as usize];
                    scan_steps += others.len();
                    for &g in others {
                        let list = &mut excluding[g.index() as usize];
                        if list.last() != Some(&u) && list.len() <= Self::FEW_MAX {
                            list.push(u);
                        }
                    }
                }
                index.all.push(Disjunction {
                    class,
                    disjuncts: disjuncts.clone(),
                    scan_steps,
                });
            }
            index.by_class.insert(class, start..index.all.len());
        }
        index.excluded_by = excluding
            .into_iter()
            .map(|list| match list.len() {
                0 => None,
                1..=Self::FEW_MAX => Some(ExcludedFrom::Few(list.into_boxed_slice())),
                _ => Some(ExcludedFrom::Many),
            })
            .collect();
        index
    }

    /// The disjunctions with a disjunct that `class` is disjoint from.
    fn excluded_by(&self, class: ClassId) -> Option<&ExcludedFrom> {
        // Classes made at run time have no disjoint classes and no entry.
        self.excluded_by.get(class.index() as usize)?.as_ref()
    }

    /// The disjunctions declared on `class`.
    fn of_class(&self, class: ClassId) -> std::ops::Range<usize> {
        self.by_class.get(&class).cloned().unwrap_or_default()
    }
}

/// Conjunctions by body class: `(b₁ ⊓ … ⊓ bₙ)` number `i` is listed under each `bₖ`.
///
/// A class can be a body of thousands of conjunctions, and each new `C ⊑ D` asks which of
/// those with body `D` are complete for `C`.  So a long list is also indexed by a second
/// body: `C` then looks up its own subsumers instead of testing every conjunction.
#[derive(Clone)]
struct ConjunctionIndex {
    by_body: Vec<Vec<usize>>,
    /// `(body, partner)` for the bodies with more than [`Self::SCAN_MAX`] conjunctions.
    /// The partner is one other body, or the body itself if there is no other.
    by_partner: hashbrown::HashMap<(ClassId, ClassId), Vec<usize>>,
}

impl ConjunctionIndex {
    const SCAN_MAX: usize = 32;

    fn new<'a>(
        num_classes: usize,
        count: usize,
        bodies_of: impl Fn(usize) -> &'a [ClassId],
    ) -> Self {
        let mut index = Self {
            by_body: vec![Vec::new(); num_classes],
            by_partner: hashbrown::HashMap::new(),
        };
        for i in 0..count {
            index.add(i, &bodies_of);
        }
        index
    }

    fn grow_to(&mut self, num_classes: usize) {
        if self.by_body.len() < num_classes {
            self.by_body.resize_with(num_classes, Vec::new);
        }
    }

    /// List conjunction `i`, which must be higher than the ones listed so far.
    fn add<'a>(&mut self, i: usize, bodies_of: impl Fn(usize) -> &'a [ClassId]) {
        for &body in bodies_of(i) {
            let list = &mut self.by_body[body.index() as usize];
            list.push(i);
            let unindexed = match list.len() {
                ..=Self::SCAN_MAX => continue,
                len if len == Self::SCAN_MAX + 1 => &list[..],
                len => &list[len - 1..],
            };
            for &j in unindexed {
                let partner = bodies_of(j).iter().copied().find(|&b| b != body);
                self.by_partner
                    .entry((body, partner.unwrap_or(body)))
                    .or_default()
                    .push(j);
            }
        }
    }

    /// Conjunctions with body `d` whose bodies are all subsumers of `c`, ascending.
    /// `d` itself must already be one.
    fn complete<'a>(
        &self,
        d: ClassId,
        c: ClassId,
        subsumers: &IdMatrix,
        bodies_of: impl Fn(usize) -> &'a [ClassId],
    ) -> Vec<usize> {
        let ci = c.index() as usize;
        let holds = |i: &usize| {
            bodies_of(*i)
                .iter()
                .all(|b| subsumers.contains(ci, b.index()))
        };
        let list = &self.by_body[d.index() as usize];
        if list.len() <= Self::SCAN_MAX || list.len() <= subsumers.row_len(ci) {
            return list.iter().copied().filter(holds).collect();
        }
        let mut out: Vec<usize> = subsumers
            .row_ascending(ci)
            .into_iter()
            .filter_map(|e| self.by_partner.get(&(d, ClassId::new(e))))
            .flatten()
            .copied()
            .filter(holds)
            .collect();
        out.sort_unstable();
        out
    }
}

/// The chain rule's step from a tail's pair `(r2', T)` to the derived pair `(sup, T)`,
/// remembered per super-role: chains take it tens of millions of times.
#[derive(Clone, Default)]
struct ChainLift {
    /// `by_sup[sup][tail pair]`, [`ChainLift::UNSET`] where not asked yet.
    by_sup: Vec<Vec<PairId>>,
    entries: usize,
}

impl ChainLift {
    const UNSET: PairId = PairId::MAX;

    fn get(&mut self, facts: &mut FactStore, sup: RoleId, tail: PairId) -> PairId {
        let (si, ti) = (sup.index() as usize, tail as usize);
        if let Some(&pair) = self.by_sup.get(si).and_then(|row| row.get(ti))
            && pair != Self::UNSET
        {
            return pair;
        }
        let pair = facts.pair_id(sup, facts.pair(tail).1);
        if self.by_sup.len() <= si {
            self.by_sup.resize_with(si + 1, Vec::new);
        }
        let row = &mut self.by_sup[si];
        // At most 4 bytes per fact in all, however many roles and pairs there are.
        let more = (ti + 1).saturating_sub(row.len());
        if self.entries + more <= facts.len() + (1 << 20) {
            self.entries += more;
            if more > 0 {
                row.resize(ti + 1, Self::UNSET);
            }
            row[ti] = pair;
        }
        pair
    }
}

/// Two classes, lower id first.
fn ordered(a: ClassId, b: ClassId) -> (ClassId, ClassId) {
    if a.index() <= b.index() {
        (a, b)
    } else {
        (b, a)
    }
}

/// A search for pairwise distinct fillers with enough successors between them
/// ([`WorklistEngine::fire_distinct_min`]).
#[derive(Default)]
struct DistinctFillers {
    /// `(T, m)`.
    fillers: Vec<(ClassId, u32)>,
}

/// What [`DistinctFillers::reaches`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reach {
    Yes,
    No,
    /// Not yet, at the bound.
    Cut,
}

impl DistinctFillers {
    /// After so many comparisons of two fillers, no other choice is tried.
    const TESTS_MAX: u32 = 2_000;

    /// Whether some pairwise `distinct` fillers have `n` successors together. The first try
    /// takes each filler that fits, in order; the bound holds for the others.
    fn reaches(&self, n: u32, mut distinct: impl FnMut(ClassId, ClassId) -> bool) -> Reach {
        // `left[i]`: the successors of the fillers from `i` on, if all were distinct.
        let mut left: Vec<u64> = vec![0; self.fillers.len() + 1];
        for (i, &(_, m)) in self.fillers.iter().enumerate().rev() {
            left[i] = left[i + 1] + u64::from(m);
        }
        let need = u64::from(n);
        let mut tests = 0;
        let mut picked: Vec<usize> = Vec::new();
        let mut have = 0;
        let mut i = 0;
        loop {
            if have + left[i] < need {
                // Not with this choice: give up the last filler picked and go on after it.
                let Some(last) = picked.pop() else {
                    return Reach::No;
                };
                if tests > Self::TESTS_MAX {
                    return Reach::Cut;
                }
                have -= u64::from(self.fillers[last].1);
                i = last + 1;
                continue;
            }
            // `left[len] = 0`, so there is a filler at `i`, or enough already.
            let (t, m) = self.fillers[i];
            if picked.iter().all(|&p| {
                tests += 1;
                distinct(self.fillers[p].0, t)
            }) {
                picked.push(i);
                have += u64::from(m);
                if have >= need {
                    return Reach::Yes;
                }
            }
            i += 1;
        }
    }
}

/// SP-B2a per-disjunction state (see `WorklistEngine::b2_disjunctions`).
#[derive(Clone)]
struct B2Disjunction {
    class: ClassId,
    disjuncts: Box<[ClassId]>,
    synthetics: Box<[ClassId]>,
    fired: bool,
    /// The `Sᵢ` that lacked a class the last time one was asked for
    /// ([`WorklistEngine::all_cases_under`]).
    lacking: usize,
}

impl WorklistEngine {
    #[allow(clippy::too_many_arguments)]
    fn new(
        num_user_classes: usize,
        num_total_classes: usize,
        rules: ElRules,
        tseitin: TseitinAllocator,
        role_super: Vec<Box<[RoleId]>>,
        record_proofs: bool,
        proof_trace: Option<ProofTrace>,
    ) -> Self {
        let conjunctive_by_body =
            ConjunctionIndex::new(num_total_classes, rules.conjunctive_triggers.len(), |t| {
                &rules.conjunctive_triggers[t].bodies
            });
        let conjunctive_unsat_by_body =
            ConjunctionIndex::new(num_total_classes, rules.conjunctive_unsat.len(), |u| {
                &rules.conjunctive_unsat[u].bodies
            });
        let mut existential_triggers_by_body: Vec<Vec<usize>> = vec![Vec::new(); num_total_classes];
        for (idx, trigger) in rules.existential_triggers.iter().enumerate() {
            existential_triggers_by_body[trigger.body.index() as usize].push(idx);
        }
        let mut disjoints_by_class: Vec<Vec<ClassId>> = vec![Vec::new(); num_total_classes];
        for &(a, b) in &rules.disjoint_pairs {
            disjoints_by_class[a.index() as usize].push(b);
            disjoints_by_class[b.index() as usize].push(a);
        }
        let disjunctions = DisjunctionIndex::new(&rules.disjunctions_by_class, &disjoints_by_class);
        let mut distinct_pairs = hashbrown::HashSet::new();
        let mut in_distinct_pair = hashbrown::HashSet::new();
        if !rules.min_keys_by_role.is_empty() {
            // `A ⊓ B ⊑ ⊥` is disjointness too; `RUSTDL_NEG_TO_BOT_GCI` writes `A ⊑ ¬B` that way.
            let two_body_unsat =
                rules
                    .conjunctive_unsat
                    .iter()
                    .filter_map(|u| match u.bodies[..] {
                        [a, b] if a != b => Some((a, b)),
                        _ => None,
                    });
            for (a, b) in rules
                .disjoint_pairs
                .iter()
                .chain(&rules.distinct_nominal_pairs)
                .copied()
                .chain(two_body_unsat)
            {
                distinct_pairs.insert(ordered(a, b));
                in_distinct_pair.extend([a, b]);
            }
        }
        let contexts = rules.inverse.as_ref();
        let contexts_have_unions = contexts.is_some_and(|i| i.has_unions());
        let subsumed_by = IdMatrix::with_capacity(num_total_classes);
        // Populate atomic_content_of for all static Tseitin synthetics.
        // The bodies in tseitin.by_body are sorted Vec<ClassId>; we treat
        // each body operand as atomic (the bodies contain only user-class IDs
        // and existential-marker IDs from introduce_existential_marker, which
        // are themselves above the user vocabulary but bounded).
        let mut atomic_content_of: HashMap<ClassId, std::collections::BTreeSet<ClassId>> =
            HashMap::new();
        for (body, &synthetic) in &tseitin.by_body {
            let atoms: std::collections::BTreeSet<ClassId> = body.iter().copied().collect();
            atomic_content_of.insert(synthetic, atoms);
        }
        // Build the role-super bitset from the already-built dense Vec.
        // `role_super_bitset[r].contains(s)` iff `r ⊑ s` (including reflexive).
        // Used for O(1) sub-role tests in the hot loop, replacing the O(k)
        // `slice_contains` that was ~21% of galen wall post-fix1.
        let num_roles = role_super.len();
        let mut role_super_bitset: Vec<FixedBitSet> =
            vec![FixedBitSet::with_capacity(num_roles); num_roles];
        for (r_idx, supers) in role_super.iter().enumerate() {
            for s in supers {
                let si = s.index() as usize;
                if si < num_roles {
                    role_super_bitset[r_idx].insert(si);
                }
            }
        }
        let role_effects = role_super
            .iter()
            .map(|supers| {
                supers
                    .iter()
                    .copied()
                    .filter(|r| {
                        rules.role_domains.contains_key(r) || rules.poisoned_roles.contains(r)
                    })
                    .collect()
            })
            .collect();
        let chains_local = !record_proofs && order_is_free(&rules);
        Self {
            subsumers: Subsumers::with_capacity(num_total_classes),
            subsumed_by,
            queued: None,
            facts: FactStore::new(num_total_classes),
            todo_subsumer: VecDeque::new(),
            chain_lift: ChainLift::default(),
            chains_local,
            role_effects,
            todo_unsat: VecDeque::new(),
            enqueue_dedup: enqueue_dedup_enabled(),
            trans_diff: trans_diff_enabled(),
            et_local: et_local_enabled(),
            work: 0,
            trans_candidates: 0,
            work_clock: sat_work_clock_enabled(),
            peak_todo_subsumer: 0,
            rules,
            role_super,
            role_super_bitset,
            conjunctive_by_body,
            conjunctive_unsat_by_body,
            existential_triggers_by_body,
            disjoints_by_class,
            disjunctions,
            union_work: 0,
            distinct_pairs,
            in_distinct_pair,
            distinct_above: HashMap::new(),
            groups: hashbrown::HashMap::new(),
            group_of: hashbrown::HashMap::new(),
            most_told: hashbrown::HashMap::new(),
            most_told_any: hashbrown::HashMap::new(),
            count_work: 0,
            count_cut: false,
            num_user_classes,
            num_total_classes,
            tseitin_runtime: tseitin,
            merged_atom_sets: HashMap::new(),
            atomic_content_of,
            phase2d_facts_inherited: 0,
            beyond_contexts: false,
            contexts_have_unions,
            phase2c_sub_role_propagations: 0,
            b2_disjunctions: Vec::new(),
            b2_synth_to_disj: HashMap::new(),
            record_proofs,
            proof_trace,
        }
    }

    /// O(1) sub-role test: returns `true` iff `r ⊑ s` in the reflexive-transitive
    /// super-role closure. Uses `role_super_bitset` so it avoids the linear slice
    /// scan that `supers_of(role_super, r).contains(&s)` performed.
    #[inline]
    fn is_sub_role(&self, r: RoleId, s: RoleId) -> bool {
        let ri = r.index() as usize;
        let si = s.index() as usize;
        self.role_super_bitset
            .get(ri)
            .is_some_and(|bs| si < bs.len() && bs.contains(si))
    }

    /// Snapshot the bitset at `subsumers.subsumers[c.index()]` as a
    /// `Vec<ClassId>`. Used at points where the borrow into the
    /// bitset would conflict with subsequent mutation.
    fn supers_of_class(&self, c: ClassId) -> Vec<ClassId> {
        self.subsumers
            .subsumers
            .row_ascending(c.index() as usize)
            .into_iter()
            .map(ClassId::new)
            .collect()
    }

    /// Whether an existential trigger's head is also handed to every subclass
    /// of the fact's subject (the pre-#688 rules).  False only under
    /// `RUSTDL_SAT_ET_LOCAL=1` outside proof recording; see [`et_local_enabled`].
    fn et_subclass_fan_out(&self) -> bool {
        !self.et_local || self.record_proofs
    }

    /// Snapshot the reverse bitset at `subsumed_by[c.index()]` as a
    /// `Vec<ClassId>`.
    fn subs_of_class(&self, c: ClassId) -> Vec<ClassId> {
        self.subsumed_by
            .row_ascending(c.index() as usize)
            .into_iter()
            .map(ClassId::new)
            .collect()
    }

    /// Return the transitive atomic content of class `c`. For synthetics
    /// tracked in `atomic_content_of`, returns the stored set. For any
    /// class not in the map (i.e., a user-vocabulary atomic or an
    /// existential marker that wasn't given an explicit entry), returns
    /// the singleton `{c}`.
    fn atomic_content_of_or_self(&self, c: ClassId) -> std::collections::BTreeSet<ClassId> {
        if let Some(set) = self.atomic_content_of.get(&c) {
            set.clone()
        } else {
            let mut s = std::collections::BTreeSet::new();
            s.insert(c);
            s
        }
    }

    /// Introduce a runtime Tseitin synthetic for the conjunction of the
    /// body's atomic classes. Returns the synthetic class id
    /// (deduplicated — passing the same sorted body twice returns the
    /// same id without allocating a new one).
    ///
    /// Beyond `TseitinAllocator::introduce` (which only mutates
    /// `self.rules`), this method ALSO:
    /// - Grows `self.subsumers`/`self.subsumed_by` bitsets and the
    ///   per-class index Vecs to fit the new id.
    /// - Indexes the new conjunctive trigger into `conjunctive_by_body`.
    /// - Enqueues `synthetic ⊑ body[i]` subsumptions so the standard
    ///   rules pick them up.
    ///
    /// Because `tseitin_runtime` is seeded from the same `by_body` map
    /// as the collection-time allocator, a body `{A, B}` that was
    /// already Tseitin-introduced statically (e.g. for `∃r.(A⊓B) ⊑ T`)
    /// will return the SAME synthetic id here, so the runtime fact
    /// `(sub, r_func, F)` chains correctly into the existing existential
    /// trigger.
    fn introduce_runtime_synthetic(&mut self, body: Vec<ClassId>) -> ClassId {
        let before_atomic = self.rules.atomic_subsumptions.len();
        let before_conjunctive = self.rules.conjunctive_triggers.len();
        let before_conjunctive_unsat = self.rules.conjunctive_unsat.len();
        // Capture a clone of the body before `introduce` consumes it (sorts
        // and stores it) so we can compute atomic_content_of for the new
        // synthetic. On the dedup path we skip this.
        let body_clone = body.clone();
        let synthetic = self.tseitin_runtime.introduce(body, &mut self.rules);
        let s_idx = synthetic.index() as usize;
        let added_atomic = self.rules.atomic_subsumptions.len() - before_atomic;
        let added_conjunctive = self.rules.conjunctive_triggers.len() - before_conjunctive;
        if added_atomic == 0 && added_conjunctive == 0 {
            // Dedup hit — synthetic already exists; atomic_content_of already
            // has an entry for it (populated when first allocated).
            return synthetic;
        }
        // Track atomic content: flatten each body operand transitively into
        // the original-vocabulary atomic class IDs. The result is a flat
        // BTreeSet so the merge rule can use set operations directly.
        let mut atoms = std::collections::BTreeSet::new();
        for b in &body_clone {
            atoms.extend(self.atomic_content_of_or_self(*b));
        }
        self.atomic_content_of.insert(synthetic, atoms);
        // Grow per-class state if the synthetic id exceeds current capacity.
        let needed = s_idx + 1;
        if needed > self.num_total_classes {
            self.subsumers.subsumers.grow_to(needed);
            self.subsumers.unsatisfiable.grow(needed);
            self.subsumed_by.grow_to(needed);
            if let Some(q) = self.queued.as_mut() {
                q.fwd.grow_to(needed);
                q.bwd.grow_to(needed);
            }
            self.facts.grow_to(needed);
            self.conjunctive_by_body.grow_to(needed);
            self.conjunctive_unsat_by_body.grow_to(needed);
            while self.existential_triggers_by_body.len() < needed {
                self.existential_triggers_by_body.push(Vec::new());
            }
            while self.disjoints_by_class.len() < needed {
                self.disjoints_by_class.push(Vec::new());
            }
            self.num_total_classes = needed;
        }
        // Index any new conjunctive triggers into conjunctive_by_body.
        for added_idx in before_conjunctive..self.rules.conjunctive_triggers.len() {
            self.conjunctive_by_body
                .add(added_idx, |t| &self.rules.conjunctive_triggers[t].bodies);
        }
        // Tripwire: `introduce` must never append a ConjunctiveUnsat rule at runtime.
        // If it ever does, the rule would be silently un-indexed and silently dropped —
        // the exact bug class this work exists to prevent.  The debug_assert fires in
        // `cargo test` (debug profile) but compiles out in release.
        debug_assert_eq!(
            before_conjunctive_unsat,
            self.rules.conjunctive_unsat.len(),
            "runtime rule addition must re-index conjunctive_unsat_by_body",
        );
        // A conjunction minted at runtime is mentioned by no axiom: register its
        // definition so a proof can render it, and record each projection
        // `F ⊑ Bi` as definitional, so `prove` does not report it as uncited.
        if let Some(t) = self.proof_trace.as_mut() {
            t.synthetic_defs
                .entry(synthetic)
                .or_insert_with(|| proof::SyntheticDef::TseitinConj(body_clone.clone()));
        }
        // Enqueue the F ⊑ Bi atomic subsumptions so existing rules fire on them.
        for added_idx in before_atomic..self.rules.atomic_subsumptions.len() {
            let sub_ax = self.rules.atomic_subsumptions[added_idx];
            if self.record_proofs && !self.subsumers.contains(sub_ax.sub, sub_ax.sup) {
                let inf = Inference {
                    rule: ElRule::SyntheticDefinition,
                    premise_facts: vec![],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Sub(sub_ax.sub, sub_ax.sup), inf);
                }
            }
            self.push_subsumer(sub_ax.sub, sub_ax.sup);
        }
        synthetic
    }

    /// Seed the worklist from told axioms + reflexivity.
    fn seed(&mut self, internal: &InternalOntology) {
        // Reflexive `C ⊑ C` for every declared class. Synthetic
        // Tseitin classes get their reflexive entry implicitly via
        // the conjunctive-trigger / atomic-subsumption rules that
        // introduced them.
        for i in 0..self.num_user_classes {
            let id = ClassId::new(u32::try_from(i).expect("class count fits in u32"));
            self.push_subsumer(id, id);
        }
        // Synthetic Tseitin classes need explicit reflexivity too —
        // they don't appear in the user vocabulary but the engine
        // still derives `F ⊑ F` for them via told rules. Push them
        // up-front to keep behaviour matched with the previous
        // HashSet implementation.
        for i in self.num_user_classes..self.num_total_classes {
            let id = ClassId::new(u32::try_from(i).expect("class count fits in u32"));
            self.push_subsumer(id, id);
        }
        // Told atomic subsumers. When proof recording is on, tag each
        // seeded subsumption with the axiom that produced it.
        if self.record_proofs {
            let axiom_refs: Vec<Option<usize>> = self
                .proof_trace
                .as_ref()
                .map(|t| t.atomic_sub_axiom.clone())
                .unwrap_or_default();
            // Index-and-copy (rather than `.iter().enumerate()`) so the loop
            // body can call `&mut self` methods: `AtomicSubsumption` is `Copy`,
            // so no borrow of `self.rules` stays live across `push_subsumer`.
            for idx in 0..self.rules.atomic_subsumptions.len() {
                let rule = self.rules.atomic_subsumptions[idx];
                self.push_subsumer(rule.sub, rule.sup);
                // Pre-record ToldSubsumer so process_subsumer finds it after
                // record_subsumer; we use the probe in record_subsumer_with_rule.
                let ax_ref = axiom_refs.get(idx).copied().flatten().map(AxiomRef);
                if let Some(t) = self.proof_trace.as_mut() {
                    let by_definition = ax_ref.is_none() && t.is_smaller_count(rule.sub, rule.sup);
                    let inf = Inference {
                        rule: if by_definition {
                            ElRule::SyntheticDefinition
                        } else {
                            ElRule::ToldSubsumer
                        },
                        premise_facts: vec![],
                        axiom_refs: ax_ref.into_iter().collect(),
                    };
                    t.record(DerivedFact::Sub(rule.sub, rule.sup), inf);
                }
            }
        } else {
            for idx in 0..self.rules.atomic_subsumptions.len() {
                let rule = self.rules.atomic_subsumptions[idx];
                self.push_subsumer(rule.sub, rule.sup);
            }
        }
        // `⊤ ⊑ C` broadcast: C is Top-equivalent ⟹ every class ⊑ C. Seed `(X, C)`
        // for every class X and every top subsumer C; the fixpoint then closes
        // transitively (X ⊑ C ⊑ D ⟹ X ⊑ D) and fires C's downstream rules on each X.
        // No-op unless the ontology has a `⊤ ⊑ …` axiom.
        //
        // #444: X ranges over every class id, synthetic ones included (markers,
        // Tseitin synthetics, ⊤-witnesses, keys, nominal stand-ins, the reserved
        // query class). `⊤ ⊑ C` holds of every element, so of every synthetic's
        // extension too; over the user classes only, a marker fact target `M ≡ ∃s.B`
        // never got `C`, and `X ⊑ ∃r.M`, `∃r.C ⊑ W` missed `X ⊑ W`. Synthetics minted
        // at runtime are conjunctions `F ⊑ Bᵢ` and inherit through the closure.
        //
        // Cost: every fact of a top subsumer (`K⊤ →r B` for `⊤ ⊑ ∃r.B`) is copied
        // onto every class by fact inheritance, O(classes × facts(K⊤)), which
        // completeness needs in this engine.
        if !self.rules.top_subsumers.is_empty() {
            let tops = self.rules.top_subsumers.clone();
            let top_key = self.tseitin_runtime.top_key;
            // Proof steps: `x ⊑ K⊤` is `x ⊑ ⊤`, definitional. A synthetic `x ⊑ C`
            // cites the `⊤ ⊑ C` axiom, so a proof through a marker (#444) has no gap.
            // A user class's `x ⊑ C` stays unrecorded, as before (`prove` falls back
            // to a justification).
            let top_axioms: Vec<Option<usize>> = if self.record_proofs {
                tops.iter()
                    .map(|&c| top_subsumer_axiom(internal, c))
                    .collect()
            } else {
                Vec::new()
            };
            for i in 0..self.num_total_classes {
                let x = ClassId::new(u32::try_from(i).expect("class count fits in u32"));
                for (k, &c) in tops.iter().enumerate() {
                    if self.record_proofs && !self.subsumers.contains(x, c) {
                        let inf = if Some(c) == top_key {
                            Some(Inference {
                                rule: ElRule::SyntheticDefinition,
                                premise_facts: vec![],
                                axiom_refs: vec![],
                            })
                        } else if i >= self.num_user_classes {
                            Some(Inference {
                                rule: ElRule::ToldSubsumer,
                                premise_facts: vec![],
                                axiom_refs: top_axioms[k].map(AxiomRef).into_iter().collect(),
                            })
                        } else {
                            None
                        };
                        if let (Some(inf), Some(t)) = (inf, self.proof_trace.as_mut()) {
                            t.record(DerivedFact::Sub(x, c), inf);
                        }
                    }
                    self.push_subsumer(x, c);
                }
            }
        }
        // Told existential facts (snapshot first to release the
        // borrow into `self.rules`).
        let told: Vec<ExistentialFact> = self.rules.existential_facts.clone();
        if self.record_proofs {
            let fact_axioms: Vec<Option<usize>> = self
                .proof_trace
                .as_ref()
                .map(|t| t.existential_fact_axiom.clone())
                .unwrap_or_default();
            for (idx, fact) in told.into_iter().enumerate() {
                let ax_ref = fact_axioms.get(idx).copied().flatten().map(AxiomRef);
                let df = DerivedFact::Exist(fact.sub, fact.role, fact.target);
                let inf = Inference {
                    rule: ElRule::ToldFact,
                    premise_facts: vec![],
                    axiom_refs: ax_ref.into_iter().collect(),
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(df, inf);
                }
                self.push_fact(fact);
            }
        } else {
            for fact in told {
                self.push_fact(fact);
            }
        }
        // Phase D4: classes told directly to be unsatisfiable via
        // `SubClassOf(Atomic, Bot)` (data-axiom preprocessing clash
        // emission). enqueue_unsat queues them; process_unsat
        // propagates to subclasses + fact targets via the standard
        // rules.
        let directly_unsat: Vec<ClassId> = self.rules.directly_unsat.clone();
        if self.record_proofs {
            let unsat_axioms: Vec<Option<usize>> = self
                .proof_trace
                .as_ref()
                .map(|t| t.directly_unsat_axiom.clone())
                .unwrap_or_default();
            for (idx, c) in directly_unsat.into_iter().enumerate() {
                let ax_ref = unsat_axioms.get(idx).copied().flatten().map(AxiomRef);
                let inf = Inference {
                    rule: ElRule::ToldUnsat,
                    premise_facts: vec![],
                    axiom_refs: ax_ref.into_iter().collect(),
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Unsat(c), inf);
                }
                self.enqueue_unsat(c);
            }
        } else {
            for c in directly_unsat {
                self.enqueue_unsat(c);
            }
        }
        // Task 2b Bug 1: `⊤ ⊑ ⊥` — globally inconsistent KB. Mark every user
        // class unsatisfiable (mirrors the `classify_inconsistent` convention).
        // Done here (after `directly_unsat`) so `process_unsat` propagation can
        // still derive via subclass/fact chains even for classes seeded both ways.
        if self.rules.global_unsat {
            for i in 0..self.num_user_classes {
                let id = ClassId::new(u32::try_from(i).expect("class count fits in u32"));
                self.enqueue_unsat(id);
            }
        }
        // Reflexivity proof records: record Sub(C,C) for every user class
        // (the told-subsumer loop will override if there's also an axiom, but
        // first-writer-wins so reflexivity lands unless we record told first).
        // We do this AFTER told so told wins if both apply (Sub(C,C) may be
        // derived both by reflexivity and by a told axiom C ⊑ C).
        // In practice the seeding queues Sub(C,C) before atomic_subsumptions,
        // so we record reflexivity here after the told seeds.
        if self.record_proofs {
            for i in 0..internal.vocabulary.num_classes() {
                let id = ClassId::new(u32::try_from(i).expect("class count fits in u32"));
                let df = DerivedFact::Sub(id, id);
                let inf = Inference {
                    rule: ElRule::Reflexivity,
                    premise_facts: vec![],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(df, inf);
                }
            }
        }
        // SP-B2a: create `Sᵢ = C⊓Dᵢ` synthetics for each atomic disjunction (ingested
        // by B1 into `disjunctions_by_class`) and register the reverse map. The
        // fixpoint determines each `Sᵢ`'s satisfiability via the existing rules; the
        // `process_unsat` hook forces the disjunction when an `Sᵢ` becomes unsat.
        if !self.rules.disjunctions_by_class.is_empty() {
            let mut disjunctions: Vec<(ClassId, Vec<Box<[ClassId]>>)> = self
                .rules
                .disjunctions_by_class
                .iter()
                .map(|(k, v)| (*k, v.clone()))
                .collect();
            // Hash map order would make the synthetic class ids nondeterministic.
            disjunctions.sort_unstable_by_key(|&(c, _)| c.index());
            for (c, disjs) in disjunctions {
                for disj in disjs {
                    let synthetics: Vec<ClassId> = disj
                        .iter()
                        .map(|&di| self.introduce_runtime_synthetic(vec![c, di]))
                        .collect();
                    let idx = self.b2_disjunctions.len();
                    for &s in &synthetics {
                        self.b2_synth_to_disj.entry(s).or_default().push(idx);
                    }
                    self.b2_disjunctions.push(B2Disjunction {
                        class: c,
                        disjuncts: disj,
                        synthetics: synthetics.into_boxed_slice(),
                        fired: false,
                        lacking: 0,
                    });
                }
            }
        }
    }

    /// Drain queues until all three are empty.
    fn run(&mut self) {
        loop {
            if let Some((c, d)) = self.todo_subsumer.pop_front() {
                self.process_subsumer(c, d);
            } else if let Some(fact) = self.facts.pop() {
                self.process_fact(fact);
            } else if let Some(c) = self.todo_unsat.pop_front() {
                self.process_unsat(c);
            } else {
                break;
            }
        }
        self.finish();
    }

    /// Deadline-bounded sibling of [`Self::run`]: drain the queues until they
    /// are empty **or** `deadline` passes, whichever comes first. Returns
    /// `true` iff the fixpoint was ABANDONED (deadline hit with work left).
    ///
    /// **Sound on abort.** Every fact the engine has derived so far is
    /// entailed, so an abandoned fixpoint is a strict UNDER-approximation of
    /// the closure: it can only MISS subsumptions / unsat flags, never invent
    /// one. Callers MUST surface the `true` return as incomplete.
    ///
    /// The clock is read once every [`DEADLINE_CHECK_STRIDE`] units of work
    /// rather than per pop — `Instant::now()` in a saturation-hot loop has been
    /// measured at over 10% of self-time in this codebase. A unit is a pop, and,
    /// with [`sat_work_clock_enabled`], also a subsumer push or a fact insert
    /// attempt, so the overshoot is bounded by the cost of one pop rather than
    /// 4,096 of them. The loop is written out separately from [`Self::run`] so
    /// the DEFAULT (unbounded) path takes no per-pop test; its only addition is
    /// the `work` increment in the two push functions, which `perf stat` puts
    /// within ±0.1% of the old instruction count on galen, go-basic and
    /// `ore_ont_9318`.
    fn run_until(&mut self, deadline: std::time::Instant) -> bool {
        let mut aborted = false;
        let mut ticks: u32 = 0;
        let mut work_at_check = self.work;
        loop {
            ticks += 1;
            let due = if self.work_clock {
                u64::from(ticks) + (self.work - work_at_check) >= u64::from(DEADLINE_CHECK_STRIDE)
            } else {
                ticks >= DEADLINE_CHECK_STRIDE
            };
            if due {
                ticks = 0;
                work_at_check = self.work;
                if std::time::Instant::now() >= deadline {
                    aborted = true;
                    break;
                }
            }
            if let Some((c, d)) = self.todo_subsumer.pop_front() {
                self.process_subsumer(c, d);
            } else if let Some(fact) = self.facts.pop() {
                self.process_fact(fact);
            } else if let Some(c) = self.todo_unsat.pop_front() {
                self.process_unsat(c);
            } else {
                break;
            }
        }
        self.finish();
        aborted
    }

    /// `RUSTDL_SAT_INVERSE`: with a finished closure, add what contexts for successors find,
    /// and close again, until nothing is new. This stops at the [`InverseDeadline`] of the
    /// thread. All that follows without it is there already then.
    fn run_inverse(&mut self) {
        let Some(inverse) = self.rules.inverse.clone() else {
            return;
        };
        let limit = InverseDeadline::limit();
        let unions = inverse.for_unions;
        let size = self.rules.size();
        let max = ContextLimits::new(size, unions);
        let (mut cut, mut late, mut aborted) = (false, false, false);
        // Whether the contexts got as far as they would without unions, each time.
        let (mut base_done, mut unsplit) = (true, false);
        for n in 1.. {
            let start = std::time::Instant::now();
            let found = inverse::round(self, &inverse, max, limit);
            cut |= found.cut;
            late |= found.late;
            base_done &= found.base_done;
            unsplit |= found.unsplit;
            tracing::debug!(
                round = n,
                named = self.num_user_classes,
                classes = self.num_total_classes,
                facts = self.rules.existential_facts.len(),
                triggers = inverse.size(),
                contexts = found.contexts,
                bytes = found.bytes,
                cases = found.cases,
                decided = found.decided,
                subsumers = found.subsumers.len(),
                empty = found.empty.len(),
                cut = found.cut,
                late = found.late,
                ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
                "inverse roles"
            );
            if found.subsumers.is_empty() && found.empty.is_empty() {
                break;
            }
            self.beyond_contexts = false;
            for &(x, h) in &found.subsumers {
                self.enqueue_subsumer(ClassId::new(x), ClassId::new(h));
            }
            for &x in &found.empty {
                self.enqueue_unsat(ClassId::new(x));
            }
            if let Some(limit) = InverseDeadline::limit_after() {
                aborted = self.run_until(limit);
            } else {
                self.run();
            }
            // The contexts have the other rules of the engine, and a context with a class has
            // all that the class has. So what these rules drew from the results was known
            // there, and only a further rule can lead to more.
            if aborted || late || !self.beyond_contexts {
                #[cfg(test)]
                // Not with unions: a case knows of another class only what its row has.
                if !aborted && !late && !cut && !unions {
                    let more = inverse::round(self, &inverse, max, None);
                    let named = u32::try_from(self.num_user_classes).expect("fits");
                    assert!(more.subsumers.iter().all(|&(_, h)| h >= named));
                    assert!(more.empty.is_empty());
                }
                break;
            }
        }
        let late = late || aborted;
        self.subsumers.inverse_cut |= cut;
        self.subsumers.inverse_late |= late;
        if late {
            INVERSE_SPENT.set(true);
        }
        if unions {
            count(&UNION_BOUND_CUTS, cut);
            count(&UNION_DEADLINE_CUTS, late);
            count(&UNION_CLASSES_ONLY, unsplit && !cut && !late);
            // `with_input` starts again, and that run counts for the inverse roles.
            self.subsumers.unions_in_the_way = cut && !late && !base_done;
        } else {
            count(&INVERSE_BOUND_CUTS, cut);
        }
        count(
            &INVERSE_DEADLINE_CUTS,
            late && !(unions && base_done && !aborted),
        );
    }

    /// Post-fixpoint bookkeeping shared by [`Self::run`] and [`Self::run_until`].
    /// Safe to run on a PARTIAL fixpoint: both flags are derived from facts
    /// already recorded, so an abandoned run reports them under-approximately.
    fn finish(&mut self) {
        // Propagate the syntactic `⊤ ⊑ ⊥` certificate once, here, instead of
        // at each call site.  Previously three callers did this by hand; the
        // fourth (`build_run_engine_with_reserved`) forgot to, so its `Subsumers`
        // reported `globally_inconsistent == false` on a `⊤ ⊑ ⊥` KB (FINDING 2).
        self.subsumers.globally_inconsistent = self.rules.global_unsat;
        // Detect derived global inconsistency: if any `⊤`-subsumer class (a named
        // `C` with `SubClassOf(owl:Thing, C)`, or the ⊤ key `K⊤` of a non-atomic
        // `⊤ ⊑ D`, #445) ended up unsatisfiable, then ⊤ is
        // itself unsat → the KB is inconsistent even without a syntactic `⊤ ⊑ ⊥`.
        // Example: `{⊤ ⊑ E, E ⊑ ⊥}` — `E` is in `top_subsumers` and gets marked
        // unsat by `process_unsat`; this flag lets callers report inconsistency
        // without running the tableau.
        // **Soundness**: only fires when a `⊤`-forced class is provably empty —
        // an empty `top_subsumers` (e.g. `{A ⊑ ⊥, B ⊑ ⊥}`, no `⊤ ⊑ …` axiom)
        // never sets this, so a consistent-but-all-classes-empty KB stays consistent.
        self.subsumers.top_is_unsat = self
            .rules
            .top_subsumers
            .iter()
            .any(|&c| self.subsumers.is_unsatisfiable(c))
            // #307: a named individual exists in every model, so an unsat stand-in `N_a`
            // (`{a} ⊑ ⊥`, `a : Y ⊓ ¬Y`, …) is an inconsistent KB as well.
            || (sat_unsat_nominal_inconsistent_enabled()
                && self
                    .rules
                    .nominal_to_ind
                    .keys()
                    .any(|&k| self.subsumers.is_unsatisfiable(k)));
    }

    // -----------------------------------------------------------------------
    // Seed-sat API hooks (used by `seed_sat.rs`).
    // -----------------------------------------------------------------------

    /// Enqueue `c ⊑ d` as a starting fact, exactly as `seed` does for told
    /// subsumptions.  Used by the seed-sat API.
    pub(crate) fn inject_subsumer(&mut self, c: ClassId, d: ClassId) {
        self.push_subsumer(c, d);
    }

    /// Enqueue `c ⊑ ∃role.target` as a starting existential fact.
    pub(crate) fn inject_existential(&mut self, c: ClassId, role: RoleId, target: ClassId) {
        self.push_fact(ExistentialFact {
            sub: c,
            role,
            target,
        });
    }

    /// True iff saturation has proved `c ⊑ ⊥`.
    pub(crate) fn is_unsat_class(&self, c: ClassId) -> bool {
        self.subsumers.is_unsatisfiable(c)
    }

    /// Insert a derived `(C, D)` subsumer edge — no-op if already
    /// present. Returns whether the insert was new.
    ///
    /// Split out as an associated function over the two fields it touches so
    /// the seed loops can call it while holding an immutable borrow of
    /// `self.rules` (disjoint-field borrows).
    fn record_pair(
        subsumers: &mut Subsumers,
        subsumed_by: &mut IdMatrix,
        c: ClassId,
        d: ClassId,
    ) -> bool {
        let ci = c.index() as usize;
        let di = d.index() as usize;
        let newly = subsumers
            .subsumers
            .insert(ci, u32::try_from(di).expect("class id fits in u32"));
        if newly {
            subsumed_by.insert(di, u32::try_from(ci).expect("class id fits in u32"));
            return true;
        }
        false
    }

    /// Insert a derived `(C, D)` subsumer edge — no-op if already
    /// present. Returns whether the insert was new.
    fn record_subsumer(&mut self, c: ClassId, d: ClassId) -> bool {
        Self::record_pair(&mut self.subsumers, &mut self.subsumed_by, c, d)
    }

    /// **The single chokepoint for adding to `todo_subsumer`.**  Every push
    /// site must route through this (or through [`Self::enqueue_subsumer`],
    /// which delegates here): a direct `todo_subsumer.push_back` would bypass
    /// the `RUSTDL_SAT_ENQUEUE_DEDUP` queued-bit and re-admit duplicates.
    ///
    /// Flag ON: push only if the pair was never queued before.
    /// Flag OFF: push unconditionally.  Either way the pair is recorded at pop.
    fn push_subsumer(&mut self, c: ClassId, d: ClassId) {
        self.work += 1;
        if self.enqueue_dedup {
            let n = self.num_total_classes;
            let q = self.queued.get_or_insert_with(|| QueuedPairs {
                fwd: IdMatrix::with_capacity(n),
                bwd: IdMatrix::with_capacity(n),
            });
            if !q.fwd.insert(c.index() as usize, d.index()) {
                return;
            }
            q.bwd.insert(d.index() as usize, c.index());
        }
        self.todo_subsumer.push_back((c, d));
        if self.todo_subsumer.len() > self.peak_todo_subsumer {
            self.peak_todo_subsumer = self.todo_subsumer.len();
        }
    }

    /// The proof rule for a domain step that gives some class the domain head `dom`.
    /// #436: a trigger ⊤-marker `T_R ≡ ∃R.⊤` is a domain head by its own
    /// definition, not by an axiom (the step is `∃R.· ⊑ ∃R.⊤`), so it is a
    /// `SyntheticDefinition`, which needs no axiom; any other head keeps `axiom_rule`.
    fn domain_step_rule(&self, dom: ClassId, axiom_rule: ElRule) -> ElRule {
        let by_definition = self.proof_trace.as_ref().is_some_and(|t| {
            matches!(
                t.synthetic_defs.get(&dom),
                Some(proof::SyntheticDef::TopMarker { .. })
            )
        });
        if by_definition {
            ElRule::SyntheticDefinition
        } else {
            axiom_rule
        }
    }

    /// SP-B1, for the new subsumer `d` of `c`: whether a disjunction of `c` has no disjunct
    /// left, and the disjuncts that are the only one left of theirs.
    ///
    /// Looks only at the disjunctions of `d` and at those with a disjunct that `d` excludes;
    /// `d` changes no other. A deep hierarchy of unions has many others.
    fn forced_disjuncts(&mut self, c: ClassId, d: ClassId) -> (bool, Vec<ClassId>) {
        let index = &self.disjunctions;
        let excluded = index.excluded_by(d);
        let own = index.of_class(d);
        if own.is_empty() && excluded.is_none() {
            return (false, Vec::new());
        }
        let mut work = 0;
        let mut affected: Vec<usize> = own.collect();
        match excluded {
            Some(ExcludedFrom::Few(few)) => {
                work += few.len() as u64;
                affected.extend(few.iter().copied().filter(|&u| {
                    let class = index.all[u].class;
                    class != d && self.subsumers.contains(c, class)
                }));
            }
            Some(ExcludedFrom::Many) => {
                let supers = self.supers_of_class(c);
                affected = supers.iter().flat_map(|&g| index.of_class(g)).collect();
            }
            None => {}
        }
        // The order of the declaring classes, as if all disjunctions of `c` were looked at.
        affected.sort_unstable();
        let mut force_unsat = false;
        let mut force_subs: Vec<ClassId> = Vec::new();
        let mut marked: Option<MarkedExclusions> = None;
        for &u in &affected {
            let Disjunction {
                disjuncts,
                scan_steps,
                ..
            } = &index.all[u];
            // Two ways to ask whether a subsumer of `c` excludes a disjunct: look for the
            // classes disjoint from it among the subsumers, or mark all that the subsumers
            // exclude. For a union of `n` disjoint classes the first takes `n²` steps, below
            // `n` unions the second does.
            let mark = *scan_steps > DisjunctionIndex::SCAN_MAX && {
                let marked = marked.get_or_insert_with(|| {
                    let mut by = self.supers_of_class(c);
                    by.retain(|&g| match index.excluded_by(g) {
                        Some(ExcludedFrom::Few(few)) => {
                            few.iter().any(|u| affected.binary_search(u).is_ok())
                        }
                        Some(ExcludedFrom::Many) => true,
                        None => false,
                    });
                    let others = |g: &ClassId| self.disjoints_by_class[g.index() as usize].len();
                    MarkedExclusions {
                        steps: by.iter().map(others).sum(),
                        by,
                        excluded: None,
                    }
                });
                marked.steps < *scan_steps
            };
            let excluded = marked.as_mut().filter(|_| mark).map(|m| {
                &*m.excluded.get_or_insert_with(|| {
                    work += m.steps as u64;
                    let others = |g: &ClassId| &self.disjoints_by_class[g.index() as usize];
                    m.by.iter().flat_map(others).copied().collect()
                })
            });
            let mut left = disjuncts.iter().filter(|&di| {
                work += 1;
                match excluded {
                    Some(excluded) => !excluded.contains(di),
                    None => !self.disjoints_by_class[di.index() as usize]
                        .iter()
                        .any(|&g| {
                            work += 1;
                            self.subsumers.contains(c, g)
                        }),
                }
            });
            match (left.next(), left.next()) {
                (None, _) => force_unsat = true,
                (Some(&s), None) => force_subs.push(s),
                _ => {}
            }
        }
        self.union_work += work;
        (force_unsat, force_subs)
    }

    /// Push `(c, d)` onto the subsumer worklist if not yet asserted.
    fn enqueue_subsumer(&mut self, c: ClassId, d: ClassId) {
        // With the dedup flag the queued-bit in `push_subsumer` already covers the
        // pairs popped so far; without it, `contains` filters them here.
        if !self.enqueue_dedup && self.subsumers.contains(c, d) {
            return;
        }
        self.push_subsumer(c, d);
    }

    /// [`Self::enqueue_subsumer`] for a rule that the contexts of `RUSTDL_SAT_INVERSE` do not
    /// have. Every rule must use this, or set `beyond_contexts` itself, unless they have it.
    fn enqueue_beyond(&mut self, c: ClassId, d: ClassId) {
        self.beyond_contexts |= !self.subsumers.contains(c, d);
        self.enqueue_subsumer(c, d);
    }

    /// Cluster-B path (b) core: seed `sub ⊑ ForallKey(role, S)` for every
    /// `∀role.OneOf(S)` target with `ind ∈ S`. The caller has established the
    /// gate (`role` functional, or `sub ⊑ ≤1 role`) under which `∃role.{ind}`
    /// forces the unique `role`-filler to be `ind ∈ S`.
    fn enqueue_forall_targets(&mut self, sub: ClassId, role: RoleId, ind: IndividualId) {
        if let Some(keys) = self.rules.forall_key_targets.get(&(role, ind)) {
            for key in keys.clone() {
                self.enqueue_beyond(sub, key);
            }
        }
    }

    /// Push a class onto the unsat worklist if not yet flagged.
    fn enqueue_unsat(&mut self, c: ClassId) {
        let ci = c.index() as usize;
        if !self.subsumers.unsatisfiable.contains(ci) {
            self.todo_unsat.push_back(c);
        }
    }

    /// Insert a new existential fact and enqueue it for processing.
    /// Returns the index assigned to the fact, or `None` if it was
    /// already known.
    ///
    /// Phase 2d: after the new fact is inserted, propagate it to every
    /// subclass of `fact.sub` by recursively calling `push_fact` for
    /// `(subclass, fact.role, fact.target)`. Sound by the standard
    /// subsumer-driven existential propagation argument: if
    /// `subclass ⊑ fact.sub` and `(fact.sub, role, target)` is a sound
    /// existential commitment, then every `subclass`-instance is a
    /// `fact.sub`-instance with the same role witness, so
    /// `(subclass, role, target)` holds.
    ///
    /// Termination: bounded by the `facts` dedup over the finite
    /// `(sub, role, target)` triple space. The recursion at each
    /// subclass either short-circuits (triple already seen) or inserts
    /// a fresh triple; total fresh insertions ≤ number of distinct
    /// triples in the closure.
    ///
    /// See `docs/phase2d-design.md`.
    fn push_fact(&mut self, fact: ExistentialFact) -> bool {
        // `parent_fact` carries the fact we are inheriting FROM when this is a
        // Phase-2d recursive inheritance call.  `None` for top-level inserts.
        let pair = self.facts.pair_id(fact.role, fact.target);
        self.push_fact_impl(fact.sub, pair, None)
    }

    /// Internal implementation for `push_fact` that accepts an optional
    /// parent fact for Phase-2d proof recording.  When `parent_fact` is
    /// `Some(p)` the new fact was inherited from `p` via a `Sub(c, p.sub)`
    /// edge and we record a `FactInheritance` step.  All other callers pass
    /// `None` (the top-level insert).
    fn push_fact_impl(
        &mut self,
        sub: ClassId,
        pair: PairId,
        parent_fact: Option<&DerivedFact>,
    ) -> bool {
        self.work += 1;
        if !self.facts.insert(sub, pair) {
            return false;
        }
        let (role, target) = self.facts.pair(pair);
        // Record the Phase-2d FactInheritance step when we have a parent fact.
        if self.record_proofs
            && let Some(pf) = parent_fact
        {
            // Sub(fact.sub, parent.sub) + Exist(parent) ⟹ Exist(fact.sub, role, target)
            let df = DerivedFact::Exist(sub, role, target);
            let sub_edge = match pf {
                DerivedFact::Exist(parent_sub, _, _) => DerivedFact::Sub(sub, *parent_sub),
                _ => DerivedFact::Sub(sub, sub), // fallback (should not occur)
            };
            let inf = Inference {
                rule: ElRule::FactInheritance,
                premise_facts: vec![sub_edge, pf.clone()],
                axiom_refs: vec![],
            };
            if let Some(t) = self.proof_trace.as_mut() {
                t.record(df, inf);
            }
        }
        // Phase 2d: propagate the fact to every subclass of fact.sub. subs_of_class
        // returns an owned Vec, so no borrow conflict with the recursive
        // push_fact_impl mutable borrow.
        //
        // NOTE: gating this on `has_functional_roles` is UNSOUND — although Phase 2d
        // was introduced to feed the functional witness-merge, the copied facts are
        // also consumed by the general conjunction/∃ rules on subclasses, so skipping
        // it drops real EL subsumptions on non-functional TBoxes (e.g. ORE
        // ore_ont_11522: 522 vs whelk's 1490). go-basic's byte-identical result was a
        // false reassurance (its structure happens not to need the copies). Do not gate.
        let subs = self.subs_of_class(sub);
        let parent_df = DerivedFact::Exist(sub, role, target);
        for c in subs {
            if c == sub {
                continue;
            }
            // Pass parent_df so the recursive call records FactInheritance.
            if self.push_fact_impl(c, pair, Some(&parent_df)) {
                self.phase2d_facts_inherited += 1;
            }
        }
        true
    }

    /// The pairs of `pairs` that `sub` has no fact for, in order.  Counts the others as
    /// attempts for the work clock; the caller pushes the returned ones.
    ///
    /// Pushing `(sub, p)` adds facts for the same pair `p` only, so a list of distinct
    /// pairs stays right while it is being pushed.
    fn missing_pairs(&mut self, sub: ClassId, pairs: &[PairId]) -> Vec<PairId> {
        let missing: Vec<PairId> = pairs
            .iter()
            .copied()
            .filter(|&p| !self.facts.has(sub, p))
            .collect();
        self.work += (pairs.len() - missing.len()) as u64;
        missing
    }

    /// Fire all rules triggered by a freshly-derived `(C, D)` edge.
    #[allow(clippy::too_many_lines)]
    fn process_subsumer(&mut self, c: ClassId, d: ClassId) {
        // The pair is recorded here, at pop, with or without
        // `RUSTDL_SAT_ENQUEUE_DEDUP`; a duplicate pop is a no-op.
        if !self.record_subsumer(c, d) {
            return;
        }
        // Cluster-B path (b), ≤1-driven symmetric direction: if D is a
        // `MaxKey(1, R)` marker (C now known `⊑ ≤1 R`), every existing
        // `∃R.{a}` fact of C forces the unique R-filler to `a` — seed
        // `C ⊑ ForallKey(R,S)` for targets with `a ∈ S`. The fact-first order
        // is handled in `process_fact`; this covers subsumer-first.
        if let Some(&role) = self.rules.max1_role_by_key.get(&d) {
            let facts: Vec<ExistentialFact> = self.facts.of_sub(c).collect();
            for f in facts {
                if f.role == role
                    && let Some(&ind) = self.rules.nominal_to_ind.get(&f.target)
                {
                    self.enqueue_forall_targets(c, role, ind);
                }
            }
        }
        // `RUSTDL_SAT_FORALL_KEYS`: `C ⊑ D` gives `∀R.C ⊑ ∀R.D` for every role `R` with
        // both keys. Skipped while recording proofs (no inference is recorded for it).
        if !self.record_proofs
            && let Some(keyed) = self.rules.forall_keys_by_filler.get(&c)
        {
            let ups: Vec<(ClassId, ClassId)> = keyed
                .iter()
                .filter_map(|&(r, kc)| self.rules.forall_key_of.get(&(r, d)).map(|&kd| (kc, kd)))
                .filter(|&(kc, kd)| kc != kd)
                .collect();
            for (kc, kd) in ups {
                self.enqueue_beyond(kc, kd);
            }
        }
        // #297: a filler `c` newly under a `MinKey` body or a class with known-distinct
        // partners can complete a `≥n` count for the subjects of its facts.
        if !self.rules.min_keys_by_role.is_empty() {
            let distinct = self.in_distinct_pair.contains(&d);
            if distinct && c != d {
                self.distinct_above.entry(c).or_default().push(d);
                self.group_of.remove(&c);
            }
            if distinct || self.rules.min_keys_by_body.contains_key(&d) {
                // Without a new partner only the counts for `d` can change.
                let body = (!distinct).then_some(d);
                for (sub, role) in self.facts.with_target(c).to_vec() {
                    self.fire_distinct_min(sub, role, c, body);
                }
            }
        }
        // A new key of `c` makes its filler count for more, unless `c` has one for as many.
        if let Some(&(n, role, filler)) = self.rules.min_key_role.get(&d) {
            let most = self.most_told.entry((c, role, filler)).or_insert(0);
            if n > *most {
                *most = n;
                let any = self.most_told_any.entry(c).or_insert(n);
                *any = n.max(*any);
                self.fire_distinct_min(c, role, filler, None);
            }
        }
        // #296: a nominal `c` newly in `E` sends `∃S⁻.E` along its nominal edges.
        if self.rules.inv_exists_by_body.contains_key(&d)
            && self.rules.nominal_to_ind.contains_key(&c)
        {
            let facts: Vec<ExistentialFact> = self.facts.of_sub(c).collect();
            for fact in facts {
                self.fire_nominal_inverse_exists(fact);
            }
        }
        // `MinKey` monotonicity: `C ⊑ D` and `n ≥ m` give `≥n R.C ⊑ ≥m R.D`. Skipped while
        // recording proofs (no inference is recorded for it).
        if !self.record_proofs
            && let Some(keyed) = self.rules.min_keys_by_body.get(&c)
        {
            let mut ups: Vec<(ClassId, ClassId)> = Vec::new();
            for &(n, r, kc) in keyed {
                if let Some(targets) = self.rules.min_keys_by_role_body.get(&(r, d)) {
                    for &(m, kd) in targets {
                        if n >= m && kc != kd {
                            ups.push((kc, kd));
                        }
                    }
                }
            }
            for (kc, kd) in ups {
                self.enqueue_beyond(kc, kd);
            }
        }
        // Transitivity (forward): anything D ⊑ is also a subsumer
        // of C.
        // #688 `RUSTDL_SAT_TRANS_DIFF`: only the supers of D that C lacks; the
        // same elements in the same order as the filtered scan.
        // With dedup, also skip supers already queued for C: main would push a
        // duplicate that pops as a no-op.
        let supers_of_d: Vec<ClassId> = if self.trans_diff {
            let (ci, di) = (c.index() as usize, d.index() as usize);
            // Not while recording proofs: a queued pair whose first push came
            // from a seed that records no step must still get its transitivity
            // step here, as in the flag-off run.
            let rows = match self.queued.as_ref().filter(|_| !self.record_proofs) {
                // The queued pairs include the recorded ones.
                Some(q) => row_minus_all(&self.subsumers.subsumers, di, &[(&q.fwd, ci)]),
                None => self.subsumers.subsumers.row_minus(di, ci),
            };
            rows.into_iter().map(ClassId::new).collect()
        } else {
            self.supers_of_class(d)
        };
        self.trans_candidates += supers_of_d.len() as u64;
        for e in supers_of_d {
            // Proof: Sub(C,D) + Sub(D,E) ⟹ Sub(C,E)
            if self.record_proofs && !self.subsumers.contains(c, e) {
                let inf = Inference {
                    rule: ElRule::SubsumerTransitivityFwd,
                    premise_facts: vec![DerivedFact::Sub(c, d), DerivedFact::Sub(d, e)],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Sub(c, e), inf);
                }
            }
            self.enqueue_subsumer(c, e);
        }
        // Transitivity (backward): anything that had C as a
        // subsumer now also has D as a subsumer.
        // #688: only the subs of C that are not yet under D (the transpose).
        let subs_of_c: Vec<ClassId> = if self.trans_diff {
            let (ci, di) = (c.index() as usize, d.index() as usize);
            // Not while recording proofs: a queued pair whose first push came
            // from a seed that records no step must still get its transitivity
            // step here, as in the flag-off run.
            let rows = match self.queued.as_ref().filter(|_| !self.record_proofs) {
                Some(q) => row_minus_all(&self.subsumed_by, ci, &[(&q.bwd, di)]),
                None => self.subsumed_by.row_minus(ci, di),
            };
            rows.into_iter().map(ClassId::new).collect()
        } else {
            self.subs_of_class(c)
        };
        self.trans_candidates += subs_of_c.len() as u64;
        for x in subs_of_c {
            // Proof: Sub(X,C) + Sub(C,D) ⟹ Sub(X,D)
            if self.record_proofs && !self.subsumers.contains(x, d) {
                let inf = Inference {
                    rule: ElRule::SubsumerTransitivityBwd,
                    premise_facts: vec![DerivedFact::Sub(x, c), DerivedFact::Sub(c, d)],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Sub(x, d), inf);
                }
            }
            self.enqueue_subsumer(x, d);
        }
        // Unsat propagation: if D is unsat, C is unsat too.
        if self.subsumers.is_unsatisfiable(d) {
            // Proof: Sub(C,D) + Unsat(D) ⟹ Unsat(C)
            if self.record_proofs {
                let ci = c.index() as usize;
                if !self.subsumers.unsatisfiable.contains(ci) {
                    let inf = Inference {
                        rule: ElRule::UnsatSubsumer,
                        premise_facts: vec![DerivedFact::Sub(c, d), DerivedFact::Unsat(d)],
                        axiom_refs: vec![],
                    };
                    if let Some(t) = self.proof_trace.as_mut() {
                        t.record(DerivedFact::Unsat(c), inf);
                    }
                }
            }
            self.enqueue_unsat(c);
        }
        // Conjunctive triggers: every trigger with D in its body
        // list may now fire on C if C has all the other bodies too.
        {
            let complete =
                self.conjunctive_by_body
                    .complete(d, c, &self.subsumers.subsumers, |t| {
                        &self.rules.conjunctive_triggers[t].bodies
                    });
            for tidx in complete {
                let trigger = &self.rules.conjunctive_triggers[tidx];
                {
                    let head = trigger.head;
                    // Proof: Sub(C,Bi) for each body ⟹ Sub(C,head)
                    if self.record_proofs && !self.subsumers.contains(c, head) {
                        let premises: Vec<DerivedFact> = trigger
                            .bodies
                            .iter()
                            .map(|&b| DerivedFact::Sub(c, b))
                            .collect();
                        let ax_ref = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.conjunctive_trigger_axiom.get(tidx).copied().flatten())
                            .map(AxiomRef);
                        let inf = Inference {
                            rule: ElRule::ConjunctiveTrigger,
                            premise_facts: premises,
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Sub(c, head), inf);
                        }
                    }
                    self.enqueue_subsumer(c, head);
                }
            }
        }
        // Conjunctive unsat (`And(b₁…bₙ) ⊑ ⊥`): every rule with D in its body
        // list may now fire on C if C has all the other bodies too.
        {
            let complete =
                self.conjunctive_unsat_by_body
                    .complete(d, c, &self.subsumers.subsumers, |u| {
                        &self.rules.conjunctive_unsat[u].bodies
                    });
            // `enqueue_unsat` is idempotent: the first rule is enough.
            if let Some(&ridx) = complete.first() {
                if self.record_proofs && !self.subsumers.unsatisfiable.contains(c.index() as usize)
                {
                    let premises: Vec<DerivedFact> = self.rules.conjunctive_unsat[ridx]
                        .bodies
                        .iter()
                        .map(|&b| DerivedFact::Sub(c, b))
                        .collect();
                    let ax_ref = self
                        .proof_trace
                        .as_ref()
                        .and_then(|t| t.conjunctive_unsat_axiom.get(ridx).copied().flatten())
                        .map(AxiomRef);
                    let inf = Inference {
                        rule: ElRule::ConjunctiveUnsat,
                        premise_facts: premises,
                        axiom_refs: ax_ref.into_iter().collect(),
                    };
                    if let Some(t) = self.proof_trace.as_mut() {
                        t.record(DerivedFact::Unsat(c), inf);
                    }
                }
                self.enqueue_unsat(c);
            }
        }
        // Disjointness: if any class disjoint from D is already a
        // subsumer of C, C is unsat.
        if let Some(others) = Some(self.disjoints_by_class[d.index() as usize].clone()) {
            for &other in &others {
                if self.subsumers.contains(c, other) {
                    // Proof: Sub(C,D) + Sub(C,other) + Disjoint(D,other) ⟹ Unsat(C)
                    if self.record_proofs {
                        let ci = c.index() as usize;
                        if !self.subsumers.unsatisfiable.contains(ci) {
                            // Find axiom ref for the disjoint pair (use the first one).
                            let ax_ref = self.proof_trace.as_ref().and_then(|t| {
                                t.disjoint_pair_axiom.iter().find_map(|ax| ax.map(AxiomRef))
                            });
                            let inf = Inference {
                                rule: ElRule::DisjointnessClash,
                                premise_facts: vec![
                                    DerivedFact::Sub(c, d),
                                    DerivedFact::Sub(c, other),
                                ],
                                axiom_refs: ax_ref.into_iter().collect(),
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Unsat(c), inf);
                            }
                        }
                    }
                    self.enqueue_unsat(c);
                    break; // one disjoint clash is enough
                }
            }
        }
        // SP-B1: derived-closure forced-disjunct. A disjunct of a disjunction of `c` (declared
        // on `c` or on any subsumer of `c`) is excluded iff some subsumer of `c` is disjoint
        // from it; one survivor ⟹ force it, none ⟹ `c` unsat. Uses the DERIVED subsumer
        // closure (vs SP-A's told-only) and fires inside the fixpoint, so forcing one disjunct
        // can force the next. Every subsumer comes by here once, the reflexive one too, so it
        // is enough to look at the disjunctions that `d` brings or changes.
        if !self.disjunctions.all.is_empty() {
            let (force_unsat, force_subs) = self.forced_disjuncts(c, d);
            if force_unsat {
                self.beyond_contexts |=
                    !self.contexts_have_unions && !self.subsumers.is_unsatisfiable(c);
                self.enqueue_unsat(c);
            }
            for s in force_subs {
                if self.contexts_have_unions {
                    self.enqueue_subsumer(c, s);
                } else {
                    self.enqueue_beyond(c, s);
                }
            }
        }
        // `C` may be the last case `Sᵢ = S ⊓ Dᵢ` of a union to come under `D`.
        if !self.record_proofs
            && let Some(unions) = self.b2_synth_to_disj.get(&c)
        {
            for u in unions.clone() {
                self.join_cases(u, d);
            }
        }
        // Existential trigger firing — target side: for facts whose
        // target is C, a new subsumer D may match a trigger body.
        if !self.existential_triggers_by_body[d.index() as usize].is_empty() {
            let trigger_idxs = self.existential_triggers_by_body[d.index() as usize].clone();
            for (sub, role) in self.facts.with_target(c).to_vec() {
                let fact = ExistentialFact {
                    sub,
                    role,
                    target: c,
                };
                for tidx in &trigger_idxs {
                    let trigger = self.rules.existential_triggers[*tidx];
                    if !self.is_sub_role(fact.role, trigger.role) {
                        continue;
                    }
                    // Every Y with fact.sub ∈ subsumers(Y) gains
                    // trigger.head — walk subsumed_by.
                    let head = trigger.head;
                    // #688 `RUSTDL_SAT_ET_LOCAL`: no fan-out to the subclasses of
                    // `fact.sub`; they get the head by transitivity.
                    let candidates = if self.et_subclass_fan_out() {
                        self.subs_of_class(fact.sub)
                    } else {
                        Vec::new()
                    };
                    for y in candidates {
                        if self.record_proofs && !self.subsumers.contains(y, head) {
                            let ax_refs = self
                                .proof_trace
                                .as_ref()
                                .map(|t| t.trigger_axiom_refs(*tidx, fact.role, trigger.role))
                                .unwrap_or_default();
                            let inf = Inference {
                                rule: ElRule::ExistentialTriggerTarget,
                                premise_facts: vec![
                                    DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                    DerivedFact::Sub(fact.target, d),
                                    DerivedFact::Sub(y, fact.sub),
                                ],
                                axiom_refs: ax_refs,
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Sub(y, head), inf);
                            }
                        }
                        self.enqueue_subsumer(y, head);
                    }
                    if self.record_proofs && !self.subsumers.contains(fact.sub, head) {
                        let ax_refs = self
                            .proof_trace
                            .as_ref()
                            .map(|t| t.trigger_axiom_refs(*tidx, fact.role, trigger.role))
                            .unwrap_or_default();
                        let inf = Inference {
                            rule: ElRule::ExistentialTriggerTarget,
                            premise_facts: vec![
                                DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                DerivedFact::Sub(fact.target, d),
                            ],
                            axiom_refs: ax_refs,
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Sub(fact.sub, head), inf);
                        }
                    }
                    // fact.sub itself always has fact.sub ∈ subsumers(sub).
                    self.enqueue_subsumer(fact.sub, head);
                }
            }
        }
        // Existential trigger firing — sub side: when C newly has
        // subsumer D, and D itself has an existential fact, then
        // C inherits that fact's trigger effect for every trigger
        // whose body is already in subsumers(fact.target).
        //
        // What is left without the fan-out (the domain rule) depends on the fact's
        // role only, so one fact per role is enough.
        let facts_of_d: Vec<ExistentialFact> = if self.et_subclass_fan_out() {
            self.facts.of_sub(d).collect()
        } else {
            self.facts
                .first_per_role(d)
                .into_iter()
                .filter(|f| !effects_of(&self.role_effects, f.role).is_empty())
                .collect()
        };
        {
            for fact in facts_of_d {
                // #688 `RUSTDL_SAT_ET_LOCAL`: ET-sub is the fan-out onto `c ⊑ d`;
                // `d`'s own facts fire ET-fact / ET-target for `d`, and `c` gets
                // the head by transitivity (see `et_local_enabled`).  The domain
                // rule below still runs.
                let target_subsumers = if self.et_subclass_fan_out() {
                    self.supers_of_class(fact.target)
                } else {
                    Vec::new()
                };
                for sub in target_subsumers {
                    if let Some(trigger_idxs) =
                        Some(self.existential_triggers_by_body[sub.index() as usize].clone())
                    {
                        for tidx in trigger_idxs {
                            let trigger = self.rules.existential_triggers[tidx];
                            if !self.is_sub_role(fact.role, trigger.role) {
                                continue;
                            }
                            let head = trigger.head;
                            if self.record_proofs && !self.subsumers.contains(c, head) {
                                let ax_refs = self
                                    .proof_trace
                                    .as_ref()
                                    .map(|t| t.trigger_axiom_refs(tidx, fact.role, trigger.role))
                                    .unwrap_or_default();
                                let inf = Inference {
                                    rule: ElRule::ExistentialTriggerSub,
                                    premise_facts: vec![
                                        DerivedFact::Sub(c, d),
                                        DerivedFact::Exist(d, fact.role, fact.target),
                                        DerivedFact::Sub(fact.target, sub),
                                    ],
                                    axiom_refs: ax_refs,
                                };
                                if let Some(t) = self.proof_trace.as_mut() {
                                    t.record(DerivedFact::Sub(c, head), inf);
                                }
                            }
                            self.enqueue_subsumer(c, trigger.head);
                        }
                    }
                }
                // Domain axiom: if there's a domain for any super
                // of fact.role, C now gets that domain.
                // Snapshot the super-role slice to release the immutable borrow
                // on `self.role_super` before the `enqueue_subsumer` mutable call.
                let fact_role_supers_snap: Vec<RoleId> =
                    effects_of(&self.role_effects, fact.role).to_vec();
                for super_role in &fact_role_supers_snap {
                    let doms: Vec<ClassId> = self
                        .rules
                        .role_domains
                        .get(super_role)
                        .cloned()
                        .unwrap_or_default();
                    for dom in doms {
                        if self.record_proofs && !self.subsumers.contains(c, dom) {
                            let ax_ref = self.proof_trace.as_ref().and_then(|t| {
                                t.domain_axiom_refs
                                    .iter()
                                    .find(|(r, d_, _)| r == super_role && *d_ == dom)
                                    .map(|(_, _, idx)| AxiomRef(*idx))
                            });
                            let inf = Inference {
                                rule: self.domain_step_rule(dom, ElRule::DomainSub),
                                premise_facts: vec![
                                    DerivedFact::Sub(c, d),
                                    DerivedFact::Exist(d, fact.role, fact.target),
                                ],
                                axiom_refs: ax_ref.into_iter().collect(),
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Sub(c, dom), inf);
                            }
                        }
                        self.enqueue_subsumer(c, dom);
                    }
                }
            }
        }
        // Phase 2d: materialize D's existential facts on C in
        // facts.of_sub(c). When C newly has D as subsumer, every
        // existential fact on D represents a witness that C-instances
        // also have (model-theoretically: C ⊑ D ⇒ every C-instance is a
        // D-instance with the same role witness). Sound by the standard
        // ELK existential-propagation argument; the existing sub-side
        // trigger-firing above (lines 525-557) already exploits this
        // semantically — Phase 2d materializes the fact explicitly so
        // fact-time rules (Phase 2a witness-merge, future Phase 2c-redux,
        // chain rule) can see it on `facts.of_sub(c)`.
        //
        // See docs/phase2d-design.md for soundness + termination.
        let of_d = self.facts.pairs_of(d).to_vec();
        for pair in self.missing_pairs(c, &of_d) {
            // Proof for fact inheritance: Sub(C,D) + Exist(D,r,T) ⟹ Exist(C,r,T)
            if self.record_proofs {
                let (role, target) = self.facts.pair(pair);
                let inf = Inference {
                    rule: ElRule::FactInheritance,
                    premise_facts: vec![
                        DerivedFact::Sub(c, d),
                        DerivedFact::Exist(d, role, target),
                    ],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Exist(c, role, target), inf);
                }
            }
            if self.push_fact_impl(c, pair, None) {
                self.phase2d_facts_inherited += 1;
            }
        }
        // Chain rule — `c` is fact1.target side: when a new subsumer
        // `d` lands on `c`, for every fact1 = (A, r1', c) with the
        // chain's r1 in r1's super-roles, and every fact2 = (d, r2',
        // T) whose sub is the new subsumer `d`, derive (A, sup, T)
        // when the chain matches.
        if !self.chains_local
            && !self.rules.chain_axioms.is_empty()
            && !self.facts.with_target(c).is_empty()
            && !self.facts.pairs_of(d).is_empty()
        {
            self.fire_chains_across(c, d);
        }
    }

    /// The chain rule for a new `c ⊑ d`: heads `(A, r1', c)` with tails `(d, r2', T)`.
    ///
    /// Every matching head meets every matching tail, and nearly all of the products are
    /// known facts.  So the tails are turned into pairs once per chain, each head's `sub`
    /// tests them against its own set, and a `sub` that comes back under another role is
    /// skipped: its first turn left nothing to add.
    fn fire_chains_across(&mut self, c: ClassId, d: ClassId) {
        let heads = self.facts.with_target(c).to_vec();
        let tails = self.facts.pairs_of(d).to_vec();
        let mut head_roles: Vec<RoleId> = heads.iter().map(|&(_, r)| r).collect();
        head_roles.sort_unstable_by_key(|r| r.index());
        head_roles.dedup();
        let tail_roles: Vec<RoleId> = self
            .facts
            .first_per_role(d)
            .into_iter()
            .map(|f| f.role)
            .collect();
        // Distinct derived pairs, and for each the tail it came from first (for proofs).
        let mut derived: Vec<PairId> = Vec::new();
        let mut from_tail: Vec<PairId> = Vec::new();
        for chain_idx in 0..self.rules.chain_axioms.len() {
            let (r1, r2, sup) = self.rules.chain_axioms[chain_idx];
            if !tail_roles.iter().any(|&r| self.is_sub_role(r, r2))
                || !head_roles.iter().any(|&r| self.is_sub_role(r, r1))
            {
                continue;
            }
            derived.clear();
            from_tail.clear();
            let mut matching_tails = 0u64;
            let mut seen_pairs: hashbrown::HashSet<PairId> = hashbrown::HashSet::new();
            // Two tails can only give the same pair if they differ in the role alone.
            let several_roles = tail_roles.len() > 1;
            for &tail in &tails {
                if !self.is_sub_role(self.facts.pair(tail).0, r2) {
                    continue;
                }
                matching_tails += 1;
                let pair = self.chain_lift.get(&mut self.facts, sup, tail);
                if !several_roles || seen_pairs.insert(pair) {
                    derived.push(pair);
                    from_tail.push(tail);
                }
            }
            let mut seen_subs: hashbrown::HashSet<ClassId> = hashbrown::HashSet::new();
            for &(sub, role) in &heads {
                if !self.is_sub_role(role, r1) {
                    continue;
                }
                // The work clock counts every product; a push counts itself.
                self.work += matching_tails;
                if head_roles.len() > 1 && !seen_subs.insert(sub) {
                    continue;
                }
                let missing: Vec<usize> = (0..derived.len())
                    .filter(|&i| !self.facts.has(sub, derived[i]))
                    .collect();
                self.work -= missing.len() as u64;
                for i in missing {
                    // Proof: Exist(A,r1,C) + Sub(C,D) + Exist(D,r2,T) ⟹ Exist(A,sup,T)
                    if self.record_proofs {
                        let (tail_role, target) = self.facts.pair(from_tail[i]);
                        let ax_ref = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.chain_axiom_axiom.get(chain_idx).copied().flatten())
                            .map(AxiomRef);
                        let inf = Inference {
                            rule: ElRule::RoleChainSubsumer,
                            premise_facts: vec![
                                DerivedFact::Exist(sub, role, c),
                                DerivedFact::Sub(c, d),
                                DerivedFact::Exist(d, tail_role, target),
                            ],
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Exist(sub, sup, target), inf);
                        }
                    }
                    self.push_fact_impl(sub, derived[i], None);
                }
            }
        }
    }

    /// Fire all rules triggered by a freshly-added existential fact.
    #[allow(clippy::too_many_lines)]
    /// #180 functional merge across an inverse edge. `fact` is either half of
    /// the pattern `X ⊑ ∃R.T`, `T ⊑ ∃S.B` with `S ∈ inverse_func_partners[R]`:
    /// the `T`-witness `t` has `x` (via `R⁻`) and its `S`-successor `b ∈ B` as
    /// successors on one functional role, so `x = b` and `X ⊑ B`. Facts are
    /// inherited down `⊑` (Phase 2d), so pairing exact `sub`/`target` matches
    /// from both sides reaches the fixpoint. Only user-class heads are
    /// concluded.
    fn fire_inverse_func_merge(&mut self, fact: ExistentialFact) {
        let mut out: Vec<(ExistentialFact, ExistentialFact)> = Vec::new();
        if let Some(partners) = self.rules.inverse_func_partners.get(&fact.role) {
            for g in self.facts.of_sub(fact.target) {
                if partners
                    .binary_search_by_key(&g.role.index(), |r| r.index())
                    .is_ok()
                {
                    out.push((fact, g));
                }
            }
        }
        if let Some(partners) = self.rules.inverse_func_partners_rev.get(&fact.role) {
            for &(sub, role) in self.facts.with_target(fact.sub) {
                let h = ExistentialFact {
                    sub,
                    role,
                    target: fact.sub,
                };
                if partners
                    .binary_search_by_key(&h.role.index(), |r| r.index())
                    .is_ok()
                {
                    out.push((h, fact));
                }
            }
        }
        for (up, down) in out {
            if (down.target.index() as usize) >= self.rules.num_user_classes {
                continue;
            }
            if self.record_proofs && !self.subsumers.contains(up.sub, down.target) {
                let inf = Inference {
                    rule: ElRule::InverseFunctionalMerge,
                    premise_facts: vec![
                        DerivedFact::Exist(up.sub, up.role, up.target),
                        DerivedFact::Exist(down.sub, down.role, down.target),
                    ],
                    axiom_refs: vec![],
                };
                if let Some(t) = self.proof_trace.as_mut() {
                    t.record(DerivedFact::Sub(up.sub, down.target), inf);
                }
            }
            self.enqueue_beyond(up.sub, down.target);
        }
    }

    /// #297 ([`sat_distinct_min_enabled`]): `x ⊑ ≥m₁ r₁.T₁ ⊓ … ⊓ ≥mₖ rₖ.Tₖ` with every
    /// `rᵢ ⊑ R`, every `Tᵢ ⊑ B` and the `Tᵢ` pairwise provably distinct gives `x ⊑ ≥n R.B`,
    /// i.e. `x ⊑ MinKey(n, R, B)`, for `n = m₁ + … + mₖ`. Skipped while recording proofs (no
    /// inference is recorded).
    ///
    /// `mᵢ` is 1 for an edge `x ⊑ ∃r.Tᵢ`, and `m` if `x` has the key of `≥m r.Tᵢ`. Take any
    /// instance of `x`. By that edge or key it has a set `Sᵢ` of `mᵢ` successors, in `Tᵢ`, by
    /// `rᵢ` and so by `R`. Distinct fillers have no common instance, so `Sᵢ` and `Sⱼ` have
    /// none, and their union has `n` elements. All that could count a successor twice comes
    /// down to this:
    /// - Two edges or keys with the same filler may have the same successors. A filler counts
    ///   once, for the largest `m`, not for the sum.
    /// - So may a filler and a class below it, or two that merely might share an instance: two
    ///   fillers count together only if they are proven distinct.
    /// - The same successor by two sub-roles of `R` is again one filler, or two that are not
    ///   distinct.
    /// - A nominal has one instance. `≥2 r.{a}` then has none, and all is true of it; the `m`
    ///   comes from that key, never from the filler. Two nominals are distinct only by
    ///   `DifferentIndividuals` or by disjoint classes.
    ///
    /// It runs when something about the filler `t` is new: the edge of `x` to it by `role`, a
    /// class above it, or how much it counts for. So only a set with `t` in it can be new, and
    /// the others are looked for among the fillers that are distinct from `t`. If `body` is
    /// given, `t` is new under that class only.
    ///
    /// The search has bounds, so it can miss a count, never invent one. `count_cut` says when
    /// it stopped at one.
    fn fire_distinct_min(&mut self, x: ClassId, role: RoleId, t: ClassId, body: Option<ClassId>) {
        /// Steps in all. On full Uberon the rule takes 1 % of that.
        const WORK_MAX: u64 = 500_000_000;
        if self.record_proofs {
            return;
        }
        let mut found: Vec<ClassId> = Vec::new();
        let mut cut = false;
        for s in supers_of(&self.role_super, role).to_vec() {
            let Some(keys) = self.rules.min_keys_by_role.get(&s) else {
                continue;
            };
            self.count_work += keys.len() as u64;
            let mut open: Vec<(u32, Option<ClassId>, ClassId)> = keys
                .iter()
                .copied()
                .filter(|&(_, b, key)| {
                    (body.is_none() || b == body)
                        && self.is_under(t, b)
                        && !self.subsumers.contains(x, key)
                })
                .collect();
            if open.is_empty() {
                continue;
            }
            let own = self.told_successors(x, s, t);
            // Not even if all edges of `x` went to distinct fillers of the largest count.
            let most = self.most_told_any.get(&x).copied().unwrap_or(1);
            let most = u64::from(most) * (self.facts.pairs_of(x).len() as u64 + 1);
            open.retain(|&(n, _, key)| {
                if own >= n {
                    found.push(key);
                }
                own < n && u64::from(n) <= most
            });
            if open.is_empty() || self.distinct_classes_of(t).next().is_none() {
                continue;
            }
            if self.count_work > WORK_MAX {
                cut = true;
                break;
            }
            let mut work = 0;
            let others = self.fillers_distinct_from((x, s, t), &open, &mut work);
            for (n, b, key) in open {
                work += others.len() as u64;
                // Of a group only one can be in the set: the one that counts for most.
                let mut fillers: Vec<(ClassId, u32)> = Vec::new();
                let mut place: hashbrown::HashMap<usize, usize> = hashbrown::HashMap::new();
                for &(u, m, group) in &others {
                    if !self.is_under(u, b) {
                        continue;
                    }
                    let at = *place.entry(group).or_insert(fillers.len());
                    if at == fillers.len() {
                        fillers.push((u, m));
                    } else if m > fillers[at].1 {
                        fillers[at] = (u, m);
                    }
                }
                let distinct = |u, v| self.provably_distinct(u, v, &mut work);
                match (DistinctFillers { fillers }).reaches(n - own, distinct) {
                    Reach::Yes => found.push(key),
                    Reach::No => {}
                    Reach::Cut => cut = true,
                }
            }
            self.count_work += work;
        }
        if cut && !self.count_cut {
            self.count_cut = true;
            count(&COUNT_CUTS, true);
        }
        for key in found {
            self.enqueue_beyond(x, key);
        }
    }

    /// The most successors in `t` by a role below `s` that a key of `x` gives it, or the one of
    /// its edge. The key's own `∃` marker brings the edge for its filler.
    fn told_successors(&self, x: ClassId, s: RoleId, t: ClassId) -> u32 {
        let roles = self.rules.min_key_roles_of.get(&t).into_iter().flatten();
        roles
            .filter(|&&r| self.is_sub_role(r, s))
            .filter_map(|&r| self.most_told.get(&(x, r, t)).copied())
            .max()
            .unwrap_or(1)
    }

    /// The fillers of the edges of `x` by roles below `s` that are distinct from `t` and count
    /// for one of `keys`, each once, with their [`Self::told_successors`] and a group: no two
    /// fillers of a group are distinct. They have the same [`Self::distinct_classes_of`].  If two
    /// of those are distinct, the filler is empty and distinct from itself, and is a group alone:
    /// what counts must not depend on when that is found out ([`order_is_free`]).
    fn fillers_distinct_from(
        &mut self,
        (x, s, t): (ClassId, RoleId, ClassId),
        keys: &[(u32, Option<ClassId>, ClassId)],
        work: &mut u64,
    ) -> Vec<(ClassId, u32, usize)> {
        let mut seen: hashbrown::HashSet<ClassId> = hashbrown::HashSet::new();
        let mut out: Vec<(ClassId, u32, usize)> = Vec::new();
        for f in self.facts.of_sub(x) {
            *work += 1;
            let u = f.target;
            if self.is_sub_role(f.role, s)
                && u != t
                && keys.iter().any(|&(_, b, _)| self.is_under(u, b))
                && self.provably_distinct(t, u, work)
                && seen.insert(u)
            {
                out.push((u, self.told_successors(x, s, u), 0));
            }
        }
        for (u, _, group) in &mut out {
            *group = if let Some(&known) = self.group_of.get(u) {
                known
            } else {
                let mut classes: Vec<ClassId> = self.distinct_classes_of(*u).collect();
                classes.sort_unstable();
                if self.provably_distinct(*u, *u, work) {
                    // Not a set, so the key of no other group.
                    classes = vec![*u, *u];
                }
                let next = self.groups.len();
                let new = *self.groups.entry(classes).or_insert(next);
                self.group_of.insert(*u, new);
                new
            };
        }
        out
    }

    /// Whether `u` is under `body`, the filler of a key; `None` is any.
    fn is_under(&self, u: ClassId, body: Option<ClassId>) -> bool {
        body.is_none_or(|b| u == b || self.subsumers.contains(u, b))
    }

    /// `a` and the classes above it, if they are known distinct from some class.
    fn distinct_classes_of(&self, a: ClassId) -> impl Iterator<Item = ClassId> + Clone + '_ {
        let above = self.distinct_above.get(&a).into_iter().flatten().copied();
        let own = self.in_distinct_pair.contains(&a).then_some(a);
        own.into_iter().chain(above)
    }

    /// `a` and `b` cannot share an instance: a class of one is disjoint from (or a
    /// `DifferentIndividuals` partner of) a class of the other.
    fn provably_distinct(&self, a: ClassId, b: ClassId, work: &mut u64) -> bool {
        let of_b = self.distinct_classes_of(b);
        self.distinct_classes_of(a).any(|d1| {
            of_b.clone().any(|d2| {
                *work += 1;
                self.distinct_pairs.contains(&ordered(d1, d2))
            })
        })
    }

    /// #296: `N_c ⊑ ∃r.N_a` for nominals `c`, `a`, with `r ⊑ S` and `N_c ⊑ E`, gives
    /// `N_a ⊑ InvExKey(S, E)`: `c` exists, `c S a`, `c ∈ E`, so `a ∈ ∃S⁻.E`. Only for
    /// nominals on both ends: a class subject might be empty, and a class target has
    /// many instances. Skipped while recording proofs (no inference is recorded).
    fn fire_nominal_inverse_exists(&mut self, fact: ExistentialFact) {
        if self.record_proofs
            || !self.rules.nominal_to_ind.contains_key(&fact.sub)
            || !self.rules.nominal_to_ind.contains_key(&fact.target)
        {
            return;
        }
        let mut found: Vec<ClassId> = Vec::new();
        for &s in supers_of(&self.role_super, fact.role) {
            for &(e, key) in self.rules.inv_exists_by_role.get(&s).into_iter().flatten() {
                if e == fact.sub || self.subsumers.contains(fact.sub, e) {
                    found.push(key);
                }
            }
        }
        for key in found {
            self.enqueue_beyond(fact.target, key);
        }
    }

    fn process_fact(&mut self, fact: ExistentialFact) {
        if !self.rules.inv_exists_by_role.is_empty() {
            self.fire_nominal_inverse_exists(fact);
        }
        if !self.rules.min_keys_by_role.is_empty() {
            self.fire_distinct_min(fact.sub, fact.role, fact.target, None);
        }
        if !self.rules.inverse_func_partners.is_empty() {
            self.fire_inverse_func_merge(fact);
        }
        // Nominal/ABox transitive propagation: if `fact` is
        // `X ⊑ ∃R.{a}` (target is a NomKey) and `R` is transitive with
        // `a R⁺ b` in the ABox, derive `X ⊑ ∃R.{b}`. Sound: `X R a`,
        // `a R⁺ b`, `R` transitive ⟹ `X R b`. See `build_abox_nominal_reach`.
        if !self.rules.abox_nominal_reach.is_empty()
            && let Some(reach) = self.rules.abox_nominal_reach.get(&(fact.role, fact.target))
        {
            let derived: Vec<ClassId> = reach.clone();
            for b_key in derived {
                // Proof (R15, coarse): premise is the triggering Exist;
                // ABox path axioms are included when abox_path is available.
                if self.record_proofs && !self.facts.contains(fact.sub, fact.role, b_key) {
                    let ax_refs: Vec<AxiomRef> = self
                        .proof_trace
                        .as_ref()
                        .and_then(|t| t.abox_path.get(&(fact.role, fact.target, b_key)).cloned())
                        .unwrap_or_default();
                    let inf = Inference {
                        rule: ElRule::NominalTransitiveProp,
                        premise_facts: vec![DerivedFact::Exist(fact.sub, fact.role, fact.target)],
                        axiom_refs: ax_refs,
                    };
                    if let Some(t) = self.proof_trace.as_mut() {
                        t.record(DerivedFact::Exist(fact.sub, fact.role, b_key), inf);
                    }
                }
                self.beyond_contexts |= self.push_fact(ExistentialFact {
                    sub: fact.sub,
                    role: fact.role,
                    target: b_key,
                });
            }
        }
        // Cluster-B path (b): functional R + `∃R.{a}` (a ∈ S) ⟹
        // `C ⊑ ForallKey(R,S)`. The unique R-filler (functionality) is the
        // nominal `a`; if `a ∈ S` then `∀R.OneOf(S)` holds. Fire on the fact's
        // own role if functional, and on each functional super-role `R''`
        // (`R ⊑ R''` ⟹ `∃R''.{a}`, functional `R''` ⟹ unique filler `a`).
        // Sound; if `C` also had `∃R.{b}` with b ∉ S, functionality forces a=b →
        // `C` unsat → vacuously ⊑ everything.
        if !self.rules.forall_key_targets.is_empty()
            && let Some(&ind) = self.rules.nominal_to_ind.get(&fact.target)
        {
            // Functional roles among {R} ∪ functional super-roles.
            let mut froles: Vec<RoleId> = Vec::new();
            if self.rules.is_functional(fact.role) {
                froles.push(fact.role);
            }
            froles.extend_from_slice(self.rules.functional_supers_of(fact.role));
            for fr in froles {
                self.enqueue_forall_targets(fact.sub, fr, ind);
            }
            // ≤1-driven: if `C ⊑ ≤1 R` (the `MaxKey(1,R)` marker is a current
            // subsumer of C), the same "unique R-filler is `a`" reasoning applies
            // on R itself even when R is not globally functional. The symmetric
            // direction (subsumer arrives after the fact) is handled in
            // `process_subsumer`.
            if let Some(&mk) = self.rules.max1_key_by_role.get(&fact.role)
                && self.subsumers.contains(fact.sub, mk)
            {
                self.enqueue_forall_targets(fact.sub, fact.role, ind);
            }
        }
        // NOTE: range propagation deliberately omitted.
        //
        // `ObjectPropertyRange(R, C)` is sound for instance reasoning:
        // every actual R-successor is in C. But it does NOT entail that
        // the TYPE used as the existential's target is itself ⊑ C —
        // only the specific instances that *are* R-successors are.
        // From `A ⊑ ∃R.B` + `Range(R) = C`, deriving `B ⊑ C` is
        // unsound (a `B` that isn't anyone's R-successor escapes the
        // range obligation). The prior code emitted exactly that
        // derivation and was the source of the 38 SIO FPs (e.g.
        // `SIO_010085 ⊑ ∃SIO_000225.SIO_000395` + `Range(SIO_000225)
        // = SIO_000017` was producing the false `SIO_000395 ⊑
        // SIO_000017`). A sound range encoding would substitute the
        // existential body with a Tseitin synthetic `B ⊓ C` —
        // future work; safe to drop for now (the orchestrator's
        // tableau path still handles range correctly via its own
        // clausifier).
        // Snapshot the super-role slice to release the immutable borrow on
        // `self.role_super` before the `enqueue_subsumer` mutable calls inside.
        let role_supers_snap: Vec<RoleId> = effects_of(&self.role_effects, fact.role).to_vec();
        for super_role in &role_supers_snap {
            // Domain axiom: every class with fact.sub as a subsumer
            // (including fact.sub itself) gains the domain.
            let domains: Vec<ClassId> = self
                .rules
                .role_domains
                .get(super_role)
                .cloned()
                .unwrap_or_default();
            if !domains.is_empty() {
                let candidates = self.subs_of_class(fact.sub);
                for dom in domains {
                    if self.record_proofs && !self.subsumers.contains(fact.sub, dom) {
                        let ax_ref = self.proof_trace.as_ref().and_then(|t| {
                            t.domain_axiom_refs
                                .iter()
                                .find(|(r, d_, _)| r == super_role && *d_ == dom)
                                .map(|(_, _, idx)| AxiomRef(*idx))
                        });
                        let inf = Inference {
                            rule: self.domain_step_rule(dom, ElRule::DomainFact),
                            premise_facts: vec![DerivedFact::Exist(
                                fact.sub,
                                fact.role,
                                fact.target,
                            )],
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Sub(fact.sub, dom), inf);
                        }
                    }
                    self.enqueue_subsumer(fact.sub, dom);
                    for y in &candidates {
                        if self.record_proofs && !self.subsumers.contains(*y, dom) {
                            let ax_ref = self.proof_trace.as_ref().and_then(|t| {
                                t.domain_axiom_refs
                                    .iter()
                                    .find(|(r, d_, _)| r == super_role && *d_ == dom)
                                    .map(|(_, _, idx)| AxiomRef(*idx))
                            });
                            let inf = Inference {
                                rule: self.domain_step_rule(dom, ElRule::DomainFact),
                                premise_facts: vec![
                                    DerivedFact::Sub(*y, fact.sub),
                                    DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                ],
                                axiom_refs: ax_ref.into_iter().collect(),
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Sub(*y, dom), inf);
                            }
                        }
                        self.enqueue_subsumer(*y, dom);
                    }
                }
            }
            // Poisoned-role check: if this super-role is poisoned (Domain=⊥,
            // Range=⊥, or `∃r.⊤ ⊑ ⊥`), any class that derives an existential
            // fact over it is unsatisfiable — role r cannot have any edges in
            // any model. Mark fact.sub and every subclass of fact.sub as unsat.
            //
            // Sound: `poisoned_roles` is only populated from the three forms
            // above, all of which entail "role r is vacuously empty." A class
            // that genuinely derives `∃r.X` (i.e. `fact.sub` with role `r`)
            // is therefore unsatisfiable. The filler class and classes with
            // existentials on unrelated roles are unaffected.
            if self.rules.poisoned_roles.contains(super_role) {
                self.enqueue_unsat(fact.sub);
                // Also propagate to every subclass of fact.sub (they inherit
                // the existential fact by Phase-2d, so they too are unsat).
                for y in self.subs_of_class(fact.sub) {
                    self.enqueue_unsat(y);
                }
                // Once poisoned, all super-role checks are redundant.
                break;
            }
        }
        // Unsat propagation: if the target is unsat, the source is
        // unsat (an A-instance would need an r-successor in an
        // empty class).
        if self.subsumers.is_unsatisfiable(fact.target) {
            if self.record_proofs {
                let ci = fact.sub.index() as usize;
                if !self.subsumers.unsatisfiable.contains(ci) {
                    let inf = Inference {
                        rule: ElRule::UnsatTarget,
                        premise_facts: vec![
                            DerivedFact::Exist(fact.sub, fact.role, fact.target),
                            DerivedFact::Unsat(fact.target),
                        ],
                        axiom_refs: vec![],
                    };
                    if let Some(t) = self.proof_trace.as_mut() {
                        t.record(DerivedFact::Unsat(fact.sub), inf);
                    }
                }
            }
            self.enqueue_unsat(fact.sub);
        }
        // Existential triggers (fact side): for each trigger
        // (r', body, head) with fact.role ⊑ r' and body in
        // subsumers(target), every class with fact.sub as a subsumer
        // gains head.
        let target_subsumers = self.supers_of_class(fact.target);
        // #688 `RUSTDL_SAT_ET_LOCAL`: the head goes to `fact.sub` only; its
        // subclasses get it by transitivity (see `et_local_enabled`).
        let candidates = if self.et_subclass_fan_out() {
            self.subs_of_class(fact.sub)
        } else {
            Vec::new()
        };
        for sub in &target_subsumers {
            if let Some(trigger_idxs) =
                Some(self.existential_triggers_by_body[sub.index() as usize].clone())
            {
                for tidx in trigger_idxs {
                    let trigger = self.rules.existential_triggers[tidx];
                    if !self.is_sub_role(fact.role, trigger.role) {
                        continue;
                    }
                    let head = trigger.head;
                    if self.record_proofs && !self.subsumers.contains(fact.sub, head) {
                        let ax_refs = self
                            .proof_trace
                            .as_ref()
                            .map(|t| t.trigger_axiom_refs(tidx, fact.role, trigger.role))
                            .unwrap_or_default();
                        let inf = Inference {
                            rule: ElRule::ExistentialTriggerFact,
                            premise_facts: vec![
                                DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                DerivedFact::Sub(fact.target, *sub),
                            ],
                            axiom_refs: ax_refs,
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Sub(fact.sub, head), inf);
                        }
                    }
                    self.enqueue_subsumer(fact.sub, head);
                    for y in &candidates {
                        if self.record_proofs && !self.subsumers.contains(*y, head) {
                            let ax_refs = self
                                .proof_trace
                                .as_ref()
                                .map(|t| t.trigger_axiom_refs(tidx, fact.role, trigger.role))
                                .unwrap_or_default();
                            let inf = Inference {
                                rule: ElRule::ExistentialTriggerFact,
                                premise_facts: vec![
                                    DerivedFact::Sub(*y, fact.sub),
                                    DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                    DerivedFact::Sub(fact.target, *sub),
                                ],
                                axiom_refs: ax_refs,
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Sub(*y, head), inf);
                            }
                        }
                        self.enqueue_subsumer(*y, head);
                    }
                }
            }
        }
        // Chain rule: pair with existing facts.
        for chain_idx in 0..self.rules.chain_axioms.len() {
            let (r1, r2, sup) = self.rules.chain_axioms[chain_idx];
            let role_in_r1 = self.is_sub_role(fact.role, r1);
            let role_in_r2 = self.is_sub_role(fact.role, r2);
            if role_in_r1 {
                // This fact is the head; pair with tails whose sub
                // is a subsumer of fact.target.
                let mut derived: Vec<PairId> = Vec::new();
                let mut from_tail: Vec<(ClassId, PairId)> = Vec::new();
                let tail_classes = if self.chains_local {
                    std::slice::from_ref(&fact.target)
                } else {
                    &target_subsumers[..]
                };
                for &sub in tail_classes {
                    derived.clear();
                    from_tail.clear();
                    for i in 0..self.facts.pairs_of(sub).len() {
                        let tail = self.facts.pairs_of(sub)[i];
                        if !self.is_sub_role(self.facts.pair(tail).0, r2) {
                            continue;
                        }
                        let pair = self.chain_lift.get(&mut self.facts, sup, tail);
                        if self.facts.has(fact.sub, pair) {
                            self.work += 1;
                        } else {
                            derived.push(pair);
                            from_tail.push((sub, tail));
                        }
                    }
                    for (&pair, &(tail_sub, tail)) in derived.iter().zip(&from_tail) {
                        // Two tails that differ in the role only give the same pair.
                        if self.facts.has(fact.sub, pair) {
                            self.work += 1;
                            continue;
                        }
                        if self.record_proofs {
                            let (tail_role, target) = self.facts.pair(tail);
                            let ax_ref = self
                                .proof_trace
                                .as_ref()
                                .and_then(|t| t.chain_axiom_axiom.get(chain_idx).copied().flatten())
                                .map(AxiomRef);
                            let inf = Inference {
                                rule: ElRule::RoleChainFact,
                                premise_facts: vec![
                                    DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                    DerivedFact::Exist(tail_sub, tail_role, target),
                                ],
                                axiom_refs: ax_ref.into_iter().collect(),
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Exist(fact.sub, sup, target), inf);
                            }
                        }
                        self.push_fact_impl(fact.sub, pair, None);
                    }
                }
            }
            if role_in_r2 {
                // This fact is the tail; pair with heads whose
                // target has fact.sub as a subsumer.
                // Looked up at the first head: without one there is no such fact, and its
                // pair would only take space (chains × tails of them).
                let mut pair: Option<PairId> = None;
                for &cand in candidates.iter().chain(std::iter::once(&fact.sub)) {
                    // Facts added below can have `cand` as target; they get their own turn.
                    for i in 0..self.facts.with_target(cand).len() {
                        let (head_sub, head_role) = self.facts.with_target(cand)[i];
                        if !self.is_sub_role(head_role, r1) {
                            continue;
                        }
                        let pair =
                            *pair.get_or_insert_with(|| self.facts.pair_id(sup, fact.target));
                        if self.facts.has(head_sub, pair) {
                            self.work += 1;
                            continue;
                        }
                        if self.record_proofs {
                            let ax_ref = self
                                .proof_trace
                                .as_ref()
                                .and_then(|t| t.chain_axiom_axiom.get(chain_idx).copied().flatten())
                                .map(AxiomRef);
                            let inf = Inference {
                                rule: ElRule::RoleChainFact,
                                premise_facts: vec![
                                    DerivedFact::Exist(head_sub, head_role, cand),
                                    DerivedFact::Exist(fact.sub, fact.role, fact.target),
                                ],
                                axiom_refs: ax_ref.into_iter().collect(),
                            };
                            if let Some(t) = self.proof_trace.as_mut() {
                                t.record(DerivedFact::Exist(head_sub, sup, fact.target), inf);
                            }
                        }
                        self.push_fact_impl(head_sub, pair, None);
                    }
                }
            }
        }
        // Phase 2a EL++ functional-role witness-merge rule (T4.5
        // atom-set redesign). For each functional super-role R_f of
        // `fact.role`, accumulate `fact.target`'s atomic content into
        // the (sub, R_f) atom set; if it grew (and it isn't the first
        // arrival), allocate a synthetic for the FLAT set and emit a
        // new fact (sub, R_f, synthetic). Termination: the atom set
        // is monotonically bounded by the atomic vocabulary, so per
        // (sub, R_f) the rule fires at most |atomic_vocabulary| times.
        let funcs: Vec<RoleId> = self.rules.functional_supers_of(fact.role).to_vec();
        if !funcs.is_empty() {
            let new_atoms = self.atomic_content_of_or_self(fact.target);
            for rf in funcs {
                let key = (fact.sub, rf);
                // R21: update merge_contributors before we borrow prev_set
                if self.record_proofs {
                    let contrib = self.proof_trace.as_mut().map(|t| &mut t.merge_contributors);
                    if let Some(c) = contrib {
                        c.entry(key).or_default().push(DerivedFact::Exist(
                            fact.sub,
                            fact.role,
                            fact.target,
                        ));
                    }
                }
                let prev_set = self.merged_atom_sets.entry(key).or_default();
                let was_first = prev_set.is_empty();
                let grew = !new_atoms.is_subset(prev_set);
                if grew {
                    prev_set.extend(&new_atoms);
                }
                if !was_first && !grew && new_atoms.len() < prev_set.len() {
                    // #691: the arrival adds nothing to the merged set, but by
                    // functionality of `R_f` its witness IS the merged one, so its own
                    // role must still receive the merged filler. The back-propagation
                    // below runs only when the set grows, so a sub-role whose filler
                    // arrived second and was a subset (`r1 ↦ X ⊓ Y`, then `r2 ↦ X`)
                    // never got `Y`, and `∃r2.Y ⊑ H` never fired, with the fast-path
                    // gate certifying the closure complete (a D10 shape).
                    // A strict subset only: on an equal set the arriving filler already
                    // implies the merged synthetic (#700 review).
                    let body: Vec<ClassId> = prev_set.iter().copied().collect();
                    let synthetic = self.introduce_runtime_synthetic(body);
                    if self.record_proofs && !self.facts.contains(fact.sub, fact.role, synthetic) {
                        let premises: Vec<DerivedFact> = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.merge_contributors.get(&key).cloned())
                            .unwrap_or_default();
                        let ax_ref = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.functional_role_axiom.get(&rf).copied())
                            .map(AxiomRef);
                        let inf = Inference {
                            rule: ElRule::FunctionalMergeSubRole,
                            premise_facts: premises,
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Exist(fact.sub, fact.role, synthetic), inf);
                        }
                    }
                    if self.push_fact(ExistentialFact {
                        sub: fact.sub,
                        role: fact.role,
                        target: synthetic,
                    }) {
                        self.beyond_contexts = true;
                        self.phase2c_sub_role_propagations += 1;
                    }
                    continue;
                }
                if was_first || !grew {
                    // First-arrival is mute, non-growing is no-op.
                    //
                    // Soundness rationale for was_first: a SINGLE
                    // sub-role fact `(sub, R_i, A)` with R_i ⊑ R_f
                    // doesn't yet exercise functionality — it just
                    // asserts an R_f-witness exists in A. CR9 role-
                    // hierarchy propagation already emits the derived
                    // `(sub, R_f, A)` fact, so no merge synthetic is
                    // needed to recover the entailment. The witness-
                    // merge rule's payoff only starts when a SECOND
                    // sub-role fact arrives, forcing the two witnesses
                    // to coincide by functionality.
                    continue;
                }
                // Snapshot the now-grown set as a sorted Vec to pass
                // to the allocator (which sorts+dedups internally, but
                // we already have it sorted via BTreeSet).
                let body: Vec<ClassId> = prev_set.iter().copied().collect();
                let synthetic = self.introduce_runtime_synthetic(body);
                let merged = self.facts.pair_id(rf, synthetic);
                // Inserted without the Phase 2d fan-out.
                if self.facts.insert(fact.sub, merged) {
                    self.beyond_contexts = true;
                    // R21 proof: all contributing facts + functional role axiom.
                    if self.record_proofs {
                        let premises: Vec<DerivedFact> = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.merge_contributors.get(&key).cloned())
                            .unwrap_or_default();
                        let ax_ref = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.functional_role_axiom.get(&rf).copied())
                            .map(AxiomRef);
                        let inf = Inference {
                            rule: ElRule::FunctionalMerge,
                            premise_facts: premises,
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Exist(fact.sub, rf, synthetic), inf);
                        }
                    }
                }
                // Phase 2c-redux (restored on top of Phase 2d): propagate
                // the merged synthetic back to sub-roles X has facts on.
                // With Phase 2d, `facts.of_sub(X)` now includes inherited
                // facts from X's super-classes, so this loop has the
                // preconditions to fire even when X doesn't directly
                // assert the existential.
                //
                // Soundness (witness-coincidence): any existing
                // `(X, R_k, _)` fact has its R_k-witness coinciding with
                // the R_f-witness by functionality of R_f, so X already
                // has the merged atom-set content via R_k. Inherited
                // facts preserve the model-theoretic witness existence
                // (C ⊑ D ⇒ every C-instance is a D-instance with the
                // same witness — see docs/phase2d-design.md §Soundness;
                // docs/phase2c-fix-target.md §"Rule design" for the
                // original argument).
                //
                // Phase 2e: we DO emit on the merge-triggering role
                // (`other.role == fact.role`) too. Pre-2e skipped it,
                // reasoning CR9 hierarchy propagation already covered
                // R_arr — but CR9 only propagates the *original* witness
                // `target` UP to the super-role `R_f`; it does NOT push
                // the merged *synthetic* DOWN to R_arr. When the
                // existential body lives on R_arr itself (notgalen IPBP:
                // `∃hasIntrinsicPathologicalStatus.pathological`), the
                // merged filler must land on R_arr or the fold never
                // fires — an order-dependent miss (whichever sub-role's
                // fact was processed second triggered the merge and was
                // then the only role NOT to receive the synthetic). See
                // `functional_role_merge_body_on_sub_role`.
                //
                // Soundness: by functionality of `R_f`, EVERY sub-role
                // witness (including R_arr's) coincides with the single
                // `R_f`-successor that carries the full merged atom set,
                // so `(sub, R_arr, synthetic)` holds in every model.
                //
                // Re-using `push_fact` here (vs the manual insertion
                // pattern Phase 2c originally used) means each emitted
                // `(X, R_k, synthetic)` also recursively inherits to X's
                // subclasses via Phase 2d — sound by the same witness-
                // inheritance argument. We snapshot `facts.of_sub(fact.sub)`
                // before iterating because `push_fact` writes into it.
                let facts_snapshot: Vec<ExistentialFact> = self.facts.of_sub(fact.sub).collect();
                for other in facts_snapshot {
                    if !self.is_sub_role(other.role, rf) || !self.rules.is_functional(rf) {
                        continue;
                    }
                    // R22: back-prop
                    if self.record_proofs && !self.facts.contains(fact.sub, other.role, synthetic) {
                        let ax_ref = self
                            .proof_trace
                            .as_ref()
                            .and_then(|t| t.functional_role_axiom.get(&rf).copied())
                            .map(AxiomRef);
                        let inf = Inference {
                            rule: ElRule::FunctionalMergeSubRole,
                            premise_facts: vec![
                                DerivedFact::Exist(fact.sub, other.role, other.target),
                                DerivedFact::Exist(fact.sub, rf, synthetic),
                            ],
                            axiom_refs: ax_ref.into_iter().collect(),
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Exist(fact.sub, other.role, synthetic), inf);
                        }
                    }
                    let prop_fact = ExistentialFact {
                        sub: fact.sub,
                        role: other.role,
                        target: synthetic,
                    };
                    if self.push_fact(prop_fact) {
                        self.beyond_contexts = true;
                        self.phase2c_sub_role_propagations += 1;
                    }
                }
            }
        }
    }

    /// For union number `u`, `S ⊑ D₁ ⊔ … ⊔ Dₙ`: `S ⊑ d` if every case `Sᵢ = S ⊓ Dᵢ` not proven
    /// empty is under `d`. `Sᵢ` is under all that `Dᵢ` is under.
    ///
    /// An instance of `S` is in some `Dᵢ`, so in that `Sᵢ`, which is then not empty, so in `d`.
    /// It needs all members of the union: one with a member that is not a class is not in
    /// `b2_disjunctions` at all. `d` can be a class of the engine's own, such as the marker of
    /// `∃R.C`: `Sᵢ ⊑ d` follows from the axioms and the definitions of those classes, and so
    /// does `S ⊑ d`.
    ///
    /// Only the emptiness of an `Sᵢ` is read, never that it is not empty: with one more empty
    /// case the rule asks again, for less.
    fn join_cases(&mut self, u: usize, d: ClassId) {
        let class = self.b2_disjunctions[u].class;
        if d != class && !self.subsumers.contains(class, d) && self.all_cases_under(u, d) {
            self.enqueue_beyond(class, d);
        }
    }

    /// Whether every `Sᵢ` of union `u` not proven empty is under `d`.
    fn all_cases_under(&mut self, u: usize, d: ClassId) -> bool {
        let union = &self.b2_disjunctions[u];
        let lacks = |s: ClassId| {
            s != d && !self.subsumers.contains(s, d) && !self.subsumers.is_unsatisfiable(s)
        };
        // The members come under a class one after the other, so go on from the one that was not
        // there the last time: a union of `n` then takes about `n` steps, not `n²`.
        let n = union.synthetics.len();
        let from = union.lacking;
        let next = (from..n)
            .chain(0..from)
            .find(|&i| lacks(union.synthetics[i]));
        if let Some(i) = next {
            self.b2_disjunctions[u].lacking = i;
        }
        next.is_none()
    }

    /// Fire all rules triggered by `c` becoming unsatisfiable.
    fn process_unsat(&mut self, c: ClassId) {
        let ci = c.index() as usize;
        if self.subsumers.unsatisfiable.put(ci) {
            // already flagged
            return;
        }
        // Every class with c as a subsumer is also unsat.
        let dependents = self.subs_of_class(c);
        for d in dependents {
            // Proof (R23): D ⊑ C, C ⊑ ⊥ ⟹ D ⊑ ⊥
            if self.record_proofs {
                let di = d.index() as usize;
                if !self.subsumers.unsatisfiable.contains(di) {
                    let inf = Inference {
                        rule: ElRule::UnsatSubclass,
                        premise_facts: vec![DerivedFact::Unsat(c), DerivedFact::Sub(d, c)],
                        axiom_refs: vec![],
                    };
                    if let Some(t) = self.proof_trace.as_mut() {
                        t.record(DerivedFact::Unsat(d), inf);
                    }
                }
            }
            self.enqueue_unsat(d);
        }
        // Every fact with c as its target makes its source unsat.
        {
            for (sub, role) in self.facts.with_target(c).to_vec() {
                let fact = ExistentialFact {
                    sub,
                    role,
                    target: c,
                };
                // Proof (R24): (D,r,C), C ⊑ ⊥ ⟹ D ⊑ ⊥
                if self.record_proofs {
                    let di = fact.sub.index() as usize;
                    if !self.subsumers.unsatisfiable.contains(di) {
                        let inf = Inference {
                            rule: ElRule::UnsatFactSource,
                            premise_facts: vec![
                                DerivedFact::Unsat(c),
                                DerivedFact::Exist(fact.sub, fact.role, fact.target),
                            ],
                            axiom_refs: vec![],
                        };
                        if let Some(t) = self.proof_trace.as_mut() {
                            t.record(DerivedFact::Unsat(fact.sub), inf);
                        }
                    }
                }
                self.enqueue_unsat(fact.sub);
            }
        }
        // SP-B2a: if `c` is a `Sᵢ = C⊓Dᵢ` synthetic that just became unsat, recompute
        // the survivors (disjuncts whose synthetic is not unsat) of each disjunction it is
        // in and force. `c` is already flagged unsat above, so it counts as excluded here.
        // Clone the entry's slices first to release the borrow before enqueuing.
        for di in self.b2_synth_to_disj.get(&c).cloned().unwrap_or_default() {
            if self.b2_disjunctions[di].fired {
                continue;
            }
            let synth = self.b2_disjunctions[di].synthetics.clone();
            let disjuncts = self.b2_disjunctions[di].disjuncts.clone();
            let class = self.b2_disjunctions[di].class;
            // With one case less, the others may have more in common.
            if !self.record_proofs
                && let Some(least) = synth
                    .iter()
                    .filter(|&&s| !self.subsumers.is_unsatisfiable(s))
                    .min_by_key(|s| self.subsumers.subsumers.row_len(s.index() as usize))
            {
                for d in self.supers_of_class(*least) {
                    self.join_cases(di, d);
                }
            }
            let mut surv: Option<ClassId> = None;
            let mut count = 0u32;
            for (k, &s) in synth.iter().enumerate() {
                if !self.subsumers.is_unsatisfiable(s) {
                    count += 1;
                    surv = disjuncts.get(k).copied();
                }
            }
            match (count, surv) {
                (0, _) => {
                    self.b2_disjunctions[di].fired = true;
                    self.enqueue_unsat(class);
                }
                (1, Some(s)) => {
                    self.b2_disjunctions[di].fired = true;
                    self.enqueue_subsumer(class, s);
                }
                _ => {}
            }
        }
    }
}

/// Look up the reflexive-transitive super-role closure for `r`.
///
/// Returns a zero-alloc `&[RoleId]` slice from the dense Vec indexed by
/// `r.index()`. Returns `&[]` for any out-of-bounds index (unreachable
/// for vocabulary roles, which all lie in `0..role_super.len()`).
fn supers_of(role_super: &[Box<[RoleId]>], r: RoleId) -> &[RoleId] {
    role_super
        .get(r.index() as usize)
        .map_or(&[], |b| b.as_ref())
}

/// The entry of `r` in [`WorklistEngine::role_effects`].
fn effects_of(role_effects: &[Box<[RoleId]>], r: RoleId) -> &[RoleId] {
    supers_of(role_effects, r)
}

/// Subsumer closure: for each class `C`, the set of named classes
/// `D` such that `C ⊑ D` is entailed by the EL-fragment subset of
/// the input ontology.
///
/// **Soundness:** every entry is a genuine entailment.
/// **Completeness:** only complete *for the EL fragment of the
/// input*. Axioms outside EL (union, complement, cardinality,
/// nominals) are not consulted; if a subsumption depends on those,
/// the table will miss it.
#[derive(Debug, Clone)]
/// Row-major square boolean matrix over class ids, with a **size-adaptive
/// representation**: a dense `Vec<FixedBitSet>` (each row `n` bits) when the
/// class universe is small, and one [`Row`] per class above
/// [`IdMatrix::DENSE_MAX`], where most rows hold a handful of ids and a full
/// `n × n`-bit matrix costs both memory and the time to scan it.  Semantically
/// identical either way; row iteration is **ascending** in both (matching
/// `FixedBitSet::ones()`) so callers/output are byte-identical across
/// representations.
enum IdMatrix {
    Dense(Vec<FixedBitSet>),
    Rows(Vec<Row>),
}

impl IdMatrix {
    /// Up to here a dense row is at most 1 KB (16 cache lines) and the whole
    /// matrix 8 MB, so the branch-free bit test wins.
    const DENSE_MAX: usize = 8192;
    /// Up to here a long row becomes a bitset at once (at most 6 KB); above, only
    /// when the bitset is no larger than the hash set it replaces.
    const LONG_ROWS_ARE_BITS_MAX: usize = 50_000;

    fn with_capacity(n: usize) -> Self {
        if n <= Self::DENSE_MAX {
            IdMatrix::Dense(vec![FixedBitSet::with_capacity(n); n])
        } else {
            IdMatrix::Rows(vec![Row::default(); n])
        }
    }

    /// Insert `j` into row `i`; return `true` iff it was newly added.
    fn insert(&mut self, i: usize, j: u32) -> bool {
        match self {
            IdMatrix::Dense(rows) => {
                let n = rows.len();
                let bits = &mut rows[i];
                if j as usize >= bits.len() {
                    bits.grow(n.max(j as usize + 1));
                }
                !bits.put(j as usize)
            }
            IdMatrix::Rows(rows) => {
                let n = rows.len();
                rows[i].insert(j, n, Self::LONG_ROWS_ARE_BITS_MAX)
            }
        }
    }

    fn contains(&self, i: usize, j: u32) -> bool {
        match self {
            // `FixedBitSet::contains` is false past the end of the row.
            IdMatrix::Dense(rows) => rows.get(i).is_some_and(|bs| bs.contains(j as usize)),
            IdMatrix::Rows(rows) => rows.get(i).is_some_and(|r| r.contains(j)),
        }
    }

    fn row_len(&self, i: usize) -> usize {
        match self {
            IdMatrix::Dense(rows) => rows.get(i).map_or(0, |bs| bs.count_ones(..)),
            IdMatrix::Rows(rows) => rows.get(i).map_or(0, Row::len),
        }
    }

    /// Row `i`'s members in **ascending** id order (matches `FixedBitSet::ones()`
    /// for both reps, so output stays deterministic / byte-identical).
    fn row_ascending(&self, i: usize) -> Vec<u32> {
        row_minus_all(self, i, &[])
    }

    /// #688: the members of row `a` that are NOT in row `b`, **ascending** (the
    /// order of [`Self::row_ascending`]).  A missing row `a` is empty; a missing
    /// row `b` subtracts nothing.
    fn row_minus(&self, a: usize, b: usize) -> Vec<u32> {
        row_minus_all(self, a, &[(self, b)])
    }

    fn row_ref(&self, i: usize) -> RowRef<'_> {
        match self {
            IdMatrix::Dense(rows) => rows
                .get(i)
                .map_or(RowRef::Short(&[]), |b| RowRef::Bits(b.as_slice())),
            IdMatrix::Rows(rows) => rows.get(i).map_or(RowRef::Short(&[]), Row::as_ref),
        }
    }

    /// Grow to at least `needed` rows.  A runtime synthetic calls this once each,
    /// so existing rows are not widened here: an insert widens its own row.
    fn grow_to(&mut self, needed: usize) {
        match self {
            IdMatrix::Dense(rows) => {
                while rows.len() < needed {
                    rows.push(FixedBitSet::with_capacity(needed));
                }
            }
            IdMatrix::Rows(rows) => {
                if rows.len() < needed {
                    rows.resize_with(needed, Row::default);
                }
            }
        }
    }
}

/// #688 `RUSTDL_SAT_ENQUEUE_DEDUP`: the pairs ever queued, and the transpose
/// (`bwd[D] ∋ C` iff `(C, D)` was queued), so the transitivity rules can skip
/// a candidate in either direction that is already on its way.
#[derive(Clone)]
struct QueuedPairs {
    fwd: IdMatrix,
    bwd: IdMatrix,
}

/// #688: the members of `base`'s row `a` that are in none of the `minus`
/// rows, ascending.  [`IdMatrix::row_minus`] is the one-matrix case.
fn row_minus_all(base: &IdMatrix, a: usize, minus: &[(&IdMatrix, usize)]) -> Vec<u32> {
    let minus: SmallVec<[RowRef<'_>; 2]> = minus.iter().map(|&(m, r)| m.row_ref(r)).collect();
    base.row_ref(a).minus(&minus)
}

#[derive(Debug, Clone)]
#[allow(clippy::struct_field_names)] // `subsumers: IdMatrix` inside `Subsumers` is the clearest name
#[allow(clippy::struct_excessive_bools)] // independent facts about one closure
pub struct Subsumers {
    /// `subsumers[i] ∋ j` iff `class_i ⊑ class_j`. See [`IdMatrix`] for the storage.
    subsumers: IdMatrix,
    /// Bit i set iff `class_i ⊑ ⊥`.
    unsatisfiable: FixedBitSet,
    /// Set when the KB contains `SubClassOf(owl:Thing, owl:Nothing)` (`⊤ ⊑ ⊥`) —
    /// the domain is empty and every named class is unsatisfiable. Propagated
    /// from [`ElRules::global_unsat`] inside [`WorklistEngine::run`] so callers
    /// (e.g. `classify_pure_el`) can set `ClassificationStats::inconsistent` without
    /// a separate axiom scan.  Private: written once, inside this module, by `run()`;
    /// read via the [`Subsumers::globally_inconsistent`] accessor.
    globally_inconsistent: bool,
    /// Set when at least one `top_subsumers` class (i.e. a named `C` such that
    /// `⊤ ⊑ C` was asserted, or the ⊤ key `K⊤` of a non-atomic `⊤ ⊑ D`, #445: e.g.
    /// `⊤ ⊑ ∃r.B`, `B ⊑ ⊥`) ended up unsatisfiable after saturation.  This
    /// means owl:Thing itself is unsat → the KB is globally inconsistent, even
    /// though no *syntactic* `⊤ ⊑ ⊥` axiom was present.  Example:
    /// `SubClassOf(owl:Thing :E)` + `SubClassOf(:E owl:Nothing)` — `E` is in
    /// `top_subsumers`, saturation marks `E` unsat, so `top_is_unsat` is set.
    /// Contrast with `{SubClassOf(:A owl:Nothing), SubClassOf(:B owl:Nothing)}`
    /// (no `⊤ ⊑ …` axiom) — `top_subsumers` is empty, this flag stays false,
    /// and the KB is correctly reported consistent.  An unsatisfiable nominal
    /// stand-in also sets it (#307): an individual cannot be empty.  Private, set once by
    /// `WorklistEngine::run()`; read via [`Subsumers::top_is_unsat`].
    top_is_unsat: bool,
    /// See [`Subsumers::inverse_cut`].
    inverse_cut: bool,
    /// See [`Subsumers::inverse_late`].
    inverse_late: bool,
    /// See `with_input`.
    unions_in_the_way: bool,
}

impl Default for Subsumers {
    fn default() -> Self {
        Self::with_capacity(0)
    }
}

impl Subsumers {
    fn with_capacity(n: usize) -> Self {
        Self {
            subsumers: IdMatrix::with_capacity(n),
            unsatisfiable: FixedBitSet::with_capacity(n),
            globally_inconsistent: false,
            top_is_unsat: false,
            inverse_cut: false,
            inverse_late: false,
            unions_in_the_way: false,
        }
    }

    /// `RUSTDL_SAT_INVERSE` or `RUSTDL_SAT_UNION` stopped at one of its bounds (contexts,
    /// stored facts, compiled classes). All that was derived holds; more may follow.
    #[must_use]
    pub fn inverse_cut(&self) -> bool {
        self.inverse_cut
    }

    /// `RUSTDL_SAT_INVERSE` or `RUSTDL_SAT_UNION` stopped at a deadline. All that was derived holds, and unless the
    /// saturation was aborted too, all other rules are closed.
    #[must_use]
    pub fn inverse_late(&self) -> bool {
        self.inverse_late
    }

    fn class_index(c: ClassId) -> usize {
        c.index() as usize
    }

    /// True iff the closure contains `sub ⊑ sup`.
    #[must_use]
    pub fn contains(&self, sub: ClassId, sup: ClassId) -> bool {
        self.subsumers.contains(Self::class_index(sub), sup.index())
    }

    /// Number of entailed subsumers of `c` (including `c` itself).
    #[must_use]
    pub fn subsumers_count(&self, c: ClassId) -> usize {
        self.subsumers.row_len(Self::class_index(c))
    }

    /// Every entailed subsumer of `c` (including `c` itself), ascending by id.
    #[must_use]
    pub fn subsumers_of(&self, c: ClassId) -> Vec<ClassId> {
        self.subsumers
            .row_ascending(Self::class_index(c))
            .into_iter()
            .map(ClassId::new)
            .collect()
    }

    // REMOVED 2026-08-20: `pub fn unsatisfiable_bitset(&self) -> &FixedBitSet`.
    //
    // It handed out a CLASS-ID-indexed bitset as a bare `FixedBitSet`, whose
    // `contains(usize)` accepts any index the caller has lying around. Its one
    // caller in this workspace — `classify_pure_el` — probed it with a REPORT
    // POSITION (which excludes the synthetic `DKey` filler classes, so the two
    // index spaces diverge as soon as a `DKey` id sits below a user class).
    // That shipped a false positive: a satisfiable class inherited a
    // neighbour's `⊥` flag, and because `Classification::entails` reintroduces
    // `⊥ ⊑ *` for anything flagged unsatisfiable, that one mis-indexed bit made
    // the class subsume EVERY class in the ontology while hiding the genuinely
    // unsatisfiable one.
    //
    // Nothing in the workspace calls it now. Use the typed accessors instead —
    // they take/return `ClassId`, so the mistake cannot be spelled:
    //   * `is_unsatisfiable(c: ClassId) -> bool`   — single membership test
    //   * `unsatisfiable_classes() -> Vec<ClassId>` — enumeration
    // Removing it also stops `fixedbitset` leaking into this crate's public
    // API, where it was the only occurrence.

    /// True iff saturation proved `c` is empty in every model (i.e.
    /// `c ⊑ ⊥`).
    #[must_use]
    pub fn is_unsatisfiable(&self, c: ClassId) -> bool {
        let ci = Self::class_index(c);
        ci < self.unsatisfiable.len() && self.unsatisfiable.contains(ci)
    }

    /// Every class flagged as `⊑ ⊥` by the saturation pass.
    #[must_use]
    pub fn unsatisfiable_classes(&self) -> Vec<ClassId> {
        self.unsatisfiable
            .ones()
            .map(|i| ClassId::new(u32::try_from(i).expect("class id fits in u32")))
            .collect()
    }

    /// True iff the KB contained `SubClassOf(owl:Thing, owl:Nothing)` (`⊤ ⊑ ⊥`),
    /// meaning the entire domain is empty and every named class is unsatisfiable.
    /// Callers should set `ClassificationStats::inconsistent` when this returns
    /// `true` (matching the convention in `classify_inconsistent`).
    #[must_use]
    pub fn globally_inconsistent(&self) -> bool {
        self.globally_inconsistent
    }

    /// True iff at least one `⊤`-subsumer (a named class `C` such that
    /// `SubClassOf(owl:Thing, C)` was asserted) ended up unsatisfiable after
    /// saturation.  When this holds, owl:Thing is itself unsat → the KB is
    /// globally inconsistent even without a syntactic `⊤ ⊑ ⊥` axiom.
    ///
    /// **Contrast with `globally_inconsistent()`**: that flag requires the
    /// literal `⊤ ⊑ ⊥` axiom; this flag catches the derived case such as
    /// `{⊤ ⊑ E, E ⊑ ⊥}`.
    ///
    /// **Contrast with "all user classes unsat"**: the absence of a `⊤ ⊑ …`
    /// axiom means no class was forced onto `⊤`, so `{A ⊑ ⊥, B ⊑ ⊥}` (every
    /// user class empty, but ⊤ itself satisfiable) leaves this flag false —
    /// correctly reporting the KB as consistent.
    ///
    /// **Also set (#307, [`sat_unsat_nominal_inconsistent_enabled`]) when a nominal
    /// stand-in `N_a` is unsatisfiable.** A named individual exists in every model, so
    /// `{a} ⊑ ⊥` empties `⊤` too. That is the difference from `{A ⊑ ⊥}` above: `A` may be
    /// empty in a model, `{a}` may not.
    #[must_use]
    pub fn top_is_unsat(&self) -> bool {
        self.top_is_unsat
    }
}

/// The size that the usual limit on contexts follows ([`ContextLimits::usual`]), for tests.
#[doc(hidden)]
#[must_use]
pub fn size_for_limits(internal: &InternalOntology) -> usize {
    collect_el_rules_with_provenance(
        internal,
        &build_role_super(internal),
        false,
        &inverse::unions::Unions::default(),
    )
    .0
    .size()
}

impl ElRules {
    /// Classes and existential facts, also those that were left out.
    fn size(&self) -> usize {
        self.num_user_classes + self.existential_facts.len() + self.left_out
    }
}

#[derive(Debug, Default, Clone)]
struct ElRules {
    /// Direct named-to-named `A ⊑ B` facts.
    atomic_subsumptions: Vec<AtomicSubsumption>,
    /// Index of the first inverse-`∀` trigger in `existential_triggers` (#180,
    /// #274); they are the last triggers pushed. `None` when that lowering did not
    /// run. Read only by proof provenance.
    inverse_forall_triggers_from: Option<usize>,
    /// Source axioms of facts pushed after the axiom loop, which the provenance
    /// mini-simulation cannot attribute: `(index into existential_facts, axiom)`
    /// and `(index into atomic_subsumptions, axiom)`. Read only by proof provenance.
    late_fact_axiom: Vec<(usize, usize)>,
    late_sub_axiom: Vec<(usize, usize)>,
    /// Atomic subsumers of `⊤` (from `SubClassOf(owl:Thing, C)` / `⊤ ⊑ C⊓…`), plus
    /// the ⊤ key `K⊤` when a `⊤ ⊑ D` has a non-atomic conjunct (#445). Every class ⊑
    /// each of these (each is Top-equivalent). Broadcast to every class id in `seed`
    /// (#444); empty unless the ontology has a `⊤ ⊑ …` axiom.
    top_subsumers: Vec<ClassId>,
    /// Conjunctive triggers: when a class accumulates every `body`
    /// among its subsumers, it gains `head`.
    conjunctive_triggers: Vec<ConjunctiveTrigger>,
    /// Conjunctive unsat rules from `And(b₁ … bₙ) ⊑ ⊥`: when a class
    /// accumulates every `body` among its subsumers, it is unsatisfiable.
    conjunctive_unsat: Vec<ConjunctiveUnsat>,
    /// Existential facts from `SubClassOf(sub, ∃role.target)` over
    /// atomic-named-atomic shapes. Read as "every `sub`-instance has
    /// some `role`-successor whose subsumers include `target`."
    existential_facts: Vec<ExistentialFact>,
    /// Existential triggers from `SubClassOf(∃role.body, head)` over
    /// atomic-named-atomic shapes. Read as "any class with an
    /// existential `role`-successor in `body` is also in `head`."
    existential_triggers: Vec<ExistentialTrigger>,
    /// Pairwise disjoint atomic-class pairs, decomposed from n-ary
    /// `DisjointClasses` axioms. Read as `A ⊓ B ⊑ ⊥`.
    disjoint_pairs: Vec<(ClassId, ClassId)>,
    /// Nominal-reasoning support (wine region cluster). For a
    /// **transitive** role `R` and a nominal-key class `NomKey(a)`
    /// (synthetic stand-in for the singleton `{a}`),
    /// `abox_nominal_reach[(R, NomKey(a))]` lists `NomKey(b)` for every
    /// individual `b` reachable from `a` via the transitive closure of
    /// `R` over the named-individual `ABox`. Lets a fact
    /// `X ⊑ ∃R.{a}` derive `X ⊑ ∃R.{b}` (sound: `X R a`, `a R⁺ b`,
    /// `R` transitive ⟹ `X R b`). Empty unless the ontology has both
    /// nominal existential bodies and transitive-role `ABox` edges.
    abox_nominal_reach: std::collections::HashMap<(RoleId, ClassId), Vec<ClassId>>,
    /// Cluster-B path (b): `ForallKey` targets indexed by `(role, member)`.
    /// `forall_key_targets[(R, a)]` lists the `ForallKey(R,S)` synthetic class
    /// ids with `a ∈ S`. When a fact `C ⊑ ∃R.{a}` is processed and `R` (or a
    /// functional super-role) is functional, each such key is enqueued as a
    /// subsumer of `C` — sound: functional + `∃R.{a}` ⟹ the unique R-filler is
    /// `a ∈ S` ⟹ `C ⊑ ∀R.OneOf(S)`. Empty unless the ontology has both
    /// `∀R.OneOf` defined-class conjuncts and functional roles.
    forall_key_targets: std::collections::HashMap<(RoleId, IndividualId), Vec<ClassId>>,
    /// Reverse of `TseitinAllocator::nominal_by_ind`: a `NomKey` synthetic class
    /// id back to its individual, so `process_fact` can recover `a` from a
    /// `∃R.{a}` fact's target. Used only by the path-(b) rule above.
    nominal_to_ind: std::collections::HashMap<ClassId, IndividualId>,
    /// `MaxKey(1, R)` synthetic ids by role — the `≤1 R` markers. Path (b)'s
    /// `≤1`-driven variant: a told/derived `C ⊑ ≤1 R` (per-class, R need NOT be
    /// globally functional) + `∃R.{a}` (a∈S) ⟹ `∀R.OneOf(S)` (the unique R-filler
    /// is `a`). `process_fact` checks `MaxKey(1,R) ∈ supers(C)`; `process_subsumer`
    /// fires the symmetric direction when the `≤1 R` subsumer arrives.
    max1_key_by_role: std::collections::HashMap<RoleId, ClassId>,
    /// Reverse of `max1_key_by_role` (the `MaxKey(1,R)` class id back to its role),
    /// so `process_subsumer` can detect a `≤1 R` subsumer and fire path (b).
    max1_role_by_key: std::collections::HashMap<ClassId, RoleId>,
    /// `RUSTDL_SAT_FORALL_KEYS`: `(R, F) ↦ Key(R,F)` for every `∀R.F` key, and its inverse
    /// index `F ↦ [(R, Key(R,F))]`, read by the monotonicity rule in `process_subsumer`.
    /// Empty unless the flag is on.
    forall_key_of: std::collections::HashMap<(RoleId, ClassId), ClassId>,
    forall_keys_by_filler: std::collections::HashMap<ClassId, Vec<(RoleId, ClassId)>>,
    /// `MinKey` monotonicity index: body `B` ↦ `[(n, R, MinKey(n,R,B))]`, and `(R, B)` ↦
    /// `[(n, MinKey(n,R,B))]`. Read in `process_subsumer`: `C ⊑ D` and `n ≥ m` give
    /// `MinKey(n,R,C) ⊑ MinKey(m,R,D)`.
    min_keys_by_body: std::collections::HashMap<ClassId, Vec<(u32, RoleId, ClassId)>>,
    min_keys_by_role_body: std::collections::HashMap<(RoleId, ClassId), Vec<(u32, ClassId)>>,
    /// #296 ([`sat_nominal_inverse_exists_enabled`]): role `S` ↦ `[(E, InvExKey(S, E))]`,
    /// and filler `E` ↦ the same keys. Empty unless some `∃S⁻.E` filler was lowered.
    inv_exists_by_role: std::collections::HashMap<RoleId, Vec<(ClassId, ClassId)>>,
    inv_exists_by_body: std::collections::HashMap<ClassId, Vec<ClassId>>,
    /// #297 ([`sat_distinct_min_enabled`]): role `R` ↦ `[(n, B, MinKey(n,R,B))]`. Empty
    /// unless the flag is on.
    /// A `None` body is an unqualified `≥n R` (any filler counts).
    min_keys_by_role: std::collections::HashMap<RoleId, Vec<(u32, Option<ClassId>, ClassId)>>,
    /// `MinKey(n, R, B)` ↦ `(n, R, B)`, if [`WorklistEngine::fire_distinct_min`] may count it for `n`:
    /// not for a role with values. Empty with `min_keys_by_role`.
    min_key_role: std::collections::HashMap<ClassId, (u32, RoleId, ClassId)>,
    /// `B` ↦ the roles `R` of the keys in `min_key_role`, ascending.
    min_key_roles_of: std::collections::HashMap<ClassId, Vec<RoleId>>,
    /// See [`roles_with_values`]. No at-most on them is read.
    roles_with_values: HashSet<RoleId>,
    /// #297: pairs of `NomKey`s whose individuals are asserted `DifferentIndividuals`.
    distinct_nominal_pairs: Vec<(ClassId, ClassId)>,
    /// Atomic classes told directly to be unsatisfiable via
    /// `SubClassOf(Atomic(C), Bot)`. Seeded into the unsat worklist
    /// at `seed` time so the standard `process_unsat` propagation
    /// rules fire (subclass + fact-target-of-c → also unsat).
    /// Phase D4 (2026-06-03): added to support the data-axiom
    /// preprocessing pass's emitted `C ⊑ Bot` axioms (Functional + ≥n
    /// clash; `DataMin` > `DataMax` clash).
    directly_unsat: Vec<ClassId>,
    /// Set by `SubClassOf(owl:Thing, owl:Nothing)` (`⊤ ⊑ ⊥`): the entire
    /// domain is empty, so every class is unsatisfiable. Seeded in `seed`
    /// by enqueuing every user class as unsat (mirrors the
    /// `classify_inconsistent` convention: every named class ⊑ ⊥).
    /// Task 2b Bug 1 fix.
    global_unsat: bool,
    /// Per-role domain classes: `role_domains[r]` holds the atomic
    /// classes `C` such that any `r`-source belongs to `C`. Lowered
    /// from `ObjectPropertyDomain(r, C)` with named `r` and atomic
    /// `C`. Equivalent to `∃r.⊤ ⊑ C`.
    role_domains: HashMap<RoleId, Vec<ClassId>>,
    /// Per-role range classes: `role_ranges[r]` holds the atomic
    /// classes `C` such that any `r`-target belongs to `C`. Lowered
    /// from `ObjectPropertyRange(r, C)` with named `r` and atomic
    /// `C`. Equivalent to `⊤ ⊑ ∀r.C`; in EL we only consult it on
    /// edges that actually appear (the existential-fact targets).
    role_ranges: HashMap<RoleId, Vec<ClassId>>,
    /// Role chain axioms `r₁ ∘ r₂ ⊑ sup`. Lowered from
    /// `SubObjectPropertyOf(ObjectPropertyChain(r₁ r₂), sup)` with
    /// length-2 named roles end-to-end, and from
    /// `TransitiveObjectProperty(r)` as `(r, r, r)`. Longer chains
    /// and inverse-role chains are dropped — those stay in the
    /// tableau's lane.
    chain_axioms: Vec<(RoleId, RoleId, RoleId)>,
    /// Roles declared `FunctionalObjectProperty(...)`. Indexed by role
    /// id (dense bitset for O(1) lookup). Phase 2a EL++ rule input.
    functional_roles: FixedBitSet,
    /// Per-role precomputed list of FUNCTIONAL super-roles in the
    /// transitive closure: `functional_supers_of[r]` lists every
    /// functional role `R_f` such that `r ⊑ R_f` (reflexive: r itself
    /// if functional). Precomputed once at collection time so the
    /// runtime worklist rule doesn't re-walk `role_super` on every new
    /// existential fact. Empty for roles with no functional ancestor.
    functional_supers_of: Vec<Vec<RoleId>>,
    /// SP-B1: per-class atomic disjunctions on the RHS. `disjunctions_by_class[C]`
    /// holds each `[D₁,…,Dₙ]` from a `C ⊑ D₁⊔…⊔Dₙ` axiom whose disjuncts are ALL
    /// atomic (≥2). The derived-closure forced-disjunct rule (`process_subsumer`)
    /// excludes any disjunct disjoint with a current subsumer of the class; one
    /// survivor ⟹ force it, none ⟹ unsat. Sound by construction; atomic-only
    /// (nominal `⊔` deferred to B3). Empty ⇒ the rule is a no-op (EL/Horn corpus).
    disjunctions_by_class: HashMap<ClassId, Vec<Box<[ClassId]>>>,
    /// Roles `r` for which NO r-edge may exist in any model — i.e. the role is
    /// "poisoned". Arises from three equivalent-by-semantics axiom forms:
    ///
    /// 1. `SubClassOf(ObjectSomeValuesFrom(:r owl:Thing) owl:Nothing)` (`∃r.⊤ ⊑ ⊥`)
    /// 2. `ObjectPropertyDomain(:r owl:Nothing)` (`Domain(r)=⊥`)
    /// 3. `ObjectPropertyRange(:r owl:Nothing)`  (`Range(r)=⊥`)
    ///
    /// All three mean the r-role is vacuously impossible: any class that entails
    /// `∃r.X` for ANY filler X is therefore unsatisfiable.
    ///
    /// Used in `process_fact`: whenever a new existential fact `(C, role, _)` is
    /// inserted, if `role` (or any of its super-roles in the hierarchy) is in
    /// `poisoned_roles`, then `C` and every subclass of `C` is enqueued as unsat.
    ///
    /// Sound: only classes with a genuinely-entailed `∃r.X` are affected; the filler
    /// class X itself and classes with existentials on unrelated roles are unaffected.
    /// Inert on ontologies with no poisoned roles (the common case).
    poisoned_roles: HashSet<RoleId>,
    /// #180 inverse-functional merge (`RUSTDL_SAT_INVERSE_FUNC_MERGE`):
    /// `inverse_func_partners[R]` lists (sorted) every named `S` such that some
    /// functional signed role `F` has `R⁻ ⊑ F` and `S ⊑ F`. A fact `X ⊑ ∃R.T` and
    /// a fact `T ⊑ ∃S.B` then force `X ⊑ B`: the `T`-witness `t` has `x` as an
    /// `F`-successor (via `R⁻`) and its `S`-successor `b ∈ B` as another, so
    /// functionality gives `x = b`. Empty unless the signed hierarchy crosses
    /// polarity into a functional role.
    inverse_func_partners: HashMap<RoleId, Box<[RoleId]>>,
    /// Reverse of `inverse_func_partners`: `S ↦` every `R` it partners.
    inverse_func_partners_rev: HashMap<RoleId, Box<[RoleId]>>,
    /// Number of user-declared classes (synthetic ids start here). The
    /// inverse-functional merge only concludes named heads.
    num_user_classes: usize,
    /// Existential axioms that `RUSTDL_UNREAD_ROLES` left out.
    left_out: usize,
    /// `RUSTDL_SAT_INVERSE`: the rules of `inverse.rs`. `None` when off, or when no role
    /// axiom or universal gives a parent anything to say about its successor.
    inverse: Option<std::sync::Arc<inverse::Inverse>>,
}

impl ElRules {
    /// True if `r` is declared `FunctionalObjectProperty`.
    fn is_functional(&self, r: RoleId) -> bool {
        let i = r.index() as usize;
        i < self.functional_roles.len() && self.functional_roles.contains(i)
    }

    /// Precomputed: every functional role `R_f` with `r ⊑ R_f`.
    /// Empty slice if `r` has no functional ancestor.
    fn functional_supers_of(&self, r: RoleId) -> &[RoleId] {
        let i = r.index() as usize;
        if let Some(v) = self.functional_supers_of.get(i) {
            v.as_slice()
        } else {
            &[]
        }
    }
}

#[derive(Debug, Copy, Clone)]
struct AtomicSubsumption {
    sub: ClassId,
    sup: ClassId,
}

#[derive(Debug, Clone)]
struct ConjunctiveTrigger {
    bodies: Vec<ClassId>,
    head: ClassId,
}

/// Conjunctive unsatisfiability: when a class accumulates every `body` among
/// its subsumers, it is unsatisfiable. Lowered from `And(b₁ … bₙ) ⊑ ⊥` — the
/// n-ary generalisation of a `disjoint_pairs` entry.
///
/// Exists because the `And`-LHS arm of rule collection derives heads from
/// `atomic_operands_on_right(sup, _)` plus an existential-RHS scan, and with
/// `sup = Bot` both are empty — so before this rule the axiom was silently
/// dropped while the fragment gate (Lever 1b) certified the closure complete.
/// `directly_unsat` covers only a NON-conjunctive LHS.
#[derive(Debug, Clone)]
struct ConjunctiveUnsat {
    bodies: Vec<ClassId>,
}

#[derive(Debug, Copy, Clone)]
struct ExistentialFact {
    sub: ClassId,
    role: RoleId,
    target: ClassId,
}

#[derive(Debug, Copy, Clone)]
struct ExistentialTrigger {
    role: RoleId,
    body: ClassId,
    head: ClassId,
}

/// Tseitin-style allocator for synthetic atomic classes that stand
/// in for compound `And(of atomics)` bodies inside existential
/// positions.
///
/// When the lowerer sees `∃r.(B₁ ⊓ … ⊓ Bₙ)` (where every `Bᵢ` is
/// atomic) it requests a synthetic `F` from this allocator. The
/// allocator returns a stable id for that body and, on first
/// introduction, emits two paired clauses into the EL rule set:
///
/// - `F ⊑ Bᵢ` for each operand (so anything provably-`F` inherits
///   each operand as a subsumer);
/// - `B₁ ⊓ … ⊓ Bₙ ⊑ F` (a conjunctive trigger, so anything that
///   has all of the operands as subsumers also has `F`).
///
/// Together those clauses define `F ≡ B₁ ⊓ … ⊓ Bₙ`, so the existing
/// CR5 propagation over `∃r.F` produces exactly the same closure as
/// it would on `∃r.(B₁ ⊓ … ⊓ Bₙ)`. Synthetic class ids start at
/// `num_original_classes` and never collide with user-declared
/// class ids; they don't leak into the public `Subsumers` API
/// because callers iterate over `0..num_classes` only.
#[derive(Debug, Clone)]
struct TseitinAllocator {
    next_id: u32,
    /// The first synthetic id: ids below it are user classes. Read only by the
    /// [`unlowered`] diagnostic (`domain-heads-lossy`).
    first_synthetic: u32,
    by_body: HashMap<Vec<ClassId>, ClassId>,
    /// Cache for existential markers used to lower LHS conjunctions
    /// containing existential operands (e.g. `∃R.B ⊓ A ⊑ C`). Keyed
    /// by `(role, body_class_id)` so repeated occurrences of the same
    /// `∃R.B` shape across different conjunctions share one marker.
    by_existential: HashMap<(RoleId, ClassId), ClassId>,
    /// Cache for markers standing in for a *disjunctive* existential body
    /// `∃R.(C1 ⊔ … ⊔ Cn)` used as an LHS conjunct. Keyed by `(role, sorted
    /// alternatives)`. CRITICAL: this is a SEPARATE namespace from
    /// `by_existential` — a union marker must never be the same synthetic as a
    /// singleton `∃R.Ci` marker, or emitting the other alternatives' triggers
    /// onto it would corrupt that singleton's meaning (an unsound FP — a class
    /// with `∃R.Cj` would spuriously gain the `∃R.Ci` marker).
    by_union_existential: HashMap<(RoleId, Vec<ClassId>), ClassId>,
    /// Stable synthetic atomic class per individual used as a nominal
    /// (`{a}`) in an existential body. Treated as an opaque atom
    /// (no subsumers, no triggers) — a 1:1 structural stand-in so the
    /// EL fold of `C ≡ D ⊓ ∃R.{a}` fires on the same key the fact
    /// `X ⊑ ∃R.{a}` produced. Injective (one class per individual); `SameIndividual`
    /// of two nominal individuals makes their classes mutually subsuming
    /// (`seed_nominal_abox_edges`), never the same id.
    nominal_by_ind: HashMap<IndividualId, ClassId>,
    /// Stand-ins created only by `introduce_nominal_quiet`; they do not seed the reach.
    quiet_nominals: HashSet<IndividualId>,
    /// Stable synthetic atomic class per unqualified `≤n R` cardinality
    /// restriction (`(n, R)`), used as a structural stand-in (cluster-C lever,
    /// wine residual-29). Like `nominal_by_ind`: an opaque atom. `C ⊑ MaxKey(n,R)`
    /// is seeded iff `C ⊑ ≤n R` is told, and a defined class's `≤n R` conjunct
    /// lowers to the SAME key, so the conjunctive trigger for that definition
    /// fires only when the cardinality conjunct genuinely holds. Sound: keyed on
    /// `(n, R)` identity; exact match only (no `≤m ⊑ ≤n` cross-`n`), qualifier
    /// must be `⊤` (unqualified). See `docs/classify-recovery-scope-2026-06-07.md`.
    max_key_by_role: HashMap<(u32, RoleId), ClassId>,
    /// `MinKey(n, R, B)` for `≥n R.B` with `n ≥ 2` inside a body. See
    /// [`TseitinAllocator::introduce_min_key`].
    min_key_by: HashMap<(u32, RoleId, ClassId), ClassId>,
    /// `InvExKey(S, E)` for `∃S⁻.E` inside a filler. See
    /// [`sat_nominal_inverse_exists_enabled`].
    inv_exists_key_by: HashMap<(RoleId, ClassId), ClassId>,
    /// Stable synthetic atomic class per `∀R.OneOf(S)` universal-over-nominal-set
    /// restriction (`(R, sorted S)`), used as a structural stand-in (cluster-B
    /// lever, wine residual-9). Same opaque-atom discipline as `max_key_by_role`:
    /// `C ⊑ ForallKey(R,S)` is seeded iff `C ⊑ ∀R.OneOf(S)` is told, and a
    /// defined class's `∀R.OneOf(S)` conjunct lowers to the SAME key, so its
    /// conjunctive trigger fires only when the universal conjunct genuinely
    /// holds. Sound: keyed on `(R, exactly-S)` identity (no subset `∀R.S' ⊑
    /// ∀R.S` lattice — under-approximation), non-inverse, `OneOf`-of-nominals.
    forall_key_by_role: HashMap<(RoleId, Vec<IndividualId>), ClassId>,
    /// SP-B2b: opaque synthetic class per `∀R.Atomic(K)` (the general-∀ analog of
    /// `forall_key_by_role`). `C ⊑ ForallAtomicKey(R,K)` iff `C ⊑ ∀R.K` is told /
    /// subsumption-propagated; a defined class's `∀R.K` conjunct lowers to the SAME
    /// key. Told monotonicity edges `ForallAtomicKey(R,K) ⊑ ForallAtomicKey(R,L)` for
    /// `K ⊑ L` give `∀R.K ⊑ ∀R.L` (sound, non-inverse). Keyed on `(R, K)` identity.
    forall_atomic_key_by_role: HashMap<(RoleId, ClassId), ClassId>,
    /// Stable synthetic ⊤-witness class per role, used as the fact target for a
    /// `∃R.⊤` existential (`ObjectSomeValuesFrom(R, owl:Thing)` on the RHS). ⊤ has
    /// no `atomic_or_tseitin_body` representation, so `A ⊑ ∃R.⊤` previously created
    /// no fact — A never got an R-marker, so the domain rule (`∃R.⊤ ⊑ C`, i.e.
    /// domain(R)=C) never fired on A. Keyed per role so all `∃R.⊤` facts share one
    /// witness (they mean the same thing).
    ///
    /// **Meaning: the set of `R`-successors, `∃R⁻.⊤`** (#435). Every told fact,
    /// weakened fact and `MinKey` targeting it is true under that reading, and so
    /// are its told subsumers: [`top_witness_subsumers`] gives it
    /// `effective_ranges(R)` (every `R`-successor is in every range of `R` and its
    /// super-roles) and every `⊤ ⊑ C`. It was subsumer-less before #435, so
    /// `X ⊑ ∃R.⊤`, `Range(R, F)`, `∃R.F ⊑ W` missed `X ⊑ W` under a pure-EL
    /// completeness claim.
    ///
    /// Never use it as a domain head: that is [`Self::introduce_top_marker`]'s
    /// `T_R` (`∃R.⊤`), a different class. `∃S.TW_S ⊑ M` triggers exist (the
    /// two-way markers and `MinKey`s over the witness), so a user class made
    /// `⊑ TW_S` by a domain rule would fire them on `∃S.∃S.⊤` — unsound.
    top_witness_by_role: HashMap<RoleId, ClassId>,
    /// #436: the per-role ⊤-marker `T_R ≡ ∃R.⊤` for a ⊤ filler in TRIGGER position
    /// (`∃r.∃R.⊤ ⊑ W`, an And-LHS operand `∃R.⊤`). Registered once as a domain
    /// head (`role_domains[R] += T_R`, i.e. `∃R.⊤ ⊑ T_R`), so ANY `R`-successor,
    /// whatever its filler and through sub-roles, makes its source `⊑ T_R`. A fact
    /// lowering would wait on the witness `TW_R` and fire only on facts targeting
    /// it. Sound as a one-way trigger marker: every model extends with
    /// `T_Rᴵ := (∃R.⊤)ᴵ`. It gets no subsumers or facts of its own. Inside a deeper
    /// trigger (`∃r.∃s.∃R.⊤ ⊑ W`) it can be the body of an enclosing two-way marker
    /// `M ≡ ∃s.T_R`, which stays correct under the same reading. Distinct from
    /// `top_witness_by_role` by construction.
    top_marker_by_role: HashMap<RoleId, ClassId>,
    /// Stable opaque synthetic standing in for a **provably-empty** existential
    /// filler (`∃r.⊥`, `∃r.(A ⊓ ⊥)`, `∃r.∃s.⊥`, …). Allocated lazily by
    /// [`TseitinAllocator::introduce_bot_key`], which also registers it once in
    /// [`ElRules::directly_unsat`]; the existing unsat propagation then marks
    /// every class that reaches it. See [`el_bot_filler_enabled`].
    bot_key: Option<ClassId>,
    /// #444/#445: the shared ⊤ key `K⊤`, read as the whole domain. A ⊤-LHS GCI
    /// `⊤ ⊑ D` with a non-atomic conjunct lowers as `K⊤ ⊑ D` through
    /// [`lower_atomic_sub`], and `K⊤` sits in `top_subsumers`, so `seed`'s broadcast
    /// makes every class `⊑ K⊤`. Allocated lazily by
    /// [`TseitinAllocator::introduce_top_key`].
    top_key: Option<ClassId>,
}

impl TseitinAllocator {
    fn new(num_original_classes: usize) -> Self {
        Self {
            next_id: u32::try_from(num_original_classes).expect("class count fits in u32"),
            first_synthetic: u32::try_from(num_original_classes).expect("class count fits in u32"),
            by_body: HashMap::new(),
            by_existential: HashMap::new(),
            by_union_existential: HashMap::new(),
            nominal_by_ind: HashMap::new(),
            quiet_nominals: HashSet::new(),
            max_key_by_role: HashMap::new(),
            min_key_by: HashMap::new(),
            inv_exists_key_by: HashMap::new(),
            forall_key_by_role: HashMap::new(),
            forall_atomic_key_by_role: HashMap::new(),
            top_witness_by_role: HashMap::new(),
            top_marker_by_role: HashMap::new(),
            bot_key: None,
            top_key: None,
        }
    }

    /// Get-or-allocate the opaque synthetic for a provably-empty existential
    /// filler, registering it in `rules.directly_unsat` on first allocation.
    /// See [`el_bot_filler_enabled`] for the soundness argument.
    fn introduce_bot_key(&mut self, rules: &mut ElRules) -> ClassId {
        if let Some(existing) = self.bot_key {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.bot_key = Some(synthetic);
        rules.directly_unsat.push(synthetic);
        synthetic
    }

    /// #444/#445: get-or-allocate the shared ⊤ key, registering it once in
    /// [`ElRules::top_subsumers`]. See `top_key`.
    fn introduce_top_key(&mut self, rules: &mut ElRules) -> ClassId {
        if let Some(existing) = self.top_key {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.top_key = Some(synthetic);
        rules.top_subsumers.push(synthetic);
        synthetic
    }

    /// Get-or-allocate the per-role ⊤-witness synthetic for `∃R.⊤`. See
    /// `top_witness_by_role`.
    fn introduce_top_witness(&mut self, role: RoleId) -> ClassId {
        if let Some(&existing) = self.top_witness_by_role.get(&role) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.top_witness_by_role.insert(role, synthetic);
        synthetic
    }

    /// #436: get-or-allocate the trigger-position ⊤-marker `T_R ≡ ∃R.⊤`, registering
    /// it once as a domain head of `R`. See `top_marker_by_role`.
    fn introduce_top_marker(&mut self, role: RoleId, rules: &mut ElRules) -> ClassId {
        if let Some(&existing) = self.top_marker_by_role.get(&role) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.top_marker_by_role.insert(role, synthetic);
        rules.role_domains.entry(role).or_default().push(synthetic);
        synthetic
    }

    /// SP-B2b: get-or-allocate the opaque synthetic class for `∀R.Atomic(K)`.
    /// Keyed on `(R, K)`; mirror of `introduce_forall_key`.
    fn introduce_forall_atomic_key(&mut self, role: RoleId, k: ClassId) -> ClassId {
        if let Some(&existing) = self.forall_atomic_key_by_role.get(&(role, k)) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.forall_atomic_key_by_role.insert((role, k), synthetic);
        synthetic
    }

    /// #536: a fresh synthetic `X ≡ ∃r.N_b` for one negative object property
    /// assertion `¬r(a, b)` (see `seed_realize_abox`). Never shared: it is a head
    /// only, read by one conjunctive-unsat rule.
    fn introduce_negative_edge_key(&mut self) -> ClassId {
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        synthetic
    }

    /// Get-or-allocate the opaque synthetic atomic class standing in for
    /// the nominal `{ind}`. Sound: matching is by individual identity
    /// (structural), so `∃R.{a}` folds only against the same `a`.
    fn introduce_nominal(&mut self, ind: IndividualId) -> ClassId {
        self.quiet_nominals.remove(&ind);
        if let Some(&existing) = self.nominal_by_ind.get(&ind) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.nominal_by_ind.insert(ind, synthetic);
        synthetic
    }

    /// Like [`Self::introduce_nominal`], but a stand-in created here does not seed the
    /// nominal reach over the `ABox` unless some other use of `{a}` also introduces it.
    /// For `{a}` on either side of a class axiom (#302 item 3): on `ore_ont_15846` a
    /// single `Subset ≡ {x}` otherwise switched on `ABox` seeding over ~190k assertions
    /// (saturation 0.1 s → 22 s) for an identical answer.
    fn introduce_nominal_quiet(&mut self, ind: IndividualId) -> ClassId {
        if let Some(&existing) = self.nominal_by_ind.get(&ind) {
            return existing;
        }
        let key = self.introduce_nominal(ind);
        self.quiet_nominals.insert(ind);
        key
    }

    /// Whether some stand-in seeds the nominal reach (see `introduce_nominal_quiet`).
    fn has_reach_seeds(&self) -> bool {
        self.nominal_by_ind
            .keys()
            .any(|i| !self.quiet_nominals.contains(i))
    }

    /// Get-or-allocate the opaque synthetic class standing in for an
    /// unqualified `≤n R`. See `max_key_by_role`.
    fn introduce_max_key(&mut self, n: u32, role: RoleId) -> ClassId {
        if let Some(&existing) = self.max_key_by_role.get(&(n, role)) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.max_key_by_role.insert((n, role), synthetic);
        synthetic
    }

    /// Get-or-allocate the opaque synthetic class for `∀R.OneOf(S)`. `members`
    /// is sorted+deduped for a canonical key. See `forall_key_by_role`.
    fn introduce_forall_key(&mut self, role: RoleId, mut members: Vec<IndividualId>) -> ClassId {
        members.sort();
        members.dedup();
        if let Some(&existing) = self.forall_key_by_role.get(&(role, members.clone())) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.forall_key_by_role.insert((role, members), synthetic);
        synthetic
    }

    fn introduce(&mut self, mut body: Vec<ClassId>, rules: &mut ElRules) -> ClassId {
        body.sort();
        body.dedup();
        if let Some(&existing) = self.by_body.get(&body) {
            return existing;
        }
        let synthetic = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        for &b in &body {
            rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: synthetic,
                sup: b,
            });
        }
        rules.conjunctive_triggers.push(ConjunctiveTrigger {
            bodies: body.clone(),
            head: synthetic,
        });
        self.by_body.insert(body, synthetic);
        synthetic
    }

    /// Allocate (or reuse) a one-way marker class `F` for `∃R.B` used
    /// inside an LHS conjunction. Emits the trigger `∃R.B ⊑ F`. **Does
    /// not** emit the reverse `F ⊑ ∃R.B`: F is a marker meaning "has an
    /// R-edge to a B", not equivalent to the existential.
    fn introduce_existential_marker(
        &mut self,
        role: RoleId,
        body: ClassId,
        rules: &mut ElRules,
    ) -> ClassId {
        if let Some(&existing) = self.by_existential.get(&(role, body)) {
            return existing;
        }
        let marker = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        rules.existential_triggers.push(ExistentialTrigger {
            role,
            body,
            head: marker,
        });
        self.by_existential.insert((role, body), marker);
        marker
    }

    /// Get-or-allocate a FRESH synthetic marker for a *disjunctive*
    /// existential body `∃R.(C1 ⊔ … ⊔ Cn)` appearing as an LHS conjunct.
    /// Emits `∃R.Ci ⊑ marker` for every alternative, so any single
    /// alternative satisfies the marker (sound: `∃R.Ci ⊑ ∃R.(C1 ⊔ … ⊔ Cn)`).
    ///
    /// CRITICAL — soundness: the marker is allocated in `by_union_existential`,
    /// a namespace DISJOINT from the singleton `by_existential` markers. It must
    /// never coincide with a singleton `∃R.Ci` marker: doing so (the prior bug)
    /// added the other alternatives' triggers onto a singleton marker that
    /// genuine `X ≡ ∃R.Ci ⊓ …` axioms also key on, so a class carrying only
    /// `∃R.Cj` spuriously gained the `∃R.Ci` marker and the unentailed
    /// subsumption `…∃R.Cj… ⊑ …∃R.Ci…` was derived. Memoized by
    /// `(role, sorted alternatives)` so identical unions still share one marker.
    fn introduce_union_existential_marker(
        &mut self,
        role: RoleId,
        mut body_ids: Vec<ClassId>,
        rules: &mut ElRules,
    ) -> ClassId {
        body_ids.sort_unstable();
        body_ids.dedup();
        if let Some(&existing) = self.by_union_existential.get(&(role, body_ids.clone())) {
            return existing;
        }
        let marker = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        for &body in &body_ids {
            rules.existential_triggers.push(ExistentialTrigger {
                role,
                body,
                head: marker,
            });
        }
        self.by_union_existential.insert((role, body_ids), marker);
        marker
    }

    /// Like `introduce_existential_marker`, but ALSO emits the
    /// existential fact `(marker, role, body)` so the marker
    /// behaves equivalent to `∃R.B` in the closure — not just
    /// one-way.
    ///
    /// Used by `atomic_classes_with_existential_markers` where the
    /// marker is consumed as a body operand inside a Tseitin
    /// synthetic that requires full equivalence semantics: the
    /// outer synthetic's closure needs to drive CR5/CR9 propagation
    /// through the inner existential (e.g., sub-property + sub-class
    /// chains through the inner existential), which requires the marker
    /// to have an existential fact about itself.
    ///
    /// LHS-trigger call sites (where the marker semantics ARE
    /// correctly asymmetric — "X has an R-edge to a B" without
    /// also asserting "F has an R-witness in B") continue to use
    /// `introduce_existential_marker`.
    ///
    /// Soundness: the marker is defined by the surrounding Tseitin
    /// synthetic to be ≡ `∃R.B`, so the new fact `(F, R, B)` is just
    /// the definition restated. See `docs/phase2b-trace.md`.
    fn introduce_equivalent_existential_marker(
        &mut self,
        role: RoleId,
        body: ClassId,
        rules: &mut ElRules,
    ) -> ClassId {
        let marker = self.introduce_existential_marker(role, body, rules);
        rules.existential_facts.push(ExistentialFact {
            sub: marker,
            role,
            target: body,
        });
        marker
    }

    /// Get-or-allocate the opaque class standing in for `≥n R.B` (`n ≥ 2`) inside a body.
    ///
    /// The body lowerings used to read `≥n R.B` as the equivalent `∃R.B` marker. That is
    /// sound where the concept is asserted (a weaker fact) and UNSOUND in a trigger body, a
    /// sufficient condition: `H ≡ ∃r.(≥2 s.X)` fired on `Y ⊑ ∃r.∃s.X`, and `classify`
    /// reported `Y ⊑ H`, which Konclude and `HermiT` refute. The key is derived only where
    /// `≥n R.B` itself is asserted (or inherited through subsumption), so a trigger on it fires
    /// only on the same restriction. `Key ⊑ ∃R.B` keeps every consequence the old
    /// under-approximation gave an asserted `≥n`.
    /// Get-or-allocate `InvExKey(S, E)`, the opaque class standing for `∃S⁻.E`. It is
    /// derived only where `∃S⁻.E` is asserted or by the nominal rule in `process_fact`.
    fn introduce_inverse_exists_key(&mut self, role: RoleId, body: ClassId) -> ClassId {
        if let Some(&existing) = self.inv_exists_key_by.get(&(role, body)) {
            return existing;
        }
        let key = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.inv_exists_key_by.insert((role, body), key);
        key
    }

    fn introduce_min_key(
        &mut self,
        n: u32,
        role: RoleId,
        body: ClassId,
        rules: &mut ElRules,
    ) -> ClassId {
        if let Some(&existing) = self.min_key_by.get(&(n, role, body)) {
            return existing;
        }
        let key = ClassId::new(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("synthetic id overflow");
        self.min_key_by.insert((n, role, body), key);
        let exists = self.introduce_equivalent_existential_marker(role, body, rules);
        rules.atomic_subsumptions.push(AtomicSubsumption {
            sub: key,
            sup: exists,
        });
        key
    }
}

/// Wrapper around `collect_el_rules` that optionally builds a `ProofTrace`
/// with axiom provenance tables filled in. When `record_proofs` is false, returns
/// `(rules, tseitin, total_classes, None)` at zero extra cost.
fn collect_el_rules_with_provenance(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
    record_proofs: bool,
    unions: &inverse::unions::Unions,
) -> (ElRules, TseitinAllocator, usize, Option<ProofTrace>) {
    let inverse = (!record_proofs && sat_contexts_enabled()).then_some(unions);
    let (rules, tseitin, total_classes) = collect_el_rules_with(internal, role_super, inverse);
    if !record_proofs {
        return (rules, tseitin, total_classes, None);
    }

    // Build provenance tables by re-scanning `internal.axioms` and matching
    // the rule entries that were produced.
    //
    // Strategy: re-walk axioms in the same order as `collect_el_rules` and
    // track `before`/`after` counts to assign ranges of rule slots to their
    // source axiom.  This is the same range-snapshotting pattern used in
    // `introduce_runtime_synthetic`.
    //
    // We need parallel provenance Vecs of the same length as each rule Vec.

    let num_atomic = rules.atomic_subsumptions.len();
    let num_conj = rules.conjunctive_triggers.len();
    let num_conj_unsat = rules.conjunctive_unsat.len();
    let num_facts = rules.existential_facts.len();
    let num_trigs = rules.existential_triggers.len();
    let num_disjt = rules.disjoint_pairs.len();
    let num_chain = rules.chain_axioms.len();
    let num_unsat = rules.directly_unsat.len();

    let mut atomic_sub_axiom: Vec<Option<usize>> = vec![None; num_atomic];
    let mut conjunctive_trigger_axiom: Vec<Option<usize>> = vec![None; num_conj];
    let mut conjunctive_unsat_axiom: Vec<Option<usize>> = vec![None; num_conj_unsat];
    let mut existential_fact_axiom: Vec<Option<usize>> = vec![None; num_facts];
    let mut existential_trigger_axiom: Vec<Option<usize>> = vec![None; num_trigs];
    let mut disjoint_pair_axiom: Vec<Option<usize>> = vec![None; num_disjt];
    let mut chain_axiom_axiom: Vec<Option<usize>> = vec![None; num_chain];
    let mut directly_unsat_axiom: Vec<Option<usize>> = vec![None; num_unsat];
    let mut domain_axiom_refs: Vec<(RoleId, ClassId, usize)> = Vec::new();
    let mut functional_role_axiom: HashMap<RoleId, usize> = HashMap::new();

    // We re-simulate the axiom-to-rule mapping by tracking counters.
    // Simulated counters for Pass 1 (DisjointClasses, Domain, Chain, Transitive):
    let mut disjt_cur = 0usize;
    let mut chain_cur = 0usize;

    // Pass 1 (same order as collect_el_rules Pass 1):
    for (ax_idx, ax) in internal.axioms.iter().enumerate() {
        match ax {
            Axiom::DisjointClasses(members) | Axiom::DisjointUnion { members, .. } => {
                let atomics: Vec<ClassId> = members
                    .iter()
                    .filter_map(|c| match internal.concepts.get(*c) {
                        ConceptExpr::Atomic(id) => Some(*id),
                        _ => None,
                    })
                    .collect();
                let count = atomics.len() * atomics.len().saturating_sub(1) / 2;
                for slot in disjt_cur..disjt_cur + count {
                    if let Some(entry) = disjoint_pair_axiom.get_mut(slot) {
                        *entry = Some(ax_idx);
                    }
                }
                disjt_cur += count;
            }
            // Mirror the real Pass 1 domain arm's decomposition exactly (#118): a
            // conjunctive filler now contributes each atomic conjunct it decomposes
            // into (#119, possibly a strict subset), not just a single fully-atomic
            // filler — one provenance entry per conjunct so `prove` can attribute a
            // conjunctive-domain-derived subsumption to this axiom.
            Axiom::ObjectPropertyDomain { role, domain }
                if constrains_sources(Side::Domain, *role) =>
            {
                for id in atomic_conjuncts(&internal.concepts, *domain) {
                    domain_axiom_refs.push((role.role_id(), id, ax_idx));
                }
            }
            // `Range(r⁻, C) ≡ Domain(r, C)` (#125), so an INVERSE range also feeds
            // `role_domains` and needs the same attribution — without this the
            // `Domain(sub)` step it licenses prints with an EMPTY `axiom_refs`.
            Axiom::ObjectPropertyRange { role, range }
                if constrains_sources(Side::Range, *role) =>
            {
                for id in atomic_conjuncts(&internal.concepts, *range) {
                    domain_axiom_refs.push((role.role_id(), id, ax_idx));
                }
            }
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } if parts.len() == 2
                && !parts[0].is_inverse()
                && !parts[1].is_inverse()
                && !sup.is_inverse() =>
            {
                if let Some(entry) = chain_axiom_axiom.get_mut(chain_cur) {
                    *entry = Some(ax_idx);
                }
                chain_cur += 1;
            }
            Axiom::TransitiveRole(role) if !role.is_inverse() => {
                if let Some(entry) = chain_axiom_axiom.get_mut(chain_cur) {
                    *entry = Some(ax_idx);
                }
                chain_cur += 1;
            }
            Axiom::FunctionalRole(role) if !role.is_inverse() => {
                functional_role_axiom.insert(role.role_id(), ax_idx);
            }
            _ => {}
        }
    }

    // Pass 2: SubClassOf / EquivalentClasses — atomic_sub, existential_fact,
    // conjunctive_trigger, existential_trigger, directly_unsat.
    // We simulate lower_sub_class_of by counting, not re-running.
    // Use the counts from the already-built rules to attribute by axiom.
    //
    // Because lower_sub_class_of processes axioms in source order and appends
    // to the rule Vecs, the range [before..after] for each axiom is
    // monotonically increasing. We track cursors per Vec.
    let num_classes = internal.vocabulary.num_classes();
    // `tseitin.next_id` is used only to verify total_classes; no action needed here.
    let mut atomic_cur = 0usize;
    let mut conj_cur = 0usize;
    let mut conj_unsat_cur = 0usize;
    let mut facts_cur = 0usize;
    let mut trigs_cur = 0usize;
    let mut unsat_cur = 0usize;

    // We need a minimal simulation of what lower_sub_class_of does to know
    // how many rule slots each axiom produced. Rather than fully re-running,
    // we build a mini-version that counts only.
    //
    // For simplicity: run collect_el_rules a SECOND time on each individual
    // axiom (we already have the results, so we just need to attribute them).
    // This is O(n_axioms * rules_per_axiom) and only happens when record_proofs=true.
    {
        use std::collections::HashMap as SMap;
        let mut mini_rules = ElRules {
            roles_with_values: rules.roles_with_values.clone(),
            ..ElRules::default()
        };
        let mut mini_tseitin = TseitinAllocator::new(num_classes);
        // Pass 1 mini: range (needed for effective_ranges) and, since #84, the
        // length-2 chain axioms `chain_ranges` is keyed on. Both must mirror the
        // real Pass 1 exactly — this pass re-runs the lowering purely to
        // ATTRIBUTE each derived rule to its axiom, so any divergence here shows
        // up as a wrong or missing proof rather than a wrong answer.
        for ax in &internal.axioms {
            match ax {
                Axiom::ObjectPropertyRange { role, range }
                    if !constrains_sources(Side::Range, *role) =>
                {
                    // Mirror the real Pass 1 range arm's decomposition exactly
                    // (#118) — a conjunctive filler contributes each atomic
                    // conjunct it decomposes into (#119, possibly a strict
                    // subset), same as `atomic_conjuncts` at the real Pass 1 site.
                    // This feeds `mini_effective`/`mini_chain_ranges`, which
                    // `lower_sub_class_of`'s per-axiom rule-slot delta cursors
                    // below rely on staying byte-for-byte aligned with the real
                    // Pass 1 — a silent divergence here mis-attributes every
                    // LATER axiom's proof, not just this one's.
                    let ids = atomic_conjuncts(&internal.concepts, *range);
                    if !ids.is_empty() {
                        mini_rules
                            .role_ranges
                            .entry(role.role_id())
                            .or_default()
                            .extend(ids);
                    }
                }
                // `Domain(r⁻, C) ≡ Range(r, C)` (#125): an inverse DOMAIN
                // contributes a RANGE, so it must enter this simulation too.
                // Omitting it does not merely blank one node's `axiom_refs` — it
                // shifts every later axiom's rule-slot cursor, so proofs get cited
                // to the WRONG axiom, which looks correct and is worse.
                Axiom::ObjectPropertyDomain { role, domain }
                    if !constrains_sources(Side::Domain, *role) =>
                {
                    let ids = atomic_conjuncts(&internal.concepts, *domain);
                    if !ids.is_empty() {
                        mini_rules
                            .role_ranges
                            .entry(role.role_id())
                            .or_default()
                            .extend(ids);
                    }
                }
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Chain(parts),
                    sup,
                } if parts.len() == 2
                    && !parts[0].is_inverse()
                    && !parts[1].is_inverse()
                    && !sup.is_inverse() =>
                {
                    mini_rules.chain_axioms.push((
                        parts[0].role_id(),
                        parts[1].role_id(),
                        sup.role_id(),
                    ));
                }
                Axiom::TransitiveRole(role) if !role.is_inverse() => {
                    let r = role.role_id();
                    mini_rules.chain_axioms.push((r, r, r));
                }
                _ => {}
            }
        }
        let mut mini_effective: SMap<RoleId, Vec<ClassId>> = SMap::new();
        for (&r, supers) in role_super {
            let mut union: Vec<ClassId> = supers
                .iter()
                .flat_map(|s| mini_rules.role_ranges.get(s).into_iter().flatten().copied())
                .collect();
            union.sort();
            union.dedup();
            if !union.is_empty() {
                mini_effective.insert(r, union);
            }
        }
        let mut mini_chain_ranges: SMap<(RoleId, RoleId), Vec<ClassId>> = SMap::new();
        for &(r1, r2, sup) in &mini_rules.chain_axioms {
            if let Some(rs) = mini_effective.get(&sup) {
                let e: &mut Vec<ClassId> = mini_chain_ranges.entry((r1, r2)).or_default();
                e.extend_from_slice(rs);
                e.sort_unstable_by_key(|c| c.index());
                e.dedup();
            }
        }
        let mini_chain_ranges = &mini_chain_ranges;
        for (ax_idx, ax) in internal.axioms.iter().enumerate() {
            match ax {
                Axiom::SubClassOf { sub, sup } => {
                    let b_a = mini_rules.atomic_subsumptions.len();
                    let b_c = mini_rules.conjunctive_triggers.len();
                    let b_cu = mini_rules.conjunctive_unsat.len();
                    let b_f = mini_rules.existential_facts.len();
                    let b_t = mini_rules.existential_triggers.len();
                    let b_u = mini_rules.directly_unsat.len();
                    lower_sub_class_of(
                        *sub,
                        *sup,
                        &internal.concepts,
                        &mut mini_rules,
                        &mut mini_tseitin,
                        &mini_effective,
                        mini_chain_ranges,
                    );
                    let a_a = mini_rules.atomic_subsumptions.len();
                    let a_c = mini_rules.conjunctive_triggers.len();
                    let a_cu = mini_rules.conjunctive_unsat.len();
                    let a_f = mini_rules.existential_facts.len();
                    let a_t = mini_rules.existential_triggers.len();
                    let a_u = mini_rules.directly_unsat.len();
                    atomic_sub_axiom[atomic_cur..atomic_cur + (a_a - b_a)].fill(Some(ax_idx));
                    atomic_cur += a_a - b_a;
                    conjunctive_trigger_axiom[conj_cur..conj_cur + (a_c - b_c)].fill(Some(ax_idx));
                    conj_cur += a_c - b_c;
                    conjunctive_unsat_axiom[conj_unsat_cur..conj_unsat_cur + (a_cu - b_cu)]
                        .fill(Some(ax_idx));
                    conj_unsat_cur += a_cu - b_cu;
                    existential_fact_axiom[facts_cur..facts_cur + (a_f - b_f)].fill(Some(ax_idx));
                    facts_cur += a_f - b_f;
                    existential_trigger_axiom[trigs_cur..trigs_cur + (a_t - b_t)]
                        .fill(Some(ax_idx));
                    trigs_cur += a_t - b_t;
                    directly_unsat_axiom[unsat_cur..unsat_cur + (a_u - b_u)].fill(Some(ax_idx));
                    unsat_cur += a_u - b_u;
                }
                Axiom::EquivalentClasses(members) => {
                    for i in 0..members.len() {
                        for j in 0..members.len() {
                            if i != j {
                                let b_a = mini_rules.atomic_subsumptions.len();
                                let b_c = mini_rules.conjunctive_triggers.len();
                                let b_cu = mini_rules.conjunctive_unsat.len();
                                let b_f = mini_rules.existential_facts.len();
                                let b_t = mini_rules.existential_triggers.len();
                                let b_u = mini_rules.directly_unsat.len();
                                lower_sub_class_of(
                                    members[i],
                                    members[j],
                                    &internal.concepts,
                                    &mut mini_rules,
                                    &mut mini_tseitin,
                                    &mini_effective,
                                    mini_chain_ranges,
                                );
                                let a_a = mini_rules.atomic_subsumptions.len();
                                let a_c = mini_rules.conjunctive_triggers.len();
                                let a_cu = mini_rules.conjunctive_unsat.len();
                                let a_f = mini_rules.existential_facts.len();
                                let a_t = mini_rules.existential_triggers.len();
                                let a_u = mini_rules.directly_unsat.len();
                                atomic_sub_axiom[atomic_cur..atomic_cur + (a_a - b_a)]
                                    .fill(Some(ax_idx));
                                atomic_cur += a_a - b_a;
                                conjunctive_trigger_axiom[conj_cur..conj_cur + (a_c - b_c)]
                                    .fill(Some(ax_idx));
                                conj_cur += a_c - b_c;
                                conjunctive_unsat_axiom
                                    [conj_unsat_cur..conj_unsat_cur + (a_cu - b_cu)]
                                    .fill(Some(ax_idx));
                                conj_unsat_cur += a_cu - b_cu;
                                existential_fact_axiom[facts_cur..facts_cur + (a_f - b_f)]
                                    .fill(Some(ax_idx));
                                facts_cur += a_f - b_f;
                                existential_trigger_axiom[trigs_cur..trigs_cur + (a_t - b_t)]
                                    .fill(Some(ax_idx));
                                trigs_cur += a_t - b_t;
                                directly_unsat_axiom[unsat_cur..unsat_cur + (a_u - b_u)]
                                    .fill(Some(ax_idx));
                                unsat_cur += a_u - b_u;
                            }
                        }
                    }
                }
                Axiom::DisjointUnion { class, members } => {
                    let b_a = mini_rules.atomic_subsumptions.len();
                    lower_disjoint_union(*class, members, &internal.concepts, &mut mini_rules);
                    let n = mini_rules.atomic_subsumptions.len() - b_a;
                    atomic_sub_axiom[atomic_cur..atomic_cur + n].fill(Some(ax_idx));
                    atomic_cur += n;
                }
                _ => {}
            }
        }
    }

    // Build synthetic_defs from the tseitin allocator maps so rendering can
    // expand synthetic class ids into their defining expressions.
    let mut synthetic_defs: HashMap<ClassId, proof::SyntheticDef> = HashMap::new();
    // Tseitin conjunctions: F ≡ B₁ ⊓ … ⊓ Bₙ
    for (body_vec, &synthetic) in &tseitin.by_body {
        synthetic_defs.insert(
            synthetic,
            proof::SyntheticDef::TseitinConj(body_vec.clone()),
        );
    }
    // Existential markers (one-way: ∃R.B ⊑ M, or two-way: M ≡ ∃R.B).
    // `by_existential` keyed by (role, body) → marker. Check whether the
    // marker also has an existential fact (body, role) which would make it
    // equivalent; otherwise it's one-way.
    for (&(role, body), &marker) in &tseitin.by_existential {
        // Determine if this marker has an equivalent existential fact
        // (i.e. `introduce_equivalent_existential_marker` was used).
        let is_equiv = rules
            .existential_facts
            .iter()
            .any(|f| f.sub == marker && f.role == role && f.target == body);
        let def = if is_equiv {
            proof::SyntheticDef::ExistMarkerEquiv { role, body }
        } else {
            proof::SyntheticDef::ExistMarkerOneWay { role, body }
        };
        synthetic_defs.insert(marker, def);
    }
    // #435/#436: the ⊤-witness `TW_R` (the `R`-successors, `∃R⁻.⊤`) and the
    // trigger-position ⊤-marker `T_R ≡ ∃R.⊤`.
    for (&role, &witness) in &tseitin.top_witness_by_role {
        synthetic_defs.insert(witness, proof::SyntheticDef::TopWitness { role });
    }
    for (&role, &marker) in &tseitin.top_marker_by_role {
        synthetic_defs.insert(marker, proof::SyntheticDef::TopMarker { role });
    }
    // #444/#445: the shared ⊤ key `K⊤`, the whole domain.
    if let Some(top_key) = tseitin.top_key {
        synthetic_defs.insert(top_key, proof::SyntheticDef::TopKey);
    }
    // Nominal keys: NomKey(ind) → stand-in for {ind}
    for (&ind, &nomkey) in &tseitin.nominal_by_ind {
        synthetic_defs.insert(nomkey, proof::SyntheticDef::NominalKey(ind));
    }
    // MaxKey: MaxKey(n, role) → stand-in for ≤n R
    for (&(n, role), &key) in &tseitin.max_key_by_role {
        synthetic_defs.insert(key, proof::SyntheticDef::MaxKey { n, role });
    }
    // MinKey: MinKey(n, role, B) → stand-in for ≥n role.B (n ≥ 2)
    for (&(n, role, body), &key) in &tseitin.min_key_by {
        synthetic_defs.insert(key, proof::SyntheticDef::MinKey { n, role, body });
    }
    // ForallKey: ForallKey(role, S) → stand-in for ∀role.OneOf(S)
    for ((role, members), &key) in &tseitin.forall_key_by_role {
        synthetic_defs.insert(
            key,
            proof::SyntheticDef::ForallKey {
                role: *role,
                members: members.clone(),
            },
        );
    }

    // ForallAtomicKey: ForallAtomicKey(role, F) → stand-in for ∀role.F
    for (&(role, filler), &key) in &tseitin.forall_atomic_key_by_role {
        synthetic_defs.insert(key, proof::SyntheticDef::ForallAtomicKey { role, filler });
    }

    for &(j, i) in &rules.late_fact_axiom {
        if let Some(slot) = existential_fact_axiom.get_mut(j)
            && slot.is_none()
        {
            *slot = Some(i);
        }
    }
    for &(j, i) in &rules.late_sub_axiom {
        if let Some(slot) = atomic_sub_axiom.get_mut(j)
            && slot.is_none()
        {
            *slot = Some(i);
        }
    }

    let role_edges = proof::signed_role_edges(internal);
    let existential_trigger_extra = inverse_trigger_provenance(
        internal,
        &rules,
        &tseitin,
        &existential_trigger_axiom,
        &atomic_sub_axiom,
        &role_edges,
    );

    let trace = ProofTrace {
        steps: HashMap::new(),
        synthetic_defs,
        atomic_sub_axiom,
        existential_fact_axiom,
        conjunctive_trigger_axiom,
        conjunctive_unsat_axiom,
        existential_trigger_axiom,
        disjoint_pair_axiom,
        chain_axiom_axiom,
        directly_unsat_axiom,
        domain_axiom_refs,
        functional_role_axiom,
        merge_contributors: HashMap::new(),
        abox_path: HashMap::new(),
        existential_trigger_extra,
        role_edges,
    };

    (rules, tseitin, total_classes, Some(trace))
}

/// SP-B2b: for direct K ⊑ L, add ∀R.K ⊑ ∀R.L when both keys exist.
/// Saturation supplies transitivity. Only the original edges participate here.
fn add_forall_monotonicity_edges(
    direct: &mut Vec<AtomicSubsumption>,
    keys: &HashMap<(RoleId, ClassId), ClassId>,
) {
    if keys.is_empty() || direct.is_empty() {
        return;
    }
    // A chain encoding can introduce many thousands of universal keys. Group
    // them once, preserving the old scan's encounter order within each filler.
    let mut by_filler: HashMap<ClassId, Vec<(RoleId, ClassId)>> = HashMap::new();
    for (&(role, filler), &key) in keys {
        by_filler.entry(filler).or_default().push((role, key));
    }

    let mut edges = Vec::new();
    for &AtomicSubsumption { sub, sup } in direct.iter() {
        if sub == sup {
            continue;
        }
        if let Some(bucket) = by_filler.get(&sub) {
            for &(role, source) in bucket {
                if let Some(&target) = keys.get(&(role, sup)) {
                    edges.push(AtomicSubsumption {
                        sub: source,
                        sup: target,
                    });
                }
            }
        }
    }
    direct.extend(edges);
}

fn collect_el_rules(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
) -> (ElRules, TseitinAllocator, usize) {
    collect_el_rules_with(internal, role_super, None)
}

/// [`collect_el_rules`]; `inverse` adds the rules of `RUSTDL_SAT_INVERSE`, and has the unions
/// for `RUSTDL_SAT_UNION`.
fn collect_el_rules_with(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
    inverse: Option<&inverse::unions::Unions>,
) -> (ElRules, TseitinAllocator, usize) {
    let mut rules = ElRules {
        roles_with_values: roles_with_values(internal, role_super),
        ..ElRules::default()
    };
    let mut tseitin = TseitinAllocator::new(internal.vocabulary.num_classes());
    // Pass 1: metadata that the SubClassOf lowering needs to see — in
    // particular `role_ranges`, used below to fold range constraints
    // into RHS existential bodies via Tseitin synthetics.
    for (ax_idx, ax) in internal.axioms.iter().enumerate() {
        unlowered::set_axiom(ax_idx);
        match ax {
            Axiom::DisjointClasses(members) | Axiom::DisjointUnion { members, .. } => {
                let atomics: Vec<ClassId> = members
                    .iter()
                    .filter_map(|c| {
                        if let ConceptExpr::Atomic(id) = internal.concepts.get(*c) {
                            Some(*id)
                        } else {
                            unlowered::note("disjoint-nonatomic-member", *c);
                            None
                        }
                    })
                    .collect();
                for i in 0..atomics.len() {
                    for j in (i + 1)..atomics.len() {
                        rules.disjoint_pairs.push((atomics[i], atomics[j]));
                    }
                }
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                lower_domain_or_range(*role, *domain, Side::Domain, &internal.concepts, &mut rules);
            }
            Axiom::ObjectPropertyRange { role, range } => {
                lower_domain_or_range(*role, *range, Side::Range, &internal.concepts, &mut rules);
            }
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } if parts.len() == 2
                && !parts[0].is_inverse()
                && !parts[1].is_inverse()
                && !sup.is_inverse() =>
            {
                rules
                    .chain_axioms
                    .push((parts[0].role_id(), parts[1].role_id(), sup.role_id()));
            }
            Axiom::TransitiveRole(role) if !role.is_inverse() => {
                let r = role.role_id();
                rules.chain_axioms.push((r, r, r));
            }
            _ => {}
        }
    }
    // Build `effective_ranges[r]` = ⋃ { role_ranges[s] : r ⊑ s } using
    // the role-super closure. A range on a super-role applies to every
    // sub-role's successors (the witness of an r-existential is also
    // an s-successor when r ⊑ s, so it inherits Range(s) too).
    let mut effective_ranges: HashMap<RoleId, Vec<ClassId>> = HashMap::new();
    for (&r, supers) in role_super {
        let mut union: Vec<ClassId> = supers
            .iter()
            .flat_map(|s| rules.role_ranges.get(s).into_iter().flatten().copied())
            .collect();
        union.sort();
        union.dedup();
        if !union.is_empty() {
            effective_ranges.insert(r, union);
        }
    }
    // Issue #84: `chain_ranges[(a, b)]` = the effective ranges of every `sup`
    // declared as `a ∘ b ⊑ sup`. Consumed by `nested_extras`, which folds them
    // into the filler of a nested `∃a.∃b.X` — the one place the composed edge is
    // known to exist. Putting them in `effective_ranges[b]` instead would be
    // UNSOUND (a bare `b`-successor with no `a`-predecessor is not a
    // `sup`-successor), which is why this is a separate, pair-keyed table.
    //
    // Values come from `effective_ranges[sup]`, already closed over `sup`'s own
    // super-roles, so a range declared further up the hierarchy is picked up.
    let mut chain_ranges: HashMap<(RoleId, RoleId), Vec<ClassId>> = HashMap::new();
    for &(r1, r2, sup) in &rules.chain_axioms {
        if let Some(rs) = effective_ranges.get(&sup) {
            let e: &mut Vec<ClassId> = chain_ranges.entry((r1, r2)).or_default();
            e.extend_from_slice(rs);
            e.sort_unstable_by_key(|c| c.index());
            e.dedup();
        }
    }
    let chain_ranges = &chain_ranges;
    // Pass 2: lower SubClassOf / EquivalentClasses with effective_ranges
    // available so RHS existential bodies can be Tseitin-folded with
    // their role's range constraint.
    for (ax_idx, ax) in internal.axioms.iter().enumerate() {
        unlowered::set_axiom(ax_idx);
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                lower_sub_class_of(
                    *sub,
                    *sup,
                    &internal.concepts,
                    &mut rules,
                    &mut tseitin,
                    &effective_ranges,
                    chain_ranges,
                );
            }
            Axiom::EquivalentClasses(members) => {
                // Decompose pairwise as mutual `SubClassOf` and route
                // each direction through `lower_sub_class_of`. That
                // handles compound members (e.g. `Test ≡ ∃r.(A⊓B)`)
                // through the same path that processes told
                // SubClassOf axioms, including the Tseitin allocator
                // for compound existential bodies.
                for i in 0..members.len() {
                    for j in 0..members.len() {
                        if i != j {
                            lower_sub_class_of(
                                members[i],
                                members[j],
                                &internal.concepts,
                                &mut rules,
                                &mut tseitin,
                                &effective_ranges,
                                chain_ranges,
                            );
                        }
                    }
                }
            }
            Axiom::DisjointUnion { class, members } => {
                lower_disjoint_union(*class, members, &internal.concepts, &mut rules);
            }
            _ => {}
        }
    }

    // Nominal/ABox transitive propagation (wine region cluster).
    // Allocates NomKeys for ABox individuals, so it must run before
    // `total_classes` is captured.
    //
    // GATE (2026-07-18): only run this if the TBox actually uses a nominal
    // (`∃R.{a}` / `ObjectHasValue` / `ObjectOneOf`), which — since it is the
    // only source of a TBox nominal — is exactly the case where
    // `tseitin.nominal_by_ind` is non-empty at this point (TBox nominals are
    // introduced during the axiom loop above; ABox NomKeys are introduced only
    // *by* this function). `abox_nominal_reach` is consulted only when a
    // processed fact TARGETS a NomKey, which cannot happen without a TBox
    // nominal — so when there is none, this pass is provably inert and merely
    // allocates a NomKey per ABox individual, inflating `num_total_classes` and
    // the O(num_total_classes²) subsumer matrix (ore_ont_3914: 570K GAZ
    // individuals ⇒ ~84 GB of dead matrix). Skipping is verdict-identical.
    if tseitin.has_reach_seeds() {
        build_abox_nominal_reach(internal, &mut tseitin, &mut rules);
    }
    if sat_nominal_edges_enabled() && tseitin.has_reach_seeds() {
        seed_nominal_abox_edges(internal, role_super, &mut tseitin, &mut rules);
    }
    // #302: a nominal individual's class assertion as the told `N_a ⊑ C`. Here, before the
    // key indexes and `total_classes`, because lowering `C` can mint synthetic classes.
    // The atomic-only pass below (`RUSTDL_NOMINAL_TYPING`) skips these assertions.
    if sat_nominal_complex_types_enabled()
        && std::env::var_os("RUSTDL_NOMINAL_TYPING").is_none_or(|v| v != "0" && !v.is_empty())
    {
        for (i, ax) in internal.axioms.iter().enumerate() {
            if let Axiom::ClassAssertion { class, individual } = ax
                && let Some(&nomkey) = tseitin.nominal_by_ind.get(individual)
                && !is_data_value_assertion(*class, internal)
            {
                unlowered::set_axiom(i);
                let (b_sub, b_fact) = (
                    rules.atomic_subsumptions.len(),
                    rules.existential_facts.len(),
                );
                lower_atomic_sub(
                    nomkey,
                    *class,
                    &internal.concepts,
                    &mut rules,
                    &mut tseitin,
                    &effective_ranges,
                    chain_ranges,
                );
                for j in b_sub..rules.atomic_subsumptions.len() {
                    rules.late_sub_axiom.push((j, i));
                }
                for j in b_fact..rules.existential_facts.len() {
                    rules.late_fact_axiom.push((j, i));
                }
            }
        }
    }

    // Cluster-B path (b) setup: index ForallKey targets by (role, member) and
    // build the NomKey→individual reverse, so `process_fact` can fire
    // `functional R + ∃R.{a}(a∈S) ⟹ C ⊑ ForallKey(R,S)`.
    for ((role, members), &key) in &tseitin.forall_key_by_role {
        for &a in members {
            rules
                .forall_key_targets
                .entry((*role, a))
                .or_default()
                .push(key);
        }
    }
    for (&ind, &nomkey) in &tseitin.nominal_by_ind {
        rules.nominal_to_ind.insert(nomkey, ind);
    }
    // #297: `DifferentIndividuals` makes two nominals' stand-ins distinct.
    if sat_distinct_min_enabled() && !tseitin.nominal_by_ind.is_empty() {
        for ax in &internal.axioms {
            if let Axiom::DifferentIndividuals(inds) = ax {
                let keys: Vec<ClassId> = inds
                    .iter()
                    .filter_map(|i| tseitin.nominal_by_ind.get(i).copied())
                    .collect();
                for (i, &a) in keys.iter().enumerate() {
                    for &b in &keys[i + 1..] {
                        if a != b {
                            rules.distinct_nominal_pairs.push((a, b));
                        }
                    }
                }
            }
        }
    }
    // #296: index the `∃S⁻.E` stand-ins by role and filler.
    for (&(role, body), &key) in &tseitin.inv_exists_key_by {
        rules
            .inv_exists_by_role
            .entry(role)
            .or_default()
            .push((body, key));
        rules.inv_exists_by_body.entry(body).or_default().push(key);
    }
    for v in rules.inv_exists_by_role.values_mut() {
        v.sort_unstable_by_key(|&(b, k)| (b.index(), k.index()));
    }
    for v in rules.inv_exists_by_body.values_mut() {
        v.sort_unstable_by_key(|k| k.index());
    }
    // Path (b) ≤1-driven variant: index the `MaxKey(1, R)` markers by role.
    for (&(n, role), &key) in &tseitin.max_key_by_role {
        if n == 1 {
            rules.max1_key_by_role.insert(role, key);
            rules.max1_role_by_key.insert(key, role);
        }
    }

    add_forall_monotonicity_edges(
        &mut rules.atomic_subsumptions,
        &tseitin.forall_atomic_key_by_role,
    );
    if sat_forall_keys_enabled() {
        let mut keys: Vec<((RoleId, ClassId), ClassId)> = tseitin
            .forall_atomic_key_by_role
            .iter()
            .map(|(&rk, &key)| (rk, key))
            .collect();
        // HashMap order would make the per-filler lists nondeterministic.
        keys.sort_unstable_by_key(|&((r, f), key)| (r.index(), f.index(), key.index()));
        for ((r, f), key) in keys {
            rules.forall_key_of.insert((r, f), key);
            rules
                .forall_keys_by_filler
                .entry(f)
                .or_default()
                .push((r, key));
        }
    }

    {
        let mut keys: Vec<((u32, RoleId, ClassId), ClassId)> =
            tseitin.min_key_by.iter().map(|(&k, &v)| (k, v)).collect();
        // HashMap order would make the per-body lists nondeterministic.
        keys.sort_unstable_by_key(|&((n, r, b), k)| (r.index(), b.index(), n, k.index()));
        for ((n, r, b), key) in &keys {
            rules
                .min_keys_by_body
                .entry(*b)
                .or_default()
                .push((*n, *r, *key));
            rules
                .min_keys_by_role_body
                .entry((*r, *b))
                .or_default()
                .push((*n, *key));
        }
        if sat_distinct_min_enabled() {
            // A qualified `≥n R.B` is an unqualified `≥m R` for every `m ≤ n`. The
            // unqualified key's body is `R`'s ⊤-witness, which no class is ever under, so
            // the body monotonicity below cannot give this edge.
            for ((n, r, b), key) in &keys {
                let Some(tw) = tseitin.top_witness_by_role.get(r) else {
                    continue;
                };
                if b == tw {
                    continue;
                }
                for &(m, other) in rules
                    .min_keys_by_role_body
                    .get(&(*r, *tw))
                    .into_iter()
                    .flatten()
                {
                    if *n >= m {
                        rules.atomic_subsumptions.push(AtomicSubsumption {
                            sub: *key,
                            sup: other,
                        });
                    }
                }
            }
            for ((n, r, b), key) in &keys {
                let body = (tseitin.top_witness_by_role.get(r) != Some(b)).then_some(*b);
                rules
                    .min_keys_by_role
                    .entry(*r)
                    .or_default()
                    .push((*n, body, *key));
                if !rules.roles_with_values.contains(r) {
                    rules.min_key_role.insert(*key, (*n, *r, *b));
                    // The keys are sorted by role.
                    let roles = rules.min_key_roles_of.entry(*b).or_default();
                    if roles.last() != Some(r) {
                        roles.push(*r);
                    }
                }
            }
        }
        // Same body, larger count: `≥n R.B ⊑ ≥m R.B` for `n > m`.
        for ((n, r, b), key) in &keys {
            for &(m, other) in &rules.min_keys_by_role_body[&(*r, *b)] {
                if *n > m {
                    rules.atomic_subsumptions.push(AtomicSubsumption {
                        sub: *key,
                        sup: other,
                    });
                }
            }
        }
    }

    if let Some(unions) = inverse {
        rules.inverse =
            inverse::compile(internal, &mut rules, &mut tseitin, unions).map(std::sync::Arc::new);
        // The unions that only the names made atomic are for the contexts. The engine did without
        // them, and its rules for unions look at all of them for each new subsumer.
        if let Some(from) = unions.names_from {
            let told = |c: &ClassId| (c.index() as usize) < from;
            rules.disjunctions_by_class.retain(|c, _| told(c));
        }
    }

    let total_classes = tseitin.next_id as usize;

    // Phase 2a: collect functional-role declarations and precompute
    // the per-role list of functional super-roles (the index the
    // runtime witness-merge rule consults on every new existential
    // fact arrival).
    let num_roles = internal.vocabulary.num_roles();
    rules.functional_roles = FixedBitSet::with_capacity(num_roles);
    // #692: no merge on a non-simple role (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`).
    let has_functional = internal
        .axioms
        .iter()
        .any(|ax| matches!(ax, Axiom::FunctionalRole(_)));
    let split = if has_functional {
        non_simple_split(internal)
    } else {
        None
    };
    for ax in &internal.axioms {
        if let Axiom::FunctionalRole(role) = ax
            && !role.is_inverse()
            && !split.as_ref().is_some_and(|a| a.is_non_simple(*role))
        {
            let idx = role.role_id().index() as usize;
            if idx < num_roles {
                rules.functional_roles.insert(idx);
            }
        }
    }
    rules.functional_supers_of = vec![Vec::new(); num_roles];
    for r_idx in 0..num_roles {
        let r = RoleId::new(u32::try_from(r_idx).expect("role id fits in u32"));
        let mut supers: Vec<RoleId> = role_super
            .get(&r)
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        supers.retain(|s| rules.is_functional(*s));
        supers.sort_unstable_by_key(|r| r.index());
        rules.functional_supers_of[r_idx] = supers;
    }
    rules.num_user_classes = internal.vocabulary.num_classes();
    rules.left_out = internal.left_out.existentials;

    // #180: two rules that read the SIGNED role hierarchy, i.e. inclusions that
    // cross polarity through declared inverses and symmetry. The named-only
    // `role_super` cannot express `R ⊑ S⁻`, so both were invisible to the
    // saturator. The hierarchy is built only when an axiom can cross polarity.
    if (sat_inverse_forall_enabled() || sat_inverse_func_merge_enabled())
        && has_polarity_axioms(internal)
    {
        let signed = build_signed_role_hierarchy(internal);
        if sat_inverse_forall_enabled() {
            rules.inverse_forall_triggers_from = Some(rules.existential_triggers.len());
            lower_inverse_forall_triggers(&mut rules, &tseitin, &signed);
            if sat_inverse_forall_nominal_enabled() {
                lower_inverse_forall_nominal_triggers(&mut rules, internal, &tseitin, &signed);
            }
        }
        if sat_inverse_func_merge_enabled() {
            collect_inverse_func_partners(&mut rules, internal, &signed);
        }
    }

    // NOMINAL-FILLER TYPING (RUSTDL_NOMINAL_TYPING, **default ON**; `=0` to disable):
    // seed `NomKey(a) ⊑ C` for every `ClassAssertion(C, a)` whose individual `a` is
    // used as a nominal filler (`∃R.{a}`). Then CR5 derives `∃R.{a} ⊑ ∃R.C`
    // (object value-membership — the analog of the data D6 lever) — e.g. DMOP's
    // `C4.5… ⊑ ∃hasHypothesisStructure.{UnivariateDecisionTree}` +
    // `UnivariateDecisionTree : DecisionTree` ⟹ `… ⊑ ∃hasHypothesisStructure.
    // DecisionTree`. SOUND: `a:C ⟹ {a}⊑C ⟹ NomKey(a)⊑C` (only adds ENTAILED
    // subsumptions — FP=0 by construction). Lookup-only (no new ids); subclass
    // closure inherits via the atomic-subsumption fixpoint. Pure completeness gain
    // (closes DMOP 31→0; corpus FP=0/MISSED=0 byte-identical).
    if std::env::var_os("RUSTDL_NOMINAL_TYPING").is_none_or(|v| v != "0" && !v.is_empty()) {
        for (i, ax) in internal.axioms.iter().enumerate() {
            if let Axiom::ClassAssertion { class, individual } = ax
                && let Some(&nomkey) = tseitin.nominal_by_ind.get(individual)
            {
                if sat_nominal_complex_types_enabled() && !is_data_value_assertion(*class, internal)
                {
                    // Lowered in full, before the key indexes, by the #302 pass above.
                    continue;
                }
                for sup in atomic_operands_on_right(*class, &internal.concepts) {
                    rules
                        .late_sub_axiom
                        .push((rules.atomic_subsumptions.len(), i));
                    rules
                        .atomic_subsumptions
                        .push(AtomicSubsumption { sub: nomkey, sup });
                }
            }
        }
    }

    // LHS-NOMINAL-DISJUNCTION COMMON-SUBSUMER (RUSTDL_ONEOF_SUBSUMER, **default ON**;
    // `=0` to disable): for an enumerated class `X ⊑ ObjectOneOf(a₁…aₙ)` (lowered to
    // `X ⊑ Or(Nominal(aᵢ))`), seed `X ⊑ C` for every atomic `C` that EVERY member `aᵢ`
    // is asserted to (`ClassAssertion(C, aᵢ)`). SOUND: `Xᴵ ⊆ {a₁ᴵ…aₙᴵ}` and each
    // `aᵢᴵ ∈ Cᴵ` ⟹ `Xᴵ ⊆ Cᴵ` (only ENTAILED subsumptions — FP=0 by construction; this
    // is LHS `⊔`-elimination, the complement of NOMINAL-FILLER TYPING above). Told-
    // subsumption closure cascades the rest — e.g. ORE 5107 `Anytime ≡ {h01…h24}`,
    // each `hᵢ : Hours` ⟹ `Anytime ⊑ Hours`, then `LeisureTime ⊑ Anytime ⊑ Hours`.
    // FP LANDMINE: the intersection MUST be over ALL n members — a member with NO
    // asserted type is unconstrained (could be a non-`C`), so it contributes the EMPTY
    // set and collapses the intersection to ∅ (seed nothing). Guards: all disjuncts
    // nominal (else `X` is not bounded by the enumeration), n ≥ 1. Under-approx: the
    // members' ASSERTED types, closed under told atomic subsumption
    // (`RUSTDL_ONEOF_TOLD_CLOSURE`), not the full derived NomKey closure.
    if std::env::var_os("RUSTDL_ONEOF_SUBSUMER").is_none_or(|v| v != "0" && !v.is_empty()) {
        let pool = &internal.concepts;
        // member individual → set of atomic asserted types
        let mut asserted: HashMap<IndividualId, std::collections::HashSet<ClassId>> =
            HashMap::new();
        for ax in &internal.axioms {
            if let Axiom::ClassAssertion { class, individual } = ax {
                let entry = asserted.entry(*individual).or_default();
                for sup in atomic_operands_on_right(*class, pool) {
                    entry.insert(sup);
                }
            }
        }
        // #180: close each member's asserted types under the atomic subsumptions
        // collected so far, so members typed with DIFFERENT leaves still meet at a
        // common told superclass (ORE 6822: `EducationOrdering ≡ {…}` whose eight
        // members are typed `ehBachelor`, `eElementary`, …, all `⊑ … ⊑ Education`).
        // Sound: a told subsumer of an asserted type is a type of the member.
        // Only individuals used as nominals can be enumeration members, so only they
        // are closed: an ontology with a large ABox and no nominals pays nothing.
        let enum_members: std::collections::HashSet<IndividualId> = pool
            .iter_exprs()
            .filter_map(|e| match e {
                ConceptExpr::Nominal(ind) => Some(*ind),
                _ => None,
            })
            .collect();
        if oneof_told_closure_enabled() && !enum_members.is_empty() {
            let mut up: HashMap<ClassId, Vec<ClassId>> = HashMap::new();
            for e in &rules.atomic_subsumptions {
                up.entry(e.sub).or_default().push(e.sup);
            }
            for (_, types) in asserted
                .iter_mut()
                .filter(|(ind, _)| enum_members.contains(ind))
            {
                let mut stack: Vec<ClassId> = types.iter().copied().collect();
                while let Some(c) = stack.pop() {
                    for &s in up.get(&c).map_or(&[][..], Vec::as_slice) {
                        if types.insert(s) {
                            stack.push(s);
                        }
                    }
                }
            }
        }
        // Recover the nominal members of `sup` iff it is `Or(Nominal …)` (all nominal).
        let oneof_members = |sup: ConceptId| -> Option<Vec<IndividualId>> {
            let ConceptExpr::Or(disjuncts) = pool.get(sup) else {
                return None;
            };
            if disjuncts.is_empty() {
                return None;
            }
            let mut inds = Vec::with_capacity(disjuncts.len());
            for &d in disjuncts {
                let ConceptExpr::Nominal(ind) = pool.get(d) else {
                    return None;
                };
                inds.push(*ind);
            }
            Some(inds)
        };
        // For `X ⊑ Or(Nominal …)` seed `X ⊑ c` for every `c` common to all members.
        let seed_for = |sub: ConceptId, sup: ConceptId, rules: &mut ElRules| {
            let ConceptExpr::Atomic(x) = pool.get(sub) else {
                return;
            };
            let Some(members) = oneof_members(sup) else {
                return;
            };
            // Intersect asserted types over ALL members (absent member ⟹ ∅).
            let mut common: Option<std::collections::HashSet<ClassId>> = None;
            for ind in &members {
                let types = asserted.get(ind).cloned().unwrap_or_default();
                common = Some(match common.take() {
                    None => types,
                    Some(prev) => prev.intersection(&types).copied().collect(),
                });
                if common
                    .as_ref()
                    .is_some_and(std::collections::HashSet::is_empty)
                {
                    return;
                }
            }
            if let Some(common) = common {
                for sup in common {
                    rules
                        .atomic_subsumptions
                        .push(AtomicSubsumption { sub: *x, sup });
                }
            }
        };
        for ax in &internal.axioms {
            match ax {
                Axiom::SubClassOf { sub, sup } => seed_for(*sub, *sup, &mut rules),
                Axiom::EquivalentClasses(members) => {
                    for i in 0..members.len() {
                        for j in 0..members.len() {
                            if i != j {
                                seed_for(members[i], members[j], &mut rules);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Post-collection pass: any Tseitin existential marker whose role (or a
    // super-role of its role) is poisoned (`Domain=⊥`, `Range=⊥`, or `∃r.⊤⊑⊥`)
    // must itself be unsatisfiable.  A nested existential like `∃t.(∃r.A)` produces
    // a marker `M` for `∃r.A` (keyed on `(r, A)` in `by_existential`); the outer
    // class `C ⊑ ∃t.M` then discovers `M ⊑ ⊥` via `UnsatTarget` propagation.
    //
    // This pass is order-independent: it runs after ALL axioms have been processed
    // (Pass 1 fills `poisoned_roles`; Pass 2 fills `by_existential`), so it does
    // not depend on declaration order in the ontology.
    //
    // Sound: we check the marker's OWN role and its super-roles only (mirroring the
    // `process_fact` super-role loop).  We never poison based on the filler class or
    // on roles unrelated to the existential — that would be unsound.
    // NOTE: `by_union_existential` (disjunctive-body markers) is intentionally not
    // walked here — `Or` is out-of-fragment on both `is_pure_el` and
    // `saturator_complete_fragment`, so no poisoned disjunctive marker is reachable
    // on any ontology where this pass runs.
    for (&(role, _body), &marker) in &tseitin.by_existential {
        let poisoned = rules.poisoned_roles.contains(&role)
            || role_super
                .get(&role)
                .is_some_and(|supers| supers.iter().any(|sr| rules.poisoned_roles.contains(sr)));
        if poisoned {
            rules.directly_unsat.push(marker);
        }
    }

    top_witness_subsumers(
        internal,
        role_super,
        &effective_ranges,
        &mut rules,
        &tseitin,
    );

    (rules, tseitin, total_classes)
}

/// The axiom that puts the atomic `c` into `top_subsumers`: `⊤ ⊑ D` (or
/// `EquivalentClasses(⊤, D, …)`) with `c` an atomic conjunct of `D`. `None` for the ⊤
/// key, which no single axiom introduces. Read only for proof provenance.
fn top_subsumer_axiom(internal: &InternalOntology, c: ClassId) -> Option<usize> {
    let pool = &internal.concepts;
    let is_top = |x: ConceptId| matches!(pool.get(x), ConceptExpr::Top);
    internal.axioms.iter().position(|ax| match ax {
        Axiom::SubClassOf { sub, sup } => {
            is_top(*sub) && atomic_operands_on_right(*sup, pool).contains(&c)
        }
        Axiom::EquivalentClasses(members) => {
            members.iter().any(|&m| is_top(m))
                && members
                    .iter()
                    .any(|&m| atomic_operands_on_right(m, pool).contains(&c))
        }
        _ => false,
    })
}

/// #435: the told subsumers of every per-role ⊤-witness `TW_R`, read as the set of
/// `R`-successors (`∃R⁻.⊤`):
/// - `TW_R ⊑ F` for each `F` in `effective_ranges(R)`: every `R`-successor is in
///   every range of `R` and of its super-roles;
/// - `TW_R ⊑ C` for each `⊤ ⊑ C` (`top_subsumers`). Since #444 `seed`'s broadcast
///   gives these to every class, `TW_R` included; this pass stays for the
///   `late_sub_axiom` provenance it attaches.
///
/// Runs once, after every axiom has been lowered, so both tables and the witness map
/// are complete and the per-axiom provenance cursors are untouched. Each push is
/// attributed (`late_sub_axiom`) to the range/domain or `⊤ ⊑ C` axiom it rests on,
/// for `prove`'s provenance; an axiom not found (an inherited range of an
/// undeclared shape) leaves the step coarse, which the checker accepts.
fn top_witness_subsumers(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    rules: &mut ElRules,
    tseitin: &TseitinAllocator,
) {
    if tseitin.top_witness_by_role.is_empty() {
        return;
    }
    let pool = &internal.concepts;
    let is_super = |r: RoleId, s: RoleId| {
        s == r || role_super.get(&r).is_some_and(|supers| supers.contains(&s))
    };
    // The axiom a `TW_R ⊑ F` rests on: `Range(S, F…)` or `Domain(S⁻, F…)` with
    // `R ⊑ S`.
    let range_axiom = |r: RoleId, f: ClassId| {
        internal.axioms.iter().position(|ax| match ax {
            Axiom::ObjectPropertyRange { role, range } => {
                !role.is_inverse()
                    && is_super(r, role.role_id())
                    && atomic_conjuncts(pool, *range).contains(&f)
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                role.is_inverse()
                    && is_super(r, role.role_id())
                    && atomic_conjuncts(pool, *domain).contains(&f)
            }
            _ => false,
        })
    };
    let top_axiom = |c: ClassId| top_subsumer_axiom(internal, c);
    let mut witnesses: Vec<(RoleId, ClassId)> = tseitin
        .top_witness_by_role
        .iter()
        .map(|(&r, &w)| (r, w))
        .collect();
    witnesses.sort_unstable_by_key(|&(r, _)| r.index());
    let tops = rules.top_subsumers.clone();
    for (r, w) in witnesses {
        let mut sups: Vec<(ClassId, Option<usize>)> = Vec::new();
        for &f in effective_ranges.get(&r).map_or(&[][..], Vec::as_slice) {
            sups.push((f, range_axiom(r, f)));
        }
        // `TW_R ⊑ K⊤` is left to `seed`'s broadcast, which records it as a definition;
        // a told copy here would cite no axiom and leave a gap in the proof.
        for &c in tops.iter().filter(|&&c| Some(c) != tseitin.top_key) {
            if !sups.iter().any(|&(f, _)| f == c) {
                sups.push((c, top_axiom(c)));
            }
        }
        for (sup, axiom) in sups {
            if let Some(i) = axiom {
                rules
                    .late_sub_axiom
                    .push((rules.atomic_subsumptions.len(), i));
            }
            rules
                .atomic_subsumptions
                .push(AtomicSubsumption { sub: w, sup });
        }
    }
}

/// The `Atomic(sub) ⊑ sup` arm of [`lower_sub_class_of`], for a class id. Also used for an
/// individual's stand-in `N_a` and a `ClassAssertion(sup, a)` (#302).
fn lower_atomic_sub(
    sub_id: ClassId,
    sup: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) {
    // Phase D4 (2026-06-03): `Atomic(C) ⊑ Bot` directly marks
    // C unsatisfiable. Without this branch the saturator's
    // `atomic_operands_on_right(Bot, _)` returns empty and the
    // axiom is silently lost — the data-axiom preprocessing
    // pass's emitted clash axioms (Functional + ≥n, DataMin >
    // DataMax) wouldn't be picked up. See
    // `crates/owl-dl-core/src/data_axioms.rs`.
    if matches!(pool.get(sup), ConceptExpr::Bot) {
        rules.directly_unsat.push(sub_id);
        return;
    }
    for atomic_sup in atomic_operands_on_right(sup, pool) {
        rules.atomic_subsumptions.push(AtomicSubsumption {
            sub: sub_id,
            sup: atomic_sup,
        });
    }
    // `X ⊑ ∃R.Self` (ObjectHasSelf): X is both source and target of an
    // R-edge to itself ⟹ `X ⊑ domain(R) ⊓ range(R)`. Without this the
    // saturator drops SelfRestriction entirely, missing the whole
    // self-loop → domain/range chain (olia/OBO: cost 461 MISSED on
    // ore_ont_4827, e.g. AspectFeature ⊑ ∃hasAspect.Self, domain(hasAspect)
    // = Verb ⟹ AspectFeature ⊑ Verb). Sound under-approximation. Domain /
    // range tables are fully populated in Pass 1, before this Pass-2
    // lowering, so reading them here is complete. Subclasses inherit via
    // the atomic-subsumption closure (Y ⊑ X ⟹ Y ⊑ domain(R)).
    for r in self_restriction_roles_on_right(sup, pool) {
        // The self-loop `(x,x) ∈ R` is also an `S`-edge for every super-role
        // `R ⊑* S`, so `x` lies in `range(S)` for all such `S` — i.e. the
        // *effective* (super-role-closed) range, not just `range(R)`. Using
        // `effective_ranges` here closes the ore_ont_4827 pattern
        // (`ClusivityFeature ⊑ ∃hasClusivity.Self`, `hasClusivity ⊑ hasFeature`,
        // `range(hasFeature)=Feature` ⟹ `ClusivityFeature ⊑ Feature`). Sound:
        // the successor coincides with `x`, so the range obligation lands on
        // `x` itself (unlike general range propagation, deliberately omitted
        // above — there the range target is a distinct existential body).
        let heads: Vec<ClassId> = rules
            .role_domains
            .get(&r)
            .into_iter()
            .chain(effective_ranges.get(&r))
            .flatten()
            .copied()
            .collect();
        for head in heads {
            rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: sub_id,
                sup: head,
            });
        }
    }
    // Cluster-C lever: a told unqualified `≤n R` (top-level or an And
    // operand of the RHS) seeds `sub ⊑ MaxKey(n,R)` — the same opaque
    // key a defined class's `≤n R` conjunct lowers to, so the
    // defined-class conjunctive trigger requires the cardinality
    // conjunct soundly (fires only when an identical told `≤n R` holds).
    for (n, role) in unqualified_max_operands_on_right(sup, pool) {
        let key = tseitin.introduce_max_key(n, role);
        rules.atomic_subsumptions.push(AtomicSubsumption {
            sub: sub_id,
            sup: key,
        });
    }
    // A told `≥n R.B` (`n ≥ 2`, top-level or `And` operand) seeds `sub ⊑ MinKey`, the
    // key a definition's `≥n R.B` trigger waits on. The weak `∃R.B` fact is still
    // emitted below. Sound: it is the asserted concept itself.
    for op in self_or_conjuncts(sup, pool) {
        if let Some(key) =
            top_level_min_key(op, pool, rules, tseitin, effective_ranges, chain_ranges)
        {
            rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: sub_id,
                sup: key,
            });
        }
    }
    // A told `≤k R.E` (top-level or `And` operand; `=k` has one) clashes with `≥k+1 R.E`.
    for excluded in excluded_by_at_most(sup, pool, rules, tseitin, effective_ranges, chain_ranges) {
        rules.conjunctive_unsat.push(ConjunctiveUnsat {
            bodies: vec![sub_id, excluded],
        });
    }
    // Cluster-B lever: a told `∀R.OneOf(S)` (top-level or And operand)
    // seeds `sub ⊑ ForallKey(R,S)` — the same opaque key a defined
    // class's `∀R.OneOf(S)` conjunct lowers to. Sound: `C ⊑ ∀R.OneOf(S)`
    // is a genuine told (or subsumption-propagated) fact, exact-`S` match.
    for (role, members) in forall_oneof_operands_on_right(sup, pool) {
        let key = tseitin.introduce_forall_key(role, members);
        rules.atomic_subsumptions.push(AtomicSubsumption {
            sub: sub_id,
            sup: key,
        });
    }
    // SP-B2b: a told `∀R.Atomic(K)` (top-level or And operand) seeds
    // `sub ⊑ ForallAtomicKey(R,K)` — the same opaque key a defined class's
    // `∀R.K` conjunct lowers to. Sound; monotonicity edges (seeded below)
    // give `∀R.K ⊑ ∀R.L` for told `K ⊑ L`.
    for (role, k) in forall_atomic_operands_on_right(sup, pool) {
        let key = tseitin.introduce_forall_atomic_key(role, k);
        rules.atomic_subsumptions.push(AtomicSubsumption {
            sub: sub_id,
            sup: key,
        });
    }
    // `Atomic(X) ⊑ ¬Atomic(Y)` (directly, or as an operand of a
    // top-level `And` on the right) means `X ⊓ Y ⊑ ⊥`, i.e.
    // `disjoint(X, Y)`. The saturator otherwise drops the `¬Y`
    // (a negated atomic is not an atomic subsumer), missing the
    // unsatisfiability it induces — e.g. `A ⊑ B ⊓ ¬B ⇒ A ⊑ ⊥`.
    // Register the pair so the existing disjointness→unsat
    // propagation fires (reflexive `X ⊑ X` is seeded, so the
    // check at `process_subsumer` triggers). Sound and
    // monotonic: `X ⊑ ¬Y ⟺ disjoint(X, Y)`, so this only ever
    // adds a genuine clash, never a false subsumption.
    for y in not_atomic_operands_on_right(sup, pool) {
        rules.disjoint_pairs.push((sub_id, y));
    }
    // #302 item 3: `sub ⊑ {a}` (top-level or `And` operand) as `sub ⊑ N_a`.
    if sat_nominal_equiv_enabled() {
        for op in self_or_conjuncts(sup, pool) {
            if let ConceptExpr::Nominal(ind) = pool.get(op) {
                let n = tseitin.introduce_nominal_quiet(*ind);
                rules.atomic_subsumptions.push(AtomicSubsumption {
                    sub: sub_id,
                    sup: n,
                });
            }
        }
    }
    // #302 item 4: a told `sub ⊑ ∃S⁻.E` (top-level or `And` operand) seeds
    // `sub ⊑ InvExKey(S, E)`: the asserted concept itself (#296).
    if sat_nominal_inverse_exists_enabled() {
        for op in self_or_conjuncts(sup, pool) {
            if let ConceptExpr::Some(role, body) = pool.get(op)
                && role.is_inverse()
                && let Some(body_id) = atomic_or_tseitin_body_with_extras(
                    *body,
                    &[],
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    None,
                    Pos::Fact,
                )
            {
                let key = tseitin.introduce_inverse_exists_key(role.role_id(), body_id);
                rules.atomic_subsumptions.push(AtomicSubsumption {
                    sub: sub_id,
                    sup: key,
                });
            }
        }
    }
    // Atomic ⊑ ∃r.Y: existential fact. Tseitin introduces a
    // synthetic atomic if the body is a compound And, OR if
    // r has a range constraint that needs to be folded in.
    if let Some((role, target)) =
        rhs_existential_fact(sup, pool, rules, tseitin, effective_ranges, chain_ranges)
    {
        rules.existential_facts.push(ExistentialFact {
            sub: sub_id,
            role,
            target,
        });
    }
    // Atomic ⊑ (∃r.Y₁ ⊓ ∃r.Y₂ ⊓ …): pick up each existential
    // operand of a top-level And on the right.
    if let ConceptExpr::And(operands) = pool.get(sup) {
        for op in operands {
            if let Some((role, target)) =
                rhs_existential_fact(*op, pool, rules, tseitin, effective_ranges, chain_ranges)
            {
                rules.existential_facts.push(ExistentialFact {
                    sub: sub_id,
                    role,
                    target,
                });
            }
        }
    }
}

/// A non-inverse `∃r.C`: the only non-atomic conjunct an EL concept can have.
fn is_forward_exists(c: ConceptId, pool: &ConceptPool) -> bool {
    matches!(pool.get(c), ConceptExpr::Some(role, _) if !role.is_inverse())
}

/// The fact an RHS `∃r.C` (or `≥n r.C`) contributes: [`atomic_existential_rhs`], else
/// the sound `∃r.⊤` weakening. A non-inverse `∃` that only the weakening could lower
/// lost its filler, and one neither could lower was dropped: both are recorded
/// ([`unlowered`] sites `rhs-exists-weakened` / `rhs-exists-dropped`).
fn rhs_existential_fact(
    op: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<(RoleId, ClassId)> {
    if let Some(pair) =
        atomic_existential_rhs(op, pool, rules, tseitin, effective_ranges, chain_ranges)
    {
        return Some(pair);
    }
    let weakened = top_weakened_existential_rhs(op, pool, tseitin);
    if is_forward_exists(op, pool) {
        let site = if weakened.is_some() {
            "rhs-exists-weakened"
        } else {
            "rhs-exists-dropped"
        };
        unlowered::note(site, op);
    }
    weakened
}

/// The `Dᵢ ⊑ C` of `DisjointUnion(C D₁ … Dₙ)` for the `Dᵢ` that are classes, and `C ⊑ D₁⊔…⊔Dₙ`
/// if all are. That the `Dᵢ` are disjoint is lowered with `DisjointClasses`.
fn lower_disjoint_union(
    class: ClassId,
    members: &[ConceptId],
    pool: &ConceptPool,
    rules: &mut ElRules,
) {
    let atomic = members.iter().filter_map(|&m| match pool.get(m) {
        ConceptExpr::Atomic(id) => Some(*id),
        _ => None,
    });
    let atomic: Vec<ClassId> = atomic.collect();
    for &sub in &atomic {
        let sup = class;
        rules
            .atomic_subsumptions
            .push(AtomicSubsumption { sub, sup });
    }
    if atomic.len() == members.len() && atomic.len() >= 2 {
        let unions = rules.disjunctions_by_class.entry(class).or_default();
        unions.push(atomic.into_boxed_slice());
    }
}

/// Lower a single `SubClassOf(sub, sup)` axiom into atomic facts
/// and conjunctive triggers. Anything that doesn't fit (existentials,
/// disjunction, complement, cardinality, ...) is silently dropped —
/// the orchestrator handles those via tableau fallback.
fn lower_sub_class_of(
    sub: ConceptId,
    sup: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) {
    // SP-B1: register an atomic disjunction `C ⊑ D₁⊔…⊔Dₙ` (all `Dᵢ` atomic, n≥2)
    // for the derived-closure forced-disjunct rule fired in `process_subsumer`.
    // Runs for both SubClassOf and the EquivalentClasses `P ⊑ Or` direction.
    // Non-atomic disjunct ⟹ skip the whole disjunction (nominal `⊔` = B3 scope).
    if let ConceptExpr::Atomic(c) = pool.get(sub)
        && let ConceptExpr::Or(disjuncts) = pool.get(sup)
    {
        let mut atomic: Vec<ClassId> = Vec::with_capacity(disjuncts.len());
        let mut all_atomic = true;
        for &d in disjuncts {
            if let ConceptExpr::Atomic(did) = pool.get(d) {
                atomic.push(*did);
            } else {
                all_atomic = false;
                break;
            }
        }
        if all_atomic && atomic.len() >= 2 {
            rules
                .disjunctions_by_class
                .entry(*c)
                .or_default()
                .push(atomic.into_boxed_slice());
        }
    }
    // Vacuous axioms need no rule, so dropping (part of) one is not an [`unlowered`] event.
    let vacuous =
        matches!(pool.get(sup), ConceptExpr::Top) || matches!(pool.get(sub), ConceptExpr::Bot);
    let note = |site: &'static str, c: ConceptId| {
        if !vacuous {
            unlowered::note(site, c);
        }
    };
    match pool.get(sub) {
        ConceptExpr::Atomic(sub_id) => {
            lower_atomic_sub(
                *sub_id,
                sup,
                pool,
                rules,
                tseitin,
                effective_ranges,
                chain_ranges,
            );
        }
        ConceptExpr::And(operands) => {
            // EL+ existential-in-conjunction lowering: each `∃R.B`
            // operand is replaced by a Tseitin marker `F` with
            // `∃R.B ⊑ F` emitted as an existential trigger, and `F` is
            // added to the conjunctive body alongside the atomic
            // operands. If *any* operand is neither atomic nor a
            // named-role existential with an atomic-or-And body, drop
            // the whole trigger (partial lowering would be unsound:
            // the trigger would fire when only some of the required
            // operands are present).
            let mut bodies: Vec<ClassId> = Vec::with_capacity(operands.len());
            let mut salvageable = true;
            for &op in operands {
                match pool.get(op) {
                    ConceptExpr::Atomic(id) => bodies.push(*id),
                    // #436: an `∃R.⊤` operand asks only for SOME
                    // `R`-successor, so it is the domain-driven ⊤-marker `T_R` itself,
                    // with no outer marker. Its body has no lowering of its own (`⊤`
                    // under no edge), so this operand used to drop the whole trigger.
                    ConceptExpr::Some(role, body)
                        if !role.is_inverse() && matches!(pool.get(*body), ConceptExpr::Top) =>
                    {
                        bodies.push(tseitin.introduce_top_marker(role.role_id(), rules));
                    }
                    ConceptExpr::Some(role, body) if !role.is_inverse() => {
                        let Some(body_ids) = existential_body_alternatives(
                            *body,
                            pool,
                            rules,
                            tseitin,
                            effective_ranges,
                            chain_ranges,
                        ) else {
                            note("lhs-and-unsalvageable", op);
                            salvageable = false;
                            break;
                        };
                        // Allocate one marker for this existential operand.
                        // A singleton body `∃R.C` shares the singleton
                        // `by_existential` marker (correct — every `∃R.C`
                        // genuinely means the same thing). A disjunctive body
                        // `∃R.(C1 ⊔ … ⊔ Cn)` gets a FRESH dedicated union marker
                        // (`by_union_existential`) with `∃R.Ci ⊑ marker` for each
                        // alternative — it must NOT reuse a singleton `∃R.Ci`
                        // marker, or the other alternatives' triggers would
                        // corrupt that singleton (unsound FP). See
                        // `introduce_union_existential_marker`.
                        let marker = if body_ids.len() == 1 {
                            tseitin.introduce_existential_marker(role.role_id(), body_ids[0], rules)
                        } else {
                            tseitin.introduce_union_existential_marker(
                                role.role_id(),
                                body_ids,
                                rules,
                            )
                        };
                        bodies.push(marker);
                    }
                    // Cluster-C lever: an unqualified `≤n R` conjunct of a
                    // defined class lowers to the opaque `MaxKey(n,R)` body,
                    // matched by the told-`≤n R` seed (`unqualified_max_operands_
                    // on_right`). Qualified / inverse stay un-salvageable.
                    ConceptExpr::Max(n, role, inner)
                        if !role.is_inverse() && matches!(pool.get(*inner), ConceptExpr::Top) =>
                    {
                        bodies.push(tseitin.introduce_max_key(*n, role.role_id()));
                    }
                    // Cluster-B lever: a `∀R.OneOf(S)` conjunct lowers to the
                    // opaque `ForallKey(R,S)` body (matched by the told-`∀` seed
                    // in `forall_oneof_operands_on_right`).
                    _ if forall_oneof_members(op, pool).is_some() => {
                        let (role, members) =
                            forall_oneof_members(op, pool).expect("just checked Some");
                        bodies.push(tseitin.introduce_forall_key(role, members));
                    }
                    // SP-B2b: a `∀R.Atomic(K)` conjunct of a defined class lowers to
                    // the opaque `ForallAtomicKey(R,K)` body (matched by the told-`∀`
                    // seed in `forall_atomic_operands_on_right` + the monotonicity edges).
                    _ if forall_atomic_member(op, pool).is_some() => {
                        let (role, k) = forall_atomic_member(op, pool).expect("just checked Some");
                        bodies.push(tseitin.introduce_forall_atomic_key(role, k));
                    }
                    // `≥n R.B` (`n ≥ 2`) as its `MinKey`, like a `≥n R.B` that is the whole
                    // left side (#297). The key holds only where `≥n R.B` itself is told or
                    // counted, so the trigger waits for the conjunct as written.
                    ConceptExpr::Min(n, _, _) if *n >= 2 && sat_distinct_min_enabled() => {
                        let Some(key) = top_level_min_key(
                            op,
                            pool,
                            rules,
                            tseitin,
                            effective_ranges,
                            chain_ranges,
                        ) else {
                            note("lhs-and-unsalvageable", op);
                            salvageable = false;
                            break;
                        };
                        bodies.push(key);
                    }
                    _ => {
                        note("lhs-and-unsalvageable", op);
                        salvageable = false;
                        break;
                    }
                }
            }
            if !salvageable {
                return;
            }
            // `And(b₁…bₙ) ⊑ ⊥` is a disjointness assertion. Without this arm
            // `atomic_operands_on_right(Bot, _)` and the existential-RHS scan
            // below both return empty, so the axiom is silently DROPPED while
            // the fragment gate (Lever 1b) certifies the closure complete —
            // the D10 unsound-completeness class. `directly_unsat` covers only
            // a non-conjunctive LHS.
            //
            // An EMPTY body list would mean `⊤ ⊑ ⊥`, and a rule with no bodies
            // fires on EVERY class (`all()` over an empty iterator is `true`),
            // marking the whole vocabulary unsatisfiable. `ConceptPool` is not
            // expected to produce `And([])`, so rather than trust that we skip
            // it and leave the (global-inconsistency) case to the hybrid path —
            // a sound MISS instead of a catastrophic FP.
            if matches!(pool.get(sup), ConceptExpr::Bot) {
                if !bodies.is_empty() {
                    rules.conjunctive_unsat.push(ConjunctiveUnsat { bodies });
                }
                return;
            }
            // The existing atomic-operand loop: any atomic class on
            // the right (or atomic operand of an `And` on the right)
            // becomes a head of the conjunctive trigger.
            for head in atomic_operands_on_right(sup, pool) {
                rules.conjunctive_triggers.push(ConjunctiveTrigger {
                    bodies: bodies.clone(),
                    head,
                });
            }
            // Phase 2b.5: a non-atomic `∃R.B` on the right (or as an
            // operand of an `And` on the right) also produces a trigger.
            // Allocate a two-way marker via `introduce_equivalent_existential_marker`
            // and push a conjunctive trigger `{bodies} ⊑ marker`. Without
            // this, axioms of shape `And(...) ⊑ ∃R.B` are silently dropped
            // because `atomic_operands_on_right` returns [] for `Some`.
            // One-way would consume an R-witness rather than create one, so
            // the chain `Y ⊑ {bodies} → Y ⊑ marker → ... → Y has R-witness`
            // requires the marker to emit the fact (M, R, body).
            // See docs/phase2b-trace2.md for the diagnostic.
            //
            // Issue #81: lower the head through `atomic_existential_rhs`, the
            // SAME entry point the `Atomic` LHS arm above uses. Lowering the
            // body directly with `atomic_or_tseitin_body` skipped
            // `effective_ranges`, so `And(..) ⊑ ∃u.W` under `Range(u,G)` built
            // a witness carrying `W` but not `G` and any downstream `W ⊓ G`
            // trigger never fired — a silent MISS certified `incomplete:
            // false`. Sharing the entry point also stops the two arms drifting
            // apart again, and picks up the `≥n R.C` (n ≥ 1) head, the nominal
            // body and the `∃R.⊤` filler that arm already handles.
            let sup_existentials: Vec<(RoleId, ClassId)> = match pool.get(sup) {
                ConceptExpr::Some(_, _) | ConceptExpr::Min(_, _, _) => atomic_existential_rhs(
                    sup,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                )
                .map_or_else(
                    || {
                        if is_forward_exists(sup, pool) {
                            note("and-lhs-rhs-exists-dropped", sup);
                        }
                        Vec::new()
                    },
                    |pair| vec![pair],
                ),
                ConceptExpr::And(operands) => operands
                    .iter()
                    .filter_map(|&op| {
                        let pair = atomic_existential_rhs(
                            op,
                            pool,
                            rules,
                            tseitin,
                            effective_ranges,
                            chain_ranges,
                        );
                        if pair.is_none() && is_forward_exists(op, pool) {
                            note("and-lhs-rhs-exists-dropped", op);
                        }
                        pair
                    })
                    .collect(),
                _ => Vec::new(),
            };
            for (role, body_id) in sup_existentials {
                // Use the two-way (equivalent) marker: M ≡ ∃R.B, so
                // both `∃R.B ⊑ M` and the existential fact `(M, R, B)`
                // are emitted. The conjunctive trigger gives the
                // conjunction M as a subsumer; the existential fact on M
                // then propagates the R-witness to any class that gains M,
                // completing the chain `{bodies} ⊑ M ⊑ ∃R.B ⊑ T`. A
                // one-way marker would not complete: Y gains M but never
                // gets the R-witness needed for downstream triggers.
                let marker = tseitin.introduce_equivalent_existential_marker(role, body_id, rules);
                rules.conjunctive_triggers.push(ConjunctiveTrigger {
                    bodies: bodies.clone(),
                    head: marker,
                });
            }
            // A `≥n R.B` (`n ≥ 2`) head also gives its `MinKey`, so a definition's `≥n R.B`
            // trigger can fire on the conjunction (the `∃` marker above alone cannot).
            for op in self_or_conjuncts(sup, pool) {
                if let Some(key) =
                    top_level_min_key(op, pool, rules, tseitin, effective_ranges, chain_ranges)
                {
                    rules.conjunctive_triggers.push(ConjunctiveTrigger {
                        bodies: bodies.clone(),
                        head: key,
                    });
                }
            }
            // A `≤k R.E` head clashes with `≥k+1 R.E`, as on an atomic left side.
            for excluded in
                excluded_by_at_most(sup, pool, rules, tseitin, effective_ranges, chain_ranges)
            {
                let mut bodies = bodies.clone();
                bodies.push(excluded);
                rules.conjunctive_unsat.push(ConjunctiveUnsat { bodies });
            }
        }
        ConceptExpr::Nominal(ind) if sat_nominal_equiv_enabled() => {
            let n = tseitin.introduce_nominal_quiet(*ind);
            lower_atomic_sub(n, sup, pool, rules, tseitin, effective_ranges, chain_ranges);
        }
        ConceptExpr::Some(role, body) => {
            // ∃r.B ⊑ C: existential trigger. Named role only; the
            // body may be atomic, an `And` of atomics (Tseitin-folded),
            // or an `Or(C1, ..., Cn)` (one trigger emitted per
            // operand; sound because `∃r.Ci ⊑ ∃r.(C1 ⊔ ... ⊔ Cn)`).
            // Range constraints are NOT folded here: trigger bodies
            // are matched against witness subsumers, and user classes
            // aren't marked as subsumers of Range(R) — folding the
            // range in would make the trigger never fire.
            if role.is_inverse() {
                // #302 item 4: `∃S⁻.E ⊑ C` as `InvExKey(S, E) ⊑ C`. The key is `∃S⁻.E`
                // and is derived only where that holds (#296).
                if sat_nominal_inverse_exists_enabled()
                    && let Some(body_id) = atomic_or_tseitin_body_with_extras(
                        *body,
                        &[],
                        pool,
                        rules,
                        tseitin,
                        effective_ranges,
                        chain_ranges,
                        None,
                        Pos::Fact,
                    )
                {
                    let key = tseitin.introduce_inverse_exists_key(role.role_id(), body_id);
                    for c in atomic_operands_on_right(sup, pool) {
                        rules
                            .atomic_subsumptions
                            .push(AtomicSubsumption { sub: key, sup: c });
                    }
                }
                return;
            }
            // `∃R.⊤ ⊑ C` is exactly the domain axiom domain(R) ⊒ C (semantically
            // identical to `ObjectPropertyDomain(R, C)`): anything with an
            // R-successor is a C. Route it to the role-domain mechanism (which
            // fires on any R-marker/edge), NOT the existential-trigger path: a
            // `Top` body has no `atomic_or_tseitin_body` representation, so
            // `existential_body_alternatives(Top)` returns `None` and the trigger
            // — and the entire domain inference — was silently DROPPED (SWEET /
            // OBO express domains in this GCI form; cost 300+ MISSED on
            // ore_ont_13621/14450). Sound EL completeness fix: the domain rule is
            // already complete (cf. the `ObjectPropertyDomain` arm).
            if matches!(pool.get(*body), ConceptExpr::Top) {
                // Bug 2b-3: `∃r.⊤ ⊑ ⊥`. This is semantically identical to
                // `ObjectPropertyDomain(r, ⊥)`: role r is completely empty.
                // The `atomic_operands_on_right(Bot, _)` loop below returns []
                // and falls through to the domain push, which also records nothing
                // — the axiom was silently DROPPED while the fragment gate certified
                // the closure complete. Fix: poison role r directly, matching the
                // `ObjectPropertyDomain(..., Bot)` path in Pass 1.
                if matches!(pool.get(sup), ConceptExpr::Bot) {
                    rules.poisoned_roles.insert(role.role_id());
                    return;
                }
                // #114: was `atomic_operands_on_right`, which DISCARDED every
                // non-atomic conjunct — so `∃r.⊤ ⊑ ∃s.S` pushed nothing and the
                // axiom vanished under a pure-EL completeness banner. See
                // `domain_heads_el`.
                let heads =
                    domain_heads_el(sup, pool, rules, tseitin, effective_ranges, chain_ranges);
                // Checked here, at the caller, so a `domain_heads_el` that degrades (#114:
                // atomic heads only) is caught too. An `∃` conjunct can only be carried by a
                // synthetic head (`index >= first_synthetic`): all-user heads lost it.
                if unlowered::active()
                    && !matches!(pool.get(sup), ConceptExpr::Top)
                    && (heads.is_empty()
                        || (self_or_conjuncts(sup, pool)
                            .iter()
                            .any(|&op| is_forward_exists(op, pool))
                            && heads.iter().all(|h| h.index() < tseitin.first_synthetic)))
                {
                    note("domain-heads-lossy", sup);
                }
                rules
                    .role_domains
                    .entry(role.role_id())
                    .or_default()
                    .extend(heads);
                return;
            }
            // Task 2b Bug 2: `∃r.A ⊑ ⊥`. `atomic_operands_on_right(Bot, _)` returns
            // empty, so without this guard the axiom was silently DROPPED while the
            // fragment gate certified the closure complete.
            //
            // Fix: introduce the one-way existential marker M with `∃r.A ⊑ M` (via the
            // standard `introduce_existential_marker` machinery), then push M to
            // `directly_unsat`. At seed time M is enqueued as unsat; later, whenever a
            // class C gains M as a subsumer (because C derives ∃r.A), `process_subsumer`
            // fires `enqueue_unsat(C)` — the existing "unsat subsumer ⟹ unsat class"
            // propagation in `process_subsumer`. Sound:
            // only C's that genuinely derive `∃r.A` (entailed by the KB) gain M and are
            // marked unsat; A itself and classes with unrelated existentials are unaffected.
            if matches!(pool.get(sup), ConceptExpr::Bot) {
                let Some(body_ids) = existential_body_alternatives(
                    *body,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                ) else {
                    note("some-lhs-body", sub);
                    return;
                };
                for body_id in body_ids {
                    let marker =
                        tseitin.introduce_existential_marker(role.role_id(), body_id, rules);
                    rules.directly_unsat.push(marker);
                }
                return;
            }
            let Some(body_ids) = existential_body_alternatives(
                *body,
                pool,
                rules,
                tseitin,
                effective_ranges,
                chain_ranges,
            ) else {
                note("some-lhs-body", sub);
                return;
            };
            for head in atomic_operands_on_right(sup, pool) {
                for &body_id in &body_ids {
                    rules.existential_triggers.push(ExistentialTrigger {
                        role: role.role_id(),
                        body: body_id,
                        head,
                    });
                }
            }
            // Compound-existential CONSEQUENT: `∃r.B ⊑ ∃s.D` (or `∃r.B ⊑ (… ⊓ ∃s.D)`).
            // `atomic_operands_on_right` returns [] for a `Some` head, so without
            // this the whole GCI was silently DROPPED — an EL-completeness gap that
            // violated the "complete on EL" guarantee (ORE ChEBI/GOCHE, 2026-07-19:
            // `∃RO_0000087.C ⊑ ∃GOCHEREL.C` + defined `GOCHE ≡ ∃GOCHEREL.C ⊓ D`).
            // Mirror the `And`-branch Phase-2b.5 handling: allocate a TWO-WAY
            // equivalent marker `M ≡ ∃s.D` and emit `∃r.B ⊑ M` triggers. A class that
            // gains `M` (as subsumer) then also inherits M's existential fact
            // `(M, s, D)`, completing `X ⊑ ∃r.B → X ⊑ M ⊑ ∃s.D`. The marker is the
            // SAME one a defined class's `∃s.D` conjunct keys on (memoized by
            // `(role, body)`), so `X ⊓ D`-style defined classes are recognized.
            // Sound: `M` is defined ≡ `∃s.D`, so this only adds the genuinely-
            // entailed `∃r.B ⊑ ∃s.D` (negative control test guards over-firing).
            //
            // #436: the consequent is lowered through `atomic_existential_rhs`, the
            // entry point every other ⊑-existential uses (its And-LHS twin already
            // does). That folds `Range(s)` in (the logical identity
            // `∃s.D ≡ ∃s.(D ⊓ Range(s))`), and it lowers a ⊤ filler: `∃r.B ⊑ ∃s.⊤`
            // used to drop the whole consequent.
            let sup_existentials: Vec<(RoleId, ClassId)> = self_or_conjuncts(sup, pool)
                .into_iter()
                .filter(|&op| {
                    matches!(
                        pool.get(op),
                        ConceptExpr::Some(_, _) | ConceptExpr::Min(_, _, _)
                    )
                })
                .filter_map(|op| {
                    let pair = atomic_existential_rhs(
                        op,
                        pool,
                        rules,
                        tseitin,
                        effective_ranges,
                        chain_ranges,
                    );
                    if pair.is_none() && is_forward_exists(op, pool) {
                        note("some-lhs-rhs-exists-dropped", op);
                    }
                    pair
                })
                .collect();
            for (s_role, s_body_id) in sup_existentials {
                let marker =
                    tseitin.introduce_equivalent_existential_marker(s_role, s_body_id, rules);
                for &body_id in &body_ids {
                    rules.existential_triggers.push(ExistentialTrigger {
                        role: role.role_id(),
                        body: body_id,
                        head: marker,
                    });
                }
            }
        }
        // `⊤ ⊑ C` (a named class equivalent to owl:Thing): C subsumes EVERYTHING,
        // so every class ⊑ C. Record each atomic sup as a "top subsumer";
        // `seed` broadcasts these to all classes and the fixpoint closes them
        // transitively. Without this the axiom was silently dropped here — a real
        // EL-incompleteness (ORE ore_ont_11522: 522 vs whelk's complete 1490).
        //
        // #445: any other conjunct (`⊤ ⊑ ∃r.B`, `⊤ ⊑ C ⊓ ∃r.⊤`, `≥n` …) lowers as
        // `K⊤ ⊑ sup` through the ordinary `lower_atomic_sub`, so it gets exactly what
        // an atomic left-hand side would. `K⊤` is a top subsumer, so the broadcast
        // makes every class `⊑ K⊤`. Sound: read `K⊤` as the whole domain; then
        // `K⊤ ⊑ sup` is the axiom and every `X ⊑ K⊤` is trivially true. Only a
        // conjunct other than an atom or `⊤` allocates `K⊤`: the pool has already
        // folded `⊤` and `⊥` out of a conjunction, so `⊤ ⊑ ⊤` and atom-only GCIs
        // keep their old rules exactly.
        //
        // Task 2b Bug 1: `⊤ ⊑ ⊥` — the `Bot` case. `atomic_operands_on_right(Bot, _)`
        // returns empty, so without this guard the axiom was silently DROPPED while the
        // fragment gate certified the closure complete. Setting `global_unsat` causes
        // `seed` to enqueue every user class as unsatisfiable, matching the
        // `classify_inconsistent` convention (every class ⊑ ⊥ on an inconsistent KB).
        ConceptExpr::Top => {
            if matches!(pool.get(sup), ConceptExpr::Bot) {
                rules.global_unsat = true;
                return;
            }
            for c in atomic_operands_on_right(sup, pool) {
                rules.top_subsumers.push(c);
            }
            let rest = self_or_conjuncts(sup, pool)
                .into_iter()
                .any(|op| !matches!(pool.get(op), ConceptExpr::Atomic(_) | ConceptExpr::Top));
            if rest {
                let top_key = tseitin.introduce_top_key(rules);
                lower_atomic_sub(
                    top_key,
                    sup,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                );
            }
        }
        // #297: `≥n R.B ⊑ C` (`n ≥ 2`, e.g. the `⊒` half of `W ≡ ≥2 R`) as `MinKey ⊑ C`.
        // The key holds only where `≥n R.B` itself is derived, so this is the axiom read
        // literally.
        ConceptExpr::Min(n, _, _) if *n >= 2 && sat_distinct_min_enabled() => {
            if let Some(key) =
                top_level_min_key(sub, pool, rules, tseitin, effective_ranges, chain_ranges)
            {
                for c in atomic_operands_on_right(sup, pool) {
                    rules
                        .atomic_subsumptions
                        .push(AtomicSubsumption { sub: key, sup: c });
                }
            }
        }
        _ => note("sub-kind-unhandled", sub),
    }
}

/// Extract `(role_id, target_class_id)` from `∃<named-role>.<body>`
/// in **RHS** position (i.e., `A ⊑ ∃R.body`). Folds any
/// `effective_ranges[role]` into the body via Tseitin: the witness of
/// an R-existential is in `body ⊓ Range(R)`, so a synthetic
/// `F ≡ body ⊓ Range(R)` stands in for the body. This is sound (the
/// witness is constrained, not the type symbol `body` itself).
///
/// Returns `None` for inverse roles, non-atomic bodies, or any other
/// shape (those are dropped from the EL fragment; the tableau path
/// still handles them).
fn atomic_existential_rhs(
    c: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<(RoleId, ClassId)> {
    // Accept both `∃R.body` (Some) and `≥n R.body` (Min with n ≥ 1).
    // Min(n, R, C) implies ∃R.C for n ≥ 1, so lowering Min as Some is
    // a sound under-approximation: the saturator picks up an
    // existential fact, the precise cardinality is left to the
    // tableau path. Min(0, ...) is trivially true and contributes
    // nothing — skip.
    let (role, body) = match pool.get(c) {
        ConceptExpr::Some(role, body) => (role, body),
        ConceptExpr::Min(n, role, body) if *n >= 1 => (role, body),
        _ => return None,
    };
    if role.is_inverse() {
        return None;
    }
    // Nominal body `∃R.{a}`: emit the bare per-individual NomKey, NOT a
    // range-wrapped synthetic. The wrap (`NomKey ⊓ Range(R)`) would make
    // the fact target a fresh synthetic, defeating the `abox_nominal_reach`
    // lookup in `process_fact` (keyed on the bare NomKey). Dropping the
    // range-typing of the witness is a sound under-approximation — the
    // nominal fold needs only the NomKey identity.
    if let ConceptExpr::Nominal(ind) = pool.get(*body) {
        return Some((role.role_id(), tseitin.introduce_nominal(*ind)));
    }
    // `∃R.⊤` (ObjectSomeValuesFrom(R, owl:Thing)): the ⊤ filler has no
    // atomic_or_tseitin body, so previously this made no fact and the subject never
    // got an R-marker — the domain rule (`∃R.⊤ ⊑ C` = domain(R)=C) then never fired
    // on it. Emit a fact to the per-role ⊤-witness so the domain inference fires (e.g.
    // `A ≡ ∃R.⊤`, `B ≡ ∃R.⊤` ⟹ A ≡ B via domain(R) ⊒ {A,B}). Sound: the witness
    // stands for "an R-successor" (`∃R⁻.⊤`), and its only subsumers are the ranges
    // of R and every `⊤ ⊑ C` (#435, `top_witness_subsumers`), both true of every
    // R-successor.
    if matches!(pool.get(*body), ConceptExpr::Top) {
        return Some((
            role.role_id(),
            tseitin.introduce_top_witness(role.role_id()),
        ));
    }
    let extras = effective_ranges
        .get(&role.role_id())
        .map_or(&[][..], Vec::as_slice);
    let body_id = atomic_or_tseitin_body_with_extras(
        *body,
        extras,
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
        // This body hangs off a `role` edge, so a nested existential inside
        // it can compose with `role` (issue #84).
        Some(role.role_id()),
        Pos::Fact,
    )?;
    Some((role.role_id(), body_id))
}

/// ⊤-weakening fallback for an RHS existential whose body
/// [`atomic_existential_rhs`] refuses (a union filler, a negation, any
/// out-of-fragment shape): `X ⊑ ∃R.body` entails `X ⊑ ∃R.⊤` for EVERY body,
/// so emit the fact to the same per-role ⊤-witness the `∃R.⊤` arm
/// uses. That is all the domain machinery needs — `DomainSub` walks
/// `role_super`, so `Domain(S)` for every told super `S ⊒ R` now fires on
/// `X` even though the filler itself stays unrepresented (the COSMO shape
/// behind issue #180: `CoveringSomething ⊑ ∃hadObjectCovered.(A ⊔ B)`,
/// `hadObjectCovered ⊑ hadObjectTouched`, `Domain(hadObjectTouched) =
/// Touching` was silently missed because the union dropped the whole fact).
///
/// **Sound in the ⊑-FACT direction ONLY.** The callers are the two
/// Atomic-LHS sites that push a one-directional `ExistentialFact`; do NOT
/// route this through any site that mints a two-way (equivalent) marker —
/// `M ≡ ∃R.⊤` in trigger position would fire `M` on any class with any
/// R-successor, asserting the original (stronger) head off the weakened
/// premise. The And-LHS arm therefore still drops these bodies.
///
/// The ⊤-witness carries only what every `R`-successor has (the ranges of `R`
/// and every `⊤ ⊑ C`, #435), so the triggers this fact can feed are `∃R.⊤ ⊑ Z`
/// forms (domain axioms, `≡ ∃R.⊤` definitions) and `∃R.F ⊑ Z` with `F` such a
/// range or `⊤`-subsumer — each genuinely entailed by "X has SOME R-successor".
fn top_weakened_existential_rhs(
    c: ConceptId,
    pool: &ConceptPool,
    tseitin: &mut TseitinAllocator,
) -> Option<(RoleId, ClassId)> {
    let (role, body) = match pool.get(c) {
        ConceptExpr::Some(role, body) => (role, body),
        ConceptExpr::Min(n, role, body) if *n >= 1 => (role, body),
        _ => return None,
    };
    if role.is_inverse() {
        return None;
    }
    // A provably-⊥ filler must NOT be weakened to ⊤ — `∃R.⊥ ⊑ ⊥` and the
    // bot-key arm in `atomic_or_tseitin_body_with_extras` carries that
    // emptiness; weakening would hide it. `atomic_existential_rhs` handles
    // it when the flag is on; when it is off the axiom drops as before.
    if concept_is_provably_bot(*body, pool) {
        return None;
    }
    Some((
        role.role_id(),
        tseitin.introduce_top_witness(role.role_id()),
    ))
}

/// Extras for the filler of an `inner`-edge that hangs off an `outer`-edge:
/// `Range(inner)` plus, when `outer ∘ inner ⊑ sup` is a declared chain,
/// `Range(sup)` (issue #84).
///
/// **Why the chain range belongs HERE and not in `effective_ranges[inner]`.**
/// The issue's own analysis rules the latter out as unsound, and it is right: a
/// bare `inner`-successor with no `outer`-predecessor is not a `sup`-successor
/// and must not inherit `Range(sup)`. But at THIS site the `outer` step is
/// present by construction — we are lowering `∃outer.∃inner.X` — so the
/// composed edge really does exist:
///
/// ```text
/// outer(x,y), inner(y,z), outer ∘ inner ⊑ sup  ⟹  sup(x,z)  ⟹  z ∈ Range(sup)
/// ```
///
/// So `∃outer.∃inner.X` and `∃outer.∃inner.(X ⊓ Range(sup))` denote the SAME
/// class, exactly as `∃R.B` and `∃R.(B ⊓ Range(R))` do for the plain case in
/// [`range_extras`] — this is a logical identity, hence sound and
/// completeness-preserving by construction, and a differing closure would be a
/// bug rather than a trade-off.
///
/// `chain_ranges` is keyed on the ORDERED pair, and its values come from
/// `effective_ranges[sup]` rather than `role_ranges[sup]`, so a range declared
/// on a SUPER-role of the chain head is picked up too.
/// The `MinKey` for a top-level `≥n R.B` (`n ≥ 2`, non-inverse `R`), with `B` lowered
/// exactly as a trigger body lowers it (`nested_extras(.., None, R)`, outer role `Some(R)`), so
/// the key an assertion seeds is the one a definition's trigger waits on. `None` for any other
/// concept or an unlowerable `B`.
fn top_level_min_key(
    c: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<ClassId> {
    let ConceptExpr::Min(n, role, inner) = pool.get(c) else {
        return None;
    };
    min_key_of(
        (*n, *role, *inner),
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
    )
}

/// [`top_level_min_key`] for `(n, R, B)`, whether or not the pool has `≥n R.B`.
fn min_key_of(
    (n, role, inner): (u32, Role, ConceptId),
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<ClassId> {
    if n < 2 || role.is_inverse() {
        return None;
    }
    let r = role.role_id();
    if min_top_key_applies(n, role, inner, pool) {
        let witness = tseitin.introduce_top_witness(r);
        return Some(tseitin.introduce_min_key(n, r, witness, rules));
    }
    let body = atomic_or_tseitin_body_with_extras(
        inner,
        &nested_extras(effective_ranges, chain_ranges, None, r),
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
        Some(r),
        Pos::Fact,
    )?;
    Some(tseitin.introduce_min_key(n, r, body, rules))
}

/// The classes that a told `≤k R.E` excludes, one for each at-most among `c` itself and its
/// top-level `And` operands: the `MinKey` of `≥k+1 R.E`, or for `k = 0` the marker of `∃R.E`.
/// The caller makes each of them disjoint with whatever is `⊑ c`.
///
/// `≤k R.E ⊓ ≥k+1 R.E ⊑ ⊥` is what the two mean, and a class gets the key or the marker only
/// where `≥k+1 R.E` or `∃R.E` holds. The key's body is `E` with the ranges of `R`, which is no
/// weaker: every `R`-successor is in them.
///
/// Left out: inverse roles, an `E` with no lowering, and roles with data values
/// ([`roles_with_values`]).
fn excluded_by_at_most(
    c: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Vec<ClassId> {
    if !sat_distinct_min_enabled() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for op in self_or_conjuncts(c, pool) {
        let ConceptExpr::Max(k, role, inner) = pool.get(op) else {
            continue;
        };
        let r = role.role_id();
        if role.is_inverse() || rules.roles_with_values.contains(&r) {
            continue;
        }
        let excluded = match k.checked_add(1) {
            None => None,
            Some(1) if matches!(pool.get(*inner), ConceptExpr::Top) => {
                Some(tseitin.introduce_top_marker(r, rules))
            }
            Some(1) => existential_body_alternatives(
                *inner,
                pool,
                rules,
                tseitin,
                effective_ranges,
                chain_ranges,
            )
            .map(|bodies| match bodies[..] {
                [body] => tseitin.introduce_existential_marker(r, body, rules),
                _ => tseitin.introduce_union_existential_marker(r, bodies, rules),
            }),
            Some(n) => min_key_of(
                (n, *role, *inner),
                pool,
                rules,
                tseitin,
                effective_ranges,
                chain_ranges,
            ),
        };
        out.extend(excluded);
    }
    out
}

/// The roles that have data values for successors (`DKey` fillers or ranges), with all their
/// super-roles, and the roles below a role that has them. When two values are the same one
/// is not for the counting of successors to say.
fn roles_with_values(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
) -> HashSet<RoleId> {
    let is_value =
        |id: ClassId| owl_dl_core::convert::is_dkey_iri(internal.vocabulary.class_iri(id));
    let pool = &internal.concepts;
    // Through the Boolean operators only: in `∃r.∃p.v` it is `p` that has the value.
    let with_value = |c: ConceptId| {
        let mut todo = vec![c];
        while let Some(c) = todo.pop() {
            match pool.get(c) {
                ConceptExpr::Atomic(id) if is_value(*id) => return true,
                ConceptExpr::And(ops) | ConceptExpr::Or(ops) => todo.extend(ops),
                ConceptExpr::Not(op) => todo.push(*op),
                _ => {}
            }
        }
        false
    };
    let mut direct: HashSet<RoleId> = HashSet::new();
    if !(0..internal.vocabulary.num_classes()).any(|i| {
        is_value(ClassId::new(
            u32::try_from(i).expect("class count fits in u32"),
        ))
    }) {
        return direct;
    }
    for expr in pool.iter_exprs() {
        if let ConceptExpr::Some(role, inner)
        | ConceptExpr::All(role, inner)
        | ConceptExpr::Min(_, role, inner)
        | ConceptExpr::Max(_, role, inner) = expr
            && !direct.contains(&role.role_id())
            && with_value(*inner)
        {
            direct.insert(role.role_id());
        }
    }
    for ax in &internal.axioms {
        if let Axiom::ObjectPropertyRange { role, range } = ax
            && with_value(*range)
        {
            direct.insert(role.role_id());
        }
    }
    let mut all = direct.clone();
    for (r, supers) in role_super {
        if direct.contains(r) || supers.iter().any(|s| direct.contains(s)) {
            all.insert(*r);
            all.extend(supers);
        }
    }
    all
}

/// #297: an unqualified `≥n R` (`n ≥ 2`) gets a `MinKey` whose body is `R`'s ⊤-witness,
/// which [`WorklistEngine::fire_distinct_min`] reads as "any filler". Without the flag
/// the `⊤` filler does not lower and the axiom is dropped, as before.
fn min_top_key_applies(n: u32, role: Role, inner: ConceptId, pool: &ConceptPool) -> bool {
    n >= 2
        && !role.is_inverse()
        && sat_distinct_min_enabled()
        && matches!(pool.get(inner), ConceptExpr::Top)
}

/// `c` itself or its top-level `And` operands.
fn self_or_conjuncts(c: ConceptId, pool: &ConceptPool) -> Vec<ConceptId> {
    match pool.get(c) {
        ConceptExpr::And(ops) => ops.to_vec(),
        _ => vec![c],
    }
}

fn nested_extras(
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
    outer: Option<RoleId>,
    inner: RoleId,
) -> Vec<ClassId> {
    let mut out = range_extras(effective_ranges, inner).to_vec();
    if let Some(o) = outer
        && let Some(extra) = chain_ranges.get(&(o, inner))
    {
        out.extend_from_slice(extra);
    }
    out.sort_unstable_by_key(|c| c.index());
    out.dedup();
    out
}

/// The domain subsumers of a GCI head `C` in `∃r.⊤ ⊑ C`, lowering NON-ATOMIC
/// conjuncts to markers instead of discarding them (#114).
///
/// `∃r.⊤ ⊑ C` is the GCI spelling of `ObjectPropertyDomain(r, C)`, and
/// `⊑ C₁ ⊓ … ⊓ Cₙ` is exactly `⊑ C₁` and … and `⊑ Cₙ`, so splitting the head is a
/// logical identity. Each conjunct then becomes a `role_domains` entry.
///
/// **The bug this closes was the worst shape in this file's D10 family.**
/// `atomic_operands_on_right` keeps only `Atomic` operands and returns
/// `Vec::new()` for anything else, so `∃r.⊤ ⊑ ∃s.S` pushed NOTHING and the axiom
/// vanished — while `is_el_concept` admits `∃s.S`, so the gate certified the
/// ontology **pure-EL**, the fragment where the saturator is claimed complete on
/// its own and no tableau runs at all. `classify` returned zero rows with
/// `incomplete: false` and `dropped: {}` where both Konclude and `HermiT` derive
/// `X ⊑ Z`. The mixed head `P ⊓ ∃s.S` was subtler still: the atomic conjunct
/// survived, so the answer looked partially right.
///
/// A non-atomic conjunct is lowered by the same
/// `atomic_or_tseitin_body_with_extras` every other RHS site uses, which for an
/// `∃` body mints the EQUIVALENT (two-way) marker — that is what makes the head's
/// own consequences reachable, so a downstream `∃s.S ⊑ Z` trigger fires on the
/// marker and the domain carries `Z` through to every `r`-source.
///
/// **The gate and this decomposer are aligned by construction, which is the point.**
/// `is_el_concept` admits exactly `Top` / `Atomic` / `Bot` / `And` of those /
/// `Some(non-inverse, …)`; `Bot` and `Top` heads are handled by their own arms
/// before this is reached, and the marker machinery covers `Atomic`, `And` and
/// `Some`. So on any head the gate is willing to certify pure-EL, the lowering
/// succeeds. A head that does NOT lower is by that token outside the certified
/// fragment, and returning nothing for it is the pre-existing sound
/// under-approximation — never a silent miss under a completeness claim.
///
/// **ONE PATH, BY DELIBERATE SUBTRACTION.** Earlier versions split the top-level
/// `And` themselves and short-circuited an `Atomic` head. Sabotage showed BOTH
/// branches were equivalent-not-load-bearing: removing either left all six canaries
/// green, because `atomic_or_tseitin_body_with_extras` already lowers a conjunctive
/// head (through `atomic_classes_with_existential_markers`) and already returns the
/// bare id for an atomic one. Rather than add tests pinning branches nothing needs,
/// the branches are gone — the two mutations that survived are now unconstructible.
/// If profiling ever wants the atomic short-circuit back, note that it is a pure
/// optimisation whose absence no canary can detect.
///
/// Sound in the FP direction regardless: every id returned is a genuine subsumer of
/// the head, so a domain entry can only add entailed consequences.
fn domain_heads_el(
    sup: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Vec<ClassId> {
    atomic_or_tseitin_body_with_extras(
        sup,
        &[],
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
        None,
        Pos::Fact,
    )
    .into_iter()
    .collect()
}

/// The atomic conjuncts a domain/range filler decomposes into — possibly a
/// STRICT SUBSET of its conjuncts (#119), possibly empty.
///
/// `C` alone when `C` is atomic; each operand when `C` is an `And`, recursively
/// — including operands that are themselves non-atomic, which contribute
/// nothing rather than aborting the whole walk. `ObjectPropertyDomain(r, P ⊓ Q)`
/// is `∃r.⊤ ⊑ P ⊓ Q`, which is exactly `∃r.⊤ ⊑ P` and `∃r.⊤ ⊑ Q` — for a
/// FULLY-ATOMIC filler this is a logical identity, hence sound and
/// completeness-preserving by construction (#110); see the PARTIAL-case
/// caveat below for a filler that isn't. Before #110, only the fully-atomic
/// case was accepted and a conjunctive
/// filler was silently DROPPED whole: `classify` returned zero rows with
/// `incomplete: false` under a banner certifying the fragment complete, while
/// both peer reasoners derived the pairs and rustdl's own `subclass` proved
/// them.
///
/// PARTIAL DECOMPOSITION, not all-or-nothing (#119 — #110 shipped all-or-
/// nothing on purpose, and that was itself the residual bug). A filler mixing
/// atomic and non-atomic parts (say `P ⊓ ∃s.Z`) now contributes its atomic
/// conjuncts (`P`) and drops only the part it cannot represent (`∃s.Z`).
/// `Domain(r, P ⊓ Z)` semantically means `∃r.⊤ ⊑ P` AND `∃r.⊤ ⊑ Z`; asserting
/// only the first is a WEAKER (more permissive) constraint than the true
/// axiom, so this can only MISS the `Z`-derived subsumptions, never assert a
/// false one — the same direction of risk as every other domain/range
/// completeness fix in this file. Unlike `DataUnionOf` (where keeping half a
/// union NARROWS a range and manufactures a clash), a domain/range filler
/// narrows nothing: each conjunct is an independent, separately-true
/// constraint, so dropping one just drops an independent constraint.
///
/// Partial DECOMPOSITION is sound; partial ADMISSION to the fragment gate is
/// NOT (the D10 shape #110 exists to close) — `is_atomic_or_trivial_concept`
/// in `owl-dl-reasoner::classify` still refuses any non-atomic filler outright
/// (a `Bot`/`Top` in a domain/range filler is orthogonal — its own arms of the
/// `ObjectPropertyDomain`/`Range` match already run first), so a partly-atomic
/// filler is never certified `PureEl` even though the engine now derives part
/// of it. Do NOT loosen that gate to match this function.
/// Which side of a role an `ObjectProperty{Domain,Range}` axiom constrains.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Domain,
    Range,
}

/// Does this (side, polarity) combination constrain the role's SOURCES?
///
/// `Domain(r, …)` and `Range(r⁻, …)` do; `Range(r, …)` and `Domain(r⁻, …)`
/// constrain its TARGETS instead. **This is the single home of that rule** — Pass 1
/// and BOTH provenance mirrors call it, because a mirror that decides polarity
/// independently is exactly how #110 became #118/#119.
const fn constrains_sources(side: Side, role: Role) -> bool {
    matches!(side, Side::Domain) != role.is_inverse()
}

/// Lower `ObjectPropertyDomain`/`ObjectPropertyRange`, in EITHER role polarity.
///
/// **`Domain(r⁻, C) ≡ Range(r, C)` and `Range(r⁻, C) ≡ Domain(r, C)`** — logical
/// identities, hence sound and completeness-preserving by construction (#125).
/// `Role::role_id` returns the underlying `r` for both polarities, so the ONLY
/// thing an inverse changes is which table receives the classes; that is why this
/// is a table flip and not a new rule.
///
/// Before #125 both arms did nothing at all on an inverse role, under the comment
/// *"inverse-role domain = forward range; handled by the tableau"*. The identity
/// was right and the conclusion was false comfort for `classify`: the pair was
/// SILENTLY missed — `direct_subsumptions: []` with `incomplete: false` and
/// `dropped: {}`, while `subclass` said `yes` and both oracles derived it.
///
/// `⊥` poisons the role in either polarity and on either side: `Domain(r⁻, ⊥)` is
/// `Range(r, ⊥)`, and both say no `r`-edge can exist in any model.
///
/// The two sides are ONE function on purpose. They were parallel code, and this
/// file has already paid for that once — #110 changed the real Pass 1 and left the
/// provenance mirrors behind, which is the whole of #118/#119.
fn lower_domain_or_range(
    role: Role,
    filler: ConceptId,
    side: Side,
    pool: &ConceptPool,
    rules: &mut ElRules,
) {
    if matches!(pool.get(filler), ConceptExpr::Bot) {
        rules.poisoned_roles.insert(role.role_id());
        return;
    }
    // `Domain(r, …)` and `Range(r⁻, …)` both constrain r's SOURCES; the other two
    // combinations constrain its TARGETS.
    let targets_sources = constrains_sources(side, role);
    // `Domain(r, P ⊓ Q)` ≡ `∃r.⊤ ⊑ P` AND `∃r.⊤ ⊑ Q` — a logical identity, so
    // splitting is sound (#110); a non-atomic part contributes nothing rather than
    // dropping the whole filler (#119).
    for op in unlowered::active()
        .then(|| self_or_conjuncts(filler, pool))
        .into_iter()
        .flatten()
    {
        if !matches!(pool.get(op), ConceptExpr::Atomic(_) | ConceptExpr::Top) {
            unlowered::note("domain-range-nonatomic", op);
        }
    }
    let ids = atomic_conjuncts(pool, filler);
    if ids.is_empty() {
        return;
    }
    let table = if targets_sources {
        &mut rules.role_domains
    } else {
        &mut rules.role_ranges
    };
    table.entry(role.role_id()).or_default().extend(ids);
}

fn atomic_conjuncts(pool: &ConceptPool, c: ConceptId) -> Vec<ClassId> {
    let mut out = Vec::new();
    collect_atomic_conjuncts(pool, c, &mut out);
    out
}

fn collect_atomic_conjuncts(pool: &ConceptPool, c: ConceptId, out: &mut Vec<ClassId>) {
    owl_dl_core::nesting::deep(|| match pool.get(c) {
        ConceptExpr::Atomic(id) => out.push(*id),
        ConceptExpr::And(ops) => {
            for op in ops {
                collect_atomic_conjuncts(pool, *op, out);
            }
        }
        _ => {}
    });
}

/// `effective_ranges[r]`, or an empty slice for a role with no range.
///
/// Issue #81: every site that builds an existential witness must fold the
/// role's own range into that witness — `Range(R)` makes `∃R.B` and
/// `∃R.(B ⊓ Range(R))` the SAME class, so folding is a logical identity, and
/// the folded form is what lets a downstream `B ⊓ Range(R) ⊑ …` trigger fire.
/// Reading the map through one helper is what keeps the four marker sites
/// from drifting apart again.
fn range_extras(effective_ranges: &HashMap<RoleId, Vec<ClassId>>, role: RoleId) -> &[ClassId] {
    effective_ranges.get(&role).map_or(&[][..], Vec::as_slice)
}

/// Lower a concept used as an existential's body to a single atomic
/// class id: if it's already atomic, return it; if it's an `And` of
/// all-atomic operands, Tseitin-introduce a synthetic class that's
/// equivalent to the intersection and return that.
fn atomic_or_tseitin_body(
    body: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<ClassId> {
    atomic_or_tseitin_body_with_extras(
        body,
        &[],
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
        None,
        Pos::Trigger,
    )
}

/// #279 [`sat_nominal_edges_enabled`]: a `TBox` nominal `{a}` stands for a named
/// individual, so its `ABox` facts are facts about `NomKey(a)`. Seeds, for every
/// individual reached from a `TBox` nominal along property assertions and
/// `SameIndividual` (both directions, up to [`NOMINAL_EDGE_REACH_CAP`]):
///
/// * `ObjectPropertyAssertion(S, a, c)` as the fact `NomKey(a) ⊑ ∃S.NomKey(c)`, plus
///   `NomKey(c) ⊑ Range` for the ranges of `S` and its super-roles (an
///   inverse-role assertion is read forwards, from `c` to `a`); and, for each minimal
///   named `T` with `S⁻ ⊑ T` (a declared inverse, symmetry, or a sub-role of an
///   inverse), the reverse fact `NomKey(c) ⊑ ∃T.NomKey(a)`, through which `T`'s domain
///   and range reach the right individual. Not for a `T` under a transitive role or a
///   role-chain leg (cost; see the inline comment), except a symmetric `S`'s own;
/// * `SameIndividual(a, b)` as `NomKey(a) ⊑ NomKey(b)` and back;
/// * the equalities that functional and inverse-functional roles force between
///   asserted successors (`a S b`, `a S c`, `S ⊑ F`, `Functional(F)` ⟹ `b = c`),
///   starting from asserted `SameIndividual` and closed under each other, as
///   `NomKey(b) ≡ NomKey(c)`.
///
/// Class assertions of reached individuals are typed later by the nominal typing
/// pass. Every seeded fact is an asserted fact, so this only adds entailed
/// subsumptions; the saturator then derives what the edges give through `∃`
/// triggers and definitions (`X ⊑ ∃R.{a}`, `a S c`, `c : E`, `W ≡ ∃R.∃S.E` gives
/// `X ⊑ W`). It cannot read `∃S⁻` written with `ObjectInverseOf`, so those uses of an
/// edge stay with the wedge; a named inverse is covered by the reverse fact.
/// `c` is `∃p.DKey(v)`, a lowered `DataPropertyAssertion`. #302 leaves these out: on
/// `ore_ont_10929` (110k data assertions, ~10k individuals reached from one nominal) seeding
/// them took saturation from 0.3 s to 39 s for an identical answer. Their atomic part is
/// still seeded by the `RUSTDL_NOMINAL_TYPING` pass, as before.
fn is_data_value_assertion(c: ConceptId, internal: &InternalOntology) -> bool {
    match internal.concepts.get(c) {
        ConceptExpr::Some(_, body) => matches!(
            internal.concepts.get(*body),
            ConceptExpr::Atomic(id)
                if owl_dl_core::convert::is_dkey_iri(internal.vocabulary.class_iri(*id))
        ),
        _ => false,
    }
}

/// The individuals named by a nominal anywhere inside `c`.
fn nominals_in(c: ConceptId, pool: &ConceptPool, out: &mut Vec<IndividualId>) {
    pool.any_subconcept(c, |expr| {
        if let ConceptExpr::Nominal(ind) = expr {
            out.push(*ind);
        }
        false
    });
}

/// The individuals named by a nominal inside `c` without passing through a disjunction.
/// `ObjectOneOf` with several members lowers to `Or`, which the saturator reads only through
/// the common-subsumer under-approximation, so its members' stand-ins never feed a trigger;
/// counting them would let one enumeration of the `ABox` individuals name them all (#298).
fn reachable_nominals_in(c: ConceptId, pool: &ConceptPool, out: &mut Vec<IndividualId>) {
    pool.visit_subconcepts(c, |expr| match expr {
        ConceptExpr::Nominal(ind) => {
            out.push(*ind);
            Visit::Operands
        }
        ConceptExpr::Or(_) => Visit::Skip,
        _ => Visit::Operands,
    });
}

/// #298: the individuals named by a nominal `{a}` the saturator can reach, outside any
/// disjunction, closed under `SameIndividual` (not every individual that got a stand-in:
/// `build_abox_nominal_reach` gives one to every individual on a transitive-role edge). Read
/// from the axioms, not the concept pool, which `HyperCache::build` fills with `{x}` for its
/// own `ABox` axioms.
fn nominal_named_individuals(internal: &InternalOntology) -> HashSet<IndividualId> {
    let mut named = Vec::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                reachable_nominals_in(*sub, &internal.concepts, &mut named);
                reachable_nominals_in(*sup, &internal.concepts, &mut named);
            }
            Axiom::ClassAssertion { class, .. } => {
                reachable_nominals_in(*class, &internal.concepts, &mut named);
            }
            Axiom::EquivalentClasses(cs) => {
                for &c in cs {
                    reachable_nominals_in(c, &internal.concepts, &mut named);
                }
            }
            _ => {}
        }
    }
    let mut named: HashSet<IndividualId> = named.into_iter().collect();
    // `SameIndividual(a b)` with `a` named: `b`'s edges are `a`'s too.
    let groups: Vec<&Vec<IndividualId>> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::SameIndividual(inds) => Some(inds),
            _ => None,
        })
        .collect();
    let mut grew = !named.is_empty();
    while grew {
        grew = false;
        for inds in &groups {
            if inds.iter().any(|i| named.contains(i)) {
                for &i in *inds {
                    grew |= named.insert(i);
                }
            }
        }
    }
    named
}

fn seed_nominal_abox_edges(
    internal: &InternalOntology,
    role_super: &HashMap<RoleId, HashSet<RoleId>>,
    tseitin: &mut TseitinAllocator,
    rules: &mut ElRules,
) {
    let mut adj: HashMap<IndividualId, Vec<IndividualId>> = HashMap::new();
    let mut class_linked: Vec<IndividualId> = Vec::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::ObjectPropertyAssertion {
                subject, object, ..
            } => {
                adj.entry(*subject).or_default().push(*object);
                adj.entry(*object).or_default().push(*subject);
            }
            Axiom::SameIndividual(inds) => {
                for w in inds.windows(2) {
                    adj.entry(w[0]).or_default().push(w[1]);
                    adj.entry(w[1]).or_default().push(w[0]);
                }
            }
            // #302: `c : ∃S.{a}` links `c` to `a` the way `c S a` does.
            Axiom::ClassAssertion { class, individual } if sat_nominal_complex_types_enabled() => {
                let mut named = Vec::new();
                nominals_in(*class, &internal.concepts, &mut named);
                for a in named {
                    if a != *individual {
                        class_linked.push(*individual);
                        class_linked.push(a);
                        adj.entry(*individual).or_default().push(a);
                        adj.entry(a).or_default().push(*individual);
                    }
                }
            }
            _ => {}
        }
    }
    // #302 item 2: `c : Y` with a told `Y ⊑ ∃S.{a}` (or a told sub-class of such a `Y`)
    // links `c` to `a`: Phase 2d then gives `N_c` that edge, but only if `c` has a stand-in.
    if sat_nominal_complex_types_enabled() {
        let ind_of: HashMap<ClassId, IndividualId> = tseitin
            .nominal_by_ind
            .iter()
            .map(|(&i, &k)| (k, i))
            .collect();
        let mut reaches: HashMap<ClassId, Vec<IndividualId>> = HashMap::new();
        for f in &rules.existential_facts {
            if let Some(&a) = ind_of.get(&f.target)
                && !ind_of.contains_key(&f.sub)
            {
                reaches.entry(f.sub).or_default().push(a);
            }
        }
        if !reaches.is_empty() {
            let mut down: HashMap<ClassId, Vec<ClassId>> = HashMap::new();
            for e in &rules.atomic_subsumptions {
                down.entry(e.sup).or_default().push(e.sub);
            }
            let mut stack: Vec<ClassId> = reaches.keys().copied().collect();
            while let Some(y) = stack.pop() {
                let targets = reaches[&y].clone();
                for &z in down.get(&y).map_or(&[][..], Vec::as_slice) {
                    let e = reaches.entry(z).or_default();
                    let before = e.len();
                    e.extend(targets.iter().copied());
                    e.sort_unstable();
                    e.dedup();
                    if e.len() != before {
                        stack.push(z);
                    }
                }
            }
            for ax in &internal.axioms {
                if let Axiom::ClassAssertion { class, individual } = ax {
                    for y in atomic_operands_on_right(*class, &internal.concepts) {
                        for &a in reaches.get(&y).map_or(&[][..], Vec::as_slice) {
                            if a != *individual {
                                class_linked.push(*individual);
                                class_linked.push(a);
                                adj.entry(*individual).or_default().push(a);
                                adj.entry(a).or_default().push(*individual);
                            }
                        }
                    }
                }
            }
        }
    }
    if adj.is_empty() {
        return;
    }
    let mut seeds: Vec<IndividualId> = tseitin
        .nominal_by_ind
        .keys()
        .filter(|i| !tseitin.quiet_nominals.contains(i))
        .copied()
        .collect();
    seeds.sort_unstable();
    let mut reach: HashSet<IndividualId> = seeds.iter().copied().collect();
    let mut queue: VecDeque<IndividualId> = seeds.into_iter().collect();
    while let Some(i) = queue.pop_front() {
        for &j in adj.get(&i).map_or(&[][..], Vec::as_slice) {
            if reach.len() >= NOMINAL_EDGE_REACH_CAP {
                break;
            }
            if reach.insert(j) {
                queue.push_back(j);
            }
        }
    }
    // Both ends of a class-assertion link may have no edge to seed, so give them stand-ins
    // here; their class assertions are lowered after this pass.
    for &c in &class_linked {
        if reach.contains(&c) {
            tseitin.introduce_nominal(c);
        }
    }
    let ranges_of = |r: RoleId, rules: &ElRules| -> Vec<ClassId> {
        let mut out: Vec<ClassId> = rules.role_ranges.get(&r).cloned().unwrap_or_default();
        for s in role_super.get(&r).into_iter().flatten() {
            out.extend(rules.role_ranges.get(s).into_iter().flatten().copied());
        }
        out.sort_unstable_by_key(|c| c.index());
        out.dedup();
        out
    };
    // Reverse facts: `a S c` with `S⁻ ⊑ T` (named `T`) is `c T a`. And the
    // functional / inverse-functional roles, as signed roles `F` with `Functional(F)`.
    let functional: Vec<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(r) => Some(*r),
            Axiom::InverseFunctionalRole(r) => Some(r.flip()),
            _ => None,
        })
        .collect();
    let signed = (has_polarity_axioms(internal) || !functional.is_empty())
        .then(|| build_signed_role_hierarchy(internal));
    let mut reverse_of: HashMap<RoleId, Vec<RoleId>> = HashMap::new();
    let mut composing_reverse_of: HashMap<RoleId, Vec<RoleId>> = HashMap::new();
    let named_by_nominal = nominal_named_individuals(internal);
    if let Some(h) = signed.as_ref().filter(|_| has_polarity_axioms(internal)) {
        let num_roles = u32::try_from(internal.vocabulary.num_roles()).unwrap_or(u32::MAX);
        for t in 0..num_roles {
            let t = RoleId::new(t);
            for sub in h.signed_sub_roles(Role::named(t)) {
                if sub.is_inverse() {
                    reverse_of.entry(sub.role_id()).or_default().push(t);
                }
            }
        }
        // No reverse fact for a role under a transitive role or a role-chain leg: it
        // feeds the saturator's chain and transitivity rules, which then materialise
        // closures over every reached individual. On family.ofn
        // (`hasAncestor ∘ isAncestorOf ⊑ isBloodRelationOf` and seven transitive roles)
        // that took classify from 10 s to 238 s. Fewer facts, so still sound.
        let mut composing: HashSet<RoleId> = HashSet::new();
        for ax in &internal.axioms {
            match ax {
                Axiom::TransitiveRole(r) => {
                    composing.insert(r.role_id());
                }
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Chain(legs),
                    ..
                } => composing.extend(legs.iter().map(|r| r.role_id())),
                _ => {}
            }
        }
        let feeds_composition = |t: RoleId| {
            composing.contains(&t)
                || role_super
                    .get(&t)
                    .is_some_and(|sup| sup.iter().any(|s| composing.contains(s)))
        };
        // #298: the composing ones are kept aside, for subjects named by a nominal.
        if sat_nominal_composing_reverse_enabled() {
            for (&s_role, v) in &reverse_of {
                let held: Vec<RoleId> = v
                    .iter()
                    .copied()
                    .filter(|&t| t != s_role && feeds_composition(t))
                    .collect();
                if !held.is_empty() {
                    composing_reverse_of.insert(s_role, held);
                }
            }
        }
        // A symmetric role's own reverse edge is exempt: it feeds the same role the
        // forward edge already does, and #282 seeded it at no measured cost.
        for (&s_role, v) in &mut reverse_of {
            v.retain(|&t| t == s_role || !feeds_composition(t));
        }
        // Only the minimal `T`s: `c T a` with `T ⊑ T'` already gives `c T' a` through the
        // saturator's own named role hierarchy, so seeding every super-role as well
        // multiplied the facts (family.ofn: 1,482 → 9,057 facts, 10 s → 238 s). Of a set
        // of equivalent roles only the lowest id is kept.
        let below = |x: RoleId, y: RoleId| role_super.get(&x).is_some_and(|sup| sup.contains(&y));
        for v in reverse_of
            .values_mut()
            .chain(composing_reverse_of.values_mut())
        {
            v.sort_unstable_by_key(|r| r.index());
            v.dedup();
            let all = v.clone();
            v.retain(|&t| {
                !all.iter()
                    .any(|&u| u != t && below(u, t) && (!below(t, u) || u.index() < t.index()))
            });
        }
    }
    let push_edge = |from: IndividualId,
                     role: RoleId,
                     to: IndividualId,
                     i: Option<usize>,
                     tseitin: &mut TseitinAllocator,
                     rules: &mut ElRules| {
        let (n_from, n_to) = (
            tseitin.introduce_nominal(from),
            tseitin.introduce_nominal(to),
        );
        if let Some(i) = i {
            rules
                .late_fact_axiom
                .push((rules.existential_facts.len(), i));
        }
        rules.existential_facts.push(ExistentialFact {
            sub: n_from,
            role,
            target: n_to,
        });
        for rng in ranges_of(role, rules) {
            if let Some(i) = i {
                rules
                    .late_sub_axiom
                    .push((rules.atomic_subsumptions.len(), i));
            }
            rules.atomic_subsumptions.push(AtomicSubsumption {
                sub: n_to,
                sup: rng,
            });
        }
    };
    let mut edges: Vec<(IndividualId, RoleId, IndividualId)> = Vec::new();
    let mut same: Vec<(IndividualId, IndividualId)> = Vec::new();
    for (i, ax) in internal.axioms.iter().enumerate() {
        match ax {
            Axiom::ObjectPropertyAssertion {
                role,
                subject,
                object,
            } => {
                let (from, to) = if role.is_inverse() {
                    (*object, *subject)
                } else {
                    (*subject, *object)
                };
                if !reach.contains(&from) || !reach.contains(&to) {
                    continue;
                }
                push_edge(from, role.role_id(), to, Some(i), tseitin, rules);
                // A reverse fact rests on the role axioms too, which no single slot can
                // cite; leave it unattributed so `prove` flags the step instead of citing
                // only the assertion.
                for &t in reverse_of
                    .get(&role.role_id())
                    .map_or(&[][..], Vec::as_slice)
                {
                    push_edge(to, t, from, None, tseitin, rules);
                }
                // #298: a composing role's reverse fact, from a nominal-named subject only.
                if named_by_nominal.contains(&to) {
                    for &t in composing_reverse_of
                        .get(&role.role_id())
                        .map_or(&[][..], Vec::as_slice)
                    {
                        push_edge(to, t, from, None, tseitin, rules);
                    }
                }
                edges.push((from, role.role_id(), to));
            }
            Axiom::SameIndividual(inds) => {
                for w in inds.windows(2) {
                    if !reach.contains(&w[0]) || !reach.contains(&w[1]) {
                        continue;
                    }
                    same.push((w[0], w[1]));
                    let (x, y) = (
                        tseitin.introduce_nominal(w[0]),
                        tseitin.introduce_nominal(w[1]),
                    );
                    for (sub, sup) in [(x, y), (y, x)] {
                        rules
                            .late_sub_axiom
                            .push((rules.atomic_subsumptions.len(), i));
                        rules
                            .atomic_subsumptions
                            .push(AtomicSubsumption { sub, sup });
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(h) = signed.as_ref().filter(|_| !functional.is_empty()) {
        for (x, rep) in functional_equalities(&edges, &same, &functional, h) {
            let (nx, nr) = (tseitin.introduce_nominal(x), tseitin.introduce_nominal(rep));
            for (sub, sup) in [(nx, nr), (nr, nx)] {
                rules
                    .atomic_subsumptions
                    .push(AtomicSubsumption { sub, sup });
            }
        }
    }
    // `⊤ ⊑ C` holds of every individual. Since #444 `seed` broadcasts it to every
    // class, these stand-ins included, so this is redundant but harmless.
    if !rules.top_subsumers.is_empty() {
        let mut inds: Vec<IndividualId> = reach.into_iter().collect();
        inds.sort_unstable();
        let tops = rules.top_subsumers.clone();
        for ind in inds {
            let n = tseitin.introduce_nominal(ind);
            for &sup in &tops {
                rules
                    .atomic_subsumptions
                    .push(AtomicSubsumption { sub: n, sup });
            }
        }
    }
}

/// The equalities functional roles force between the individuals of asserted edges,
/// as `(individual, representative)` pairs for every individual merged into another.
/// `Functional(F)` (a signed role, so `InverseFunctional(G)` is `Functional(G⁻)`):
/// two edges `x S y`, `x S' y'` with `S, S' ⊑ F` give `y = y'`, and two edges with
/// `S⁻, S'⁻ ⊑ F` give `x = x'`; a role that is both (e.g. symmetric and functional)
/// is read both ways. Asserted `same` pairs start merged. Merges feed each other, so
/// this runs to a fixpoint.
fn functional_equalities(
    edges: &[(IndividualId, RoleId, IndividualId)],
    same: &[(IndividualId, IndividualId)],
    functional: &[Role],
    h: &RoleHierarchy,
) -> Vec<(IndividualId, IndividualId)> {
    fn find(uf: &mut HashMap<IndividualId, IndividualId>, x: IndividualId) -> IndividualId {
        let mut r = x;
        while let Some(&p) = uf.get(&r) {
            if p == r {
                break;
            }
            r = p;
        }
        let mut c = x;
        while let Some(&p) = uf.get(&c) {
            if p == r {
                break;
            }
            uf.insert(c, r);
            c = p;
        }
        r
    }
    // For each functional F, which edge roles count forwards and which backwards.
    let mut fwd: Vec<HashSet<RoleId>> = Vec::new();
    let mut bwd: Vec<HashSet<RoleId>> = Vec::new();
    for &f in functional {
        let (mut fs, mut bs) = (HashSet::new(), HashSet::new());
        for sub in h.signed_sub_roles(f) {
            if sub.is_inverse() {
                bs.insert(sub.role_id());
            } else {
                fs.insert(sub.role_id());
            }
        }
        fwd.push(fs);
        bwd.push(bs);
    }
    let mut uf: HashMap<IndividualId, IndividualId> = HashMap::new();
    for &(left, right) in same {
        let (left, right) = (find(&mut uf, left), find(&mut uf, right));
        if left != right {
            let (keep, merged) = if left.index() < right.index() {
                (left, right)
            } else {
                (right, left)
            };
            uf.insert(merged, keep);
        }
    }
    loop {
        let mut changed = false;
        for k in 0..functional.len() {
            // key: (functional index, the shared end) → the first other end seen.
            let mut first: HashMap<IndividualId, IndividualId> = HashMap::new();
            let readings = edges.iter().flat_map(|&(x, r, y)| {
                let f = fwd[k].contains(&r).then_some((x, y));
                let b = bwd[k].contains(&r).then_some((y, x));
                f.into_iter().chain(b)
            });
            for (shared, other) in readings {
                let shared = find(&mut uf, shared);
                let other = find(&mut uf, other);
                let Some(&seen) = first.get(&shared) else {
                    first.insert(shared, other);
                    continue;
                };
                // `seen` was a representative when stored, but a later merge may
                // have folded it into another; union only current representatives,
                // or a stale one could be pointed back at its own representative
                // and form a cycle `find` never leaves.
                let seen = find(&mut uf, seen);
                if seen != other {
                    let (a, b) = if seen.index() < other.index() {
                        (seen, other)
                    } else {
                        (other, seen)
                    };
                    uf.insert(b, a);
                    first.insert(shared, a);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut keys: Vec<IndividualId> = uf.keys().copied().collect();
    keys.sort_unstable();
    keys.into_iter()
        .filter_map(|x| {
            let r = find(&mut uf, x);
            (r != x).then_some((x, r))
        })
        .collect()
}

/// Populate [`ElRules::abox_nominal_reach`]: for each **transitive**
/// named role `R`, compute the transitive closure of `R` over named
/// individuals (`ObjectPropertyAssertion`s) and map each source's
/// `NomKey` to the `NomKey`s of all reachable individuals. Enables the
/// sound `X ⊑ ∃R.{a}`, `a R⁺ b` ⟹ `X ⊑ ∃R.{b}` propagation in
/// `process_fact`. No-op unless the ontology has transitive roles with
/// `ABox` edges.
fn build_abox_nominal_reach(
    internal: &InternalOntology,
    tseitin: &mut TseitinAllocator,
    rules: &mut ElRules,
) {
    use std::collections::BTreeSet;
    let mut transitive: HashSet<RoleId> = HashSet::new();
    for ax in &internal.axioms {
        if let Axiom::TransitiveRole(role) = ax
            && !role.is_inverse()
        {
            transitive.insert(role.role_id());
        }
    }
    if transitive.is_empty() {
        return;
    }
    // Direct R-successor graph over individuals (named, transitive R only).
    let mut direct: HashMap<RoleId, HashMap<IndividualId, BTreeSet<IndividualId>>> = HashMap::new();
    for ax in &internal.axioms {
        if let Axiom::ObjectPropertyAssertion {
            role,
            subject,
            object,
        } = ax
            && !role.is_inverse()
            && transitive.contains(&role.role_id())
        {
            direct
                .entry(role.role_id())
                .or_default()
                .entry(*subject)
                .or_default()
                .insert(*object);
        }
    }
    for (role, graph) in &direct {
        // Naive transitive-closure fixpoint (ABoxes here are tiny).
        let mut closure = graph.clone();
        let mut changed = true;
        while changed {
            changed = false;
            let sources: Vec<IndividualId> = closure.keys().copied().collect();
            for a in sources {
                let mids: Vec<IndividualId> = closure
                    .get(&a)
                    .map(|s| s.iter().copied().collect())
                    .unwrap_or_default();
                let mut additions: Vec<IndividualId> = Vec::new();
                for m in mids {
                    if let Some(ms) = graph.get(&m) {
                        additions.extend(ms.iter().copied());
                    }
                }
                if let Some(reach) = closure.get_mut(&a) {
                    for t in additions {
                        if t != a && reach.insert(t) {
                            changed = true;
                        }
                    }
                }
            }
        }
        for (a, reach) in &closure {
            if reach.is_empty() {
                continue;
            }
            let a_key = tseitin.introduce_nominal(*a);
            let targets: Vec<ClassId> = reach
                .iter()
                .map(|&b| tseitin.introduce_nominal(b))
                .collect();
            rules.abox_nominal_reach.insert((*role, a_key), targets);
        }
    }
}

/// Return the list of alternative body class ids for an existential
/// trigger's body. For `Atomic` / `And` returns one element. For
/// `Or(C1, ..., Cn)` returns one element per operand (each itself
/// lowered via `atomic_or_tseitin_body`). Used when lowering trigger
/// LHS existentials so that `∃R.Or(C1, C2) ⊑ Head` becomes
/// `∃R.C1 ⊑ Head` plus `∃R.C2 ⊑ Head` — sound because
/// `∃R.Ci ⊑ ∃R.(C1 ⊔ C2)`. Returns `None` if any operand can't be
/// lowered (drops the whole trigger, since partial coverage would
/// fire too eagerly on some pathological shapes).
fn existential_body_alternatives(
    body: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<Vec<ClassId>> {
    match pool.get(body) {
        ConceptExpr::Or(operands) => {
            let mut out = Vec::with_capacity(operands.len());
            for &op in operands {
                let id = atomic_or_tseitin_body(
                    op,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                )?;
                out.push(id);
            }
            Some(out)
        }
        _ => atomic_or_tseitin_body(body, pool, rules, tseitin, effective_ranges, chain_ranges)
            .map(|id| vec![id]),
    }
}

/// Does `c` denote the empty class in **every** model, by syntax alone?
///
/// The arms are exactly the ones that preserve emptiness upwards:
/// - `⊥` itself;
/// - `∃r.C` / `≥n r.C` with `n ≥ 1` and `C` empty — no witness can exist
///   (`n == 0` is deliberately excluded: `≥0 r.C` is `⊤`, not `⊥`);
/// - `⊓` with any empty conjunct.
///
/// Deliberately NOT included: `⊔` (empty only if *every* disjunct is, and the EL
/// lowering splits unions elsewhere), `∀`/`≤n` (both are satisfied by having no
/// successor, so an empty filler makes them `⊤`, not `⊥`), and `¬`/nominals
/// (out of the saturator's fragment). Every omission is a MISS at worst.
///
/// Role polarity is irrelevant here — an inverse role has no witness either — but
/// the callers that use this result still guard their own inverse handling.
fn concept_is_provably_bot(c: ConceptId, pool: &ConceptPool) -> bool {
    owl_dl_core::nesting::deep(|| match pool.get(c) {
        ConceptExpr::Bot => true,
        ConceptExpr::Some(_, body) => concept_is_provably_bot(*body, pool),
        ConceptExpr::Min(n, _, body) => *n >= 1 && concept_is_provably_bot(*body, pool),
        ConceptExpr::And(operands) => operands.iter().any(|&op| concept_is_provably_bot(op, pool)),
        _ => false,
    })
}

/// Does `c` contain a `≥n R.X` with `n ≥ 2` anywhere? See [`forall_filler_key`].
fn forall_contains_counting_min(c: ConceptId, pool: &ConceptPool) -> bool {
    pool.any_subconcept(c, |expr| matches!(expr, ConceptExpr::Min(2.., _, _)))
}

/// `RUSTDL_SAT_FORALL_KEYS`: the opaque key class for `∀R.inner`. The monotonicity rule reads
/// `∀R.F₁ ⊑ ∀R.F₂` off a derived `F₁ ⊑ F₂`, so the filler's class must denote EXACTLY `inner`:
/// - it is lowered with no extras and no outer role, so nothing keyed on a role OUTSIDE the
///   filler is folded in (chain ranges hold only for an element known to sit under that
///   edge). `Range` folding into an `∃S` INSIDE the filler is an equivalence and stays;
/// - a filler containing `≥n S.X` with `n ≥ 2` is refused. Before #270 the body lowerings
///   read it as the weaker `∃S.X`, so `∀R.(≥2 s.X)` and `∀R.∃s.X` shared a key and a
///   definition using the first fired on the second (a false positive, refuted by Konclude and
///   `HermiT`). #270 keys `≥n` exactly, so this is now a guard rather than the fix.
///
/// The markers that lowering builds (conjunction, equivalent existential, nominal, bot, nested
/// `∀` key) are two-way. An atomic filler reuses the SP-B2b key, so that path is unchanged.
fn forall_filler_key(
    role: RoleId,
    inner: ConceptId,
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
) -> Option<ClassId> {
    if forall_contains_counting_min(inner, pool) {
        return None;
    }
    let filler = atomic_or_tseitin_body_with_extras(
        inner,
        &[],
        pool,
        rules,
        tseitin,
        effective_ranges,
        chain_ranges,
        None,
        Pos::Fact,
    )?;
    Some(tseitin.introduce_forall_atomic_key(role, filler))
}

/// #436: where a body being lowered sits, which decides how a ⊤ filler lowers.
///
/// - `Fact`: a body that is ASSERTED (an RHS `X ⊑ ∃R.B` filler, a domain-GCI head,
///   a `MinKey`/`InvExKey`/`∀`-key body, all matched by key identity). `∃S.⊤` lowers
///   to the ⊤-witness `TW_S` with its range folds, under the usual two-way marker.
/// - `Trigger`: a body that must be RECOGNISED (`∃R.B ⊑ C`, an And-LHS operand).
///   `∃S.⊤` lowers to the domain-driven ⊤-marker `T_S`, which every `S`-successor
///   fires, whatever its filler.
///
/// Every other shape lowers the same in both, and a nested body inherits its
/// caller's position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pos {
    Fact,
    Trigger,
}

/// Like `atomic_or_tseitin_body`, but additionally folds `extras`
/// (atomic class ids) into the synthetic body. When `extras` is
/// non-empty, always allocates a Tseitin synthetic `F ≡ body ⊓
/// extras…` even if `body` is itself atomic. Used at RHS existential
/// sites to fold in `Range(R)` constraints, so the witness of an
/// R-existential is correctly typed.
#[allow(clippy::too_many_arguments)]
fn atomic_or_tseitin_body_with_extras(
    body: ConceptId,
    extras: &[ClassId],
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    // Issue #84. `chain_ranges[(a, b)]` = the effective ranges of every `sup`
    // with `a ∘ b ⊑ sup`; `outer_role` is the role of the edge THIS body hangs
    // off, so a nested `∃inner.X` here can key the pair `(outer_role, inner)`
    // and fold `Range(sup)` into `X`. `None` means "not under an edge", where no
    // chain can apply. See [`nested_extras`].
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
    outer_role: Option<RoleId>,
    pos: Pos,
) -> Option<ClassId> {
    owl_dl_core::nesting::deep(|| {
        // `RUSTDL_EL_BOT_FILLER` (default ON, `=0` opts out): a filler that provably denotes `⊥`
        // lowers to the opaque, seeded-unsat bot key instead of returning `None` and
        // dropping the axiom. Checked FIRST so it also pre-empts the `And` / `Some` /
        // `Min` arms below, which would otherwise build a marker or synthetic that
        // does not carry the emptiness (a one-way `∃s.·` marker in particular is NOT
        // equivalent to the existential, so `∃r.∃s.⊥` would still leak). See
        // [`el_bot_filler_enabled`].
        if el_bot_filler_enabled() && concept_is_provably_bot(body, pool) {
            return Some(tseitin.introduce_bot_key(rules));
        }
        let body_atomics: Vec<ClassId> = match pool.get(body) {
            ConceptExpr::Atomic(id) => vec![*id],
            // Nominal `{a}` body (`∃R.{a}`, i.e. ObjectHasValue): use an
            // opaque per-individual synthetic class as a structural
            // stand-in so the EL fold of `C ≡ D ⊓ ∃R.{a}` matches the
            // `X ⊑ ∃R.{a}` fact. Sound (1:1 individual identity); the
            // singleton/cardinality semantics of `{a}` are deliberately
            // not modeled (under-approximation — the tableau handles those).
            ConceptExpr::Nominal(ind) => vec![tseitin.introduce_nominal(*ind)],
            // #436: a ⊤ filler under an `outer_role` edge, in a FACT body: the edge's
            // ⊤-witness (an `outer_role`-successor), so the `extras` fold below gives it
            // `Range(outer_role)` and the #84 chain ranges like any other filler. A
            // trigger never reaches here with ⊤: the `Some`/`Min` arms below (and the
            // conjunction helper) lower a trigger's `∃R.⊤` to the ⊤-marker `T_R`. With
            // no edge, ⊤ stays unlowered: its own arms (domain GCI, `⊤ ⊑ C`) handle it.
            ConceptExpr::Top => match outer_role {
                Some(r) => vec![tseitin.introduce_top_witness(r)],
                None => return None,
            },
            ConceptExpr::And(operands) => atomic_classes_with_existential_markers(
                operands,
                pool,
                rules,
                tseitin,
                effective_ranges,
                chain_ranges,
                outer_role,
                pos,
            )?,
            // #436: `∃R.⊤` in a TRIGGER body means "has some `R`-successor",
            // whatever the filler: the domain-driven ⊤-marker `T_R`.
            ConceptExpr::Some(role, inner_body)
                if pos == Pos::Trigger
                    && !role.is_inverse()
                    && matches!(pool.get(*inner_body), ConceptExpr::Top) =>
            {
                vec![tseitin.introduce_top_marker(role.role_id(), rules)]
            }
            ConceptExpr::Some(role, inner_body) if !role.is_inverse() => {
                // Top-level nested existential as the outer body: `∃R.∃S.X`.
                //
                // The marker must be the EQUIVALENT (two-way) flavour, not the one-way
                // one. This is an RHS *body* position: the witness of the outer R-edge
                // genuinely satisfies `∃S.X`, so it genuinely has an S-edge to an X, and
                // the fact `(marker, S, X)` is the definition restated. Without that
                // self-fact the marker is an opaque atom whose only subsumer is itself,
                // so nothing about `X` propagates through it and EL monotonicity is
                // lost: `A ⊑ F` failed to yield `∃t.∃u.A ⊑ ∃t.∃u.F` (issue #80).
                //
                // The one-way `introduce_existential_marker` is for LHS-TRIGGER sites,
                // where "X has an R-edge to a B" is the sufficient reading and the
                // converse is not needed. The sibling
                // `atomic_classes_with_existential_markers` — the same shape, but inside
                // an `And` — has always used the equivalent flavour here.
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &nested_extras(effective_ranges, chain_ranges, outer_role, role.role_id()),
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    Some(role.role_id()),
                    pos,
                )?;
                let marker = tseitin.introduce_equivalent_existential_marker(
                    role.role_id(),
                    inner_id,
                    rules,
                );
                vec![marker]
            }
            ConceptExpr::Min(n, role, inner_body)
                if min_top_key_applies(*n, *role, *inner_body, pool) =>
            {
                let witness = tseitin.introduce_top_witness(role.role_id());
                vec![tseitin.introduce_min_key(*n, role.role_id(), witness, rules)]
            }
            ConceptExpr::Min(n, role, inner_body) if *n >= 1 && !role.is_inverse() => {
                // `≥n R.X` as a nested body — sound underapproximation to ∃R.X (same
                // lowering as `atomic_existential_rhs`).
                //
                // Same bug, same fix as the `Some` arm immediately above: this is an
                // RHS body position, so the marker must be the EQUIVALENT (two-way)
                // flavour, not the one-way one — otherwise `X` doesn't propagate
                // through the marker and EL monotonicity is lost for a `≥n` nested
                // body exactly as it was for `∃` (issue #80). The sibling
                // `atomic_classes_with_existential_markers`'s own `Min` arm already
                // uses the equivalent flavour here.
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &nested_extras(effective_ranges, chain_ranges, outer_role, role.role_id()),
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    Some(role.role_id()),
                    pos,
                )?;
                let marker = if *n >= 2 {
                    tseitin.introduce_min_key(*n, role.role_id(), inner_id, rules)
                } else {
                    tseitin.introduce_equivalent_existential_marker(role.role_id(), inner_id, rules)
                };
                vec![marker]
            }
            ConceptExpr::Some(role, inner_body)
                if role.is_inverse() && sat_nominal_inverse_exists_enabled() =>
            {
                // Matched by key identity against the told `∃S⁻.E` fact, so the body is
                // lowered the same way at both: `Fact`.
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &[],
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    None,
                    Pos::Fact,
                )?;
                vec![tseitin.introduce_inverse_exists_key(role.role_id(), inner_id)]
            }
            ConceptExpr::All(role, inner) if sat_forall_keys_enabled() && !role.is_inverse() => {
                vec![forall_filler_key(
                    role.role_id(),
                    *inner,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                )?]
            }
            _ => return None,
        };
        if extras.is_empty() && body_atomics.len() == 1 {
            return Some(body_atomics[0]);
        }
        let mut combined: Vec<ClassId> = body_atomics;
        combined.extend_from_slice(extras);
        // `TseitinAllocator::introduce` sort+dedups; identical bodies map
        // to the same synthetic, so two existentials A ⊑ ∃R.B and
        // A' ⊑ ∃R.B with the same Range(R) share one synthetic F.
        Some(tseitin.introduce(combined, rules))
    })
}

/// Like `atomic_classes`, but also accepts `∃R.body` and `≥n R.body`
/// operands by introducing existential markers. Used inside the body
/// of an existential when the body's And contains nested existentials
/// (e.g. `∃R.(B ⊓ ∃S.C)` — the inner `∃S.C` is replaced by a marker M
/// with `∃S.C ⊑ M`, then the outer body becomes the And of atomic
/// operands ∪ {M}). Returns None if any operand can't be reduced to
/// an atomic id this way.
#[allow(clippy::too_many_arguments)]
fn atomic_classes_with_existential_markers(
    ids: &[ConceptId],
    pool: &ConceptPool,
    rules: &mut ElRules,
    tseitin: &mut TseitinAllocator,
    effective_ranges: &HashMap<RoleId, Vec<ClassId>>,
    chain_ranges: &HashMap<(RoleId, RoleId), Vec<ClassId>>,
    outer_role: Option<RoleId>,
    pos: Pos,
) -> Option<Vec<ClassId>> {
    let mut out = Vec::with_capacity(ids.len());
    for &c in ids {
        match pool.get(c) {
            ConceptExpr::Atomic(id) => out.push(*id),
            // #436: see the same arm in `atomic_or_tseitin_body_with_extras`.
            ConceptExpr::Some(role, inner_body)
                if pos == Pos::Trigger
                    && !role.is_inverse()
                    && matches!(pool.get(*inner_body), ConceptExpr::Top) =>
            {
                out.push(tseitin.introduce_top_marker(role.role_id(), rules));
            }
            ConceptExpr::Some(role, inner_body) if !role.is_inverse() => {
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &nested_extras(effective_ranges, chain_ranges, outer_role, role.role_id()),
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    Some(role.role_id()),
                    pos,
                )?;
                let marker = tseitin.introduce_equivalent_existential_marker(
                    role.role_id(),
                    inner_id,
                    rules,
                );
                out.push(marker);
            }
            ConceptExpr::Min(n, role, inner_body)
                if min_top_key_applies(*n, *role, *inner_body, pool) =>
            {
                let witness = tseitin.introduce_top_witness(role.role_id());
                out.push(tseitin.introduce_min_key(*n, role.role_id(), witness, rules));
            }
            ConceptExpr::Min(n, role, inner_body) if *n >= 1 && !role.is_inverse() => {
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &nested_extras(effective_ranges, chain_ranges, outer_role, role.role_id()),
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    Some(role.role_id()),
                    pos,
                )?;
                let marker = if *n >= 2 {
                    tseitin.introduce_min_key(*n, role.role_id(), inner_id, rules)
                } else {
                    tseitin.introduce_equivalent_existential_marker(role.role_id(), inner_id, rules)
                };
                out.push(marker);
            }
            ConceptExpr::Some(role, inner_body)
                if role.is_inverse() && sat_nominal_inverse_exists_enabled() =>
            {
                let inner_id = atomic_or_tseitin_body_with_extras(
                    *inner_body,
                    &[],
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                    None,
                    Pos::Fact,
                )?;
                out.push(tseitin.introduce_inverse_exists_key(role.role_id(), inner_id));
            }
            ConceptExpr::All(role, inner) if sat_forall_keys_enabled() && !role.is_inverse() => {
                out.push(forall_filler_key(
                    role.role_id(),
                    *inner,
                    pool,
                    rules,
                    tseitin,
                    effective_ranges,
                    chain_ranges,
                )?);
            }
            // NB: `≤n R` conjuncts are deliberately NOT lowered here — this
            // function lowers an existential *body* (the filler's type), where a
            // `MaxKey` would assert the filler's cardinality, a different (and
            // un-modeled) fact than the subject's own `≤n R`. The cluster-C lever
            // lives only in the conjunctive-trigger builder + the told-`≤n` seed.
            _ => return None,
        }
    }
    Some(out)
}

/// Unqualified `≤n R` restrictions that are `c` itself or a top-level `And`
/// operand of `c` — each `(n, R)` seeds the cluster-C `MaxKey` subsumer.
/// Only `inner = ⊤` (unqualified) and non-inverse roles are recognised (a sound
/// under-approximation; qualified / inverse stay dropped). Mirrors the `Max`
/// arm of `atomic_classes_with_existential_markers` so the seed key and the
/// defined-class trigger key coincide.
fn unqualified_max_operands_on_right(c: ConceptId, pool: &ConceptPool) -> Vec<(u32, RoleId)> {
    let one = |cid: ConceptId| -> Option<(u32, RoleId)> {
        match pool.get(cid) {
            ConceptExpr::Max(n, role, inner)
                if !role.is_inverse() && matches!(pool.get(*inner), ConceptExpr::Top) =>
            {
                Some((*n, role.role_id()))
            }
            _ => None,
        }
    };
    match pool.get(c) {
        ConceptExpr::And(operands) => operands.iter().filter_map(|&op| one(op)).collect(),
        _ => one(c).into_iter().collect(),
    }
}

/// If `c` is `∀R.OneOf(S)` — an `All(R, inner)` where `inner` is a single
/// `Nominal` or an `Or` of `Nominal`s and `R` is non-inverse — return
/// `(R, members)`. The cluster-B `ForallKey` recogniser; anything else → None.
fn forall_oneof_members(c: ConceptId, pool: &ConceptPool) -> Option<(RoleId, Vec<IndividualId>)> {
    let ConceptExpr::All(role, inner) = pool.get(c) else {
        return None;
    };
    if role.is_inverse() {
        return None;
    }
    let mut members = Vec::new();
    match pool.get(*inner) {
        ConceptExpr::Nominal(ind) => members.push(*ind),
        ConceptExpr::Or(ops) => {
            for &op in ops {
                match pool.get(op) {
                    ConceptExpr::Nominal(ind) => members.push(*ind),
                    _ => return None,
                }
            }
        }
        _ => return None,
    }
    if members.is_empty() {
        return None;
    }
    Some((role.role_id(), members))
}

/// `∀R.OneOf(S)` restrictions that are `c` itself or a top-level `And` operand
/// of `c` — each `(R, S)` seeds the cluster-B `ForallKey` subsumer. Mirrors
/// `unqualified_max_operands_on_right` (told side) and the trigger-builder arm.
fn forall_oneof_operands_on_right(
    c: ConceptId,
    pool: &ConceptPool,
) -> Vec<(RoleId, Vec<IndividualId>)> {
    match pool.get(c) {
        ConceptExpr::And(operands) => operands
            .iter()
            .filter_map(|&op| forall_oneof_members(op, pool))
            .collect(),
        _ => forall_oneof_members(c, pool).into_iter().collect(),
    }
}

/// SP-B2b: `∀R.Atomic(K)` (non-inverse `R`) — the general-∀ filler the saturator
/// otherwise drops. Mirror of `forall_oneof_members` for an atomic filler.
fn forall_atomic_member(c: ConceptId, pool: &ConceptPool) -> Option<(RoleId, ClassId)> {
    let ConceptExpr::All(role, inner) = pool.get(c) else {
        return None;
    };
    if role.is_inverse() {
        return None;
    }
    if let ConceptExpr::Atomic(k) = pool.get(*inner) {
        Some((role.role_id(), *k))
    } else {
        None
    }
}

/// SP-B2b: `∀R.Atomic(K)` restrictions that are `c` itself or a top-level `And`
/// operand of `c`. Mirror of `forall_oneof_operands_on_right`.
fn forall_atomic_operands_on_right(c: ConceptId, pool: &ConceptPool) -> Vec<(RoleId, ClassId)> {
    match pool.get(c) {
        ConceptExpr::And(operands) => operands
            .iter()
            .filter_map(|&op| forall_atomic_member(op, pool))
            .collect(),
        _ => forall_atomic_member(c, pool).into_iter().collect(),
    }
}

fn atomic_operands_on_right(c: ConceptId, pool: &ConceptPool) -> Vec<ClassId> {
    match pool.get(c) {
        ConceptExpr::Atomic(id) => vec![*id],
        ConceptExpr::And(operands) => operands
            .iter()
            .filter_map(|&op| match pool.get(op) {
                ConceptExpr::Atomic(id) => Some(*id),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Named roles `R` such that `SelfRestriction(R)` (`∃R.Self`, i.e.
/// `ObjectHasSelf`) is `c` itself or a top-level `And` operand of `c`. Each
/// witnesses `subject ⊑ ∃R.Self`: the subject has an R-edge to ITSELF, so it is
/// both the source and the target of an R-edge ⟹ `subject ⊑ domain(R) ⊓ range(R)`.
/// Inverse self-restrictions are skipped (the saturator's domain/range tables are
/// keyed on forward roles). A sound under-approximation — the full `∃R.Self`
/// semantics (the successor coincides with the node, so it also satisfies `∃R.C`
/// for every `C` the node has) is otherwise dropped; the tableau handles those.
fn self_restriction_roles_on_right(c: ConceptId, pool: &ConceptPool) -> Vec<RoleId> {
    let role_of = |cid: ConceptId| -> Option<RoleId> {
        match pool.get(cid) {
            ConceptExpr::SelfRestriction(r) if !r.is_inverse() => Some(r.role_id()),
            _ => None,
        }
    };
    match pool.get(c) {
        ConceptExpr::SelfRestriction(_) => role_of(c).into_iter().collect(),
        ConceptExpr::And(operands) => operands.iter().filter_map(|&op| role_of(op)).collect(),
        _ => Vec::new(),
    }
}

/// The `Y`s such that `Not(Atomic(Y))` is `c` itself or a top-level
/// `And` operand of `c`. Each witnesses `subject ⊑ ¬Y`, i.e.
/// `disjoint(subject, Y)`. Only literal negated atomics are recognised
/// (a sound under-approximation — anything else stays dropped).
fn not_atomic_operands_on_right(c: ConceptId, pool: &ConceptPool) -> Vec<ClassId> {
    let negated_atomic = |cid: ConceptId| -> Option<ClassId> {
        match pool.get(cid) {
            ConceptExpr::Not(inner) => match pool.get(*inner) {
                ConceptExpr::Atomic(y) => Some(*y),
                _ => None,
            },
            _ => None,
        }
    };
    match pool.get(c) {
        ConceptExpr::And(operands) => operands
            .iter()
            .filter_map(|&op| negated_atomic(op))
            .collect(),
        _ => negated_atomic(c).into_iter().collect(),
    }
}

/// Convert the `HashMap` closure produced by `build_role_super` into a
/// dense `Vec<Box<[RoleId]>>` indexed by `RoleId::index()`.
///
/// Each slot holds the sorted super-role slice for that role
/// (including reflexive self), enabling O(1) `Vec` indexing in the
/// hot saturation loop instead of `SipHash`-keyed `HashMap` lookups.
///
/// All vocabulary roles lie in `0..num_roles` by construction
/// (dense sequential assignment), so every lookup is in-bounds.
pub(crate) fn freeze_role_super(closure: &HashMap<RoleId, HashSet<RoleId>>) -> Vec<Box<[RoleId]>> {
    let num_roles = closure.len();
    let mut dense: Vec<Box<[RoleId]>> = vec![Box::new([]) as Box<[RoleId]>; num_roles];
    for (&r, supers) in closure {
        let idx = r.index() as usize;
        if idx < num_roles {
            let mut v: Vec<RoleId> = supers.iter().copied().collect();
            v.sort_unstable_by_key(|x| x.index());
            dense[idx] = v.into_boxed_slice();
        }
    }
    dense
}

/// Build the reflexive-transitive closure of the named-role
/// sub-property relation. `result[r]` is the set of named roles `s`
/// such that `r ⊑ s` (including `r` itself).
///
/// Sources:
/// - `SubObjectPropertyOf(r, s)` with both sides named.
/// - `EquivalentObjectProperties(rs)` decomposed pairwise.
///
/// Inclusions that hold only through inverses or symmetry (`memberOf ⊑ eltOf`
/// from `hasMember ⊑ hasElt` and the two declared inverse pairs) are added by
/// [`add_signed_named_inclusions`] (#180). Role chain LHS sub-properties are
/// ignored: chain semantics belong to the tableau path.
/// True if some axiom can make the signed role closure cross polarity: a
/// declared inverse pair, a symmetric role, or a role inclusion or equivalence
/// that mentions an inverse. Without one, `R ⊑ S⁻` holds for no named `R, S`
/// and the #180 rules have nothing to read.
fn has_polarity_axioms(internal: &InternalOntology) -> bool {
    internal.axioms.iter().any(|ax| match ax {
        Axiom::InverseObjectProperties(..) | Axiom::SymmetricRole(_) => true,
        Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Role(sub),
            sup,
        } => sub.is_inverse() || sup.is_inverse(),
        Axiom::EquivalentObjectProperties(members) => members.iter().any(|r| r.is_inverse()),
        _ => false,
    })
}

/// The SIGNED role hierarchy over the axioms as written. The saturator reads
/// raw role ids (no inverse canonicalisation), so the as-written spelling is
/// the only one it needs. Every edge is a logical consequence of its axiom:
/// `add_signed_sub_role` adds `r ⊑ s` and its mirror `r⁻ ⊑ s⁻`, and
/// `add_inverse_pair` records `a ≡ b⁻` exactly (a mixed-polarity same-id pair
/// is a tautology and adds only reflexive edges).
fn build_signed_role_hierarchy(internal: &InternalOntology) -> RoleHierarchy {
    let n = u32::try_from(internal.vocabulary.num_roles()).expect("role count fits in u32");
    let mut b = RoleHierarchyBuilder::with_roles(n);
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub),
                sup,
            } => b.add_signed_sub_role(*sub, *sup),
            Axiom::EquivalentObjectProperties(members) => {
                for (x, y) in members.iter().zip(members.iter().skip(1)) {
                    b.add_signed_sub_role(*x, *y);
                    b.add_signed_sub_role(*y, *x);
                }
            }
            Axiom::InverseObjectProperties(x, y) => b.add_inverse_pair(*x, *y),
            Axiom::SymmetricRole(r) => b.mark_symmetric(r.role_id()),
            _ => {}
        }
    }
    b.build()
}

/// #180 `RUSTDL_SAT_INVERSE_FORALL`: `ForallAtomicKey(R,K)` stands for `∀R.K`,
/// and `∀R.K ≡ ¬∃R.¬K` gives `∃R⁻.∀R.K ⊑ K`. So for every named `S ⊑ R⁻`
/// (signed) the trigger `∃S.Key(R,K) ⊑ K` is sound: an `S`-edge from `x` to
/// `t ∈ ∀R.K` is an `R`-edge from `t` back to `x`, so `x ∈ K`.
///
/// The saturator otherwise drops a told `A ⊑ ∀R.K` except as an opaque key,
/// so `22 ⊑ ∃96.4`, `4 ⊑ ∀53.4`, `96 ⊑ 93`, `Inverse(53, 93)` never gave
/// `22 ⊑ 4` (SIO on `ore_ont_9786`). Triggers fire through `role_super`, so
/// named sub-roles of each `S` (here `96 ⊑ 93`) are covered.
fn lower_inverse_forall_triggers(
    rules: &mut ElRules,
    tseitin: &TseitinAllocator,
    signed: &RoleHierarchy,
) {
    let mut keys: Vec<(RoleId, ClassId, ClassId)> = tseitin
        .forall_atomic_key_by_role
        .iter()
        .map(|(&(r, k), &key)| (r, k, key))
        .collect();
    // HashMap order would make the trigger indices nondeterministic.
    keys.sort_unstable_by_key(|&(r, k, key)| (r.index(), k.index(), key.index()));
    for (r, k, key) in keys {
        for s in signed.signed_sub_roles(Role::inverse(r)) {
            if s.is_inverse() {
                continue;
            }
            rules.existential_triggers.push(ExistentialTrigger {
                role: s.role_id(),
                body: key,
                head: k,
            });
        }
    }
}

/// #274 `RUSTDL_SAT_INVERSE_FORALL_NOMINAL`: the nominal-set sibling of
/// [`lower_inverse_forall_triggers`]. `ForallKey(R,M)` stands for `∀R.M` with
/// `M = {a₁…aₙ}`, so for every named `S ⊑ R⁻` an `S`-edge from `x` into the key
/// puts `x` in `M`. The head `M` is a disjunction, which the saturator cannot
/// assert, so it is weakened to what every member shares: each class `c` with
/// `aᵢ : c` asserted for ALL `i` (closed under the told atomic subsumptions),
/// giving `∃S.Key(R,M) ⊑ c`. A member with no asserted type empties the
/// intersection, so nothing is emitted.
///
/// Sound: `Mᴵ ⊆ cᴵ` for each emitted `c`. Under-approximate: a member's DERIVED
/// types beyond told atomic subsumption are not used.
fn lower_inverse_forall_nominal_triggers(
    rules: &mut ElRules,
    internal: &InternalOntology,
    tseitin: &TseitinAllocator,
    signed: &RoleHierarchy,
) {
    if tseitin.forall_key_by_role.is_empty() {
        return;
    }
    let mut keys: Vec<(RoleId, &Vec<IndividualId>, ClassId)> = tseitin
        .forall_key_by_role
        .iter()
        .map(|((r, m), &key)| (*r, m, key))
        .collect();
    // HashMap order would make the trigger indices nondeterministic.
    keys.sort_unstable_by_key(|&(r, _, key)| (r.index(), key.index()));
    let members: HashSet<IndividualId> = keys
        .iter()
        .flat_map(|(_, m, _)| m.iter().copied())
        .collect();
    let mut types: HashMap<IndividualId, HashSet<ClassId>> = HashMap::new();
    for ax in &internal.axioms {
        if let Axiom::ClassAssertion { class, individual } = ax
            && members.contains(individual)
        {
            types
                .entry(*individual)
                .or_default()
                .extend(atomic_operands_on_right(*class, &internal.concepts));
        }
    }
    let mut up: HashMap<ClassId, Vec<ClassId>> = HashMap::new();
    for e in &rules.atomic_subsumptions {
        up.entry(e.sub).or_default().push(e.sup);
    }
    for set in types.values_mut() {
        let mut stack: Vec<ClassId> = set.iter().copied().collect();
        while let Some(c) = stack.pop() {
            for &s in up.get(&c).map_or(&[][..], Vec::as_slice) {
                if set.insert(s) {
                    stack.push(s);
                }
            }
        }
    }
    let empty = HashSet::new();
    for (r, m, key) in keys {
        let mut heads: Vec<ClassId> = match m.split_first() {
            None => continue,
            Some((first, rest)) => {
                let mut common = types.get(first).unwrap_or(&empty).clone();
                for ind in rest {
                    let t = types.get(ind).unwrap_or(&empty);
                    common.retain(|c| t.contains(c));
                }
                common.into_iter().collect()
            }
        };
        if heads.is_empty() {
            continue;
        }
        heads.sort_unstable_by_key(|c| c.index());
        for s in signed.signed_sub_roles(Role::inverse(r)) {
            if s.is_inverse() {
                continue;
            }
            for &head in &heads {
                rules.existential_triggers.push(ExistentialTrigger {
                    role: s.role_id(),
                    body: key,
                    head,
                });
            }
        }
    }
}

/// Provenance for the inverse-`∀` triggers of [`lower_inverse_forall_triggers`] and
/// [`lower_inverse_forall_nominal_triggers`], which no single axiom produced, so the
/// mini-simulation leaves their `existential_trigger_axiom` slot `None`. For each such
/// trigger `∃S.Key(R,…) ⊑ head`, cites the role axioms that make `S ⊑ R⁻`, and for a
/// nominal-set key, each member's class assertion plus the told subsumptions from
/// its asserted class to `head`. The `∀` axiom itself is cited by the proof's
/// `ToldSubsumer` premise. Runs only while proofs are recorded.
fn inverse_trigger_provenance(
    internal: &InternalOntology,
    rules: &ElRules,
    tseitin: &TseitinAllocator,
    trigger_axiom: &[Option<usize>],
    atomic_sub_axiom: &[Option<usize>],
    role_edges: &HashMap<Role, Vec<(Role, usize)>>,
) -> HashMap<usize, Vec<usize>> {
    let mut out = HashMap::new();
    let atomic_keys: HashMap<ClassId, (RoleId, ClassId)> = tseitin
        .forall_atomic_key_by_role
        .iter()
        .map(|(&rk, &key)| (key, rk))
        .collect();
    let set_keys: HashMap<ClassId, (RoleId, &Vec<IndividualId>)> = tseitin
        .forall_key_by_role
        .iter()
        .map(|((r, m), &key)| (key, (*r, m)))
        .collect();
    if atomic_keys.is_empty() && set_keys.is_empty() {
        return out;
    }
    // Told atomic subsumptions, each with the axiom behind it (if recorded). A
    // monotonicity edge `Key(R,K) ⊑ Key(R,L)` is labelled with the told `K ⊑ L`
    // it was built from.
    let labelled: HashMap<(ClassId, ClassId), usize> = rules
        .atomic_subsumptions
        .iter()
        .enumerate()
        .filter_map(|(j, e)| Some(((e.sub, e.sup), atomic_sub_axiom.get(j).copied().flatten()?)))
        .collect();
    let mut up: HashMap<ClassId, Vec<(ClassId, Option<usize>)>> = HashMap::new();
    for (j, e) in rules.atomic_subsumptions.iter().enumerate() {
        let axiom = atomic_sub_axiom.get(j).copied().flatten().or_else(|| {
            match (atomic_keys.get(&e.sub), atomic_keys.get(&e.sup)) {
                (Some(&(r, k)), Some(&(r2, l))) if r == r2 => labelled.get(&(k, l)).copied(),
                _ => None,
            }
        });
        up.entry(e.sub).or_default().push((e.sup, axiom));
    }
    let mut assertions: HashMap<IndividualId, Vec<(usize, ConceptId)>> = HashMap::new();
    if !set_keys.is_empty() {
        for (i, ax) in internal.axioms.iter().enumerate() {
            if let Axiom::ClassAssertion { class, individual } = ax {
                assertions.entry(*individual).or_default().push((i, *class));
            }
        }
    }
    let Some(from) = rules.inverse_forall_triggers_from else {
        return out;
    };
    for (t, trig) in rules.existential_triggers.iter().enumerate().skip(from) {
        if trigger_axiom.get(t).copied().flatten().is_some() {
            continue;
        }
        let (r, members) = if let Some(&(r, k)) = atomic_keys.get(&trig.body) {
            if k != trig.head {
                continue;
            }
            (r, None)
        } else if let Some(&(r, m)) = set_keys.get(&trig.body) {
            (r, Some(m))
        } else {
            continue;
        };
        let Some(mut refs) =
            proof::signed_role_path(role_edges, Role::named(trig.role), Role::inverse(r))
        else {
            continue;
        };
        for a in members.into_iter().flatten() {
            let found = assertions
                .get(a)
                .into_iter()
                .flatten()
                .find_map(|&(i, class)| {
                    atomic_operands_on_right(class, &internal.concepts)
                        .into_iter()
                        .find_map(|c| {
                            told_path(&up, c, trig.head, true)
                                .or_else(|| told_path(&up, c, trig.head, false))
                        })
                        .map(|path| (i, path))
                });
            if let Some((i, path)) = found {
                refs.push(i);
                refs.extend(path);
            }
        }
        refs.sort_unstable();
        refs.dedup();
        out.insert(t, refs);
    }
    out
}

/// Breadth-first: the recorded axioms of a chain of told atomic subsumptions from
/// `from` to `to`, or `None` when `to` is not reachable. Empty when `from == to`.
/// With `labelled_only`, only edges with a recorded axiom are followed, so the
/// result is a complete citation; the caller falls back to any path, which can then
/// leave an edge uncited (e.g. one from the enumeration common-subsumer rule).
fn told_path(
    up: &HashMap<ClassId, Vec<(ClassId, Option<usize>)>>,
    from: ClassId,
    to: ClassId,
    labelled_only: bool,
) -> Option<Vec<usize>> {
    let mut parent: HashMap<ClassId, Option<(ClassId, Option<usize>)>> =
        HashMap::from([(from, None)]);
    let mut queue = VecDeque::from([from]);
    while let Some(x) = queue.pop_front() {
        if x == to {
            let mut path = Vec::new();
            let mut cur = x;
            while let Some(&Some((prev, i))) = parent.get(&cur) {
                path.extend(i);
                cur = prev;
            }
            return Some(path);
        }
        for &(y, i) in up.get(&x).map_or(&[][..], Vec::as_slice) {
            if labelled_only && i.is_none() {
                continue;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = parent.entry(y) {
                e.insert(Some((x, i)));
                queue.push_back(y);
            }
        }
    }
    None
}

/// #180 `RUSTDL_SAT_INVERSE_FUNC_MERGE`: fills `inverse_func_partners`. For
/// each functional signed role `F` (`Functional(F)`, or `F = G⁻` from
/// `InverseFunctional(G)`), every named `R` with `R⁻ ⊑ F` partners every named
/// `S` with `S ⊑ F`.
fn collect_inverse_func_partners(
    rules: &mut ElRules,
    internal: &InternalOntology,
    signed: &RoleHierarchy,
) {
    let mut functional: Vec<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(r) => Some(*r),
            Axiom::InverseFunctionalRole(r) => Some(r.flip()),
            _ => None,
        })
        .collect();
    // #692: no merge on a non-simple role (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`).
    if !functional.is_empty()
        && let Some(split) = non_simple_split(internal)
    {
        functional.retain(|r| !split.is_non_simple(*r));
    }
    functional.sort_unstable_by_key(|r| (r.role_id().index(), r.is_inverse()));
    functional.dedup();
    let mut partners: HashMap<RoleId, Vec<RoleId>> = HashMap::new();
    for f in functional {
        let (mut via_inverse, mut forward) = (Vec::new(), Vec::new());
        for s in signed.signed_sub_roles(f) {
            if s.is_inverse() {
                via_inverse.push(s.role_id());
            } else {
                forward.push(s.role_id());
            }
        }
        if via_inverse.is_empty() || forward.is_empty() {
            continue;
        }
        for &r in &via_inverse {
            partners.entry(r).or_default().extend_from_slice(&forward);
        }
    }
    let mut reverse: HashMap<RoleId, Vec<RoleId>> = HashMap::new();
    for (&r, ss) in &partners {
        for &s in ss {
            reverse.entry(s).or_default().push(r);
        }
    }
    let freeze = |m: HashMap<RoleId, Vec<RoleId>>| -> HashMap<RoleId, Box<[RoleId]>> {
        m.into_iter()
            .map(|(k, mut v)| {
                v.sort_unstable_by_key(|r| r.index());
                v.dedup();
                (k, v.into_boxed_slice())
            })
            .collect()
    };
    rules.inverse_func_partners = freeze(partners);
    rules.inverse_func_partners_rev = freeze(reverse);
}

fn build_role_super(internal: &InternalOntology) -> HashMap<RoleId, HashSet<RoleId>> {
    let num_roles = internal.vocabulary.num_roles();
    // Fast path: build the direct edge matrix as bitsets (densely indexed by
    // RoleId::index()), then run Floyd-Warshall's transitive closure in one pass
    // using bitwise OR — O(n³/64) instead of the old HashMap-iteration O(n³).
    // For galen/notgalen (few hundred roles) the bitset pass is ~microseconds;
    // for large EL ontologies with many roles (go-basic) it's still O(n²/64)
    // per iteration.  After the bitset closure is computed, we convert to the
    // caller's expected `HashMap<RoleId, HashSet<RoleId>>` shape.
    let mut bs: Vec<FixedBitSet> = vec![FixedBitSet::with_capacity(num_roles); num_roles];
    // Reflexive edges.
    for (i, row) in bs.iter_mut().enumerate() {
        row.insert(i);
    }
    let edge = |role: &Role| -> Option<RoleId> {
        if role.is_inverse() {
            None
        } else {
            Some(role.role_id())
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub_role),
                sup,
            } => {
                if let (Some(a), Some(b)) = (edge(sub_role), edge(sup)) {
                    let (ai, bi) = (a.index() as usize, b.index() as usize);
                    if ai < num_roles && bi < num_roles {
                        bs[ai].insert(bi);
                    }
                }
            }
            Axiom::EquivalentObjectProperties(members) => {
                let named: Vec<usize> = members
                    .iter()
                    .filter_map(edge)
                    .map(|r| r.index() as usize)
                    .filter(|&i| i < num_roles)
                    .collect();
                for &ai in &named {
                    for &bi in &named {
                        if ai != bi {
                            bs[ai].insert(bi);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if sat_signed_role_super_enabled() {
        add_signed_named_inclusions(internal, &mut bs);
    }
    // Floyd-Warshall transitive closure on the bitset matrix:
    // for each intermediate node k, for each source i, if i reaches k,
    // union row i with row k (reaching everything k reaches).
    // Avoids snapshots and per-element HashMap insertions.
    for k in 0..num_roles {
        // Work on a cloned snapshot of row k to avoid aliasing.
        let row_k = bs[k].clone();
        for row in &mut bs {
            if row.contains(k) {
                row.union_with(&row_k);
            }
        }
    }
    // Convert to the expected HashMap output.
    let mut closure: HashMap<RoleId, HashSet<RoleId>> = HashMap::with_capacity(num_roles);
    for (i, row) in bs.iter().enumerate() {
        let r = RoleId::new(u32::try_from(i).expect("role count fits in u32"));
        let set: HashSet<RoleId> = row
            .ones()
            .map(|j| RoleId::new(u32::try_from(j).expect("role count fits in u32")))
            .collect();
        closure.insert(r, set);
    }
    closure
}

/// #180: whether the enumeration common-subsumer rule (`RUSTDL_ONEOF_SUBSUMER`)
/// intersects the members' told-subsumer CLOSURES rather than only their asserted
/// types. DEFAULT ON (`=0` reverts).
fn oneof_told_closure_enabled() -> bool {
    std::env::var_os("RUSTDL_ONEOF_TOLD_CLOSURE").is_none_or(|v| v != "0")
}

/// #180: whether [`build_role_super`] also takes the named inclusions that hold
/// only through declared inverses or symmetry. DEFAULT ON (`=0` reverts).
fn sat_signed_role_super_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_SIGNED_ROLE_SUPER").is_none_or(|v| v != "0")
}

/// #180: add to `bs` (direct named edges, row `r` = roles `s` with `r ⊑ s`) every
/// named inclusion `r ⊑ s` that follows from the role axioms over SIGNED roles but
/// not from the named ones alone. Example: `hasMember ⊑ hasElt` with
/// `memberOf ≡ hasMember⁻` and `eltOf ≡ hasElt⁻` gives `memberOf ⊑ eltOf`, so a
/// domain on `eltOf` applies to `memberOf`-successors' sources.
///
/// Sources, as in the tableau's signed closure: `SubObjectPropertyOf(a, b)` (role,
/// not chain) gives `a ⊑ b` and `a⁻ ⊑ b⁻`; `EquivalentObjectProperties` both ways;
/// `InverseObjectProperties(a, b)` gives `b ≡ a⁻`; `SymmetricObjectProperty(x)`
/// gives `x ≡ x⁻`. Each is a logical identity, so every inclusion added holds in
/// every model: sound. Only inclusions between two POSITIVE roles are kept, since
/// the saturator's facts are on named roles.
///
/// Skipped (no cost, `bs` untouched) when no axiom mentions an inverse or symmetry:
/// then the signed closure projects to exactly the named one.
fn add_signed_named_inclusions(internal: &InternalOntology, bs: &mut [FixedBitSet]) {
    let n = bs.len();
    let mentions_inverse = internal.axioms.iter().any(|ax| match ax {
        Axiom::InverseObjectProperties(..) | Axiom::SymmetricRole(..) => true,
        Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Role(a),
            sup,
        } => a.is_inverse() || sup.is_inverse(),
        Axiom::EquivalentObjectProperties(rs) => rs.iter().any(|r| r.is_inverse()),
        _ => false,
    });
    if !mentions_inverse {
        return;
    }
    // Signed node: `2·id` for `r`, `2·id + 1` for `r⁻`. Sparse adjacency and one
    // BFS per POSITIVE source (the only rows kept), with a reused visited buffer as
    // in `RoleHierarchyBuilder::build`. A Floyd-Warshall over the 2n signed nodes
    // was measured at 2x classify CPU on `ore_ont_1270` (11,312 roles).
    let node = |r: Role| -> Option<usize> {
        let i = r.role_id().index() as usize;
        (i < n).then(|| 2 * i + usize::from(r.is_inverse()))
    };
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); 2 * n];
    // `a ⊑ b`, and with it `a⁻ ⊑ b⁻`.
    let mut both = |a: Role, b: Role| {
        for (x, y) in [(a, b), (a.flip(), b.flip())] {
            if let (Some(x), Some(y)) = (node(x), node(y)) {
                adj[x].push(y);
            }
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(a),
                sup,
            } => both(*a, *sup),
            Axiom::EquivalentObjectProperties(rs) => {
                for a in rs {
                    for b in rs {
                        if a != b {
                            both(*a, *b);
                        }
                    }
                }
            }
            Axiom::InverseObjectProperties(a, b) => {
                both(*b, a.flip());
                both(a.flip(), *b);
            }
            Axiom::SymmetricRole(x) => both(*x, x.flip()),
            _ => {}
        }
    }
    let mut visited = vec![false; 2 * n];
    let mut stack: Vec<usize> = Vec::new();
    let mut reached: Vec<usize> = Vec::new();
    for (i, row) in bs.iter_mut().enumerate() {
        if adj[2 * i].is_empty() {
            continue;
        }
        stack.push(2 * i);
        while let Some(x) = stack.pop() {
            if visited[x] {
                continue;
            }
            visited[x] = true;
            reached.push(x);
            stack.extend(adj[x].iter().copied().filter(|&y| !visited[y]));
        }
        for &x in &reached {
            visited[x] = false;
            if x % 2 == 0 {
                row.insert(x / 2);
            }
        }
        reached.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_unions() -> inverse::unions::Unions {
        inverse::unions::Unions::default()
    }

    /// The first filler overlaps the two others, which are distinct.
    ///
    /// Sabotage: giving up when the first choice fails, or adding up all fillers, fails.
    #[test]
    fn the_search_for_distinct_fillers_tries_other_choices() {
        let c = ClassId::new;
        let search = DistinctFillers {
            fillers: vec![(c(0), 2), (c(1), 2), (c(2), 3)],
        };
        let distinct = |p: ClassId, t: ClassId| p != c(0) && t != c(0) && p != t;
        assert_eq!(search.reaches(5, distinct), Reach::Yes);
        assert_eq!(search.reaches(6, distinct), Reach::No);
        assert_eq!(DistinctFillers::default().reaches(2, distinct), Reach::No);
        // 40 fillers in pairs that overlap: 20 fit, 21 do not, after more tries than allowed.
        let search = DistinctFillers {
            fillers: (0..40).map(|i| (c(i), 1)).collect(),
        };
        let distinct = |p: ClassId, t: ClassId| p.index() / 2 != t.index() / 2;
        assert_eq!(search.reaches(20, distinct), Reach::Yes);
        assert_eq!(search.reaches(21, distinct), Reach::Cut);
    }

    /// #900: both bounds of an exact cardinality hold the same filler, which each scan reads
    /// once. Scans that walk the tree report the leaf `2^12` times, and at 60 levels never end.
    #[test]
    fn scans_read_a_shared_filler_once() {
        let mut pool = ConceptPool::new();
        let r = Role::named(RoleId::new(0));
        let mut nested = |depth: usize| {
            let leaf = pool.nominal(IndividualId::new(5));
            (0..depth).fold(leaf, |c, _| {
                let (least, most) = (pool.min(1, r, c), pool.max(1, r, c));
                pool.and([least, most])
            })
        };
        let (c, deep) = (nested(12), nested(60));
        let (mut all, mut reachable) = (Vec::new(), Vec::new());
        nominals_in(c, &pool, &mut all);
        reachable_nominals_in(c, &pool, &mut reachable);
        assert_eq!(all, [IndividualId::new(5)]);
        assert_eq!(reachable, [IndividualId::new(5)]);
        assert!(!forall_contains_counting_min(deep, &pool));
        let two = pool.min(2, r, deep);
        assert!(forall_contains_counting_min(pool.all(r, two), &pool));

        // A disjunction hides its nominals from the second scan only.
        let other = pool.nominal(IndividualId::new(6));
        let either = pool.or([c, other]);
        let some = pool.some(r, either);
        all.clear();
        reachable.clear();
        nominals_in(some, &pool, &mut all);
        reachable_nominals_in(some, &pool, &mut reachable);
        all.sort_unstable();
        assert_eq!(all, [5, 6].map(IndividualId::new));
        assert!(reachable.is_empty());
    }

    #[test]
    fn id_matrix_dense_and_sparse_are_semantically_identical() {
        // The corpus FP=0/MISSED=0 gate only exercises the DENSE path (every
        // fixture is < DENSE_MAX classes), so pin the per-row path's semantics
        // directly against dense: same insert-return, contains, row_ascending.
        let mut dense = IdMatrix::Dense(vec![FixedBitSet::with_capacity(10); 10]);
        let mut sparse = IdMatrix::Rows(vec![Row::default(); 10]);
        // Insert the same edges (out of order, with duplicates) into both.
        let edges = [(1u32, 7u32), (1, 3), (1, 7), (4, 0), (1, 3), (9, 2)];
        for &(i, j) in &edges {
            let d = dense.insert(i as usize, j);
            let s = sparse.insert(i as usize, j);
            assert_eq!(d, s, "insert newness must match for ({i},{j})");
        }
        for i in 0..10usize {
            for j in 0..10u32 {
                assert_eq!(
                    dense.contains(i, j),
                    sparse.contains(i, j),
                    "contains mismatch at ({i},{j})"
                );
            }
            assert_eq!(
                dense.row_ascending(i),
                sparse.row_ascending(i),
                "row_ascending (must be sorted, byte-identical) mismatch at row {i}"
            );
            assert_eq!(
                dense.row_len(i),
                sparse.row_len(i),
                "row_len mismatch at {i}"
            );
        }
        // row_ascending is ascending.
        assert_eq!(dense.row_ascending(1), vec![3, 7]);
    }

    /// Direct boundary pins for [`concept_is_provably_bot`] — the FP surface of
    /// `RUSTDL_EL_BOT_FILLER`. Written as unit tests because two of the arms are
    /// unreachable from the parser (`ConceptPool::and` short-circuits on the `⊥`
    /// annihilator, and `ConceptPool::min` folds `≥0 r.C` to `⊤`), so an
    /// integration canary CANNOT exercise them — verified by sabotage: breaking
    /// the `n >= 1` guard and breaking `any`→`all` both left the ontology-level
    /// canaries green.
    ///
    /// A wrong `true` in any of the `false` cases marks a satisfiable class unsat,
    /// which is a FALSE POSITIVE.
    ///
    /// HONEST LIMIT (measured, not assumed). Deleting the `*n >= 1` guard alone
    /// fails NOTHING — not this test, not the integration canaries — because
    /// `ConceptPool::min` already makes `Min(0, ..)` unconstructible. That guard is
    /// dead defense against a *pool invariant*, so the invariant is what is pinned
    /// here (`min0_bot == top`): deleting the fold in `ConceptPool::min` DOES fail
    /// this test. If `ConceptPool` ever stops folding `≥0`, the guard goes live and
    /// this assertion is what will tell you.
    #[test]
    fn concept_is_provably_bot_boundaries() {
        use owl_dl_core::ir::{ConceptPool, Role, RoleId};
        let mut pool = ConceptPool::default();
        let bot = pool.bot();
        let top = pool.top();
        let a = pool.atomic(owl_dl_core::ClassId::new(0));
        let r = Role::named(RoleId::new(0));
        let s = Role::named(RoleId::new(1));

        // --- must be TRUE (genuinely empty) ---
        assert!(concept_is_provably_bot(bot, &pool), "⊥");
        let some_bot = pool.some(r, bot);
        assert!(concept_is_provably_bot(some_bot, &pool), "∃r.⊥");
        let nested = pool.some(s, some_bot);
        assert!(concept_is_provably_bot(nested, &pool), "∃s.∃r.⊥");
        let min2_bot = pool.min(2, r, bot);
        assert!(concept_is_provably_bot(min2_bot, &pool), "≥2 r.⊥");
        // `And` keeps a non-literal empty operand (`∃r.⊥` is not `⊥` at intern
        // time), so this is the reachable form of the `And` arm.
        let and_with_empty = pool.and([a, some_bot]);
        assert!(
            concept_is_provably_bot(and_with_empty, &pool),
            "A ⊓ ∃r.⊥ — the `any` (not `all`) semantics of the And arm"
        );

        // --- must be FALSE (satisfiable; a `true` here is an FP) ---
        assert!(!concept_is_provably_bot(top, &pool), "⊤");
        assert!(!concept_is_provably_bot(a, &pool), "an atomic class");
        assert!(
            !concept_is_provably_bot(pool.and([a, top]), &pool),
            "A ⊓ ⊤ — `all`-semantics would wrongly need every operand empty, \
             but `any`-semantics must not fire on a NON-empty operand set"
        );
        assert!(
            !concept_is_provably_bot(pool.all(r, bot), &pool),
            "∀r.⊥ is satisfied by having no r-successor"
        );
        assert!(
            !concept_is_provably_bot(pool.max(2, r, bot), &pool),
            "≤2 r.⊥ is satisfied by having no r-successor"
        );
        assert!(
            !concept_is_provably_bot(pool.or([a, some_bot]), &pool),
            "A ⊔ ∃r.⊥ is A, not ⊥"
        );
        // `≥0 r.⊥` — the `n >= 1` guard. `ConceptPool::min` folds it to `⊤`
        // before the predicate ever sees it, which is exactly why this must be
        // asserted here and cannot be asserted through the parser.
        let min0_bot = pool.min(0, r, bot);
        assert_eq!(min0_bot, top, "≥0 r.C folds to ⊤ at intern time");
        assert!(!concept_is_provably_bot(min0_bot, &pool), "≥0 r.⊥ is ⊤");
    }

    /// [`WorklistEngine::chains_local`] changes the order of derivation, not the closure.
    /// Random hierarchies with late subsumptions (defined classes), sub-roles, a transitive
    /// role and a chain.
    /// Sabotage: skipping the head side or the tail side of the chain rule in
    /// `process_fact`, or the inheritance in `process_subsumer`, fails here.
    #[test]
    fn local_chains_compute_the_same_closure() {
        use std::fmt::Write as _;
        let mut seed: u64 = 0x1234_5678_9abc_def1;
        let mut next = move |below: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        };
        let run = |internal: &InternalOntology, local: bool| {
            let role_super_map = build_role_super(internal);
            let (rules, tseitin, total) = collect_el_rules(internal, &role_super_map);
            let mut engine = WorklistEngine::new(
                internal.vocabulary.num_classes(),
                total,
                rules,
                tseitin,
                freeze_role_super(&role_super_map),
                false,
                None,
            );
            assert!(engine.chains_local);
            engine.chains_local = local;
            engine.seed(internal);
            engine.run();
            let mut facts: Vec<(u32, u32, u32)> = engine
                .facts
                .iter()
                .map(|f| (f.sub.index(), f.role.index(), f.target.index()))
                .collect();
            facts.sort_unstable();
            let unsat: Vec<usize> = engine.subsumers.unsatisfiable.ones().collect();
            (closure_rows(&engine.subsumers, total), unsat, facts)
        };
        let roles = ["p", "q", "r", "s"];
        let mut chained = 0;
        for _ in 0..60 {
            let mut src = format!(
                "{HEADER}Ontology(TransitiveObjectProperty(:p) SubObjectPropertyOf(:q :p) \
                 SubObjectPropertyOf(ObjectPropertyChain(:r :p) :s) \
                 SubObjectPropertyOf(ObjectPropertyChain(:p :s) :q)\n"
            );
            for _ in 0..34 {
                let (a, b, c) = (next(14), next(14), next(14));
                let role = roles[usize::try_from(next(4)).expect("fits")];
                let some = format!("ObjectSomeValuesFrom(:{role} :C{b})");
                let _ = match next(9) {
                    0..=2 => writeln!(src, "SubClassOf(:C{a} :C{b})"),
                    3..=5 => writeln!(src, "SubClassOf(:C{a} {some})"),
                    6 => writeln!(src, "SubClassOf({some} :C{c})"),
                    7 => writeln!(
                        src,
                        "EquivalentClasses(:C{a} ObjectIntersectionOf(:C{c} {some}))"
                    ),
                    _ => writeln!(
                        src,
                        "DisjointClasses(:C{a} ObjectIntersectionOf(:C{b} :C{c}))"
                    ),
                };
            }
            src.push(')');
            let internal = parse_internal(&src);
            let (local, all) = (run(&internal, true), run(&internal, false));
            assert_eq!(local, all, "{src}");
            chained += usize::from(all.2.len() > 40);
        }
        assert!(chained > 20, "only {chained} ontologies derived many facts");
    }

    fn prepared_engine(internal: &InternalOntology) -> WorklistEngine {
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, total) = collect_el_rules(internal, &role_super_map);
        let role_super = freeze_role_super(&role_super_map);
        let n = internal.vocabulary.num_classes();
        WorklistEngine::new(n, total, rules, tseitin, role_super, false, None)
    }

    /// Closure rows, unsatisfiable classes and existential facts, all sorted.
    type Derived = (Vec<(usize, u32)>, Vec<usize>, Vec<(u32, u32, u32)>);

    /// What the engine derives as configured, and with every chain joined at once.  Both run
    /// on copies of one engine, so rule order and synthetic ids are equal.
    fn as_configured_and_joined_at_once(internal: &InternalOntology) -> (bool, Derived, Derived) {
        let mut configured = prepared_engine(internal);
        let local = configured.chains_local;
        configured.seed(internal);
        let mut at_once = configured.clone();
        at_once.chains_local = false;
        let run = |mut engine: WorklistEngine| {
            engine.run();
            let mut facts: Vec<(u32, u32, u32)> = engine
                .facts
                .iter()
                .map(|f| (f.sub.index(), f.role.index(), f.target.index()))
                .collect();
            facts.sort_unstable();
            let unsat = engine.subsumers.unsatisfiable.ones().collect();
            let rows = closure_rows(&engine.subsumers, engine.num_total_classes);
            (rows, unsat, facts)
        };
        (local, run(configured), run(at_once))
    }

    /// Without the subsumers and facts of unsatisfiable classes, which hold all of them.
    fn of_satisfiable((rows, unsat, facts): Derived) -> Derived {
        let sat = |c: usize| !unsat.contains(&c);
        let rows = rows.into_iter().filter(|r| sat(r.0)).collect();
        let facts = facts.into_iter().filter(|f| sat(f.0 as usize)).collect();
        (rows, unsat, facts)
    }

    fn shuffled(axioms: &[String], next: &mut impl FnMut(u64) -> u64) -> String {
        let mut axioms = axioms.to_vec();
        for i in (1..axioms.len()).rev() {
            axioms.swap(i, usize::try_from(next(i as u64 + 1)).expect("fits"));
        }
        format!("{HEADER}Ontology({})", axioms.join("\n"))
    }

    fn xorshift(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |below| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % below
        }
    }

    /// `B` is empty; whether it gets `G` or `H` first depends on the order.
    const UNION: &str = "SubClassOf(ObjectSomeValuesFrom(:s :C) :E)
            SubClassOf(:B ObjectUnionOf(:G :H))
            SubClassOf(:D ObjectSomeValuesFrom(:q :C))
            SubObjectPropertyOf(ObjectPropertyChain(:p :q) :s)
            SubClassOf(:G ObjectSomeValuesFrom(:p :D))
            DisjointClasses(:B :E)
            SubClassOf(:H ObjectSomeValuesFrom(:p :A))
            SubClassOf(ObjectSomeValuesFrom(:s :F) :E)
            SubClassOf(:A ObjectSomeValuesFrom(:q :F))";

    /// A union alone does not turn the local chains off: only what is recorded above the
    /// empty class `B` depends on the order.
    /// Sabotage: requiring `disjunctions_by_class` to be empty in the gate fails.
    #[test]
    fn a_union_keeps_the_local_chains() {
        let mut next = xorshift(0x0dd_ba11_5eed);
        let axioms: Vec<String> = UNION.lines().map(str::to_owned).collect();
        let mut differ = 0;
        for _ in 0..60 {
            let src = shuffled(&axioms, &mut next);
            let internal = parse_internal(&src);
            let (local, configured, at_once) = as_configured_and_joined_at_once(&internal);
            assert!(local, "{src}");
            differ += usize::from(configured != at_once);
            assert_eq!(of_satisfiable(configured), of_satisfiable(at_once), "{src}");
        }
        assert!(
            differ > 0,
            "the case shows no difference above empty classes"
        );
    }

    /// The rules that read arrival order ([`order_is_free`]) keep the old order.
    /// Sabotage: dropping `poisoned_roles`, `forall_keys_by_filler` or `merges` from the gate fails.
    #[test]
    fn order_dependent_rules_keep_the_chain_order() {
        let poisoned = "ObjectPropertyDomain(:s owl:Nothing)
            SubObjectPropertyOf(ObjectPropertyChain(:p :q) :s)
            SubClassOf(:M ObjectSomeValuesFrom(:q :T))
            SubClassOf(:A ObjectSomeValuesFrom(:p :M))
            ObjectPropertyDomain(:z :H)
            SubObjectPropertyOf(:s :z)
            SubClassOf(:X :A)";
        let keys = "SubClassOf(:X ObjectAllValuesFrom(:r :B))
            SubClassOf(ObjectAllValuesFrom(:r :G) :Y)
            SubClassOf(ObjectAllValuesFrom(:r :H) :Z)";
        let union_and_keys = &format!("{UNION}\n{keys}");
        let merges_counts_and_keys = &format!(
            "FunctionalObjectProperty(:p)\nSubClassOf(:A ObjectMaxCardinality(1 :p :B))\n{keys}"
        );
        let mut next = xorshift(0x0bad_cafe_1234_5678);
        for src in [poisoned, union_and_keys, merges_counts_and_keys] {
            let axioms: Vec<String> = src.lines().map(str::to_owned).collect();
            for _ in 0..60 {
                let src = shuffled(&axioms, &mut next);
                let internal = parse_internal(&src);
                let (local, configured, at_once) = as_configured_and_joined_at_once(&internal);
                assert_eq!(configured, at_once, "{src}");
                assert!(!local, "{src}");
            }
        }
        // The subclass gets the domain of a poisoned role's super-role.
        for _ in 0..60 {
            let axioms: Vec<String> = poisoned.lines().map(str::to_owned).collect();
            let internal = parse_internal(&shuffled(&axioms, &mut next));
            let closure = saturate(&internal);
            assert!(closure.contains(class(&internal, "X"), class(&internal, "H")));
        }
    }

    /// What [`Derived`] says about the classes of the input.
    fn of_the_input(internal: &InternalOntology, (rows, unsat, facts): Derived) -> Derived {
        let n = internal.vocabulary.num_classes();
        let named = |c: u32| (c as usize) < n;
        let rows = rows.into_iter().filter(|r| r.0 < n && named(r.1)).collect();
        let unsat = unsat.into_iter().filter(|&c| c < n).collect();
        let told = |f: &(u32, u32, u32)| named(f.0) && named(f.2);
        (rows, unsat, facts.into_iter().filter(told).collect())
    }

    /// Two chains of `n` classes, `C₀ ⊑ C₁ ⊑ …` and `D₀ ⊑ D₁ ⊑ …`, with `Cᵢ ⊑ ∃p.Dᵢ`,
    /// `Dᵢ ⊑ ∃q.Tᵢ` and `p ∘ q ⊑ s`.
    fn deep_chains(n: usize) -> String {
        use std::fmt::Write as _;
        let mut src =
            format!("{HEADER}Ontology(SubObjectPropertyOf(ObjectPropertyChain(:p :q) :s)\n");
        for i in 0..n {
            let _ = writeln!(
                src,
                "SubClassOf(:C{i} :C{}) SubClassOf(:D{i} :D{}) \
                 SubClassOf(:C{i} ObjectSomeValuesFrom(:p :D{i})) \
                 SubClassOf(:D{i} ObjectSomeValuesFrom(:q :T{i}))",
                i + 1,
                i + 1
            );
        }
        src
    }

    /// A count or a functional role keeps the local chains, whether or not a chain has to do
    /// with its role, so an axiom about one class costs what it costs itself.  Joined at once,
    /// `n` levels take about `n³` steps, not `n²`.
    /// Sabotage: requiring `min_keys_by_role` or `functional_supers_of` to be empty in the gate
    /// fails.
    #[test]
    fn counts_and_functional_roles_keep_the_local_chains() {
        let run = |extra: &str, local: Option<bool>| {
            let internal = parse_internal(&format!("{}{extra})", deep_chains(40)));
            let mut engine = prepared_engine(&internal);
            if let Some(local) = local {
                engine.chains_local = local;
            }
            engine.seed(&internal);
            engine.run();
            engine.work + engine.count_work
        };
        let plain = run("", None);
        for extra in [
            "SubClassOf(:ZZ ObjectMaxCardinality(1 :zz :ZY))",
            "SubClassOf(:ZZ ObjectExactCardinality(1 :zz :ZY))",
            "SubClassOf(:ZZ ObjectMinCardinality(2 :zz :ZY))",
            "SubClassOf(ObjectMinCardinality(2 :zz :ZY) :ZZ)",
            "SubClassOf(ObjectIntersectionOf(:ZZ ObjectMinCardinality(2 :zz :ZY)) :ZX)",
            "FunctionalObjectProperty(:zz) SubClassOf(:ZZ ObjectSomeValuesFrom(:zz :ZY))",
            // The chain's own role.
            "SubClassOf(:ZZ ObjectMaxCardinality(1 :s :ZY))",
        ] {
            let steps = run(extra, None);
            assert!(steps <= plain + plain / 4, "{steps}, not {plain}: {extra}");
            let at_once = run(extra, Some(false));
            assert!(at_once > 3 * plain, "{at_once} is no contrast to {plain}");
        }
    }

    /// A new edge is counted for what it changes: with `n` at-mosts that the class already keeps,
    /// `n` edges take about `n²` steps, and `n` overlapping fillers no search.
    /// Sabotage: counting each at-most again without looking at the changed filler fails.
    #[test]
    fn a_new_edge_recounts_only_what_it_changes() {
        use std::fmt::Write as _;
        let n = 100_u64;
        let run = |body: &dyn Fn(&mut String)| {
            let mut src = format!("{HEADER}Ontology(DisjointClasses(");
            for i in 0..n {
                let _ = write!(src, " :E{i}");
            }
            src.push_str(")\n");
            body(&mut src);
            for i in 0..n {
                let _ = writeln!(src, "SubClassOf(:X ObjectSomeValuesFrom(:r :F{i}))");
            }
            src.push(')');
            let internal = parse_internal(&src);
            let mut engine = prepared_engine(&internal);
            engine.seed(&internal);
            engine.run();
            assert!(!engine.count_cut);
            assert!(!engine.subsumers.is_unsatisfiable(class(&internal, "X")));
            assert!(engine.count_work > 0);
            engine.count_work
        };
        let many = run(&|src: &mut String| {
            for i in 0..n {
                let _ = writeln!(
                    src,
                    "SubClassOf(:F{i} :E{i}) SubClassOf(:X ObjectMaxCardinality(2 :r :E{i}))"
                );
            }
        });
        assert!(many <= 40 * n * n, "{many}");
        let overlapping = run(&|src: &mut String| {
            for i in 0..n {
                let _ = writeln!(
                    src,
                    "SubClassOf(:F{i} :E) SubClassOf(:X ObjectMaxCardinality({} :r :E))",
                    i + 1
                );
            }
        });
        assert!(overlapping <= 40 * n * n, "{overlapping}");
    }

    /// The graph of 21 pairs in which a set of 22 is looked for: too many choices to try all.
    /// Sabotage: not setting `count_cut` fails.
    #[test]
    fn a_count_that_stops_at_its_bound_says_so() {
        use std::fmt::Write as _;
        // `Fᵢ` and `Fⱼ` are distinct unless they are a pair `2k`, `2k + 1`.
        let n = 42;
        let source = |bound: u32| {
            let mut src = format!("{HEADER}Ontology(");
            for i in 0..n {
                let _ = writeln!(src, "SubClassOf(:X ObjectSomeValuesFrom(:r :F{i}))");
                for j in (0..i).filter(|j| j / 2 != i / 2) {
                    let _ = writeln!(src, "DisjointClasses(:F{i} :F{j})");
                }
            }
            let _ = writeln!(src, "SubClassOf(:X ObjectMaxCardinality({bound} :r)))");
            src
        };
        for (bound, empty, cut) in [(20, true, false), (21, false, true)] {
            let internal = parse_internal(&source(bound));
            let mut engine = prepared_engine(&internal);
            engine.seed(&internal);
            engine.run();
            let x = class(&internal, "X");
            assert_eq!(engine.subsumers.is_unsatisfiable(x), empty, "{bound}");
            assert_eq!(engine.count_cut, cut, "{bound}");
        }
    }

    /// [`order_is_free`] lists every rule that reads arrival order: over a mix of all the
    /// constructs the saturator lowers, the engine as configured derives what it derives
    /// with every chain joined at once.
    #[test]
    fn chain_order_does_not_matter_where_the_gate_allows_it() {
        let mut next = xorshift(0x5a7u64 << 32 | 0x1f2e_3d4c);
        let (mut local_runs, mut local_unions, mut local_functional) = (0, 0, 0);
        for round in 0..240 {
            let n = 6 + next(8);
            let mut axioms: Vec<String> = [
                "SubObjectPropertyOf(ObjectPropertyChain(:p :q) :s)",
                "SubObjectPropertyOf(:r :p)",
                "SubClassOf(:C0 ObjectSomeValuesFrom(:r :C1))",
                "SubClassOf(:C1 ObjectSomeValuesFrom(:q :C2))",
            ]
            .map(str::to_owned)
            .to_vec();
            for _ in 0..(16 + next(16)) {
                let (a, b, c) = (next(n), next(n), next(n));
                let role = ["p", "q", "r", "s", "z"][usize::try_from(next(5)).expect("fits")];
                let some = format!("ObjectSomeValuesFrom(:{role} :C{b})");
                axioms.push(match next(29) {
                    0..=3 => format!("SubClassOf(:C{a} :C{b})"),
                    4..=8 => format!("SubClassOf(:C{a} {some})"),
                    9..=10 => format!("SubClassOf({some} :C{c})"),
                    11 => format!("EquivalentClasses(:C{a} ObjectIntersectionOf(:C{c} {some}))"),
                    12 => format!("SubClassOf(ObjectIntersectionOf(:C{a} :C{b}) :C{c})"),
                    13 => format!("DisjointClasses(:C{a} :C{b})"),
                    14 => format!("SubObjectPropertyOf(:{role} :z)"),
                    15 => format!("ObjectPropertyDomain(:{role} :C{a})"),
                    16 => format!("ObjectPropertyRange(:{role} :C{a})"),
                    17 => format!("InverseObjectProperties(:{role} :i)"),
                    18 => format!("InverseFunctionalObjectProperty(:{role})"),
                    19 => format!("SubClassOf(:C{a} ObjectHasValue(:{role} :a{}))", next(3)),
                    20 => format!("SubClassOf(ObjectHasValue(:{role} :a{}) :C{a})", next(3)),
                    21 => format!("SubClassOf(:C{a} ObjectMaxCardinality(1 :{role}))"),
                    22 => format!(
                        "ObjectPropertyAssertion(:{role} :a{} :a{}) ClassAssertion(:C{a} :a0)",
                        next(3),
                        next(3)
                    ),
                    23 => format!("SubClassOf(:C{a} ObjectAllValuesFrom(:{role} :C{b}))"),
                    24 => format!("SubClassOf(ObjectAllValuesFrom(:{role} :C{b}) :C{a})"),
                    25 => {
                        format!("SubClassOf(:C{a} ObjectAllValuesFrom(:{role} ObjectOneOf(:a0)))")
                    }
                    26 => format!("SubClassOf(:C{a} ObjectMinCardinality(2 :{role} :C{b}))"),
                    27 => format!("SubClassOf(ObjectMinCardinality(2 :{role} :C{b}) :C{a})"),
                    _ => format!("SubClassOf(:C{a} ObjectMaxCardinality(2 :{role} :C{b}))"),
                });
            }
            // One in four each, so that most ontologies stay on the free side.
            for (k, special) in [
                "TransitiveObjectProperty(:p)".to_owned(),
                "ObjectPropertyDomain(:s owl:Nothing)".to_owned(),
                format!(
                    "{}(:C{} ObjectUnionOf(:C{} :C{}))",
                    ["SubClassOf", "EquivalentClasses"][usize::from(next(2) == 0)],
                    next(n),
                    next(n),
                    next(n)
                ),
                format!(
                    "DisjointUnion(:C{} :C{} :C{} :C{})",
                    next(n),
                    next(n),
                    next(n),
                    next(n)
                ),
                format!("FunctionalObjectProperty(:{})", ["p", "s"][round % 2]),
            ]
            .into_iter()
            .enumerate()
            {
                if next(4) == 0 || (k == 0 && round % 2 == 0) {
                    axioms.push(special);
                }
            }
            let src = shuffled(&axioms, &mut next);
            let internal = parse_internal(&src);
            let (local, mut configured, mut at_once) = as_configured_and_joined_at_once(&internal);
            // The classes minted for the steps of a merge depend on the order.
            let functional =
                src.contains(" FunctionalObject") || src.contains("\nFunctionalObject");
            if functional {
                [configured, at_once] = [configured, at_once].map(|d| of_the_input(&internal, d));
                local_functional += usize::from(local);
            }
            if src.contains("Union") || (functional && src.contains("Cardinality")) {
                let [configured, at_once] =
                    [&configured, &at_once].map(|d| of_satisfiable(d.clone()));
                assert_eq!(configured, at_once, "local={local} {src}");
                local_unions += usize::from(local && src.contains("Union"));
            } else {
                assert_eq!(configured, at_once, "local={local} {src}");
            }
            local_runs += usize::from(local && at_once.2.len() > 15);
        }
        assert!(local_runs > 60, "only {local_runs} runs used local chains");
        assert!(
            local_unions > 20,
            "only {local_unions} of them with a union"
        );
        assert!(
            local_functional > 20,
            "only {local_functional} runs with a functional role"
        );
    }

    /// A union of `n` disjoint classes: the forced-disjunct rule takes about `4n²` steps, for
    /// `n` classes that each exclude `n - 1` members, not `n²` for each of them.
    /// Sabotage: running the rule for every subsumer fails.
    #[test]
    fn a_large_disjoint_union_is_checked_once_per_exclusion() {
        use std::fmt::Write as _;
        let work = |n: u32, disjoint_union: bool| {
            let members: Vec<String> = (0..n).map(|i| format!(":M{i}")).collect();
            let members = members.join(" ");
            let mut src = if disjoint_union {
                format!("{HEADER}Ontology(DisjointUnion(:A {members})\n")
            } else {
                format!(
                    "{HEADER}Ontology(DisjointClasses({members})\n\
                     SubClassOf(:A ObjectUnionOf({members}))\n"
                )
            };
            for i in 0..n {
                // Subsumers that no union is about, and all members but one excluded.
                let _ = writeln!(src, "SubClassOf(:M{i} :P{i}) SubClassOf(:P{i} :Q)");
                let _ = writeln!(src, "SubClassOf(:M{i} :A)");
            }
            src.push(')');
            let internal = parse_internal(&src);
            let mut engine = prepared_engine(&internal);
            engine.seed(&internal);
            engine.run();
            let (a, m0) = (class(&internal, "A"), class(&internal, "M0"));
            assert!(engine.subsumers.contains(m0, a));
            assert!(!engine.subsumers.is_unsatisfiable(a));
            engine.union_work
        };
        for disjoint_union in [true, false] {
            let n = 60;
            let steps = work(n, disjoint_union);
            assert!(steps > 0);
            assert!(steps <= 8 * u64::from(n * n), "{steps}");
        }
    }

    /// Unions in unions: `Nₖ` is split into `Nₖ₊₁` and `width - 1` others. A class at the bottom
    /// has a union and an exclusion on each level, and each is looked at for itself, so the
    /// steps grow with the pairs of a class and a level above it: twice the depth, four times.
    /// Sabotage: looking at all disjunctions of the class for each subsumer (`Many`) fails.
    #[test]
    fn nested_unions_look_only_at_what_a_subsumer_changes() {
        use std::fmt::Write as _;
        let (depth, width) = (40, 6);
        let mut src = format!("{HEADER}Ontology(\n");
        for k in 0..depth {
            let others: Vec<String> = (1..width).map(|i| format!(":S{k}_{i}")).collect();
            let others = others.join(" ");
            let _ = writeln!(src, "DisjointUnion(:N{k} :N{} {others})", k + 1);
        }
        src.push(')');
        let internal = parse_internal(&src);
        let mut engine = prepared_engine(&internal);
        engine.seed(&internal);
        engine.run();
        let bottom = class(&internal, &format!("N{depth}"));
        assert!(engine.subsumers.contains(bottom, class(&internal, "N0")));
        assert!(!engine.subsumers.is_unsatisfiable(bottom));
        let pairs = depth * depth * width;
        let steps = engine.union_work;
        assert!(steps > 0);
        assert!(steps <= 60 * pairs, "{steps} for {pairs}");
    }

    /// Every pair id belongs to a fact.  Tails of a chain without a head used to get one per
    /// chain: `k` chains and `k` tails took `k²`.
    /// Sabotage: looking the pair up before the heads in `process_fact` fails.
    #[test]
    fn chains_without_heads_take_no_pair_ids() {
        use std::fmt::Write as _;
        let k = 24;
        for heads in ["", "SubClassOf(:B ObjectSomeValuesFrom(:p :A))"] {
            let mut src = format!("{HEADER}Ontology({heads}\n");
            for i in 0..k {
                let _ = writeln!(
                    src,
                    "SubObjectPropertyOf(ObjectPropertyChain(:p :q) :s{i}) \
                     SubClassOf(:A ObjectSomeValuesFrom(:q :T{i}))"
                );
            }
            src.push(')');
            let internal = parse_internal(&src);
            for local in [true, false] {
                let mut engine = prepared_engine(&internal);
                engine.chains_local = local;
                engine.seed(&internal);
                engine.run();
                let used: HashSet<(RoleId, ClassId)> =
                    engine.facts.iter().map(|f| (f.role, f.target)).collect();
                assert_eq!(
                    engine.facts.pair_count(),
                    used.len(),
                    "{heads} local={local}"
                );
                let derived = if heads.is_empty() { 0 } else { 1 + k * k };
                assert_eq!(used.len(), k + derived);
            }
        }
    }

    /// Long lists take the partner lookup: same conjunctions, same order as testing each.
    /// Sabotage: dropping the sort, or indexing only new entries past `SCAN_MAX`, fails.
    #[test]
    fn conjunction_index_finds_what_a_scan_finds() {
        let id = ClassId::new;
        let hub = id(0);
        // Two and three bodies in either position, the hub alone, and the hub twice.
        let mut bodies: Vec<Vec<ClassId>> = vec![vec![hub], vec![hub, hub]];
        for k in 0..60u32 {
            bodies.push(match k % 3 {
                0 => vec![hub, id(1 + (k * 7) % 20)],
                1 => vec![id(1 + (k * 5) % 20), hub],
                _ => vec![id(1 + k % 20), hub, id(1 + (k * 3) % 20)],
            });
        }
        bodies.push(vec![id(1), id(2)]);
        let bodies_of = |i: usize| &bodies[i][..];
        let index = ConjunctionIndex::new(30, bodies.len(), bodies_of);
        assert!(!index.by_partner.is_empty());
        for c in 0..30u32 {
            let mut subsumers = IdMatrix::with_capacity(30);
            subsumers.insert(c as usize, 0);
            for e in 1..=20 {
                if (e * 11 + c) % 4 == 0 {
                    subsumers.insert(c as usize, e);
                }
            }
            for d in subsumers.row_ascending(c as usize) {
                let want: Vec<usize> = (0..bodies.len())
                    .filter(|&i| bodies[i].contains(&id(d)))
                    .filter(|&i| {
                        bodies[i]
                            .iter()
                            .all(|b| subsumers.contains(c as usize, b.index()))
                    })
                    .collect();
                let mut got = index.complete(id(d), id(c), &subsumers, bodies_of);
                got.dedup();
                assert_eq!(got, want, "c={c} d={d}");
            }
        }
    }

    #[test]
    fn id_matrix_with_capacity_picks_rep_by_size() {
        assert!(matches!(
            IdMatrix::with_capacity(IdMatrix::DENSE_MAX),
            IdMatrix::Dense(_)
        ));
        assert!(matches!(
            IdMatrix::with_capacity(IdMatrix::DENSE_MAX + 1),
            IdMatrix::Rows(_)
        ));
    }

    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use owl_dl_core::convert::convert_ontology;
    use std::io::Cursor;

    pub(crate) fn parse_internal(src: &str) -> InternalOntology {
        let mut reader = Cursor::new(src);
        let (onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("ofn parses");
        convert_ontology(&onto).expect("conversion")
    }

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// #298 cost bound: a member of a multi-member `ObjectOneOf` is not "named" (a single
    /// enumeration of the `ABox` individuals would otherwise name them all and re-create the
    /// #289 blow-up); a `∃R.{a}` filler is, and so is its `SameIndividual`.
    #[test]
    fn nominal_named_individuals_skips_enumerations() {
        let internal = parse_internal(&format!(
            "{HEADER}Ontology(
            SubClassOf(:X ObjectSomeValuesFrom(:R ObjectOneOf(:a)))
            SameIndividual(:a :d)
            EquivalentClasses(:All ObjectOneOf(:a :b :c))
            SubClassOf(:Y ObjectSomeValuesFrom(:R ObjectOneOf(:b :c)))
            ObjectPropertyAssertion(:R :b :c))"
        ));
        let ind = |l: &str| {
            internal
                .vocabulary
                .individual_id(&format!("http://rustdl.test/{l}"))
                .expect("individual")
        };
        let named = nominal_named_individuals(&internal);
        assert_eq!(named, [ind("a"), ind("d")].into_iter().collect());
    }

    fn class(internal: &InternalOntology, local: &str) -> ClassId {
        internal
            .vocabulary
            .class_id(&format!("http://rustdl.test/{local}"))
            .expect("class declared")
    }

    // -----------------------------------------------------------------------
    // `saturate_with_deadline` canaries (the `RUSTDL_PREP_DEADLINE` half that
    // lives in this crate).
    // -----------------------------------------------------------------------

    /// The engine's class-universe size (named classes + Tseitin synthetics),
    /// computed the same way the engine computes it. Guessing it from
    /// `num_classes()` would silently truncate every closure comparison below.
    fn universe(internal: &InternalOntology) -> usize {
        let role_super_map = build_role_super(internal);
        let (_rules, _tseitin, num_total, _trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &no_unions());
        num_total
    }

    /// `deadline: None` must be EXACTLY [`saturate`] — same closure, and (by
    /// construction, since it delegates) not one extra clock read. The default
    /// classify path calls it this way, so a divergence here is a silent
    /// regression on every ontology.
    #[test]
    fn saturate_with_deadline_none_matches_saturate() {
        let internal = parse_internal(&top_broadcast_chain(40, 10));
        let base = saturate(&internal);
        let (bounded, aborted) = saturate_with_deadline(&internal, None);
        assert!(!aborted, "`None` can never abort");
        let n = universe(&internal);
        assert_eq!(
            closure_rows(&base, n),
            closure_rows(&bounded, n),
            "deadline-None closure must be byte-identical to `saturate`"
        );
    }

    /// An ALREADY-EXPIRED deadline on a fixpoint big enough to exceed the
    /// [`DEADLINE_CHECK_STRIDE`] must abort, and the partial closure must be a
    /// strict SUBSET of the complete one — never a superset. That subset
    /// direction is the soundness property the classify degradation path rests
    /// on: an abandoned fixpoint may MISS entailments, never invent one.
    #[test]
    fn expired_deadline_aborts_with_a_sound_subset_closure() {
        // 120 × 60 gives ~O(10^5) pops — comfortably past the 4096 stride.
        let internal = parse_internal(&top_broadcast_chain(120, 60));
        let full = saturate(&internal);
        // `checked_sub` rather than `-`: clippy forbids unchecked `Duration`
        // subtraction (the monotonic clock can sit below 1 s after boot).
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .expect("monotonic clock is at least 1 s past its origin");
        let (partial, aborted) = saturate_with_deadline(&internal, Some(past));
        assert!(
            aborted,
            "an expired deadline must abandon a fixpoint this large"
        );
        let n = universe(&internal);
        let full_rows: std::collections::HashSet<(usize, u32)> =
            closure_rows(&full, n).into_iter().collect();
        let partial_rows: std::collections::HashSet<(usize, u32)> =
            closure_rows(&partial, n).into_iter().collect();
        let extra: Vec<_> = partial_rows.difference(&full_rows).take(5).collect();
        assert!(
            extra.is_empty(),
            "partial closure contains {} row(s) absent from the complete closure \
             — an unsound over-derivation: {extra:?}",
            partial_rows.difference(&full_rows).count()
        );
        assert!(
            partial_rows.len() < full_rows.len(),
            "the abort must actually truncate ({} vs {} rows) — otherwise this \
             test proves nothing about bounding",
            partial_rows.len(),
            full_rows.len()
        );
    }

    /// A GENEROUS deadline must reach the same fixpoint as the unbounded run:
    /// bounding is not allowed to lose entailments when the budget suffices.
    #[test]
    fn generous_deadline_reaches_the_complete_fixpoint() {
        let internal = parse_internal(&top_broadcast_chain(40, 10));
        let full = saturate(&internal);
        let far = std::time::Instant::now() + std::time::Duration::from_secs(600);
        let (bounded, aborted) = saturate_with_deadline(&internal, Some(far));
        assert!(!aborted, "a 600 s deadline must not abort this fixture");
        let n = universe(&internal);
        assert_eq!(closure_rows(&full, n), closure_rows(&bounded, n));
    }

    /// `saturate_with_deadline` with `work_clock` forced, bypassing the
    /// environment (see [`run_with_dedup`] for why).
    fn run_bounded(
        internal: &InternalOntology,
        deadline: std::time::Instant,
        work_clock: bool,
    ) -> (Subsumers, bool) {
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &no_unions());
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            maybe_trace,
        );
        engine.work_clock = work_clock;
        engine.seed(internal);
        let aborted = engine.run_until(deadline);
        (engine.subsumers, aborted)
    }

    /// `k` subclasses of `A`, and `A ⊑ ∃r.Bⱼ` for `m` fillers: each `Sᵢ ⊑ A`
    /// pop copies all `m` facts onto `Sᵢ` (Phase 2d), so pops are few and the
    /// fact inserts many — the `ore_ont_15074` shape in miniature.
    fn fact_fan(k: usize, m: usize) -> String {
        use std::fmt::Write as _;
        let mut s = String::from(HEADER);
        s.push_str("Ontology(<http://rustdl.test/fan>\n");
        s.push_str("    Declaration(Class(:A))\n    Declaration(ObjectProperty(:r))\n");
        for i in 0..k {
            let _ = writeln!(s, "    Declaration(Class(:S{i}))");
            let _ = writeln!(s, "    SubClassOf(:S{i} :A)");
        }
        for j in 0..m {
            let _ = writeln!(s, "    Declaration(Class(:B{j}))");
            let _ = writeln!(s, "    SubClassOf(:A ObjectSomeValuesFrom(:r :B{j}))");
        }
        s.push_str(")\n");
        s
    }

    /// #262: with an expired deadline, the work clock abandons a fixpoint that
    /// has fewer than [`DEADLINE_CHECK_STRIDE`] pops but more than that many fact
    /// inserts. The pop clock never reads the clock on it, which is the defect.
    #[test]
    fn the_work_clock_reads_the_clock_on_insert_heavy_pops() {
        let internal = parse_internal(&fact_fan(50, 50));
        let full = saturate(&internal);
        let past = std::time::Instant::now()
            .checked_sub(std::time::Duration::from_secs(1))
            .expect("monotonic clock is at least 1 s past its origin");
        let n = universe(&internal);
        let (by_pops, aborted_by_pops) = run_bounded(&internal, past, false);
        assert!(
            !aborted_by_pops,
            "precondition: the fixture must finish in under {DEADLINE_CHECK_STRIDE} pops, \
             or it cannot tell the two clocks apart"
        );
        assert_eq!(closure_rows(&full, n), closure_rows(&by_pops, n));
        let (by_work, aborted_by_work) = run_bounded(&internal, past, true);
        assert!(
            aborted_by_work,
            "the work clock must read the expired deadline before the fixpoint ends"
        );
        let full_rows: std::collections::HashSet<(usize, u32)> =
            closure_rows(&full, n).into_iter().collect();
        assert!(
            closure_rows(&by_work, n)
                .iter()
                .all(|row| full_rows.contains(row)),
            "an abandoned fixpoint may miss rows, never invent one"
        );
    }

    /// With time to spare, the work clock reaches the complete fixpoint.
    #[test]
    fn the_work_clock_with_a_generous_deadline_is_complete() {
        let internal = parse_internal(&fact_fan(50, 50));
        let full = saturate(&internal);
        let far = std::time::Instant::now() + std::time::Duration::from_secs(600);
        let (bounded, aborted) = run_bounded(&internal, far, true);
        assert!(!aborted);
        let n = universe(&internal);
        assert_eq!(closure_rows(&full, n), closure_rows(&bounded, n));
    }

    // -----------------------------------------------------------------------
    // `RUSTDL_SAT_ENQUEUE_DEDUP` canaries.
    // -----------------------------------------------------------------------

    /// Run the saturator with `enqueue_dedup` forced to `dedup`, bypassing the
    /// environment (env vars are process-global; forcing the field keeps these
    /// tests immune to parallel-test interference and to the shipped default).
    ///
    /// Returns `(closure, peak todo_subsumer length, class-universe size)`.
    /// The universe size is taken from the engine rather than guessed from the
    /// named-class count — a guess that under-counts the Tseitin synthetics
    /// would silently truncate the closure comparison below.
    fn run_with_dedup(internal: &InternalOntology, dedup: bool) -> (Subsumers, usize, usize) {
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) =
            collect_el_rules_with_provenance(internal, &role_super_map, false, &no_unions());
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            maybe_trace,
        );
        engine.enqueue_dedup = dedup;
        engine.seed(internal);
        engine.run();
        let universe = engine.num_total_classes;
        (engine.subsumers, engine.peak_todo_subsumer, universe)
    }

    /// Flatten a closure to a sorted `(sub, sup)` list for exact comparison.
    fn closure_rows(subs: &Subsumers, num_total: usize) -> Vec<(usize, u32)> {
        let mut rows = Vec::new();
        for c in 0..num_total {
            for d in subs.subsumers.row_ascending(c) {
                rows.push((c, d));
            }
        }
        rows
    }

    /// A `⊤ ⊑ Cᵢ` broadcast over a `⊑`-chain — the `ore_ont_11085` shape in
    /// miniature.  The broadcast seeds `k × n` pairs, and each is then re-derived
    /// by transitivity once per intermediate class in the chain.
    fn top_broadcast_chain(n_classes: usize, n_tops: usize) -> String {
        use std::fmt::Write as _;
        let mut s = String::from(HEADER);
        s.push_str("Ontology(<http://rustdl.test/dedup>\n");
        for i in 0..n_classes {
            let _ = writeln!(s, "    Declaration(Class(:A{i}))");
        }
        // A chain A0 ⊑ A1 ⊑ … ⊑ A(n-1): a dense transitive closure.
        for i in 0..n_classes - 1 {
            let _ = writeln!(s, "    SubClassOf(:A{i} :A{})", i + 1);
        }
        // `⊤ ⊑ Tⱼ` broadcast, each Tⱼ also sitting on the chain's tail.
        for j in 0..n_tops {
            let _ = writeln!(s, "    Declaration(Class(:T{j}))");
            let _ = writeln!(s, "    SubClassOf(owl:Thing :T{j})");
            let _ = writeln!(s, "    SubClassOf(:T{j} :A{})", n_classes - 1);
        }
        s.push_str(")\n");
        s
    }

    /// **THE CANARY.**  Enqueue-time recording must bound `todo_subsumer` by the
    /// number of *distinct* class pairs, while computing a byte-identical
    /// closure.
    ///
    /// Without the fix the two paths are the same code, so *both* the bound and
    /// the "the defect is real" assertion below fail — which is what makes this
    /// test a guard rather than a description.
    ///
    /// **Sabotage-verified** (#688 queued-bit form): dropping the queued-bit
    /// test in `push_subsumer` fails the bound.  (The earlier record-at-enqueue
    /// form was pinned the same way; see the history file.)
    #[test]
    fn enqueue_dedup_bounds_the_subsumer_queue() {
        let internal = parse_internal(&top_broadcast_chain(60, 30));

        let (off_closure, off_peak, universe) = run_with_dedup(&internal, false);
        let (on_closure, on_peak, universe_on) = run_with_dedup(&internal, true);
        assert_eq!(
            universe, universe_on,
            "class universe must not depend on the flag"
        );
        let num_total = universe;

        // 1. Verdict identity — the whole point of the fix being a perf fix.
        assert_eq!(
            closure_rows(&off_closure, num_total),
            closure_rows(&on_closure, num_total),
            "enqueue-dedup must compute a byte-identical closure",
        );

        // 2. The bound: with dedup, a pair enters the queue at most once, so the
        //    peak can never exceed the number of pairs in the final closure.
        let distinct_pairs = closure_rows(&on_closure, num_total).len();
        assert!(
            on_peak <= distinct_pairs,
            "dedup peak {on_peak} must be bounded by the {distinct_pairs} distinct \
             closure pairs (a pair may be enqueued at most once)",
        );

        // 3. The defect is real: without dedup the same pairs are re-pushed once
        //    per intermediate class, so the queue runs far past that bound.
        assert!(
            off_peak > distinct_pairs,
            "expected the un-deduped queue to exceed the {distinct_pairs}-pair \
             bound (got {off_peak}); if this fails the fixture no longer \
             reproduces the duplicate-re-push defect",
        );
        assert!(
            off_peak > on_peak * 2,
            "expected a >2x peak-queue reduction from enqueue dedup, \
             got off={off_peak} on={on_peak}",
        );
    }

    /// Dedup must not lose a seeded pair: the closure is pinned against the
    /// un-deduped path over a fixture that exercises the reflexive, told,
    /// `⊤ ⊑ C`-broadcast and Tseitin-introduction seed sites.  With the #688
    /// queued-bit form a push that bypasses `push_subsumer` is only an extra
    /// duplicate (pairs are still recorded at pop), so this pins identity and
    /// `enqueue_dedup_bounds_the_subsumer_queue` pins the bound.  Sabotage: a
    /// queued-bit that also suppresses the first push of a pair (testing
    /// `contains` instead of `insert`) fails this test.
    #[test]
    fn enqueue_dedup_loses_no_seeded_pair() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/seedroute>\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
    Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:T))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(owl:Thing :T)\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
    EquivalentClasses(:D ObjectIntersectionOf(:C :T))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(ObjectSomeValuesFrom(:r :C) :E)\n\
)\n"
        ));
        let (off_closure, _, num_total) = run_with_dedup(&internal, false);
        let (on_closure, _, _) = run_with_dedup(&internal, true);
        assert_eq!(
            closure_rows(&off_closure, num_total),
            closure_rows(&on_closure, num_total),
            "dedup must not drop a seeded pair (reflexive / told / ⊤-broadcast / \
             Tseitin-introduced)",
        );
        // Sanity: the fixture actually derives something non-trivial, so the
        // equality above is not two empty closures agreeing.
        assert!(
            on_closure.contains(class(&internal, "A"), class(&internal, "E")),
            "fixture must derive A ⊑ E (∃r.B ⊑ ∃r.C ⊑ E)",
        );
        assert!(
            on_closure.contains(class(&internal, "A"), class(&internal, "D")),
            "fixture must derive A ⊑ D (A ⊑ C and ⊤ ⊑ T ⟹ A ⊑ C ⊓ T ≡ D)",
        );
    }

    // -----------------------------------------------------------------------
    // #688 canaries: `RUSTDL_SAT_TRANS_DIFF` (a) and `RUSTDL_SAT_ET_LOCAL` (b).
    // -----------------------------------------------------------------------

    /// The three #688 saturation levers, forced on the engine (bypassing the
    /// environment, as [`run_with_dedup`] does).
    #[derive(Clone, Copy, Debug)]
    struct Levers {
        dedup: bool,
        trans_diff: bool,
        et_local: bool,
    }

    /// Everything a lever may not change, plus the two cost counters.
    struct LeverRun {
        rows: Vec<(usize, u32)>,
        unsat: Vec<usize>,
        facts: Vec<(u32, u32, u32)>,
        /// The existential facts in derivation order (`engine.facts`).
        fact_seq: Vec<(u32, u32, u32)>,
        /// With proof recording: every recorded step, as sorted debug strings.
        proof_steps: Vec<String>,
        universe: usize,
        peak: usize,
        work: u64,
    }

    fn run_levers(internal: &InternalOntology, lv: Levers, record_proofs: bool) -> LeverRun {
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(internal);
        let (rules, tseitin, num_total_classes, maybe_trace) = collect_el_rules_with_provenance(
            internal,
            &role_super_map,
            record_proofs,
            &no_unions(),
        );
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            record_proofs,
            maybe_trace,
        );
        engine.enqueue_dedup = lv.dedup;
        engine.trans_diff = lv.trans_diff;
        engine.et_local = lv.et_local;
        engine.seed(internal);
        engine.run();
        let universe = engine.num_total_classes;
        let mut facts: Vec<(u32, u32, u32)> = engine
            .facts
            .iter()
            .map(|f| (f.sub.index(), f.role.index(), f.target.index()))
            .collect();
        facts.sort_unstable();
        let fact_seq = engine
            .facts
            .iter()
            .map(|f| (f.sub.index(), f.role.index(), f.target.index()))
            .collect();
        let mut proof_steps: Vec<String> = engine
            .proof_trace
            .as_ref()
            .map(|t| {
                t.steps
                    .iter()
                    .map(|(f, i)| format!("{f:?} <= {:?} {:?}", i.rule, i.premise_facts))
                    .collect()
            })
            .unwrap_or_default();
        proof_steps.sort_unstable();
        LeverRun {
            rows: closure_rows(&engine.subsumers, universe),
            unsat: engine.subsumers.unsatisfiable.ones().collect(),
            facts,
            fact_seq,
            proof_steps,
            universe,
            peak: engine.peak_todo_subsumer,
            work: engine.trans_candidates,
        }
    }

    /// All eight lever combinations, the all-off baseline first.
    fn all_levers() -> Vec<Levers> {
        let mut v = Vec::new();
        for bits in 0..8u8 {
            v.push(Levers {
                dedup: bits & 1 != 0,
                trans_diff: bits & 2 != 0,
                et_local: bits & 4 != 0,
            });
        }
        v
    }

    /// The hand fixtures of the #688 plan review: `(name, ofn, expect)`, where
    /// each `expect` line is `+ A B` (A ⊑ B entailed) or `- A B` (not entailed),
    /// over `urn:t:` IRIs.  The `-rev` shapes declare the filler first, so a
    /// derived fact is created after all of its filler's pairs were popped:
    /// only ET-fact can fire its trigger there.  `fx-late-body` is the shape
    /// only ET-target can fire.  `fx-func-merge-rf` is the functional
    /// witness-merge, which bypasses the Phase 2d fan-out.
    const ISSUE688_FIXTURES: &[(&str, &str, &str)] = &[
        (
            "fx-conj-late",
            include_str!("../tests/fixtures/issue688/fx-conj-late.ofn"),
            include_str!("../tests/fixtures/issue688/fx-conj-late.expect"),
        ),
        (
            "fx-exists-cycle",
            include_str!("../tests/fixtures/issue688/fx-exists-cycle.ofn"),
            include_str!("../tests/fixtures/issue688/fx-exists-cycle.expect"),
        ),
        (
            "fx-exists-top",
            include_str!("../tests/fixtures/issue688/fx-exists-top.ofn"),
            include_str!("../tests/fixtures/issue688/fx-exists-top.expect"),
        ),
        (
            "fx-cycle3",
            include_str!("../tests/fixtures/issue688/fx-cycle3.ofn"),
            include_str!("../tests/fixtures/issue688/fx-cycle3.expect"),
        ),
        (
            "fx-top-proof",
            include_str!("../tests/fixtures/issue688/fx-top-proof.ofn"),
            include_str!("../tests/fixtures/issue688/fx-top-proof.expect"),
        ),
        (
            "fx-func-merge",
            include_str!("../tests/fixtures/issue688/fx-func-merge.ofn"),
            include_str!("../tests/fixtures/issue688/fx-func-merge.expect"),
        ),
        (
            "fx-func-merge-rf",
            include_str!("../tests/fixtures/issue688/fx-func-merge-rf.ofn"),
            include_str!("../tests/fixtures/issue688/fx-func-merge-rf.expect"),
        ),
        (
            "fx-late-body",
            include_str!("../tests/fixtures/issue688/fx-late-body.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-body.expect"),
        ),
        (
            "fx-late-chain",
            include_str!("../tests/fixtures/issue688/fx-late-chain.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-chain.expect"),
        ),
        (
            "fx-late-chain-rev",
            include_str!("../tests/fixtures/issue688/fx-late-chain-rev.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-chain-rev.expect"),
        ),
        (
            "fx-late-domain",
            include_str!("../tests/fixtures/issue688/fx-late-domain.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-domain.expect"),
        ),
        (
            "fx-late-stack-rev",
            include_str!("../tests/fixtures/issue688/fx-late-stack-rev.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-stack-rev.expect"),
        ),
        (
            "fx-late-subclass",
            include_str!("../tests/fixtures/issue688/fx-late-subclass.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-subclass.expect"),
        ),
        (
            "fx-late-trans",
            include_str!("../tests/fixtures/issue688/fx-late-trans.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-trans.expect"),
        ),
        (
            "fx-late-trans-rev",
            include_str!("../tests/fixtures/issue688/fx-late-trans-rev.ofn"),
            include_str!("../tests/fixtures/issue688/fx-late-trans-rev.expect"),
        ),
        (
            "fx-nested",
            include_str!("../tests/fixtures/issue688/fx-nested.ofn"),
            include_str!("../tests/fixtures/issue688/fx-nested.expect"),
        ),
        (
            "fx-range",
            include_str!("../tests/fixtures/issue688/fx-range.ofn"),
            include_str!("../tests/fixtures/issue688/fx-range.expect"),
        ),
        (
            "fx-top-exists",
            include_str!("../tests/fixtures/issue688/fx-top-exists.ofn"),
            include_str!("../tests/fixtures/issue688/fx-top-exists.expect"),
        ),
    ];

    /// The issue's generator: `chain` (`Cᵢ ⊑ Cᵢ₊₁`) or `exists`
    /// (`Cᵢ₊₁ ≡ ∃p.Cᵢ`, `Cᵢ₊₁ ⊑ Cᵢ`), over `urn:t:`.
    fn issue688_generator(shape: &str, n: usize) -> String {
        use std::fmt::Write as _;
        let mut s = String::from("Prefix(:=<urn:t:>)\nOntology(\n");
        for i in 0..n - 1 {
            if shape == "exists" {
                let _ = writeln!(
                    s,
                    "EquivalentClasses(:C{} ObjectSomeValuesFrom(:p :C{i}))",
                    i + 1
                );
                let _ = writeln!(s, "SubClassOf(:C{} :C{i})", i + 1);
            } else {
                let _ = writeln!(s, "SubClassOf(:C{i} :C{})", i + 1);
            }
        }
        s.push_str(")\n");
        s
    }

    /// Check one run against a fixture's `+`/`-` lines; returns the failures.
    fn issue688_expect_failures(
        internal: &InternalOntology,
        run: &LeverRun,
        expect: &str,
    ) -> Vec<String> {
        let id = |local: &str| {
            internal
                .vocabulary
                .class_id(&format!("urn:t:{local}"))
                .expect("fixture class declared")
                .index()
        };
        let mut bad = Vec::new();
        for line in expect.lines().filter(|l| !l.trim().is_empty()) {
            let mut it = line.split_whitespace();
            let (Some(sign), Some(a), Some(b)) = (it.next(), it.next(), it.next()) else {
                panic!("malformed expect line {line:?}");
            };
            let (ia, ib) = (id(a), id(b));
            let has = run.rows.binary_search(&(ia as usize, ib)).is_ok()
                || run.unsat.contains(&(ia as usize));
            if (sign == "+") != has {
                bad.push(line.to_owned());
            }
        }
        bad
    }

    /// **(a) is order-exact.**  `row_minus(a, b)` must equal `row_ascending(a)`
    /// filtered by `!contains(b, ·)` *as an ordered list*, on both
    /// representations and after `grow_to`.  A closure-level test cannot see an
    /// ordering defect in (a), since the fixpoint does not depend on push
    /// order; this test (and the proof-order tests) can.
    #[test]
    fn issue688_row_minus_is_the_ordered_filtered_row() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for &(n, grown) in &[(1usize, 3usize), (7, 70), (64, 64), (65, 130), (150, 200)] {
            let mut dense = IdMatrix::with_capacity(n);
            let mut sparse = IdMatrix::Rows(vec![Row::default(); n]);
            for phase in 0..2 {
                let width = if phase == 0 { n } else { grown };
                for _ in 0..(width * 4) {
                    let i = usize::try_from(next() % width as u64).expect("fits");
                    let j = u32::try_from(next() % width as u64).expect("fits");
                    dense.insert(i, j);
                    sparse.insert(i, j);
                }
                for m in [&dense, &sparse] {
                    // One row past the end: a missing `a` is empty, a missing `b`
                    // subtracts nothing.
                    for a in 0..=width {
                        for b in 0..=width {
                            let mut want = m.row_ascending(a);
                            want.retain(|&j| !m.contains(b, j));
                            assert_eq!(m.row_minus(a, b), want, "n={n} width={width} a={a} b={b}");
                        }
                    }
                }
                dense.grow_to(grown);
                sparse.grow_to(grown);
            }
        }
    }

    /// `row_minus_all` (the dedup + (a) difference) is ordered exactly like
    /// `row_ascending(a)` filtered by every subtracted row, on dense, sparse and
    /// mixed arguments, across `grow_to`.  Sabotage: reversing its dense output
    /// fails this test (nothing else in the crate catches it).
    #[test]
    fn issue688_row_minus_all_is_the_ordered_filtered_row() {
        let mut seed: u64 = 0x5eed_0688_dead_beef;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for &(n, grown) in &[(5usize, 9usize), (64, 64), (65, 140), (130, 200)] {
            let mk = |dense: bool| {
                if dense {
                    IdMatrix::with_capacity(n)
                } else {
                    IdMatrix::Rows(vec![Row::default(); n])
                }
            };
            let mut ms = [mk(true), mk(true), mk(true), mk(false), mk(false)];
            for phase in 0..2 {
                let width = if phase == 0 { n } else { grown };
                for m in &mut ms {
                    for _ in 0..(width * 3) {
                        let i = usize::try_from(next() % width as u64).expect("fits");
                        let j = u32::try_from(next() % width as u64).expect("fits");
                        m.insert(i, j);
                    }
                }
                // (base, minus matrices): all dense, all sparse, mixed.
                for &(bi, ref others) in
                    &[(0usize, [1usize, 2]), (3, [4, 3]), (0, [3, 1]), (4, [0, 2])]
                {
                    for a in (0..=width).step_by(3) {
                        for b in (0..=width).step_by(5) {
                            let c = (b * 7 + 1) % (width + 1);
                            let minus = [(&ms[others[0]], b), (&ms[others[1]], c)];
                            let mut want = ms[bi].row_ascending(a);
                            want.retain(|&j| !minus.iter().any(|(m, r)| m.contains(*r, j)));
                            assert_eq!(
                                row_minus_all(&ms[bi], a, &minus),
                                want,
                                "n={n} width={width} base={bi} a={a} b={b} c={c}"
                            );
                        }
                    }
                }
                for m in &mut ms {
                    m.grow_to(grown);
                }
            }
        }
    }

    /// **All eight lever combinations compute the same closure** (every row
    /// over the whole class universe, the unsat set and the existential facts)
    /// on the #688 fixtures and on the issue's generators, and every run meets
    /// each fixture's hand-derived `+`/`-` expectations.
    ///
    /// Sabotage-verified (each confirmed to FAIL this test):
    /// - dropping the ET-fact `enqueue_subsumer(fact.sub, head)` fails at
    ///   `fx-late-chain-rev` under (b) (the plan review also saw
    ///   `fx-late-trans-rev` and `fx-late-stack-rev` fail); with (b) on, eight
    ///   older tests in this file (functional merge, role chain, transitive
    ///   role) fail as well;
    /// - reverting `RUSTDL_SAT_ENQUEUE_DEDUP` to record-at-enqueue fails the
    ///   derivation-order assertion (first at `fx-conj-late`);
    /// - subtracting the transpose queue in (a)'s forward leg (a fwd/bwd swap)
    ///   fails `fx-cycle3` under dedup + (a): `D ⊑ C` is lost;
    /// - dropping the ET-target one fails `fx-late-body` under (b), and **only
    ///   this test** catches it: the fan-outs mask it whenever (b) is off.
    ///
    /// Not pinned, and not part of (b): the domain rule's own fan-out to the
    /// subclasses of `fact.sub` in `process_fact` (emptying it under (b) leaves
    /// this test green; it is redundant by the same transitivity argument).
    #[test]
    fn issue688_levers_compute_the_same_closure() {
        let mut inputs: Vec<(String, String, &str)> = ISSUE688_FIXTURES
            .iter()
            .map(|&(name, ofn, expect)| (name.to_owned(), ofn.to_owned(), expect))
            .collect();
        inputs.push((
            "chain40".into(),
            issue688_generator("chain", 40),
            "+ C0 C39\n- C39 C0\n",
        ));
        inputs.push((
            "exists25".into(),
            issue688_generator("exists", 25),
            "+ C24 C0\n- C0 C24\n",
        ));
        for (name, ofn, expect) in &inputs {
            let internal = parse_internal(ofn);
            let base = run_levers(&internal, all_levers()[0], false);
            assert!(
                issue688_expect_failures(&internal, &base, expect).is_empty(),
                "{name}: the baseline misses its expectations"
            );
            for lv in all_levers() {
                let run = run_levers(&internal, lv, false);
                let bad = issue688_expect_failures(&internal, &run, expect);
                assert!(
                    bad.is_empty(),
                    "{name} {lv:?}: expectation failures {bad:?}"
                );
                assert_eq!(run.universe, base.universe, "{name} {lv:?}: universe");
                assert!(run.rows == base.rows, "{name} {lv:?}: closure rows differ");
                assert_eq!(run.unsat, base.unsat, "{name} {lv:?}: unsat set");
                assert!(
                    run.facts == base.facts,
                    "{name} {lv:?}: existential facts differ"
                );
                // Dedup and (a) keep main's derivation ORDER (only (b) changes it):
                // the facts arrive in the same sequence.  Record-at-enqueue dedup broke
                // this, and with it the functional merge's synthetic count.
                if !lv.et_local {
                    assert!(
                        run.fact_seq == base.fact_seq,
                        "{name} {lv:?}: fact derivation order differs from main's"
                    );
                }
            }
        }
    }

    /// Proof recording keeps the pre-#688 rules ((b) is ignored there), and
    /// must derive the same closure as plain saturation under every lever,
    /// with the same recorded proof steps as the flag-off proof run.
    /// Sabotage: letting dedup + (a) subtract queued pairs while recording
    /// proofs fails at `fx-top-proof` (the `⊤ ⊑ C` seed's step is lost).
    #[test]
    fn issue688_proof_mode_matches_on_the_fixtures() {
        for &(name, ofn, _) in ISSUE688_FIXTURES {
            let internal = parse_internal(ofn);
            let base = run_levers(&internal, all_levers()[0], false);
            let base_proof = run_levers(&internal, all_levers()[0], true);
            assert!(!base_proof.proof_steps.is_empty(), "{name}: no proof steps");
            for lv in all_levers() {
                let proof = run_levers(&internal, lv, true);
                // The levers must not change which proof steps are recorded
                // (`fx-top-proof`: dedup + (a) once dropped B ⊑ C's step).
                assert!(
                    proof.proof_steps == base_proof.proof_steps,
                    "{name} {lv:?}: recorded proof steps differ from the flag-off run"
                );
                assert!(
                    proof.rows == base.rows,
                    "{name} {lv:?}: proof-mode closure differs"
                );
                assert_eq!(proof.unsat, base.unsat, "{name} {lv:?}: proof-mode unsat");
            }
        }
    }

    /// **(a) is where the transitivity cost goes.**  On a chain, the filtered
    /// scan visits every super of `D` and every sub of `C` per pop; the row
    /// difference visits only the new ones.  `work` here is the engine's
    /// `trans_candidates`, the candidates visited.  Also pins the queue bound
    /// with (a) and dedup together.
    ///
    /// Sabotage-verified: making `row_minus` return the whole of row `a` (the
    /// old candidate set) fails the work assertion.
    #[test]
    fn issue688_trans_diff_visits_only_new_candidates() {
        let internal = parse_internal(&issue688_generator("chain", 120));
        let off = Levers {
            dedup: true,
            trans_diff: false,
            et_local: false,
        };
        let on = Levers {
            trans_diff: true,
            ..off
        };
        let r_off = run_levers(&internal, off, false);
        let r_on = run_levers(&internal, on, false);
        assert!(r_on.rows == r_off.rows);
        assert!(
            r_on.work * 10 < r_off.work,
            "expected (a) to cut candidate visits >10x on a chain: off={} on={}",
            r_off.work,
            r_on.work
        );
        assert!(r_on.peak <= r_on.rows.len(), "dedup + (a): queue bound");
    }

    /// NOMINAL-FILLER TYPING canary (`RUSTDL_NOMINAL_TYPING`, default-ON): a nominal
    /// filler typed by `ClassAssertion` lifts the existential — `X ⊑ ∃r.{a}`, `a:C`,
    /// `D ≡ ∃r.C` ⟹ `X ⊑ D` (via `NomKey(a) ⊑ C` + CR5). The DMOP gap pattern.
    #[test]
    fn nominal_filler_typing_lifts_existential() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/nt>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(NamedIndividual(:a))\n\
    ClassAssertion(:C :a)\n\
    SubClassOf(:X ObjectHasValue(:r :a))\n\
    EquivalentClasses(:D ObjectSomeValuesFrom(:r :C))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "D")),
            "X ⊑ ∃r.{{a}} + a:C + D≡∃r.C ⟹ X ⊑ D (nominal-filler typing)"
        );
    }

    /// ONEOF-SUBSUMER positive (`RUSTDL_ONEOF_SUBSUMER`, default-ON): every member of
    /// an enumerated class is typed `C` ⟹ the class is `⊑ C`. The ORE 5107 pattern.
    #[test]
    fn oneof_subsumer_all_members_typed() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:C))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    ClassAssertion(:C :a) ClassAssertion(:C :b)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "C")),
            "X ≡ {{a,b}} + a:C + b:C ⟹ X ⊑ C (oneof-subsumer)"
        );
    }

    /// ONEOF-SUBSUMER cascade: a told subclass of the enumerated class inherits the
    /// seeded subsumption via told-closure (ORE 5107 `LeisureTime ⊑ Anytime ⊑ Hours`).
    #[test]
    fn oneof_subsumer_cascades_via_told() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:Y))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    ClassAssertion(:C :a) ClassAssertion(:C :b)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
    SubClassOf(:Y :X)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "Y"), class(&internal, "C")),
            "Y ⊑ X ≡ {{a,b}} + a,b:C ⟹ Y ⊑ C (cascade)"
        );
    }

    /// #180 (`RUSTDL_ONEOF_TOLD_CLOSURE`): members typed with DIFFERENT leaves that
    /// share a told superclass. The ORE 6822 pattern (`EducationOrdering`).
    #[test]
    fn oneof_subsumer_meets_at_a_told_superclass() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:L1)) Declaration(Class(:L2))\n\
    Declaration(Class(:M)) Declaration(Class(:C))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    SubClassOf(:L1 :C) SubClassOf(:L2 :M) SubClassOf(:M :C)\n\
    ClassAssertion(:L1 :a) ClassAssertion(:L2 :b)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "C")),
            "X ≡ {{a,b}}, a:L1 ⊑ C, b:L2 ⊑ M ⊑ C ⟹ X ⊑ C"
        );
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "M")),
            "only b reaches M, so X ⊄ M (no FP)"
        );
    }

    /// #180 FP guard: the told closure must not let one member's superclass stand
    /// in for another member that never reaches it.
    #[test]
    fn oneof_subsumer_closure_needs_every_member() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:L1)) Declaration(Class(:L2))\n\
    Declaration(Class(:C))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    SubClassOf(:L1 :C)\n\
    ClassAssertion(:L1 :a) ClassAssertion(:L2 :b)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "C")),
            "b:L2 with L2 ⋢ C ⟹ X ⊄ C (no FP)"
        );
    }

    /// ONEOF-SUBSUMER NEGATIVE (FP landmine): a member with NO asserted type is
    /// unconstrained ⟹ the intersection collapses to ∅ ⟹ NO subsumption seeded.
    #[test]
    fn oneof_subsumer_typeless_member_no_seed() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:C))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    ClassAssertion(:C :a)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "C")),
            "X ≡ {{a,b}} + a:C only (b typeless) ⟹ X ⊄ C (no FP)"
        );
    }

    /// ONEOF-SUBSUMER NEGATIVE: members disagree on type ⟹ NO common subsumer.
    #[test]
    fn oneof_subsumer_disagreeing_members_no_seed() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:D))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    ClassAssertion(:C :a) ClassAssertion(:D :b)\n\
    EquivalentClasses(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "C")),
            "X ≡ {{a,b}} + a:C + b:D ⟹ X ⊄ C (no FP)"
        );
    }

    /// ONEOF-SUBSUMER NEGATIVE: a non-nominal disjunct means `X` is NOT bounded by the
    /// enumeration ⟹ the all-nominal guard must reject ⟹ NO subsumption seeded.
    #[test]
    fn oneof_subsumer_non_nominal_disjunct_no_seed() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/oo>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:E))\n\
    Declaration(NamedIndividual(:a))\n\
    ClassAssertion(:C :a)\n\
    SubClassOf(:X ObjectUnionOf(ObjectOneOf(:a) :E))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "C")),
            "X ⊑ {{a}} ⊔ E + a:C ⟹ X ⊄ C (non-nominal disjunct, no FP)"
        );
    }

    #[test]
    fn transitive_subsumption_closes() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "A"), class(&internal, "B")));
        assert!(subs.contains(class(&internal, "B"), class(&internal, "C")));
        assert!(subs.contains(class(&internal, "A"), class(&internal, "C")));
    }

    #[test]
    fn and_right_distributes() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A ObjectIntersectionOf(:B :C))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "A"), class(&internal, "B")));
        assert!(subs.contains(class(&internal, "A"), class(&internal, "C")));
    }

    /// #180: `hasMember ⊑ hasElt` with `memberOf ≡ hasMember⁻` and
    /// `eltOf ≡ hasElt⁻` entails `memberOf ⊑ eltOf`, so `eltOf`'s domain applies
    /// to `P ⊑ ∃memberOf.Z`. The named-only closure missed it.
    #[test]
    fn signed_closure_carries_a_domain_through_two_inverse_pairs() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:P)) Declaration(Class(:Z)) Declaration(Class(:G))\n\
    Declaration(ObjectProperty(:memberOf)) Declaration(ObjectProperty(:hasMember))\n\
    Declaration(ObjectProperty(:hasElt)) Declaration(ObjectProperty(:eltOf))\n\
    SubObjectPropertyOf(:hasMember :hasElt)\n\
    InverseObjectProperties(:hasElt :eltOf)\n\
    InverseObjectProperties(:hasMember :memberOf)\n\
    ObjectPropertyDomain(:eltOf :G)\n\
    SubClassOf(:P ObjectSomeValuesFrom(:memberOf :Z))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "P"), class(&internal, "G")));
    }

    /// FP guard for the test above: `hasMember` itself is NOT a sub-role of
    /// `eltOf` (it is a sub-role of `eltOf⁻`), so `eltOf`'s domain lands on the
    /// `hasMember`-successor, never on `P`.
    #[test]
    fn signed_closure_keeps_polarity_for_the_forward_role() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:P)) Declaration(Class(:Z)) Declaration(Class(:G))\n\
    Declaration(ObjectProperty(:hasMember)) Declaration(ObjectProperty(:hasElt))\n\
    Declaration(ObjectProperty(:eltOf))\n\
    SubObjectPropertyOf(:hasMember :hasElt)\n\
    InverseObjectProperties(:hasElt :eltOf)\n\
    ObjectPropertyDomain(:eltOf :G)\n\
    SubClassOf(:P ObjectSomeValuesFrom(:hasMember :Z))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(!subs.contains(class(&internal, "P"), class(&internal, "G")));
    }

    /// FP guard: a declared inverse pair alone makes `q ≡ p⁻`, not `q ⊑ p`.
    #[test]
    fn signed_closure_does_not_equate_a_role_with_its_inverse() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:P)) Declaration(Class(:Z)) Declaration(Class(:G))\n\
    Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
    InverseObjectProperties(:p :q)\n\
    ObjectPropertyDomain(:p :G)\n\
    SubClassOf(:P ObjectSomeValuesFrom(:q :Z))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(!subs.contains(class(&internal, "P"), class(&internal, "G")));
    }

    /// Symmetry crosses polarity: `Symmetric(p)` and `q ≡ p⁻` give `q ≡ p`.
    #[test]
    fn signed_closure_uses_symmetry() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:P)) Declaration(Class(:Z)) Declaration(Class(:G))\n\
    Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
    InverseObjectProperties(:p :q)\n\
    SymmetricObjectProperty(:p)\n\
    ObjectPropertyDomain(:p :G)\n\
    SubClassOf(:P ObjectSomeValuesFrom(:q :Z))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "P"), class(&internal, "G")));
    }

    /// An inverse on the sub side of a told inclusion: `a⁻ ⊑ b` with `c ≡ a⁻`
    /// gives `c ⊑ b`.
    #[test]
    fn signed_closure_reads_an_inverse_sub_role_axiom() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:P)) Declaration(Class(:Z)) Declaration(Class(:G))\n\
    Declaration(ObjectProperty(:a)) Declaration(ObjectProperty(:b))\n\
    Declaration(ObjectProperty(:c))\n\
    SubObjectPropertyOf(ObjectInverseOf(:a) :b)\n\
    InverseObjectProperties(:a :c)\n\
    ObjectPropertyDomain(:b :G)\n\
    SubClassOf(:P ObjectSomeValuesFrom(:c :Z))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "P"), class(&internal, "G")));
    }

    #[test]
    fn and_left_conjunctive_trigger_fires() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:X))\n\
    SubClassOf(:X :A)\n\
    SubClassOf(:X :B)\n\
    SubClassOf(ObjectIntersectionOf(:A :B) :C)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "X"), class(&internal, "C")));
    }

    #[test]
    fn equivalent_classes_both_directions() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    EquivalentClasses(:A :B)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "A"), class(&internal, "B")));
        assert!(subs.contains(class(&internal, "B"), class(&internal, "A")));
    }

    #[test]
    fn existential_propagation_pizza_food() {
        // Classic EL pattern:
        //   Pizza        ⊑ ∃hasTopping.Topping
        //   Topping      ⊑ EdibleThing
        //   ∃hasTopping.EdibleThing ⊑ FoodItem
        // ⇒ Pizza ⊑ FoodItem.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pizza))\n\
    Declaration(Class(:Topping))\n\
    Declaration(Class(:EdibleThing))\n\
    Declaration(Class(:FoodItem))\n\
    Declaration(ObjectProperty(:hasTopping))\n\
    SubClassOf(:Pizza ObjectSomeValuesFrom(:hasTopping :Topping))\n\
    SubClassOf(:Topping :EdibleThing)\n\
    SubClassOf(ObjectSomeValuesFrom(:hasTopping :EdibleThing) :FoodItem)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Pizza"), class(&internal, "FoodItem")));
    }

    #[test]
    fn existential_gci_compound_consequent_propagates() {
        // Regression for the ORE ChEBI/GOCHE EL-completeness gap (2026-07-19):
        // a GCI with a COMPOUND-existential CONSEQUENT `∃r.C ⊑ ∃s.C` was dropped
        // (only atomic RHS heads were turned into existential triggers), so a
        // defined class `GOCHE ≡ ∃s.C ⊓ D` was never recognized.
        //   s ⊑ r
        //   GOCHE ≡ ∃s.C ⊓ D
        //   ∃r.C ⊑ ∃s.C                (compound-∃ consequent)
        //   X ⊑ ∃r.C ⊓ D
        // ⇒ X ⊑ GOCHE  (X⊑∃r.C →GCI→ ∃s.C; X⊑D ⟹ X ⊑ ∃s.C ⊓ D = GOCHE).
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:GOCHE))\n\
    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
    SubObjectPropertyOf(:s :r)\n\
    EquivalentClasses(:GOCHE ObjectIntersectionOf(ObjectSomeValuesFrom(:s :C) :D))\n\
    SubClassOf(ObjectSomeValuesFrom(:r :C) ObjectSomeValuesFrom(:s :C))\n\
    SubClassOf(:X ObjectIntersectionOf(ObjectSomeValuesFrom(:r :C) :D))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "GOCHE")),
            "X ⊑ GOCHE must be derived via the compound-∃ consequent GCI"
        );
    }

    #[test]
    fn existential_gci_compound_consequent_negative_control() {
        // Same as above but WITHOUT the `∃r.C ⊑ ∃s.C` GCI ⇒ X ⊑ GOCHE must NOT
        // hold (guards against an over-firing fix that would be unsound).
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:GOCHE))\n\
    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
    SubObjectPropertyOf(:s :r)\n\
    EquivalentClasses(:GOCHE ObjectIntersectionOf(ObjectSomeValuesFrom(:s :C) :D))\n\
    SubClassOf(:X ObjectIntersectionOf(ObjectSomeValuesFrom(:r :C) :D))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "GOCHE")),
            "without the GCI, X ⊑ GOCHE must NOT be derived (soundness control)"
        );
    }

    #[test]
    fn role_hierarchy_propagates_through_existential() {
        // SubObjectPropertyOf(hasOwner, hasContact); a—hasOwner→...
        // existential on the right; ∃hasContact-trigger on the left.
        // The fact's role (hasOwner) is a sub-role of the trigger's
        // (hasContact) — saturation should fire across the hierarchy.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pet))\n\
    Declaration(Class(:Person))\n\
    Declaration(Class(:Reachable))\n\
    Declaration(ObjectProperty(:hasOwner))\n\
    Declaration(ObjectProperty(:hasContact))\n\
    SubObjectPropertyOf(:hasOwner :hasContact)\n\
    SubClassOf(:Pet ObjectSomeValuesFrom(:hasOwner :Person))\n\
    SubClassOf(ObjectSomeValuesFrom(:hasContact :Person) :Reachable)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Pet"), class(&internal, "Reachable")));
    }

    #[test]
    fn role_chain_propagates_through_two_existentials() {
        // SubObjectPropertyOf(ObjectPropertyChain(hasParent, hasBrother), hasUncle).
        // Niece ⊑ ∃hasParent.Parent.
        // Parent ⊑ ∃hasBrother.Man.
        // ∃hasUncle.Man ⊑ HasUncle.
        // ⇒ Niece ⊑ HasUncle.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Niece))\n\
    Declaration(Class(:Parent))\n\
    Declaration(Class(:Man))\n\
    Declaration(Class(:HasUncle))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(ObjectProperty(:hasBrother))\n\
    Declaration(ObjectProperty(:hasUncle))\n\
    SubObjectPropertyOf(ObjectPropertyChain(:hasParent :hasBrother) :hasUncle)\n\
    SubClassOf(:Niece ObjectSomeValuesFrom(:hasParent :Parent))\n\
    SubClassOf(:Parent ObjectSomeValuesFrom(:hasBrother :Man))\n\
    SubClassOf(ObjectSomeValuesFrom(:hasUncle :Man) :HasUncle)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Niece"), class(&internal, "HasUncle")));
    }

    #[test]
    fn transitive_role_chains_two_existentials() {
        // TransitiveObjectProperty(partOf) ≡ partOf ∘ partOf ⊑ partOf.
        // Finger ⊑ ∃partOf.Hand.
        // Hand ⊑ ∃partOf.Arm.
        // ∃partOf.Arm ⊑ HasArmRoot.
        // ⇒ Finger ⊑ HasArmRoot.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Finger))\n\
    Declaration(Class(:Hand))\n\
    Declaration(Class(:Arm))\n\
    Declaration(Class(:HasArmRoot))\n\
    Declaration(ObjectProperty(:partOf))\n\
    TransitiveObjectProperty(:partOf)\n\
    SubClassOf(:Finger ObjectSomeValuesFrom(:partOf :Hand))\n\
    SubClassOf(:Hand ObjectSomeValuesFrom(:partOf :Arm))\n\
    SubClassOf(ObjectSomeValuesFrom(:partOf :Arm) :HasArmRoot)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Finger"), class(&internal, "HasArmRoot")));
    }

    #[test]
    fn transitive_role_chains_three_hops() {
        // TransitiveObjectProperty(partOf); Finger ⊑ ∃partOf.Hand,
        // Hand ⊑ ∃partOf.Arm, Arm ⊑ ∃partOf.Body. With derived
        // existentials, the closure should reach Finger ⊑ ∃partOf.Body
        // (3 hops). The trigger ∃partOf.Body ⊑ BodyPart then fires
        // on Finger, Hand, and Arm.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Finger))\n\
    Declaration(Class(:Hand))\n\
    Declaration(Class(:Arm))\n\
    Declaration(Class(:Body))\n\
    Declaration(Class(:BodyPart))\n\
    Declaration(ObjectProperty(:partOf))\n\
    TransitiveObjectProperty(:partOf)\n\
    SubClassOf(:Finger ObjectSomeValuesFrom(:partOf :Hand))\n\
    SubClassOf(:Hand ObjectSomeValuesFrom(:partOf :Arm))\n\
    SubClassOf(:Arm ObjectSomeValuesFrom(:partOf :Body))\n\
    SubClassOf(ObjectSomeValuesFrom(:partOf :Body) :BodyPart)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Arm"), class(&internal, "BodyPart")));
        assert!(subs.contains(class(&internal, "Hand"), class(&internal, "BodyPart")));
        assert!(subs.contains(class(&internal, "Finger"), class(&internal, "BodyPart")));
    }

    #[test]
    fn property_domain_propagates_to_subjects() {
        // ObjectPropertyDomain(hasOwner, Person); Pet ⊑ ∃hasOwner.Dog
        // ⇒ Pet ⊑ Person (anything with a hasOwner-edge is a Person).
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pet))\n\
    Declaration(Class(:Dog))\n\
    Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasOwner))\n\
    ObjectPropertyDomain(:hasOwner :Person)\n\
    SubClassOf(:Pet ObjectSomeValuesFrom(:hasOwner :Dog))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Pet"), class(&internal, "Person")));
    }

    #[test]
    fn property_range_does_not_force_target_type_subsumption() {
        // ObjectPropertyRange(hasOwner, Person); Pet ⊑ ∃hasOwner.Dog
        // does **not** entail Dog ⊑ Person — the range applies to
        // *instances* that happen to be R-successors, not to the type
        // used as the existential's target. A `Dog` that's nobody's
        // pet escapes the range obligation. Konclude agrees: classify
        // this ontology and you get `Dog ⊑ Thing`, `Person ⊑ Thing`,
        // no `Dog ⊑ Person`. The previous test asserted the opposite
        // and was the latent encoding of the 38 SIO FPs traced
        // 2026-05-28; the unsound derivation was removed from
        // `process_fact`.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pet))\n\
    Declaration(Class(:Dog))\n\
    Declaration(Class(:Person))\n\
    Declaration(ObjectProperty(:hasOwner))\n\
    ObjectPropertyRange(:hasOwner :Person)\n\
    SubClassOf(:Pet ObjectSomeValuesFrom(:hasOwner :Dog))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(!subs.contains(class(&internal, "Dog"), class(&internal, "Person")));
    }

    #[test]
    fn property_range_constrains_synthetic_witness_via_tseitin() {
        // Sound counterpart of the unsound `Dog ⊑ Person` derivation:
        // ObjectPropertyRange(hasOwner, Person) + Pet ⊑ ∃hasOwner.Dog
        // means the hasOwner-witness of a Pet is in Dog ⊓ Person —
        // even though Dog itself isn't subsumed by Person. The Tseitin
        // encoding lowers the existential body to a synthetic F with
        // F ⊑ Dog and F ⊑ Person, so the trigger
        // `∃hasOwner.Person ⊑ HasHumanOwner` fires on Pet via F.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pet))\n\
    Declaration(Class(:Dog))\n\
    Declaration(Class(:Person))\n\
    Declaration(Class(:HasHumanOwner))\n\
    Declaration(ObjectProperty(:hasOwner))\n\
    ObjectPropertyRange(:hasOwner :Person)\n\
    SubClassOf(:Pet ObjectSomeValuesFrom(:hasOwner :Dog))\n\
    SubClassOf(ObjectSomeValuesFrom(:hasOwner :Person) :HasHumanOwner)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Pet"), class(&internal, "HasHumanOwner")));
        // The unsound class-level Dog ⊑ Person must still NOT hold.
        assert!(!subs.contains(class(&internal, "Dog"), class(&internal, "Person")));
    }

    #[test]
    fn property_range_via_super_role_constrains_witness() {
        // Sub-role inherits its super-role's range: SubProperty(r, s),
        // Range(s, C). A hasOwner-witness (via r) is also an s-witness,
        // so it must be in C. The Tseitin fold should look up the
        // super-role's range when lowering the r-existential.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:Has))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    SubObjectPropertyOf(:r :s)\n\
    ObjectPropertyRange(:s :C)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(ObjectSomeValuesFrom(:r :C) :Has)\n\
)\n"
        ));
        let subs = saturate(&internal);
        // The r-witness for A is in B ⊓ C (via Range(s)); the trigger
        // `∃r.C ⊑ Has` fires.
        assert!(subs.contains(class(&internal, "A"), class(&internal, "Has")));
    }

    #[test]
    fn lhs_conjunction_with_existential_operand_fires() {
        // EL+ pattern from SIO: hypernym/synonym are both defined as a
        // conjunction of an atomic class plus an existential. With sub-
        // role relations linking the existentials' roles, one is ⊑ the
        // other. The previous EL lowering dropped any LHS conjunction
        // containing an existential operand and missed this entirely.
        //
        // - Synonym ≡ Word ⊓ ∃refersTo.Concept
        // - Hypernym ≡ Word ⊓ ∃refersToBroader.Concept
        // - refersToBroader ⊑ refersTo
        // Then Hypernym ⊑ Synonym (a hypernym's referent witnesses
        // satisfy the synonym's existential via the super-role).
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Synonym))\n\
    Declaration(Class(:Hypernym))\n\
    Declaration(Class(:Word))\n\
    Declaration(Class(:Concept))\n\
    Declaration(ObjectProperty(:refersTo))\n\
    Declaration(ObjectProperty(:refersToBroader))\n\
    SubObjectPropertyOf(:refersToBroader :refersTo)\n\
    EquivalentClasses(:Synonym ObjectIntersectionOf(:Word ObjectSomeValuesFrom(:refersTo :Concept)))\n\
    EquivalentClasses(:Hypernym ObjectIntersectionOf(:Word ObjectSomeValuesFrom(:refersToBroader :Concept)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "Hypernym"), class(&internal, "Synonym")),
            "Hypernym ⊑ Synonym should hold via LHS-conjunctive-existential lowering"
        );
    }

    #[test]
    fn lhs_conjunction_existential_marker_is_shared_across_conjunctions() {
        // Two distinct conjunctions reference the same `∃r.B` shape.
        // The Tseitin existential-marker cache should reuse one marker
        // F so the trigger `∃r.B ⊑ F` fires once and both conjunctive
        // triggers fire when an A picks up F as a subsumer.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:C1))\n\
    Declaration(Class(:C2))\n\
    Declaration(Class(:A1))\n\
    Declaration(Class(:A2))\n\
    Declaration(Class(:Target))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(ObjectIntersectionOf(:A1 ObjectSomeValuesFrom(:r :B)) :C1)\n\
    SubClassOf(ObjectIntersectionOf(:A2 ObjectSomeValuesFrom(:r :B)) :C2)\n\
    SubClassOf(:Target :A1)\n\
    SubClassOf(:Target :A2)\n\
    SubClassOf(:Target ObjectSomeValuesFrom(:r :B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "Target"), class(&internal, "C1")));
        assert!(subs.contains(class(&internal, "Target"), class(&internal, "C2")));
    }

    #[test]
    fn lhs_conjunction_with_unsupported_operand_is_dropped() {
        // If the LHS conjunction contains an operand neither atomic
        // nor a named-role existential (here: a top-level disjunction),
        // the whole trigger must be dropped — partial lowering would
        // fire when only the lowerable operands match. The hypertableau
        // path still handles the dropped axiom.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(Class(:Sink))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(ObjectIntersectionOf(:A ObjectUnionOf(:B :C) ObjectSomeValuesFrom(:r :D)) :Sink)\n\
    SubClassOf(:A :A)\n\
)\n"
        ));
        let subs = saturate(&internal);
        // Sanity: ordinary subsumption still works after the drop.
        assert!(!subs.contains(class(&internal, "A"), class(&internal, "Sink")));
    }

    #[test]
    fn min_cardinality_on_rhs_lowers_to_existential() {
        // The SIO_010008 ⊑ biopolymer pattern (smaller form): a class
        // with `≥n R.C` on the RHS should be treated as having
        // `∃R.C` for EL closure purposes. Sound under-approximation:
        // `≥n R.C` implies `∃R.C` for n ≥ 1, and the EL pass then
        // fires `∃R.C ⊑ Head` triggers correctly.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:Head))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectMinCardinality(2 :r :B))\n\
    SubClassOf(ObjectSomeValuesFrom(:r :B) :Head)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "A"), class(&internal, "Head")),
            "≥2 R.B on RHS should fire ∃R.B trigger"
        );
    }

    #[test]
    fn existential_with_union_body_on_trigger_lhs_fires_per_operand() {
        // `∃R.Or(B, C) ⊑ Head` should fire when X has ∃R.B OR ∃R.C —
        // sound because ∃R.B ⊑ ∃R.(B ⊔ C). The trigger lowering emits
        // one ExistentialTrigger per Or operand, all sharing the head.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X1))\n\
    Declaration(Class(:X2))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:Head))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(ObjectSomeValuesFrom(:r ObjectUnionOf(:B :C)) :Head)\n\
    SubClassOf(:X1 ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(:X2 ObjectSomeValuesFrom(:r :C))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "X1"), class(&internal, "Head")));
        assert!(subs.contains(class(&internal, "X2"), class(&internal, "Head")));
    }

    #[test]
    fn lhs_conjunction_with_union_existential_body_fires() {
        // The SIO biopolymer pattern: `∃R.Or(...) ⊓ A ⊑ Target`. The
        // Tseitin marker covers all operands; the conjunctive trigger
        // fires when any operand's existential plus the atomic A both
        // hold on a class.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Target))\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:X))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r ObjectUnionOf(:B :C))) :Target)\n\
    SubClassOf(:X :A)\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r :B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "Target")),
            "X has A and ∃r.B (a Union-operand), so X ⊑ Target via the LHS-conjunctive-Or-body rule"
        );
    }

    #[test]
    fn min_cardinality_with_super_role_chains_through_union() {
        // Combined exercise of all new features: SIO_010008-style
        // pattern. SubClassOf(A, ≥2 r.C); SubObjectPropertyOf(r, s);
        // SubClassOf(∃s.Or(C, D), Head). Need: ≥n → ∃, super-role
        // propagation, Or-on-trigger-LHS-body.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(Class(:Head))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    SubObjectPropertyOf(:r :s)\n\
    SubClassOf(:A ObjectMinCardinality(2 :r :C))\n\
    SubClassOf(ObjectSomeValuesFrom(:s ObjectUnionOf(:C :D)) :Head)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "A"), class(&internal, "Head")),
            "A ⊑ Head via ≥2r.C → ∃r.C → ∃s.C (super-role) → ∃s.Or(C,D) → Head"
        );
    }

    #[test]
    fn nested_existential_in_outer_body_lowers_via_marker() {
        // SIO SIO_010038 / SIO_010410 shape: outer existential's body
        // is `B ⊓ ∃R'.C`. With nested-existential lowering, the inner
        // `∃R'.C` becomes a marker `M` (via `∃R'.C ⊑ M`), the outer
        // body becomes Tseitin(`B ⊓ M`), and CR5 propagation can fire
        // triggers on the synthetic.
        //
        // Setup: A ⊑ ∃r.(B ⊓ ∃s.C); B ⊑ Q; ∃r.Q ⊑ Head.
        // The outer body's Tseitin F has Q as subsumer (via F ⊑ B ⊑ Q),
        // and the trigger ∃r.Q ⊑ Head fires on A.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:Q))\n\
    Declaration(Class(:Head))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectSomeValuesFrom(:s :C))))\n\
    SubClassOf(:B :Q)\n\
    SubClassOf(ObjectSomeValuesFrom(:r :Q) :Head)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "A"), class(&internal, "Head")),
            "A ⊑ Head via nested-existential body lowering"
        );
    }

    #[test]
    fn existential_with_unsat_body_propagates_to_source() {
        // DisjointClasses(A, B); Y ⊑ A; Y ⊑ B (Y is unsat);
        // Test ≡ ∃r.(A ⊓ B ⊓ Y).
        // The Tseitin synthetic for the body has A and B as
        // subsumers and is thus unsat. The existential fact
        // (Test, r, synth) then propagates unsat back to Test.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Test))\n\
    Declaration(Class(:Y))\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    DisjointClasses(:A :B)\n\
    SubClassOf(:Y :A)\n\
    SubClassOf(:Y :B)\n\
    EquivalentClasses(:Test ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B :Y)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.is_unsatisfiable(class(&internal, "Y")),
            "Y ⊑ A ⊓ B must be unsat"
        );
        assert!(
            subs.is_unsatisfiable(class(&internal, "Test")),
            "Test ≡ ∃r.<unsat> must itself be unsat"
        );
    }

    #[test]
    fn equivalent_classes_with_compound_existential_decomposes() {
        // Test ≡ ∃r.B; X ⊑ ∃r.B  ⇒  X ⊑ Test should hold via the
        // existential trigger introduced by the equivalence's
        // backward direction (∃r.B ⊑ Test).
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Test))\n\
    Declaration(Class(:X))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    EquivalentClasses(:Test ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r :B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "X"), class(&internal, "Test")));
    }

    #[test]
    fn disjoint_classes_makes_intersection_unsat() {
        // DisjointClasses(A, B); X ⊑ A; X ⊑ B ⇒ X is unsat.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:X))\n\
    DisjointClasses(:A :B)\n\
    SubClassOf(:X :A)\n\
    SubClassOf(:X :B)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.is_unsatisfiable(class(&internal, "X")));
        assert!(!subs.is_unsatisfiable(class(&internal, "A")));
        assert!(!subs.is_unsatisfiable(class(&internal, "B")));
    }

    #[test]
    fn subclass_of_complement_conjunct_makes_class_unsat() {
        // `A ⊑ B ⊓ ¬B` ⇒ A ⊑ ⊥. The `¬B` conjunct is `A ⊑ ¬B`, i.e.
        // disjoint(A, B); with the told `A ⊑ B` the disjointness→unsat
        // rule fires. Previously the saturator dropped the `¬B` (it only
        // derived disjoint pairs from explicit DisjointClasses), so it
        // missed this — the Horn fast-path unsat gap.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A ObjectIntersectionOf(:B ObjectComplementOf(:B)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.is_unsatisfiable(class(&internal, "A")));
        assert!(!subs.is_unsatisfiable(class(&internal, "B")));
    }

    #[test]
    fn subclass_of_complement_disjointness_is_directional_and_sound() {
        // `A ⊑ ¬B` registers disjoint(A, B) but does NOT by itself make
        // A or B unsat (A simply can't also be B). Guards against an
        // over-eager fix that flags satisfiable classes.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A ObjectComplementOf(:B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(!subs.is_unsatisfiable(class(&internal, "A")));
        assert!(!subs.is_unsatisfiable(class(&internal, "B")));
    }

    #[test]
    fn tseitin_introduces_synthetic_for_compound_existential_body() {
        // X ⊑ ∃r.(B ⊓ C); ∃r.B_and_C_synth ⊑ W shouldn't be needed
        // — the trigger we have is over the *atomic* subsumers of
        // the synthetic, so any class with both B and C as
        // subsumers picks up the synthetic, and the trigger fires
        // from there.
        //
        // The reverse path: X has the existential fact (X, r, S)
        // where S is the synthetic. We trigger on
        // ∃r.B ⊑ W (note: trigger body is B, not the synthetic).
        // Because S ⊑ B (Tseitin emits this), B ∈ subsumers(S), so
        // the existing CR5 fires the trigger on X.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:W))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B :C)))\n\
    SubClassOf(ObjectSomeValuesFrom(:r :B) :W)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "X"), class(&internal, "W")));
    }

    #[test]
    fn tseitin_trigger_side_compound_body_classifies() {
        // Symmetric: ∃r.(B ⊓ C) ⊑ W (compound body on the trigger
        // side). X has B and C as subsumers and an r-edge to
        // anything in B ⊓ C. With Tseitin the trigger body becomes
        // the synthetic S; we still need an existential fact whose
        // target has S in its subsumers.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X))\n\
    Declaration(Class(:Y))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:W))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:Y :B)\n\
    SubClassOf(:Y :C)\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r :Y))\n\
    SubClassOf(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B :C)) :W)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "X"), class(&internal, "W")));
    }

    #[test]
    fn nominal_transitive_abox_fold_classifies() {
        // Wine region pattern: AlsatianWine ≡ Wine ⊓ ∃locatedIn.{Alsace};
        // FrenchWine ≡ Wine ⊓ ∃locatedIn.{French}; locatedIn transitive;
        // ABox Alsace locatedIn French. By transitivity AlsatianWine's
        // locatedIn-witness reaches French ⟹ AlsatianWine ⊑ FrenchWine.
        // Exercises the nominal NomKey fold (B) + transitive-ABox
        // propagation (A). EL alone drops nominal-filler existentials.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Wine))\n\
    Declaration(Class(:AlsatianWine))\n\
    Declaration(Class(:FrenchWine))\n\
    Declaration(NamedIndividual(:Alsace))\n\
    Declaration(NamedIndividual(:French))\n\
    Declaration(ObjectProperty(:locatedIn))\n\
    TransitiveObjectProperty(:locatedIn)\n\
    ObjectPropertyAssertion(:locatedIn :Alsace :French)\n\
    EquivalentClasses(:AlsatianWine ObjectIntersectionOf(:Wine ObjectHasValue(:locatedIn :Alsace)))\n\
    EquivalentClasses(:FrenchWine ObjectIntersectionOf(:Wine ObjectHasValue(:locatedIn :French)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(
                class(&internal, "AlsatianWine"),
                class(&internal, "FrenchWine")
            ),
            "nominal transitive-ABox fold failed: AlsatianWine ⊑ FrenchWine"
        );
        // Soundness: the reverse must NOT hold (French does not locate in Alsace).
        assert!(
            !subs.contains(
                class(&internal, "FrenchWine"),
                class(&internal, "AlsatianWine")
            ),
            "unsound: FrenchWine ⊑ AlsatianWine should not hold"
        );
    }

    #[test]
    fn transitive_abox_without_tbox_nominals_allocates_no_nomkeys() {
        // A transitive role with ABox edges but NO TBox nominal (`∃R.{a}` /
        // ObjectHasValue). `build_abox_nominal_reach`'s output
        // (`abox_nominal_reach`) is only ever consulted when a processed fact
        // targets a NomKey, which requires a TBox nominal — so with none, the
        // ABox NomKeys are provably inert and must not be allocated. Regression
        // guard for the ore_ont_3914 memory blow-up: 570K inert ABox NomKeys
        // were sizing the O(num_total_classes²) subsumer matrix into tens of GB.
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:x))\n\
    Declaration(NamedIndividual(:y))\n\
    Declaration(NamedIndividual(:z))\n\
    Declaration(ObjectProperty(:r))\n\
    TransitiveObjectProperty(:r)\n\
    ObjectPropertyAssertion(:r :x :y)\n\
    ObjectPropertyAssertion(:r :y :z)\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        let (subs, _facts, nom) = saturate_with_exists_facts(&internal);
        // TBox subsumption is still computed correctly.
        assert!(subs.contains(class(&internal, "A"), class(&internal, "B")));
        // No NomKeys allocated: the transitive ABox is inert for the class
        // hierarchy because no TBox construct consumes a nominal.
        assert!(
            nom.is_empty(),
            "expected no ABox NomKeys without a TBox nominal, got {}",
            nom.len()
        );
    }

    /// Cluster-C canary (wine residual-29, grape-varietal pattern): a defined
    /// class with a `≤n R` cardinality conjunct.
    /// `Gamay ≡ Wine ⊓ ∃madeFromGrape.{GamayGrape} ⊓ ≤1 madeFromGrape`;
    /// `Beaujolais` has all three told ⟹ `Beaujolais ⊑ Gamay`. Requires the
    /// `MaxKey` synthetic-subsumer lever (lower the `≤n` conjunct into a trackable
    /// marker on both the defined-class trigger and the told `≤n` seed) — EL
    /// drops the `≤n` conjunct today, so the whole `Gamay` trigger is dropped.
    /// The `MultiGrape` negative pins soundness: `∃grape` WITHOUT `≤1` must NOT
    /// classify under `Gamay` (else the lever degenerates to "drop the ≤n").
    /// See `docs/classify-recovery-scope-2026-06-07.md` §3.
    #[test]
    fn max_cardinality_nominal_varietal_classifies() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Wine))\n\
    Declaration(Class(:Gamay))\n\
    Declaration(Class(:Beaujolais))\n\
    Declaration(Class(:MultiGrape))\n\
    Declaration(NamedIndividual(:GamayGrape))\n\
    Declaration(ObjectProperty(:madeFromGrape))\n\
    EquivalentClasses(:Gamay ObjectIntersectionOf(:Wine ObjectHasValue(:madeFromGrape :GamayGrape) ObjectMaxCardinality(1 :madeFromGrape)))\n\
    SubClassOf(:Beaujolais :Wine)\n\
    SubClassOf(:Beaujolais ObjectHasValue(:madeFromGrape :GamayGrape))\n\
    SubClassOf(:Beaujolais ObjectMaxCardinality(1 :madeFromGrape))\n\
    SubClassOf(:MultiGrape :Wine)\n\
    SubClassOf(:MultiGrape ObjectHasValue(:madeFromGrape :GamayGrape))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "Beaujolais"), class(&internal, "Gamay")),
            "MaxKey lever: Beaujolais ⊑ Gamay (Wine ⊓ ∃madeFromGrape.{{g}} ⊓ ≤1)"
        );
        assert!(
            !subs.contains(class(&internal, "MultiGrape"), class(&internal, "Gamay")),
            "unsound: MultiGrape (∃grape, no ≤1) must NOT be ⊑ Gamay"
        );
    }

    /// SP-B1 differentiator: forced-disjunct via a DERIVED (not told) subsumer.
    /// `X ⊑ A1`, `X ⊑ A2`, `A1 ⊓ A2 ⊑ G` ⟹ the saturator derives `X ⊑ G` via the
    /// conjunctive trigger (NOT a told subsumption — the LHS is an intersection);
    /// `X ⊑ A⊔B`, `Disjoint(G,A)` ⟹ B1 forces `X ⊑ B`. SP-A's told-only pass cannot
    /// (G ∉ told-subsumers(X)) — this is exactly what the derived-closure rule adds.
    #[test]
    fn b1_forced_disjunct_via_derived_subsumer() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A1)) Declaration(Class(:A2))\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:G))\n\
    SubClassOf(:X :A1)\n\
    SubClassOf(:X :A2)\n\
    SubClassOf(ObjectIntersectionOf(:A1 :A2) :G)\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
    DisjointClasses(:G :A)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "G")),
            "precondition: X ⊑ G must be DERIVED via the A1⊓A2 conjunctive trigger"
        );
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "B")),
            "B1: forced-disjunct via derived subsumer G ⟹ X ⊑ B"
        );
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "A")),
            "must NOT force the excluded disjunct A"
        );
    }

    /// SP-B1: forced-disjunct via a told subsumer. `X⊑G`, `X⊑A⊔B`, `Disjoint(G,A)`
    /// ⟹ `X⊑B`.
    #[test]
    fn b1_forced_disjunct_via_told_subsumer() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:G))\n\
    SubClassOf(:X :G)\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
    DisjointClasses(:G :A)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "B")),
            "X ⊑ B"
        );
    }

    /// SP-B1: all disjuncts excluded ⟹ class unsat. `X⊑G`, `X⊑A⊔B`,
    /// `Disjoint(G,A)`, `Disjoint(G,B)` ⟹ X unsatisfiable.
    #[test]
    fn b1_forced_to_bot() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:G))\n\
    SubClassOf(:X :G)\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
    DisjointClasses(:G :A)\n\
    DisjointClasses(:G :B)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.is_unsatisfiable(class(&internal, "X")),
            "X ⊑ ⊥ (all disjuncts excluded)"
        );
    }

    /// SP-B1: inherited disjunction. `X⊑C`, `C⊑A⊔B`, `X⊑G`, `Disjoint(G,A)` ⟹
    /// `X⊑B` (X inherits C's disjunction, forced by X's own subsumer G).
    #[test]
    fn b1_inherited_disjunction() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:C)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:G))\n\
    SubClassOf(:X :C)\n\
    SubClassOf(:C ObjectUnionOf(:A :B))\n\
    SubClassOf(:X :G)\n\
    DisjointClasses(:G :A)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "B")),
            "inherited: X ⊑ B"
        );
    }

    /// SP-B1 negative control: an undetermined disjunction forces nothing.
    /// `X⊑A⊔B` with no disjointness ⟹ no `X⊑A`/`X⊑B`, X satisfiable.
    #[test]
    fn b1_undetermined_forces_nothing() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B))\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "A")),
            "no spurious X ⊑ A"
        );
        assert!(
            !subs.contains(class(&internal, "X"), class(&internal, "B")),
            "no spurious X ⊑ B"
        );
        assert!(
            !subs.is_unsatisfiable(class(&internal, "X")),
            "X must stay satisfiable"
        );
    }

    /// SP-B1 negative control: nominal `⊔` is NOT ingested (atomic-only scope).
    /// `X ⊑ {a}⊔{b}` ⟹ B1 registers nothing; X stays satisfiable, no spurious force.
    #[test]
    fn b1_nominal_disjunction_not_touched() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X))\n\
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
    SubClassOf(:X ObjectOneOf(:a :b))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.is_unsatisfiable(class(&internal, "X")),
            "nominal ⊔ untouched: X satisfiable"
        );
    }

    /// SP-B2a differentiator: forced-disjunct via a DEEP (non-disjoint-pair)
    /// incompatibility. `X⊑A⊔B`, `A⊑∃r.P`, `X⊑∃r.Q`, functional `r`, `Disjoint(P,Q)`
    /// ⟹ `X⊓A` is unsat via functional-merge (the single `r`-successor is `P⊓Q⊑⊥`),
    /// so the `Sₐ=X⊓A` synthetic becomes unsat ⟹ force `X⊑B`. B1 cannot force this
    /// (no subsumer of X is disjoint with A) — exactly what B2a's synthetic test adds.
    #[test]
    fn b2_forced_disjunct_via_deep_incompatibility() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B))\n\
    Declaration(Class(:P)) Declaration(Class(:Q))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :P))\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r :Q))\n\
    FunctionalObjectProperty(:r)\n\
    DisjointClasses(:P :Q)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "X"), class(&internal, "B")),
            "B2a: X⊓A unsat via functional-merge ⟹ force X ⊑ B"
        );
        assert!(
            !subs.is_unsatisfiable(class(&internal, "X")),
            "X itself stays satisfiable (only A is excluded)"
        );
    }

    /// `body` with `:A` to `:F`, and what holds of these, both orders of the axioms.
    fn both_orders(body: &[&str], check: impl Fn(&dyn Fn(&str, &str) -> bool)) {
        let reversed: Vec<&str> = body.iter().rev().copied().collect();
        for body in [body, &reversed] {
            let mut src = format!("{HEADER}Ontology(<http://rustdl.test/test>\n");
            for c in ["A", "B", "C", "D", "E", "F", "X", "Y"] {
                src.extend(["Declaration(Class(:", c, "))\n"]);
            }
            let internal = parse_internal(&format!("{src}{}\n)\n", body.join("\n")));
            let subs = saturate(&internal);
            check(&|a, b| match b {
                "" => subs.is_unsatisfiable(class(&internal, a)),
                _ => subs.contains(class(&internal, a), class(&internal, b)),
            });
        }
    }

    /// `A ⊓ B` is empty, but not by two classes told disjoint, so only its helper class says so.
    const CLASH: [&str; 3] = [
        "SubClassOf(:A :X)",
        "SubClassOf(:B :Y)",
        "SubClassOf(ObjectIntersectionOf(:X :Y) owl:Nothing)",
    ];

    /// Unions of two classes share the helper class `A ⊓ B`. Told of only one of them, one of the
    /// two rows is missing, whichever that is.
    #[test]
    fn b2_unions_of_two_classes_share_a_helper() {
        let unions = [
            "SubClassOf(:A ObjectUnionOf(:B :C))",
            "SubClassOf(:B ObjectUnionOf(:A :D))",
        ];
        both_orders(&[&CLASH[..], &unions].concat(), |has| {
            assert!(has("A", "C") && has("B", "D"));
            assert!(!has("A", "D") && !has("B", "C") && !has("A", "B") && !has("B", "A"));
            assert!(!has("A", "") && !has("B", ""));
        });
    }

    #[test]
    fn b2_unions_of_one_class_share_a_helper() {
        let unions = [
            "SubClassOf(:A ObjectUnionOf(:B :C))",
            "SubClassOf(:A ObjectUnionOf(:B :D))",
            "SubClassOf(:A ObjectUnionOf(:B :E :F))",
        ];
        both_orders(&[&CLASH[..], &unions].concat(), |has| {
            assert!(has("A", "C") && has("A", "D"));
            assert!(!has("A", "E") && !has("A", "F") && !has("A", "B") && !has("A", ""));
        });
    }

    /// The union of `A` is decided by `D` before `A ⊓ B` is empty. The one of `B` still has to be.
    #[test]
    fn b2_a_decided_union_does_not_hide_the_next() {
        let body = [
            "SubClassOf(:A ObjectUnionOf(:B :D))",
            "SubClassOf(:B ObjectUnionOf(:A :C))",
            "SubClassOf(:A :X)",
            "SubClassOf(:D :Y)",
            "SubClassOf(ObjectIntersectionOf(:X :Y) owl:Nothing)",
            "SubClassOf(:B ObjectIntersectionOf(:E :F))",
            "SubClassOf(ObjectIntersectionOf(:E :F) :Z)",
            "SubClassOf(ObjectIntersectionOf(:X :Z) owl:Nothing)",
        ];
        both_orders(&body, |has| {
            assert!(has("A", "") && has("B", "C") && !has("B", "") && !has("D", ""));
        });
    }

    #[test]
    fn disjoint_union_is_read() {
        both_orders(
            &[
                "DisjointUnion(:A :B :C :D)",
                "SubClassOf(:E :A)",
                "DisjointClasses(:E :B)",
                "DisjointClasses(:E :C)",
                "SubClassOf(:F :B)",
                "SubClassOf(:F :C)",
            ],
            |has| {
                assert!(has("B", "A") && has("C", "A") && has("D", "A"));
                assert!(has("E", "D") && has("F", "") && !has("E", ""));
                assert!(!has("A", "B") && !has("A", "D") && !has("B", "C") && !has("A", ""));
            },
        );
        // A member that is not a class: the rest holds, but `A` is not in the others alone.
        both_orders(
            &[
                "DisjointUnion(:A :B :C ObjectComplementOf(:X))",
                "SubClassOf(:E :A)",
                "DisjointClasses(:E :B)",
                "SubClassOf(:F :B)",
                "SubClassOf(:F :C)",
            ],
            |has| {
                assert!(has("B", "A") && has("C", "A") && has("F", ""));
                assert!(!has("E", "C") && !has("X", "A") && !has("A", "X"));
            },
        );
    }

    /// SP-B2a: both disjuncts deeply incompatible ⟹ class unsat. As above but also
    /// `B⊑∃r.P2`, `X⊑∃r.Q` functional, `Disjoint(P2,Q)` ⟹ X⊓A and X⊓B both unsat ⟹ X⊑⊥.
    #[test]
    fn b2_forced_to_bot_via_deep() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B))\n\
    Declaration(Class(:P)) Declaration(Class(:Q))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :P))\n\
    SubClassOf(:B ObjectSomeValuesFrom(:r :P))\n\
    SubClassOf(:X ObjectSomeValuesFrom(:r :Q))\n\
    FunctionalObjectProperty(:r)\n\
    DisjointClasses(:P :Q)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.is_unsatisfiable(class(&internal, "X")),
            "B2a: both X⊓A and X⊓B unsat ⟹ X ⊑ ⊥"
        );
    }

    #[test]
    fn forall_index_matches_ordered_scan_with_repeated_edges_and_multiple_roles() {
        let c = ClassId::new;
        let r = RoleId::new;
        let keys = HashMap::from([
            ((r(0), c(0)), c(10)),
            ((r(0), c(1)), c(11)),
            ((r(1), c(0)), c(12)),
            ((r(1), c(1)), c(13)),
            ((r(2), c(0)), c(14)), // no matching target on this role
            ((r(3), c(1)), c(15)),
        ]);
        let mut direct: Vec<_> = [(0, 1), (0, 0), (2, 1), (0, 1)]
            .into_iter()
            .map(|(sub, sup)| AtomicSubsumption {
                sub: c(sub),
                sup: c(sup),
            })
            .collect();
        let mut expected = Vec::new();
        for edge in &direct {
            for (&(role, filler), &source) in &keys {
                if edge.sub != edge.sup
                    && filler == edge.sub
                    && let Some(&target) = keys.get(&(role, edge.sup))
                {
                    expected.push((source, target));
                }
            }
        }
        assert_eq!(expected.len(), 4);
        let start = direct.len();
        add_forall_monotonicity_edges(&mut direct, &keys);
        assert!(direct[start..].iter().map(|e| (e.sub, e.sup)).eq(expected));
    }

    #[test]
    fn forall_index_does_not_feed_generated_edges_back_into_the_join() {
        let c = ClassId::new;
        let role = RoleId::new(0);
        let keys = HashMap::from([
            ((role, c(0)), c(2)),
            ((role, c(1)), c(3)),
            ((role, c(2)), c(4)),
            ((role, c(3)), c(5)),
        ]);
        let mut edges = vec![AtomicSubsumption {
            sub: c(0),
            sup: c(1),
        }];
        add_forall_monotonicity_edges(&mut edges, &keys);
        assert_eq!(edges.len(), 2);
        assert_eq!((edges[1].sub, edges[1].sup), (c(2), c(3)));
    }

    /// SP-B2b differentiator: the wine/food Course hierarchy via `ForallAtomicKey`.
    /// `FishCourse ≡ MealCourse ⊓ ∀hasFood.Fish`, `SeafoodCourse ≡ MealCourse ⊓
    /// ∀hasFood.Seafood`, `Fish ⊑ Seafood` ⟹ `FishCourse ⊑ SeafoodCourse` via
    /// ∀-monotonicity (the saturator misses this without B2b). Transitive
    /// `BlandFishCourse ⊑ FishCourse ⊑ SeafoodCourse` with `BlandFish ⊑ Fish`.
    #[test]
    fn b2b_forall_course_hierarchy() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:MealCourse)) Declaration(Class(:FishCourse)) Declaration(Class(:SeafoodCourse)) Declaration(Class(:BlandFishCourse))\n\
    Declaration(Class(:Fish)) Declaration(Class(:Seafood)) Declaration(Class(:BlandFish))\n\
    Declaration(ObjectProperty(:hasFood))\n\
    SubClassOf(:Fish :Seafood)\n\
    SubClassOf(:BlandFish :Fish)\n\
    EquivalentClasses(:FishCourse ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:hasFood :Fish)))\n\
    EquivalentClasses(:SeafoodCourse ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:hasFood :Seafood)))\n\
    EquivalentClasses(:BlandFishCourse ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:hasFood :BlandFish)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(
                class(&internal, "FishCourse"),
                class(&internal, "SeafoodCourse")
            ),
            "B2b: FishCourse ⊑ SeafoodCourse via ∀hasFood monotonicity (Fish⊑Seafood)"
        );
        assert!(
            subs.contains(
                class(&internal, "BlandFishCourse"),
                class(&internal, "SeafoodCourse")
            ),
            "B2b transitive: BlandFishCourse ⊑ SeafoodCourse"
        );
    }

    /// SP-B2b negative controls: no spurious ∀-subsumption. Unrelated fillers ⟹
    /// no Course subsumption; different role ⟹ no subsumption.
    #[test]
    fn b2b_forall_no_spurious() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:MealCourse)) Declaration(Class(:CourseA)) Declaration(Class(:CourseB)) Declaration(Class(:CourseC))\n\
    Declaration(Class(:K)) Declaration(Class(:L))\n\
    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
    EquivalentClasses(:CourseA ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:r :K)))\n\
    EquivalentClasses(:CourseB ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:r :L)))\n\
    EquivalentClasses(:CourseC ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:s :K)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "CourseA"), class(&internal, "CourseB")),
            "unrelated K,L (no K⊑L) ⟹ CourseA ⋢ CourseB"
        );
        assert!(
            !subs.contains(class(&internal, "CourseA"), class(&internal, "CourseC")),
            "different role (r vs s) ⟹ CourseA ⋢ CourseC"
        );
    }

    /// SP-B2c: union class. `Fruit ≡ NonSweetFruit ⊔ SweetFruit`, both ⊑ `EdibleThing`
    /// ⟹ `Fruit ⊑ EdibleThing` (#1 common-subsumer) AND `NonSweetFruit ⊑ Fruit`,
    /// `SweetFruit ⊑ Fruit` (#2 disjunct⊑union, equivalence-only).
    #[test]
    fn b2c_union_class_fruit() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Fruit)) Declaration(Class(:NonSweetFruit)) Declaration(Class(:SweetFruit)) Declaration(Class(:EdibleThing))\n\
    EquivalentClasses(:Fruit ObjectUnionOf(:NonSweetFruit :SweetFruit))\n\
    SubClassOf(:NonSweetFruit :EdibleThing)\n\
    SubClassOf(:SweetFruit :EdibleThing)\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "Fruit"), class(&internal, "EdibleThing")),
            "#1: Fruit ⊑ EdibleThing"
        );
        assert!(
            subs.contains(class(&internal, "NonSweetFruit"), class(&internal, "Fruit")),
            "#2: NonSweetFruit ⊑ Fruit"
        );
        assert!(
            subs.contains(class(&internal, "SweetFruit"), class(&internal, "Fruit")),
            "#2: SweetFruit ⊑ Fruit"
        );
    }

    /// SP-B2c × B2b combine: `NonSweetFruit ⊑ Fruit` (#2) + `ForallAtomicKey`
    /// monotonicity ⟹ `NonSweetFruitCourse ⊑ FruitCourse`.
    #[test]
    fn b2c_union_course_combine() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Fruit)) Declaration(Class(:NonSweetFruit)) Declaration(Class(:SweetFruit))\n\
    Declaration(Class(:MealCourse)) Declaration(Class(:FruitCourse)) Declaration(Class(:NonSweetFruitCourse))\n\
    Declaration(ObjectProperty(:hasFood))\n\
    EquivalentClasses(:Fruit ObjectUnionOf(:NonSweetFruit :SweetFruit))\n\
    EquivalentClasses(:FruitCourse ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:hasFood :Fruit)))\n\
    EquivalentClasses(:NonSweetFruitCourse ObjectIntersectionOf(:MealCourse ObjectAllValuesFrom(:hasFood :NonSweetFruit)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(
                class(&internal, "NonSweetFruitCourse"),
                class(&internal, "FruitCourse")
            ),
            "B2c×B2b: NonSweetFruitCourse ⊑ FruitCourse"
        );
    }

    /// SP-B2c negative control: #2 (disjunct⊑X) is EQUIVALENCE-ONLY. A plain
    /// `SubClassOf(X, A⊔B)` must NOT yield `A⊑X`/`B⊑X` (unsound: `X⊑A⊔B` ⊬ `A⊑X`).
    #[test]
    fn b2c_subclassof_or_no_disjunct_to_x() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B))\n\
    SubClassOf(:X ObjectUnionOf(:A :B))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            !subs.contains(class(&internal, "A"), class(&internal, "X")),
            "X⊑A⊔B must NOT give A⊑X"
        );
        assert!(
            !subs.contains(class(&internal, "B"), class(&internal, "X")),
            "X⊑A⊔B must NOT give B⊑X"
        );
    }

    /// Cluster-B canary, path (a) (wine residual-9, sugar pattern): a defined
    /// class with a `∀R.OneOf(S)` conjunct. `WhiteNonSweet ≡ White ⊓
    /// ∀hasSugar.{Dry,OffDry}`; a sub `C` that has `C ⊑ White` and inherits a
    /// TOLD `∀hasSugar.{Dry,OffDry}` (via a varietal superclass `CheninBlanc`)
    /// ⟹ `C ⊑ WhiteNonSweet`. Requires the `ForallKey` synthetic-subsumer lever
    /// (the `∀R.OneOf` analog of `MaxKey`: lower the conjunct into a trackable
    /// `(R, S)` marker on both the defined-class trigger and the told-`∀` seed).
    /// `RedSugar` negative pins soundness: a `∀hasSugar.{Dry,Sweet}` (Sweet ∉
    /// the target set) must NOT classify under `WhiteNonSweet`.
    #[test]
    fn forall_oneof_nominal_sugar_classifies() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:White))\n\
    Declaration(Class(:WhiteNonSweet))\n\
    Declaration(Class(:CheninBlanc))\n\
    Declaration(Class(:Tours))\n\
    Declaration(Class(:RedSugar))\n\
    Declaration(NamedIndividual(:Dry))\n\
    Declaration(NamedIndividual(:OffDry))\n\
    Declaration(NamedIndividual(:Sweet))\n\
    Declaration(ObjectProperty(:hasSugar))\n\
    EquivalentClasses(:WhiteNonSweet ObjectIntersectionOf(:White ObjectAllValuesFrom(:hasSugar ObjectOneOf(:Dry :OffDry))))\n\
    SubClassOf(:CheninBlanc ObjectAllValuesFrom(:hasSugar ObjectOneOf(:Dry :OffDry)))\n\
    SubClassOf(:Tours :CheninBlanc)\n\
    SubClassOf(:Tours :White)\n\
    SubClassOf(:RedSugar :White)\n\
    SubClassOf(:RedSugar ObjectAllValuesFrom(:hasSugar ObjectOneOf(:Dry :Sweet)))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(class(&internal, "Tours"), class(&internal, "WhiteNonSweet")),
            "ForallKey lever: Tours ⊑ WhiteNonSweet (White ⊓ inherited ∀hasSugar.{{Dry,OffDry}})"
        );
        assert!(
            !subs.contains(
                class(&internal, "RedSugar"),
                class(&internal, "WhiteNonSweet")
            ),
            "unsound: RedSugar (∀hasSugar.{{Dry,Sweet}}, Sweet∉target) must NOT be ⊑ WhiteNonSweet"
        );
    }

    /// Cluster-B canary, path (b): a FUNCTIONAL role + `∃R.{a}` with `a ∈ S` ⟹
    /// `∀R.OneOf(S)` (the unique R-filler is `a`). `hasSugar` functional,
    /// `DryThing ⊑ White` + `∃hasSugar.{Dry}` ⟹ `DryThing ⊑ WhiteNonSweet`.
    /// Two soundness negatives: `SweetThing` (`∃hasSugar.{Sweet}`, Sweet∉target)
    /// and `NonFunc` (`∃g.{Dry}` on a NON-functional role) must NOT classify —
    /// `∃` without both `a∈S` AND functionality does not give `∀`.
    #[test]
    fn forall_oneof_functional_existential_classifies() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:White))\n\
    Declaration(Class(:WhiteNonSweet))\n\
    Declaration(Class(:NfTarget))\n\
    Declaration(Class(:DryThing))\n\
    Declaration(Class(:SweetThing))\n\
    Declaration(Class(:NonFunc))\n\
    Declaration(Class(:Max1Thing))\n\
    Declaration(NamedIndividual(:Dry))\n\
    Declaration(NamedIndividual(:OffDry))\n\
    Declaration(NamedIndividual(:Sweet))\n\
    Declaration(ObjectProperty(:hasSugar))\n\
    Declaration(ObjectProperty(:g))\n\
    FunctionalObjectProperty(:hasSugar)\n\
    EquivalentClasses(:WhiteNonSweet ObjectIntersectionOf(:White ObjectAllValuesFrom(:hasSugar ObjectOneOf(:Dry :OffDry))))\n\
    EquivalentClasses(:NfTarget ObjectIntersectionOf(:White ObjectAllValuesFrom(:g ObjectOneOf(:Dry :OffDry))))\n\
    SubClassOf(:DryThing :White)\n\
    SubClassOf(:DryThing ObjectHasValue(:hasSugar :Dry))\n\
    SubClassOf(:SweetThing :White)\n\
    SubClassOf(:SweetThing ObjectHasValue(:hasSugar :Sweet))\n\
    SubClassOf(:NonFunc :White)\n\
    SubClassOf(:NonFunc ObjectHasValue(:g :Dry))\n\
    SubClassOf(:Max1Thing :White)\n\
    SubClassOf(:Max1Thing ObjectHasValue(:g :Dry))\n\
    SubClassOf(:Max1Thing ObjectMaxCardinality(1 :g))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(
            subs.contains(
                class(&internal, "DryThing"),
                class(&internal, "WhiteNonSweet")
            ),
            "ForallKey path (b): DryThing ⊑ WhiteNonSweet (functional hasSugar + ∃hasSugar.{{Dry}})"
        );
        // ≤1-driven path (b): a told `≤1 g` (per-class, g NOT globally functional)
        // + `∃g.{Dry}` ⟹ `∀g.OneOf(Dry,OffDry)` ⟹ ⊑ NfTarget. (Sancerre pattern.)
        assert!(
            subs.contains(class(&internal, "Max1Thing"), class(&internal, "NfTarget")),
            "ForallKey path (b) ≤1-driven: Max1Thing ⊑ NfTarget (≤1 g + ∃g.{{Dry}})"
        );
        assert!(
            !subs.contains(
                class(&internal, "SweetThing"),
                class(&internal, "WhiteNonSweet")
            ),
            "unsound: SweetThing (∃hasSugar.{{Sweet}}, Sweet∉target) must NOT be ⊑ WhiteNonSweet"
        );
        assert!(
            !subs.contains(class(&internal, "NonFunc"), class(&internal, "NfTarget")),
            "unsound: NonFunc (∃g.{{Dry}}, NO ≤1, g non-functional) must NOT be ⊑ NfTarget"
        );
    }

    #[test]
    fn out_of_fragment_axioms_dont_panic() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(:A ObjectUnionOf(:B :A))\n\
)\n"
        ));
        let subs = saturate(&internal);
        assert!(subs.contains(class(&internal, "A"), class(&internal, "A")));
    }

    /// Phase 2a canary: synthetic mimicking GALEN's
    /// <Region>Pathology / `PathologicalCondition` pattern. A functional
    /// super-role `r_func` has two sibling sub-properties `r_i` and `r_j`.
    /// Class `Subject` has existential edges via both sub-properties;
    /// class `Target` is the conjunctive consumer through `r_func`.
    ///
    /// The expected entailment `Subject ⊑ Target` requires the EL++
    /// functional-role witness-merge rule. ASSERTS THE FIX (Phase 2a rule active).
    /// Do not delete; this canary is the regression test for the rule.
    #[test]
    fn functional_role_merge_canary_recovers_entailment() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2a/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2a/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:Target))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_i :A))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    SubClassOf(ObjectSomeValuesFrom(:r_func ObjectIntersectionOf(:A :B)) :Target)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _prefixes): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("canary ontology parses");
        let internal = convert_ontology(&set_onto).expect("canary lowers to IR");
        let subsumers = crate::saturate(&internal);

        let subject = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a/Subject")
            .expect("Subject declared");
        let target = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a/Target")
            .expect("Target declared");

        assert!(
            subsumers.contains(subject, target),
            "Phase 2a regression: the functional-role witness-merge rule failed to derive \
             Subject ⊑ Target. The rule, the role-hierarchy index, or the runtime Tseitin \
             allocator likely regressed."
        );
    }

    /// Phase 2a — 3-sub-property fan-in: `r_i`, `r_j`, `r_k` all ⊑ functional
    /// `r_func`; Subject has ∃`r_i.A`, ∃`r_j.B`, ∃`r_k.C`; Target ≡ via
    /// ∃`r_func.(A` ⊓ B ⊓ C). The witness-merge rule must accumulate
    /// the growing conjunction across three fact arrivals.
    ///
    /// Previously ignored as a known limitation of T4's single-synthetic
    /// tracking. Fixed in T4.5 by the atom-set redesign: `merged_atom_sets`
    /// accumulates the flat set {A, B, C} incrementally; each arrival
    /// checks whether the set grew; termination is bounded by the atomic
    /// vocabulary size.
    #[test]
    fn functional_role_merge_3_sub_property_fan_in() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2a3/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2a3/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:Target))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    Declaration(ObjectProperty(:r_k))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    SubObjectPropertyOf(:r_k :r_func)
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_i :A))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_k :C))
    SubClassOf(ObjectSomeValuesFrom(:r_func ObjectIntersectionOf(:A :B :C)) :Target)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let subject = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a3/Subject")
            .expect("Subject declared");
        let target = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a3/Target")
            .expect("Target declared");
        assert!(
            subsumers.contains(subject, target),
            "Phase 2a 3-sub-property fan-in: the witness-merge rule failed \
             to accumulate {{A, B, C}} across three sub-property facts."
        );
    }

    /// Phase 2e — witness-merge with the existential body on a SUB-role
    /// (not the functional super-role). This is the notgalen IPBP shape:
    /// `Subject` has `∃r_i.A` and `∃r_j.B` (both `r_i,r_j ⊑` functional
    /// `r_func`); `Target ≡ ∃r_i.B`. By functionality of `r_func` the two
    /// witnesses coincide, so `r_i`'s witness is `A ⊓ B` and `Subject ⊑
    /// ∃r_i.B = Target`. The pre-Phase-2e back-prop skipped the
    /// merge-triggering sub-role, so the merged synthetic never reached
    /// `r_i` when `r_i`'s fact happened to be processed second — an
    /// order-dependent miss. Mirrors `Anonymous-349 ⊑
    /// IntrinsicallyPathologicalBodyProcess` (notgalen's 18 MISSED).
    #[test]
    fn functional_role_merge_body_on_sub_role() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2e/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2e/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:Target))
    Declaration(Class(:D))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    EquivalentClasses(:Subject ObjectIntersectionOf(:D ObjectSomeValuesFrom(:r_i :A)))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    EquivalentClasses(:Target ObjectIntersectionOf(ObjectSomeValuesFrom(:r_i :B) :D))
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let subject = internal
            .vocabulary
            .class_id("http://rustdl.test/p2e/Subject")
            .expect("Subject declared");
        let target = internal
            .vocabulary
            .class_id("http://rustdl.test/p2e/Target")
            .expect("Target declared");
        assert!(
            subsumers.contains(subject, target),
            "Phase 2e: witness-merge failed to propagate the merged synthetic \
             to the body's sub-role r_i (Subject ⊑ ∃r_i.B = Target)."
        );
    }

    /// Phase 2a — 4-sub-property fan-in. Approximates GALEN's denser
    /// functional roles (`StatusAttribute` has 5 sub-properties;
    /// `ProcessModifierAttribute` has 12). Confirms atom-set redesign
    /// scales beyond the 3-property case T4.5 was designed for.
    #[test]
    fn functional_role_merge_4_sub_property_fan_in() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2a4/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2a4/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:D))
    Declaration(Class(:Target))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    Declaration(ObjectProperty(:r_k))
    Declaration(ObjectProperty(:r_l))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    SubObjectPropertyOf(:r_k :r_func)
    SubObjectPropertyOf(:r_l :r_func)
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_i :A))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_k :C))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_l :D))
    SubClassOf(ObjectSomeValuesFrom(:r_func ObjectIntersectionOf(:A :B :C :D)) :Target)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let subject = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a4/Subject")
            .expect("Subject declared");
        let target = internal
            .vocabulary
            .class_id("http://rustdl.test/p2a4/Target")
            .expect("Target declared");
        assert!(
            subsumers.contains(subject, target),
            "Phase 2a 4-sub-property fan-in: atom-set design should scale to 4 sub-properties."
        );
    }

    /// Phase 2a — chained functional super-roles: `r_i`, `r_j` ⊑ `r_func` ⊑
    /// `r_super`, both `r_func` and `r_super` functional. When (sub, `r_j`, B)
    /// arrives, funcs = `functional_supers_of(r_j)` enumerates BOTH `r_func`
    /// AND `r_super` in a single rule pass; `merged_atom_sets` is updated
    /// for both keys (sub, `r_func`) and (sub, `r_super`), and synthetics are
    /// emitted at both levels. The runtime-emitted derived facts then
    /// short-circuit on re-entry because their atom sets already match
    /// `merged_atom_sets`. Tests that the precomputed `functional_supers_of`
    /// correctly includes BOTH ancestors.
    /// #692 `RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY` (default ON): the witness merge runs only
    /// on simple roles. `r` is transitive, so `Functional(r)` is outside OWL 2 DL and is
    /// not merged on (the merge ran for minutes on such inputs); the simple control `s`
    /// beside it still is.
    #[test]
    fn functional_merge_skips_a_non_simple_role() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<urn:t:>)
Ontology(<urn:t:o>
    Declaration(Class(:S)) Declaration(Class(:A)) Declaration(Class(:B))
    Declaration(Class(:T)) Declaration(Class(:S2)) Declaration(Class(:T2))
    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
    TransitiveObjectProperty(:r)
    FunctionalObjectProperty(:r)
    FunctionalObjectProperty(:s)
    SubClassOf(:S ObjectSomeValuesFrom(:r :A))
    SubClassOf(:S ObjectSomeValuesFrom(:r :B))
    SubClassOf(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B)) :T)
    SubClassOf(:S2 ObjectSomeValuesFrom(:s :A))
    SubClassOf(:S2 ObjectSomeValuesFrom(:s :B))
    SubClassOf(ObjectSomeValuesFrom(:s ObjectIntersectionOf(:A :B)) :T2)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let id = |n: &str| {
            internal
                .vocabulary
                .class_id(&format!("urn:t:{n}"))
                .expect("declared")
        };
        assert!(
            subsumers.contains(id("S2"), id("T2")),
            "the merge still runs on the simple role s"
        );
        assert!(
            !subsumers.contains(id("S"), id("T")),
            "no merge on the transitive (non-simple) role r"
        );
    }

    #[test]
    fn functional_role_merge_chained_functional_supers() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2ac/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2ac/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:Target))
    Declaration(ObjectProperty(:r_super))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    FunctionalObjectProperty(:r_super)
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_func :r_super)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_i :A))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    SubClassOf(ObjectSomeValuesFrom(:r_super ObjectIntersectionOf(:A :B)) :Target)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let subject = internal
            .vocabulary
            .class_id("http://rustdl.test/p2ac/Subject")
            .expect("Subject declared");
        let target = internal
            .vocabulary
            .class_id("http://rustdl.test/p2ac/Target")
            .expect("Target declared");
        assert!(
            subsumers.contains(subject, target),
            "Phase 2a chained functional supers: the witness-merge rule \
             failed to cascade from r_func to r_super; check that \
             functional_supers_of(r_func) includes r_super."
        );
    }

    /// Phase 2d canary: fact-on-subclass inheritance materializes
    /// `(A, R, T)` on `facts.of_sub(A)` when `A ⊑ B` and B has a
    /// `(B, R, T)` existential fact. Asserts both the materialized
    /// fact and the `phase2d_facts_inherited` counter.
    ///
    /// Mirrors the design's Step 4 structural assertion in
    /// `docs/phase2d-design.md` §"Code-change surface" §"Structural
    /// canary" — the minimal A⊑B + (B,R,T) → (A,R,T) inheritance.
    #[test]
    fn phase2d_fact_inherits_to_subclass() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2d/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2d/test>
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:T))
    Declaration(ObjectProperty(:R))
    SubClassOf(:A :B)
    SubClassOf(:B ObjectSomeValuesFrom(:R :T))
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("canary parses");
        let internal = convert_ontology(&set_onto).expect("canary lowers");

        // Mirror saturate() inline so we retain ownership of the engine
        // and can inspect its internal facts + counter.
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(&internal);
        let (rules, tseitin, num_total_classes) = collect_el_rules(&internal, &role_super_map);
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            None,
        );
        engine.seed(&internal);
        engine.run();

        let a = internal
            .vocabulary
            .class_id("http://rustdl.test/p2d/A")
            .expect("A declared");
        let b = internal
            .vocabulary
            .class_id("http://rustdl.test/p2d/B")
            .expect("B declared");

        let a_facts: Vec<ExistentialFact> = engine.facts.of_sub(a).collect();
        let b_facts: Vec<ExistentialFact> = engine.facts.of_sub(b).collect();

        assert!(
            !b_facts.is_empty(),
            "Phase 2d canary precondition: B should have at least one \
             existential fact from `B ⊑ ∃R.T`; got: {b_facts:?}"
        );
        let b_fact = b_facts[0];
        assert!(
            a_facts
                .iter()
                .any(|f| f.role == b_fact.role && f.target == b_fact.target),
            "Phase 2d should have inherited B's existential fact onto A's \
             facts. a_facts={a_facts:?} b_facts={b_facts:?}"
        );
        assert!(
            engine.phase2d_facts_inherited > 0,
            "Phase 2d counter `phase2d_facts_inherited` should bump on \
             inheritance; got 0."
        );
    }

    /// Phase 2c-redux — structural sanity: the sub-role witness-
    /// propagation rule bumps its counter on the 4-sub-property fan-in
    /// canary. Restored from b83fcd6 (reverted at cc2019e) on top of
    /// Phase 2d.
    ///
    /// Setup: Subject has 4 existential facts on sub-roles `r_i`, `r_j`,
    /// `r_k`, `r_l` all sharing functional super `r_func`. The Phase 2c
    /// inner loop fires after Phase 2a's emission on the 2nd, 3rd, 4th
    /// fact arrivals (each grows the `merged_atom_set`, emits the
    /// merged synthetic on `r_func`, then iterates `facts.of_sub(Subject)`
    /// to propagate the synthetic onto sibling sub-roles).
    ///
    /// We assert `phase2c_sub_role_propagations > 0` after `engine.run()`.
    /// The exact count is implementation-defined (depends on dedup +
    /// iteration order); the load-bearing property is "the rule fired
    /// at least once on this clean positive shape". Note: under Phase
    /// 2d, the synthetic facts ALSO inherit to subclasses; the counter
    /// still tracks only the direct sub-role propagations.
    #[test]
    fn phase2c_sub_role_propagation_counter_bumps_on_4_fan_in() {
        let src = "\
Prefix(:=<http://rustdl.test/p2c_counter/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2c_counter/test>
    Declaration(Class(:Subject))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:D))
    Declaration(Class(:Target))
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    Declaration(ObjectProperty(:r_k))
    Declaration(ObjectProperty(:r_l))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
    SubObjectPropertyOf(:r_k :r_func)
    SubObjectPropertyOf(:r_l :r_func)
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_i :A))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_j :B))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_k :C))
    SubClassOf(:Subject ObjectSomeValuesFrom(:r_l :D))
    SubClassOf(ObjectSomeValuesFrom(:r_func ObjectIntersectionOf(:A :B :C :D)) :Target)
)
";
        let internal = parse_internal(src);

        // Mirror `saturate()` inline so we retain ownership of the
        // engine and can inspect its private counter.
        let n = internal.vocabulary.num_classes();
        let role_super_map = build_role_super(&internal);
        let (rules, tseitin, num_total_classes) = collect_el_rules(&internal, &role_super_map);
        let role_super = freeze_role_super(&role_super_map);
        let mut engine = WorklistEngine::new(
            n,
            num_total_classes,
            rules,
            tseitin,
            role_super,
            false,
            None,
        );
        engine.seed(&internal);
        engine.run();

        assert!(
            engine.phase2c_sub_role_propagations > 0,
            "Phase 2c-redux rule did not fire on the 4-sub-property \
             fan-in canary. Expected at least one (X, R_k, synthetic) \
             propagation; got 0. Either the rule was disabled, the inner \
             loop's preconditions changed, or Phase 2a's emission \
             condition (!was_first && grew) no longer triggers on this \
             shape."
        );
    }

    /// Phase 2a Task 3: verify that `collect_el_rules` builds the
    /// `functional_roles` bitset and `functional_supers_of` index correctly
    /// on a simple 4-role / 1-declared-functional / 2-sub-properties ontology.
    #[test]
    fn collect_el_rules_records_functional_roles_and_their_supers() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2a/>)
Ontology(<http://rustdl.test/p2a/funcrole>
    Declaration(ObjectProperty(:r_func))
    Declaration(ObjectProperty(:r_i))
    Declaration(ObjectProperty(:r_j))
    Declaration(ObjectProperty(:r_unrelated))
    FunctionalObjectProperty(:r_func)
    SubObjectPropertyOf(:r_i :r_func)
    SubObjectPropertyOf(:r_j :r_func)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let role_super = crate::build_role_super(&internal);
        let (rules, _tseitin, _num_total) = crate::collect_el_rules(&internal, &role_super);

        let id = |iri: &str| internal.vocabulary.role_id(iri).expect("role declared");
        let rf = id("http://rustdl.test/p2a/r_func");
        let ri = id("http://rustdl.test/p2a/r_i");
        let rj = id("http://rustdl.test/p2a/r_j");
        let ru = id("http://rustdl.test/p2a/r_unrelated");

        assert!(rules.is_functional(rf), "r_func is declared functional");
        assert!(!rules.is_functional(ri));
        assert!(!rules.is_functional(rj));
        assert!(!rules.is_functional(ru));

        let supers = |r| rules.functional_supers_of(r).to_vec();
        assert_eq!(
            supers(ri),
            vec![rf],
            "r_i ⊑ r_func and r_func is functional"
        );
        assert_eq!(supers(rj), vec![rf], "r_j ⊑ r_func");
        assert_eq!(supers(rf), vec![rf], "r_func is its own super (reflexive)");
        assert!(supers(ru).is_empty(), "r_unrelated has no functional super");
    }

    /// Phase 2b canary: minimal repro of GALEN's
    /// `KneeJointStability ⊑ JointStability` pattern (`pair_08` in the
    /// Phase 2b.0 fixture set). The axiom shape:
    ///
    ///   T ≡ A ⊓ ∃R.(B ⊓ ∃S.C)
    ///   X ≡ A ⊓ ∃R.(B ⊓ ∃S'.C')   where S' ⊑ S, C' ⊑ C
    ///
    /// Expected entailment: X ⊑ T. Derivation: X's R-witness is in
    /// (B ⊓ ∃S'.C'); via sub-property S' ⊑ S, the witness is also in
    /// ∃S.C' (CR9); via sub-class C' ⊑ C, the witness has subsumer
    /// `∃S.C` (CR5); so the witness is in B ⊓ ∃S.C = T's R-body;
    /// closing the conjunctive trigger that defines T.
    ///
    /// Phase 2b.0's analysis (docs/phase2b-galen-diagnosis.md) traced
    /// the bug to `introduce_existential_marker`'s one-way semantics
    /// being inadequate when the marker is reused inside a Tseitin
    /// synthetic that needs full equivalence. This canary ASSERTS THE
    /// FIX (Phase 2b rule active). Task 4 of Phase 2b introduced
    /// `introduce_equivalent_existential_marker` which emits both the
    /// trigger and the fact, enabling CR5/CR9 propagation through
    /// the marker.
    #[test]
    fn compound_existential_body_canary_recovers_entailment() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2b/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2b/test>
    Declaration(Class(:T))
    Declaration(Class(:X))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:C_sub))
    Declaration(ObjectProperty(:R))
    Declaration(ObjectProperty(:S))
    Declaration(ObjectProperty(:S_sub))
    SubObjectPropertyOf(:S_sub :S)
    SubClassOf(:C_sub :C)
    EquivalentClasses(:T ObjectIntersectionOf(:A ObjectSomeValuesFrom(:R ObjectIntersectionOf(:B ObjectSomeValuesFrom(:S :C)))))
    EquivalentClasses(:X ObjectIntersectionOf(:A ObjectSomeValuesFrom(:R ObjectIntersectionOf(:B ObjectSomeValuesFrom(:S_sub :C_sub)))))
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("canary parses");
        let internal = convert_ontology(&set_onto).expect("canary lowers");
        let subsumers = crate::saturate(&internal);
        let x = internal
            .vocabulary
            .class_id("http://rustdl.test/p2b/X")
            .expect("X declared");
        let t = internal
            .vocabulary
            .class_id("http://rustdl.test/p2b/T")
            .expect("T declared");

        assert!(
            subsumers.contains(x, t),
            "Phase 2b regression: the compound existential-body fix \
             failed to derive X ⊑ T. introduce_equivalent_existential_marker \
             likely regressed."
        );
    }

    /// Phase 2b — cluster A shape canary: paired-anatomy pattern.
    /// `Paired ≡ Body ⊓ ∃isPaired.Paired_self` style (the actual GALEN
    /// shape) — verifies the fix carries through more complex nested
    /// shapes than the simple `pair_08` single-hop case.
    #[test]
    fn compound_existential_body_cluster_a_paired_anatomy_canary() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2bA/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2bA/test>
    Declaration(Class(:Paired))
    Declaration(Class(:Body))
    Declaration(Class(:Limb))
    Declaration(Class(:Femur))
    Declaration(ObjectProperty(:isPaired))
    Declaration(ObjectProperty(:isLimbDivision))
    Declaration(ObjectProperty(:isBodyDivision))
    SubObjectPropertyOf(:isLimbDivision :isBodyDivision)
    SubClassOf(:Limb :Body)
    EquivalentClasses(:Paired ObjectIntersectionOf(:Body ObjectSomeValuesFrom(:isBodyDivision :Body)))
    SubClassOf(:Femur ObjectIntersectionOf(:Body ObjectSomeValuesFrom(:isLimbDivision :Limb)))
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let femur = internal
            .vocabulary
            .class_id("http://rustdl.test/p2bA/Femur")
            .expect("Femur declared");
        let paired = internal
            .vocabulary
            .class_id("http://rustdl.test/p2bA/Paired")
            .expect("Paired declared");

        assert!(
            subsumers.contains(femur, paired),
            "Phase 2b cluster-A canary: Femur ⊑ Paired should derive via \
             (Femur ⊑ ∃isLimbDivision.Limb) + (isLimbDivision ⊑ isBodyDivision) + (Limb ⊑ Body)."
        );
    }

    /// Phase 2b.5 canary: `SubClassOf(And(A, B), ∃R.C)` where the RHS
    /// is a non-atomic existential. This shape was the actual cause
    /// of `pair_01`'s miss (`FemoralHead` ⊑ `ExactlyPairedBodyStructure`
    /// per docs/phase2b-trace2.md). The LHS-And arm of
    /// `lower_sub_class_of` currently drops this trigger because
    /// `atomic_operands_on_right` returns [] for a non-atomic RHS.
    ///
    /// Expected entailment: Y ⊑ T via:
    ///   1. Y ⊑ A, Y ⊑ B (told subsumption)
    ///   2. A ⊓ B ⊑ ∃R.C (the failing axiom)
    ///   3. ∃R.C ⊑ T (existential trigger that consumes the witness)
    ///
    /// ASSERTS THE FIX (Phase 2b.5 active).
    #[test]
    fn lhs_and_with_existential_rhs_canary_recovers_entailment() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2b5/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2b5/test>
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:T))
    Declaration(Class(:Y))
    Declaration(ObjectProperty(:R))
    SubClassOf(:Y :A)
    SubClassOf(:Y :B)
    SubClassOf(ObjectIntersectionOf(:A :B) ObjectSomeValuesFrom(:R :C))
    SubClassOf(ObjectSomeValuesFrom(:R :C) :T)
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let y = internal
            .vocabulary
            .class_id("http://rustdl.test/p2b5/Y")
            .expect("Y declared");
        let t = internal
            .vocabulary
            .class_id("http://rustdl.test/p2b5/T")
            .expect("T declared");
        // Asserts the FIX (Phase 2b.5 active). When the fix lands, this passes.
        assert!(
            subsumers.contains(y, t),
            "Phase 2b.5 regression: A ⊓ B ⊑ ∃R.C didn't lower to a conjunctive trigger; \
             the LHS-And arm of lower_sub_class_of dropped the axiom because RHS is non-atomic Some."
        );
    }

    /// Phase 2b — deeper nesting: A ⊓ ∃R.(B ⊓ ∃S.(C ⊓ ∃U.D)). Two
    /// levels of nesting, verifying the equivalent-marker fix is
    /// transitive through chains.
    #[test]
    fn compound_existential_body_deeper_nesting_canary() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use owl_dl_core::convert::convert_ontology;
        use std::io::Cursor;

        let src = "\
Prefix(:=<http://rustdl.test/p2bD/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://rustdl.test/p2bD/test>
    Declaration(Class(:T))
    Declaration(Class(:X))
    Declaration(Class(:A))
    Declaration(Class(:B))
    Declaration(Class(:C))
    Declaration(Class(:D))
    Declaration(Class(:D_sub))
    Declaration(ObjectProperty(:R))
    Declaration(ObjectProperty(:S))
    Declaration(ObjectProperty(:U))
    Declaration(ObjectProperty(:U_sub))
    SubObjectPropertyOf(:U_sub :U)
    SubClassOf(:D_sub :D)
    EquivalentClasses(:T ObjectIntersectionOf(:A ObjectSomeValuesFrom(:R ObjectIntersectionOf(:B ObjectSomeValuesFrom(:S ObjectIntersectionOf(:C ObjectSomeValuesFrom(:U :D)))))))
    EquivalentClasses(:X ObjectIntersectionOf(:A ObjectSomeValuesFrom(:R ObjectIntersectionOf(:B ObjectSomeValuesFrom(:S ObjectIntersectionOf(:C ObjectSomeValuesFrom(:U_sub :D_sub)))))))
)
";
        let mut reader = Cursor::new(src);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parses");
        let internal = convert_ontology(&set_onto).expect("lowers");
        let subsumers = crate::saturate(&internal);
        let x = internal
            .vocabulary
            .class_id("http://rustdl.test/p2bD/X")
            .expect("X declared");
        let t = internal
            .vocabulary
            .class_id("http://rustdl.test/p2bD/T")
            .expect("T declared");

        assert!(
            subsumers.contains(x, t),
            "Phase 2b deeper nesting canary: 2-level nested existential lowering should work."
        );
    }

    // -----------------------------------------------------------------------
    // Proof recording smoke tests (Track B)
    // -----------------------------------------------------------------------

    /// Smoke test §7.1 — EL chain proof.
    ///
    /// `Pizza ⊑ ∃hasTopping.Topping`
    /// `Topping ⊑ EdibleThing`
    /// `∃hasTopping.EdibleThing ⊑ FoodItem`
    /// ⟹ `Pizza ⊑ FoodItem`
    ///
    /// Assert that `prove_subsumption` returns a `ProofNode` with the root
    /// rule being `ExistentialTrigger*` (fact or sub), and that the tree
    /// has premises for `ToldFact` and `ToldSubsumer`. The faithfulness
    /// checker must pass.
    #[test]
    fn proof_recording_el_chain_pizza_food() {
        use crate::proof::{DerivedFact, ElRule, check_proof, prove_subsumption};
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Pizza))\n\
    Declaration(Class(:Topping))\n\
    Declaration(Class(:EdibleThing))\n\
    Declaration(Class(:FoodItem))\n\
    Declaration(ObjectProperty(:hasTopping))\n\
    SubClassOf(:Pizza ObjectSomeValuesFrom(:hasTopping :Topping))\n\
    SubClassOf(:Topping :EdibleThing)\n\
    SubClassOf(ObjectSomeValuesFrom(:hasTopping :EdibleThing) :FoodItem)\n\
)\n"
        ));
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let pizza = class(&internal, "Pizza");
        let food = class(&internal, "FoodItem");
        assert!(
            subs.contains(pizza, food),
            "Pizza ⊑ FoodItem must be entailed"
        );
        let trace = maybe_trace.expect("proof trace must be Some when record_proofs=true");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, pizza, food, &mut memo)
            .expect("prove_subsumption must return Some for a derived pair");
        // Root rule should be an existential trigger.
        assert!(
            matches!(
                root.rule,
                ElRule::ExistentialTriggerFact
                    | ElRule::ExistentialTriggerTarget
                    | ElRule::ExistentialTriggerSub
            ),
            "root rule should be an existential trigger, got {:?}",
            root.rule
        );
        // Faithfulness check.
        check_proof(&root, internal.axioms.len())
            .expect("proof checker must pass on the EL chain proof");
        // Check that the conclusion fact matches.
        assert_eq!(
            root.conclusion,
            DerivedFact::Sub(pizza, food),
            "root conclusion must be Sub(Pizza, FoodItem)"
        );
    }

    /// Smoke test §7.2 — Role-chain proof.
    ///
    /// Niece ⊑ ∃hasParent.Parent
    /// Parent ⊑ ∃hasBrother.Man
    /// `SubObjectPropertyOf(ObjectPropertyChain(hasParent hasBrother) hasUncle)`
    /// `∃hasUncle.Man ⊑ HasUncle`
    /// ⟹ `Niece ⊑ HasUncle`
    #[test]
    fn proof_recording_role_chain() {
        use crate::proof::{DerivedFact, check_proof, prove_subsumption};
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:Niece))\n\
    Declaration(Class(:Parent))\n\
    Declaration(Class(:Man))\n\
    Declaration(Class(:HasUncle))\n\
    Declaration(ObjectProperty(:hasParent))\n\
    Declaration(ObjectProperty(:hasBrother))\n\
    Declaration(ObjectProperty(:hasUncle))\n\
    SubObjectPropertyOf(ObjectPropertyChain(:hasParent :hasBrother) :hasUncle)\n\
    SubClassOf(:Niece ObjectSomeValuesFrom(:hasParent :Parent))\n\
    SubClassOf(:Parent ObjectSomeValuesFrom(:hasBrother :Man))\n\
    SubClassOf(ObjectSomeValuesFrom(:hasUncle :Man) :HasUncle)\n\
)\n"
        ));
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let niece = class(&internal, "Niece");
        let has_uncle = class(&internal, "HasUncle");
        assert!(
            subs.contains(niece, has_uncle),
            "Niece ⊑ HasUncle must be entailed"
        );
        let trace = maybe_trace.expect("trace must be Some");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, niece, has_uncle, &mut memo)
            .expect("prove_subsumption must return Some");
        assert_eq!(root.conclusion, DerivedFact::Sub(niece, has_uncle));
        check_proof(&root, internal.axioms.len()).expect("proof checker must pass on role-chain");
    }

    /// Verify that proof recording does NOT affect the closure: the same
    /// subsumption set is derived with and without recording on.
    #[test]
    fn proof_recording_verdicts_identical_to_baseline() {
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(:B :C)\n\
    SubClassOf(ObjectSomeValuesFrom(:r :C) :D)\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        // Baseline: proof OFF.
        let baseline = saturate(&internal);
        // With proof recording ON.
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (with_proof, _) = saturate_with_config(&internal, &cfg);
        // Both closures must be identical.
        let num = u32::try_from(internal.vocabulary.num_classes()).expect("class count fits u32");
        for i in 0..num {
            let c = ClassId::new(i);
            for j in 0..num {
                let d = ClassId::new(j);
                assert_eq!(
                    baseline.contains(c, d),
                    with_proof.contains(c, d),
                    "proof recording changed verdict for class pair ({i}, {j})"
                );
            }
        }
    }

    /// Transitivity proof should chain correctly.
    #[test]
    fn proof_recording_transitivity() {
        use crate::proof::{DerivedFact, ElRule, check_proof, prove_subsumption};
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let a = class(&internal, "A");
        let c = class(&internal, "C");
        assert!(subs.contains(a, c));
        let trace = maybe_trace.expect("trace must be Some");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, a, c, &mut memo).expect("should have proof");
        assert_eq!(root.conclusion, DerivedFact::Sub(a, c));
        // Root should be transitivity.
        assert!(
            matches!(
                root.rule,
                ElRule::SubsumerTransitivityFwd | ElRule::SubsumerTransitivityBwd
            ),
            "expected transitivity rule, got {:?}",
            root.rule
        );
        check_proof(&root, internal.axioms.len()).expect("checker must pass");
    }

    /// Reflexivity: every class has `Sub(C,C)` in the trace.
    #[test]
    fn proof_recording_reflexivity_seeded() {
        use crate::proof::{DerivedFact, ElRule, prove_subsumption};
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:X))\n\
)\n"
        ));
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (_subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let trace = maybe_trace.expect("trace must be Some");
        let x = class(&internal, "X");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, x, x, &mut memo).expect("reflexivity proof");
        assert_eq!(root.conclusion, DerivedFact::Sub(x, x));
        // Should be Reflexivity or ToldSubsumer (if overridden by told).
        assert!(
            matches!(root.rule, ElRule::Reflexivity | ElRule::ToldSubsumer),
            "expected Reflexivity or ToldSubsumer, got {:?}",
            root.rule
        );
    }

    /// Verify that the proof trace is non-empty after saturation with proof recording.
    /// Also verifies that every step reachable from the proof root has a recorded rule.
    #[test]
    fn proof_recording_trace_non_empty_on_nontrivial_ontology() {
        use crate::proof::prove_subsumption;
        let internal = parse_internal(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
    SubClassOf(:B :C)\n\
    SubClassOf(ObjectSomeValuesFrom(:r :C) :C)\n\
)\n"
        ));
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let a = class(&internal, "A");
        let c = class(&internal, "C");
        assert!(subs.contains(a, c), "A ⊑ C must hold");
        let trace = maybe_trace.expect("trace must be Some");
        assert!(!trace.steps.is_empty(), "trace must be non-empty");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, a, c, &mut memo).expect("proof must exist");
        // Walk the entire proof tree and assert every node has a rule.
        fn walk(node: &crate::proof::ProofNode) {
            // Rule is always present (it's a non-Option field).
            for premise in &node.premises {
                walk(premise);
            }
        }
        walk(&root);
    }

    /// Faithfulness corpus test: run proof recording on pizza + go-basic (if
    /// available), then extract and `check_proof` on a sample of derived
    /// subsumptions.  Every proof must pass the checker AND bottom out at
    /// genuine axiom leaves (no truncation, no misaligned axiom-ref).
    ///
    /// Intentionally marked `#[ignore]` so it only runs on demand
    /// (`cargo test proof_faithfulness_corpus -- --ignored`) or in CI
    /// via the explicit `--include-ignored` flag.
    ///
    /// Fail criteria:
    /// - Any `check_proof` call returns `Err`.
    /// - Any ToldSubsumer/ToldFact/ToldUnsat leaf has an empty `axiom_refs`
    ///   (these should always cite the source axiom — axiom-ref absent = coarse;
    ///   we report but do not hard-fail on pure coarse).
    #[test]
    #[ignore = "requires real ontology files; run with --include-ignored"]
    fn proof_faithfulness_corpus_pizza() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use std::fs::File;
        use std::io::BufReader;

        use crate::proof::{ElRule, check_proof_with_content, prove_subsumption};

        // Resolve path relative to the workspace root (two levels up from this crate).
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path = format!("{manifest_dir}/../../ontologies/real/pizza.ofn");
        if !std::path::Path::new(&path).exists() {
            eprintln!("# SKIP: {path} not found");
            return;
        }
        let f = File::open(&path).expect("open pizza.ofn");
        let mut reader = BufReader::new(f);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parse pizza.ofn");
        let internal =
            owl_dl_core::convert::convert_ontology(&set_onto).expect("convert pizza.ofn");

        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let trace = maybe_trace.expect("trace must be Some");

        let num_classes = u32::try_from(internal.vocabulary.num_classes()).expect("fits");

        let mut total = 0usize;
        let mut pass = 0usize;
        let mut coarse_leaf = 0usize;
        let mut failures: Vec<String> = Vec::new();

        // Sample up to 500 derived subsumptions (skip trivial C⊑C).
        // Uses check_proof_with_content which validates axiom-ref content (not just range).
        'outer: for i in 0..num_classes {
            let sub = ClassId::new(i);
            for j in 0..num_classes {
                if i == j {
                    continue;
                }
                let sup = ClassId::new(j);
                if !subs.contains(sub, sup) {
                    continue;
                }
                let mut memo = std::collections::HashMap::new();
                let Some(root) = prove_subsumption(&trace, sub, sup, &mut memo) else {
                    continue;
                };
                total += 1;
                match check_proof_with_content(&root, &internal) {
                    Ok(()) => {
                        // Check for coarse leaves (axiom-ref absent on ToldSubsumer/ToldFact/ToldUnsat).
                        fn count_coarse(node: &crate::proof::ProofNode, count: &mut usize) {
                            match node.rule {
                                ElRule::ToldSubsumer | ElRule::ToldFact | ElRule::ToldUnsat
                                    if node.axiom_refs.is_empty() =>
                                {
                                    *count += 1;
                                }
                                _ => {}
                            }
                            for p in &node.premises {
                                count_coarse(p, count);
                            }
                        }
                        let mut coarse = 0;
                        count_coarse(&root, &mut coarse);
                        coarse_leaf += coarse;
                        pass += 1;
                    }
                    Err(e) => {
                        failures.push(format!("({i},{j}): {e}"));
                        if failures.len() >= 10 {
                            break 'outer;
                        }
                    }
                }
                if total >= 500 {
                    break 'outer;
                }
            }
        }

        eprintln!(
            "# corpus pizza: {pass}/{total} pass, {coarse_leaf} coarse leaves, {} failures",
            failures.len()
        );
        for f in &failures {
            eprintln!("  FAIL: {f}");
        }
        assert!(
            failures.is_empty(),
            "Faithfulness failures on pizza corpus:\n{failures:#?}"
        );
    }

    /// Faithfulness corpus test on go-basic (large EL ontology with role chains).
    /// Same semantics as `proof_faithfulness_corpus_pizza` but samples a broader
    /// rule set (role hierarchy, chain, transitivity).
    #[test]
    #[ignore = "requires real ontology files; run with --include-ignored"]
    fn proof_faithfulness_corpus_go_basic() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use std::fs::File;
        use std::io::BufReader;

        use crate::proof::{ElRule, check_proof_with_content, prove_subsumption};

        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path = format!("{manifest_dir}/../../ontologies/real/go-basic.ofn");
        if !std::path::Path::new(&path).exists() {
            eprintln!("# SKIP: {path} not found");
            return;
        }
        let f = File::open(&path).expect("open go-basic.ofn");
        let mut reader = BufReader::new(f);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parse go-basic.ofn");
        let internal =
            owl_dl_core::convert::convert_ontology(&set_onto).expect("convert go-basic.ofn");

        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let trace = maybe_trace.expect("trace must be Some");

        let num_classes = u32::try_from(internal.vocabulary.num_classes()).expect("fits");

        let mut total = 0usize;
        let mut pass = 0usize;
        let mut coarse_leaf = 0usize;
        let mut failures: Vec<String> = Vec::new();

        // Sample 2000 derived non-trivial subsumptions.
        // Uses check_proof_with_content which validates axiom-ref content (not just range).
        'outer: for i in 0..num_classes {
            let sub = ClassId::new(i);
            for j in 0..num_classes {
                if i == j {
                    continue;
                }
                let sup = ClassId::new(j);
                if !subs.contains(sub, sup) {
                    continue;
                }
                let mut memo = std::collections::HashMap::new();
                let Some(root) = prove_subsumption(&trace, sub, sup, &mut memo) else {
                    continue;
                };
                total += 1;
                match check_proof_with_content(&root, &internal) {
                    Ok(()) => {
                        fn count_coarse(node: &crate::proof::ProofNode, count: &mut usize) {
                            match node.rule {
                                ElRule::ToldSubsumer | ElRule::ToldFact | ElRule::ToldUnsat
                                    if node.axiom_refs.is_empty() =>
                                {
                                    *count += 1;
                                }
                                _ => {}
                            }
                            for p in &node.premises {
                                count_coarse(p, count);
                            }
                        }
                        let mut coarse = 0;
                        count_coarse(&root, &mut coarse);
                        coarse_leaf += coarse;
                        pass += 1;
                    }
                    Err(e) => {
                        failures.push(format!("({i},{j}): {e}"));
                        if failures.len() >= 10 {
                            break 'outer;
                        }
                    }
                }
                if total >= 2000 {
                    break 'outer;
                }
            }
        }

        eprintln!(
            "# corpus go-basic: {pass}/{total} pass, {coarse_leaf} coarse leaves, {} failures",
            failures.len()
        );
        for f in &failures {
            eprintln!("  FAIL: {f}");
        }
        assert!(
            failures.is_empty(),
            "Faithfulness failures on go-basic corpus:\n{failures:#?}"
        );
    }

    /// Faithfulness corpus test on galen (large EL+functional ontology — exercises
    /// Phase-2d `FactInheritance` and `FunctionalMerge`/`FunctionalMergeSubRole`).
    /// Uses `check_proof_with_content` (axiom-ref content validation, not just range).
    #[test]
    #[ignore = "requires real ontology files; run with --include-ignored"]
    fn proof_faithfulness_corpus_galen() {
        use horned_owl::io::ParserConfiguration;
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;
        use std::fs::File;
        use std::io::BufReader;

        use crate::proof::{ElRule, check_proof_with_content, prove_subsumption};

        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let path = format!("{manifest_dir}/../../ontologies/external/galen.ofn");
        if !std::path::Path::new(&path).exists() {
            eprintln!("# SKIP: {path} not found");
            return;
        }
        let f = File::open(&path).expect("open galen.ofn");
        let mut reader = BufReader::new(f);
        let (set_onto, _): (SetOntology<RcStr>, _) =
            read(&mut reader, ParserConfiguration::default()).expect("parse galen.ofn");
        let internal =
            owl_dl_core::convert::convert_ontology(&set_onto).expect("convert galen.ofn");

        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, maybe_trace) = saturate_with_config(&internal, &cfg);
        let trace = maybe_trace.expect("trace must be Some");

        let num_classes = u32::try_from(internal.vocabulary.num_classes()).expect("fits");

        let mut total = 0usize;
        let mut pass = 0usize;
        let mut coarse_leaf = 0usize;
        let mut failures: Vec<String> = Vec::new();
        let mut fact_inheritance_seen = 0usize;
        let mut functional_merge_seen = 0usize;

        // Sample 2000 derived non-trivial subsumptions from galen.
        // Galen is EL+functional — exercises Phase-2d and FunctionalMerge.
        'outer: for i in 0..num_classes {
            let sub = ClassId::new(i);
            for j in 0..num_classes {
                if i == j {
                    continue;
                }
                let sup = ClassId::new(j);
                if !subs.contains(sub, sup) {
                    continue;
                }
                let mut memo = std::collections::HashMap::new();
                let Some(root) = prove_subsumption(&trace, sub, sup, &mut memo) else {
                    continue;
                };
                total += 1;
                // Count rule types for diagnostic.
                fn count_rules(
                    node: &crate::proof::ProofNode,
                    fi: &mut usize,
                    fm: &mut usize,
                    coarse: &mut usize,
                ) {
                    match node.rule {
                        ElRule::FactInheritance => *fi += 1,
                        ElRule::FunctionalMerge | ElRule::FunctionalMergeSubRole => *fm += 1,
                        ElRule::ToldSubsumer | ElRule::ToldFact | ElRule::ToldUnsat
                            if node.axiom_refs.is_empty() =>
                        {
                            *coarse += 1;
                        }
                        _ => {}
                    }
                    for p in &node.premises {
                        count_rules(p, fi, fm, coarse);
                    }
                }
                let mut fi = 0;
                let mut fm = 0;
                let mut c = 0;
                count_rules(&root, &mut fi, &mut fm, &mut c);
                fact_inheritance_seen += fi;
                functional_merge_seen += fm;
                coarse_leaf += c;

                match check_proof_with_content(&root, &internal) {
                    Ok(()) => {
                        pass += 1;
                    }
                    Err(e) => {
                        failures.push(format!("({i},{j}): {e}"));
                        if failures.len() >= 10 {
                            break 'outer;
                        }
                    }
                }
                if total >= 2000 {
                    break 'outer;
                }
            }
        }

        eprintln!(
            "# corpus galen: {pass}/{total} pass, {coarse_leaf} coarse leaves, \
             {fact_inheritance_seen} FactInheritance steps, \
             {functional_merge_seen} FunctionalMerge steps, \
             {} failures",
            failures.len()
        );
        for f in &failures {
            eprintln!("  FAIL: {f}");
        }
        assert!(
            failures.is_empty(),
            "Faithfulness failures on galen corpus:\n{failures:#?}"
        );
    }

    // -----------------------------------------------------------------------
    // #180: rules over the SIGNED role hierarchy (declared inverses, symmetry).
    // Negatives first: each FP guard is a near-miss of a positive below.
    // -----------------------------------------------------------------------

    fn sat_onto(body: &str) -> InternalOntology {
        parse_internal(&format!(
            "{HEADER}Ontology(<http://rustdl.test/inv>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:K))\n\
    Declaration(Class(:T)) Declaration(Class(:U)) Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
    Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))\n\
    Declaration(ObjectProperty(:f)) Declaration(ObjectProperty(:g))\n\
{body}\n)\n"
        ))
    }

    fn sat_entails(body: &str, sub: &str, sup: &str) -> bool {
        let internal = sat_onto(body);
        saturate(&internal).contains(class(&internal, sub), class(&internal, sup))
    }

    /// FP guard: a FORWARD `p`-edge from `X` into `∀p.K` says nothing about `X`.
    #[test]
    fn inverse_forall_does_not_fire_on_the_forward_role() {
        assert!(!sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             InverseObjectProperties(:p :q)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :A))",
            "X",
            "K"
        ));
    }

    /// FP guard: a SUPER-role of `p⁻` is not `p⁻`; a `t`-edge need not be a
    /// `q`-edge, so it need not point back along `p`.
    #[test]
    fn inverse_forall_does_not_fire_on_a_super_role_of_the_inverse() {
        assert!(!sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             InverseObjectProperties(:p :q)\n\
             SubObjectPropertyOf(:q :t)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:t :A))",
            "X",
            "K"
        ));
    }

    /// Discriminating control: with no inverse declared the trigger has no
    /// role to fire on.
    #[test]
    fn inverse_forall_needs_a_declared_inverse() {
        assert!(!sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             SubClassOf(:X ObjectSomeValuesFrom(:q :A))",
            "X",
            "K"
        ));
    }

    /// `A ⊑ ∀p.K`, `q ≡ p⁻`, `X ⊑ ∃q.A` ⟹ `X ⊑ K`.
    #[test]
    fn inverse_forall_fires_through_a_declared_inverse() {
        assert!(sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             InverseObjectProperties(:p :q)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:q :A))",
            "X",
            "K"
        ));
    }

    /// The `ore_ont_9786` shape: the edge is on a named SUB-role of `p⁻`.
    #[test]
    fn inverse_forall_fires_through_a_sub_role_of_the_inverse() {
        assert!(sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             InverseObjectProperties(:p :q)\n\
             SubObjectPropertyOf(:s :q)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:s :A))",
            "X",
            "K"
        ));
    }

    /// A symmetric role is its own inverse.
    #[test]
    fn inverse_forall_fires_through_a_symmetric_role() {
        assert!(sat_entails(
            "SubClassOf(:A ObjectAllValuesFrom(:p :K))\n\
             SymmetricObjectProperty(:p)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :A))",
            "X",
            "K"
        ));
    }

    /// FP guard: a forward functional CHAIN `x s t s b` does not merge `x`
    /// with `b`; only an inverse edge back into the witness does. The inverse
    /// declaration is load-bearing: it gives `s` a sub-role of each polarity, so
    /// the rule is built and treating a forward sub-role as `R⁻` would fire.
    #[test]
    fn inverse_func_merge_does_not_fire_on_a_forward_chain() {
        assert!(!sat_entails(
            "InverseObjectProperties(:p :s)\n\
             FunctionalObjectProperty(:s)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:s :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// FP guard: the two edges must land on ONE functional role. `r⁻ ⊑ f` and
    /// `s ⊑ g` with `f ≠ g` both functional force no equality.
    #[test]
    fn inverse_func_merge_needs_one_shared_functional_role() {
        assert!(!sat_entails(
            "InverseObjectProperties(:p :f)\n\
             FunctionalObjectProperty(:f)\n\
             SubObjectPropertyOf(:s :g)\n\
             FunctionalObjectProperty(:g)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// Discriminating control: drop functionality and nothing merges.
    #[test]
    fn inverse_func_merge_needs_functionality() {
        assert!(!sat_entails(
            "InverseObjectProperties(:p :s)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// `X ⊑ ∃p.T`, `T ⊑ ∃s.B`, `s ≡ p⁻`, `Functional(s)` ⟹ `X ⊑ B`: the
    /// `T`-witness has `x` and `b` as `s`-successors.
    #[test]
    fn inverse_func_merge_fires_on_the_minimal_shape() {
        assert!(sat_entails(
            "InverseObjectProperties(:p :s)\n\
             FunctionalObjectProperty(:s)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// The `ore_ont_9786` shape: the existential on the witness is INHERITED
    /// from a superclass, and both edges reach the functional role through a
    /// sub-role (`s ⊑ f`, `p⁻ ≡ s`).
    #[test]
    fn inverse_func_merge_fires_through_inheritance_and_a_super_role() {
        assert!(sat_entails(
            "InverseObjectProperties(:s :p)\n\
             SubObjectPropertyOf(:s :f)\n\
             FunctionalObjectProperty(:f)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :T))\n\
             SubClassOf(:T :U)\n\
             SubClassOf(:U ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// `InverseFunctional(g)` makes `g⁻` the functional role: `x g t` and
    /// `t h b` with `h ≡ g⁻` give `t` two `g⁻`-successors.
    #[test]
    fn inverse_func_merge_fires_through_inverse_functionality() {
        assert!(sat_entails(
            "InverseObjectProperties(:s :g)\n\
             InverseFunctionalObjectProperty(:g)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:g :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
            "X",
            "B"
        ));
    }

    /// The recorded proof step chains its two facts through the witness and
    /// passes the checker.
    #[test]
    fn inverse_func_merge_records_a_checkable_proof() {
        use crate::proof::{check_proof, prove_subsumption};
        let internal = sat_onto(
            "InverseObjectProperties(:p :s)\n\
             FunctionalObjectProperty(:s)\n\
             SubClassOf(:X ObjectSomeValuesFrom(:p :T))\n\
             SubClassOf(:T ObjectSomeValuesFrom(:s :B))",
        );
        let cfg = SaturateConfig {
            record_proofs: true,
        };
        let (subs, trace) = saturate_with_config(&internal, &cfg);
        let (x, b) = (class(&internal, "X"), class(&internal, "B"));
        assert!(subs.contains(x, b));
        let trace = trace.expect("trace must be Some");
        let mut memo = std::collections::HashMap::new();
        let root = prove_subsumption(&trace, x, b, &mut memo).expect("a proof of X ⊑ B");
        assert_eq!(root.rule, ElRule::InverseFunctionalMerge);
        check_proof(&root, internal.axioms.len()).expect("proof checker must pass");
    }
}
