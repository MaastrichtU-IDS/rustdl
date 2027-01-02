//! Tableau engine for SROIQ.
//!
//! ## What this engine covers
//!
//! Concept satisfiability under a `TBox` / `ABox` / role hierarchy
//! over the full SROIQ surface implemented today:
//!
//! - ALC core: `⊓`, `⊔`, `∀`, `∃`, residual GCIs.
//! - ALCH: role hierarchy and inverse-role pair-blocking.
//! - ALCHIQ: qualified `≥n` / `≤n` cardinality with successor
//!   merging, plus the choose rule.
//! - SROIQ extras: nominals (`{a}`) and individual merging,
//!   `ObjectHasSelf`, `Reflexive` / `Irreflexive` / `Asymmetric`
//!   characteristics, `DisjointObjectProperties`, length-2 role
//!   chains, `TransitiveObjectProperty`, full `ABox` (class
//!   assertions, property assertions, negative property assertions,
//!   `SameIndividual`, `DifferentIndividuals`).
//!
//! ## Core types
//!
//! - [`CompletionGraph`] with [`NodeId`]-indexed nodes carrying
//!   sorted label lists, outgoing/incoming edge lists, inequality
//!   marks, and `merged_into` redirects.
//! - [`TableauTrail`] with log-and-undo backtracking via
//!   [`Checkpoint`] markers.
//! - [`TableauContext`] — the only sanctioned mutation interface;
//!   every label addition, edge addition, node creation, distinct
//!   mark, nominal assignment, and merge goes through it and is
//!   recorded on the trail.
//! - Clash detection: [`TableauContext::clash_in`] checks `Bot` in
//!   the label set or a complementary `c` / `Not(c)` pair.
//! - [`saturate`] — fixed-point rule sweep; [`search`] — the
//!   backtracking driver for `⊔` and the choose rule.
//!
//! ## Out of scope for now
//!
//! - Role chains of length ≠ 2 and any chain involving an inverse
//!   role (rejected upstream as `RoleChainUnsupported`).
//! - Datatypes (the `owl-dl-datatypes` crate is scaffolded but not
//!   wired into clash detection yet).
//! - Phase 4 optimisation stack (dependency-directed backtracking,
//!   lazy unfolding integration, priority queue over rules).

pub mod check_time;
#[cfg(feature = "counters")]
mod counters;
mod deps;
mod graph;
pub mod hyper;
pub mod model_view;
mod regime;
pub mod replay;
mod rules;
mod saturate;
mod search;
pub mod shadow_measures;
pub mod snapshot;
mod trail;

/// Bump `ctx.counters.$field` by 1 under the `counters` feature.
/// No-op otherwise (the macro body is removed at preprocessing time
/// via `cfg`). Defined at the crate root so callers can write
/// `crate::bump_counter!(ctx, apply_and)` regardless of feature state.
#[macro_export]
macro_rules! bump_counter {
    ($ctx:expr, $field:ident) => {{
        #[cfg(feature = "counters")]
        $crate::counters::inc(&$ctx.counters.$field);
    }};
}

/// Add `n` to `ctx.counters.$field` under the `counters` feature.
/// No-op otherwise.
#[macro_export]
macro_rules! add_counter {
    ($ctx:expr, $field:ident, $n:expr) => {{
        #[cfg(feature = "counters")]
        $crate::counters::add(&$ctx.counters.$field, $n);
    }};
}

pub use graph::{CompletionGraph, DepSet, Node, NodeId};
pub use regime::{BlockingProfile, NonSimpleRoles};
pub use replay::{ReplayVerdict, replay_with_neg_sup, replay_with_neg_sup_full_rerun};
pub use rules::{
    RuleOutcome, apply_and, apply_concept_rules, apply_data_min_role_rules,
    apply_deferred_concept_or_rules, apply_deferred_or_residuals, apply_exists, apply_forall,
    apply_max, apply_min, apply_nominal_assignment, apply_nominal_rules, apply_residual_gcis,
    apply_role_axioms, apply_role_chains, apply_role_rules, apply_self_restriction,
};
pub use saturate::{SaturationResult, saturate, verify_node_local_clash};
pub use search::{SearchVerdict, search};
pub use snapshot::{BackPropRisk, GraphSnapshot, SnapshotNodeId, UnsafeReason};
pub use trail::{Checkpoint, TableauTrail, TrailEntry};

use std::collections::HashMap;

use hashbrown::HashSet;
use owl_dl_core::{
    AbsorbedTBox, ClassId, ConceptExpr, ConceptId, ConceptPool, IndividualId, Role, RoleHierarchy,
    RoleId, is_nnf,
};

/// Where `saturate` is, for incremental saturation's bookkeeping (#288).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanPhase {
    /// Between `saturate` calls.
    Idle,
    /// The first scan of a call, at node `pos`, ending at `end`. A full pass
    /// still visits every node in between, so a mutation next to one of them
    /// dirties it at once.
    FirstScan { pos: usize, end: usize },
    /// Inside a call, after its first scan.
    Later,
}

/// Coordinator owning the completion graph and trail for one tableau
/// run.
///
/// Borrows the [`ConceptPool`] (frozen by the end of Phase 1) and,
/// optionally, an [`AbsorbedTBox`] (rules applied by the driver) plus
/// a [`RoleHierarchy`] (consulted by the `∀` / `∃` / `RoleRule` rules
/// when deciding whether an edge's role satisfies a role mentioned in
/// a label). Without a `TBox` and hierarchy the context decides
/// concept satisfiability in isolation.
///
/// All graph mutation goes through this type so the trail stays in
/// sync.
// The bools are per-context caches of independent env flags (read once,
// because the rules that consult them are on the hot path), not a state
// machine; grouping them would only move the count.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug)]
pub struct TableauContext<'pool, 'tbox, 'hier> {
    pool: &'pool ConceptPool,
    tbox: Option<&'tbox AbsorbedTBox>,
    hierarchy: Option<&'hier RoleHierarchy>,
    /// Cached [`signed_role_edges_enabled`] (#211), read once per context
    /// because [`Self::edge_satisfies`] is on the hot path.
    signed_roles: bool,
    /// Cached [`chain_middle_enabled`] (#213), read once per context.
    chain_middle: bool,
    /// Cached [`forall_first_enabled`] (#288), read once per context because
    /// disjunct ordering runs at every branch.
    forall_first: bool,
    /// Cached [`tree_sticky_branching_enabled`] (#377), read once per context
    /// because the decision selectors run at every expansion.
    tree_sticky: bool,
    /// Cached [`max_first_enabled`] (#382).
    max_first: bool,
    /// Cached [`top_filler_enabled`] (#382).
    top_filler: bool,
    /// The tree root of the last decision the search opened (#377), `u32::MAX`
    /// before the first. With [`Self::tree_sticky_branching`], the selectors
    /// prefer an open decision in this tree.
    last_decision_root: u32,
    /// Last [`Self::is_blocked`] answer as `(node, trail generation, blocked)`
    /// (#288). Six rules ask for the same node in a row, usually with no graph
    /// change in between, and anywhere-blocking scans every candidate each time.
    /// Keyed on the trail generation, which changes on every graph mutation and
    /// rollback, so a hit is exactly the value a fresh call would return.
    blocked_memo: std::cell::Cell<(NodeId, u64, bool)>,
    /// #664 v5: [`Self::proj_hash`] by `(label_hash, label count, role)`.
    proj_memo: std::cell::RefCell<HashMap<(u64, usize, Role), u64>>,
    /// #664: per-generation memo for indirect blocking ([`IndirectMemo`]).
    indirect_memo: std::cell::RefCell<IndirectMemo>,
    /// #664: set when a blocking computation was shaped by a refusal (an `nn` guard, a
    /// guarded ancestor, or a suspended candidate). Such a "no" can turn into "yes" when
    /// a guard of any index changes, so with a nominal on the trail it is not kept
    /// across generations (`IndirectMemo`).
    block_refused: std::cell::Cell<bool>,
    /// #555: [`Self::nominal_max_overfull`] per node, for one trail generation
    /// (`(generation, node → answer)`; an entry absent is not yet computed). The
    /// NN cascade makes a node's answer depend on its children's, so without it
    /// every call walked the whole counted chain below the node.
    ///
    /// Keyed on [`TableauTrail::nn_generation`] (#563), which a checkpoint, a
    /// stable mark and a label no answer reads ([`Self::nn_label_is_quiet`]) leave
    /// alone, so the walk below a node is not redone after each of those. The
    /// reconfiguring setters ([`Self::set_complement`],
    /// [`Self::declare_inverse_pair`], [`Self::set_dkey_ranges`],
    /// [`Self::set_anywhere_blocking`]) drop it. The role hierarchy is fixed at
    /// construction.
    nn_memo: std::cell::RefCell<(u64, HashMap<NodeId, NnState>)>,
    /// #563: trail index of the earliest nominal label still on the trail. `None`
    /// means no node carries a nominal, so no `≤` at a nominal counts anything and
    /// the guard's walk is skipped ([`Self::nominal_max_overfull_fast`]). A node
    /// that kept its nominal through a merge or a prune still counts, which only
    /// costs the walk.
    nominal_label_at: Option<usize>,
    /// #563: every concept [`Self::set_complement`] registered as the complement
    /// of a `≤` filler in the pool: the only labels besides `≤` and nominals that
    /// an NN-guard answer reads (`¬C` for each `≤n R.C`).
    complement_targets: HashSet<ConceptId>,
    /// #563: how many times the debug differential ran the from-scratch
    /// reference, which samples once the count is large.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    nn_reference_calls: std::cell::Cell<u64>,
    /// #563: levels [`Self::nn_fill`] computed, the cost the unit tests pin.
    #[cfg(test)]
    nn_levels: std::cell::Cell<u64>,
    /// Cached [`incremental_saturate_enabled`] (#288).
    incremental_saturate: bool,
    /// Nodes a full pass would visit again on the next `saturate` call and an
    /// incremental one must therefore dirty (#288), deduplicated by
    /// `deferred_seen`: nodes a rule skipped as blocked, and nodes next to a
    /// mutation that the current scan had already passed. Each `StableMark`
    /// stores a copy.
    deferred: Vec<NodeId>,
    deferred_seen: Vec<bool>,
    /// Where `saturate` is (#288); see [`ScanPhase`].
    scan_phase: ScanPhase,
    /// Declared inverse pairs: `(r, s)` means an `InverseObjectProperties(r, s)`
    /// axiom in the source ontology. Stored symmetrically (both `(r, s)` and
    /// `(s, r)` are pushed) to match `inverse_pairs_set`'s contents. Retained
    /// for declaration-order iteration; lookups go through `inverse_pairs_set`
    /// (Phase 3b — the pizza-era "0-3 pairs" linear-scan assumption was
    /// empirically wrong on SIO which has 84 inverse-pair declarations →
    /// ~168 Vec entries; see `docs/phase3b-fix-target.md`).
    inverse_pairs: Vec<(RoleId, RoleId)>,
    /// Phase 3b O(1) lookup mirror for `are_declared_inverses`. Parallel to
    /// `inverse_pairs`; populated by `declare_inverse_pair` (mirror write) and
    /// in every constructor that initialises `inverse_pairs`. Used by the hot
    /// path in `apply_max` (SIO flamegraph attributed 25.76% to the previous
    /// `Vec::iter().any()` linear scan). See `docs/phase3b-fix-target.md`.
    /// (Mirror invariant: `declare_inverse_pair` is the only writer of
    /// `inverse_pairs`; mirror writes here keep the two structures in
    /// sync. Add the mirror writes if a new writer ever lands.)
    inverse_pairs_set: HashSet<(RoleId, RoleId)>,
    /// NNF complement table: `body → nnf(¬body)`. Populated by the
    /// reasoner facade for every `body` appearing in a
    /// `Max(_, _, body)` expression, so `apply_choose` can branch
    /// on `C` vs `¬C` without ever needing to intern at tableau
    /// time. `ConceptPool` is logically frozen during the tableau.
    complements: HashMap<ConceptId, ConceptId>,
    /// Length-2 role chain axioms `r₁ ∘ r₂ ⊑ sup`. Populated by the
    /// reasoner facade from `SubObjectPropertyOf::Chain` axioms (with
    /// length 2, named roles only) and from `TransitiveRole(r)` lowered
    /// as `(r, r, r)`. The [`apply_role_chains`] rule walks two
    /// consecutive named-role edges and adds the implied `sup` edge.
    chains: Vec<(Role, Role, Role)>,
    /// Roles declared `AsymmetricObjectProperty`. The
    /// [`apply_role_axioms`] rule flags `⊥` at any node that has both
    /// an outgoing `r`-edge and an incoming `r`-edge to/from the same
    /// neighbour (i.e. both `node —r→ x` and `x —r→ node`).
    asymmetric_roles: Vec<RoleId>,
    /// Pairs of roles declared mutually disjoint (decomposed from
    /// `DisjointObjectProperties` n-ary axioms). The
    /// [`apply_role_axioms`] rule flags `⊥` when a node has a view of
    /// `r` and a view of `s` to the same neighbour (signed roles, #534).
    disjoint_role_pairs: Vec<(Role, Role)>,
    graph: CompletionGraph,
    trail: TableauTrail,
    /// Optional wall-clock deadline. When set, [`crate::search`] checks
    /// it at every node and abandons the search (returning `None`) the
    /// moment it elapses. Lets a caller cap a single satisfiability
    /// probe without resorting to OS-thread cancellation. Inspected
    /// via [`Self::deadline_reached`].
    deadline: Option<std::time::Instant>,
    /// Set to `true` by [`crate::search`] the first time it notices
    /// `deadline` has elapsed. Sticky — callers read this *after*
    /// search returns to distinguish "depth-limited" from "timed out",
    /// and search itself reads it to stop open frames after a cut (#494;
    /// see [`Self::clear_deadline_hit`]).
    deadline_hit: bool,
    /// #475: set when the deterministic saturation ran out of iterations
    /// ([`Self::note_saturation_cap`]), never when it stopped for the deadline.
    /// Latched for the context's lifetime (one probe): not on the trail, not reset
    /// by backtracking or by [`Self::clear_deadline_hit`].
    saturation_stalled: bool,
    /// Stack of `branch_id`s currently in scope (outer-most first).
    /// a search frame (`crate::search`) pushes a fresh id when it enters a
    /// disjunction and pops it on the way out. Rules use the stack
    /// to tag derived labels' [`crate::DepSet`]s with the active
    /// branch decisions. Phase 4 DDB — see
    /// `docs/phase4-backjumping-plan.md`.
    active_branches: Vec<u32>,
    /// Monotonic counter handing out the next `branch_id`. Reset to
    /// zero per tableau run; lives as long as the context.
    next_branch_id: u32,
    /// Conflict-driven learned no-goods. Each entry says: at `node`,
    /// the disjunct `bad_disjunct` of an `Or` whose pool id is
    /// `or_label` was tried and failed with a clash whose deps —
    /// after subtracting the trying branch's own `my_id` — were
    /// `preconditions`. The implication: whenever `preconditions ⊆
    /// active_branches`, asserting `bad_disjunct` at `node` is known
    /// unsat under the current context, so a search frame (`crate::search`)
    /// skips it without paying for the checkpoint/recurse/rollback.
    ///
    /// Persists across rollbacks (that's the whole point — learning
    /// survives backtracking). Bounded by branch-failure events
    /// during one tableau run; rate-limited indirectly by the search
    /// depth cap. See `docs/perf-2026-05-24-new-server.md` §5.
    learned_nogoods: Vec<(NodeId, ConceptId, ConceptId, crate::graph::DepSet)>,
    /// CDBL Phase 1 (see `docs/cdbl-plan.md`): for each
    /// `branch_id` handed out by [`Self::push_branch`], the
    /// `(node, disjunct)` decision it represents — i.e. which
    /// disjunct concept was asserted at which node when the
    /// branch was opened. Lets a clash's `DepSet` (branch-ids) be
    /// translated into the *structural* set of disjunct concepts
    /// that jointly caused the clash, via
    /// [`Self::clash_decision_labels`]. Indexed by `branch_id`:
    /// `decision_labels[id]` is the decision for branch `id`, or
    /// `None` for branch ids that didn't record one (e.g. the
    /// ≤n choose-rule branch). Grows monotonically with
    /// `next_branch_id`; never shrinks (decisions are run-scoped
    /// facts, like `learned_nogoods`).
    decision_labels: Vec<Option<(NodeId, ConceptId)>>,
    /// Concrete-domain solver (P3): `ClassId → CardRange` for the synthetic
    /// `DKey` filler classes, supplied by the reasoner (which has the
    /// vocabulary the tableau lacks). Empty ⇒ the concrete-domain clash is
    /// inert. Read by `concrete_domain_clash` (an additive, refute-only clash
    /// over a node's data `∃/∀/≥n/≤n` labels) and by the `apply_min`/`apply_max`
    /// suppression guard (object-cardinality expansion is skipped for these
    /// fillers — the counting is done by `card_sat`, and expanding a large
    /// `≥n` over a `DKey` would not terminate).
    dkey_ranges: HashMap<ClassId, owl_dl_datatypes::CardRange>,
    /// #327: the `TBox` role rules whose target is a `DKey`, i.e. the told data `∀`s
    /// that absorption moved off the node label: unguarded ones (`⊤ ⊑ ∀p.D`) by
    /// role, guarded ones (`G ⊑ ∀p.D`) by guard. Built by [`Self::set_dkey_ranges`]
    /// so `concrete_domain_clash` never scans the full rule list.
    dkey_unguarded_rules: HashMap<RoleId, Vec<ConceptId>>,
    /// #722 stage 3b: the range map holds a non-`Top` string key (`Set` or `Lang`), so
    /// [`Self::string_value_clash`] can clash. False ⇒ that check returns at once.
    str_value_keys: bool,
    /// #767: skip integer value checks unless integer enumerations occur.
    int_value_keys: bool,
    dkey_guarded_rules: HashMap<ClassId, Vec<(RoleId, ConceptId)>>,
    /// #645: the named roles with a told data `∀` (a role rule: a data range or an
    /// absorbed `G ⊑ ∀p.D`). An unqualified `≥n r` / `∃r.⊤` meets a data filter at a
    /// node only through such a rule on `r` or a super-role, or through a data `∀`
    /// label on the node itself, which the pre-filter checks separately. Built by
    /// [`Self::set_dkey_ranges`] from the rule loop it already runs (it is called per
    /// tableau, so no pool scan); the pre-filter reads it in O(1).
    dkey_roles: HashSet<RoleId>,
    /// The role rules that read an edge from its target, if there are data ranges. For
    /// [`crate::apply_data_min_role_rules`]; built with `dkey_roles`.
    value_role_rules: Vec<owl_dl_core::RoleRule>,
    /// The role rules that give an edge's target a `¬G` or `⊥`, if there are data ranges:
    /// absorption writes `X ⊓ ∃d.K ⊑ ⊥` as `X ⊑ ∀d.¬K` in this form. For
    /// `data_min_filter_clash`; built with `dkey_roles`.
    value_filter_rules: Vec<owl_dl_core::RoleRule>,
    /// Anywhere (pairwise) blocking toggle. When `true`, [`Self::is_blocked`]
    /// scopes the pair-blocking candidate `x'` to ANY earlier-created
    /// non-excluded node instead of only tree-ancestors of `y`. Cached once at
    /// construction from `RUSTDL_ANYWHERE_BLOCKING` (default `false`) so the
    /// hot `is_blocked` path pays no per-call env read. See
    /// `docs/superpowers/plans/2026-06-15-anywhere-pairwise-blocking.md`.
    anywhere_blocking: bool,
    /// #664: pair-blocking requires the parents' labels to be EQUAL, not a subset
    /// ([`tableau_parent_eq_block_enabled`], cached at construction).
    parent_eq_blocking: bool,
    /// #664 v5: generation waits for an open disjunction at the node or its parent, in
    /// the blocking regime (`RUSTDL_TABLEAU_GENERATE_LAST`, cached).
    generate_last: bool,
    /// #712: a pair block was returned in a context with unencoded role chains
    /// ([`Self::note_block`]). A `Sat` of this context is then counted in
    /// [`unencoded_chain_block_sats`].
    unencoded_chain_block: std::cell::Cell<bool>,
    /// #712: whether the chain-`sup` edge filter may run ([`Self::set_chain_edge_filter`]).
    /// Off by default (fail closed): only the reasoner's query-context builder turns it on.
    chain_edge_filter: bool,
    /// #664 v5: the blocking regime and the parent-edge relevance sets, set by
    /// [`Self::set_blocking_profile`] or built on first use (`regime.rs`).
    block_regime: std::cell::OnceCell<regime::ContextRegime>,
    /// #671 PR 4: the prepared `TBox` is the automaton encoding (every `∀` over a non-simple
    /// role is a state run), set by [`Self::set_nonsimple`] before the blocking profile.
    nonsimple: Option<std::sync::Arc<NonSimpleRoles>>,
    /// #671 PR 4: the caller hands this context an unencoded `∀` or `≤` over a non-simple
    /// role ([`Self::mark_unencoded_reader`]), whatever its pool position.
    unencoded_reader: bool,
    /// `RUSTDL_NOMINAL_BLOCK_GUARD`, cached (#361/#362).
    nominal_block_guard: bool,
    /// `RUSTDL_NN_CASCADE`, cached (#555).
    nn_cascade: bool,
    /// `RUSTDL_NOMINAL_MERGE_FIRST`, cached (#460).
    nominal_merge_first: bool,
    /// `RUSTDL_NOMINAL_DISJUNCTION_WAIT`, cached (#473).
    nominal_disjunction_wait: bool,
    /// `RUSTDL_NOMINAL_MERGE_PRUNE`, cached (#474).
    nominal_merge_prune: bool,
    /// `RUSTDL_MAX_ZERO_FORALL`, cached (#485).
    max_zero_forall: bool,
    /// `RUSTDL_MERGE_EXACT_DEPS`, cached (#370).
    merge_exact_deps: bool,
    /// Memoised transitive told-subsumer closure over **atomic** classes:
    /// `trigger ClassId → sorted atomic-super ConceptIds` reachable through
    /// chains of `ConceptRule`s whose conclusion is itself `Atomic(_)`. Built
    /// lazily once from [`Self::tbox`]. Used by [`apply_min`](crate::rules::apply_min)
    /// so that a `≥n R.C` count recognises an existing `R`-neighbour carrying a
    /// told *sub*class of `C` as a witness — preventing a redundant successor
    /// that would otherwise make a `≤m R.D` (with `C ⊑ D`) spuriously clash
    /// (inverse-role + qualified-cardinality soundness fix).
    told_super_closure: std::cell::OnceCell<HashMap<owl_dl_core::ClassId, Vec<ConceptId>>>,
    /// Per-rule call counters, populated under `cfg(feature =
    /// "counters")`. Dumped to stderr in `Drop` when
    /// `RUSTDL_COUNTERS=1`. Zero cost in non-counter builds (field
    /// is omitted from the struct).
    #[cfg(feature = "counters")]
    counters: crate::counters::RuleCounters,
    /// Adaptive early-abandon accounting for the **main tableau** search
    /// (`RUSTDL_TABLEAU_EARLY_ABANDON`, default ON since 0.4.14 — the reasoner facade owns
    /// the flag and calls [`Self::enable_early_abandon`]). `None` ⇒ every hook is
    /// one `Option` discriminant test and the search behaves exactly as before,
    /// so the flag-OFF path is byte-identical by construction.
    early_abandon: Option<EarlyAbandon>,
    /// #510 (C): how many times [`crate::search`] bottomed out at its depth cap
    /// (`max_depth == 0`) on this probe, counted whether or not early abandon is
    /// armed. Report-only: nothing in the search reads it, so it changes no path.
    /// The reasoner reads it after a cut to say whether the decision-depth limit
    /// was hit before a deadline or the node cap ended the probe.
    depth_cap_hits: u64,
}

/// Per-probe accounting behind the main tableau's adaptive early-abandon.
///
/// **What it is for.** `docs/2026-08-03-constant-audit.md` §4 measured
/// `MAX_SEARCH_DEPTH = 256` binding on 27 of the 33 ORE ontologies that reach the
/// main tableau, with **zero** headroom on every one, and a *fixed lower* cap
/// recovering three DNFs while making two completers ~14× faster with
/// byte-identical answers. `docs/2026-08-03-tableau-iterative-deepening.md` then
/// established, from the classify banner, that the whole 14× is time spent on
/// probes that reach **no verdict at either depth** — the saving is *giving up
/// sooner*, which is why iterative deepening (verdict-monotone by construction)
/// could not capture any of it. A fixed lower cap is the wrong instrument too:
/// `ore_ont_3281` is made two orders of magnitude worse by it (10.3 M `search`
/// entries), so no single constant is right.
///
/// **The criterion: total depth-cap bottom-outs — `depth0 >= cap_hit_limit`.**
/// A bottom-out is the direct evidence that the search is below what *this* cap
/// can close: the frame receiving a `DepthLimit` child cannot return
/// `Unsat(combined)` and must itself report `DepthLimit`, unless some *sibling*
/// yields a `Sat` or a back-jumping `Unsat`. Accumulating `cap_hit_limit` of them
/// says the probe is grinding through a subtree it cannot close at this cap.
///
/// Why that separates *"will not conclude"* from *"needs more depth"*: more depth
/// is measured **not** to be the missing ingredient on this population. The audit
/// read `ore_ont_10019`'s genuine depth requirement off two independent arms (459
/// at cap 512, 460 at cap 2048) and it **still DNFs** with the cap effectively
/// removed; and iterative deepening — the instrument that hands a probe more
/// depth — was built and measured a null on all five of the audit's cases
/// (`docs/2026-08-03-tableau-iterative-deepening.md` §5). A probe that has
/// bottomed out `cap_hit_limit` times is in the regime this cap cannot serve, and
/// raising the cap has been refuted as the answer.
///
/// **A "no progress" shape was tried FIRST and is refuted by its own calibration
/// data** — recorded here because it is the shape the wedge's `is_diverging`
/// suggests and the obvious thing to reach for again. Abandoning on a *run* of cap
/// hits reset by any definite child verdict never fires on the very ontologies the
/// audit names: `ore_ont_2826`'s doomed probes interleave 229 definite verdicts
/// into 1 074 trials with a longest run of **2**, and `ore_ont_13545`'s interleave
/// 242 into 2 570 with a longest run of **32**. These probes look locally
/// productive throughout and still reach no verdict, so "consecutive" measures the
/// wrong statistic here — the same conclusion the wedge write-up reached about a
/// consecutive-miss counter, re-established on this engine.
///
/// **Soundness.** Abandoning yields [`crate::SearchVerdict::DepthLimit`], which
/// the reasoner maps to `Ok(None)`. Exactly as for a depth-cap `DepthLimit` and
/// for `NodeCap`, a cap-driven non-verdict can only **suppress** an `Unsat` and
/// can never manufacture one, so **FP=0 is untouched in both directions**; the
/// exposure is purely completeness (a MISS), which is what the corpus MISSED net
/// measures.
#[derive(Debug, Clone)]
struct EarlyAbandon {
    /// Abandon once `depth0` reaches this. `0` disables the cut while leaving the
    /// accounting — and therefore the telemetry — live; that is the arm the
    /// constant was calibrated on.
    cap_hit_limit: u64,
    /// Depth-cap entries since the last definite verdict. **Telemetry only** —
    /// the refuted "no progress" statistic, kept observable so the refutation
    /// stays checkable rather than becoming folklore.
    stall_run: u64,
    /// High-water mark of `stall_run` over the probe (telemetry).
    max_stall_run: u64,
    /// Total depth-cap (`max_depth == 0`) entries over the probe — the criterion.
    depth0: u64,
    /// Branch-option trials over the probe (telemetry).
    trials: u64,
    /// Trials that returned a definite (`Unsat`/`Sat`) verdict (telemetry).
    definite: u64,
    /// Latched once the criterion fires, so the cut is self-sustaining and the
    /// whole DFS unwinds instead of re-deciding at every frame.
    abandoned: bool,
}

impl<'pool> TableauContext<'pool, 'static, 'static> {
    /// Build a context with no `TBox` and no role hierarchy. Useful
    /// for testing individual rules and for concept-only
    /// satisfiability.
    #[must_use]
    pub fn new(pool: &'pool ConceptPool) -> Self {
        Self {
            pool,
            tbox: None,
            hierarchy: None,
            signed_roles: signed_role_edges_enabled(),
            chain_middle: chain_middle_enabled(),
            forall_first: forall_first_enabled(),
            tree_sticky: tree_sticky_branching_enabled(),
            max_first: max_first_enabled(),
            top_filler: top_filler_enabled(),
            last_decision_root: u32::MAX,
            blocked_memo: std::cell::Cell::new((NodeId::new(0), u64::MAX, false)),
            proj_memo: std::cell::RefCell::new(HashMap::new()),
            indirect_memo: std::cell::RefCell::new(IndirectMemo::default()),
            block_refused: std::cell::Cell::new(false),
            nn_memo: std::cell::RefCell::new((u64::MAX, HashMap::new())),
            nominal_label_at: None,
            complement_targets: HashSet::new(),
            nn_reference_calls: std::cell::Cell::new(0),
            #[cfg(test)]
            nn_levels: std::cell::Cell::new(0),
            incremental_saturate: incremental_saturate_enabled(),
            deferred: Vec::new(),
            deferred_seen: Vec::new(),
            scan_phase: ScanPhase::Idle,
            inverse_pairs: Vec::new(),
            inverse_pairs_set: HashSet::new(),
            complements: HashMap::new(),
            chains: Vec::new(),
            asymmetric_roles: Vec::new(),
            disjoint_role_pairs: Vec::new(),
            graph: CompletionGraph::with_block_index(anywhere_blocking_enabled()),
            trail: TableauTrail::new(),
            deadline: None,
            deadline_hit: false,
            saturation_stalled: false,
            active_branches: Vec::new(),
            next_branch_id: 0,
            learned_nogoods: Vec::new(),
            decision_labels: Vec::new(),
            dkey_ranges: HashMap::new(),
            dkey_unguarded_rules: HashMap::new(),
            str_value_keys: false,
            int_value_keys: false,
            dkey_guarded_rules: HashMap::new(),
            dkey_roles: HashSet::new(),
            value_role_rules: Vec::new(),
            value_filter_rules: Vec::new(),
            anywhere_blocking: anywhere_blocking_enabled(),
            parent_eq_blocking: tableau_parent_eq_block_enabled(),
            generate_last: tableau_generate_last_enabled(),
            unencoded_chain_block: std::cell::Cell::new(false),
            chain_edge_filter: false,
            block_regime: std::cell::OnceCell::new(),
            nonsimple: None,
            unencoded_reader: false,
            nominal_block_guard: nominal_block_guard_enabled(),
            nn_cascade: nn_cascade_enabled(),
            nominal_merge_first: nominal_merge_first_enabled(),
            nominal_disjunction_wait: nominal_disjunction_wait_enabled(),
            nominal_merge_prune: nominal_merge_prune_enabled(),
            max_zero_forall: max_zero_forall_enabled(),
            merge_exact_deps: merge_exact_deps_enabled(),
            told_super_closure: std::cell::OnceCell::new(),
            #[cfg(feature = "counters")]
            counters: crate::counters::RuleCounters::default(),
            early_abandon: None,
            depth_cap_hits: 0,
        }
    }
}

impl<'pool, 'tbox> TableauContext<'pool, 'tbox, 'static> {
    /// Build a context that applies the rules from `tbox` during
    /// saturation, with no role hierarchy.
    #[must_use]
    pub fn with_tbox(pool: &'pool ConceptPool, tbox: &'tbox AbsorbedTBox) -> Self {
        Self {
            pool,
            tbox: Some(tbox),
            hierarchy: None,
            signed_roles: signed_role_edges_enabled(),
            chain_middle: chain_middle_enabled(),
            forall_first: forall_first_enabled(),
            tree_sticky: tree_sticky_branching_enabled(),
            max_first: max_first_enabled(),
            top_filler: top_filler_enabled(),
            last_decision_root: u32::MAX,
            blocked_memo: std::cell::Cell::new((NodeId::new(0), u64::MAX, false)),
            proj_memo: std::cell::RefCell::new(HashMap::new()),
            indirect_memo: std::cell::RefCell::new(IndirectMemo::default()),
            block_refused: std::cell::Cell::new(false),
            nn_memo: std::cell::RefCell::new((u64::MAX, HashMap::new())),
            nominal_label_at: None,
            complement_targets: HashSet::new(),
            nn_reference_calls: std::cell::Cell::new(0),
            #[cfg(test)]
            nn_levels: std::cell::Cell::new(0),
            incremental_saturate: incremental_saturate_enabled(),
            deferred: Vec::new(),
            deferred_seen: Vec::new(),
            scan_phase: ScanPhase::Idle,
            inverse_pairs: Vec::new(),
            inverse_pairs_set: HashSet::new(),
            complements: HashMap::new(),
            chains: Vec::new(),
            asymmetric_roles: Vec::new(),
            disjoint_role_pairs: Vec::new(),
            graph: CompletionGraph::with_block_index(anywhere_blocking_enabled()),
            trail: TableauTrail::new(),
            deadline: None,
            deadline_hit: false,
            saturation_stalled: false,
            active_branches: Vec::new(),
            next_branch_id: 0,
            learned_nogoods: Vec::new(),
            decision_labels: Vec::new(),
            dkey_ranges: HashMap::new(),
            dkey_unguarded_rules: HashMap::new(),
            str_value_keys: false,
            int_value_keys: false,
            dkey_guarded_rules: HashMap::new(),
            dkey_roles: HashSet::new(),
            value_role_rules: Vec::new(),
            value_filter_rules: Vec::new(),
            anywhere_blocking: anywhere_blocking_enabled(),
            parent_eq_blocking: tableau_parent_eq_block_enabled(),
            generate_last: tableau_generate_last_enabled(),
            unencoded_chain_block: std::cell::Cell::new(false),
            chain_edge_filter: false,
            block_regime: std::cell::OnceCell::new(),
            nonsimple: None,
            unencoded_reader: false,
            nominal_block_guard: nominal_block_guard_enabled(),
            nn_cascade: nn_cascade_enabled(),
            nominal_merge_first: nominal_merge_first_enabled(),
            nominal_disjunction_wait: nominal_disjunction_wait_enabled(),
            nominal_merge_prune: nominal_merge_prune_enabled(),
            max_zero_forall: max_zero_forall_enabled(),
            merge_exact_deps: merge_exact_deps_enabled(),
            told_super_closure: std::cell::OnceCell::new(),
            #[cfg(feature = "counters")]
            counters: crate::counters::RuleCounters::default(),
            early_abandon: None,
            depth_cap_hits: 0,
        }
    }
}

impl<'pool, 'tbox, 'hier> TableauContext<'pool, 'tbox, 'hier> {
    /// Build a context with both a `TBox` and a role hierarchy.
    /// The hierarchy is consulted when matching edge roles against
    /// roles mentioned in `∀` / `∃` / `RoleRule` labels.
    #[must_use]
    pub fn with_tbox_and_hierarchy(
        pool: &'pool ConceptPool,
        tbox: &'tbox AbsorbedTBox,
        hierarchy: &'hier RoleHierarchy,
    ) -> Self {
        Self {
            pool,
            tbox: Some(tbox),
            hierarchy: Some(hierarchy),
            signed_roles: signed_role_edges_enabled(),
            chain_middle: chain_middle_enabled(),
            forall_first: forall_first_enabled(),
            tree_sticky: tree_sticky_branching_enabled(),
            max_first: max_first_enabled(),
            top_filler: top_filler_enabled(),
            last_decision_root: u32::MAX,
            blocked_memo: std::cell::Cell::new((NodeId::new(0), u64::MAX, false)),
            proj_memo: std::cell::RefCell::new(HashMap::new()),
            indirect_memo: std::cell::RefCell::new(IndirectMemo::default()),
            block_refused: std::cell::Cell::new(false),
            nn_memo: std::cell::RefCell::new((u64::MAX, HashMap::new())),
            nominal_label_at: None,
            complement_targets: HashSet::new(),
            nn_reference_calls: std::cell::Cell::new(0),
            #[cfg(test)]
            nn_levels: std::cell::Cell::new(0),
            incremental_saturate: incremental_saturate_enabled(),
            deferred: Vec::new(),
            deferred_seen: Vec::new(),
            scan_phase: ScanPhase::Idle,
            inverse_pairs: Vec::new(),
            inverse_pairs_set: HashSet::new(),
            complements: HashMap::new(),
            chains: Vec::new(),
            asymmetric_roles: Vec::new(),
            disjoint_role_pairs: Vec::new(),
            graph: CompletionGraph::with_block_index(anywhere_blocking_enabled()),
            trail: TableauTrail::new(),
            deadline: None,
            deadline_hit: false,
            saturation_stalled: false,
            active_branches: Vec::new(),
            next_branch_id: 0,
            learned_nogoods: Vec::new(),
            decision_labels: Vec::new(),
            dkey_ranges: HashMap::new(),
            dkey_unguarded_rules: HashMap::new(),
            str_value_keys: false,
            int_value_keys: false,
            dkey_guarded_rules: HashMap::new(),
            dkey_roles: HashSet::new(),
            value_role_rules: Vec::new(),
            value_filter_rules: Vec::new(),
            anywhere_blocking: anywhere_blocking_enabled(),
            parent_eq_blocking: tableau_parent_eq_block_enabled(),
            generate_last: tableau_generate_last_enabled(),
            unencoded_chain_block: std::cell::Cell::new(false),
            chain_edge_filter: false,
            block_regime: std::cell::OnceCell::new(),
            nonsimple: None,
            unencoded_reader: false,
            nominal_block_guard: nominal_block_guard_enabled(),
            nn_cascade: nn_cascade_enabled(),
            nominal_merge_first: nominal_merge_first_enabled(),
            nominal_disjunction_wait: nominal_disjunction_wait_enabled(),
            nominal_merge_prune: nominal_merge_prune_enabled(),
            max_zero_forall: max_zero_forall_enabled(),
            merge_exact_deps: merge_exact_deps_enabled(),
            told_super_closure: std::cell::OnceCell::new(),
            #[cfg(feature = "counters")]
            counters: crate::counters::RuleCounters::default(),
            early_abandon: None,
            depth_cap_hits: 0,
        }
    }

    /// Supply the concrete-domain solver's `ClassId → CardRange` side-map
    /// (built by the reasoner where the vocabulary is available). Enables the
    /// additive `concrete_domain_clash` check + the `apply_min`/`apply_max`
    /// suppression guard for `DKey` fillers. Empty (the default) ⇒ inert.
    pub fn set_dkey_ranges(
        &mut self,
        ranges: HashMap<ClassId, owl_dl_datatypes::CardRange>,
    ) -> &mut Self {
        self.dkey_ranges = ranges;
        self.int_value_keys = owl_dl_datatypes::integer_enum_clash_enabled()
            && self
                .dkey_ranges
                .values()
                .any(|r| matches!(r, owl_dl_datatypes::CardRange::IntSet(_)));
        // `RUSTDL_STRING_LANG_COUNT=0` also turns the per-node check off, so it reverts
        // to stage 2 (no conjunction check, `Set`-only keys included).
        self.str_value_keys = owl_dl_datatypes::string_lang_count_enabled()
            && self
                .dkey_ranges
                .values()
                .any(|r| matches!(r, owl_dl_datatypes::CardRange::Str(s) if s.is_proper()));
        // #563: the NN guard skips a `≤` with a datatype-key body.
        self.invalidate_nn_memo();
        self.dkey_unguarded_rules.clear();
        self.dkey_guarded_rules.clear();
        self.dkey_roles.clear();
        self.value_role_rules.clear();
        self.value_filter_rules.clear();
        if let Some(t) = self.tbox.filter(|_| !self.dkey_ranges.is_empty()) {
            let backward = t.role_rules.iter().filter(|r| r.role.is_inverse());
            self.value_role_rules.extend(backward.copied());
            let filters = t.role_rules.iter().filter(|r| {
                let target = self.pool.get(r.target_label);
                !r.role.is_inverse() && matches!(target, ConceptExpr::Bot | ConceptExpr::Not(_))
            });
            self.value_filter_rules.extend(filters.copied());
        }
        if let Some(tbox) = self.tbox {
            for rule in &tbox.role_rules {
                let Role::Named(rid) = rule.role else {
                    continue;
                };
                if self.dkey_range_of(rule.target_label).is_none() {
                    continue;
                }
                self.dkey_roles.insert(rid);
                match rule.guard {
                    None => self
                        .dkey_unguarded_rules
                        .entry(rid)
                        .or_default()
                        .push(rule.target_label),
                    Some(g) => self
                        .dkey_guarded_rules
                        .entry(g)
                        .or_default()
                        .push((rid, rule.target_label)),
                }
            }
        }
        self
    }

    /// The decoded range of a filler concept iff it is a synthetic `DKey`
    /// class in the side-map (i.e. an atomic class whose `ClassId` was
    /// registered as a data range). `None` for ordinary concepts — used to
    /// distinguish data restrictions from object restrictions in the tableau,
    /// which has no IRIs.
    pub(crate) fn dkey_range_of(&self, filler: ConceptId) -> Option<&owl_dl_datatypes::CardRange> {
        if self.dkey_ranges.is_empty() {
            return None;
        }
        match self.pool.get(filler) {
            ConceptExpr::Atomic(c) => self.dkey_ranges.get(c),
            _ => None,
        }
    }

    /// Cap the search at a wall-clock instant. The driver in
    /// [`crate::search`] consults it on every expansion and bails out
    /// (returning `None`) the moment the deadline has passed. Use this
    /// to bound per-pair tableau time in higher-level classifiers
    /// without resorting to OS-thread cancellation.
    pub fn set_deadline(&mut self, deadline: std::time::Instant) -> &mut Self {
        self.deadline = Some(deadline);
        self
    }

    /// Force the anywhere-blocking toggle, overriding the
    /// `RUSTDL_ANYWHERE_BLOCKING`-derived default cached at construction. Lets
    /// callers/tests select the blocking strategy explicitly without depending
    /// on process-global environment (which is racy under parallel tests).
    pub fn set_anywhere_blocking(&mut self, on: bool) -> &mut Self {
        self.anywhere_blocking = on;
        // The blocking mode is not on the trail, so drop any memoised answer
        // computed under the other mode (#288).
        self.blocked_memo.set((NodeId::new(0), u64::MAX, false));
        // #664: the indirect-blocking memo too (keyed by generation, which this does
        // not bump).
        *self.indirect_memo.borrow_mut() = IndirectMemo::default();
        self.invalidate_nn_memo();
        // Keep the graph's index-maintenance flag in lockstep and (re)build the
        // index from the current arena so a flip after node creation is still
        // correct — used by tests that toggle the mode on a populated context.
        self.graph.set_block_index_enabled(on);
        self
    }

    /// Whether anywhere (pairwise) blocking is active for this context.
    #[must_use]
    pub fn anywhere_blocking(&self) -> bool {
        self.anywhere_blocking
    }

    /// True iff a previously-set deadline was observed elapsed during
    /// the search. Sticky once set. Read this *after* [`crate::search`]
    /// returns to disambiguate "depth limit reached" from "deadline
    /// hit".
    #[must_use]
    pub fn deadline_reached(&self) -> bool {
        self.deadline_hit
    }

    /// Clear the sticky [`Self::deadline_reached`] flag.
    ///
    /// Only for a caller that runs [`crate::search`] **more than once** on one
    /// context under **different** deadlines — today that is the main-tableau
    /// iterative-deepening driver, whose shallow levels each carry a small
    /// sub-deadline while the final level carries the caller's own. Without
    /// this the shallow level's elapsed sub-deadline would stick, and the final
    /// level's genuine depth-cap `DepthLimit` would be misreported as a
    /// deadline cut. Those two are NOT interchangeable at the reasoner's
    /// mapping site: a deadline `DepthLimit` becomes `Ok(None)` while a
    /// depth-cap `DepthLimit` becomes `Err(NoVerdict)`, and
    /// `classify_internal_with_timeout` propagates that `Err` with `?`.
    ///
    /// Cannot affect soundness: the flag can never turn an inconclusive verdict into
    /// `Sat` or `Unsat`. Callers read it to disambiguate two inconclusive verdicts,
    /// and since #494 [`crate::search`] also reads it to stop trying options once a
    /// cut has landed, which only ever yields `DepthLimit`. That makes it a
    /// precondition, not just reporting: [`Self::set_deadline`] does not clear the
    /// flag, so a caller that searches again under a later deadline must clear it
    /// first, or the stale flag stops the next search at its first depth-cap
    /// `DepthLimit` (a debug assertion in `search` catches this).
    pub fn clear_deadline_hit(&mut self) -> &mut Self {
        self.deadline_hit = false;
        self
    }

    /// #475: record that [`crate::saturate`] ran out of iterations
    /// (`RUSTDL_TABLEAU_SATURATE_ITERS`) without reaching a fixpoint or a clash.
    ///
    /// Called only at the saturation loop's iteration-cap exit, never at its
    /// deadline exits: both return [`crate::SaturationResult::Stalled`], and the search
    /// maps both to `DepthLimit`, but only the cap is the bug signal #449 surfaces (a
    /// livelock, #437). A deadline that fires mid-saturation is an ordinary cut.
    pub fn note_saturation_cap(&mut self) {
        self.saturation_stalled = true;
    }

    /// #475: whether the deterministic saturation ran out of iterations anywhere in
    /// this probe (see [`Self::note_saturation_cap`]). Read after [`crate::search`]
    /// returns. A reporting channel only: it cannot change a verdict.
    #[must_use]
    pub fn saturation_stalled(&self) -> bool {
        self.saturation_stalled
    }

    /// Arm the adaptive early-abandon on this probe with the given depth-cap-hit
    /// limit (see [`EarlyAbandon`]). `0` leaves the accounting live but never cuts
    /// — the telemetry-only arm the limit was calibrated on.
    ///
    /// Called by the reasoner facade only when `RUSTDL_TABLEAU_EARLY_ABANDON=1`;
    /// an unarmed context is byte-identical to the pre-change search.
    pub fn enable_early_abandon(&mut self, cap_hit_limit: u64) -> &mut Self {
        self.early_abandon = Some(EarlyAbandon {
            cap_hit_limit,
            stall_run: 0,
            max_stall_run: 0,
            depth0: 0,
            trials: 0,
            definite: 0,
            abandoned: false,
        });
        self
    }

    /// #510 (C): how many times the search bottomed out at its depth cap on this
    /// probe (see the `depth_cap_hits` field). Nothing in the search reads it; the
    /// reasoner reads it after the probe (and #510 (2b)'s instance retry keys on it).
    #[must_use]
    pub fn depth_cap_hits(&self) -> u64 {
        self.depth_cap_hits
    }

    /// #510 (C): forget the depth-cap hits counted so far. Iterative deepening
    /// calls it before its final level, the only one whose cap is at least
    /// `MAX_SEARCH_DEPTH`; the shallow levels' bottom-outs are not hits of that limit.
    /// It is NOT called when the loop ends before the final level (a non-final
    /// `NodeCap`, or the caller's deadline after a shallow level), so there the count
    /// still holds shallow hits (documented in `bounded-probe-depth-cap.md`); on the
    /// single `instance` query that can trigger #510 (2b)'s deep retry, which is sound.
    pub fn reset_depth_cap_hits(&mut self) -> &mut Self {
        self.depth_cap_hits = 0;
        self
    }

    /// True once the early-abandon criterion has fired on this probe. Latched,
    /// so the whole DFS unwinds. Always `false` when unarmed.
    #[must_use]
    pub fn early_abandoned(&self) -> bool {
        self.early_abandon.as_ref().is_some_and(|e| e.abandoned)
    }

    /// Record that [`crate::search`] bottomed out at the depth cap
    /// (`max_depth == 0`) — the harm this lever exists to bound. Deliberately
    /// NOT called for a deadline cut: the two exits share a `DepthLimit` verdict
    /// but only the cap one is evidence that the probe is thrashing at depth (the
    /// constant audit's split `search_depth0`/`search_deadline0` counters made
    /// exactly this distinction, and merging them would have read a deadline as a
    /// cap hit).
    /// This is also where the cut fires: latching at the source of the harm means
    /// the `cap_hit_limit`-th bottom-out abandons immediately, and every
    /// `crate::search` entry from then on returns `DepthLimit` so the DFS unwinds.
    pub fn note_depth_cap_hit(&mut self) {
        // #510 (C): counted unconditionally, before the early-abandon accounting,
        // so an unarmed probe (`RUSTDL_TABLEAU_EARLY_ABANDON=0`) counts too.
        self.depth_cap_hits += 1;
        if let Some(e) = self.early_abandon.as_mut() {
            e.depth0 += 1;
            e.stall_run += 1;
            e.max_stall_run = e.max_stall_run.max(e.stall_run);
            if e.cap_hit_limit > 0 && e.depth0 >= e.cap_hit_limit {
                e.abandoned = true;
            }
        }
    }

    /// Record the outcome of one branch-option trial and return `true` iff the
    /// probe has been abandoned (so the caller stops trying siblings).
    ///
    /// `definite` (the child returned `Unsat`/`Sat`/`NodeCap`) resets the
    /// `stall_run` telemetry only; the criterion itself is cumulative and lives in
    /// [`Self::note_depth_cap_hit`] — see [`EarlyAbandon`] for why the
    /// reset-on-progress variant was refuted by measurement.
    pub fn note_branch_trial(&mut self, definite: bool) -> bool {
        let Some(e) = self.early_abandon.as_mut() else {
            return false;
        };
        e.trials += 1;
        if definite {
            e.definite += 1;
            e.stall_run = 0;
        }
        e.abandoned
    }

    /// `(trials, definite, depth0, max_stall_run, abandoned)` — the early-abandon
    /// telemetry for this probe, or `None` when unarmed. Diagnostic only.
    #[must_use]
    pub fn early_abandon_stats(&self) -> Option<(u64, u64, u64, u64, bool)> {
        self.early_abandon
            .as_ref()
            .map(|e| (e.trials, e.definite, e.depth0, e.max_stall_run, e.abandoned))
    }

    /// Allocate the next fresh `branch_id` and push it onto the
    /// active-branches stack. Returns the freshly issued id.
    /// `Frame::or` and `Frame::merge` call this on entry; `Frame::finish`
    /// calls [`Self::pop_branch`] on exit.
    #[doc(hidden)]
    pub fn push_branch(&mut self) -> u32 {
        let id = self.next_branch_id;
        self.next_branch_id = self.next_branch_id.checked_add(1).expect(
            "TableauContext: branch id counter overflowed u32 — \
             pathological search tree",
        );
        // Ids only grow and frames close in reverse order, so the active set
        // stays sorted, which the clash-dep unions rely on (#288).
        debug_assert!(
            self.active_branches.last().is_none_or(|&last| last < id),
            "active branch ids must stay sorted"
        );
        self.active_branches.push(id);
        id
    }

    /// Pop the most recently pushed `branch_id`. Must be paired with
    /// [`Self::push_branch`].
    #[doc(hidden)]
    pub fn pop_branch(&mut self) {
        self.active_branches.pop();
    }

    /// Snapshot of the currently active branch decisions, outer-most
    /// first. Used by rules that want to tag a derived label/edge's
    /// [`crate::DepSet`] with "everything currently in scope".
    #[must_use]
    pub fn active_branches(&self) -> &[u32] {
        &self.active_branches
    }

    /// Look up a conflict-driven no-good for `(node, or_label, disjunct)`.
    /// Returns `Some(preconditions)` if any learned entry's
    /// preconditions are a subset of the current `active_branches`,
    /// meaning the disjunct is known unsat in this context and
    /// a search frame (`crate::search`) can skip it. Returns `None` if no
    /// applicable no-good exists.
    #[doc(hidden)]
    pub fn nogood_blocks(
        &self,
        node: NodeId,
        or_label: ConceptId,
        disjunct: ConceptId,
    ) -> Option<&crate::graph::DepSet> {
        let active = self.active_branches.as_slice();
        for (n, ol, d, precond) in &self.learned_nogoods {
            if *n != node || *ol != or_label || *d != disjunct {
                continue;
            }
            if precond.iter().all(|p| active.contains(p)) {
                return Some(precond);
            }
        }
        None
    }

    /// Record a conflict-driven no-good. Called by
    /// a search frame (`crate::search`) when a disjunct's failure carries
    /// `clash_deps` that include the trying branch's `my_id`; the
    /// stored `preconditions` are `clash_deps − {my_id}` (the
    /// ancestor branch decisions that the failure additionally
    /// depended on).
    #[doc(hidden)]
    pub fn record_nogood(
        &mut self,
        node: NodeId,
        or_label: ConceptId,
        disjunct: ConceptId,
        preconditions: crate::graph::DepSet,
    ) {
        self.learned_nogoods
            .push((node, or_label, disjunct, preconditions));
    }

    /// CDBL Phase 1: record that branch `branch_id` asserted
    /// disjunct concept `disjunct` at `node`. Called by
    /// a search frame (`crate::search`) just before it asserts each
    /// disjunct, so the latest entry for a branch id reflects the
    /// choice currently under trial. The `decision_labels` vector
    /// is indexed by branch id and grown on demand.
    #[doc(hidden)]
    pub fn record_decision(&mut self, branch_id: u32, node: NodeId, disjunct: ConceptId) {
        let idx = branch_id as usize;
        if idx >= self.decision_labels.len() {
            self.decision_labels.resize(idx + 1, None);
        }
        self.decision_labels[idx] = Some((node, disjunct));
    }

    /// CDBL Phase 1: translate a clash's `DepSet` (branch ids)
    /// into the structural set of disjunct concepts those
    /// branches chose. This is the transferable, label-keyed form
    /// of the run-local branch-id explanation — the basis for the
    /// sound label-set no-goods designed in `docs/cdbl-plan.md`.
    ///
    /// Branch ids with no recorded decision (e.g. the ≤n
    /// choose-rule branch) are skipped. The result is sorted +
    /// deduped so callers can use it as a canonical key.
    #[must_use]
    pub fn clash_decision_labels(&self, clash_deps: &[u32]) -> Vec<ConceptId> {
        let mut out: Vec<ConceptId> = clash_deps
            .iter()
            .filter_map(|&id| self.decision_labels.get(id as usize).copied().flatten())
            .map(|(_node, disjunct)| disjunct)
            .collect();
        out.sort_unstable_by_key(|c: &ConceptId| c.index());
        out.dedup();
        out
    }

    /// Read the [`crate::DepSet`] of label `c` on `node`, if present.
    /// Returns `None` when the label isn't currently in `L(node)`.
    #[must_use]
    pub fn label_deps_of(&self, node: NodeId, c: ConceptId) -> Option<&crate::graph::DepSet> {
        self.graph.node(node).deps_of_label(c)
    }

    /// Read the [`crate::DepSet`] of the first edge `node —role→ target`,
    /// if present.
    #[must_use]
    pub fn edge_deps_of(
        &self,
        node: NodeId,
        role: RoleId,
        target: NodeId,
    ) -> Option<&crate::graph::DepSet> {
        self.graph.node(node).deps_of_edge(role, target)
    }

    /// Internal: returns true iff a deadline is configured and `now`
    /// has reached it. Marks the sticky `deadline_hit` flag.
    #[doc(hidden)]
    pub fn check_deadline(&mut self) -> bool {
        if let Some(d) = self.deadline
            && std::time::Instant::now() >= d
        {
            self.deadline_hit = true;
            return true;
        }
        false
    }

    /// True once live node count exceeds [`crate::effective_max_nodes`]. Callers
    /// treat a resulting `NodeCap` verdict as a clean "no verdict" (sound
    /// under-approx).
    #[must_use]
    pub fn node_cap_exceeded(&self) -> bool {
        crate::effective_max_nodes().is_some_and(|cap| self.graph().len() > cap)
    }

    #[must_use]
    pub fn pool(&self) -> &ConceptPool {
        self.pool
    }

    #[must_use]
    pub fn tbox(&self) -> Option<&AbsorbedTBox> {
        self.tbox
    }

    /// True iff `node`'s label set entails the atomic filler `body` either
    /// directly (`body ∈ L(node)`) or through the told-subsumer closure (some
    /// `Atomic(C) ∈ L(node)` with `C ⊑* body` via atomic `ConceptRule`s).
    ///
    /// Soundness: an atomic `ConceptRule` (`trigger ClassId → Atomic super`) is
    /// an unconditional told subsumption, so a node carrying `C` is in every
    /// model also a `body` when `C ⊑* body`. Counting it as a `≥n R.body`
    /// witness therefore never over-counts; it only avoids generating a
    /// redundant successor that a later `≤m R.body` would clash on.
    #[must_use]
    pub fn node_entails_filler(&self, node: NodeId, body: ConceptId) -> bool {
        // #382: every node is in `⊤`.
        if self.top_filler_body(body) {
            return true;
        }
        let labels = &self.graph.node(node).labels;
        if labels.binary_search(&body).is_ok() {
            return true;
        }
        let closure = self
            .told_super_closure
            .get_or_init(|| self.build_told_super_closure());
        if closure.is_empty() {
            return false;
        }
        for &l in labels {
            if let owl_dl_core::ConceptExpr::Atomic(cls) = self.pool.get(l)
                && let Some(supers) = closure.get(cls)
                && supers.binary_search(&body).is_ok()
            {
                return true;
            }
        }
        false
    }

    /// Whether the named class `sub` is, or is told to be, a `sup`.
    pub(crate) fn told_class_of(&self, sub: ConceptId, sup: owl_dl_core::ClassId) -> bool {
        let owl_dl_core::ConceptExpr::Atomic(sub) = self.pool.get(sub) else {
            return false;
        };
        let is_sup = |&c: &ConceptId| matches!(self.pool.get(c), owl_dl_core::ConceptExpr::Atomic(id) if *id == sup);
        *sub == sup
            || self
                .told_super_closure
                .get_or_init(|| self.build_told_super_closure())
                .get(sub)
                .is_some_and(|supers| supers.iter().any(is_sup))
    }

    /// Build the transitive told-subsumer closure over atomic classes from the
    /// `TBox`'s atomic `ConceptRule`s. `trigger → sorted [atomic super ConceptId]`.
    fn build_told_super_closure(&self) -> HashMap<owl_dl_core::ClassId, Vec<ConceptId>> {
        use owl_dl_core::ConceptExpr;
        let mut closure: HashMap<owl_dl_core::ClassId, Vec<ConceptId>> = HashMap::new();
        let Some(tbox) = self.tbox else {
            return closure;
        };
        // Direct atomic told-supers: trigger ClassId -> [Atomic super ConceptId].
        let mut direct: HashMap<owl_dl_core::ClassId, Vec<ConceptId>> = HashMap::new();
        for rule in &tbox.concept_rules {
            if matches!(self.pool.get(rule.conclusion), ConceptExpr::Atomic(_)) {
                direct
                    .entry(rule.trigger)
                    .or_default()
                    .push(rule.conclusion);
            }
        }
        // Transitive closure via BFS over atomic super -> its ClassId -> direct.
        for (&trigger, seeds) in &direct {
            let mut seen: Vec<ConceptId> = Vec::new();
            let mut stack: Vec<ConceptId> = seeds.clone();
            while let Some(c) = stack.pop() {
                if seen.contains(&c) {
                    continue;
                }
                seen.push(c);
                if let ConceptExpr::Atomic(super_cls) = self.pool.get(c)
                    && let Some(next) = direct.get(super_cls)
                {
                    for &n in next {
                        if !seen.contains(&n) {
                            stack.push(n);
                        }
                    }
                }
            }
            seen.sort_unstable();
            closure.insert(trigger, seen);
        }
        closure
    }

    #[must_use]
    pub fn hierarchy(&self) -> Option<&RoleHierarchy> {
        self.hierarchy
    }

    /// Declare `r` and `s` as mutual inverses (corresponding to an
    /// `InverseObjectProperties(r, s)` axiom). After this,
    /// [`Self::edge_satisfies`] will accept a cross-polarity match
    /// between `Role::Named(r)` and `Role::Inverse(s)` (or vice
    /// versa). The map is populated symmetrically.
    pub fn declare_inverse_pair(&mut self, r: RoleId, s: RoleId) -> &mut Self {
        // Dedup so a caller that double-declares doesn't bloat the Vec.
        // Each direction is stored once. Phase 3b: mirror both directions into
        // `inverse_pairs_set` unconditionally (HashSet self-dedups).
        if !self.inverse_pairs.contains(&(r, s)) {
            self.inverse_pairs.push((r, s));
        }
        if !self.inverse_pairs.contains(&(s, r)) {
            self.inverse_pairs.push((s, r));
        }
        self.inverse_pairs_set.insert((r, s));
        self.inverse_pairs_set.insert((s, r));
        // #563: the NN guard counts through `edge_satisfies`.
        self.invalidate_nn_memo();
        self
    }

    /// True if `r` and `s` are linked by a declared
    /// True iff the ontology declared ANY `InverseObjectProperties` pair
    /// (`SymmetricObjectProperty` lowers into one, so symmetric roles count).
    ///
    /// Lets a caller that would otherwise enumerate candidate roles — e.g. the
    /// chain rule composing `⊑` with `≡` in
    /// [`chain_leg_targets`](crate::apply_role_chains) — skip that walk outright
    /// on the overwhelmingly common inverse-free ontology.
    #[must_use]
    pub fn has_inverse_pairs(&self) -> bool {
        !self.inverse_pairs_set.is_empty()
    }

    /// `InverseObjectProperties` axiom.
    #[must_use]
    pub fn are_declared_inverses(&self, r: RoleId, s: RoleId) -> bool {
        // Phase 3b: O(1) hashbrown::HashSet lookup replaces the linear
        // `Vec::iter().any()` scan. The pizza-era "0-3 pairs" assumption
        // that justified the linear scan was empirically wrong on SIO
        // (84 inverse-pair declarations → ~168 Vec entries); SIO
        // flamegraph attributed 25.76% of apply_max to the scan.
        // See `docs/phase3b-fix-target.md`.
        if self.inverse_pairs_set.is_empty() {
            return false;
        }
        crate::bump_counter!(self, inverse_pair_fast_hits);
        self.inverse_pairs_set.contains(&(r, s))
    }

    /// Register the NNF complement of `body`. Must be called before
    /// satisfiability for every `body` appearing in a `Max(_, _, body)`
    /// so [`apply_choose`] can look the complement up at branching
    /// time without mutating the pool.
    pub fn set_complement(&mut self, body: ConceptId, complement: ConceptId) -> &mut Self {
        self.complements.insert(body, complement);
        if self.pool.max_filler_ids().binary_search(&body).is_ok() {
            self.complement_targets.insert(complement);
        }
        // #563: the NN guard reads `complement_of`, and a label it filed as quiet
        // may not be one now.
        self.invalidate_nn_memo();
        self
    }

    /// Register a length-2 role chain axiom `r₁ ∘ r₂ ⊑ sup`. Each
    /// position carries its own polarity ([`Role::Named`] or
    /// [`Role::Inverse`]). The [`apply_role_chains`](crate::apply_role_chains)
    /// rule walks the appropriate edge direction at each position
    /// (named ⇒ outgoing, inverse ⇒ incoming) and adds an edge of
    /// the appropriate polarity at `sup`.
    pub fn declare_chain_axiom(&mut self, r1: Role, r2: Role, sup: Role) -> &mut Self {
        self.chains.push((r1, r2, sup));
        self
    }

    /// Whether role matching consults the signed closure (#211, #216).
    #[must_use]
    pub fn signed_roles_active(&self) -> bool {
        self.signed_roles
    }

    /// Whether `apply_role_chains` also runs its middle pass (#213).
    #[must_use]
    pub fn chain_middle_enabled(&self) -> bool {
        self.chain_middle
    }

    /// Whether `saturate` may start from the dirty nodes alone (#288).
    #[must_use]
    pub fn incremental_saturate_enabled(&self) -> bool {
        self.incremental_saturate
    }

    /// The nodes an incremental `saturate` call must dirty, or `None` when it
    /// must take the full path (#288): the last `StableMark`'s deferred set,
    /// plus every node that gained a label since and that node's neighbours.
    /// Read off the trail, so a rollback restores the matching set.
    #[must_use]
    pub fn incremental_start(&self) -> Option<Vec<NodeId>> {
        let pool = self.pool;
        // A nominal label is not local: anywhere-blocking stops using a node
        // as a blocker once it carries one, which can unblock a node anywhere.
        let (labelled, pending) = self
            .trail
            .labels_since_stable(|c| !matches!(pool.get(c), ConceptExpr::Nominal(_)))?;
        let mut start = pending.to_vec();
        for node in labelled {
            start.push(node);
            start.extend(self.graph.node(node).neighbours().map(|(_, m)| m));
        }
        Some(start)
    }

    /// Start a `saturate` call (#288): forget the deferred set, which the
    /// caller has already read into the start set or does not need.
    pub fn begin_saturate(&mut self) {
        for node in std::mem::take(&mut self.deferred) {
            if let Some(seen) = self.deferred_seen.get_mut(node.index() as usize) {
                *seen = false;
            }
        }
        self.scan_phase = ScanPhase::Later;
    }

    /// The first scan of this `saturate` call is at node `pos` and ends at
    /// `end` (#288).
    pub fn set_first_scan_at(&mut self, pos: usize, end: usize) {
        self.scan_phase = ScanPhase::FirstScan { pos, end };
    }

    /// The first scan of this `saturate` call is over (#288).
    pub fn end_first_scan(&mut self) {
        self.scan_phase = ScanPhase::Later;
    }

    /// The `saturate` call is over (#288). Mutations the search makes between
    /// calls need no bookkeeping: the next call reads them off the trail.
    pub fn end_saturate(&mut self) {
        self.scan_phase = ScanPhase::Idle;
    }

    /// A rule skipped `node` because it was blocked: a full pass visits it
    /// again on the next call, so the next incremental call must too (#288).
    ///
    /// Load-bearing: blocking reads more than one hop away (ancestors' labels,
    /// and for anywhere-blocking any blocker's), so a node can become unblocked
    /// without being touched. A node blocked when last visited therefore stays
    /// deferred, call after call, until a visit finds it unblocked. A node that
    /// was not blocked when last visited had all its rules run then, and
    /// becoming blocked never creates work.
    pub fn note_blocked_skip(&mut self, node: NodeId) {
        if self.incremental_saturate {
            self.defer(node);
        }
    }

    fn defer(&mut self, node: NodeId) {
        let i = node.index() as usize;
        if self.deferred_seen.len() <= i {
            self.deferred_seen.resize(i + 1, false);
        }
        if !self.deferred_seen[i] {
            self.deferred_seen[i] = true;
            self.deferred.push(node);
        }
    }

    /// `nodes` changed: they and their neighbours may now have rule work
    /// (#288). A node the current first scan has yet to reach is dirtied, as a
    /// full pass would visit it anyway; any other is deferred to the next call,
    /// which is when a full pass would next visit it. Every mutation touches
    /// both its endpoints, and every rule other than blocking reads at most the
    /// node it runs at and that node's neighbours (a role chain at `x` reads
    /// `x → y → z` and fires when `y`, a neighbour of both, is touched).
    /// Outside a `saturate` call this is a no-op: the next call's start set
    /// comes from the trail.
    pub(crate) fn touch(&mut self, nodes: &[NodeId]) {
        if !self.incremental_saturate || self.scan_phase == ScanPhase::Idle {
            return;
        }
        for &node in nodes {
            let neighbours: Vec<NodeId> =
                self.graph.node(node).neighbours().map(|(_, m)| m).collect();
            for m in std::iter::once(node).chain(neighbours) {
                let i = m.index() as usize;
                match self.scan_phase {
                    ScanPhase::FirstScan { pos, end } if i > pos && i < end => {
                        self.graph.set_dirty(m, true);
                    }
                    _ => self.defer(m),
                }
            }
        }
    }

    /// Record that `saturate` reached a fixpoint, with the deferred set
    /// (#288). A no-op unless incremental saturation is on, so `=0` reverts it.
    pub fn record_stable_mark(&mut self) {
        if !self.incremental_saturate {
            return;
        }
        let pending = self.deferred.clone();
        self.trail.record(TrailEntry::StableMark { pending });
    }

    /// Whether the search tries `∀` disjuncts first (#288).
    #[must_use]
    pub fn forall_first_enabled(&self) -> bool {
        self.forall_first
    }

    /// Whether the search stays in the tree of its last decision (#377).
    #[must_use]
    pub fn tree_sticky_branching(&self) -> bool {
        self.tree_sticky
    }

    /// Whether a met `≤n` disjunct is tried first (#382).
    #[must_use]
    pub fn max_first(&self) -> bool {
        self.max_first
    }

    /// Whether `body` is `⊤` and [`top_filler_enabled`] is on (#382): then every
    /// neighbour counts as carrying it.
    #[must_use]
    pub fn top_filler_body(&self, body: ConceptId) -> bool {
        self.top_filler && matches!(self.pool.get(body), owl_dl_core::ConceptExpr::Top)
    }

    /// Test hook for the two #382 flags.
    #[cfg(test)]
    pub(crate) fn set_counting_flags(&mut self, max_first: bool, top_filler: bool) {
        self.max_first = max_first;
        self.top_filler = top_filler;
    }

    /// The tree root of the last decision the search opened (#377).
    #[must_use]
    pub(crate) fn last_decision_root(&self) -> u32 {
        self.last_decision_root
    }

    /// Record that the search opened a decision at `node` (#377).
    pub(crate) fn note_decision_at(&mut self, node: NodeId) {
        self.last_decision_root = self.graph.node(node).root;
    }

    /// Forget the last decision's tree, so the next one is taken in node order
    /// (#377).
    pub(crate) fn forget_decision_root(&mut self) {
        self.last_decision_root = u32::MAX;
    }

    /// Test hook for [`Self::tree_sticky_branching`].
    #[cfg(test)]
    pub(crate) fn set_tree_sticky_branching(&mut self, on: bool) {
        self.tree_sticky = on;
    }

    /// Slice of all registered length-2 chain axioms.
    #[must_use]
    pub fn chains(&self) -> &[(Role, Role, Role)] {
        &self.chains
    }

    /// Declare `r` as `AsymmetricObjectProperty`. The
    /// [`apply_role_axioms`](crate::apply_role_axioms) rule then
    /// rejects any node carrying both directions of `r` to/from the
    /// same neighbour.
    pub fn declare_asymmetric_role(&mut self, r: RoleId) -> &mut Self {
        if !self.asymmetric_roles.contains(&r) {
            self.asymmetric_roles.push(r);
        }
        self
    }

    /// Declare `r` and `s` as `DisjointObjectProperties` (one unordered pair of SIGNED
    /// roles, #534). `Disjoint(r, s⁻)` forbids `r(a,b) ∧ s(b,a)`; the
    /// [`apply_role_axioms`](crate::apply_role_axioms) rule flags any node with a view of
    /// `r` and a view of `s` to the same neighbour. The pair is stored with its first
    /// operand forward (flipping both is the same constraint). `(r, r⁻)` is kept (it is
    /// asymmetry); an exactly repeated role is not, as before.
    pub fn declare_disjoint_role_pair(&mut self, r: Role, s: Role) -> &mut Self {
        if r == s {
            return self;
        }
        let pair = if r.is_inverse() {
            (r.flip(), s.flip())
        } else {
            (r, s)
        };
        let swapped = if pair.1.is_inverse() {
            (pair.1.flip(), pair.0.flip())
        } else {
            (pair.1, pair.0)
        };
        if !self.disjoint_role_pairs.contains(&pair) && !self.disjoint_role_pairs.contains(&swapped)
        {
            self.disjoint_role_pairs.push(pair);
        }
        self
    }

    #[must_use]
    pub fn asymmetric_roles(&self) -> &[RoleId] {
        &self.asymmetric_roles
    }

    #[must_use]
    pub fn disjoint_role_pairs(&self) -> &[(Role, Role)] {
        &self.disjoint_role_pairs
    }

    /// Lookup the pre-registered NNF complement of `body`.
    #[must_use]
    pub fn complement_of(&self, body: ConceptId) -> Option<ConceptId> {
        self.complements.get(&body).copied()
    }

    /// True iff a role-tagged neighbour view `seen` (as produced by
    /// [`Node::neighbours`]) satisfies a `wanted` role expression
    /// from a `∀R.C` / `∃R.C` / `RoleRule`.
    ///
    /// Three regimes:
    /// 1. Same polarity — sub-role propagation on the underlying
    ///    [`RoleId`]s: an `r`-edge satisfies `∀s.C` when `r ⊑ s`,
    ///    and likewise on the inverse axis.
    /// 2. Cross polarity, linked by an `InverseObjectProperties`
    ///    declaration — match. `Role::Named(r)` satisfies
    ///    `Role::Inverse(s)` iff `r ≡ s⁻`, i.e.
    ///    `inverse_pairs[r] == Some(s)`.
    /// 3. Otherwise — no match.
    ///
    /// Falls back to plain equality on the underlying [`RoleId`]s
    /// when no hierarchy is attached, preserving the H-only
    /// semantics for callers that don't opt in.
    #[must_use]
    pub fn edge_satisfies(&self, seen: Role, wanted: Role) -> bool {
        let s = seen.role_id();
        let w = wanted.role_id();
        let direct = if seen.is_inverse() == wanted.is_inverse() {
            match self.hierarchy {
                Some(h) => h.is_sub_role(s, w),
                None => s == w,
            }
        } else {
            self.are_declared_inverses(s, w)
        };
        // #211: the attached hierarchy also carries the SIGNED closure (#177),
        // which composes inclusions across polarity — `s⁻ ⊑ p` makes an
        // `s`-edge a `p⁻`-edge, which neither branch above sees, so a `≤1 p⁻`
        // never counted `s`-successors. Every signed inclusion is entailed, so
        // this can only add true matches.
        direct
            || (self.signed_roles
                && self
                    .hierarchy
                    .is_some_and(|h| h.is_signed_sub(seen, wanted)))
    }

    #[must_use]
    pub fn graph(&self) -> &CompletionGraph {
        &self.graph
    }

    /// Mutable accessor for the completion graph. Used by the
    /// saturator's worklist plumbing — clearing the `dirty` bit on
    /// the node about to be processed, and marking all nodes dirty
    /// at the start of each `saturate()` call.
    pub fn graph_mut(&mut self) -> &mut CompletionGraph {
        &mut self.graph
    }

    /// Set the residual-saturation memo on `node`. Called from
    /// [`crate::apply_residual_gcis`] after a full materialisation
    /// pass; lets subsequent calls short-circuit.
    pub fn mark_residuals_saturated(&mut self, node: NodeId) {
        self.graph.set_residuals_saturated(node, true);
    }

    /// True iff `or_id` is `Or(args)` with a `Nominal(_)` disjunct and no
    /// disjunct already present in `labels` (sorted ascending).
    fn is_open_nominal_or(&self, or_id: ConceptId, labels: &[ConceptId]) -> bool {
        if let owl_dl_core::ConceptExpr::Or(args) = self.pool.get(or_id) {
            let open = !args.iter().any(|d| labels.binary_search(d).is_ok());
            open && args
                .iter()
                .any(|&d| matches!(self.pool.get(d), owl_dl_core::ConceptExpr::Nominal(_)))
        } else {
            false
        }
    }

    /// True iff `node` carries a materialized open `Or` with a `Nominal` disjunct
    /// (branch (1) of [`Self::has_pending_nominal_disjunction`]).
    #[must_use]
    pub fn has_open_nominal_disjunction(&self, node: NodeId) -> bool {
        let labels = self.graph.node(node).labels();
        labels.iter().any(|&c| self.is_open_nominal_or(c, labels))
    }

    /// #915: whether `node` is a data value ([`owl_dl_core::ValueSort`]): made for a data
    /// property edge. A merge keeps the role a node was made for, and only values merge
    /// with values.
    #[must_use]
    pub fn is_value_node(&self, node: NodeId) -> bool {
        let Some(values) = self.tbox.map(|t| &t.values).filter(|v| !v.is_empty()) else {
            return false;
        };
        let n = self.graph.node(node);
        let has_range = |v: &owl_dl_core::ValueSort| {
            let mut labels = n.labels().iter();
            labels.any(|&c| v.tests_range(c, self.pool))
        };
        n.parent_role()
            .is_some_and(|r| values.is_value(r, has_range))
    }

    /// True iff `node` carries a pending nominal-covering disjunction: either
    /// a materialized open `Or`-with-`Nominal` label, OR an `Atomic(class)`
    /// whose absorbed concept-rule conclusion is such an `Or` not yet
    /// satisfied. The `TBox` branch is what fires on the #35 bug — the nominal
    /// `Or` is a deferred concept-rule conclusion, unmaterialized at
    /// generation time (`rules.rs` defers `Or` conclusions; the stable-state
    /// sweep in `saturate.rs` materializes them later), so at generation time
    /// the node has only the atomic trigger label.
    #[must_use]
    pub fn has_pending_nominal_disjunction(&self, node: NodeId) -> bool {
        // (1) materialized open Or on the node.
        if self.has_open_nominal_disjunction(node) {
            return true;
        }
        let labels = self.graph.node(node).labels();
        // (2) pending via TBox concept-rule keyed by an atomic label's class.
        let Some(tbox) = self.tbox else {
            return false;
        };
        for &c in labels {
            if let owl_dl_core::ConceptExpr::Atomic(class) = self.pool.get(c) {
                if let Some(concls) = tbox.concept_rules_by_trigger.get(class) {
                    if concls.iter().any(|&o| self.is_open_nominal_or(o, labels)) {
                        return true;
                    }
                } else if tbox.concept_rules_by_trigger.is_empty()
                    && tbox.concept_rules.iter().any(|r| {
                        r.trigger == *class && self.is_open_nominal_or(r.conclusion, labels)
                    })
                {
                    // Linear fallback when the index was never built
                    // (finalize not called) — mirrors apply_concept_rules.
                    return true;
                }
            }
        }
        false
    }

    #[must_use]
    pub fn trail(&self) -> &TableauTrail {
        &self.trail
    }

    /// Take a checkpoint that can later be passed to [`Self::rollback_to`]
    /// to undo every mutation made after this call.
    pub fn checkpoint(&mut self) -> Checkpoint {
        self.trail.checkpoint()
    }

    /// Restore the graph to the state it had when `cp` was created.
    pub fn rollback_to(&mut self, cp: Checkpoint) {
        self.trail.rollback_to(cp, &mut self.graph);
        // #563: the rollback undid every entry at or past the checkpoint.
        if self
            .nominal_label_at
            .is_some_and(|at| at >= self.trail.len())
        {
            self.nominal_label_at = None;
        }
    }

    /// #563: drop every [`Self::nn_memo`] entry.
    fn invalidate_nn_memo(&mut self) {
        self.nn_memo.get_mut().0 = u64::MAX;
    }

    /// #563: whether no NN-guard answer reads label `c`, so adding it may leave
    /// [`Self::nn_memo`] alone. Those answers read `≤` labels, nominals and
    /// registered complements ([`Self::nominal_max_overfull_level_fast`]). Only
    /// asked while the memo can be in use; otherwise every label is loud.
    fn nn_label_is_quiet(&self, c: ConceptId) -> bool {
        self.nn_cascade
            && self.nominal_block_guard
            && self.nominal_label_at.is_some()
            && !matches!(
                self.pool.get(c),
                ConceptExpr::Max(..) | ConceptExpr::Nominal(_)
            )
            && !self.complement_targets.contains(&c)
    }

    /// Allocate a fresh root-level node and return its id. Records a
    /// [`TrailEntry::NodeCreated`] so rollback drops the node.
    ///
    /// Root nodes have `parent: None` and are never subject to
    /// subset blocking. Use [`Self::new_successor`] for `∃`-rule
    /// generation where blocking applies.
    pub fn new_node(&mut self) -> NodeId {
        let prior_len = self.graph.len();
        let id = self.graph.push_node();
        self.trail.record(TrailEntry::NodeCreated { prior_len });
        id
    }

    /// Allocate a fresh successor of `from` reachable by `role`,
    /// i.e. an edge `from —role→ new`. Records both `NodeCreated`
    /// and `EdgeAdded` on the trail and stamps the new node with
    /// `parent = Some(from)`, `parent_role = Some(Role::Named(role))`
    /// for pair blocking. Also wires the in-edge `(role, from)`
    /// into the new node so inverse-aware traversal sees it.
    pub fn new_successor(&mut self, from: NodeId, role: RoleId) -> NodeId {
        self.new_successor_with_deps(from, role, &[])
    }

    /// Like [`Self::new_successor`] but tags the generative edge
    /// with `deps` — the [`crate::DepSet`] of the `∃R.C` label that
    /// licensed this generation. Used by `apply_exists` to propagate
    /// branch-decision provenance through fresh witnesses.
    pub fn new_successor_with_deps(&mut self, from: NodeId, role: RoleId, deps: &[u32]) -> NodeId {
        let prior_len = self.graph.len();
        let id = self
            .graph
            .push_node_with_parent(Some(from), Some(Role::Named(role)));
        self.trail.record(TrailEntry::NodeCreated { prior_len });
        self.add_edge_inner(from, role, id, deps);
        id
    }

    /// Allocate a fresh *predecessor* of `to`: the inverse direction
    /// of [`Self::new_successor`]. The new node `new` is created
    /// with an outgoing edge `new —role→ to`. The new node's
    /// `parent` is `to` (its *creator* — pair-blocking ancestry runs
    /// through the creator), and `parent_role = Role::Inverse(role)`
    /// because the inbound generative role at the creator is `r⁻`.
    pub fn new_predecessor(&mut self, to: NodeId, role: RoleId) -> NodeId {
        self.new_predecessor_with_deps(to, role, &[])
    }

    /// Dep-aware variant of [`Self::new_predecessor`].
    pub fn new_predecessor_with_deps(&mut self, to: NodeId, role: RoleId, deps: &[u32]) -> NodeId {
        let prior_len = self.graph.len();
        let id = self
            .graph
            .push_node_with_parent(Some(to), Some(Role::Inverse(role)));
        self.trail.record(TrailEntry::NodeCreated { prior_len });
        self.add_edge_inner(id, role, to, deps);
        id
    }

    /// Pair blocking (a.k.a. double blocking).
    ///
    /// A non-root node `y` is blocked by a tree-ancestor `x'` iff:
    ///
    /// 1. `x'` is itself non-root (has its own creator);
    /// 2. `parent_role(y) == parent_role(x')` — the creating edge
    ///    role and polarity match;
    /// 3. `L(y) ⊆ L(x')`;
    /// 4. `L(parent(y)) ⊆ L(parent(x'))`, and, when inverses are read
    ///    (`regime.rs`), the parent edges carry the same role sets (#664 v5: a merge can
    ///    give one a second role, `ml1`/`ml2`); with role chains and no encoding, a
    ///    rerun after a strict run gave up compares the chains' `sup` roles one-sidedly
    ///    (#712, [`Self::edges_block`]);
    /// 5. in the blocking regime ([`Self::blocking_regime`]: no role chain, some inverse
    ///    reading): the parents also agree on `Rel(E)`, the concepts the restrictions
    ///    and role rules reading the parent edge test; `y` is also blocked when it sits
    ///    under a directly blocked ancestor (indirect blocking); such a suspended
    ///    `x'` is no blocker; and a nominal's `∃`/`≥` does not count a blocked neighbour
    ///    it is not the tree parent of as a witness (the blocker's copy has no edge to
    ///    that nominal: `ne2`, `nc1`, `nkm3`, `na2`; [`Self::blocked_witness`]).
    ///    `RUSTDL_TABLEAU_PARENT_EQ_BLOCK=0` restores (3)–(4) with the subset only.
    ///
    /// Roots and orphan nodes always answer `false`. Naive subset
    /// blocking would only require (3) — that's unsound the moment
    /// inverse roles enter the picture, because an existential at
    /// `y` may demand a label at `parent(y)` that subset-blocking
    /// can't see. Pair blocking restores soundness for `ALCHI`.
    ///
    /// Outside the regime a role chain (or a transitive role) can carry a requirement
    /// past the parent, which no parent condition sees (#671, `late1`); there the subset
    /// condition runs as before, and a wrong `sat` stays possible without a signal.
    ///
    /// Dispatch: by default the candidate `x'` ranges over `y`'s strict
    /// tree-ancestors ([`Self::is_blocked_ancestor`]). When
    /// `RUSTDL_ANYWHERE_BLOCKING=1` (cached in `anywhere_blocking` at
    /// construction; the reasoner also sets it for every query in the regime) the
    /// candidate ranges over ANY earlier-created
    /// non-excluded node ([`Self::is_blocked_anywhere`]) — the standard
    /// Motik/Shearer/Horrocks anywhere-blocking optimisation that keeps the
    /// completion small on large generative `ABox`es.
    #[must_use]
    pub fn is_blocked(&self, y: NodeId) -> bool {
        let generation = self.trail.generation();
        let (memo_node, memo_gen, memo_blocked) = self.blocked_memo.get();
        if memo_node == y && memo_gen == generation {
            debug_assert_eq!(
                memo_blocked,
                self.is_blocked_uncached(y),
                "is_blocked memo is stale: a graph mutation bypassed the trail"
            );
            return memo_blocked;
        }
        let blocked = self.is_blocked_uncached(y);
        self.blocked_memo.set((y, generation, blocked));
        blocked
    }

    fn is_blocked_uncached(&self, y: NodeId) -> bool {
        if self.directly_blocked(y) {
            return true;
        }
        // #664: with equal parents a node under a directly blocked tree ancestor is
        // blocked too (indirect blocking, as in the SHIQ tableau). Equality is checked
        // on the node about to generate, whose parent can still lack a label its own
        // child will push up (`∀r⁻.G`), so the newest node never equals its blocker; it
        // is the ancestor that becomes blocked once complete, and its subtree must stop
        // there. Without this, `⊤ ⊑ ∃r.C`, `C ⊑ D ⊔ E` did not terminate. Subset
        // blocking never needed it: an incomplete node is a subset of the complete one.
        self.blocking_regime() && self.suspended(y)
    }

    /// #664 v5: hand the context the prepared ontology's [`BlockingProfile`], so it
    /// does not rescan the pool. Call after the role axioms (inverse pairs, chains,
    /// complements) are declared and before the search.
    pub fn set_blocking_profile(&mut self, profile: std::sync::Arc<BlockingProfile>) {
        let state = regime::ContextRegime::new(self, profile);
        self.block_regime = std::cell::OnceCell::new();
        let _ = self.block_regime.set(state);
        self.invalidate_blocking_memos();
    }

    /// #671 PR 4: the prepared `TBox` is the automaton encoding over `roles`' non-simple
    /// roles. Call before [`Self::set_blocking_profile`]. The context then materialises a
    /// chain edge only between two nominal nodes, and with the gate lift on it enters the
    /// blocking regime despite the chains, unless a concept interned after the profile has a
    /// `∀` or `≤` over a non-simple role (a late unencoded reader; see `regime.rs`).
    pub fn set_nonsimple(&mut self, roles: std::sync::Arc<NonSimpleRoles>) {
        self.nonsimple = Some(roles);
        self.block_regime = std::cell::OnceCell::new();
        self.invalidate_blocking_memos();
    }

    pub(crate) fn nonsimple(&self) -> Option<&NonSimpleRoles> {
        self.nonsimple.as_deref()
    }

    /// #671 PR 4: the caller hands this context a `∀` or `≤` over a non-simple role that the
    /// encoding did not rewrite (e.g. `∀R.¬{b}` for a negative role check with no probe
    /// family), so the context runs unencoded. Call before [`Self::set_blocking_profile`].
    /// Needed because interning is structural: a query concept the input already wrote has
    /// an old pool id, and the profile's position scan cannot see it (Fable's review of
    /// #684, F2).
    pub fn mark_unencoded_reader(&mut self) {
        self.unencoded_reader = true;
        self.block_regime = std::cell::OnceCell::new();
        self.invalidate_blocking_memos();
    }

    pub(crate) fn unencoded_reader_marked(&self) -> bool {
        self.unencoded_reader
    }

    /// #671 PR 4: chain edges are materialised only between nominal nodes (the context
    /// reads the encoding, with no late unencoded reader).
    #[must_use]
    pub fn chains_endpoints_only(&self) -> bool {
        self.regime_state().encoding == regime::ContextEncoding::Encoded
    }

    /// #671 PR 4: a concept interned after the profile reads a non-simple role through a
    /// `∀` or `≤`, so this context runs unencoded (full materialisation, no gate lift).
    #[must_use]
    pub fn late_unencoded_reader(&self) -> bool {
        self.regime_state().encoding == regime::ContextEncoding::LateUnencoded
    }

    /// #664 v5: build this context's [`BlockingProfile`] over its whole pool. The
    /// reasoner builds one per prepared ontology and shares it.
    #[must_use]
    pub fn build_blocking_profile(&self) -> BlockingProfile {
        BlockingProfile::build(self, self.pool.len())
    }

    fn regime_state(&self) -> &regime::ContextRegime {
        self.block_regime.get_or_init(|| {
            regime::ContextRegime::new(
                self,
                std::sync::Arc::new(BlockingProfile::build(self, self.pool.len())),
            )
        })
    }

    /// #664 v5: whether the new pair-blocking condition applies (see `regime.rs`):
    /// the parent-equality flag is on, no role chain is declared, and some restriction
    /// or role rule reads a parent edge backwards. In the regime the parents must agree
    /// on `Rel(E)`, a node under a directly blocked ancestor is blocked (indirect
    /// blocking), a suspended node is no blocker, and generation waits for open
    /// disjunctions. Outside it the historical subset condition runs.
    #[must_use]
    pub fn blocking_regime(&self) -> bool {
        self.regime_state().regime
    }

    /// #664 v5: edge-role sets must match (inverses are read; any regime).
    fn edge_eq_blocking(&self) -> bool {
        self.regime_state().edge_eq
    }

    pub(crate) fn parent_eq_blocking_flag(&self) -> bool {
        self.parent_eq_blocking
    }

    /// Role ids covered by the attached hierarchy (0 without one).
    #[must_use]
    pub fn hierarchy_num_roles(&self) -> u32 {
        self.hierarchy.map_or(0, |h| {
            u32::try_from(h.num_roles()).expect("role count fits in u32")
        })
    }

    fn invalidate_blocking_memos(&self) {
        self.blocked_memo.set((NodeId::new(0), u64::MAX, false));
        *self.indirect_memo.borrow_mut() = IndirectMemo::default();
    }

    /// #664 v5: the signed roles on the edge between `p` and its child `c`, from `p`'s
    /// side: `Named(r)` for `p —r→ c`, `Inverse(r)` for `c —r→ p`. Sorted.
    fn edge_roles(&self, p: NodeId, c: NodeId) -> smallvec::SmallVec<[Role; 2]> {
        let mut v: smallvec::SmallVec<[Role; 2]> = smallvec::SmallVec::new();
        for &(r, n) in &self.graph.node(p).edges {
            if n == c {
                v.push(Role::Named(r));
            }
        }
        for &(r, n) in &self.graph.node(c).edges {
            if n == p {
                v.push(Role::Inverse(r));
            }
        }
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Live sources of a materialised prefix, in either orientation.
    fn prefix_sources(&self, node: NodeId, prefix: Role) -> impl Iterator<Item = NodeId> + '_ {
        let n = self.graph.node(node);
        n.in_edges
            .iter()
            .map(|&(r, w)| (Role::Named(r), w))
            .chain(n.edges.iter().map(|&(r, w)| (Role::Inverse(r), w)))
            .filter(move |&(r, _)| self.edge_satisfies(r, prefix))
            .filter_map(|(_, w)| self.live_neighbour(w))
    }

    fn has_chain_prefix(&self, node: NodeId, prefix: Role) -> bool {
        self.prefix_sources(node, prefix).next().is_some()
    }

    fn reads_chain_head(&self, label: ConceptId, head: Role) -> bool {
        match self.pool.get(label) {
            ConceptExpr::All(r, _) | ConceptExpr::Max(_, r, _) => self.edge_satisfies(head, *r),
            // Absorption turns A ⊑ ∀t.D into a role rule. Its
            // source carries A, possibly derived via a sibling.
            ConceptExpr::Atomic(c) => self.tbox().is_some_and(|t| {
                if t.guarded_role_rules_by_guard.is_empty() && t.unguarded_role_rules.is_empty() {
                    // Hand-built TBoxes can lack the finalized index.
                    return t.role_rules.iter().any(|rule| {
                        rule.guard == Some(*c) && self.edge_satisfies(head, rule.role)
                    });
                }
                t.guarded_role_rules_by_guard.get(c).is_some_and(|rules| {
                    rules
                        .iter()
                        .any(|rule| self.edge_satisfies(head, rule.role))
                })
            }),
            _ => false,
        }
    }

    /// #674: equal prefix roles need not carry the same obligations. For
    /// a ∘ b ⊑ t, a source reading t can constrain the skipped b successor.
    fn missing_source_reader(
        &self,
        node: NodeId,
        blocker: NodeId,
        prefix: Role,
        head: Role,
    ) -> bool {
        self.prefix_sources(node, prefix).any(|source| {
            self.graph.node(source).labels.iter().any(|&label| {
                self.reads_chain_head(label, head)
                    && !self
                        .prefix_sources(blocker, prefix)
                        .any(|other| self.graph.node(other).labels.contains(&label))
            })
        })
    }

    /// #664 v5 (`ml1`, `ml2`): the blocked node's and the blocker's parent edges carry
    /// the same roles. A merge can give an edge a second role (`{R,S}` against `{R}`).
    ///
    /// #712: in an unencoded context with role chains, the chain rule materialises `sup`
    /// edges between tree neighbours once a node's subtree is expanded, so an expanded
    /// blocker's parent edge always carries more roles than a fresh node's, and full
    /// equality never blocks (`ro`'s per-query `sat` ran to its deadline). The reasoner
    /// runs such a query with full equality first, exactly as before #712, under
    /// `RUSTDL_UNENCODED_CHAIN_STRICT_MS`; only when that run gives up does it rerun with
    /// the filter allowed ([`Self::set_chain_edge_filter`]). With the filter, the
    /// comparison is one-sided on the chains' `sup` roles
    /// ([`regime::ContextRegime::chain_sup`]):
    ///
    /// - simple roles must be equal (`ml2t` with the encoding off stays `unsat`);
    /// - every `sup` role on the blocked node's edge must be on the blocker's (`lp1`: a
    ///   chain can put one there from the parent's side, `a⁻∘a ⊑ q`, `q∘r ⊑ s`);
    /// - the blocker must carry no `∃R.D` or `≥n R.D` that a `sup` role only its edge has
    ///   could serve, read from the blocker towards its parent (`lp2`, `lp4`: the parent
    ///   witnesses it through that edge, and the blocked node's copy has no such edge).
    ///
    /// These close the shapes found so far (Fable's reviews of #714); they are not a
    /// proof, and a chain consequence reaching past the parent pair is not covered. That is
    /// why every `Sat` of such a context is counted ([`Self::note_block`]).
    #[allow(clippy::similar_names)]
    fn edges_block(&self, y: NodeId, yp: NodeId, x: NodeId, xp: NodeId) -> bool {
        let state = self.regime_state();
        let missing = |node, blocker, prefix| {
            self.has_chain_prefix(node, prefix) && !self.has_chain_prefix(blocker, prefix)
        };
        if state.chain_prefixes.iter().any(|&r| missing(y, x, r))
            || state.parent_prefixes.iter().any(|&r| missing(yp, xp, r))
            || state.grandparent_prefixes.iter().any(|&r| {
                self.graph.blocking(yp).parent.is_some_and(|yg| {
                    self.has_chain_prefix(yg, r)
                        && !self
                            .graph
                            .blocking(xp)
                            .parent
                            .is_some_and(|xg| self.has_chain_prefix(xg, r))
                })
            })
            || state
                .prefix_heads
                .iter()
                .any(|&(prefix, head)| self.missing_source_reader(y, x, prefix, head))
        {
            return false;
        }
        if !self.edge_eq_blocking() {
            return true;
        }
        let (ey, ex) = (self.edge_roles(yp, y), self.edge_roles(xp, x));
        if ey == ex {
            return true;
        }
        let Some(sup) = self.regime_state().chain_sup.as_deref() else {
            return false;
        };
        let is_sup = |r: &Role| {
            sup.get(r.role_id().index() as usize)
                .copied()
                .unwrap_or(false)
        };
        let simple_eq = ey
            .iter()
            .filter(|r| !is_sup(r))
            .eq(ex.iter().filter(|r| !is_sup(r)));
        // One-sided (`lp1`): the blocked edge's `sup` roles are a subset of the blocker's.
        let sup_covered = ey.iter().filter(|r| is_sup(r)).all(|r| ex.contains(r));
        if !(simple_eq && sup_covered) {
            return false;
        }
        // The blocker's own `∃`/`≥` must not rest on an edge role the copy lacks (`lp2`).
        let x_labels = &self.graph.node(x).labels;
        !ex.iter()
            .filter(|r| is_sup(r) && !ey.contains(r))
            .any(|&e| {
                let back = e.flip();
                x_labels.iter().any(|&c| match self.pool.get(c) {
                    ConceptExpr::Some(r, _) | ConceptExpr::Min(_, r, _) => {
                        self.edge_satisfies(back, *r)
                    }
                    _ => false,
                })
            })
    }

    /// #712: a pair block is returned. In a context with unencoded role chains, mark it:
    /// a `Sat` resting on any block there is not proven (`late1`, `cap_lp3` even with
    /// equal edges), so it is counted in [`unencoded_chain_block_sats`].
    fn note_block(&self) {
        if self.regime_state().unencoded_chains {
            self.unencoded_chain_block.set(true);
        }
    }

    /// #712: allow the one-sided chain-`sup` edge comparison of [`Self::edges_block`]. Off
    /// by default (fail closed); set before the blocking regime is built (as
    /// [`Self::set_nonsimple`]). The reasoner allows it only for the rerun after a strict
    /// run gave up, and never when the input restricts a non-simple role outside OWL 2 DL
    /// (`nonsimple_out_of_profile`): there a merge can give an edge a `sup` role
    /// (`ml2t_sup`). Under OWL 2 DL a merge comes from a `≤` or a functional role, which
    /// must be simple, as are its sub-roles.
    pub fn set_chain_edge_filter(&mut self, on: bool) {
        self.chain_edge_filter = on;
    }

    pub(crate) fn chain_edge_filter(&self) -> bool {
        self.chain_edge_filter
    }

    /// #712: whether a pair block was returned in this context while it had unencoded role
    /// chains ([`Self::note_block`]).
    #[must_use]
    pub fn unencoded_chain_block(&self) -> bool {
        self.unencoded_chain_block.get()
    }

    /// #712: whether the parent-edge comparison runs with unencoded role chains, so the
    /// chain-`sup` filter would change blocking ([`Self::set_chain_edge_filter`]). Read
    /// after the blocking profile is set.
    #[must_use]
    pub fn unencoded_chain_edge_eq(&self) -> bool {
        let r = self.regime_state();
        r.edge_eq && r.unencoded_chains
    }

    /// `Rel` for each view of the parent edge `p — c` from the child, the creating role
    /// included: it keeps `Rel(E) ⊇ Rel(r⁻)`, which the pre-check relies on.
    fn rel_views(
        &self,
        p: NodeId,
        c: NodeId,
    ) -> smallvec::SmallVec<[std::sync::Arc<Vec<ConceptId>>; 2]> {
        let st = self.regime_state();
        let mut roles = self.edge_roles(p, c);
        if let Some(r) = self.graph.blocking(c).parent_role
            && !roles.contains(&r)
        {
            roles.push(r);
        }
        roles.iter().map(|r| st.rel(self, r.flip())).collect()
    }

    /// #664 v5: generation (`∃`, `≥n`) at `node` waits while `node` or its parent has
    /// an open disjunction, in the blocking regime (`RUSTDL_TABLEAU_GENERATE_LAST`).
    /// The tableau decides disjunctions only after saturation, so without this a node
    /// builds its subtree before its own and its parent's labels settle, and the
    /// parents then rarely agree on `Rel(E)` (`to_inf_63`: 1,069 nodes, 606 with it).
    /// Deferral only: the caller registers the node with [`Self::note_blocked_skip`],
    /// and at a `Sat` leaf no disjunction is open, so nothing still waits.
    #[must_use]
    pub fn generation_waits(&self, node: NodeId) -> bool {
        if !self.generate_last || !self.blocking_regime() {
            return false;
        }
        self.has_open_or(node)
            || self
                .graph
                .node(node)
                .parent()
                .is_some_and(|p| self.has_open_or(self.resolve(p)))
    }

    /// An open `⊔` on `n` as the search sees it: a merged-away node has none (its
    /// labels are enforced on its representative).
    fn has_open_or(&self, n: NodeId) -> bool {
        let node = self.graph.node(n);
        if node.is_redirected() {
            return false;
        }
        let labels = node.labels();
        labels.iter().any(|&c| or_is_open(self.pool, c, labels))
    }

    /// Debug check for the `Sat` leaf: no node still waits for a disjunction.
    #[must_use]
    pub(crate) fn any_generation_waits(&self) -> bool {
        (0..self.graph.len()).any(|i| {
            let n = NodeId::new(u32::try_from(i).expect("node count exceeds u32"));
            !self.graph.node(n).is_redirected() && self.generation_waits(n)
        })
    }

    /// Test hook: force the blocking regime on or off for a hand-built context.
    #[cfg(test)]
    pub(crate) fn force_blocking_regime(&mut self, regime: bool) {
        let mut st = regime::ContextRegime::new(
            self,
            std::sync::Arc::new(BlockingProfile::build(self, self.pool.len())),
        );
        st.regime = regime && self.parent_eq_blocking;
        st.edge_eq = regime && self.parent_eq_blocking;
        self.block_regime = std::cell::OnceCell::new();
        let _ = self.block_regime.set(st);
        self.invalidate_blocking_memos();
    }

    /// #664 v5: an order-free hash of `L(p) ∩ Rel(r⁻)`, the part of `p`'s labels a
    /// child created on `r` can read. Memoised by `p`'s label-set fingerprint.
    fn proj_hash(&self, p: NodeId, r: Role) -> u64 {
        let b = self.graph.blocking(p);
        let labels = &self.graph.node(p).labels;
        let key = (b.label_hash, labels.len(), r);
        if let Some(&h) = self.proj_memo.borrow().get(&key) {
            return h;
        }
        let rel = self.regime_state().rel(self, r.flip());
        let mut h = 0u64;
        for &c in labels {
            if rel.binary_search(&c).is_ok() {
                h ^= crate::graph::label_hash_bit(c);
            }
        }
        self.proj_memo.borrow_mut().insert(key, h);
        h
    }

    /// #664: the parent half of pair-blocking: `L(yp) ⊆ L(xp)` and, in the blocking
    /// regime, equality on `Rel(E)`. A subset alone is not enough with inverses: the
    /// blocker can meet an inverse requirement through its own, richer parent (`∃R⁻.K`
    /// met by a `K` parent) or back-propagate a `∀R⁻.C` that the blocked node's parent
    /// lacks, and the unravelled copy then has neither (`par1`, `inv1`: unsat classes
    /// read satisfiable). The copy reads its parent only through the restrictions and
    /// role rules on the parent edge, so the parents must agree exactly on what those
    /// read (`Rel(E)`, `regime.rs`). Full equality (v4) also held but refused blocks
    /// over unread labels: 100–360× the CPU on small inverse-heavy `TBox`es. The node
    /// half stays a subset.
    #[allow(clippy::similar_names)]
    fn parents_block(
        &self,
        x: NodeId,
        xp: NodeId,
        yp_labels: &[ConceptId],
        xp_labels: &[ConceptId],
    ) -> bool {
        if !is_subset_sorted(yp_labels, xp_labels) {
            return false;
        }
        if !self.blocking_regime() {
            return true;
        }
        // The edges are equal (checked first), so `x`'s views are `y`'s.
        let views = self.rel_views(xp, x);
        let keep = |c: &&ConceptId| views.iter().any(|v| v.binary_search(c).is_ok());
        yp_labels
            .iter()
            .filter(keep)
            .eq(xp_labels.iter().filter(keep))
    }

    /// #664: whether a node is a nominal or `nn`-guarded one, which blocking never
    /// touches (the guards in the direct checks). The indirect walk stops there.
    fn block_guarded(&self, n: NodeId) -> bool {
        (self.nominal_block_guard && self.node_is_nominal(n)) || self.nn_guarded(n)
    }

    /// #664 (Fable's reviews of #672): whether `node`'s `∃`/`≥` must not count a blocked
    /// neighbour as a witness, the SHOIQ "safe neighbour" condition. In the regime a
    /// nominal node may hold an edge to a node that is later directly blocked or suspended
    /// (`ne2`, `nc1`, and one level up `nkm3`, `na2`). Blocking replaces that node's
    /// subtree, its edges to nominals included, with the blocker's copy, so the nominal
    /// cannot rely on it and builds its own witness, which is always sound. A nominal's
    /// tree child is exempt: the copy hangs under the same nominal. Outside the regime
    /// nothing is suspended and the historical conditions run unchanged.
    ///
    /// An `nn`-guarded node (a nominal's `≤` counts it, [`Self::nn_guarded`]) is held
    /// out of blocking the same way: it stands in for a SHOIQ new nominal, so it needs
    /// the rule too, its own tree parent included (Fable's fix4 re-review: with a `≤`
    /// at `o` that counts the witness `d`, `d` is guarded, never suspended, and its
    /// `∃` leaned on a suspended parent, `nkm3` + `InverseFunctional(s)`).
    pub(crate) fn needs_safe_witness(&self, node: NodeId) -> bool {
        self.blocking_regime() && (self.node_is_nominal(node) || self.nn_guarded(node))
    }

    /// #664: `w`, a neighbour of the nominal node `node`, is no witness for it: it is
    /// blocked (directly or indirectly) and `node` is not its tree parent. Call only where
    /// [`Self::needs_safe_witness`] holds.
    pub(crate) fn blocked_witness(&self, node: NodeId, w: NodeId) -> bool {
        let Some(w) = self.live_neighbour(w) else {
            return true;
        };
        let parent = self
            .graph
            .node(w)
            .parent()
            .and_then(|p| self.live_neighbour(p));
        let skip = w != node && parent != Some(node) && self.is_blocked(w);
        if skip {
            crate::bump_counter!(self, unsafe_nominal_witness_skips);
        }
        skip
    }

    /// #664: whether `w`, a witness `node`'s `∃`/`≥` counts, can later be skipped by
    /// [`Self::blocked_witness`] without `node` being touched: any node but `node`, its
    /// tree children (always counted) and roots (never blocked). While one can, `node` is
    /// revisited before a `Sat` leaf. The other cases change only through a merge, which
    /// re-points `node`'s edges (dirtying it) or, when `node` itself is merged away,
    /// dirties the target, which re-reads its own witnesses. Registering every nominal
    /// on every pass instead cost 1.7x step A on ORE 13954.
    pub(crate) fn witness_may_become_blocked(&self, node: NodeId, w: NodeId) -> bool {
        let Some(w) = self.live_neighbour(w) else {
            return false;
        };
        let parent = self
            .graph
            .node(w)
            .parent()
            .and_then(|p| self.live_neighbour(p));
        w != node && parent.is_some() && parent != Some(node)
    }

    /// #664: bring the memo up to the trail's generation. `possible` is recomputed.
    /// A direct or suspended verdict for `n` reads only nodes `≤ n`: the node, its
    /// parent, earlier blocker candidates and their parents (anywhere), its ancestors
    /// (ancestor blocking and the indirect walk), and the edges among them. So the
    /// verdicts below the smallest node index touched since the last refresh still
    /// hold, and only those at or above it are dropped. Without that a chain 2,000
    /// deep whose parents all agree on `Rel` re-walked the chain at every generation
    /// (33 s; main 0.32 s). With a nominal on the trail the guards (`nn_guarded`, which
    /// reads nominal neighbours and guarded children of any index) can change at any
    /// generation; a guard only refuses, so a "no" no refusal shaped still holds and
    /// every other entry is dropped. A re-parented node drops everything (its parent
    /// need not precede it; sticky for the trail's life).
    fn indirect_memo_fresh(&self) {
        let generation = self.trail.generation();
        let mut m = self.indirect_memo.borrow_mut();
        if m.generation != generation {
            m.generation = generation;
            m.possible = None;
            let floor = self.trail.take_touched_floor();
            if self.trail.reparented() {
                m.direct.clear();
                m.suspended.clear();
            } else {
                m.direct.truncate(floor);
                m.suspended.truncate(floor);
                if self.nominal_label_at.is_some() {
                    IndirectMemo::drop_fragile(&mut m.direct);
                    IndirectMemo::drop_fragile(&mut m.suspended);
                }
            }
        }
    }

    /// #664: a cheap, exact pre-check for "some node can be directly blocked". In the
    /// regime a direct block needs, for one parent role `r`, either one parent with two
    /// children on `r` (anywhere) or two distinct parents equal on `Rel(r⁻)`, the part
    /// of the projection every edge carrying `r` compares ([`Self::proj_hash`]; equal
    /// projections have equal hashes, so a collision only answers "possible"). When
    /// neither exists nothing is directly blocked, so nothing is suspended and the walk
    /// is skipped: a satisfiable chain 2,000 deep cost 0.31 s on main and 43.6 s with
    /// the unconditional walk. One O(nodes) pass per trail generation.
    fn direct_block_possible(&self) -> bool {
        self.indirect_memo_fresh();
        if let Some(v) = self.indirect_memo.borrow().possible {
            return v;
        }
        let mut sigs: HashSet<(Role, u64)> = HashSet::new();
        let mut child_roles: HashSet<(NodeId, Role)> = HashSet::new();
        let mut parents: HashSet<(NodeId, Role)> = HashSet::new();
        let mut possible = false;
        for i in 0..self.graph.len() {
            let n = NodeId::new(u32::try_from(i).expect("node count exceeds u32"));
            let b = self.graph.blocking(n);
            let (Some(p), Some(r)) = (b.parent, b.parent_role) else {
                continue;
            };
            if !child_roles.insert((p, r)) {
                possible = true;
                break;
            }
            if parents.insert((p, r)) && !sigs.insert((r, self.proj_hash(p, r))) {
                possible = true;
                break;
            }
        }
        self.indirect_memo.borrow_mut().possible = Some(possible);
        possible
    }

    /// The direct verdict, memoised per trail generation.
    fn directly_blocked(&self, n: NodeId) -> bool {
        if !self.blocking_regime() {
            return self.is_directly_blocked(n);
        }
        self.indirect_memo_fresh();
        let hit = IndirectMemo::get(&self.indirect_memo.borrow().direct, n);
        if let Some((v, fragile)) = hit {
            #[cfg(debug_assertions)]
            if self.indirect_memo.borrow_mut().check_due() {
                let outer = self.block_refused.get();
                assert_eq!(
                    v,
                    self.is_directly_blocked(n),
                    "#664: stale direct-blocking verdict at {n:?} (a mutation the \
                     touched floor missed)"
                );
                self.block_refused.set(outer);
            }
            if fragile {
                self.block_refused.set(true);
            }
            return v;
        }
        let outer = self.block_refused.replace(false);
        let v = self.is_directly_blocked(n);
        let refused = self.block_refused.get();
        self.block_refused.set(outer || refused || v);
        IndirectMemo::put(&mut self.indirect_memo.borrow_mut().direct, n, v, refused);
        v
    }

    /// Debug check for a [`Self::suspended`] hit: one step of the walk, over the
    /// parent's current verdicts (each checked in turn when it hits).
    #[cfg(debug_assertions)]
    fn suspended_step(&self, n: NodeId) -> bool {
        match self.graph.node(n).parent() {
            None => false,
            Some(p) => !self.block_guarded(p) && (self.directly_blocked(p) || self.suspended(p)),
        }
    }

    /// #664: `n` sits under a directly blocked tree ancestor (it is indirectly
    /// blocked). A guarded node never is, and the walk stops at a guarded ancestor.
    /// Memoised per trail generation, filled iteratively up the chain.
    fn suspended(&self, n: NodeId) -> bool {
        if !self.direct_block_possible() {
            return false;
        }
        if self.block_guarded(n) {
            self.block_refused.set(true);
            return false;
        }
        let outer = self.block_refused.replace(false);
        let mut path: Vec<NodeId> = Vec::new();
        let mut cur = n;
        let mut answer = false;
        loop {
            let hit = IndirectMemo::get(&self.indirect_memo.borrow().suspended, cur);
            if let Some((v, fragile)) = hit {
                #[cfg(debug_assertions)]
                if self.indirect_memo.borrow_mut().check_due() {
                    let flag = self.block_refused.get();
                    assert_eq!(
                        v,
                        self.suspended_step(cur),
                        "#664: stale suspended verdict at {cur:?} (a mutation the \
                         touched floor missed)"
                    );
                    self.block_refused.set(flag);
                }
                if fragile {
                    self.block_refused.set(true);
                }
                answer = v;
                break;
            }
            path.push(cur);
            debug_assert!(
                path.len() <= self.graph.len(),
                "parent-pointer cycle at {cur:?}"
            );
            let Some(p) = self.graph.node(cur).parent() else {
                break;
            };
            if path.len() > self.graph.len() || self.block_guarded(p) {
                self.block_refused.set(true);
                break;
            }
            if self.directly_blocked(p) {
                answer = true;
                break;
            }
            cur = p;
        }
        let refused = self.block_refused.get();
        self.block_refused.set(outer || refused || answer);
        let mut m = self.indirect_memo.borrow_mut();
        for q in path {
            IndirectMemo::put(&mut m.suspended, q, answer, refused);
        }
        answer
    }

    fn is_directly_blocked(&self, y: NodeId) -> bool {
        if self.anywhere_blocking {
            self.is_blocked_anywhere(y)
        } else {
            self.is_blocked_ancestor(y)
        }
    }

    /// Ancestor-scoped pair blocking — the historical default. `x'` ranges
    /// over `y`'s strict tree-ancestors only. See [`Self::is_blocked`] for the
    /// pairwise conditions (1)–(4).
    #[must_use]
    #[allow(clippy::similar_names)]
    fn is_blocked_ancestor(&self, y: NodeId) -> bool {
        crate::bump_counter!(self, is_blocked_calls);
        let yb = self.graph.blocking(y);
        let (Some(yp_id), Some(yr)) = (yb.parent, yb.parent_role) else {
            return false;
        };
        // #361/#362: a nominal node is never blocked (as in anywhere blocking).
        if self.nominal_block_guard && self.node_is_nominal(y) {
            return false;
        }
        let yl_sig = yb.label_sig;
        let yp_sig = self.graph.blocking(yp_id).label_sig;

        // Iterate strict tree-ancestors of y via the dense
        // `blocking` summary (24 bytes/node, ≥2 entries per cache
        // line) instead of the ~200-byte `Node`. This is the
        // exclusive-time hot path post-B.4 on pizza-shaped inputs.
        //
        // Subset prefilter: a sound necessary condition for
        // `L(y) ⊆ L(x')` is `yl_sig & !x_sig == 0` — if any bit set
        // in `yl_sig` is missing from the candidate's signature, at
        // least one label is missing too. Same for `L(parent(y)) ⊆
        // L(parent(x'))`. Only candidates that pass both prefilters
        // pay for a full `Node` load and the linear subset scan.
        let mut x_prime_id = yp_id;
        // Cycle detector. Strict tree-ancestors of y must be all
        // distinct; revisiting any node means parent pointers formed
        // a cycle. In debug, that's an invariant violation — fail
        // loudly with the chain so the creating mutation can be
        // identified. In release, fall back to a step-cap and return
        // "not blocked" so callers don't hang. This is a workaround,
        // not a fix: see TODO(blocking-cycle).
        let max_steps = self.graph.len();
        let mut visited: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
        let mut chain: Vec<NodeId> = vec![x_prime_id];
        let _ = (&mut visited, &mut chain); // referenced in debug_assert
        for _step in 0..=max_steps {
            let xb = self.graph.blocking(x_prime_id);
            if let (Some(xp_id), Some(xr)) = (xb.parent, xb.parent_role)
                && xr == yr
            {
                if (yl_sig & !xb.label_sig) != 0
                    || (yp_sig & !self.graph.blocking(xp_id).label_sig) != 0
                {
                    crate::bump_counter!(self, is_blocked_prefilter_rejects);
                } else {
                    crate::bump_counter!(self, is_blocked_subset_scans);
                    let y_labels = &self.graph.node(y).labels;
                    let x_labels = &self.graph.node(x_prime_id).labels;
                    if is_subset_sorted(y_labels, x_labels) {
                        let yp_labels = &self.graph.node(yp_id).labels;
                        let xp_labels = &self.graph.node(xp_id).labels;
                        if self.edges_block(y, yp_id, x_prime_id, xp_id)
                            && self.parents_block(x_prime_id, xp_id, yp_labels, xp_labels)
                        {
                            // #362: a nominal blocker, or either side standing for
                            // a nominal's `≤`-witness, is refused.
                            let refused = (self.nominal_block_guard
                                && self.node_is_nominal(x_prime_id))
                                || self.nn_guarded(y)
                                || self.nn_guarded(x_prime_id)
                                || (self.blocking_regime() && self.suspended(x_prime_id));
                            if !refused {
                                crate::bump_counter!(self, is_blocked_true);
                                self.note_block();
                                return true;
                            }
                            self.block_refused.set(true);
                        }
                    }
                }
            }
            match xb.parent {
                Some(next) => {
                    debug_assert!(
                        visited.insert(x_prime_id),
                        "parent-pointer cycle: y={} chain={:?} revisiting={}",
                        y.index(),
                        chain.iter().map(|n| n.index()).collect::<Vec<_>>(),
                        x_prime_id.index()
                    );
                    chain.push(next);
                    x_prime_id = next;
                }
                None => return false,
            }
        }
        false
    }

    /// #361/#362: for each `≤n R.C` at a nominal neighbour `w` of `v` that counts
    /// `v` (`v` an `R`-neighbour of `w` without `¬C`), whether `w` has more than `n`
    /// such neighbours. `None` when the guard is off or nothing counts `v`.
    ///
    /// #555 ([`nn_cascade_enabled`]): `w` may also be a tree child of `v` that is
    /// itself guarded ([`Self::nn_guarded`]), the SHOIQ NN-rule's cascade. The
    /// walk goes from `v` to its children only, and a node already on the walk is
    /// not entered again, so it ends even on a parent-pointer cycle.
    ///
    /// For `C = ⊤` with `¬⊤ = ⊥` registered (every `≤n R.⊤` the reasoner
    /// prepares), this already counts every `R`-neighbour, which agrees with
    /// [`top_filler_enabled`] (#382). A `≤n R.⊤` first interned by a query has no
    /// registered complement and is skipped here while #382 counts it: that can
    /// only keep a node unblocked longer, never add a clash.
    fn nominal_max_overfull(&self, v: NodeId) -> Option<bool> {
        let got = self.nominal_max_overfull_fast(v);
        #[cfg(debug_assertions)]
        if self.nn_reference_due() {
            assert_eq!(
                got,
                self.nominal_max_overfull_reference(v),
                "#490 B2 / #563: nominal_max_overfull differs from its from-scratch \
                 reference at {v:?} (a stale `nn_memo` entry if it was a hit)"
            );
        }
        got
    }

    /// #563: whether the debug differential runs the from-scratch reference on
    /// this call. The reference walks the whole counted subtree, so on a deep chain
    /// it costs `O(n)` per call: every call for the first 4096, then every 64th.
    #[cfg(debug_assertions)]
    fn nn_reference_due(&self) -> bool {
        let k = self.nn_reference_calls.get();
        self.nn_reference_calls.set(k + 1);
        k < 4096 || k.is_multiple_of(64)
    }

    /// [`Self::nominal_max_overfull`] without the work that cannot change its
    /// answer (#490 lever B2). A `≤` label matters only if its candidate set holds
    /// `v`, so that is checked first, from `w`'s own neighbour list, before walking
    /// `w`'s neighbourhood; and the walk stops once the set holds `n + 1` distinct
    /// candidates (with `v` among them, it is over-full).
    fn nominal_max_overfull_fast(&self, v: NodeId) -> Option<bool> {
        if !self.nominal_block_guard || self.nominal_label_at.is_none() {
            // #563: without a nominal on the trail no node is one, so nothing
            // counts `v` (also when the pool has no nominal at all).
            return None;
        }
        if !self.nn_cascade {
            return self.nominal_max_overfull_level_fast(v);
        }
        self.nn_fill(v);
        match self.nn_memo.borrow().1.get(&v) {
            Some(NnState::Done(got)) => *got,
            _ => unreachable!("nn_fill computes its root"),
        }
    }

    /// #555: whether the cascade may treat `w` as a holder for `v`: a live,
    /// non-nominal tree child of `v` with a `≤` that counts `v`. Its guardedness
    /// decides the rest ([`Self::nn_child_guarded`]).
    fn nn_cascade_candidate(&self, w: NodeId, v: NodeId) -> bool {
        w != v
            && self.graph.node(w).parent() == Some(v)
            && !self.node_is_nominal(w)
            && self.max_label_counts(w, v)
    }

    /// Whether a `≤n R.C` label of `w` counts `v`: `v` is an `R`-neighbour of `w`
    /// without `¬C` (the test the count below makes for its candidates).
    fn max_label_counts(&self, w: NodeId, v: NodeId) -> bool {
        let wn = self.graph.node(w);
        let vn = self.graph.node(v);
        wn.labels.iter().any(|&c| {
            let ConceptExpr::Max(_, role, body) = self.pool.get(c) else {
                return false;
            };
            if self.dkey_range_of(*body).is_some() {
                return false;
            }
            let Some(comp) = self.complement_of(*body) else {
                return false;
            };
            !vn.has_label(comp)
                && wn.neighbours().any(|(seen, x)| {
                    self.live_neighbour(x) == Some(v) && self.edge_satisfies(seen, *role)
                })
        })
    }

    /// #555: the memoised guardedness of a cascade holder `w`, as
    /// [`Self::nn_fill`] left it. A node still on the fill's stack (a parent-pointer
    /// cycle) is not a holder.
    fn nn_child_guarded(&self, w: NodeId) -> bool {
        matches!(
            self.nn_memo.borrow().1.get(&w),
            Some(NnState::Done(Some(false)))
        )
    }

    /// #555: compute [`Self::nominal_max_overfull`] for `v` and, first, for every
    /// cascade holder below it, into `nn_memo` for this trail generation.
    /// Iterative post-order, so a deep counted chain cannot overflow the stack, and
    /// each node is computed once per generation.
    fn nn_fill(&self, v: NodeId) {
        let generation = self.trail.nn_generation();
        {
            let mut memo = self.nn_memo.borrow_mut();
            if memo.0 != generation {
                memo.0 = generation;
                memo.1.clear();
            }
            if memo.1.contains_key(&v) {
                return;
            }

            memo.1.insert(v, NnState::Pending);
        }
        let mut stack: Vec<(NodeId, bool)> = vec![(v, false)];
        while let Some((x, expanded)) = stack.pop() {
            if expanded {
                #[cfg(test)]
                self.nn_levels.set(self.nn_levels.get() + 1);
                let got = self.nominal_max_overfull_level_fast(x);
                self.nn_memo.borrow_mut().1.insert(x, NnState::Done(got));
                continue;
            }
            stack.push((x, true));
            if self.graph.node(x).is_redirected() {
                continue;
            }
            for (_, w) in self.graph.node(x).neighbours() {
                let Some(w) = self.live_neighbour(w) else {
                    continue;
                };
                // #563: the parent test first, before hashing: most neighbours
                // are not tree children of `x`.
                if self.graph.node(w).parent() != Some(x)
                    || self.nn_memo.borrow().1.contains_key(&w)
                    || !self.nn_cascade_candidate(w, x)
                {
                    continue;
                }
                self.nn_memo.borrow_mut().1.insert(w, NnState::Pending);
                stack.push((w, false));
            }
        }
    }

    /// One level of [`Self::nominal_max_overfull_fast`]: the `≤` labels at `v`'s
    /// nominal neighbours and, under the cascade, at its guarded holders (read
    /// from `nn_memo`, which [`Self::nn_fill`] filled first).
    fn nominal_max_overfull_level_fast(&self, v: NodeId) -> Option<bool> {
        crate::bump_counter!(self, nmo_calls);
        // #486: `live_neighbour` never yields a redirected node, so a redirected
        // `v` is never a candidate and the reference returns `None` for it. Saying
        // so here lets the precheck below compare raw ids first.
        if self.graph.node(v).is_redirected() {
            return None;
        }
        let mut found = None;
        for (_, w) in self.graph.node(v).neighbours() {
            // #486: resolve the entry, as the inner count does.
            let Some(w) = self.live_neighbour(w) else {
                continue;
            };
            // #555: a non-nominal `w` counts only as a cascade holder, decided at
            // its first `≤` that counts `v` (most nodes have none).
            let mut holder = if self.node_is_nominal(w) {
                Some(true)
            } else if self.nn_cascade && self.graph.node(w).parent() == Some(v) {
                None
            } else {
                continue;
            };
            let wn = self.graph.node(w);
            for &c in &wn.labels {
                let ConceptExpr::Max(n, role, body) = self.pool.get(c) else {
                    continue;
                };
                if self.dkey_range_of(*body).is_some() {
                    continue;
                }
                let Some(comp) = self.complement_of(*body) else {
                    continue;
                };
                // `v` is a candidate iff some `(seen, x)` in `w`'s list that resolves
                // to `v` (#486) satisfies the role and `v` lacks `¬C`: exactly
                // `cands.contains(&v)` below. `v` is live, so an entry resolves to
                // `v` iff it is `v` itself or a redirected node: the raw pass costs
                // what #515's did, and only a miss looks at redirected entries. The
                // role is tested last there: `edge_satisfies` is a hierarchy lookup,
                // dearer than the node load, and testing it first on every entry of
                // a nominal cost ~23% more instructions on wine than this order did.
                let v_counts = !self.graph.node(v).has_label(comp)
                    && (wn
                        .neighbours()
                        .any(|(seen, x)| x == v && self.edge_satisfies(seen, *role))
                        || wn.neighbours().any(|(seen, x)| {
                            self.graph.node(x).is_redirected()
                                && self.live_neighbour(x) == Some(v)
                                && self.edge_satisfies(seen, *role)
                        }));
                if !v_counts {
                    crate::bump_counter!(self, nmo_label_skipped_v);
                    continue;
                }
                if !*holder.get_or_insert_with(|| self.nn_child_guarded(w)) {
                    break;
                }
                let limit = *n as usize;
                let mut cands: Vec<NodeId> = Vec::new();
                let mut over = false;
                for (seen, x) in wn.neighbours() {
                    // The role first, as #515 had it: it reads only `seen`.
                    if !self.edge_satisfies(seen, *role) {
                        continue;
                    }
                    // #486: count the live individual, once (see `live_neighbour`).
                    let Some(x) = self.live_neighbour(x) else {
                        continue;
                    };
                    if !self.graph.node(x).has_label(comp) && !cands.contains(&x) {
                        cands.push(x);
                        if cands.len() > limit {
                            over = true;
                            break;
                        }
                    }
                }
                if over {
                    crate::bump_counter!(self, nmo_early_exit);
                    return Some(true);
                }
                found = Some(false);
            }
        }
        found
    }

    /// The pre-#490-B2 form of [`Self::nominal_max_overfull`], kept as the
    /// reference for its debug differential.
    ///
    /// #563: independent of the fast form's state. It does not read `nn_memo` or
    /// `nominal_label_at`, and it does not use [`Self::nn_cascade_candidate`] /
    /// [`Self::max_label_counts`]. It walks the cascade from scratch: post-order
    /// over tree children with its own visited set and its own answers, deciding
    /// whether a child is a holder with the same full candidate count the level
    /// uses. A node already on the walk (a parent-pointer cycle) is not a holder,
    /// as in [`Self::nn_fill`].
    #[cfg(any(test, debug_assertions))]
    fn nominal_max_overfull_reference(&self, v: NodeId) -> Option<bool> {
        if !self.nominal_block_guard {
            return None;
        }
        if !self.nn_cascade {
            return self.nominal_max_overfull_level_reference(v, &|_| false);
        }
        let mut answers: HashMap<NodeId, Option<bool>> = HashMap::new();
        let mut visited: HashSet<NodeId> = HashSet::new();
        visited.insert(v);
        let mut stack: Vec<(NodeId, bool)> = vec![(v, false)];
        while let Some((x, expanded)) = stack.pop() {
            if expanded {
                let got = self.nominal_max_overfull_level_reference(x, &|w| {
                    answers.get(&w) == Some(&Some(false))
                });
                answers.insert(x, got);
                continue;
            }
            stack.push((x, true));
            if self.graph.node(x).is_redirected() {
                continue;
            }
            for (_, w) in self.graph.node(x).neighbours() {
                let Some(w) = self.live_neighbour(w) else {
                    continue;
                };
                if w == x
                    || self.graph.node(w).parent() != Some(x)
                    || self.node_is_nominal(w)
                    || visited.contains(&w)
                    || !self.max_counts_reference(w, x)
                {
                    continue;
                }
                visited.insert(w);
                stack.push((w, false));
            }
        }
        answers[&v]
    }

    /// #563: the reference's holder test: some `≤n R.C` at `w` (not a
    /// datatype key, with a registered `¬C`) whose full candidate set holds `v`.
    #[cfg(any(test, debug_assertions))]
    fn max_counts_reference(&self, w: NodeId, v: NodeId) -> bool {
        self.graph.node(w).labels.iter().any(|&c| {
            let ConceptExpr::Max(_, role, body) = self.pool.get(c) else {
                return false;
            };
            if self.dkey_range_of(*body).is_some() {
                return false;
            }
            let Some(comp) = self.complement_of(*body) else {
                return false;
            };
            self.max_candidates_reference(w, *role, comp).contains(&v)
        })
    }

    /// The live `role`-neighbours of `w` without `comp`, each once (#486).
    #[cfg(any(test, debug_assertions))]
    fn max_candidates_reference(&self, w: NodeId, role: Role, comp: ConceptId) -> Vec<NodeId> {
        let mut cands: Vec<NodeId> = Vec::new();
        for (seen, x) in self.graph.node(w).neighbours() {
            let Some(x) = self.live_neighbour(x) else {
                continue;
            };
            if self.edge_satisfies(seen, role)
                && !self.graph.node(x).has_label(comp)
                && !cands.contains(&x)
            {
                cands.push(x);
            }
        }
        cands
    }

    /// One level of the reference: `child_guarded(w)` answers for a cascade
    /// holder `w`, a non-nominal tree child of `v`.
    #[cfg(any(test, debug_assertions))]
    fn nominal_max_overfull_level_reference(
        &self,
        v: NodeId,
        child_guarded: &dyn Fn(NodeId) -> bool,
    ) -> Option<bool> {
        let mut found = None;
        for (_, w) in self.graph.node(v).neighbours() {
            // #486: resolve the entry, as the inner count does.
            let Some(w) = self.live_neighbour(w) else {
                continue;
            };
            let mut holder = if self.node_is_nominal(w) {
                Some(true)
            } else if self.nn_cascade && self.graph.node(w).parent() == Some(v) {
                None
            } else {
                continue;
            };
            for &c in &self.graph.node(w).labels {
                let ConceptExpr::Max(n, role, body) = self.pool.get(c) else {
                    continue;
                };
                if self.dkey_range_of(*body).is_some() {
                    continue;
                }
                // The choose rule skips a `≤` with no registered complement;
                // so does this count, so the two agree label by label.
                let Some(comp) = self.complement_of(*body) else {
                    continue;
                };
                let cands = self.max_candidates_reference(w, *role, comp);
                if cands.contains(&v) {
                    if !*holder.get_or_insert_with(|| child_guarded(w)) {
                        break;
                    }
                    let over = cands.len() > *n as usize;
                    if over {
                        return Some(true);
                    }
                    found = Some(false);
                }
            }
        }
        found
    }

    /// #361/#362: `v` stands in for a nominal individual's `≤`-witness and must be
    /// neither blocked nor a blocker: a `≤n R.C` at a nominal neighbour counts `v`
    /// and is not over-full. Over-full, the guard lifts so blocking bounds the
    /// chain until the `≤` merges.
    fn nn_guarded(&self, v: NodeId) -> bool {
        self.nominal_max_overfull(v) == Some(false)
    }

    /// Whether `RUSTDL_NOMINAL_BLOCK_GUARD` is on (cached).
    pub(crate) fn nominal_block_guard(&self) -> bool {
        self.nominal_block_guard
    }

    /// #460: whether a node's node-local label rules run to a fixpoint before it
    /// generates. Only on a pool with nominals, where a nominal can reach a node
    /// through a chain of told subsumptions (`C4 ⊑ C7 ⊑ C3 ≡ {a}`) that one round of
    /// the concept rules unfolds a step at a time; generating before the chain
    /// lands builds a successor that [`Self::awaits_nominal_merge`] would have held
    /// back ([`nominal_merge_first_enabled`]).
    pub(crate) fn settles_labels_before_generating(&self) -> bool {
        self.nominal_merge_first && !self.pool.nominal_ids().is_empty()
    }

    /// #460: whether `node` carries a nominal `{a}` whose canonical node is another
    /// node it can merge with, so [`crate::rules::apply_nominal_assignment`] will
    /// fold it into that node in this same rule pass. The generating rules wait for
    /// that merge: a successor built here first is moved onto the nominal, where it
    /// carries the same labels and builds the next one, without end
    /// ([`nominal_merge_first_enabled`]).
    ///
    /// A pair marked distinct is never waited on: its merge is refused (a clash), so
    /// the node keeps generating as before and never waits for a merge that cannot
    /// come.
    pub(crate) fn awaits_nominal_merge(&self, node: NodeId) -> bool {
        if !self.nominal_merge_first {
            return false;
        }
        let nominals = self.pool.nominal_ids();
        if nominals.is_empty() {
            return false;
        }
        let here = self.resolve(node);
        let waits_on = |c: ConceptId| match self.pool.get(c) {
            ConceptExpr::Nominal(i) => self.graph.nominal_node(*i).is_some_and(|other| {
                let other = self.resolve(other);
                other != here && !self.are_distinct(here, other)
            }),
            _ => false,
        };
        let labels = &self.graph.node(node).labels;
        // As in `node_is_nominal` (#288): few nominal concepts, so look each up in
        // the sorted labels unless the node has fewer labels than that.
        if nominals.len() <= labels.len() {
            nominals
                .iter()
                .any(|&n| labels.binary_search(&n).is_ok() && waits_on(n))
        } else {
            labels.iter().any(|&c| waits_on(c))
        }
    }

    /// Whether `≤n` merges use exact distinctness deps (#370,
    /// [`merge_exact_deps_enabled`], cached at construction).
    pub(crate) fn merge_exact_deps(&self) -> bool {
        self.merge_exact_deps
    }

    /// #473: whether `node` waits to generate because it carries an open `Or` with a
    /// nominal disjunct ([`Self::has_open_nominal_disjunction`]). Such a node is not
    /// yet bound to a nominal, so [`Self::awaits_nominal_merge`] does not hold it
    /// back; a successor built now is moved onto the nominal once the search picks
    /// that disjunct, and builds the next one there, without end
    /// ([`nominal_disjunction_wait_enabled`]).
    ///
    /// The wait only defers. The search branches on every open `Or` of every
    /// non-redirected node before it answers `Sat`, so no `Sat` is reached while a
    /// node waits. Picking a disjunct closes the `Or` and dirties the node: a nominal
    /// disjunct then merges first (#460), and any other lets the node generate.
    ///
    /// Only a materialized `Or` counts. An `Or` concept-rule conclusion is added at
    /// stable state, so a fresh node may generate once before it lands; blocking
    /// bounds that, and from then on the node waits. Also waiting on the pending
    /// conclusion (as `RUSTDL_NOMINAL_FIRST`'s [`Self::has_pending_nominal_disjunction`]
    /// does) changed no test or reproducer and costs a rule lookup per atomic label
    /// on every visit.
    pub(crate) fn awaits_nominal_disjunction(&self, node: NodeId) -> bool {
        self.nominal_disjunction_wait
            && !self.pool.nominal_ids().is_empty()
            && self.has_open_nominal_disjunction(node)
    }

    /// #474: whether a node that merges into a nominal's canonical node first has
    /// its blockable subtree pruned ([`nominal_merge_prune_enabled`]).
    pub(crate) fn nominal_merge_prune(&self) -> bool {
        self.nominal_merge_prune
    }

    /// Test-only override of the cached `RUSTDL_NOMINAL_MERGE_PRUNE`.
    #[cfg(test)]
    pub(crate) fn set_nominal_merge_prune(&mut self, on: bool) {
        self.nominal_merge_prune = on;
    }

    /// #485: whether `apply_forall` also reads a `≤0 R.C` label as `∀R.¬C`
    /// ([`max_zero_forall_enabled`]).
    pub(crate) fn max_zero_forall(&self) -> bool {
        self.max_zero_forall
    }

    /// Test-only override of the cached `RUSTDL_MAX_ZERO_FORALL`.
    #[cfg(test)]
    pub(crate) fn set_max_zero_forall(&mut self, on: bool) {
        self.max_zero_forall = on;
    }

    /// Test-only override of the cached `RUSTDL_NOMINAL_DISJUNCTION_WAIT`, so tests
    /// do not set a process-wide env var under parallel test threads.
    #[cfg(test)]
    pub(crate) fn set_nominal_disjunction_wait(&mut self, on: bool) {
        self.nominal_disjunction_wait = on;
    }

    /// Test-only override of the cached `RUSTDL_MERGE_EXACT_DEPS`, so tests do
    /// not set a process-wide env var under parallel test threads.
    #[cfg(test)]
    pub(crate) fn set_merge_exact_deps(&mut self, on: bool) {
        self.merge_exact_deps = on;
    }

    /// #362: generation (`∃`, `≥n`) waits at `v` while a `≤` at a nominal neighbour
    /// that counts `v` is over-full, so the merge runs before `v` makes a child a
    /// later merge would reparent (the SHOIQ priority of the `≤`/o-rules over the
    /// generating rules). Deferral only: a deferring rule registers `v` with
    /// [`Self::note_blocked_skip`], so incremental saturation revisits it. If the
    /// `≤` stops being over-full other than by a merge at its holder (which dirties
    /// every neighbour), the revisit comes from the `Sat`-leaf re-saturation
    /// (`RUSTDL_SAT_LEAF_RESATURATE`, default ON), as for any blocked skip.
    pub(crate) fn defer_generation_at_overfull_nominal(&self, v: NodeId) -> bool {
        self.nominal_max_overfull(v) == Some(true)
    }

    /// True iff any label of `node` is a [`ConceptExpr::Nominal`] — i.e. the
    /// node is pinned to a specific individual `{a}`. Such nodes are excluded
    /// from anywhere blocking on BOTH sides (a nominal node is an unsound
    /// blocker, and a nominal node must not itself be blocked) because the
    /// loop-back model trick that justifies pair blocking does not hold for a
    /// node whose extension is forced to a single named individual.
    #[must_use]
    pub(crate) fn node_is_nominal(&self, node: NodeId) -> bool {
        let labels = &self.graph.node(node).labels;
        // #288: an ontology has few nominal concepts, so look each one up in
        // the sorted labels instead of reading every label's expression. The
        // two branches return the same answer.
        let nominals = self.pool.nominal_ids();
        if nominals.len() <= labels.len() {
            nominals.iter().any(|n| labels.binary_search(n).is_ok())
        } else {
            labels
                .iter()
                .any(|&c| matches!(self.pool.get(c), owl_dl_core::ConceptExpr::Nominal(_)))
        }
    }

    /// Anywhere-scoped pair blocking (Motik/Shearer/Horrocks). `y` is blocked
    /// by ANY node `x'` *created strictly before* `y` (i.e. `x'.index() <
    /// y.index()`, which is exactly creation order — see graph.rs
    /// `push_node_with_parent`) satisfying the SAME pairwise conditions (1)–(4)
    /// as [`Self::is_blocked`], MINUS the following candidate exclusions:
    ///
    /// - roots/orphans (`parent == None`) — condition (1);
    /// - redirected nodes (`merged_into.is_some()`) — stale, state moved to the
    ///   representative;
    /// - nominal-labelled nodes ([`Self::node_is_nominal`]) — unsound blocker.
    ///
    /// A nominal `y` is never blocked (same reason). The strict
    /// `x'.index() < y.index()` order makes the blocking relation acyclic, so a
    /// terminating completion is guaranteed.
    ///
    /// SOUNDNESS NOTE (#664 v5): in the blocking regime a node under a directly
    /// blocked ancestor IS suspended (indirect blocking), so a candidate's labels can
    /// be stale: the classic anywhere-blocking bug. The candidate loop therefore refuses
    /// a suspended `x'` (`st_uv` read satisfiable without that refusal). Outside the
    /// regime nothing is suspended: generation is gated only on the direct check, every
    /// non-directly-blocked node is fully expanded, and any candidate passing (1)–(4)
    /// has a complete label set.
    ///
    /// In the regime a nominal does not count a blocked `y` (or a node under it) as its
    /// `∃`/`≥` witness ([`Self::blocked_witness`]): siblings pair up only here, and the
    /// blocker's copy would drop `y`'s edge to the nominal (`nc1`).
    #[must_use]
    #[allow(clippy::similar_names)]
    fn is_blocked_anywhere(&self, y: NodeId) -> bool {
        crate::bump_counter!(self, is_blocked_calls);
        let yb = self.graph.blocking(y);
        let (Some(yp_id), Some(yr)) = (yb.parent, yb.parent_role) else {
            return false;
        };
        // A nominal `y` denotes a fixed individual and must not be blocked.
        if self.node_is_nominal(y) {
            return false;
        }
        if self.nn_guarded(y) {
            self.block_refused.set(true);
            return false;
        }
        let yl_sig = yb.label_sig;
        let yp_sig = self.graph.blocking(yp_id).label_sig;

        // Phase B: iterate ONLY the candidate bucket for `y`'s parent_role
        // (condition (2) holds by construction — every node in the bucket was
        // created with role `yr`), so this is O(bucket) not O(N). The bucket is
        // ascending (creation order); the strict `cand.index() < y.index()`
        // guard is the termination/acyclicity bound AND skips `y` itself and
        // any later node. Conditions (3)/(4) are the subset checks; the
        // `label_sig` prefilter is identical to the ancestor path.
        //
        // `block_candidates` returns an empty slice when the index is disabled,
        // so this loop is correct only with the index maintained — which
        // `set_anywhere_blocking` / `with_block_index(true)` guarantee whenever
        // `anywhere_blocking` is on.
        for &x_prime_id in self.graph.block_candidates(yr) {
            if x_prime_id.index() >= y.index() {
                // Bucket is ascending: nothing past here is an earlier node.
                break;
            }
            let xb = self.graph.blocking(x_prime_id);
            // (1) candidate must be a non-root with its own creator.
            let Some(xp_id) = xb.parent else {
                continue;
            };
            // Exclude redirected (merged-away) candidates: their live state
            // lives on the representative, so their own label set is stale.
            // Also a candidate whose parent was pruned (#362).
            if self.graph.node(x_prime_id).is_redirected() || self.graph.node(xp_id).is_redirected()
            {
                continue;
            }
            // `label_sig` subset prefilter (necessary condition for (3)/(4)).
            if (yl_sig & !xb.label_sig) != 0
                || (yp_sig & !self.graph.blocking(xp_id).label_sig) != 0
            {
                crate::bump_counter!(self, is_blocked_prefilter_rejects);
                continue;
            }
            // Exclude nominal-labelled candidates (unsound blockers).
            if self.node_is_nominal(x_prime_id) {
                continue;
            }
            crate::bump_counter!(self, is_blocked_subset_scans);
            let y_labels = &self.graph.node(y).labels;
            let x_labels = &self.graph.node(x_prime_id).labels;
            if is_subset_sorted(y_labels, x_labels) {
                let yp_labels = &self.graph.node(yp_id).labels;
                let xp_labels = &self.graph.node(xp_id).labels;
                // #664: a suspended (indirectly blocked) node is not a blocker: its
                // subtree has stopped, so its labels are stale (`st_uv`).
                if self.edges_block(y, yp_id, x_prime_id, xp_id)
                    && self.parents_block(x_prime_id, xp_id, yp_labels, xp_labels)
                {
                    if self.nn_guarded(x_prime_id)
                        || (self.blocking_regime() && self.suspended(x_prime_id))
                    {
                        self.block_refused.set(true);
                    } else {
                        crate::bump_counter!(self, is_blocked_true);
                        self.note_block();
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Add concept `c` to `node`'s label list if not already present.
    ///
    /// Returns `true` if the label was newly inserted, `false` if it
    /// was already there. Records a [`TrailEntry::LabelAdded`] on
    /// insertion. The new label's [`crate::DepSet`] is empty —
    /// callers that know which branch decisions the derivation
    /// depended on should use [`Self::add_label_with_deps`] instead.
    ///
    /// `c` must be in NNF; debug-asserted at the boundary so any rule
    /// that forgets to normalize is caught in tests but pays no cost
    /// in release.
    pub fn add_label(&mut self, node: NodeId, c: ConceptId) -> bool {
        self.add_label_with_deps(node, c, &[])
    }

    /// Like [`Self::add_label`] but attaches `deps` to the new label
    /// (empty for deterministic-rule conclusions; non-empty for
    /// branch-decision-derived labels). On duplicate add the existing
    /// `DepSet` is preserved — widening will arrive with the per-rule
    /// propagation commit (see `docs/phase4-backjumping-plan.md`).
    pub fn add_label_with_deps(&mut self, node: NodeId, c: ConceptId, deps: &[u32]) -> bool {
        crate::bump_counter!(self, add_label_calls);
        debug_assert!(
            is_nnf(c, self.pool),
            "TableauContext::add_label received non-NNF concept"
        );
        let n = self.graph.node_mut(node);
        match n.labels.binary_search(&c) {
            Ok(_) => false,
            Err(pos) => {
                n.labels.insert(pos, c);
                let mut owned: crate::graph::DepSet = crate::graph::DepSet::from_slice(deps);
                owned.sort_unstable();
                owned.dedup();
                n.label_deps.insert(pos, owned);
                let b = self.graph.blocking_mut(node);
                b.label_sig |= crate::graph::label_sig_bit(c);
                b.label_hash ^= crate::graph::label_hash_bit(c);
                // #563: the first nominal on the trail turns the NN guard on; see
                // `nominal_label_at`.
                if self.nominal_label_at.is_none()
                    && !self.pool.nominal_ids().is_empty()
                    && matches!(self.pool.get(c), ConceptExpr::Nominal(_))
                {
                    self.nominal_label_at = Some(self.trail.len());
                }
                if self.nn_label_is_quiet(c) {
                    self.trail.record_quiet_label(node, c);
                } else {
                    self.trail
                        .record(TrailEntry::LabelAdded { node, concept: c });
                }
                crate::bump_counter!(self, add_label_inserted);
                // Worklist: any rule keyed on the node's label set
                // (and-decomposition, ∀-propagation, atomic-class
                // triggers, existentials, cardinality, …) must
                // re-fire after a new label appears.
                self.graph.set_dirty(node, true);
                self.touch(&[node]);
                true
            }
        }
    }

    /// Append `(role, target)` to `from`'s edge list, mirror it as
    /// `(role, from)` on `target.in_edges`, and record one trail
    /// entry covering both. Rollback pops both halves in reverse —
    /// see [`crate::TrailEntry::EdgeAdded`].
    ///
    /// Edges are not deduplicated here — distinct role assertions
    /// between the same nodes can be meaningful for cardinality
    /// reasoning later. Higher-level rules can check before adding.
    pub fn add_edge(&mut self, from: NodeId, role: RoleId, target: NodeId) {
        self.add_edge_with_deps(from, role, target, &[]);
    }

    /// Like [`Self::add_edge`] but attaches `deps` (the branch
    /// decisions whose firing produced this edge) to both the
    /// outgoing and the mirror incoming slot. Phase 4 DDB will read
    /// these on clash to compute the clash's full dependency set.
    pub fn add_edge_with_deps(&mut self, from: NodeId, role: RoleId, target: NodeId, deps: &[u32]) {
        self.add_edge_inner(from, role, target, deps);
    }

    fn add_edge_inner(&mut self, from: NodeId, role: RoleId, target: NodeId, deps: &[u32]) {
        crate::bump_counter!(self, add_edge_calls);
        let mut owned: crate::graph::DepSet = crate::graph::DepSet::from_slice(deps);
        owned.sort_unstable();
        owned.dedup();
        let from_node = self.graph.node_mut(from);
        from_node.edges.push((role, target));
        from_node.edge_deps.push(owned.clone());
        let target_node = self.graph.node_mut(target);
        target_node.in_edges.push((role, from));
        target_node.in_edge_deps.push(owned);
        self.trail
            .record(TrailEntry::EdgeAdded { from, role, target });
        self.touch(&[from, target]);
        // Worklist: rules that read edges on either endpoint must
        // re-fire (apply_forall, apply_role_*, apply_role_chains,
        // apply_exists witness check, apply_min/max cardinality
        // counting).
        self.graph.set_dirty(from, true);
        if target != from {
            self.graph.set_dirty(target, true);
        }
    }

    /// Mark `a` and `b` as denoting distinct individuals, with no deps.
    /// Equivalent to `mark_distinct_with_deps(a, b, &[])`: for marks that
    /// hold before any decision (asserted `DifferentIndividuals`). With exact
    /// deps (the default since #490) a clash on this mark rests on nothing, so
    /// calling it under a decision is unsound; use `mark_distinct_with_deps`.
    pub fn mark_distinct(&mut self, a: NodeId, b: NodeId) {
        debug_assert!(
            !self.merge_exact_deps || self.active_branches.is_empty(),
            "mark_distinct under a decision with exact deps: the mark needs its deps"
        );
        self.mark_distinct_with_deps(a, b, &[]);
    }

    /// Mark `a` and `b` as denoting distinct individuals. Symmetric.
    /// Idempotent: a no-op if the pair is already marked, which keeps the
    /// first mark's deps. That is sound with the LIFO trail: a later reason
    /// is undone no later than the mark itself, and the first reason holds
    /// as long as the mark exists. Records a [`TrailEntry::DistinctMarked`]
    /// when the mark is fresh.
    ///
    /// `deps` are the decisions the mark depends on (#370). They are stored
    /// only with `RUSTDL_MERGE_EXACT_DEPS` on; otherwise an empty set is kept,
    /// so the two vectors stay in lockstep at no cost.
    pub fn mark_distinct_with_deps(&mut self, a: NodeId, b: NodeId, deps: &[u32]) {
        if a == b || self.are_distinct(a, b) {
            return;
        }
        let deps = if self.merge_exact_deps {
            DepSet::from_slice(deps)
        } else {
            DepSet::new()
        };
        let na = self.graph.node_mut(a);
        na.inequalities.push(b);
        na.inequality_deps.push(deps.clone());
        let nb = self.graph.node_mut(b);
        nb.inequalities.push(a);
        nb.inequality_deps.push(deps);
        self.trail.record(TrailEntry::DistinctMarked { a, b });
        self.touch(&[a, b]);
    }

    /// The deps of the mark `a ≠ b` (#370): empty when the pair is not
    /// marked, or when `RUSTDL_MERGE_EXACT_DEPS` is off.
    #[must_use]
    pub fn distinct_deps(&self, a: NodeId, b: NodeId) -> DepSet {
        let n = self.graph.node(a);
        n.inequalities
            .iter()
            .position(|&x| x == b)
            .map(|i| n.inequality_deps[i].clone())
            .unwrap_or_default()
    }

    /// True iff `a` and `b` are known distinct via a prior
    /// [`Self::mark_distinct`].
    #[must_use]
    pub fn are_distinct(&self, a: NodeId, b: NodeId) -> bool {
        self.graph.node(a).inequalities().contains(&b)
    }

    /// Set `node` as the canonical witness for nominal `individual`.
    /// Idempotent: a no-op if already set to `node`. Records a
    /// [`TrailEntry::NominalAssigned`] when the mapping changes.
    pub fn assign_nominal(&mut self, individual: IndividualId, node: NodeId) {
        let prior = self.graph.nominals.get(&individual).copied();
        if prior == Some(node) {
            return;
        }
        self.graph.nominals.insert(individual, node);
        self.trail
            .record(TrailEntry::NominalAssigned { individual, prior });
        // Only `apply_nominal_assignment` reads the map, at nodes carrying the
        // nominal, and those are touched by their own label additions and
        // merges (#309 review). Touching every node here was O(N²) when the
        // reasoner seeds an ABox.
        match prior {
            Some(prior) => self.touch(&[prior, node]),
            None => self.touch(&[node]),
        }
    }

    /// Follow the merge-redirect chain for `node` until an
    /// unmerged node is reached. Returns `node` unchanged if it
    /// has no `merged_into` link.
    #[must_use]
    pub fn resolve(&self, node: NodeId) -> NodeId {
        let mut cur = node;
        while let Some(next) = self.graph.node(cur).merged_into() {
            cur = next;
        }
        cur
    }

    /// #486: the live individual a neighbour entry `w` stands for, for the
    /// `≤`-witness scans ([`crate::rules::max_witnesses`],
    /// `nominal_max_overfull`). A live entry (the hot path) is returned as is. A
    /// pruned node stands for nothing, since its facts went with its subtree, so
    /// it gives `None`. A merged one gives its representative, unless that is
    /// pruned. A merge identifies the two individuals, so an edge recorded to
    /// `w` is an edge to its representative.
    ///
    /// A neighbour entry to a redirected node is a stale leftover: merge and
    /// prune remove both mirrors of every edge they touch. It was observed once
    /// (#38) and looks closed at the source since #284 (rules no longer fire on
    /// merged-away nodes). Counted raw, such an entry made one individual two
    /// witnesses, and a `≤` merge could then fold a live node into a dead one
    /// and leave a redirect cycle (#486). A stale self-loop entry is seen in its
    /// own direction only, which can under-count a `≤` on the opposite role: a
    /// miss, never a false positive.
    #[must_use]
    pub(crate) fn live_neighbour(&self, w: NodeId) -> Option<NodeId> {
        let n = self.graph.node(w);
        if !n.is_redirected() {
            return Some(w);
        }
        if n.pruned {
            return None;
        }
        let r = self.resolve(w);
        (!self.graph.node(r).pruned).then_some(r)
    }

    /// Merge `source` into `target`. After this call:
    /// - every label of `source` is also a label of `target` (or
    ///   was already);
    /// - every outgoing edge `source —r→ x` is re-anchored as
    ///   `target —r→ x`;
    /// - every incoming edge `y —r→ source` is re-anchored as
    ///   `y —r→ target`;
    /// - every distinct-mark on `source` is also a distinct-mark
    ///   on `target`;
    /// - every node whose parent was `source` now has parent
    ///   `target`;
    /// - `source.merged_into` becomes `Some(target)`.
    ///
    /// Returns `true` if the merge happened, `false` if it was
    /// rejected because `source` and `target` are already known
    /// distinct (signalling an inequality clash to the caller).
    /// All mutations are recorded on the trail so rollback restores
    /// the prior state.
    /// Convenience wrapper: merge with no extra merge-condition deps.
    /// Equivalent to `merge_into_with_deps(source, target, &[])`. Use
    /// `merge_into_with_deps` when the merge is conditional on branch
    /// decisions whose ids should follow the moved labels and edges: a merge
    /// made under a decision with no deps lets a clash on the moved facts
    /// back-jump past that decision.
    #[allow(clippy::missing_panics_doc)]
    pub fn merge_into(&mut self, source: NodeId, target: NodeId) -> bool {
        self.merge_into_with_deps(source, target, &[])
    }

    /// Like [`Self::merge_into`] but every label and edge moved from
    /// `source` to `target` has `merge_deps` unioned into its
    /// `DepSet`. Use when the *reason* for merging — typically the
    /// deps of the two nominal labels in `apply_nominal_assignment`,
    /// or of the `≤n R.C` label plus matching edges in `apply_max`
    /// — is conditional on prior branch decisions. Without these the
    /// soundness invariant for dependency-directed back-jumping is
    /// violated: a clash after the merge can return `clash_deps`
    /// missing the branch ids that licensed the merge in the first
    /// place, and the search back-jumps past them. (Pizza
    /// `:NamedPizza` false-positive 2026-05-25.)
    #[allow(clippy::missing_panics_doc, clippy::too_many_lines)]
    /// Whether `anc` lies on `start`'s parent-ancestor chain (so making
    /// some node's parent point at `start` while that node is `anc`
    /// would close a cycle). Cycle-safe: bounded by the node count, so it
    /// terminates even if the forest is (transiently) malformed.
    fn parent_chain_contains(&self, start: NodeId, anc: NodeId) -> bool {
        let mut cur = start;
        for _ in 0..=self.graph.len() {
            if cur == anc {
                return true;
            }
            match self.graph.node(cur).parent() {
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    }

    pub fn merge_into_with_deps(
        &mut self,
        source: NodeId,
        target: NodeId,
        merge_deps: &[u32],
    ) -> bool {
        debug_assert_ne!(source, target, "merge_into: source and target must differ");
        // #486: every caller merges live nodes (the `≤` scans hand out only
        // live witnesses; nominal assignment and ABox `sameAs` resolve both
        // sides). A redirected source or target corrupts the graph: folding a
        // live node into a dead one left a redirect cycle that `resolve` never
        // leaves.
        debug_assert!(
            !self.graph.node(source).is_redirected() && !self.graph.node(target).is_redirected(),
            "#486: merge of a redirected node ({source:?} into {target:?})"
        );
        if self.are_distinct(source, target) {
            return false;
        }
        // The target absorbs everything from the source — labels,
        // edges, inequalities, child parent-pointers. All of those
        // are downstream mutations that mark target dirty themselves;
        // we set it here as well to ensure the post-merge node gets
        // re-visited even if the merge happened to move no labels.
        self.graph.set_dirty(target, true);
        // Helper: union a label/edge's per-element DepSet with the
        // merge-condition deps so the moved item depends on both
        // "this label/edge was at the source" and "the source was
        // merged into the target."
        let with_merge = |elt_deps: &crate::graph::DepSet| -> crate::graph::DepSet {
            crate::deps::union(elt_deps, &crate::graph::DepSet::from_slice(merge_deps))
        };
        // Snapshot source's state before mutating. We use clones so
        // the loops don't borrow the graph mutably during iteration.
        // Labels are paired with their `DepSet` so the merge preserves
        // the per-label dependency-directed-backjumping invariant —
        // dropping deps here would make label-clash detection on the
        // merged node return an empty `clash_deps`, which the search
        // back-jumps *past* the licensing disjunction instead of
        // letting the alternative disjunct fire (pizza regression
        // 2026-05-25, see `pizza_functional_equiv_some_should_be_sat`
        // and `docs/perf-2026-05-24-new-server.md` §5).
        let source_labels: Vec<(ConceptId, crate::graph::DepSet)> = {
            let n = self.graph.node(source);
            n.labels
                .iter()
                .zip(n.label_deps.iter())
                .map(|(c, d)| (*c, d.clone()))
                .collect()
        };
        let source_out: Vec<(RoleId, NodeId)> = self.graph.node(source).edges.to_vec();
        let source_in: Vec<(RoleId, NodeId)> = self.graph.node(source).in_edges.to_vec();
        let source_ineq: Vec<(NodeId, DepSet)> = {
            let n = self.graph.node(source);
            n.inequalities
                .iter()
                .copied()
                .zip(n.inequality_deps.iter().cloned())
                .collect()
        };

        // 1. Replay labels on target with their deps so back-jumping
        //    can identify which branch the merge-clash depends on.
        //    Union with `merge_deps` — the labels are at the target
        //    *because* the merge happened, so the merge condition's
        //    deps belong here too.
        for (c, deps) in source_labels {
            let final_deps = with_merge(&deps);
            self.add_label_with_deps(target, c, final_deps.as_slice());
        }

        // 2. Re-anchor outgoing edges: for each (r, x) in source.edges,
        //    remove it and add (r, x) on target carrying the same
        //    DepSet — dropping it here is the edge-side analogue of the
        //    label-deps bug fixed in step 1 (pizza regression).
        for (role, x) in source_out {
            let from_pos = self
                .graph
                .node(source)
                .edges
                .iter()
                .position(|&e| e == (role, x))
                .expect("edge present at merge time");
            let in_pos = self
                .graph
                .node(x)
                .in_edges
                .iter()
                .position(|&e| e == (role, source))
                .expect("mirror in-edge present at merge time");
            // Capture the edge's DepSet before we remove it.
            let prior_edge_deps = self
                .graph
                .node(source)
                .edge_deps
                .get(from_pos)
                .cloned()
                .unwrap_or_default();
            self.remove_edge_recorded(source, role, x, from_pos, in_pos);
            let new_target = if x == source { target } else { x };
            let final_deps = with_merge(&prior_edge_deps);
            self.add_edge_inner(target, role, new_target, final_deps.as_slice());
        }

        // 3. Re-anchor incoming edges with their DepSets (same fix as
        //    step 2 on the inverse side).
        for (role, y) in source_in {
            let y_eff = self.resolve(y);
            if y_eff == source {
                continue;
            }
            let from_pos = self
                .graph
                .node(y_eff)
                .edges
                .iter()
                .position(|&e| e == (role, source));
            let Some(from_pos) = from_pos else { continue };
            // The forward edge was located on `y_eff` (the union-find
            // representative), so its mirror on `source.in_edges` is
            // `(role, y_eff)` — the pair `add_edge` always maintains. Search
            // for `(role, y_eff)`, NOT the unresolved snapshot node `(role, y)`:
            // when `y` has since merged into `y_eff`, `source.in_edges` can
            // carry BOTH a stale `(role, y)` (orphaned by that earlier merge)
            // and the live `(role, y_eff)`, and matching `(role, y)` removes the
            // wrong mirror — `remove_edge_recorded`'s `(role, from == y_eff)`
            // assertion then fires (issue #38), or in release silently corrupts
            // the edge set. `y == y_eff` reduces to the original lookup.
            let in_pos = self
                .graph
                .node(source)
                .in_edges
                .iter()
                .position(|&e| e == (role, y_eff))
                .expect("source in-edge present at merge time");
            let prior_edge_deps = self
                .graph
                .node(y_eff)
                .edge_deps
                .get(from_pos)
                .cloned()
                .unwrap_or_default();
            self.remove_edge_recorded(y_eff, role, source, from_pos, in_pos);
            let final_deps = with_merge(&prior_edge_deps);
            self.add_edge_inner(y_eff, role, target, final_deps.as_slice());
        }

        // 4. Carry inequalities. mark_distinct is symmetric and
        //    idempotent. `target ≠ other` holds because `source ≠ other`
        //    and `source = target`: the mark's deps ∪ the merge's (#370).
        for (other, mark_deps) in source_ineq {
            if other != target && other != source {
                if self.merge_exact_deps {
                    let deps = crate::deps::union(&mark_deps, &DepSet::from_slice(merge_deps));
                    self.mark_distinct_with_deps(target, other, &deps);
                } else {
                    self.mark_distinct_with_deps(target, other, &[]);
                }
            }
        }

        // 5. Rewrite children-parent pointers: any node whose
        //    parent equals source becomes parented at target.
        //    Iterate through the node arena. Skip the source itself, and
        //    skip the scan when no node has ever had `source` as parent.
        let node_count = if self.graph.had_child(source) {
            self.graph.len()
        } else {
            debug_assert!(
                (0..self.graph.len()).all(|i| self.graph.nodes[i].parent != Some(source)),
                "had_child({source:?}) is false but a node has it as parent"
            );
            0
        };
        for idx in 0..node_count {
            let nid = NodeId::new(u32::try_from(idx).expect("node count fits in u32"));
            if nid == source {
                continue;
            }
            if self.graph.node(nid).parent() == Some(source) {
                let prior_parent = Some(source);
                let prior_parent_role = self.graph.node(nid).parent_role();
                // Re-parenting `nid → target` closes a parent-pointer
                // cycle iff `nid` already lies on `target`'s ancestor
                // chain (e.g. `target.parent = nid`). That produced the
                // `parent-pointer cycle` panic (TODO(blocking-cycle)).
                // Break the back-edge instead: make `nid` a root
                // (`parent = None`). Sound — a root is never blocked, so
                // this only ever *reduces* blocking (more expansion,
                // never a false block); it matches the release step-cap
                // fallback's "treat as not-blocked", but keeps the
                // parent forest acyclic so the walk (and the
                // debug_assert) stay valid.
                let new_parent = if self.parent_chain_contains(target, nid) {
                    None
                } else {
                    Some(target)
                };
                self.graph.node_mut(nid).parent = new_parent;
                if let Some(t) = new_parent {
                    self.graph.had_child[t.index() as usize] = true;
                }
                // Mirror the parent update into the cache-dense
                // blocking summary; `is_blocked` walks ancestors via
                // this array, and a stale entry would cause it to
                // miss or false-find a blocker — both unsound.
                self.graph.blocking_mut(nid).parent = new_parent;
                self.trail.record(TrailEntry::ParentRewritten {
                    node: nid,
                    prior_parent,
                    prior_parent_role,
                });
                self.touch(&[nid]);
            }
        }

        // 6. Mark source as redirected.
        let prior = self.graph.node(source).merged_into();
        self.graph.node_mut(source).merged_into = Some(target);
        self.trail.record(TrailEntry::MergedRedirect {
            node: source,
            new_target: target,
            prior_redirect: prior,
        });
        self.touch(&[source, target]);

        true
    }

    /// #362: the SHOIQ prune, run before `source` merges away under a `≤`.
    ///
    /// Without it the merge reparents `source`'s children, and on a nominal's
    /// `≤`-witnesses each round left a child that nothing could block, which
    /// generated again: `A ⊑ ∃r.A ⊓ ∃s⁻.{a}`, `{a} ⊑ ≤2 s` never terminated.
    /// Instead every blockable descendant of `source` is removed with all its
    /// edges, and a nominal descendant becomes a root (it is an individual and
    /// outlives the subtree). Only `source`'s own edges move in the merge.
    ///
    /// Sound: it only removes facts, and every pruned fact derived from labels
    /// that move to the survivor, which regenerates what it still needs.
    /// Trailed (`EdgeRemoved`, `Pruned`, `ParentRewritten`), so the checkpoint
    /// before the merge undoes it.
    ///
    /// Declines (returns `false`, pruning nothing, so the merge reparents as
    /// before) when `survivor` lies in `source`'s subtree: the survivor would
    /// itself be pruned.
    pub(crate) fn prune_subtree(&mut self, source: NodeId, survivor: NodeId) -> bool {
        if !self.nominal_block_guard || !self.graph.had_child(source) {
            return false;
        }
        let len = self.graph.len();
        let mut inside = vec![false; len];
        inside[source.index() as usize] = true;
        let mut pruned: Vec<NodeId> = Vec::new();
        let mut roots: Vec<(NodeId, NodeId)> = Vec::new();
        // Reparenting can give a child a lower index than its parent, so
        // iterate to a fixpoint rather than one index-order pass.
        let mut changed = true;
        while changed {
            changed = false;
            for idx in 0..len {
                let id = NodeId::new(u32::try_from(idx).expect("node count fits in u32"));
                if inside[idx] || self.graph.node(id).is_redirected() {
                    continue;
                }
                let Some(p) = self.graph.node(id).parent() else {
                    continue;
                };
                if !inside[p.index() as usize] {
                    continue;
                }
                if self.node_is_nominal(id) {
                    if !roots.iter().any(|&(r, _)| r == id) {
                        roots.push((id, p));
                    }
                    continue;
                }
                inside[idx] = true;
                pruned.push(id);
                changed = true;
            }
        }
        if inside[survivor.index() as usize] {
            return false;
        }
        for (id, p) in roots {
            let prior_parent_role = self.graph.node(id).parent_role();
            self.graph.node_mut(id).parent = None;
            self.graph.blocking_mut(id).parent = None;
            self.trail.record(TrailEntry::ParentRewritten {
                node: id,
                prior_parent: Some(p),
                prior_parent_role,
            });
            self.touch(&[id]);
        }
        for p in pruned {
            // Snapshots, and a missing mirror is skipped: a stale orphan
            // entry is reachable (#38) and harmless on a pruned node.
            for (role, t) in self.graph.node(p).edges.clone().into_iter().rev() {
                let (Some(pos), Some(in_pos)) = (
                    self.graph
                        .node(p)
                        .edges
                        .iter()
                        .position(|&e| e == (role, t)),
                    self.graph
                        .node(t)
                        .in_edges
                        .iter()
                        .position(|&e| e == (role, p)),
                ) else {
                    continue;
                };
                self.remove_edge_recorded(p, role, t, pos, in_pos);
            }
            for (role, s) in self.graph.node(p).in_edges.clone().into_iter().rev() {
                let (Some(pos), Some(in_pos)) = (
                    self.graph
                        .node(s)
                        .edges
                        .iter()
                        .position(|&e| e == (role, p)),
                    self.graph
                        .node(p)
                        .in_edges
                        .iter()
                        .position(|&e| e == (role, s)),
                ) else {
                    continue;
                };
                self.remove_edge_recorded(s, role, p, pos, in_pos);
            }
            self.graph.node_mut(p).pruned = true;
            self.graph.set_dirty(p, false);
            self.trail.record(TrailEntry::Pruned { node: p });
        }
        true
    }

    fn remove_edge_recorded(
        &mut self,
        from: NodeId,
        role: RoleId,
        target: NodeId,
        position: usize,
        in_position: usize,
    ) {
        let from_node = self.graph.node_mut(from);
        let removed = from_node.edges.remove(position);
        debug_assert_eq!(removed, (role, target));
        let prior_edge_deps = from_node.edge_deps.remove(position);
        let target_node = self.graph.node_mut(target);
        let mirror = target_node.in_edges.remove(in_position);
        debug_assert_eq!(mirror, (role, from));
        let prior_in_edge_deps = target_node.in_edge_deps.remove(in_position);
        self.trail.record(TrailEntry::EdgeRemoved {
            from,
            role,
            target,
            position,
            in_position,
            prior_edge_deps,
            prior_in_edge_deps,
        });
        self.touch(&[from, target]);
        // Edge removal changes the edge set on both endpoints — rules
        // keyed on edges (apply_forall, apply_role_*, apply_exists
        // witness, cardinality counting) need to re-fire.
        self.graph.set_dirty(from, true);
        if target != from {
            self.graph.set_dirty(target, true);
        }
    }

    /// Return true if `node` contains a clash:
    /// 1. `Bot` is in its label set, or
    /// 2. some concept `c` and its negation `Not(c)` are both in
    ///    its label set.
    ///
    /// This is the local clash check; later commits may add global
    /// clashes (e.g., individual identity for nominals).
    #[must_use]
    pub fn clash_in(&self, node: NodeId) -> bool {
        self.clash_deps_at(node).is_some()
    }

    /// Dep-aware clash check: returns `Some(deps)` when this node
    /// holds either a `Bot` label or a complementary `(c, ¬c)` pair,
    /// where `deps` is the union of the offending labels' deps —
    /// i.e. the set of branch decisions necessary to derive the
    /// clash. Returns `None` if the node is clash-free.
    ///
    /// Used by [`crate::saturate`] to construct
    /// [`crate::SaturationResult::Clash`] with the clash provenance
    /// attached, which then drives Phase 4 back-jumping.
    #[must_use]
    pub fn clash_deps_at(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        let n = self.graph.node(node);
        let labels = n.labels();
        for (pos, &c) in labels.iter().enumerate() {
            match self.pool.get(c) {
                ConceptExpr::Bot => return Some(n.label_deps[pos].clone()),
                ConceptExpr::Not(inner) => {
                    if let Ok(inner_pos) = labels.binary_search(inner) {
                        return Some(crate::deps::union(
                            &n.label_deps[pos],
                            &n.label_deps[inner_pos],
                        ));
                    }
                }
                _ => {}
            }
        }
        // Concrete-domain solver (P3): an additive, refute-only clash from a
        // node's data constraints. Reads the node's own labels, the role-rule
        // universals of its demanded roles (#327) and their copies along the
        // data-property hierarchy (#349), all entailed, so the constraint set is a
        // SUBSET of the truth — and `card_sat` is monotone, so an `Unsat` on a
        // subset is `Unsat` on the full set ⇒ sound (under-collection only
        // misses clashes, never false-clashes).
        self.concrete_domain_clash(node)
            .or_else(|| self.data_min_filter_clash(node))
            .or_else(|| self.string_value_clash(node))
            .or_else(|| self.integer_value_clash(node))
    }

    /// The data ranges that hold a value which `≥n d.K` (`n ≥ 1`, the label at `min_at`)
    /// needs at `node`: `K` itself, first, and each `F` of an `∀e.F` with `d ⊑ e`, which is
    /// a label or a role rule. With each the labels it rests on: the `≥n`, and the `∀` or
    /// the rule's guard (the range of a property has none).
    pub(crate) fn counted_value_ranges(
        &self,
        node: NodeId,
        min_at: usize,
        role: Role,
        range: ConceptId,
    ) -> Vec<(ConceptId, crate::graph::DepSet)> {
        let n = self.graph.node(node);
        let min_deps = &n.label_deps[min_at];
        let mut out = vec![(range, min_deps.clone())];
        for (&wide, targets) in &self.dkey_unguarded_rules {
            if self.edge_satisfies(role, Role::Named(wide)) {
                out.extend(targets.iter().map(|&f| (f, min_deps.clone())));
            }
        }
        for (at, &label) in n.labels().iter().enumerate() {
            let mut add = |wide: Role, f: ConceptId| {
                if self.edge_satisfies(role, wide) && self.dkey_range_of(f).is_some() {
                    out.push((f, crate::deps::union(min_deps, &n.label_deps[at])));
                }
            };
            match self.pool.get(label) {
                &ConceptExpr::All(wide, f) => add(wide, f),
                ConceptExpr::Atomic(guard) => {
                    for &(wide, f) in self.dkey_guarded_rules.get(guard).into_iter().flatten() {
                        add(Role::Named(wide), f);
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// `≥n d.K` over a data range `K` (`n ≥ 1`) against `∀e.¬G` or `∀e.⊥`, with `d ⊑ e` and
    /// `K`, or another range that holds the value ([`Self::counted_value_ranges`]), told to
    /// be a `G`. The value in `K` that the `≥n` needs has no node (see
    /// [`crate::apply_data_min_role_rules`]), so neither `apply_forall` nor
    /// `apply_role_rules` meets it, and the counting reads no `¬G`. The `∀` is a label, or a
    /// role rule whose guard is one. The labels read contradict each other, so the clash
    /// depends on them and on nothing else.
    fn data_min_filter_clash(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        if self.dkey_ranges.is_empty() {
            return None;
        }
        let n = self.graph.node(node);
        let labels = || n.labels().iter().map(|&c| self.pool.get(c)).enumerate();
        for (min_at, min) in labels() {
            let &ConceptExpr::Min(1.., role, range) = min else {
                continue;
            };
            if self.dkey_range_of(range).is_none() {
                continue;
            }
            // `∀wide.¬G` or `∀wide.⊥`: the outer `None` is anything else, the inner one `⊥`.
            let excluded = |wide: Role, filler: ConceptId| {
                let class = match self.pool.get(filler) {
                    ConceptExpr::Bot => None,
                    ConceptExpr::Not(g) => match self.pool.get(*g) {
                        ConceptExpr::Atomic(g) => Some(*g),
                        _ => return None,
                    },
                    _ => return None,
                };
                self.edge_satisfies(role, wide).then_some(class)
            };
            let mut filters = Vec::new();
            for (at, label) in labels() {
                let deps = &n.label_deps[at];
                match *label {
                    ConceptExpr::All(wide, filler) => {
                        filters.extend(excluded(wide, filler).map(|g| (g, Some(deps))));
                    }
                    ConceptExpr::Atomic(class) => {
                        let rules = self.value_filter_rules.iter();
                        filters.extend(
                            rules
                                .filter(|r| r.guard == Some(class))
                                .filter_map(|r| excluded(r.role, r.target_label))
                                .map(|g| (g, Some(deps))),
                        );
                    }
                    _ => {}
                }
            }
            let everywhere = self.value_filter_rules.iter().filter(|r| r.guard.is_none());
            filters.extend(
                everywhere
                    .filter_map(|r| excluded(r.role, r.target_label))
                    .map(|g| (g, None)),
            );
            if filters.is_empty() {
                continue;
            }
            for (range, range_deps) in self.counted_value_ranges(node, min_at, role, range) {
                for &(class, deps) in &filters {
                    if class.is_none_or(|g| self.told_class_of(range, g)) {
                        return Some(match deps {
                            Some(deps) => crate::deps::union(&range_deps, deps),
                            None => range_deps,
                        });
                    }
                }
            }
        }
        None
    }

    /// #767: all integer enumeration labels on this witness constrain one value.
    /// Try the smallest positive set against every label, without copying sets.
    /// Negative labels alone cannot exhaust the integer domain.
    fn integer_value_clash(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        use owl_dl_datatypes::{CardRange, FiniteSet};
        if !self.int_value_keys {
            return None;
        }
        let n = self.graph.node(node);
        let mut constraints = Vec::new();
        let mut exclusions = Vec::new();
        for (i, &c) in n.labels().iter().enumerate() {
            let (key, positive) = match self.pool.get(c) {
                ConceptExpr::Atomic(_) => (c, true),
                ConceptExpr::Not(inner) => (*inner, false),
                _ => continue,
            };
            let Some(range) = self.dkey_range_of(key) else {
                continue;
            };
            if let CardRange::IntSet(FiniteSet::Set(set)) = range {
                constraints.push((set, positive, i));
            } else if !positive && let Some(value) = range.integer_point() {
                // A negated decimal singleton or assertion point constrains
                // this same witness. Keep its label dependency for backjumping.
                exclusions.push((value, i));
            }
        }
        let (candidates, _, _) = constraints
            .iter()
            .filter(|(_, positive, _)| *positive)
            .min_by_key(|(set, _, _)| set.len())?;
        if candidates.iter().any(|v| {
            !exclusions.iter().any(|(x, _)| x == v)
                && constraints
                    .iter()
                    .all(|(set, positive, _)| set.contains(v) == *positive)
        }) {
            return None;
        }
        let mut deps = crate::graph::DepSet::new();
        for (_, _, i) in constraints {
            deps = crate::deps::union(&deps, &n.label_deps[i]);
        }
        for (_, i) in exclusions {
            deps = crate::deps::union(&deps, &n.label_deps[i]);
        }
        Some(deps)
    }

    /// #722 stage 3b (B2): whether one string value can carry all of `node`'s string
    /// keys. The node's positive string-key labels `K` and negated ones `¬K` (from a
    /// `DataComplementOf` or a `∀p.¬K`) all hold of the one value, so `⋂ pos ∖ ⋃ neg = ∅`
    /// is a clash. Refute-only: a cut answers `None` and is counted in the check
    /// context (`string_check_incomplete`). `Top` keys cannot empty a conjunction and
    /// are skipped. Deps: the union of the contributing labels' deps.
    fn string_value_clash(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        use owl_dl_datatypes::{CardRange, StrRange};
        if !self.str_value_keys {
            return None;
        }
        let n = self.graph.node(node);
        let labels = n.labels();
        let mut pos: Vec<(&StrRange, usize)> = Vec::new();
        let mut neg: Vec<(&StrRange, usize)> = Vec::new();
        for (i, &c) in labels.iter().enumerate() {
            let (key, positive) = match self.pool.get(c) {
                ConceptExpr::Atomic(_) => (c, true),
                ConceptExpr::Not(inner) => (*inner, false),
                _ => continue,
            };
            if let Some(CardRange::Str(r)) = self.dkey_range_of(key)
                && r.is_proper()
            {
                if positive {
                    pos.push((r, i));
                } else {
                    neg.push((r, i));
                }
            }
        }
        if pos.is_empty() || (pos.len() < 2 && neg.is_empty()) {
            return None;
        }
        crate::bump_counter!(self, str_node_checks);
        let empty = if let Some(ctx) = pos.iter().chain(&neg).find_map(|(r, _)| r.ctx()) {
            let p: Vec<owl_dl_core::StrSet> =
                pos.iter().filter_map(|(r, _)| r.as_strset()).collect();
            let q: Vec<owl_dl_core::StrSet> =
                neg.iter().filter_map(|(r, _)| r.as_strset()).collect();
            let pr: Vec<&owl_dl_core::StrSet> = p.iter().collect();
            let qr: Vec<&owl_dl_core::StrSet> = q.iter().collect();
            ctx.is_empty(&pr, &qr) == Some(true)
        } else {
            // Finite sets only (every member in XML `Char`, or the map leaves the key
            // out): a plain set fold.
            let mut it = pos.iter().filter_map(|(r, _)| match r {
                StrRange::Set(s) => Some(s),
                _ => None,
            });
            let mut acc = it.next().cloned().unwrap_or_default();
            for s in it {
                acc.retain(|w| s.contains(w));
            }
            for (r, _) in &neg {
                if let StrRange::Set(s) = r {
                    acc.retain(|w| !s.contains(w));
                }
            }
            acc.is_empty()
        };
        if !empty {
            return None;
        }
        crate::bump_counter!(self, str_node_clash);
        let mut deps = crate::graph::DepSet::new();
        for (_, i) in pos.iter().chain(&neg) {
            deps = crate::deps::union(&deps, &n.label_deps[*i]);
        }
        Some(deps)
    }

    /// Refute-only concrete-domain clash for `node`'s data constraints.
    /// For each data-property role, collects the `∃p.DKey(R)` (`≥1`),
    /// `Min(n,p,DKey(R))` (`≥n`), `Max(n,p,DKey(S))` (`≤n`) and
    /// `∀p.DKey(U)` (universal filter) labels whose filler is a registered
    /// `DKey` (integer, string, float, decimal, date, or dateTime bucket),
    /// and runs the matching `card_sat`. The non-integer buckets are checked
    /// independently; the three integer buckets are also counted together over
    /// `IntUnion` (#334, #343).
    /// With the role hierarchy attached (#349), a `∀` on a role also filters its
    /// sub-roles and a sub-role's demand, narrowed by its filter, is also a demand
    /// on each super-role; limits are never copied. Returns the union of the contributing labels'
    /// `DepSet`s (a sound superset for backjumping) when the constraints are
    /// unsatisfiable, else `None`. Empty `dkey_ranges` ⇒ instant `None`.
    fn concrete_domain_clash(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        if self.dkey_ranges.is_empty() {
            return None;
        }
        // #490 lever B1: only a data DEMAND can clash. `card_sat` is `Unsat` only
        // with a positive demand, and the collection below takes demands only from
        // an `∃r.F` / `≥k r.F` label with `r` named and `F` a registered data range
        // (role-rule universals and #349 lifting add filters, or copy demands that
        // exist). So without such a label the collection returns `None`: skip it.
        // On wine almost every node has an object `∃` (which passes the collection's
        // own early return) and no data demand.
        if !self.has_data_demand(node) {
            crate::bump_counter!(self, cd_clash_skipped);
            debug_assert!(
                self.concrete_domain_clash_collect(node).is_none(),
                "#490 B1: the data-demand pre-filter skipped a clashing node"
            );
            return None;
        }
        crate::bump_counter!(self, cd_clash_full);
        #[cfg(feature = "counters")]
        self.counters.int_dec_pushed.set(false);
        let clash = self.concrete_domain_clash_collect(node);
        // #742 reach: did copying across the integer and decimal buckets decide this clash?
        #[cfg(feature = "counters")]
        if self.counters.int_dec_pushed.replace(false) {
            crate::bump_counter!(self, cd_int_dec_copies);
            if clash.is_some() {
                self.counters.int_dec_suppress.set(true);
                let without = self.concrete_domain_clash_collect(node);
                self.counters.int_dec_suppress.set(false);
                self.counters.int_dec_pushed.set(false);
                if without.is_none() {
                    crate::bump_counter!(self, cd_int_dec_decisive);
                }
            }
        }
        clash
    }

    /// Whether `node` carries a data demand: an `∃r.F` or `≥k r.F` label (any `k`)
    /// with `r` named and `F` a registered data range. The pre-filter of
    /// [`Self::concrete_domain_clash`] (#490 lever B1).
    ///
    /// #645: an unqualified `≥n r` or `∃r.⊤` is one too when `r`, or a super-role,
    /// has a told data `∀` ([`Self::dkey_roles`]), or when the node has a data
    /// `∀` label: its successors are then counted against the role's filters.
    fn has_data_demand(&self, node: NodeId) -> bool {
        let labels = self.graph.node(node).labels();
        // One pass as before (#490 B1); it only NOTES an unqualified `∃r.⊤` / `≥n r`
        // on a role without a `DKey`, so the common node pays nothing extra.
        let mut unqualified = false;
        for &c in labels {
            if let ConceptExpr::Some(Role::Named(r), f) | ConceptExpr::Min(_, Role::Named(r), f) =
                self.pool.get(c)
            {
                match self.pool.get(*f) {
                    ConceptExpr::Atomic(id) if self.dkey_ranges.contains_key(id) => return true,
                    ConceptExpr::Top => {
                        let n = match self.pool.get(c) {
                            ConceptExpr::Min(k, _, _) => *k,
                            _ => 1,
                        };
                        if n >= 2 || self.in_disjoint_pair(*r) {
                            if self.is_dkey_role(*r) {
                                return true;
                            }
                            unqualified = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        // Rare: an unqualified demand on a role that carries no `DKey` anywhere still
        // counts if this node has a data `∀` label on it.
        unqualified
            && labels.iter().any(|&c| {
                matches!(self.pool.get(c), ConceptExpr::All(Role::Named(_), f)
                    if self.dkey_range_of(*f).is_some())
            })
    }

    /// #645: `r`, or one of its super-roles, is a member of a declared disjoint role
    /// pair. Only reached for an unqualified `∃r.⊤` / `≥1 r`, and the pairs are few.
    fn in_disjoint_pair(&self, r: RoleId) -> bool {
        if self.disjoint_role_pairs.is_empty() {
            return false;
        }
        let member = |x: RoleId| {
            self.disjoint_role_pairs
                .iter()
                .any(|&(a, b)| a == Role::Named(x) || b == Role::Named(x))
        };
        member(r)
            || self
                .hierarchy
                .filter(|_| crate::data_counting_role_hierarchy_enabled())
                .is_some_and(|h| h.super_roles(r).iter().any(|&p| member(p)))
    }

    /// #645: `r` or one of its super-roles carries a `DKey` ([`Self::dkey_roles`]).
    fn is_dkey_role(&self, r: RoleId) -> bool {
        if self.dkey_roles.contains(&r) {
            return true;
        }
        self.hierarchy
            .filter(|_| crate::data_counting_role_hierarchy_enabled())
            .is_some_and(|h| h.super_roles(r).iter().any(|p| self.dkey_roles.contains(p)))
    }

    /// The full concrete-domain collection and check behind
    /// [`Self::concrete_domain_clash`].
    fn concrete_domain_clash_collect(&self, node: NodeId) -> Option<crate::graph::DepSet> {
        use owl_dl_datatypes::{
            Card, CardRange, CardSat, DateKey, DateTimeKey, Decimal, DenseInterval, FiniteSet,
            IntInterval, IntUnion, OrdF64, ValueRange, card_sat, integer_sat,
        };
        if self.dkey_ranges.is_empty() {
            return None;
        }
        // One accumulator per data property and bucket, generic over the bucket's
        // range type. A `∀` lands in `universal`; the numeric-oneof buckets use
        // `FiniteSet<T>` (capacity = |set|).
        struct SetAcc<R> {
            mins: Vec<Card<R>>,
            maxs: Vec<Card<R>>,
            universal: Option<R>,
            deps: crate::graph::DepSet,
        }
        fn add_set<R: ValueRange>(
            by_role: &mut HashMap<RoleId, SetAcc<R>>,
            rid: RoleId,
            fs: &R,
            kind: u8,
            count: u32,
            dep_label: &crate::graph::DepSet,
        ) {
            let entry = by_role.entry(rid).or_insert_with(|| SetAcc {
                mins: Vec::new(),
                maxs: Vec::new(),
                universal: None,
                deps: crate::graph::DepSet::new(),
            });
            match kind {
                0 => entry.mins.push(Card::new(fs.clone(), 1)),
                2 => entry.mins.push(Card::new(fs.clone(), count)),
                3 => entry.maxs.push(Card::new(fs.clone(), count)),
                1 => {
                    entry.universal = Some(
                        entry
                            .universal
                            .take()
                            .map_or_else(|| fs.clone(), |u| u.intersect(fs)),
                    );
                }
                _ => unreachable!(),
            }
            entry.deps = crate::deps::union(&entry.deps, dep_label);
        }
        /// Whether some role in `roles` (sorted) has a strict super-role in `roles`.
        /// If none does, the fold copies nothing that could clash: a super-role
        /// created by a lifted demand has no limit or filter of its own, so it
        /// clashes only where the sub-role itself does.
        fn any_related(roles: &[RoleId], h: &RoleHierarchy) -> bool {
            roles.iter().any(|&r| {
                h.super_roles(r)
                    .iter()
                    .any(|&s| s != r && roles.binary_search(&s).is_ok())
            })
        }
        /// The first property, in `RoleId` order, whose constraints `card_sat`
        /// refutes, with its deps; the order makes the returned deps deterministic.
        fn first_unsat<R: ValueRange>(
            by_role: HashMap<RoleId, SetAcc<R>>,
            top: &TopLimits<'_>,
        ) -> Option<crate::graph::DepSet> {
            let mut accs: Vec<(RoleId, SetAcc<R>)> = by_role.into_iter().collect();
            accs.sort_unstable_by_key(|(rid, _)| *rid);
            for (rid, mut acc) in accs {
                let universal = if top.limit_can_clash(rid, &acc.mins) {
                    acc.universal.clone()
                } else {
                    acc.universal.take()
                };
                if card_sat::<R>(universal, &acc.mins, &acc.maxs) == CardSat::Unsat {
                    return Some(acc.deps);
                }
                if let Some(deps) = unsat_with_top_limit(rid, &acc, top) {
                    return Some(deps);
                }
            }
            None
        }
        /// #722: the unqualified `≤n r` labels of the node (`Max(n, r, ⊤)`: a
        /// `FunctionalDataProperty`, an unqualified `DataMaxCardinality`, the NNF of
        /// `¬≥(n+1) r`), the tightest per role. At most `n` `r`-successors in all means
        /// at most `n` in any one bucket, so each is the limit `Card(universe, n)` on
        /// `r` in every bucket. Never copied to a super-role or a sub-role.
        struct TopLimits<'c> {
            limits: HashMap<RoleId, (u32, crate::graph::DepSet)>,
            /// Off under `RUSTDL_DATA_UNQUALIFIED_LIMIT=report`: count, don't clash.
            act: bool,
            /// Checks that ran with a limit, and the ones the limit made `Unsat`.
            checks: &'c std::cell::Cell<u64>,
            unsat: &'c std::cell::Cell<u64>,
        }
        impl TopLimits<'_> {
            /// Whether `r`'s limit can refute `mins`: `card_sat`'s rules (c) and (d)
            /// need demands whose counts sum past the limit, and (a) and (b) ignore
            /// limits. A cheap pre-check (#729 review: +63% CPU on `ore_ont_10874`).
            fn limit_can_clash<R: ValueRange>(&self, r: RoleId, mins: &[Card<R>]) -> bool {
                self.limits.get(&r).is_some_and(|(n, _)| {
                    mins.iter().map(|d| u64::from(d.n)).sum::<u64>() > u64::from(*n)
                })
            }
        }
        /// After `card_sat` found `acc` satisfiable: whether the role's unqualified
        /// limit makes it unsatisfiable, with the limit's deps added. Run only after
        /// the plain check, so every verdict and dependency set the limit does not
        /// change is the one the node had without it. `card_sat` checks each limit
        /// on its own against the demands, so with the node's own limits already
        /// passed, the unqualified limit alone decides.
        fn unsat_with_top_limit<R: ValueRange>(
            rid: RoleId,
            acc: &SetAcc<R>,
            top: &TopLimits<'_>,
        ) -> Option<crate::graph::DepSet> {
            if !top.limit_can_clash(rid, &acc.mins) {
                return None;
            }
            let (n, deps) = top.limits.get(&rid)?;
            top.checks.set(top.checks.get() + 1);
            let limit = [Card::new(R::universe(), *n)];
            if card_sat::<R>(acc.universal.clone(), &acc.mins, &limit) != CardSat::Unsat {
                return None;
            }
            top.unsat.set(top.unsat.get() + 1);
            top.act.then(|| crate::deps::union(&acc.deps, deps))
        }
        /// #722: a limited role `p` with no constraint of its own in the bucket,
        /// whose sub-roles demand values there (`≤1 p ⊓ ≥2 r.D`, `r ⊑ p`). #349 lifts a
        /// demand only when two roles of the bucket are related, so `p` never saw it.
        /// Each sub-role's demands, narrowed by its filter, are demands on `p`.
        fn unsat_under_super_limit<R: ValueRange>(
            by_role: &HashMap<RoleId, SetAcc<R>>,
            top: &TopLimits<'_>,
            h: Option<&RoleHierarchy>,
        ) -> Option<crate::graph::DepSet> {
            let h = h?;
            // Walked up from the roles that demand values, so a node whose roles have
            // no limited strict super-role costs one `super_roles` scan per role
            // (#729 review: walking down from every limit cost +56% CPU on
            // `ore_ont_10874`). Sorted by (limit, sub-role), so the demands reach
            // `card_sat`'s greedy packing in `RoleId` order.
            let mut pairs: Vec<(RoleId, RoleId)> = Vec::new();
            for (&q, a) in by_role {
                if a.mins.is_empty() {
                    continue;
                }
                for &p in h.super_roles(q) {
                    if p != q && top.limits.contains_key(&p) && !by_role.contains_key(&p) {
                        pairs.push((p, q));
                    }
                }
            }
            if pairs.is_empty() {
                return None;
            }
            pairs.sort_unstable();
            let mut at = 0;
            while at < pairs.len() {
                let p = pairs[at].0;
                let (n, limit_deps) = &top.limits[&p];
                let mut mins: Vec<Card<R>> = Vec::new();
                let mut deps = limit_deps.clone();
                while at < pairs.len() && pairs[at].0 == p {
                    let a = &by_role[&pairs[at].1];
                    mins.extend(a.mins.iter().map(|c| {
                        let range = a
                            .universal
                            .as_ref()
                            .map_or_else(|| c.range.clone(), |u| c.range.intersect(u));
                        Card::new(range, c.n)
                    }));
                    deps = crate::deps::union(&deps, &a.deps);
                    at += 1;
                }
                if mins.iter().map(|d| u64::from(d.n)).sum::<u64>() <= u64::from(*n) {
                    continue;
                }
                top.checks.set(top.checks.get() + 1);
                if card_sat::<R>(None, &mins, &[Card::new(R::universe(), *n)]) == CardSat::Unsat {
                    top.unsat.set(top.unsat.get() + 1);
                    if top.act {
                        return Some(deps);
                    }
                }
            }
            None
        }
        /// #349: fold the data-property hierarchy into one bucket. With `q ⊑ p`, a
        /// `∀` on `p` holds for `q` (copied down), and a demand on `q`, narrowed by
        /// `q`'s filter (own and inherited), is a demand on `p` (copied up). Limits
        /// are not copied: up is not entailed, and down adds nothing once demands
        /// come up narrowed. A no-op unless two roles of the bucket are related.
        fn lift_through_hierarchy<R: ValueRange>(
            by_role: &mut HashMap<RoleId, SetAcc<R>>,
            h: &RoleHierarchy,
        ) {
            if by_role.len() < 2 {
                return;
            }
            let mut roles: Vec<RoleId> = by_role.keys().copied().collect();
            roles.sort_unstable();
            if !any_related(&roles, h) {
                return;
            }
            let strict_supers =
                |q: RoleId| h.super_roles(q).iter().copied().filter(move |&p| p != q);
            // Down: each role takes the universals of its present super-roles.
            let mut inherited: Vec<(RoleId, R, crate::graph::DepSet)> = Vec::new();
            for &q in &roles {
                for p in strict_supers(q) {
                    if let Some(a) = by_role.get(&p)
                        && let Some(u) = &a.universal
                    {
                        inherited.push((q, u.clone(), a.deps.clone()));
                    }
                }
            }
            for (q, u, d) in inherited {
                let acc = by_role.get_mut(&q).expect("collected from the map");
                acc.universal = Some(
                    acc.universal
                        .take()
                        .map_or_else(|| u.clone(), |x| x.intersect(&u)),
                );
                acc.deps = crate::deps::union(&acc.deps, &d);
            }
            // Up: each role's demands, narrowed by its filter, go to its super-roles.
            let mut lifted: Vec<(RoleId, Vec<Card<R>>, crate::graph::DepSet)> = Vec::new();
            for &q in &roles {
                let a = &by_role[&q];
                if a.mins.is_empty() {
                    continue;
                }
                let narrowed: Vec<Card<R>> = a
                    .mins
                    .iter()
                    .map(|c| {
                        let range = a
                            .universal
                            .as_ref()
                            .map_or_else(|| c.range.clone(), |u| c.range.intersect(u));
                        Card::new(range, c.n)
                    })
                    .collect();
                for p in strict_supers(q) {
                    lifted.push((p, narrowed.clone(), a.deps.clone()));
                }
            }
            for (p, mins, d) in lifted {
                let acc = by_role.entry(p).or_insert_with(|| SetAcc {
                    mins: Vec::new(),
                    maxs: Vec::new(),
                    universal: None,
                    deps: crate::graph::DepSet::new(),
                });
                acc.mins.extend(mins);
                acc.deps = crate::deps::union(&acc.deps, &d);
            }
        }
        let hierarchy = self
            .hierarchy
            .filter(|_| crate::data_counting_role_hierarchy_enabled());
        let n = self.graph.node(node);
        let labels = n.labels();
        let mut bool_by_role: HashMap<RoleId, SetAcc<FiniteSet<bool>>> = HashMap::new();
        // #343: integer interval unions (`iset:` keys), counted only in the combined
        // integer check below.
        let mut int_union_by_role: HashMap<RoleId, SetAcc<IntUnion>> = HashMap::new();
        let mut uri_by_role: HashMap<RoleId, SetAcc<FiniteSet<String>>> = HashMap::new();
        let mut double_by_role: HashMap<RoleId, SetAcc<DenseInterval<OrdF64>>> = HashMap::new();
        let mut double_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<OrdF64>>> = HashMap::new();
        let mut int_by_role: HashMap<RoleId, SetAcc<IntInterval>> = HashMap::new();
        let mut str_by_role: HashMap<RoleId, SetAcc<owl_dl_datatypes::StrRange>> = HashMap::new();
        let mut float_by_role: HashMap<RoleId, SetAcc<DenseInterval<OrdF64>>> = HashMap::new();
        let mut decimal_by_role: HashMap<RoleId, SetAcc<DenseInterval<Decimal>>> = HashMap::new();
        let mut date_by_role: HashMap<RoleId, SetAcc<DenseInterval<DateKey>>> = HashMap::new();
        let mut datetime_by_role: HashMap<RoleId, SetAcc<DenseInterval<DateTimeKey>>> =
            HashMap::new();
        let mut int_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<i64>>> = HashMap::new();
        let mut float_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<OrdF64>>> = HashMap::new();
        let mut decimal_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<Decimal>>> = HashMap::new();
        let mut date_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<DateKey>>> = HashMap::new();
        let mut datetime_set_by_role: HashMap<RoleId, SetAcc<FiniteSet<DateTimeKey>>> =
            HashMap::new();
        // (role, filler, kind 0=∃ 1=∀ 2=≥ 3=≤, n, deps)
        let mut items: Vec<(Role, ConceptId, u8, u32, &crate::graph::DepSet)> = Vec::new();
        for (pos, &c) in labels.iter().enumerate() {
            let (role, filler, kind, count) = match self.pool.get(c) {
                ConceptExpr::Some(r, f) => (*r, *f, 0, 1),
                ConceptExpr::All(r, f) => (*r, *f, 1, 0),
                ConceptExpr::Min(k, r, f) => (*r, *f, 2, *k),
                ConceptExpr::Max(k, r, f) => (*r, *f, 3, *k),
                _ => continue,
            };
            items.push((role, filler, kind, count, &n.label_deps[pos]));
        }
        // A `∀` or `≤n` alone never clashes: only a node that demands values does.
        if !items
            .iter()
            .any(|&(_, _, kind, _, _)| kind == 0 || kind == 2)
        {
            return None;
        }
        // #722: the unqualified limits (see `TopLimits`). The flag is read only
        // when the node has one.
        let mut limits: HashMap<RoleId, (u32, crate::graph::DepSet)> = HashMap::new();
        for &(role, filler, kind, count, deps) in &items {
            if let Role::Named(rid) = role
                && kind == 3
                && matches!(self.pool.get(filler), ConceptExpr::Top)
                && limits.get(&rid).is_none_or(|(n, _)| count < *n)
            {
                limits.insert(rid, (count, deps.clone()));
            }
        }
        let act = !limits.is_empty() && crate::data_unqualified_limit_enabled();
        if !limits.is_empty() && !act && !crate::data_unqualified_limit_report() {
            limits.clear();
        }
        #[cfg(feature = "counters")]
        let (top_checks, top_unsat) = (
            &self.counters.cd_top_limit_checks,
            &self.counters.cd_top_limit_unsat,
        );
        #[cfg(not(feature = "counters"))]
        let (top_checks, top_unsat) = (&std::cell::Cell::new(0), &std::cell::Cell::new(0));
        let top = TopLimits {
            limits,
            act,
            checks: top_checks,
            unsat: top_unsat,
        };
        // #327: absorption turns a told `G ⊑ ∀p.DKey(U)` (and a data range, `⊤ ⊑ ∀p.D`)
        // into a role rule that fires at successors, so the `∀` never reaches this
        // node's label. Read the ones that hold here as universal filters, for the
        // roles this node demands values on.
        let no_deps = crate::graph::DepSet::new();
        if !(self.dkey_unguarded_rules.is_empty() && self.dkey_guarded_rules.is_empty()) {
            let mut demanded: Vec<RoleId> = items
                .iter()
                .filter_map(|&(role, _, kind, _, _)| match role {
                    Role::Named(rid) if kind == 0 || kind == 2 => Some(rid),
                    _ => None,
                })
                .collect();
            // #349: a demand on `q` is also one on each super-role of `q`, whose
            // role-rule universals must then be read too.
            if let Some(h) = hierarchy {
                for q in demanded.clone() {
                    for &p in h.super_roles(q) {
                        if !demanded.contains(&p) {
                            demanded.push(p);
                        }
                    }
                }
            }
            for &rid in &demanded {
                for &target in self.dkey_unguarded_rules.get(&rid).into_iter().flatten() {
                    items.push((Role::Named(rid), target, 1, 0, &no_deps));
                }
            }
            if !self.dkey_guarded_rules.is_empty() {
                for (pos, &c) in labels.iter().enumerate() {
                    if let ConceptExpr::Atomic(g) = self.pool.get(c)
                        && let Some(rules) = self.dkey_guarded_rules.get(g)
                    {
                        for &(rid, target) in rules {
                            if demanded.contains(&rid) {
                                items.push((Role::Named(rid), target, 1, 0, &n.label_deps[pos]));
                            }
                        }
                    }
                }
            }
        }
        let mut real_filters = Vec::new();
        let mut real_demands = Vec::new();
        for &(role, filler, kind, count, dep_label) in &items {
            // Data-property roles are never inverse; skip inverse roles.
            let rid = match role {
                Role::Named(rid) => rid,
                Role::Inverse(_) => continue,
            };
            match self.dkey_range_of(filler) {
                Some(CardRange::Real) => {
                    // #769: only the family is known. A real witness need
                    // not be decimal, and a maximum alone demands no value.
                    if kind == 1 {
                        real_filters.push((rid, dep_label));
                    } else if matches!(kind, 0 | 2) && count > 0 {
                        real_demands.push((rid, dep_label));
                    }
                }
                Some(CardRange::Int(iv)) => {
                    add_set(&mut int_by_role, rid, iv, kind, count, dep_label);
                }
                Some(CardRange::Str(fs)) => {
                    add_set(&mut str_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::Float(di)) => {
                    add_set(&mut float_by_role, rid, di, kind, count, dep_label);
                }
                Some(CardRange::Decimal(di)) => {
                    add_set(&mut decimal_by_role, rid, di, kind, count, dep_label);
                }
                Some(CardRange::Date(di)) => {
                    add_set(&mut date_by_role, rid, di, kind, count, dep_label);
                }
                Some(CardRange::DateTime(di)) => {
                    add_set(&mut datetime_by_role, rid, di, kind, count, dep_label);
                }
                Some(CardRange::IntSet(fs)) => {
                    add_set(&mut int_set_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::FloatSet(fs)) => {
                    add_set(&mut float_set_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::DecimalSet(fs)) => {
                    add_set(&mut decimal_set_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::DateSet(fs)) => {
                    add_set(&mut date_set_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::DateTimeSet(fs)) => {
                    add_set(&mut datetime_set_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::Bool(fs)) => {
                    add_set(&mut bool_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::IntUnion(u)) => {
                    add_set(&mut int_union_by_role, rid, u, kind, count, dep_label);
                }
                Some(CardRange::Uri(fs)) => {
                    add_set(&mut uri_by_role, rid, fs, kind, count, dep_label);
                }
                Some(CardRange::Double(di)) => {
                    add_set(&mut double_by_role, rid, di, kind, count, dep_label);
                }
                Some(CardRange::DoubleSet(fs)) => {
                    add_set(&mut double_set_by_role, rid, fs, kind, count, dep_label);
                }
                None => {}
            }
        }
        // #645 (A): an unqualified `≥n r` (`Min(n, r, ⊤)`, also `≥n r.rdfs:Literal`
        // and the NNF of `¬≤k r`) or `∃r.⊤` names no data range of its own, so the
        // loop above skipped it. Every `r`-successor still satisfies every data `∀`
        // on `r` and its super-roles, so in each bucket where such a filter exists the
        // demand is `n` values of that bucket: `Card(universe, n)` on `r`, which
        // `card_sat` narrows by the filter. Inserted on `r` itself before the lifting
        // below, which carries it to a filtered super-role. A role with no data
        // filter gets nothing (an object role never has one; a punned role is outside
        // OWL 2 DL, and HermiT counts it the same way).
        let unqualified: Vec<(RoleId, u32, &crate::graph::DepSet)> = items
            .iter()
            .filter_map(|&(role, filler, kind, count, deps)| match role {
                Role::Named(rid)
                    if (kind == 0 || kind == 2)
                        && matches!(self.pool.get(filler), ConceptExpr::Top) =>
                {
                    Some((rid, if kind == 0 { 1 } else { count }, deps))
                }
                _ => None,
            })
            // `≥1` (and `∃r.⊤`) can clash only against an empty filter (an empty key,
            // which #589 signals) or across a disjoint pair (part B below), so it is
            // counted only on a role of a disjoint pair. This keeps the change off the
            // many `≥1 d` / `∃d.rdfs:Literal` restrictions of ordinary ontologies.
            .filter(|&(rid, n, _)| n >= 2 || (n == 1 && self.in_disjoint_pair(rid)))
            .collect();
        if !unqualified.is_empty() {
            fn add_unqualified<R: ValueRange>(
                by_role: &mut HashMap<RoleId, SetAcc<R>>,
                rid: RoleId,
                n: u32,
                deps: &crate::graph::DepSet,
                h: Option<&RoleHierarchy>,
            ) {
                let filtered = |r: RoleId, by_role: &HashMap<RoleId, SetAcc<R>>| {
                    by_role.get(&r).is_some_and(|a| a.universal.is_some())
                };
                let any = filtered(rid, by_role)
                    || h.is_some_and(|h| {
                        h.super_roles(rid)
                            .iter()
                            .any(|&p| p != rid && filtered(p, by_role))
                    });
                if !any {
                    return;
                }
                let entry = by_role.entry(rid).or_insert_with(|| SetAcc {
                    mins: Vec::new(),
                    maxs: Vec::new(),
                    universal: None,
                    deps: crate::graph::DepSet::new(),
                });
                entry.mins.push(Card::new(R::universe(), n));
                entry.deps = crate::deps::union(&entry.deps, deps);
            }
            for &(rid, k, deps) in &unqualified {
                add_unqualified(&mut int_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut str_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut float_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut decimal_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut date_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut datetime_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut int_set_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut float_set_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut decimal_set_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut date_set_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut datetime_set_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut bool_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut int_union_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut uri_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut double_by_role, rid, k, deps, hierarchy);
                add_unqualified(&mut double_set_by_role, rid, k, deps, hierarchy);
            }
        }
        // #742: the integers are decimals (OWL 2 §4.1), but a value lands in one
        // bucket: `"4"^^xsd:integer` is an integer point and `≤1 p.decimal[3,5]` a
        // decimal limit, so the decimal check never counted the 4. Each integer demand
        // is also a demand in the decimal bucket, over the decimal hull of its range;
        // that is implied by the demand (every value of the range is a decimal in the
        // hull), so it can only add clashes that hold. The reverse is implied too: a
        // decimal demand becomes an integer demand only when every value it allows is
        // a whole number (a whole point, exactly; a set of whole numbers, over its
        // integer hull, so `{3.0, 5.0}` becomes `[3,5]`). Done
        // before the hierarchy lifting, so a limit on a super-role sees it. Nothing
        // sums across buckets (every check, the unqualified limits included, is per
        // bucket), so one value counted in both is never counted twice.
        // Both lists are read from the buckets as filled above, so nothing goes round.
        let mut lifted: Vec<(RoleId, Card<DenseInterval<Decimal>>, crate::graph::DepSet)> =
            Vec::new();
        if !(decimal_by_role.is_empty() && decimal_set_by_role.is_empty()) {
            fn int_hull(iv: &IntInterval) -> DenseInterval<Decimal> {
                DenseInterval {
                    min: iv.min.map(int_as_decimal),
                    min_incl: true,
                    max: iv.max.map(int_as_decimal),
                    max_incl: true,
                }
            }
            for (&rid, a) in &int_by_role {
                for c in a.mins.iter().filter(|c| c.n >= 1) {
                    lifted.push((rid, Card::new(int_hull(&c.range), c.n), a.deps.clone()));
                }
            }
            for (&rid, a) in &int_set_by_role {
                for c in a.mins.iter().filter(|c| c.n >= 1) {
                    let hull = match &c.range {
                        FiniteSet::Top => DenseInterval::all(),
                        FiniteSet::Set(s) => match (s.first(), s.last()) {
                            (Some(&lo), Some(&hi)) => int_hull(&IntInterval {
                                min: Some(lo),
                                max: Some(hi),
                            }),
                            _ => continue,
                        },
                    };
                    lifted.push((rid, Card::new(hull, c.n), a.deps.clone()));
                }
            }
        }
        let mut lowered: Vec<(RoleId, Card<IntInterval>, crate::graph::DepSet)> = Vec::new();
        if !(int_by_role.is_empty() && int_set_by_role.is_empty() && int_union_by_role.is_empty()) {
            fn whole(d: &Decimal) -> Option<i64> {
                if !d.frac.is_empty() {
                    return None;
                }
                let mag: i64 = if d.int.is_empty() {
                    0
                } else {
                    d.int.parse().ok()?
                };
                Some(if d.negative { -mag } else { mag })
            }
            for (&rid, a) in &decimal_by_role {
                for c in a.mins.iter().filter(|c| c.n >= 1) {
                    let r = &c.range;
                    let point = r.min_incl && r.max_incl && r.min.is_some() && r.min == r.max;
                    if let Some(v) = r.min.as_ref().filter(|_| point).and_then(whole) {
                        let iv = IntInterval {
                            min: Some(v),
                            max: Some(v),
                        };
                        lowered.push((rid, Card::new(iv, c.n), a.deps.clone()));
                    }
                }
            }
            for (&rid, a) in &decimal_set_by_role {
                for c in a.mins.iter().filter(|c| c.n >= 1) {
                    let FiniteSet::Set(s) = &c.range else {
                        continue;
                    };
                    let ints: Option<Vec<i64>> = s.iter().map(whole).collect();
                    if let Some(ints) = ints.filter(|v| !v.is_empty()) {
                        let iv = IntInterval {
                            min: ints.iter().min().copied(),
                            max: ints.iter().max().copied(),
                        };
                        lowered.push((rid, Card::new(iv, c.n), a.deps.clone()));
                    }
                }
            }
        }
        // The kill switch is read only when there is something to copy.
        let copying = !lifted.is_empty() || !lowered.is_empty();
        if copying && !dkey_int_decimal_copy_enabled() {
            lifted.clear();
            lowered.clear();
        }
        #[cfg(feature = "counters")]
        if self.counters.int_dec_suppress.get() {
            lifted.clear();
            lowered.clear();
        }
        #[cfg(feature = "counters")]
        self.counters
            .int_dec_pushed
            .set(!(lifted.is_empty() && lowered.is_empty()));
        if !(lifted.is_empty() && lowered.is_empty()) {
            fn push_min<R>(
                by_role: &mut HashMap<RoleId, SetAcc<R>>,
                rid: RoleId,
                card: Card<R>,
                deps: &crate::graph::DepSet,
            ) {
                let entry = by_role.entry(rid).or_insert_with(|| SetAcc {
                    mins: Vec::new(),
                    maxs: Vec::new(),
                    universal: None,
                    deps: crate::graph::DepSet::new(),
                });
                entry.mins.push(card);
                entry.deps = crate::deps::union(&entry.deps, deps);
            }
            // The maps iterate in hash order; `card_sat`'s greedy packing reads demands in
            // order, so push them in `RoleId` order (stable: a role's own order is kept).
            lifted.sort_by_key(|x| x.0);
            lowered.sort_by_key(|x| x.0);
            for (rid, card, deps) in lifted {
                push_min(&mut decimal_by_role, rid, card, &deps);
            }
            for (rid, card, deps) in lowered {
                push_min(&mut int_by_role, rid, card, &deps);
            }
        }
        // #349: fold the data-property hierarchy into every non-integer bucket; the
        // integer buckets are folded together, over `IntUnion`, in the combined
        // check at the end, so a filter in one integer bucket narrows a demand in
        // another.
        if let Some(h) = hierarchy {
            lift_through_hierarchy(&mut str_by_role, h);
            lift_through_hierarchy(&mut float_by_role, h);
            lift_through_hierarchy(&mut decimal_by_role, h);
            lift_through_hierarchy(&mut date_by_role, h);
            lift_through_hierarchy(&mut datetime_by_role, h);
            lift_through_hierarchy(&mut float_set_by_role, h);
            lift_through_hierarchy(&mut decimal_set_by_role, h);
            lift_through_hierarchy(&mut date_set_by_role, h);
            lift_through_hierarchy(&mut datetime_set_by_role, h);
            lift_through_hierarchy(&mut bool_by_role, h);
            lift_through_hierarchy(&mut uri_by_role, h);
            lift_through_hierarchy(&mut double_by_role, h);
            lift_through_hierarchy(&mut double_set_by_role, h);
        }
        // #722: a limit on a super-role over its sub-roles' demands. Decided here,
        // after the lifting, but returned only after every other check found nothing.
        let super_limit = if top.limits.is_empty() || hierarchy.is_none() {
            None
        } else {
            unsat_under_super_limit(&str_by_role, &top, hierarchy)
                .or_else(|| unsat_under_super_limit(&int_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&int_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&int_union_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&float_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&double_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&decimal_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&date_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&datetime_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&float_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&double_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&decimal_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&date_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&datetime_set_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&bool_by_role, &top, hierarchy))
                .or_else(|| unsat_under_super_limit(&uri_by_role, &top, hierarchy))
        };
        // #645 (B): `DisjointDataProperties(d e)` forbids one value on both roles. A
        // demand on `d` (or a sub-role) whose range, narrowed by its role's filter, is
        // a SINGLE value, and one on `e` with that same single value, name two
        // successors that are both that value: a clash. Data successors are separate
        // nodes, so the role-disjointness rule never sees them. Only capacity-1 ranges
        // fire (the IEEE zero point holds two values, #590); wider overlaps need search
        // and stay a miss. The integer family compares across its point and set
        // buckets (`hasValue` gives an `Int` point, `DataOneOf` an `IntSet`).
        if !self.disjoint_role_pairs.is_empty() {
            fn singles<R: ValueRange>(
                by_role: &HashMap<RoleId, SetAcc<R>>,
                top: RoleId,
                h: Option<&RoleHierarchy>,
            ) -> Vec<(R, crate::graph::DepSet)> {
                let mut out = Vec::new();
                for (&q, a) in by_role {
                    let below = q == top || h.is_some_and(|h| h.super_roles(q).contains(&top));
                    if !below {
                        continue;
                    }
                    for c in a.mins.iter().filter(|c| c.n >= 1) {
                        let r = match &a.universal {
                            Some(u) => c.range.intersect(u),
                            None => c.range.clone(),
                        };
                        if r.capacity() == Some(1) {
                            out.push((r, a.deps.clone()));
                        }
                    }
                }
                out
            }
            fn shared<R: ValueRange>(
                by_role: &HashMap<RoleId, SetAcc<R>>,
                d: RoleId,
                e: RoleId,
                h: Option<&RoleHierarchy>,
            ) -> Option<crate::graph::DepSet> {
                let ds = singles(by_role, d, h);
                if ds.is_empty() {
                    return None;
                }
                for (b, db) in singles(by_role, e, h) {
                    for (a, da) in &ds {
                        if a.subset_of(&b) && b.subset_of(a) {
                            return Some(crate::deps::union(da, &db));
                        }
                    }
                }
                None
            }
            // #645 (C): one value can sit in different buckets: the integer `1` is the
            // decimal `1.0`, and an IEEE, decimal or date point is the one-member
            // enumeration of that value. Each family's single values are compared on one
            // canonical key: numbers as an exact `Decimal`; IEEE values by bit identity
            // within one type (float and double are disjoint), never by `==`, and never
            // a zero (`singles` already drops the zero point, which holds both zeros) or
            // a NaN; dates and dateTimes by their key.
            fn keyed<R: ValueRange, K>(
                by_role: &HashMap<RoleId, SetAcc<R>>,
                top: RoleId,
                h: Option<&RoleHierarchy>,
                key: impl Fn(&R) -> Option<K>,
            ) -> Vec<(K, crate::graph::DepSet)> {
                singles(by_role, top, h)
                    .into_iter()
                    .filter_map(|(r, d)| key(&r).map(|k| (k, d)))
                    .collect()
            }
            fn dense_point<T: Clone>(r: &DenseInterval<T>) -> Option<T> {
                r.min.clone()
            }
            fn set_member<T: Clone + Ord>(r: &FiniteSet<T>) -> Option<T> {
                match r {
                    FiniteSet::Set(s) => s.iter().next().cloned(),
                    FiniteSet::Top => None,
                }
            }
            fn ieee_bits(v: OrdF64) -> Option<u64> {
                (v.0 != 0.0 && !v.0.is_nan()).then(|| v.0.to_bits())
            }
            fn clash<K: PartialEq>(
                a: &[(K, crate::graph::DepSet)],
                b: &[(K, crate::graph::DepSet)],
            ) -> Option<crate::graph::DepSet> {
                a.iter().find_map(|(x, da)| {
                    b.iter()
                        .find(|(y, _)| y == x)
                        .map(|(_, db)| crate::deps::union(da, db))
                })
            }
            // Off (`RUSTDL_DISJOINT_VALUE_CROSS_BUCKET=0`): the integers alone, across their
            // point and set buckets, as before (C).
            let cross_bucket = crate::disjoint_value_cross_bucket_enabled();
            let numbers = |top: RoleId| -> Vec<(Decimal, crate::graph::DepSet)> {
                let mut v = keyed(&int_by_role, top, hierarchy, |r| r.min.map(int_as_decimal));
                v.extend(keyed(&int_set_by_role, top, hierarchy, |r| {
                    set_member(r).map(int_as_decimal)
                }));
                if cross_bucket {
                    v.extend(keyed(&decimal_by_role, top, hierarchy, dense_point));
                    v.extend(keyed(&decimal_set_by_role, top, hierarchy, set_member));
                }
                v
            };
            let ieee = |dense: &HashMap<RoleId, SetAcc<DenseInterval<OrdF64>>>,
                        set: &HashMap<RoleId, SetAcc<FiniteSet<OrdF64>>>,
                        top: RoleId|
             -> Vec<(u64, crate::graph::DepSet)> {
                let mut v = keyed(dense, top, hierarchy, |r| {
                    dense_point(r).and_then(ieee_bits)
                });
                v.extend(keyed(set, top, hierarchy, |r| {
                    set_member(r).and_then(ieee_bits)
                }));
                v
            };
            let dates = |top: RoleId| -> Vec<(DateKey, crate::graph::DepSet)> {
                let mut v = keyed(&date_by_role, top, hierarchy, dense_point);
                v.extend(keyed(&date_set_by_role, top, hierarchy, set_member));
                v
            };
            let datetimes = |top: RoleId| -> Vec<(DateTimeKey, crate::graph::DepSet)> {
                let mut v = keyed(&datetime_by_role, top, hierarchy, dense_point);
                v.extend(keyed(&datetime_set_by_role, top, hierarchy, set_member));
                v
            };
            for &(r1, r2) in &self.disjoint_role_pairs {
                let (Role::Named(d), Role::Named(e)) = (r1, r2) else {
                    continue;
                };
                let mut cross = clash(&numbers(d), &numbers(e));
                if cross_bucket {
                    cross = cross
                        .or_else(|| {
                            clash(
                                &ieee(&float_by_role, &float_set_by_role, d),
                                &ieee(&float_by_role, &float_set_by_role, e),
                            )
                        })
                        .or_else(|| {
                            clash(
                                &ieee(&double_by_role, &double_set_by_role, d),
                                &ieee(&double_by_role, &double_set_by_role, e),
                            )
                        })
                        .or_else(|| clash(&dates(d), &dates(e)))
                        .or_else(|| clash(&datetimes(d), &datetimes(e)));
                }
                if cross.is_some() {
                    return cross;
                }
                let found = shared(&str_by_role, d, e, hierarchy)
                    .or_else(|| shared(&float_by_role, d, e, hierarchy))
                    .or_else(|| shared(&decimal_by_role, d, e, hierarchy))
                    .or_else(|| shared(&date_by_role, d, e, hierarchy))
                    .or_else(|| shared(&datetime_by_role, d, e, hierarchy))
                    .or_else(|| shared(&float_set_by_role, d, e, hierarchy))
                    .or_else(|| shared(&decimal_set_by_role, d, e, hierarchy))
                    .or_else(|| shared(&date_set_by_role, d, e, hierarchy))
                    .or_else(|| shared(&datetime_set_by_role, d, e, hierarchy))
                    .or_else(|| shared(&bool_by_role, d, e, hierarchy))
                    .or_else(|| shared(&uri_by_role, d, e, hierarchy))
                    .or_else(|| shared(&double_by_role, d, e, hierarchy))
                    .or_else(|| shared(&double_set_by_role, d, e, hierarchy));
                if found.is_some() {
                    return found;
                }
            }
        }
        // #651: a filter (a data `∀` on the role or a super-role, from a label or a
        // range rule) confines EVERY value of the role to its bucket's value space. A
        // demand (`n ≥ 1`) in a bucket of another value space can then never be met;
        // the per-bucket `card_sat` below never sees the two together, and a qualified
        // `≥n` over a data range creates no successor where the told cross-bucket
        // disjointness would clash. Families as in `seed_cross_bucket_disjoint`: the
        // integers and decimals are one (the integers are decimals); float, double,
        // string, boolean, anyURI and dateTime are each their own. `xsd:date` is left
        // out: no oracle backs date vs dateTime (Konclude: consistent; HermiT rejects
        // `xsd:date`). Only atomic `DKey` fillers are filters, so a complement or a
        // union across families never is (those are signalled at conversion).
        {
            #[derive(Clone, Copy, PartialEq, Eq)]
            enum Fam {
                Num,
                Float,
                Double,
                Str,
                Bool,
                Uri,
                DateTime,
            }
            type Marks = Vec<(RoleId, Fam, crate::graph::DepSet)>;
            fn mark<R>(
                by_role: &HashMap<RoleId, SetAcc<R>>,
                fam: Fam,
                filters: &mut Marks,
                demands: &mut Marks,
            ) {
                for (&q, a) in by_role {
                    if a.universal.is_some() {
                        filters.push((q, fam, a.deps.clone()));
                    }
                    if a.mins.iter().any(|c| c.n >= 1) {
                        demands.push((q, fam, a.deps.clone()));
                    }
                }
            }
            let (mut filters, mut demands): (Marks, Marks) = (Vec::new(), Vec::new());
            for (rid, deps) in real_filters {
                filters.push((rid, Fam::Num, deps.clone()));
            }
            for (rid, deps) in real_demands {
                demands.push((rid, Fam::Num, deps.clone()));
            }
            mark(&int_by_role, Fam::Num, &mut filters, &mut demands);
            mark(&int_set_by_role, Fam::Num, &mut filters, &mut demands);
            mark(&int_union_by_role, Fam::Num, &mut filters, &mut demands);
            mark(&decimal_by_role, Fam::Num, &mut filters, &mut demands);
            mark(&decimal_set_by_role, Fam::Num, &mut filters, &mut demands);
            mark(&float_by_role, Fam::Float, &mut filters, &mut demands);
            mark(&float_set_by_role, Fam::Float, &mut filters, &mut demands);
            mark(&double_by_role, Fam::Double, &mut filters, &mut demands);
            mark(&double_set_by_role, Fam::Double, &mut filters, &mut demands);
            mark(&str_by_role, Fam::Str, &mut filters, &mut demands);
            mark(&bool_by_role, Fam::Bool, &mut filters, &mut demands);
            mark(&uri_by_role, Fam::Uri, &mut filters, &mut demands);
            mark(&datetime_by_role, Fam::DateTime, &mut filters, &mut demands);
            mark(
                &datetime_set_by_role,
                Fam::DateTime,
                &mut filters,
                &mut demands,
            );
            if !filters.is_empty() {
                let mut found: Option<crate::graph::DepSet> = None;
                'cross: for (q, fy, dy) in &demands {
                    for (p, fx, dx) in &filters {
                        let above =
                            p == q || hierarchy.is_some_and(|h| h.super_roles(*q).contains(p));
                        if above && fx != fy {
                            found = Some(crate::deps::union(dy, dx));
                            break 'cross;
                        }
                    }
                }
                if found.is_some() {
                    return found;
                }
            }
        }
        // #651: one value space, two buckets. A set demand and an interval filter (or
        // the reverse) of the same family are counted apart above, so `Range(d,
        // float[0,1])` with `≥2 d.{5f, 6f}` passed both. The values that can serve
        // are the set members inside the interval; fewer than the demand is a clash.
        {
            fn count_in<T: Ord + Clone + owl_dl_datatypes::PointMultiplicity>(
                set: &FiniteSet<T>,
                iv: &DenseInterval<T>,
            ) -> Option<u128> {
                match set {
                    FiniteSet::Set(s) => Some(
                        s.iter()
                            .filter(|v| DenseInterval::point((*v).clone()).subset_of(iv))
                            .count() as u128,
                    ),
                    FiniteSet::Top => None,
                }
            }
            fn cross<S, I>(
                sets: &HashMap<RoleId, SetAcc<S>>,
                ivs: &HashMap<RoleId, SetAcc<I>>,
                h: Option<&RoleHierarchy>,
                fits: impl Fn(&S, &I) -> Option<u128>,
            ) -> Option<crate::graph::DepSet> {
                let above = |q: RoleId, p: RoleId| {
                    p == q || h.is_some_and(|h| h.super_roles(q).contains(&p))
                };
                // A set demand against an interval filter, and an interval demand
                // against a set filter.
                for (&q, sa) in sets {
                    for (&p, ia) in ivs {
                        if !above(q, p) {
                            continue;
                        }
                        if let Some(iv) = &ia.universal {
                            for c in sa.mins.iter().filter(|c| c.n >= 1) {
                                if fits(&c.range, iv).is_some_and(|k| k < u128::from(c.n)) {
                                    return Some(crate::deps::union(&sa.deps, &ia.deps));
                                }
                            }
                        }
                    }
                }
                for (&q, ia) in ivs {
                    for (&p, sa) in sets {
                        if !above(q, p) {
                            continue;
                        }
                        if let Some(set) = &sa.universal {
                            for c in ia.mins.iter().filter(|c| c.n >= 1) {
                                if fits(set, &c.range).is_some_and(|k| k < u128::from(c.n)) {
                                    return Some(crate::deps::union(&sa.deps, &ia.deps));
                                }
                            }
                        }
                    }
                }
                None
            }
            // IEEE members keep their sign (#590) while interval bounds are canonical
            // (`OrdF64::new`), and a facet compares by equality (`-0 = +0`, OWL 2 §4.2):
            // test each member by its canonical value. Each member still counts once,
            // so `{-0, +0}` inside `[0, 0]` is two values.
            fn count_in_ieee(set: &FiniteSet<OrdF64>, iv: &DenseInterval<OrdF64>) -> Option<u128> {
                match set {
                    FiniteSet::Set(s) => Some(
                        s.iter()
                            .filter(|v| DenseInterval::point(OrdF64::new(v.0)).subset_of(iv))
                            .count() as u128,
                    ),
                    FiniteSet::Top => None,
                }
            }
            fn decimal_in_int(d: &Decimal, iv: &IntInterval) -> bool {
                if !d.frac.is_empty() {
                    return false;
                }
                let mag: i128 = if d.int.is_empty() {
                    0
                } else {
                    match d.int.parse() {
                        Ok(m) => m,
                        // Past `i128`: inside exactly when the interval is open there.
                        Err(_) => {
                            return if d.negative {
                                iv.min.is_none()
                            } else {
                                iv.max.is_none()
                            };
                        }
                    }
                };
                let v = if d.negative { -mag } else { mag };
                iv.min.is_none_or(|lo| v >= i128::from(lo))
                    && iv.max.is_none_or(|hi| v <= i128::from(hi))
            }
            let found = cross(&float_set_by_role, &float_by_role, hierarchy, count_in_ieee)
                .or_else(|| {
                    cross(
                        &double_set_by_role,
                        &double_by_role,
                        hierarchy,
                        count_in_ieee,
                    )
                })
                .or_else(|| cross(&decimal_set_by_role, &decimal_by_role, hierarchy, count_in))
                .or_else(|| {
                    cross(
                        &int_set_by_role,
                        &decimal_by_role,
                        hierarchy,
                        |s, iv| match s {
                            FiniteSet::Set(s) => Some(
                                s.iter()
                                    .filter(|&&v| {
                                        DenseInterval::point(int_as_decimal(v)).subset_of(iv)
                                    })
                                    .count() as u128,
                            ),
                            FiniteSet::Top => None,
                        },
                    )
                })
                .or_else(|| {
                    cross(
                        &decimal_set_by_role,
                        &int_by_role,
                        hierarchy,
                        |s, iv| match s {
                            FiniteSet::Set(s) => {
                                Some(s.iter().filter(|d| decimal_in_int(d, iv)).count() as u128)
                            }
                            FiniteSet::Top => None,
                        },
                    )
                });
            if found.is_some() {
                return found;
            }
        }
        // Check integer bucket first (keeps the fast path byte-identical).
        for (&rid, acc) in &int_by_role {
            if integer_sat(acc.universal, &acc.mins, &acc.maxs) == CardSat::Unsat {
                return Some(acc.deps.clone());
            }
            if let Some(deps) = unsat_with_top_limit(rid, acc, &top) {
                return Some(deps);
            }
        }
        // Check string bucket.
        let str_lang = str_by_role.values().any(|a| {
            a.mins
                .iter()
                .chain(&a.maxs)
                .any(|c| c.range.ctx().is_some())
                || a.universal.as_ref().is_some_and(|u| u.ctx().is_some())
        });
        if let Some(deps) = first_unsat(str_by_role, &top) {
            if str_lang {
                crate::bump_counter!(self, str_lang_card_unsat);
            }
            return Some(deps);
        }
        // Check float bucket (dense).
        if let Some(deps) = first_unsat(float_by_role, &top) {
            return Some(deps);
        }
        // Check decimal bucket (dense).
        if let Some(deps) = first_unsat(decimal_by_role, &top) {
            return Some(deps);
        }
        // Check date bucket (dense).
        if let Some(deps) = first_unsat(date_by_role, &top) {
            return Some(deps);
        }
        // Check dateTime bucket (dense).
        if let Some(deps) = first_unsat(datetime_by_role, &top) {
            return Some(deps);
        }
        // Check integer-oneof bucket (FiniteSet<i64>).
        for (&rid, acc) in &int_set_by_role {
            if card_sat::<FiniteSet<i64>>(acc.universal.clone(), &acc.mins, &acc.maxs)
                == CardSat::Unsat
            {
                return Some(acc.deps.clone());
            }
            if let Some(deps) = unsat_with_top_limit(rid, acc, &top) {
                return Some(deps);
            }
        }
        // Check float-oneof bucket (FiniteSet<OrdF64>).
        if let Some(deps) = first_unsat(float_set_by_role, &top) {
            return Some(deps);
        }
        // Check decimal-oneof bucket (FiniteSet<Decimal>).
        if let Some(deps) = first_unsat(decimal_set_by_role, &top) {
            return Some(deps);
        }
        // Check date-oneof bucket (FiniteSet<DateKey>).
        if let Some(deps) = first_unsat(date_set_by_role, &top) {
            return Some(deps);
        }
        // Check dateTime-oneof bucket (FiniteSet<DateTimeKey>).
        if let Some(deps) = first_unsat(datetime_set_by_role, &top) {
            return Some(deps);
        }
        if let Some(deps) = first_unsat(bool_by_role, &top) {
            return Some(deps);
        }
        if let Some(deps) = first_unsat(double_by_role, &top) {
            return Some(deps);
        }
        if let Some(deps) = first_unsat(double_set_by_role, &top) {
            return Some(deps);
        }
        if let Some(deps) = first_unsat(uri_by_role, &top) {
            return Some(deps);
        }
        // #334/#343: integer ranges, integer enumerations and integer interval unions
        // on one property are kept in separate buckets above, so `≥2 p.xsd:integer`
        // never met `∀p.{1}` or `∀p.([0,5] ⊔ [10,15])`. Count them together over
        // `IntUnion`, which embeds the other two exactly, for a property with any union
        // item or with items in two buckets (and, #349, for every integer property
        // when two of them are related by the hierarchy). The `int` and `int_set` per-bucket checks
        // ran first with their own (tighter) deps; unifying the buckets would attach
        // unrelated labels' deps to those clashes, so it stays a later refactor.
        let roles: std::collections::BTreeSet<RoleId> = int_by_role
            .keys()
            .chain(int_set_by_role.keys())
            .chain(int_union_by_role.keys())
            .copied()
            .collect();
        // #349: when two of the node's integer roles are related, a role with items
        // in one bucket can still clash through the other, so every integer role
        // takes part.
        let fold = hierarchy.filter(|&h| {
            let roles: Vec<RoleId> = roles.iter().copied().collect();
            any_related(&roles, h)
        });
        let mut combined: HashMap<RoleId, SetAcc<IntUnion>> = HashMap::new();
        for rid in roles {
            let ia = int_by_role.get(&rid);
            let sa = int_set_by_role.get(&rid);
            let ua = int_union_by_role.get(&rid);
            if fold.is_none() && ua.is_none() && (ia.is_none() || sa.is_none()) {
                continue;
            }
            let iv = |c: &Card<IntInterval>| Card::new(IntUnion::from_interval(c.range), c.n);
            let fs = |c: &Card<FiniteSet<i64>>| Card::new(IntUnion::from_points(&c.range), c.n);
            let mut acc = SetAcc {
                mins: Vec::new(),
                maxs: Vec::new(),
                universal: None,
                deps: crate::graph::DepSet::new(),
            };
            let restrict = |universal: &mut Option<IntUnion>, u: IntUnion| {
                *universal = Some(match universal.take() {
                    Some(prev) => prev.intersect(&u),
                    None => u,
                });
            };
            if let Some(a) = ia {
                acc.mins.extend(a.mins.iter().map(iv));
                acc.maxs.extend(a.maxs.iter().map(iv));
                if let Some(u) = a.universal {
                    restrict(&mut acc.universal, IntUnion::from_interval(u));
                }
                acc.deps = crate::deps::union(&acc.deps, &a.deps);
            }
            if let Some(a) = sa {
                acc.mins.extend(a.mins.iter().map(fs));
                acc.maxs.extend(a.maxs.iter().map(fs));
                if let Some(u) = &a.universal {
                    restrict(&mut acc.universal, IntUnion::from_points(u));
                }
                acc.deps = crate::deps::union(&acc.deps, &a.deps);
            }
            if let Some(a) = ua {
                acc.mins.extend(a.mins.iter().cloned());
                acc.maxs.extend(a.maxs.iter().cloned());
                if let Some(u) = &a.universal {
                    restrict(&mut acc.universal, u.clone());
                }
                acc.deps = crate::deps::union(&acc.deps, &a.deps);
            }
            combined.insert(rid, acc);
        }
        if let Some(h) = fold {
            lift_through_hierarchy(&mut combined, h);
        }
        let mut combined: Vec<(RoleId, SetAcc<IntUnion>)> = combined.into_iter().collect();
        combined.sort_unstable_by_key(|(rid, _)| *rid);
        for (rid, mut acc) in combined {
            let universal = if top.limit_can_clash(rid, &acc.mins) {
                acc.universal.clone()
            } else {
                acc.universal.take()
            };
            if card_sat::<IntUnion>(universal, &acc.mins, &acc.maxs) == CardSat::Unsat {
                return Some(acc.deps);
            }
            if let Some(deps) = unsat_with_top_limit(rid, &acc, &top) {
                return Some(deps);
            }
        }
        super_limit
    }

    /// Partial satisfiability check.
    ///
    /// Seeds a fresh root node labelled with `c` and runs the naive
    /// saturation driver. Returns:
    /// - `Some(false)` if saturation hits a clash;
    /// - `Some(true)` if saturation reaches a stable state under the
    ///   currently-wired rules;
    /// - `None` if the iteration cap was hit before settling
    ///   (defensive guard while the ruleset is incomplete).
    ///
    /// As of commit 6 the full ALC ruleset is wired: `⊓`, `⊔` (via
    /// backtracking search), `∀`, `∃` with naive subset blocking,
    /// and the four absorbed-TBox families (`ConceptRule`,
    /// `NominalRule`, `RoleRule`, residual GCI). For pure ALC with
    /// an absorbed `TBox`, verdicts are sound and complete.
    /// Phase 3 (`ALCHIQ`) and Phase 5 (nominals + complex role
    /// hierarchies) extend the ruleset further.
    pub fn is_satisfiable(&mut self, c: ConceptId) -> Option<bool> {
        const MAX_DEPTH: usize = 256;
        let root = self.new_node();
        self.add_label(root, c);
        search::search(self, MAX_DEPTH).to_option()
    }
}

#[cfg(feature = "counters")]
impl Drop for TableauContext<'_, '_, '_> {
    fn drop(&mut self) {
        if std::env::var("RUSTDL_COUNTERS").as_deref() == Ok("1") {
            // Label each dump with the worker thread id so a parallel
            // classify run's interleaved blocks can be sorted out
            // post-hoc.
            let tid = std::thread::current().id();
            self.counters.dump(&format!("thread={tid:?}"));
        }
    }
}

/// Linear-time subset check for two ascending-sorted slices.
fn is_subset_sorted(small: &[ConceptId], big: &[ConceptId]) -> bool {
    let mut i = 0;
    let mut j = 0;
    while i < small.len() && j < big.len() {
        match small[i].cmp(&big[j]) {
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    i == small.len()
}

/// Whether the main tableau's role matching (`edge_satisfies`, which drives
/// `∀`, `∃`, role rules and `≤n`) also consults the SIGNED role closure (#211,
/// `RUSTDL_TABLEAU_SIGNED_ROLES`, **default ON**, `=0` reverts).
///
/// Without it, an inclusion that crosses polarity through the hierarchy
/// (`SubObjectPropertyOf(ObjectInverseOf(:s) :p)`, an inverse chain, an
/// equivalence with an inverse) is invisible to the tableau: `IF(p)` with
/// `≥2` on such an `s` was `sat` with `incomplete: false` while `HermiT` and
/// Konclude say unsat. Sound by construction — every signed inclusion is
/// entailed — so it can only add matches.
#[must_use]
pub fn signed_role_edges_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_SIGNED_ROLES").is_none_or(|v| v != "0")
}

/// Whether the main tableau's role-chain rule also fires with the dirty node
/// as the chain's MIDDLE (#213, `RUSTDL_TABLEAU_CHAIN_MIDDLE`, **default ON**,
/// `=0` reverts).
///
/// The rule only looked forward from a chain's head, and an edge completing a
/// chain below the head dirties only its own endpoints. So `h —r→ m` then
/// `m —r→ t` never derived `h —r→ t` for a transitive `r`, and
/// `Transitive(r)` + `A ⊑ ∃r.∃r.¬D ⊓ ∀r.D` was satisfiable on `sat` and on
/// classify with the wedge off (`incomplete: false`), while `HermiT` and
/// Konclude say unsat. Every derived edge is licensed by the chain axiom.
#[must_use]
pub fn chain_middle_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_CHAIN_MIDDLE").is_none_or(|v| v != "0")
}

/// Whether the concrete-domain count follows the data-property hierarchy (#349,
/// `RUSTDL_DATA_COUNTING_ROLE_HIERARCHY`, **default ON**, `=0` reverts).
///
/// With `q ⊑ p` every `q`-value is a `p`-value. The count keyed demands, limits
/// and `∀` filters on the exact property, so `≤1 p.{1,2}` never counted values
/// asserted on `q`, a miss `HermiT` and Konclude both report as inconsistent. Under
/// the flag a `∀` on `p` also filters `q`, and a demand on `q`, narrowed by `q`'s
/// own filter, is also a demand on `p`. Both are entailed, so this only adds
/// clashes that hold.
#[must_use]
pub fn data_counting_role_hierarchy_enabled() -> bool {
    std::env::var_os("RUSTDL_DATA_COUNTING_ROLE_HIERARCHY").is_none_or(|v| v != "0")
}

/// Whether the concrete-domain count takes an unqualified `≤n r` as a limit on `r`'s
/// data values (#722, `RUSTDL_DATA_UNQUALIFIED_LIMIT`, **default ON**, `=0`
/// reverts, `=report` counts without acting).
///
/// A `FunctionalDataProperty(r)` is `⊤ ⊑ ≤1 r`, a `Max` over `⊤` with no data range,
/// so the count skipped it. A qualified `≥2 r.D` builds no successors (the count owns
/// it), so the object `≤1` never met it either: `∃q.(≤1 r ⊓ ≥2 r.{"a","b"})` was
/// satisfiable. At most `n` successors in all is at most `n` in each bucket, so the
/// limit is entailed and only adds clashes that hold.
#[must_use]
pub fn data_unqualified_limit_enabled() -> bool {
    std::env::var_os("RUSTDL_DATA_UNQUALIFIED_LIMIT").is_none_or(|v| v != "0" && v != "report")
}

/// `RUSTDL_DATA_UNQUALIFIED_LIMIT=report`: run the limit's check and count it
/// (`cd_top_limit_checks`, `cd_top_limit_unsat`), but never clash on it, so the search
/// is main's. The counts exist only under `--features counters`: without it, `report`
/// acts like `0`, and the first call says so once on stderr.
#[must_use]
pub fn data_unqualified_limit_report() -> bool {
    let report = std::env::var_os("RUSTDL_DATA_UNQUALIFIED_LIMIT").is_some_and(|v| v == "report");
    #[cfg(not(feature = "counters"))]
    if report {
        static WARNED: std::sync::Once = std::sync::Once::new();
        WARNED.call_once(|| {
            eprintln!(
                "rustdl: RUSTDL_DATA_UNQUALIFIED_LIMIT=report counts only in a build with \
                 --features counters; this build acts as if it were 0"
            );
        });
    }
    report
}

/// Whether the `DisjointDataProperties` shared-value check compares one value across
/// buckets (#645 (C), `RUSTDL_DISJOINT_VALUE_CROSS_BUCKET`, **default ON**, `=0`
/// reverts): integers and decimals as one exact decimal, an IEEE value (by bit identity,
/// never a zero or NaN), a date or a dateTime against the one-member enumeration of the
/// same value. Off, only the integer point and set buckets are compared across, as
/// before.
#[must_use]
pub fn disjoint_value_cross_bucket_enabled() -> bool {
    std::env::var_os("RUSTDL_DISJOINT_VALUE_CROSS_BUCKET").is_none_or(|v| v != "0")
}

/// Whether a data count copies demands between the integer and decimal buckets (#742,
/// `RUSTDL_DKEY_INT_DECIMAL_COPY`, **default ON**, `=0` reverts): an integer demand also
/// counts, over its decimal hull, in a decimal limit, and a decimal demand allowing only
/// whole numbers also counts, over its integer hull, in an integer limit (both implied by
/// the original demand, so they only add clashes that hold). Off, each value counts only in its own
/// bucket, as before: `≤1 p.decimal[3,5]` with `4` and `4.5` is a miss again (not an FP).
#[must_use]
pub fn dkey_int_decimal_copy_enabled() -> bool {
    std::env::var_os("RUSTDL_DKEY_INT_DECIMAL_COPY").is_none_or(|v| v != "0")
}

/// Whether the search tries a `∀R` disjunct first at a node with few
/// `R`-successors (#288, `RUSTDL_FORALL_FIRST`, **default ON**, `=0` reverts).
///
/// A definition `D ≡ ∃R.C` leaves the disjunction `∀R.¬C ⊔ D` on every node.
/// Trying `D` first fires `D ⊑ ∃R.C`, whose fresh successor carries the same
/// disjunctions, so the model grows until blocking stops it. The `∀` disjunct
/// generates nothing. On a 6-axiom core of PMD core this took `sat` from
/// 3.9 CPU-s and 361 nodes to 0.01 CPU-s. It does push its filler into every
/// `R`-successor, so a node with more than three keeps the old order: without
/// that bound, hundreds of role assertions on one individual turned a 1.6 s
/// `consistent` into a budget `unknown`.
///
/// This changes only the order branches are tried in. That is sound, and on a
/// complete search the verdict is the same either way. It is not order-proof in
/// practice: budgets cut searches differently, and the `≤n` trial merge (#76)
/// commits to the first pair that does not clash at once, so a different order
/// can reach a different committed pair.
#[must_use]
pub fn forall_first_enabled() -> bool {
    std::env::var_os("RUSTDL_FORALL_FIRST").is_none_or(|v| v != "0")
}

/// Whether the search keeps branching in the completion-graph tree of its last
/// decision while that tree has open decisions (#377,
/// `RUSTDL_TREE_STICKY_BRANCHING=1`, **default OFF**).
///
/// A probe with `ABox` individuals has several trees: the test node's and one
/// per individual. With no edges between them they are independent, but the
/// selectors took the first open decision in node order, and nodes of the
/// trees interleave, so the decision stack did too. A clash in one tree
/// backjumps to that tree's own decision, which is right, but undoing to its
/// checkpoint also pops every decision the other tree made since, and that
/// tree then searches again from there. On `core-3250-b` (6 axioms and one
/// `ClassAssertion`) the test node's tree made over 630,000 decisions in 60 s,
/// where alone its whole search takes 55,329.
///
/// With the flag on, the selectors still scan in node order but prefer an open
/// decision whose node is in the tree of the last decision opened, so a tree is
/// finished before another is started. `sat Alkyl` on that core answers in
/// about 13 CPU-s. A fixed tree order was tried first and was worse: taking the
/// lowest root first finished near-empty individual trees before the test
/// node's, and lost 7 of 1,800 fuzz cases that node order decides at once.
///
/// This changes only which decision is taken next. Every option of every
/// decision is still tried, and a leaf is still `Sat` only when no selector
/// finds an open decision in any tree. That is sound, and on a complete search
/// the verdict is the same either way. Budgets and depth caps can cut a
/// different order at a different place.
#[must_use]
pub fn tree_sticky_branching_enabled() -> bool {
    std::env::var_os("RUSTDL_TREE_STICKY_BRANCHING").is_some_and(|v| v == "1")
}

/// Whether a `≤n R.C` disjunct is tried first at a node that has at most `n`
/// `R`-neighbours (#382, **default ON**, `RUSTDL_MAX_FIRST=0` reverts).
///
/// A definition `D ≡ A ⊓ =1 R.B` leaves the residual `¬A ⊔ D ⊔ ≤0 R.B ⊔ ≥2 R.B`
/// on every `A` node. Trying `D` first forces `D`'s own `=1` successors, and on
/// `ore_ont_3250`'s functional-group definitions every `CarbonAtom` node became
/// every group it could be, whose overlapping counts clashed deep in the tree.
/// A `≤n` the node already meets generates nothing, as a `∀` does (#288). Only
/// the order of options changes, so this is sound, and on a complete search the
/// verdict is the same.
#[must_use]
pub fn max_first_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_FIRST").is_none_or(|v| v != "0")
}

/// Whether every node counts as carrying `⊤` for the `∃`, `≥n` and `≤n` witness
/// tests, and the choose rule skips a `≤n R.⊤` (#382, **default ON**,
/// `RUSTDL_TOP_FILLER=0` reverts).
///
/// `⊤` holds everywhere, so counting every `R`-neighbour for `≤n R.⊤` is the
/// semantics. Before, a neighbour counted only once the choose rule had labelled
/// it `⊤`: its other option, `¬⊤ = ⊥`, always clashes, so the outcome was the
/// same, but each `⊤` label carried the choose decision's id, and every clash
/// downstream depended on it. On `ore_ont_3250` that decision was opened 9,446
/// times in 30 s. A branch id affects backjumping only in the frame that owns it,
/// and an exhausted choose frame returned exactly its `⊤` branch's clash deps
/// minus its own id, so dropping the frame narrows no dependency a clash rests
/// on.
///
/// It also enforces a `≤n R.⊤` the choose rule could not fire on: one first
/// interned by a query, whose body has no registered complement. And with fewer
/// `⊤` labels, subset blocking can fire on nodes it did not before, which only
/// suppresses generation.
///
/// Counting and skipping the choose belong together: skipping the choose alone
/// leaves `≤n R.⊤` unenforced, a false `Sat`.
#[must_use]
pub fn top_filler_enabled() -> bool {
    std::env::var_os("RUSTDL_TOP_FILLER").is_none_or(|v| v != "0")
}

/// Whether the choice of which `≤n` witnesses to merge is a search branch
/// (#293, `RUSTDL_MAX_CHOICE_POINT`, **default ON**, `=0` reverts).
///
/// The `≤`-rule is don't-know nondeterministic over the pair. `apply_max`
/// trial-merged pairs inside saturation and committed to the first one that
/// did not clash at once (#76), so a pair that clashed only later read as
/// `Unsat` with no other pair tried: `A ⊑ ≤2 s.C` with witnesses `C ⊓ ∀p.X`,
/// `C ⊓ ∃p.¬X` and a third, harmless one was reported unsatisfiable. With this
/// on, `apply_max` merges only a forced pair (exactly one candidate) and leaves
/// two or more to `search`, which branches over them and backtracks.
#[must_use]
pub fn max_choice_point_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_CHOICE_POINT").is_none_or(|v| v != "0")
}

/// #370 `RUSTDL_MERGE_EXACT_DEPS` (**default ON** since #490, `=0` reverts): exact
/// dependency sets for `≤n` merges. Each distinctness mark records the
/// decisions it depends on ([`TableauContext::mark_distinct_with_deps`]), and
/// three sites that took every active decision use them instead:
///
/// * P4, an exhausted merge frame (`search::Frame::merge`): the `≤n` label, the
///   witnesses (their edges and qualifier labels) and the marks among the
///   witnesses up to the pivot, which are what removed the other options;
/// * P7, `apply_max`'s forced merge when some witness pair is distinct (only
///   with [`max_choice_point_enabled`]: without it the merge is a pick among
///   pairs, which the marks do not justify);
/// * a refused nominal merge's `⊥` (`rules::apply_nominal_assignment`, #490):
///   both `Nominal` labels' deps and the mark that refused it.
///
/// Either conservative set made every clash below a `≤n` depend on every open
/// decision and turned back-jumping off above it: with both exact,
/// `ore_ont_10019`/`6485` `subclass SulfoxideGroup SulfinicAcidGeneralGroup` with
/// the wedge off, and the #288 fuzz case q0244, answer in under a second where
/// main stalls.
///
/// The `≥n` rule's all-witnesses path (`RUSTDL_MIN_FRESH_WITNESSES=0`) marks
/// existing witnesses distinct, which no dep set justifies (#304), so it keeps
/// every active decision.
#[must_use]
pub fn merge_exact_deps_enabled() -> bool {
    std::env::var_os("RUSTDL_MERGE_EXACT_DEPS").is_none_or(|v| v != "0")
}

/// Whether the `≥n R.C` rule counts existing witnesses only when `n` of them
/// are already pairwise distinct, and otherwise makes `n` fresh ones (#304,
/// `RUSTDL_MIN_FRESH_WITNESSES`, **default ON**, `=0` reverts).
///
/// `apply_min` used to count every existing `R`-neighbour carrying `C` and mark
/// up to `n` of them distinct, generating only the shortfall. Distinctness of
/// two existing witnesses is not entailed by `≥n R.C`, and a later `≤m R.D`
/// that had to merge them answered unsat for a class `HermiT` calls
/// satisfiable: `≥2 r.D1` marked two `D1`-carrying witnesses distinct, and the
/// only model merges them.
#[must_use]
pub fn min_fresh_witnesses_enabled() -> bool {
    std::env::var_os("RUSTDL_MIN_FRESH_WITNESSES").is_none_or(|v| v != "0")
}

/// Whether `apply_max`'s `⊥`, added when every candidate merge is rejected or
/// excluded, carries precise deps (#288, `RUSTDL_MAX_PRECISE_BOT`, **default
/// ON**, `=0` reverts): the `≤n` label's, the witnesses' edges and qualifier
/// labels, and the clash each rejected trial merge produced. A distinct pair
/// still adds every active decision, since `mark_distinct` records no deps.
/// The old set, every active decision, stopped back-jumping at each such `⊥`.
#[must_use]
pub fn max_precise_bot_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_PRECISE_BOT").is_none_or(|v| v != "0")
}

/// Whether a forced `≤n` merge in `apply_max` keeps the older node (#288,
/// `RUSTDL_MAX_MERGE_KEEP_OLDER`, **default ON**, `=0` reverts).
///
/// `apply_max` merged the later witness in neighbour order into the earlier
/// one. Neighbour order lists successors before predecessors, so a functional
/// role reached through an inverse merged the node's predecessor into a fresh
/// successor. Re-parenting the predecessor's children then made one of them a
/// root, which is never blocked, and on PMD core `sat PMD_0010100` generated
/// nodes without end where v0.4.40 answered in 1.2 s. The newer node (higher
/// index) is now merged into the older one, as the standard `≤`-rule merges a
/// successor into its predecessor.
#[must_use]
pub fn max_merge_keep_older_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_MERGE_KEEP_OLDER").is_none_or(|v| v != "0")
}

/// Whether `search` re-runs `saturate` once more before answering `Sat`
/// (#294, `RUSTDL_SAT_LEAF_RESATURATE`, **default ON**, `=0` reverts).
///
/// A label added to a node does not dirty its neighbours, so within one
/// `saturate` call a rule that reads a neighbour's labels can miss a late one:
/// `A ⊑ ≤1 s.C` with two witnesses created as `C ⊓ …` counted no `C`-witness,
/// because `apply_and` ran on them after `A`. The next `saturate` marks every
/// node dirty and catches it, but a `Sat` leaf had no next call, so `sat`
/// answered `sat` for a class `HermiT` calls unsatisfiable. Costs one full pass
/// per `Sat` leaf.
#[must_use]
pub fn sat_leaf_resaturate_enabled() -> bool {
    std::env::var_os("RUSTDL_SAT_LEAF_RESATURATE").is_none_or(|v| v != "0")
}

/// Whether `saturate` may skip nodes with no rule work (#288,
/// `RUSTDL_INCREMENTAL_SATURATE`, **default ON**, `=0` reverts).
///
/// A full call marks every node dirty and scans them in order. When the trail
/// shows a saturation fixpoint followed by label additions alone, a call
/// instead dirties those nodes, their neighbours and the nodes the last call
/// deferred, and visits nodes in the same order. Every mutation dirties its
/// nodes and their neighbours that the first scan has yet to reach, and defers
/// the rest to the next call, which is when a full pass would next visit them.
/// Rules other than blocking read at most a node and its neighbours, and a node
/// skipped as blocked stays deferred until a visit finds it unblocked (see
/// `TableauContext::note_blocked_skip`). So without a deadline the rules fire
/// in the same order as on the full path and the search makes the same
/// decisions; with one, less work per call can change which probes time out.
/// Every branch decision re-ran every rule on every node before this; on PMD
/// core that was most of the cost.
#[must_use]
pub fn incremental_saturate_enabled() -> bool {
    std::env::var_os("RUSTDL_INCREMENTAL_SATURATE").is_none_or(|v| v != "0")
}

/// Whether anywhere (pairwise) blocking is enabled for the main tableau.
///
/// Opt-IN: returns `true` only when `RUSTDL_ANYWHERE_BLOCKING=1`. Default
/// (unset / any other value) is `false` — the historical ancestor-scoped
/// pair blocking. Read ONCE per [`TableauContext`] at construction and cached
/// in the `anywhere_blocking` field; the hot `is_blocked` path never re-reads
/// the environment. The reasoner crate carries a mirror `*_enabled()` for
/// `RUSTDL_MAX_TRIAL_MERGE` — **default ON**; `=0` reverts.
///
/// Issue #76 (SOUNDNESS). The SROIQ `≤`-rule is don't-know nondeterministic
/// over WHICH pair of witnesses to merge. `apply_max` runs in the
/// deterministic saturation pass and used to commit to the first pair not
/// marked distinct; when that pair was the one inconsistent combination its
/// clash propagated as `Unsat`, yielding a FALSE-POSITIVE subsumption.
///
/// With this on, each candidate pair is merged behind a checkpoint and kept
/// only if the survivor is clash-free, rolling back otherwise. If no pair
/// survives, the pre-existing `Bot` arm still fires — sound, since satisfying
/// `≤n` requires SOME merge and every candidate is immediately contradictory.
///
/// PARTIAL by construction: a pair that clashes only deeper is still committed
/// to without a choice point. The complete fix is a backtrackable choice point
/// over merge pairs in `search.rs`, which branches over CONCEPTS today and so
/// needs a new branching primitive.
#[must_use]
pub fn max_trial_merge_enabled() -> bool {
    // Default-ON idiom: an EMPTY value enables.
    std::env::var_os("RUSTDL_MAX_TRIAL_MERGE").is_none_or(|v| v != "0")
}

/// #664: the indirect-blocking memo. `possible` holds for one trail generation. The
/// direct and suspended verdicts, indexed by node (0 unknown, 1 a "no" no refusal
/// shaped, 2 yes, 3 a "no" a refusal shaped), survive a generation below the trail's
/// touched floor (`indirect_memo_fresh`).
#[derive(Default, Debug)]
struct IndirectMemo {
    generation: u64,
    possible: Option<bool>,
    direct: Vec<u8>,
    suspended: Vec<u8>,
    /// Debug: cache hits seen, for the sampled from-scratch check.
    #[cfg(debug_assertions)]
    hits: u64,
}

impl IndirectMemo {
    /// `(verdict, fragile)`: a fragile entry depends on a guard (see `put`).
    fn get(v: &[u8], n: NodeId) -> Option<(bool, bool)> {
        match v.get(n.index() as usize) {
            Some(1) => Some((false, false)),
            Some(2) => Some((true, true)),
            Some(3) => Some((false, true)),
            _ => None,
        }
    }

    /// A "yes" is always fragile: a guard turning on refuses it.
    fn put(v: &mut Vec<u8>, n: NodeId, b: bool, refused: bool) {
        let i = n.index() as usize;
        if v.len() <= i {
            v.resize(i + 1, 0);
        }
        v[i] = if b {
            2
        } else if refused {
            3
        } else {
            1
        };
    }

    /// Drop every entry a guard could change: all but the unrefused "no"s.
    fn drop_fragile(v: &mut [u8]) {
        for e in v.iter_mut() {
            if *e != 1 {
                *e = 0;
            }
        }
    }

    /// Whether a debug from-scratch check runs on this hit: every hit for the
    /// first 4096, then every 64th.
    #[cfg(debug_assertions)]
    fn check_due(&mut self) -> bool {
        self.hits += 1;
        self.hits <= 4096 || self.hits.is_multiple_of(64)
    }
}

/// #664: whether pair-blocking uses the stricter parent condition
/// (`RUSTDL_TABLEAU_PARENT_EQ_BLOCK`, **default ON**, `=0` reverts to the subset).
///
/// Subset pair-blocking (`L(y) ⊆ L(x)`, `L(y') ⊆ L(x')`) is not the SHIQ condition,
/// which takes equality for both (and, with role chains, more context still: #671). With inverse roles a blocker can lean on its richer
/// parent: an `∃R⁻.K` met by a `K` parent under `InverseFunctional(R)`, or a `∀R⁻.C`
/// chain back to an ancestor. The unravelled copy of the blocked node has neither, so
/// a refutation is lost and the class reads satisfiable with no caveat (#664: `par1`,
/// `inv1`, `b1`). v5: in the blocking regime (`regime.rs`: inverse reading, no role
/// chain) the parents must agree on `Rel(E)`, with indirect blocking, no suspended
/// blocker and generate-last; with inverses the parent edges must carry equal role sets.
/// Off restores the subset condition exactly. Outside the regime the subset runs, and a
/// role chain can still hide a refutation (#671;
/// `docs/known-limitations/tableau-blocking-outside-regime.md`).
#[must_use]
pub fn tableau_parent_eq_block_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_PARENT_EQ_BLOCK").is_none_or(|v| v != "0")
}

static UNENCODED_CHAIN_BLOCK_SATS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// #712: tableau searches that ended `Sat` after any pair block in a context with
/// unencoded role chains (a fallback such as the state cap, a late reader, or
/// `RUSTDL_NONSIMPLE_ENCODE=0`). Pair blocking is not proven to give a model there: a
/// chain can carry a requirement past the parent (`late1`, `cap_lp3`), and a rerun's
/// one-sided chain-`sup` comparison is a heuristic ([`TableauContext::edges_block`]). A
/// search there that used no block is not counted: its `Sat` is a finite model.
/// Cumulative over the process; a caller reads it before and after a query.
/// Conservative: a block on a branch the search later left counts too.
#[must_use]
pub fn unencoded_chain_block_sats() -> u64 {
    UNENCODED_CHAIN_BLOCK_SATS.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn note_unencoded_chain_block_sat() {
    UNENCODED_CHAIN_BLOCK_SATS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// #664 v5: in the blocking regime, `∃`/`≥n` wait while the node or its parent has an
/// open disjunction (`RUSTDL_TABLEAU_GENERATE_LAST`, **default ON**, `=0` off). See
/// [`TableauContext::generation_waits`].
#[must_use]
pub fn tableau_generate_last_enabled() -> bool {
    std::env::var_os("RUSTDL_TABLEAU_GENERATE_LAST").is_none_or(|v| v != "0")
}

/// #664 v5: a query whose ontology is in the blocking regime uses anywhere blocking on
/// every path, the deadline-bound ones included (`RUSTDL_REGIME_ANYWHERE_BLOCKING`,
/// **default ON**, `=0` off). Ancestor blocking under a parent condition stricter than
/// the subset explodes: `to_inf_18` lost its definite "inconsistent" through the
/// bounded consistency pre-check. `RUSTDL_ANYWHERE_BLOCKING` still overrides.
#[must_use]
pub fn regime_anywhere_blocking_enabled() -> bool {
    std::env::var_os("RUSTDL_REGIME_ANYWHERE_BLOCKING").is_none_or(|v| v != "0")
}

/// An `Or` label none of whose disjuncts is in `labels` (sorted): the open `⊔` the
/// search branches on, and the one generation waits for.
pub(crate) fn or_is_open(pool: &ConceptPool, c: ConceptId, labels: &[ConceptId]) -> bool {
    matches!(pool.get(c), ConceptExpr::Or(args) if !args.iter().any(|d| labels.binary_search(d).is_ok()))
}

/// discoverability alongside the other gate fns.
#[must_use]
pub fn anywhere_blocking_enabled() -> bool {
    std::env::var_os("RUSTDL_ANYWHERE_BLOCKING").is_some_and(|v| v == "1")
}

/// Deterministic live-node cap for the deadline-free saturate/search path.
/// `RUSTDL_MAX_NODES` (default 50000; `0` disables). Cached once (#35 v4).
#[must_use]
pub fn max_nodes() -> Option<usize> {
    use std::sync::OnceLock;
    static CAP: OnceLock<Option<usize>> = OnceLock::new();
    *CAP.get_or_init(|| match std::env::var("RUSTDL_MAX_NODES") {
        Ok(v) => match v.trim().parse::<usize>() {
            Ok(0) => None,
            Ok(n) => Some(n),
            Err(_) => Some(50_000),
        },
        Err(_) => Some(50_000),
    })
}

thread_local! {
    /// A per-thread replacement for [`max_nodes`], set by [`NodeCapOverride`]:
    /// `(active, cap)`, where `cap == None` disables the cap. A thread spawned
    /// for a search does not inherit it; the spawner passes
    /// [`effective_max_nodes`] on explicitly.
    static NODE_CAP_OVERRIDE: std::cell::Cell<(bool, Option<usize>)> =
        const { std::cell::Cell::new((false, None)) };
}

/// The live-node cap the current thread's searches use: the
/// [`NodeCapOverride`] in force, else [`max_nodes`].
#[must_use]
pub fn effective_max_nodes() -> Option<usize> {
    match NODE_CAP_OVERRIDE.with(std::cell::Cell::get) {
        (true, cap) => cap,
        (false, _) => max_nodes(),
    }
}

/// Live-node cap for a deadline-FREE single query (`sat`, `subclass`, `instance`
/// with no probe deadline), #363 A2. Such a query has no other bound, so the cap
/// is its only safety net, but at the 50000 default it cut ORE queries that
/// finish in about a second a little past it, and they now report `unknown`
/// rather than a silent `sat`. An explicit `RUSTDL_MAX_NODES` wins (tests and
/// users who set it keep exact control). Otherwise `RUSTDL_QUERY_MAX_NODES`
/// (default 500000; `0` disables). Cached once.
#[must_use]
pub fn query_max_nodes() -> Option<usize> {
    use std::sync::OnceLock;
    static CAP: OnceLock<Option<usize>> = OnceLock::new();
    *CAP.get_or_init(|| {
        if std::env::var_os("RUSTDL_MAX_NODES").is_some() {
            return max_nodes();
        }
        match std::env::var("RUSTDL_QUERY_MAX_NODES") {
            Ok(v) => match v.trim().parse::<usize>() {
                Ok(0) => None,
                Ok(n) => Some(n),
                Err(_) => Some(500_000),
            },
            Err(_) => Some(500_000),
        }
    })
}

/// Replaces the live-node cap for searches on this thread until dropped
/// (restoring the previous value). The CLI and Python single-query entry points
/// (`sat`, `subclass`, `explain`, `instance`, `instances`, and the class-expression
/// queries `sat-expr`, `subclass-expr`, `instances-expr`) and the CLI `prove` set it to
/// [`query_max_nodes`] via
/// `owl_dl_reasoner::single_query_node_cap`; classify, consistency, every
/// deadline-bounded path and multi-probe callers (`justify`, …) never set it, so
/// they keep [`max_nodes`].
#[must_use = "the override lasts only while the guard is alive"]
pub struct NodeCapOverride {
    prev: (bool, Option<usize>),
}

impl NodeCapOverride {
    /// Use `cap` (`None` = no cap) for searches on this thread.
    pub fn enter(cap: Option<usize>) -> Self {
        let prev = NODE_CAP_OVERRIDE.with(|c| c.replace((true, cap)));
        Self { prev }
    }
}

impl Drop for NodeCapOverride {
    fn drop(&mut self) {
        NODE_CAP_OVERRIDE.with(|c| c.set(self.prev));
    }
}

/// Nominals-first scheduling (#35 v4). **Default OFF** — dormant/deferred: a
/// bake-off found this scheduling did not bound the issue #35 target bug (the
/// validated fix is the realize pair-timeout + hard `NodeCap` safety net, gated
/// independently). Set `RUSTDL_NOMINAL_FIRST=1` to opt in to the deferred-A
/// experiment (unconditional ∃/≥ generation otherwise). Cached once.
#[must_use]
pub fn nominal_first_enabled() -> bool {
    use std::sync::OnceLock;
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| matches!(std::env::var("RUSTDL_NOMINAL_FIRST").as_deref(), Ok("1")))
}

/// Count inverse-induced (`preds`/flip) successors in `≤n`/functional merges
/// (sound; closes a completeness gap on inverse+functional cyclic patterns,
/// e.g. galen). **Default ON** since 2026-07-11 — the incremental
/// `horn_fixpoint` merge (rather than the old whole-graph re-fire) makes this
/// fast in practice (galen MISSED 10 → 1, ~840 ms; wine 19.78 s → 90 ms;
/// corpus FP=0). Set `RUSTDL_INVERSE_FUNC_MERGE=0` to revert to the old
/// (incomplete) behaviour. See docs/known-limitations.
/// Skip a Horn clause's body match when its single head atom is `Class(c, X)` and
/// the node already carries `c` (#128). `HyperNode::add` is keep-first, so every
/// binding the match could produce would resolve to `NoChange` — the skip is an
/// IDENTITY on both the verdict and the dep-sets, not an approximation.
/// **Default ON**; set `RUSTDL_HEAD_PRESENT_SKIP=0` to revert.
#[must_use]
pub fn head_present_skip_enabled() -> bool {
    std::env::var_os("RUSTDL_HEAD_PRESENT_SKIP").is_none_or(|v| v != "0")
}

/// Pin the new edge into edge-triggered matches (`RUSTDL_HYPER_EDGE_PIN`,
/// **default ON**, `=0` reverts). An `Event::Edge` fires every Horn clause with a
/// body atom on the edge's role as a full re-match. A census over 227 ORE
/// ontologies found 94–96% of those bindings do not use the new edge at all, so
/// they were already found when their last fact arrived. With the flag on, an
/// edge-triggered match enumerates only bindings in which the new edge occupies
/// one of the body's role-atom positions (in either orientation).
///
/// The roots are unchanged (the same four trigger tables decide where a clause is
/// fired), so this never finds a binding today's dispatch would not. It drops only
/// bindings that do not use the edge. Those that were missed by every trigger are
/// recovered by the #137 re-seed net before any `Sat`, as today.
///
/// With the pin on, that net is the backstop for those bindings, so
/// `RUSTDL_RESEED_VERIFY=0` is no longer a harmless performance knob: unpinned
/// matching recovered some of them incidentally, and pinned matching does not.
///
/// Flip evidence (two arms over all 1,920 ORE, `classify`, 60 s cap, one thread):
/// 1,752 of 1,753 both-completed ontologies answer identically, the one difference
/// being `ore_ont_12698`, which differs between runs of either arm; 3 time-outs
/// finish (`ore_ont_13647`, `2232`, `3562`); none goes the other way.
#[must_use]
pub fn hyper_edge_pin_enabled() -> bool {
    std::env::var_os("RUSTDL_HYPER_EDGE_PIN").is_none_or(|v| v != "0")
}

#[must_use]
pub fn inverse_func_merge_enabled() -> bool {
    std::env::var_os("RUSTDL_INVERSE_FUNC_MERGE").is_none_or(|v| v != "0")
}

/// An `xsd:integer` value as the exact `xsd:decimal` it also is (the integers are
/// decimals), in [`owl_dl_datatypes::Decimal`]'s normalised form.
fn int_as_decimal(v: i64) -> owl_dl_datatypes::Decimal {
    owl_dl_datatypes::Decimal {
        negative: v < 0,
        int: if v == 0 {
            String::new()
        } else {
            v.unsigned_abs().to_string()
        },
        frac: String::new(),
    }
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod tests {
    use super::*;
    use owl_dl_core::{
        AbsorbedTBox, ClassId, ConceptRule, IndividualId, NominalRule, Role, RoleHierarchyBuilder,
        RoleId, RoleRule,
    };

    fn pool_with_a_and_not_a() -> (ConceptPool, ConceptId, ConceptId) {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        (pool, a, not_a)
    }

    #[test]
    fn new_node_creates_empty_node() {
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        assert_eq!(n.index(), 0);
        assert!(ctx.graph().node(n).labels().is_empty());
        assert!(ctx.graph().node(n).edges().is_empty());
    }

    #[test]
    fn add_label_is_idempotent_and_records_once() {
        let (pool, a, _) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let trail_len_before = ctx.trail().len();
        assert!(ctx.add_label(n, a));
        assert!(!ctx.add_label(n, a));
        assert_eq!(ctx.graph().node(n).labels(), &[a]);
        assert_eq!(ctx.trail().len(), trail_len_before + 1);
    }

    #[test]
    fn add_label_default_deps_are_empty() {
        // Phase 4 commit 1 invariant: the legacy `add_label` API
        // attaches an empty `DepSet`. This pins the no-behaviour-change
        // contract for the data-plumbing commit.
        let (pool, a, _) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        assert_eq!(
            ctx.label_deps_of(n, a).map(smallvec::SmallVec::as_slice),
            Some(&[][..])
        );
    }

    #[test]
    fn add_label_with_deps_normalises_and_persists() {
        // Deps are stored sorted + deduped; lockstep with the label.
        let (pool, a, _) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        // Intentionally unsorted with a duplicate — the API should
        // canonicalise.
        ctx.add_label_with_deps(n, a, &[3, 1, 1, 2]);
        assert_eq!(
            ctx.label_deps_of(n, a).map(smallvec::SmallVec::as_slice),
            Some(&[1u32, 2, 3][..])
        );
    }

    #[test]
    fn pending_nominal_disjunction_tbox_and_materialized() {
        // #35 v4: the nominal-covering Or (`A ⊑ {x,y}`) is a DEFERRED
        // concept-rule conclusion — at generation time the node carries only
        // the atomic trigger, so the predicate must consult the TBox.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let x = pool.nominal(IndividualId::new(0));
        let y = pool.nominal(IndividualId::new(1));
        let one_of = pool.or([x, y]);
        // TBox: A ⊑ {x,y} as a concept-rule (trigger A, conclusion one_of).
        let mut tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: ClassId::new(0),
                conclusion: one_of,
            }],
            ..AbsorbedTBox::default()
        };
        tbox.finalize(); // builds concept_rules_by_trigger
        let hierarchy = RoleHierarchyBuilder::with_roles(0).build();
        let mut ctx = TableauContext::with_tbox_and_hierarchy(&pool, &tbox, &hierarchy);

        // Pending case: node has only atomic A -> Or not materialized ->
        // still pending.
        let n = ctx.new_node();
        ctx.add_label(n, a);
        assert!(
            ctx.has_pending_nominal_disjunction(n),
            "pending via TBox concept-rule"
        );

        // Materialized-open case.
        let n2 = ctx.new_node();
        ctx.add_label(n2, one_of);
        assert!(
            ctx.has_pending_nominal_disjunction(n2),
            "materialized open Or"
        );

        // Resolved: a disjunct present -> not pending.
        ctx.add_label(n2, x);
        assert!(!ctx.has_pending_nominal_disjunction(n2), "resolved");

        // Plain atomic with no covering rule -> not pending.
        let mut pool2 = ConceptPool::new();
        let b = pool2.atomic(ClassId::new(1));
        let mut ctx2 = TableauContext::new(&pool2);
        let n3 = ctx2.new_node();
        ctx2.add_label(n3, b);
        assert!(
            !ctx2.has_pending_nominal_disjunction(n3),
            "plain atomic, no TBox"
        );
    }

    #[test]
    #[ignore = "nominal-first deferred (A redesign); opt-in RUSTDL_NOMINAL_FIRST=1, run with --ignored"]
    fn min_defers_under_pending_nominal_tbox() {
        // #35 v4 Task 3: with nominals-first scheduling on, `apply_min`
        // (and `apply_exists`) must DEFER generation while the node still
        // carries a pending nominal-covering disjunction (here `A ⊑ {x,y}`
        // as a TBox concept-rule) — the o-rule merges the node into its
        // canonical nominal before it can spawn successors. Mechanical
        // check only; end-to-end validation is the Task 5 driver gate.
        //
        // NOTE (deferred, 2026-07-23): `RUSTDL_NOMINAL_FIRST` now defaults
        // OFF (nominal-first scheduling did not bound the issue #35 target
        // bug; the validated fix is the realize pair-timeout + hard NodeCap
        // safety net, independent of this flag). This test documents the
        // deferred-A behaviour and only passes with `RUSTDL_NOMINAL_FIRST=1`
        // set process-wide before the `OnceLock` initializes (run with
        // `--ignored` in a dedicated process, since `nominal_first_enabled`
        // is OnceLock-cached and shared with other tests in this binary).
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let c = pool.atomic(ClassId::new(1));
        let x = pool.nominal(IndividualId::new(0));
        let y = pool.nominal(IndividualId::new(1));
        let one_of = pool.or([x, y]);
        let min_2rc = pool.min(2, Role::Named(RoleId::new(0)), c);
        let mut tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: ClassId::new(0),
                conclusion: one_of,
            }],
            ..AbsorbedTBox::default()
        };
        tbox.finalize();
        let hierarchy = RoleHierarchyBuilder::with_roles(1).build();
        let mut ctx = TableauContext::with_tbox_and_hierarchy(&pool, &tbox, &hierarchy);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        ctx.add_label(n, min_2rc);
        assert!(ctx.has_pending_nominal_disjunction(n), "precondition");

        let before = ctx.graph().len();
        let out = apply_min(&mut ctx, n);
        assert_eq!(out, RuleOutcome::NoChange, "≥-generation deferred");
        assert_eq!(ctx.graph().len(), before, "no successor generated");
    }

    #[test]
    fn rollback_drops_label_and_its_deps_in_lockstep() {
        // After a checkpointed add_label_with_deps and a rollback, both
        // labels[] and label_deps[] must shrink by one.
        let (pool, a, _) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let cp = ctx.checkpoint();
        ctx.add_label_with_deps(n, a, &[7]);
        assert_eq!(ctx.graph().node(n).labels(), &[a]);
        assert_eq!(
            ctx.label_deps_of(n, a).map(smallvec::SmallVec::as_slice),
            Some(&[7u32][..])
        );
        ctx.rollback_to(cp);
        assert!(ctx.graph().node(n).labels().is_empty());
        assert!(ctx.label_deps_of(n, a).is_none());
    }

    #[test]
    fn apply_and_propagates_deps_to_conjuncts() {
        // L(x) ← And([a, b]) with deps={5} ⇒ a and b should both be
        // added to L(x) with deps={5}. Phase 4 commit 2 propagation.
        use crate::apply_and;
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let and_ab = pool.and([a, b]);
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label_with_deps(n, and_ab, &[5]);
        let _ = apply_and(&mut ctx, n);
        assert_eq!(
            ctx.label_deps_of(n, a).map(smallvec::SmallVec::as_slice),
            Some(&[5u32][..])
        );
        assert_eq!(
            ctx.label_deps_of(n, b).map(smallvec::SmallVec::as_slice),
            Some(&[5u32][..])
        );
    }

    #[test]
    fn push_pop_branch_round_trip() {
        // Branch ids monotonic-increasing; active_branches reflects
        // push/pop discipline.
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        assert!(ctx.active_branches().is_empty());
        let b0 = ctx.push_branch();
        let b1 = ctx.push_branch();
        assert_eq!(b0, 0);
        assert_eq!(b1, 1);
        assert_eq!(ctx.active_branches(), &[0, 1]);
        ctx.pop_branch();
        assert_eq!(ctx.active_branches(), &[0]);
        let b2 = ctx.push_branch();
        // Branch ids don't reuse popped values.
        assert_eq!(b2, 2);
        ctx.pop_branch();
        ctx.pop_branch();
        assert!(ctx.active_branches().is_empty());
    }

    #[test]
    fn clash_decision_labels_translates_branch_ids_to_disjuncts() {
        // CDBL Phase 1: record (branch → disjunct) decisions, then
        // translate a clash DepSet (branch ids) into the structural
        // disjunct-concept set.
        let mut pool = ConceptPool::new();
        let d_a = pool.atomic(ClassId::new(10));
        let d_b = pool.atomic(ClassId::new(11));
        let d_c = pool.atomic(ClassId::new(12));
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let b0 = ctx.push_branch();
        ctx.record_decision(b0, n, d_a);
        let b1 = ctx.push_branch();
        ctx.record_decision(b1, n, d_b);
        let b2 = ctx.push_branch();
        ctx.record_decision(b2, n, d_c);
        // A clash that depended on branches 0 and 2 maps to {d_a, d_c}.
        let labels = ctx.clash_decision_labels(&[b0, b2]);
        assert_eq!(labels, vec![d_a, d_c]);
        // All three branches → all three disjuncts, sorted+deduped.
        let all = ctx.clash_decision_labels(&[b2, b0, b1]);
        assert_eq!(all, vec![d_a, d_b, d_c]);
    }

    #[test]
    fn clash_decision_labels_skips_undecided_and_out_of_range_branches() {
        // Branch ids without a recorded decision (e.g. the choose
        // rule's branch) and ids beyond the recorded range are
        // skipped, not panicked on.
        let mut pool = ConceptPool::new();
        let d_a = pool.atomic(ClassId::new(5));
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let b0 = ctx.push_branch();
        ctx.record_decision(b0, n, d_a);
        let b1 = ctx.push_branch(); // no record_decision for b1
        // Clash deps reference b1 (undecided) and 99 (out of range).
        let labels = ctx.clash_decision_labels(&[b0, b1, 99]);
        assert_eq!(labels, vec![d_a]);
    }

    #[test]
    fn verify_node_local_clash_detects_complementary_pair() {
        // {A, ¬A} co-occurring clashes node-locally.
        let (pool, a, not_a) = pool_with_a_and_not_a();
        let tbox = AbsorbedTBox::default();
        let hierarchy = RoleHierarchyBuilder::with_roles(0).build();
        assert!(verify_node_local_clash(
            &pool,
            &tbox,
            &hierarchy,
            &[a, not_a],
            64
        ));
    }

    #[test]
    fn verify_node_local_clash_detects_disjointness_via_concept_rule() {
        // A ⊑ ¬B (disjointness absorbed as a concept rule). The
        // label-set {A, B} clashes node-locally: the rule fires
        // `¬B` from `A`, contradicting the present `B`.
        let mut pool = ConceptPool::new();
        let a_cls = ClassId::new(0);
        let b_cls = ClassId::new(1);
        let a = pool.atomic(a_cls);
        let b = pool.atomic(b_cls);
        let not_b = pool.not(b);
        let tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: a_cls,
                conclusion: not_b,
            }],
            ..AbsorbedTBox::default()
        };
        let mut tbox = tbox;
        tbox.finalize();
        let hierarchy = RoleHierarchyBuilder::with_roles(0).build();
        assert!(verify_node_local_clash(
            &pool,
            &tbox,
            &hierarchy,
            &[a, b],
            64
        ));
    }

    #[test]
    fn verify_node_local_clash_is_false_for_satisfiable_set() {
        // {A, B} with no disjointness — node-locally satisfiable.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let tbox = AbsorbedTBox::default();
        let hierarchy = RoleHierarchyBuilder::with_roles(0).build();
        assert!(!verify_node_local_clash(
            &pool,
            &tbox,
            &hierarchy,
            &[a, b],
            64
        ));
    }

    #[test]
    fn verify_node_local_clash_ignores_existential_only_clashes() {
        // A ⊑ ∃R.(B ⊓ ¬B): the clash needs a successor, so it is
        // NOT node-local — verify must return false (conservative),
        // since the label-set {A} alone doesn't reproduce the clash
        // without generating the successor.
        let mut pool = ConceptPool::new();
        let a_cls = ClassId::new(0);
        let a = pool.atomic(a_cls);
        let b = pool.atomic(ClassId::new(1));
        let not_b = pool.not(b);
        let bad = pool.and([b, not_b]);
        let r = RoleId::new(0);
        let some_r_bad = pool.some(Role::named(r), bad);
        let mut tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: a_cls,
                conclusion: some_r_bad,
            }],
            ..AbsorbedTBox::default()
        };
        tbox.finalize();
        let hierarchy = RoleHierarchyBuilder::with_roles(1).build();
        // {A} alone: node-local rules add the ∃ label but do NOT
        // generate the successor, so no clash is detected here.
        assert!(!verify_node_local_clash(&pool, &tbox, &hierarchy, &[a], 64));
    }

    #[test]
    fn record_decision_latest_wins_for_reused_branch_id() {
        // branch() reuses my_id across the disjunct loop, recording
        // each disjunct as it's tried. The latest record for a branch
        // id reflects the choice currently under trial.
        let mut pool = ConceptPool::new();
        let d_first = pool.atomic(ClassId::new(1));
        let d_second = pool.atomic(ClassId::new(2));
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let b = ctx.push_branch();
        ctx.record_decision(b, n, d_first);
        ctx.record_decision(b, n, d_second); // overwrites
        assert_eq!(ctx.clash_decision_labels(&[b]), vec![d_second]);
    }

    #[test]
    fn labels_stay_sorted() {
        let mut pool = ConceptPool::new();
        let c0 = pool.atomic(ClassId::new(0));
        let c1 = pool.atomic(ClassId::new(1));
        let c2 = pool.atomic(ClassId::new(2));
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, c2);
        ctx.add_label(n, c0);
        ctx.add_label(n, c1);
        let labels = ctx.graph().node(n).labels();
        let mut sorted = labels.to_vec();
        sorted.sort();
        assert_eq!(labels, sorted.as_slice());
    }

    #[test]
    fn clash_on_bot() {
        let mut pool = ConceptPool::new();
        let bot = pool.bot();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        assert!(!ctx.clash_in(n));
        ctx.add_label(n, bot);
        assert!(ctx.clash_in(n));
    }

    #[test]
    fn clash_on_complementary_pair() {
        let (pool, a, not_a) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        assert!(!ctx.clash_in(n));
        ctx.add_label(n, not_a);
        assert!(ctx.clash_in(n));
    }

    #[test]
    fn trail_round_trip_undoes_label_and_clears_clash() {
        let (pool, a, not_a) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        let cp = ctx.checkpoint();
        ctx.add_label(n, not_a);
        assert!(ctx.clash_in(n));
        ctx.rollback_to(cp);
        assert!(!ctx.clash_in(n));
        assert_eq!(ctx.graph().node(n).labels(), &[a]);
    }

    #[test]
    fn rollback_drops_nodes_created_after_checkpoint() {
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        let n0 = ctx.new_node();
        let cp = ctx.checkpoint();
        let _n1 = ctx.new_node();
        let _n2 = ctx.new_node();
        assert_eq!(ctx.graph().len(), 3);
        ctx.rollback_to(cp);
        assert_eq!(ctx.graph().len(), 1);
        assert_eq!(n0.index(), 0);
    }

    #[test]
    fn rollback_undoes_edge_addition() {
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        let from = ctx.new_node();
        let to = ctx.new_node();
        let cp = ctx.checkpoint();
        ctx.add_edge(from, RoleId::new(0), to);
        assert_eq!(ctx.graph().node(from).edges().len(), 1);
        ctx.rollback_to(cp);
        assert!(ctx.graph().node(from).edges().is_empty());
    }

    /// `n` distinct atomic concepts.
    fn pool_with_atomics(n: u32) -> (ConceptPool, Vec<ConceptId>) {
        let mut pool = ConceptPool::new();
        let cs = (0..n).map(|i| pool.atomic(ClassId::new(i))).collect();
        (pool, cs)
    }

    /// #491: every node's `label_sig` equals a fresh recompute from its labels.
    /// Checks the whole graph, so a node the rollback forgot to recompute fails.
    fn assert_label_sigs_exact(ctx: &TableauContext<'_, '_, '_>, what: &str) {
        let g = ctx.graph();
        for i in 0..g.len() {
            let id = NodeId::new(u32::try_from(i).expect("node index fits u32"));
            assert_eq!(
                g.blocking(id).label_sig,
                crate::graph::label_sig_of(g.node(id).labels()),
                "[{what}] label_sig is stale at node {i}"
            );
        }
    }

    #[test]
    fn rollback_keeps_label_sig_exact_across_nested_checkpoints() {
        let (pool, cs) = pool_with_atomics(20);
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        for &c in &cs[..3] {
            ctx.add_label(n, c);
        }
        let outer = ctx.checkpoint();
        for &c in &cs[3..10] {
            ctx.add_label(n, c);
        }
        let inner = ctx.checkpoint();
        for &c in &cs[10..] {
            ctx.add_label(n, c);
        }
        assert_label_sigs_exact(&ctx, "before");
        ctx.rollback_to(inner);
        assert_eq!(ctx.graph().node(n).labels().len(), 10);
        assert_label_sigs_exact(&ctx, "inner");
        ctx.rollback_to(outer);
        assert_eq!(ctx.graph().node(n).labels(), &cs[..3]);
        assert_label_sigs_exact(&ctx, "outer");
    }

    /// Labels on two nodes in alternation, so the touched list is n0, n1, n0, …
    /// and only the sort-and-dedup (not the last-pushed skip) collapses it.
    #[test]
    fn rollback_keeps_label_sig_exact_on_interleaved_nodes() {
        let (pool, cs) = pool_with_atomics(40);
        let mut ctx = TableauContext::new(&pool);
        let n0 = ctx.new_node();
        let n1 = ctx.new_node();
        let outer = ctx.checkpoint();
        for (i, &c) in cs[..20].iter().enumerate() {
            ctx.add_label(if i % 2 == 0 { n0 } else { n1 }, c);
        }
        let inner = ctx.checkpoint();
        for (i, &c) in cs[20..].iter().enumerate() {
            ctx.add_label(if i % 2 == 0 { n1 } else { n0 }, c);
        }
        ctx.rollback_to(inner);
        assert_eq!(ctx.graph().node(n0).labels().len(), 10);
        assert_eq!(ctx.graph().node(n1).labels().len(), 10);
        assert_label_sigs_exact(&ctx, "inner");
        ctx.rollback_to(outer);
        assert!(ctx.graph().node(n0).labels().is_empty());
        assert!(ctx.graph().node(n1).labels().is_empty());
        assert_label_sigs_exact(&ctx, "outer");
        assert_eq!(ctx.graph().blocking(n0).label_sig, 0);
        assert_eq!(ctx.graph().blocking(n1).label_sig, 0);
    }

    /// Two labels that share a signature bit: removing one must keep the bit
    /// while the other is still there, and clear it once both are gone.
    #[test]
    fn rollback_keeps_a_shared_signature_bit() {
        let (pool, cs) = pool_with_atomics(200);
        let bit = crate::graph::label_sig_bit;
        let (a, b) = cs
            .iter()
            .enumerate()
            .find_map(|(i, &x)| {
                cs[i + 1..]
                    .iter()
                    .find(|&&y| bit(y) == bit(x))
                    .map(|&y| (x, y))
            })
            .expect("200 concepts over 64 bits share a bit");
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        let cp = ctx.checkpoint();
        ctx.add_label(n, b);
        ctx.rollback_to(cp);
        assert_eq!(ctx.graph().blocking(n).label_sig, bit(a), "a's bit stays");
        assert_label_sigs_exact(&ctx, "one left");
        let m = ctx.new_node();
        let cp = ctx.checkpoint();
        ctx.add_label(m, a);
        ctx.add_label(m, b);
        ctx.rollback_to(cp);
        assert_eq!(ctx.graph().blocking(m).label_sig, 0, "both gone");
        assert_label_sigs_exact(&ctx, "both gone");
    }

    /// A labelled node created after the checkpoint is truncated by the rollback;
    /// the recompute must skip it and still fix the surviving node.
    #[test]
    fn rollback_recomputes_label_sig_past_a_truncated_node() {
        let (pool, cs) = pool_with_atomics(10);
        let mut ctx = TableauContext::new(&pool);
        let n0 = ctx.new_node();
        ctx.add_label(n0, cs[0]);
        let cp = ctx.checkpoint();
        let n1 = ctx.new_node();
        ctx.add_label(n1, cs[1]);
        ctx.add_label(n0, cs[2]);
        ctx.add_label(n1, cs[3]);
        ctx.rollback_to(cp);
        assert_eq!(ctx.graph().len(), 1);
        assert_eq!(ctx.graph().node(n0).labels(), &[cs[0]]);
        assert_label_sigs_exact(&ctx, "after truncation");
    }

    /// The #491 cost canary: a rollback recomputes each touched node's signature
    /// once, not once per undone label (K·L hashes on a big node).
    #[test]
    fn rollback_recomputes_label_sig_once_per_touched_node() {
        use crate::graph::LABEL_SIG_RECOMPUTES;
        let (pool, cs) = pool_with_atomics(60);
        let mut ctx = TableauContext::new(&pool);
        let n0 = ctx.new_node();
        let n1 = ctx.new_node();
        for &c in &cs[..5] {
            ctx.add_label(n0, c);
        }
        let cp = ctx.checkpoint();
        for &c in &cs[5..40] {
            ctx.add_label(n0, c);
        }
        LABEL_SIG_RECOMPUTES.with(|c| c.set(0));
        ctx.rollback_to(cp);
        assert_eq!(
            LABEL_SIG_RECOMPUTES.with(std::cell::Cell::get),
            1,
            "one node"
        );
        let cp = ctx.checkpoint();
        for (i, &c) in cs[40..].iter().enumerate() {
            ctx.add_label(if i % 2 == 0 { n0 } else { n1 }, c);
        }
        LABEL_SIG_RECOMPUTES.with(|c| c.set(0));
        ctx.rollback_to(cp);
        assert_eq!(
            LABEL_SIG_RECOMPUTES.with(std::cell::Cell::get),
            2,
            "two nodes"
        );
        assert_label_sigs_exact(&ctx, "after");
    }

    fn check_sat(pool: &ConceptPool, c: ConceptId) -> Option<bool> {
        let mut ctx = TableauContext::new(pool);
        ctx.is_satisfiable(c)
    }

    #[test]
    fn satisfiable_trivial_shapes() {
        let mut pool = ConceptPool::new();
        let top = pool.top();
        let a = pool.atomic(ClassId::new(0));
        let self_r = pool.self_restriction(Role::named(RoleId::new(0)));
        assert_eq!(check_sat(&pool, top), Some(true));
        assert_eq!(check_sat(&pool, a), Some(true));
        assert_eq!(check_sat(&pool, self_r), Some(true));
    }

    #[test]
    fn unsatisfiable_bot() {
        let mut pool = ConceptPool::new();
        let bot = pool.bot();
        assert_eq!(check_sat(&pool, bot), Some(false));
    }

    /// #373: a `¬∃r.Self` clash rests on the self-edge as well as the label, so
    /// the `⊥` carries the edge's deps. With only the (deterministic) label's
    /// deps, the search back-jumped past the decision that made the edge.
    #[test]
    fn negative_self_clash_carries_the_self_edge_deps() {
        let mut pool = ConceptPool::new();
        let r = RoleId::new(0);
        let self_r = pool.self_restriction(Role::named(r));
        let not_self_r = pool.not(self_r);
        let bot = pool.bot();
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, not_self_r);
        ctx.add_edge_with_deps(n, r, n, &[7]);
        let _ = apply_self_restriction(&mut ctx, n);
        let deps = ctx.label_deps_of(n, bot).expect("clash");
        assert!(
            deps.binary_search(&7).is_ok(),
            "deps {deps:?} miss the edge's 7"
        );
    }

    #[test]
    fn and_rule_decomposes_conjunction() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let a_and_b = pool.and([a, b]);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, a_and_b);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(root).has_label(a));
        assert!(ctx.graph().node(root).has_label(b));
    }

    #[test]
    fn unsatisfiable_a_and_not_a() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let conj = pool.and([a, not_a]);
        assert_eq!(check_sat(&pool, conj), Some(false));
    }

    /// #475: a chain whose propagation runs against the node scan order, so one
    /// saturation iteration cannot reach the fixpoint: `z`, `y`, `x` are created in
    /// that order, `x —r→ y —r→ z`, and `L(x) = {∀r.∀r.A}`.
    fn reverse_chain(pool: &mut ConceptPool) -> ConceptId {
        let a = pool.atomic(ClassId::new(0));
        let inner = pool.all(Role::named(RoleId::new(0)), a);
        pool.all(Role::named(RoleId::new(0)), inner)
    }

    fn reverse_chain_ctx(pool: &ConceptPool, top: ConceptId) -> TableauContext<'_, '_, '_> {
        let mut ctx = TableauContext::new(pool);
        let z = ctx.new_node();
        let y = ctx.new_node();
        let x = ctx.new_node();
        ctx.add_edge(x, RoleId::new(0), y);
        ctx.add_edge(y, RoleId::new(0), z);
        ctx.add_label(x, top);
        ctx
    }

    #[test]
    fn the_iteration_cap_latches_a_saturation_stall() {
        let mut pool = ConceptPool::new();
        let top = reverse_chain(&mut pool);
        let mut ctx = reverse_chain_ctx(&pool, top);
        assert!(!ctx.saturation_stalled());
        assert_eq!(saturate(&mut ctx, 1), SaturationResult::Stalled);
        assert!(
            ctx.saturation_stalled(),
            "running out of iterations must latch the stall (#475)"
        );
    }

    /// #562: at the search's default, a pass that only adds labels and edges is not
    /// counted, so propagation against the scan order is not cut by the cap.
    #[test]
    fn label_only_passes_do_not_count_against_the_cap_562() {
        let mut pool = ConceptPool::new();
        let top = reverse_chain(&mut pool);
        let mut ctx = reverse_chain_ctx(&pool, top);
        assert_eq!(
            crate::saturate::saturate_counting_structural_passes(&mut ctx, 1),
            SaturationResult::Stable
        );
        assert!(!ctx.saturation_stalled());
    }

    /// #562: a pass that makes a node still counts. `∀r.∀r.∃s.A` climbs back down
    /// the reverse chain in two free passes, and the third makes `z`'s successor.
    #[test]
    fn node_making_passes_still_count_against_the_cap_562() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let some = pool.some(Role::named(RoleId::new(1)), a);
        let inner = pool.all(Role::named(RoleId::new(0)), some);
        let top = pool.all(Role::named(RoleId::new(0)), inner);
        let mut ctx = reverse_chain_ctx(&pool, top);
        assert_eq!(
            crate::saturate::saturate_counting_structural_passes(&mut ctx, 1),
            SaturationResult::Stalled
        );
        assert!(ctx.saturation_stalled());
        let mut ctx = reverse_chain_ctx(&pool, top);
        assert_eq!(
            crate::saturate::saturate_counting_structural_passes(&mut ctx, 2),
            SaturationResult::Stable
        );
    }

    #[test]
    fn a_deadline_inside_saturation_is_not_a_stall() {
        // The deadline exits return `Stalled` too; only the cap is the bug signal.
        let mut pool = ConceptPool::new();
        let top = reverse_chain(&mut pool);
        let mut ctx = reverse_chain_ctx(&pool, top);
        ctx.set_deadline(std::time::Instant::now());
        assert_eq!(saturate(&mut ctx, 4096), SaturationResult::Stalled);
        assert!(ctx.deadline_reached() || ctx.check_deadline());
        assert!(
            !ctx.saturation_stalled(),
            "a deadline cut inside saturation must not read as a stall (#475)"
        );
    }

    #[test]
    fn a_saturation_that_reaches_its_fixpoint_latches_nothing() {
        let mut pool = ConceptPool::new();
        let top = reverse_chain(&mut pool);
        let mut ctx = reverse_chain_ctx(&pool, top);
        assert_eq!(saturate(&mut ctx, 4096), SaturationResult::Stable);
        assert!(!ctx.saturation_stalled());
    }

    #[test]
    fn forall_propagates_to_successor() {
        // L(x) = {∀R.A}, x —R→ y  ⇒  L(y) gets A.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let forall_r_a = pool.all(Role::named(r), a);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(x, forall_r_a);
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(y).has_label(a));
    }

    #[test]
    fn forall_skips_other_roles() {
        // L(x) = {∀R.A}, x —S→ y with S ≠ R  ⇒  L(y) stays empty.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let s = RoleId::new(1);
        let forall_r_a = pool.all(Role::named(r), a);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(x, forall_r_a);
        ctx.add_edge(x, s, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(!ctx.graph().node(y).has_label(a));
    }

    #[test]
    fn forall_clash_via_propagated_label() {
        // L(x) = {∀R.A}, L(y) = {¬A}, x —R→ y  ⇒  clash at y after
        // propagation.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let r = RoleId::new(0);
        let forall_r_a = pool.all(Role::named(r), a);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(x, forall_r_a);
        ctx.add_label(y, not_a);
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        // Deps empty: this trail uses the deps-free `add_label`/
        // `add_edge` API, so the clash propagation has nothing to
        // attribute branch-wise. We assert the variant + the node;
        // the DepSet is just the empty Vec.
        assert!(matches!(result, SaturationResult::Clash(n, _) if n == y));
    }

    #[test]
    fn forall_composes_with_and() {
        // L(x) = {∀R.(A ⊓ B)}, x —R→ y  ⇒  L(y) ends with {A⊓B, A, B}
        // after one ⊓ decomposition at y.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let a_and_b = pool.and([a, b]);
        let r = RoleId::new(0);
        let forall_r_ab = pool.all(Role::named(r), a_and_b);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(x, forall_r_ab);
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(y).has_label(a));
        assert!(ctx.graph().node(y).has_label(b));
    }

    #[test]
    fn and_rule_decomposes_nested_conjunction() {
        // (A ⊓ B) ⊓ (C ⊓ Not(A)) — the inner conjunctions are
        // flattened by ConceptPool::and, but this test guards the
        // saturation path that finds A and Not(A) co-resident at the
        // root.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let not_a = pool.not(a);
        let left = pool.and([a, b]);
        let right = pool.and([c, not_a]);
        let conj = pool.and([left, right]);
        assert_eq!(check_sat(&pool, conj), Some(false));
    }

    #[test]
    fn concept_rule_fires_on_atomic_label() {
        // A ⊑ B, L(x) = {A}  ⇒  B added to L(x).
        let mut pool = ConceptPool::new();
        let a_class = ClassId::new(0);
        let a = pool.atomic(a_class);
        let b = pool.atomic(ClassId::new(1));
        let tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: a_class,
                conclusion: b,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(x).has_label(b));
    }

    #[test]
    fn concept_rule_unsat_via_chained_trigger() {
        // A ⊑ B, B ⊑ ¬A  ⇒  any model containing A is unsatisfiable.
        let mut pool = ConceptPool::new();
        let a_class = ClassId::new(0);
        let b_class = ClassId::new(1);
        let a = pool.atomic(a_class);
        let b = pool.atomic(b_class);
        let not_a = pool.not(a);
        let tbox = AbsorbedTBox {
            concept_rules: vec![
                ConceptRule {
                    trigger: a_class,
                    conclusion: b,
                },
                ConceptRule {
                    trigger: b_class,
                    conclusion: not_a,
                },
            ],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        let result = saturate(&mut ctx, 16);
        assert!(matches!(result, SaturationResult::Clash(n, _) if n == x));
    }

    #[test]
    fn nominal_rule_fires_on_nominal_label() {
        let mut pool = ConceptPool::new();
        let ind = IndividualId::new(0);
        let nominal = pool.nominal(ind);
        let b = pool.atomic(ClassId::new(0));
        let tbox = AbsorbedTBox {
            nominal_rules: vec![NominalRule {
                individual: ind,
                conclusion: b,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        ctx.add_label(x, nominal);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(x).has_label(b));
    }

    #[test]
    fn role_rule_unguarded_fires_on_every_edge() {
        // ⊤ ⊑ ∀R.C absorbed to RoleRule { role: R, guard: None,
        // target_label: C }. x —R→ y  ⇒  C ∈ L(y).
        let mut pool = ConceptPool::new();
        let r = RoleId::new(0);
        let c = pool.atomic(ClassId::new(0));
        let tbox = AbsorbedTBox {
            role_rules: vec![RoleRule {
                role: Role::Named(r),
                guard: None,
                target_label: c,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(y).has_label(c));
    }

    #[test]
    fn role_rule_guarded_skips_when_guard_absent() {
        // A ⊑ ∀R.C absorbed to RoleRule { role: R, guard: Some(A),
        // target_label: C }. L(x) = {} (no guard), x —R→ y  ⇒  C ∉ L(y).
        let mut pool = ConceptPool::new();
        let a_class = ClassId::new(0);
        let r = RoleId::new(0);
        let c = pool.atomic(ClassId::new(1));
        let tbox = AbsorbedTBox {
            role_rules: vec![RoleRule {
                role: Role::Named(r),
                guard: Some(a_class),
                target_label: c,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(!ctx.graph().node(y).has_label(c));
    }

    #[test]
    fn role_rule_guarded_fires_when_guard_present() {
        let mut pool = ConceptPool::new();
        let a_class = ClassId::new(0);
        let a = pool.atomic(a_class);
        let r = RoleId::new(0);
        let c = pool.atomic(ClassId::new(1));
        let tbox = AbsorbedTBox {
            role_rules: vec![RoleRule {
                role: Role::Named(r),
                guard: Some(a_class),
                target_label: c,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(x, a);
        ctx.add_edge(x, r, y);
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(y).has_label(c));
    }

    #[test]
    fn or_satisfied_by_first_disjunct() {
        // A ⊔ B is satisfiable; search picks A.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let or = pool.or([a, b]);
        assert_eq!(check_sat(&pool, or), Some(true));
    }

    #[test]
    fn or_with_first_disjunct_unsat_backtracks_to_second() {
        // (A ⊓ ¬A) ⊔ B — first disjunct clashes, search must
        // rollback and try the second.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let b = pool.atomic(ClassId::new(1));
        let bad = pool.and([a, not_a]);
        let or = pool.or([bad, b]);
        assert_eq!(check_sat(&pool, or), Some(true));
    }

    #[test]
    fn or_all_disjuncts_unsat_returns_false() {
        // (A ⊓ ¬A) ⊔ (B ⊓ ¬B) — every branch clashes.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let b = pool.atomic(ClassId::new(1));
        let not_b = pool.not(b);
        let bad_a = pool.and([a, not_a]);
        let bad_b = pool.and([b, not_b]);
        let or = pool.or([bad_a, bad_b]);
        assert_eq!(check_sat(&pool, or), Some(false));
    }

    #[test]
    fn or_resolved_implicitly_by_deterministic_rule() {
        // (A ⊔ B) ⊓ A — ⊓ adds A; the disjunction is then closed
        // by the existing A label without an explicit branch.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let or = pool.or([a, b]);
        let conj = pool.and([or, a]);
        assert_eq!(check_sat(&pool, conj), Some(true));
    }

    #[test]
    fn or_closed_when_a_disjunct_already_present() {
        // L(x) = {A, A ⊔ B} — no open disjunction; saturate &
        // search return Stable / Some(true) without branching.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let or = pool.or([a, b]);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        ctx.add_label(x, or);
        let initial_label_count = ctx.graph().node(x).labels().len();
        // search should succeed with no additional labels added.
        let result = search::search(&mut ctx, 16);
        assert_eq!(result, search::SearchVerdict::Sat);
        assert_eq!(ctx.graph().node(x).labels().len(), initial_label_count);
    }

    #[test]
    fn backjumping_unsat_carries_empty_deps_when_clash_is_root() {
        // L(x) = {A, ¬A} — clash is present in the *root* state
        // before any `⊔` branching could happen. `search` should
        // return `Unsat(empty)` — empty deps mean the clash didn't
        // depend on any branch decision. Phase 4 commit 5 invariant.
        let (pool, a, not_a) = pool_with_a_and_not_a();
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        ctx.add_label(x, not_a);
        let result = search::search(&mut ctx, 16);
        assert!(
            matches!(result, search::SearchVerdict::Unsat(ref deps) if deps.is_empty()),
            "expected Unsat(empty deps) for a root-level clash, got {result:?}"
        );
    }

    #[test]
    fn backjumping_unsat_inside_branch_keeps_state_clean() {
        // L(x) = {A, ¬A, A ⊔ B}. The clash on `{A, ¬A}` is
        // pre-branch — even after `Frame::or` allocates a `branch_id`
        // and tries adding A, the saturation finds the clash with
        // *zero* deps (neither label depends on `branch_id`). Because
        // `branch_id ∉ {}`, back-jumping fires: branch() returns
        // Unsat without trying the second disjunct.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let not_a = pool.not(a);
        let or_ab = pool.or([a, b]);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        ctx.add_label(x, not_a);
        ctx.add_label(x, or_ab);
        let result = search::search(&mut ctx, 16);
        assert!(
            matches!(result, search::SearchVerdict::Unsat(_)),
            "expected Unsat, got {result:?}"
        );
    }

    #[test]
    fn or_with_forall_clash_backtracks() {
        // ∀R.(A ⊓ ¬A) ⊔ ⊤ — the first disjunct propagates a clash
        // to the R-successor; backtrack and the second succeeds.
        // We construct this manually since check_sat doesn't set
        // up edges.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let r = RoleId::new(0);
        let bad = pool.and([a, not_a]);
        let bad_forall = pool.all(Role::named(r), bad);
        let top = pool.top();
        let or = pool.or([bad_forall, top]);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_edge(x, r, y);
        ctx.add_label(x, or);
        let result = search::search(&mut ctx, 32);
        assert_eq!(result, search::SearchVerdict::Sat);
        // Confirm ⊤ wound up in L(x) — the chosen disjunct — not
        // the bad ∀R.…
        assert!(ctx.graph().node(x).has_label(top));
        assert!(!ctx.graph().node(x).has_label(bad_forall));
    }

    #[test]
    fn exists_creates_successor_with_body() {
        // ∃R.A is satisfiable; saturate generates one R-successor
        // labelled with A.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let some_r_a = pool.some(Role::named(r), a);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, some_r_a);
        let result = saturate(&mut ctx, 64);
        assert_eq!(result, SaturationResult::Stable);
        assert_eq!(ctx.graph().len(), 2);
        let succ = ctx.graph().node(root).edges()[0].1;
        assert!(ctx.graph().node(succ).has_label(a));
        assert_eq!(ctx.graph().node(succ).parent(), Some(root));
    }

    #[test]
    fn exists_reuses_existing_witness() {
        // L(x) = {∃R.A}, x already has an R-successor y with A.
        // The rule should not create a new node.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let some_r_a = pool.some(Role::named(r), a);
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_edge(x, r, y);
        ctx.add_label(y, a);
        ctx.add_label(x, some_r_a);
        let result = saturate(&mut ctx, 64);
        assert_eq!(result, SaturationResult::Stable);
        assert_eq!(ctx.graph().len(), 2);
    }

    #[test]
    fn exists_clash_in_successor_propagates_unsat() {
        // ∃R.(A ⊓ ¬A) — successor clashes; concept is unsat.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let bad = pool.and([a, not_a]);
        let r = RoleId::new(0);
        let some_r_bad = pool.some(Role::named(r), bad);
        assert_eq!(check_sat(&pool, some_r_bad), Some(false));
    }

    #[test]
    fn exists_terminates_on_cyclic_tbox_via_blocking() {
        // A ⊑ ∃R.A — naively loops forever. With subset blocking,
        // the second-level successor is blocked by the root and the
        // search terminates with Some(true).
        let mut pool = ConceptPool::new();
        let a_class = ClassId::new(0);
        let a = pool.atomic(a_class);
        let r = RoleId::new(0);
        let some_r_a = pool.some(Role::named(r), a);
        let tbox = AbsorbedTBox {
            concept_rules: vec![ConceptRule {
                trigger: a_class,
                conclusion: some_r_a,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        assert_eq!(ctx.is_satisfiable(a), Some(true));
        // Should have at most 2 nodes after blocking kicks in:
        // root (labelled A, ∃R.A) and one R-successor (labelled A,
        // ∃R.A) blocked by the root.
        assert!(ctx.graph().len() <= 4);
    }

    #[test]
    fn exists_with_forall_propagation_into_successor() {
        // ∃R.A ⊓ ∀R.B — the existential's witness must also pick
        // up B from the ∀. Successor ends with {A, B}.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let r = RoleId::new(0);
        let some_r_a = pool.some(Role::named(r), a);
        let all_r_b = pool.all(Role::named(r), b);
        let conj = pool.and([some_r_a, all_r_b]);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, conj);
        let result = saturate(&mut ctx, 64);
        assert_eq!(result, SaturationResult::Stable);
        // The R-successor must have both A and B.
        let succ = ctx.graph().node(root).edges()[0].1;
        assert!(ctx.graph().node(succ).has_label(a));
        assert!(ctx.graph().node(succ).has_label(b));
    }

    #[test]
    fn exists_with_forall_clash_unsat() {
        // ∃R.A ⊓ ∀R.¬A — witness gets A then ¬A; clashes.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let not_a = pool.not(a);
        let r = RoleId::new(0);
        let some_r_a = pool.some(Role::named(r), a);
        let all_r_not_a = pool.all(Role::named(r), not_a);
        let conj = pool.and([some_r_a, all_r_not_a]);
        assert_eq!(check_sat(&pool, conj), Some(false));
    }

    #[test]
    fn is_blocked_root_is_never_blocked() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        let x = ctx.new_node();
        ctx.add_label(x, a);
        assert!(!ctx.is_blocked(x));
    }

    #[test]
    fn chain_prefix_from_above_the_parent_prevents_reuse_in_either_direction() {
        let mut pool = ConceptPool::new();
        let [r, t, u] = [0, 1, 2].map(RoleId::new);
        let a = pool.atomic(ClassId::new(0));
        pool.all(Role::Named(u), a);
        for mirrored in [false, true] {
            let mut ctx = TableauContext::new(&pool);
            if mirrored {
                ctx.declare_chain_axiom(Role::Inverse(r), Role::Inverse(t), Role::Inverse(u));
            } else {
                ctx.declare_chain_axiom(Role::Named(t), Role::Named(r), Role::Named(u));
            }
            let root = ctx.new_node();
            let x = ctx.new_successor(root, r);
            let y = ctx.new_successor(x, r);
            assert!(ctx.is_blocked(y));
            ctx.add_edge(root, t, y);
            assert!(!ctx.is_blocked(y));
            // An edge with the wrong orientation cannot cover the prefix.
            ctx.add_edge(x, t, root);
            assert!(!ctx.is_blocked(y));
            ctx.add_edge(root, t, x);
            assert!(ctx.is_blocked(y));
        }

        // The mirror of r ∘ t ⊑ u starts with inverse t, stored as y → w.
        let mut ctx = TableauContext::new(&pool);
        ctx.declare_chain_axiom(Role::Named(r), Role::Named(t), Role::Named(u));
        let root = ctx.new_node();
        let x = ctx.new_successor(root, r);
        let y = ctx.new_successor(x, r);
        let w = ctx.new_node();
        assert!(ctx.is_blocked(y));
        ctx.add_edge(y, t, w);
        assert!(!ctx.is_blocked(y));
        ctx.add_edge(x, t, w);
        assert!(ctx.is_blocked(y));
    }

    #[test]
    fn chain_prefix_compares_only_readers_on_live_sources_in_both_directions() {
        let mut pool = ConceptPool::new();
        let [r, t, u] = [0, 1, 2].map(RoleId::new);
        let a = pool.atomic(ClassId::new(0));
        let all = pool.all(Role::Named(u), a);
        let max = pool.max(1, Role::Inverse(u), a);
        for (inverse, reader) in [(false, all), (true, max)] {
            let mut ctx = TableauContext::new(&pool);
            ctx.declare_chain_axiom(Role::Named(t), Role::Named(r), Role::Named(u));
            let root = ctx.new_node();
            let x = ctx.new_successor(root, r);
            let y = ctx.new_successor(x, r);
            let old = ctx.new_node();
            let new = ctx.new_node();
            if inverse {
                ctx.add_edge(x, r, old);
                ctx.add_edge(y, r, new);
            } else {
                ctx.add_edge(old, t, x);
                ctx.add_edge(new, t, y);
            }
            ctx.add_label(new, a);
            assert!(ctx.is_blocked(y));
            ctx.add_label(new, reader);
            assert!(!ctx.is_blocked(y));
            ctx.add_label(old, reader);
            assert!(ctx.is_blocked(y));
        }
    }

    #[test]
    fn nested_prefix_checks_the_mirrored_parent_edge_only_for_a_reader() {
        let mut pool = ConceptPool::new();
        let [a, b, t, u, v] = [0, 1, 2, 3, 4].map(RoleId::new);
        let c = pool.atomic(ClassId::new(0));
        pool.all(Role::Inverse(u), c);
        for (sup, read) in [(u, true), (v, false)] {
            let mut ctx = TableauContext::new(&pool);
            ctx.declare_chain_axiom(Role::Named(b), Role::Named(b), Role::Inverse(t));
            ctx.declare_chain_axiom(Role::Named(t), Role::Named(a), Role::Named(sup));
            let root = ctx.new_node();
            let x = ctx.new_successor(root, b);
            let y = ctx.new_successor(x, b);
            let source = ctx.new_node();
            // The mirror starts with a⁻ at y's parent x. The blocker x
            // has no matching prefix at its parent root.
            ctx.add_edge(x, a, source);
            assert_eq!(ctx.is_blocked(y), !read);
            ctx.add_edge(root, a, source);
            assert!(ctx.is_blocked(y));
        }
    }

    #[test]
    fn chain_prefixes_follow_nested_readers_but_ignore_unread_fanout() {
        let mut pool = ConceptPool::new();
        let [r, a, t, u, b, v] = [0, 1, 2, 3, 4, 5].map(|i| Role::Named(RoleId::new(i)));
        let c = pool.atomic(ClassId::new(0));
        pool.max(1, u.flip(), c);
        pool.some(v, c);
        let mut ctx = TableauContext::new(&pool);
        ctx.declare_chain_axiom(a, r, t);
        ctx.declare_chain_axiom(t, r, u);
        ctx.declare_chain_axiom(b, r, v);
        let mut expected = vec![a, t, r.flip()];
        expected.sort_unstable();
        assert_eq!(ctx.regime_state().chain_prefixes, expected);
        // Only the mirror of t ∘ r has a derived second leg.
        assert_eq!(ctx.regime_state().parent_prefixes, [r.flip()]);
        assert!(ctx.regime_state().grandparent_prefixes.is_empty());
    }

    #[test]
    fn pair_blocking_fires_on_depth_two_repeat() {
        // root —r→ s1 —r→ s2.  Both s1 and s2 carry {A}.
        // Pair blocking: s2 blocked by s1 iff
        //   parent_role(s2) == parent_role(s1)  (both Named(r))   ✓
        //   L(s2) ⊆ L(s1)                        ✓ ({A} ⊆ {A})
        //   L(parent(s2)=s1) ⊆ L(parent(s1)=root) ✓
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, a);
        let s1 = ctx.new_successor(root, r);
        ctx.add_label(s1, a);
        let s2 = ctx.new_successor(s1, r);
        ctx.add_label(s2, a);
        assert!(ctx.is_blocked(s2));
    }

    #[test]
    fn merge_reparents_a_child_moved_by_an_earlier_merge() {
        // `a —r→ c`; merge `a` into root `b` (c re-parented to b), then `b`
        // into root `d`. `b` never generated a child itself, so only the
        // re-parent in the first merge tells the second that `b` has one;
        // without it the second merge skips its scan and `c` keeps pointing
        // at the merged-away `b`.
        let pool = ConceptPool::new();
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let a = ctx.new_node();
        let c = ctx.new_successor(a, r);
        let b = ctx.new_node();
        let d = ctx.new_node();
        assert!(ctx.merge_into(a, b));
        assert_eq!(ctx.graph.node(c).parent(), Some(b));
        assert!(ctx.merge_into(b, d));
        assert_eq!(ctx.graph.node(c).parent(), Some(d));
        assert_eq!(ctx.graph.blocking[c.index() as usize].parent, Some(d));
    }

    #[test]
    fn merging_childless_roots_leaves_other_parents_alone() {
        // The skip path: two ABox-style roots merge while an unrelated node
        // has a child. Nothing is re-parented.
        let pool = ConceptPool::new();
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let p = ctx.new_node();
        let c = ctx.new_successor(p, r);
        let x = ctx.new_node();
        let y = ctx.new_node();
        assert!(ctx.merge_into(x, y));
        assert_eq!(ctx.graph.node(c).parent(), Some(p));
    }

    #[test]
    fn rollback_keeps_had_child_in_step_with_the_nodes() {
        // Nodes created after a checkpoint are truncated on rollback, and the
        // flag vector must shrink with them so a reused index starts clean.
        // Then redo the re-parent case on the reused indices.
        let pool = ConceptPool::new();
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        let cp = ctx.checkpoint();
        let a = ctx.new_node();
        let _ = ctx.new_successor(a, r);
        let b = ctx.new_node();
        assert!(ctx.merge_into(a, b));
        ctx.rollback_to(cp);
        assert_eq!(ctx.graph.had_child.len(), ctx.graph.len());
        let a = ctx.new_node();
        let c = ctx.new_successor(a, r);
        let b = ctx.new_node();
        assert!(ctx.merge_into(a, b));
        assert!(ctx.merge_into(b, root));
        assert_eq!(ctx.graph.node(c).parent(), Some(root));
        assert_eq!(ctx.graph.had_child.len(), ctx.graph.len());
    }

    /// #460: a node bound to a nominal waits for its merge only while that merge
    /// can happen. The canonical node itself never waits, and a node marked
    /// distinct from the canonical node never waits (its merge is refused, so
    /// waiting would withhold its successors for good).
    #[test]
    fn awaits_nominal_merge_only_while_the_merge_can_come() {
        let mut pool = ConceptPool::new();
        let a = IndividualId::new(0);
        let nom_a = pool.nominal(a);
        let mut ctx = TableauContext::new(&pool);
        let canonical = ctx.new_node();
        ctx.add_label(canonical, nom_a);
        ctx.assign_nominal(a, canonical);
        let fresh = ctx.new_node();
        assert!(
            !ctx.awaits_nominal_merge(fresh),
            "no nominal label: no wait"
        );
        ctx.add_label(fresh, nom_a);
        assert!(
            ctx.awaits_nominal_merge(fresh),
            "bound to `a`, canonical elsewhere"
        );
        assert!(
            !ctx.awaits_nominal_merge(canonical),
            "the canonical node never waits"
        );
        ctx.mark_distinct(fresh, canonical);
        assert!(
            !ctx.awaits_nominal_merge(fresh),
            "a refused merge never comes: the node must not wait for it"
        );
    }

    /// #460: `apply_exists` and `apply_min` build nothing at a node waiting for its
    /// nominal merge, and register it for incremental saturation's revisit (as the
    /// #362 deferral does); after the merge the canonical node generates.
    #[test]
    fn generating_rules_wait_for_the_nominal_merge() {
        let mut pool = ConceptPool::new();
        let a = IndividualId::new(0);
        let nom_a = pool.nominal(a);
        let c = pool.atomic(ClassId::new(0));
        let r = Role::Named(RoleId::new(0));
        let some = pool.some(r, c);
        let min2 = pool.min(2, r, c);
        let mut ctx = TableauContext::new(&pool);
        assert!(
            ctx.incremental_saturate_enabled(),
            "default: incremental saturation"
        );
        let canonical = ctx.new_node();
        ctx.add_label(canonical, nom_a);
        ctx.assign_nominal(a, canonical);
        let fresh = ctx.new_node();
        ctx.add_label(fresh, nom_a);
        ctx.add_label(fresh, some);
        ctx.add_label(fresh, min2);
        let len = ctx.graph().len();
        assert_eq!(
            crate::rules::apply_exists(&mut ctx, fresh),
            RuleOutcome::NoChange
        );
        assert_eq!(
            crate::rules::apply_min(&mut ctx, fresh),
            RuleOutcome::NoChange
        );
        assert_eq!(ctx.graph().len(), len, "no successor before the merge");
        assert_eq!(
            ctx.deferred_seen.get(fresh.index() as usize).copied(),
            Some(true),
            "the waiting node is registered for the incremental revisit"
        );
        assert_eq!(
            crate::rules::apply_nominal_assignment(&mut ctx, fresh),
            RuleOutcome::Applied
        );
        assert_eq!(
            ctx.resolve(fresh),
            canonical,
            "merged into the canonical node"
        );
        assert_eq!(
            crate::rules::apply_exists(&mut ctx, canonical),
            RuleOutcome::Applied,
            "the moved `∃` generates on the canonical node"
        );
    }

    /// #473: a node waits to generate while an open disjunction on it has a nominal
    /// disjunct, and only then: not once a disjunct is on the node, not for a
    /// nominal-free `Or`, and not with the flag off. While it waits, `apply_exists`
    /// builds nothing and registers the node for the incremental revisit.
    #[test]
    fn generation_waits_while_a_nominal_disjunction_is_open() {
        let mut pool = ConceptPool::new();
        let nom_a = pool.nominal(IndividualId::new(0));
        let nom_b = pool.nominal(IndividualId::new(1));
        let c = pool.atomic(ClassId::new(0));
        let d = pool.atomic(ClassId::new(1));
        let r = Role::Named(RoleId::new(0));
        let some = pool.some(r, c);
        let or_ab = pool.or([nom_a, nom_b]);
        let or_ad = pool.or([nom_a, d]);
        let or_cd = pool.or([c, d]);
        let mut ctx = TableauContext::new(&pool);
        assert!(
            ctx.incremental_saturate_enabled(),
            "default: incremental saturation"
        );
        let plain = ctx.new_node();
        ctx.add_label(plain, or_cd);
        assert!(
            !ctx.awaits_nominal_disjunction(plain),
            "a nominal-free `Or` never waits"
        );
        let mixed = ctx.new_node();
        ctx.add_label(mixed, or_ad);
        assert!(
            ctx.awaits_nominal_disjunction(mixed),
            "one nominal disjunct is enough"
        );
        ctx.add_label(mixed, d);
        assert!(
            !ctx.awaits_nominal_disjunction(mixed),
            "closed by a non-nominal disjunct"
        );
        let fresh = ctx.new_node();
        ctx.add_label(fresh, or_ab);
        ctx.add_label(fresh, some);
        assert!(
            ctx.awaits_nominal_disjunction(fresh),
            "`{{a}} ⊔ {{b}}` open"
        );
        let len = ctx.graph().len();
        assert_eq!(
            crate::rules::apply_exists(&mut ctx, fresh),
            RuleOutcome::NoChange
        );
        assert_eq!(
            ctx.graph().len(),
            len,
            "no successor while the `Or` is open"
        );
        assert_eq!(
            ctx.deferred_seen.get(fresh.index() as usize).copied(),
            Some(true),
            "the waiting node is registered for the incremental revisit"
        );
        ctx.set_nominal_disjunction_wait(false);
        assert!(!ctx.awaits_nominal_disjunction(fresh), "flag off: no wait");
        ctx.set_nominal_disjunction_wait(true);
        ctx.add_label(fresh, nom_a);
        assert!(
            !ctx.awaits_nominal_disjunction(fresh),
            "closed once the search picks `{{a}}`"
        );
        assert_eq!(
            crate::rules::apply_exists(&mut ctx, fresh),
            RuleOutcome::Applied,
            "the `∃` generates once the `Or` is closed (no canonical node for `a` yet)"
        );
    }

    /// #485: `apply_forall` reads `≤0 R.C` as `∀R.¬C`. The conclusion carries
    /// exactly the label's deps and the edge's (the primary guard against a deps
    /// sabotage: the integration canaries see it only through node order). It
    /// works through an inverse edge too. Nothing is added with the flag off,
    /// without a registered complement, or for a data range.
    #[test]
    fn max_zero_reads_as_forall_with_the_forall_deps() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let dkey = pool.atomic(ClassId::new(1));
        let not_dkey = pool.not(dkey);
        let r = RoleId::new(0);
        let at_most_zero = pool.max(0, Role::Named(r), c);
        let at_most_zero_inv = pool.max(0, Role::Inverse(r), c);
        let at_most_zero_data = pool.max(0, Role::Named(r), dkey);

        // Forward edge: `n —r→ m`, `≤0 r.C` at `n` under decision `d`, edge under `e`.
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c).set_complement(dkey, not_dkey);
        let d = ctx.push_branch();
        let e = ctx.push_branch();
        let _unrelated = ctx.push_branch();
        let n = ctx.new_node();
        let m = ctx.new_node();
        ctx.add_edge_with_deps(n, r, m, &[e]);
        ctx.add_label_with_deps(n, at_most_zero, &[d]);
        ctx.set_max_zero_forall(false);
        assert_eq!(
            crate::rules::apply_forall(&mut ctx, n),
            RuleOutcome::NoChange
        );
        assert!(
            !ctx.graph().node(m).has_label(not_c),
            "flag off: no conclusion"
        );
        ctx.set_max_zero_forall(true);
        assert_eq!(
            crate::rules::apply_forall(&mut ctx, n),
            RuleOutcome::Applied
        );
        assert_eq!(
            ctx.label_deps_of(m, not_c).map(DepSet::as_slice),
            Some(&[d, e][..]),
            "the `≤0` label's deps and the edge's, nothing else"
        );

        // Inverse edge: `m —r→ n`, `≤0 r⁻.C` at `n`.
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let d = ctx.push_branch();
        let e = ctx.push_branch();
        let n = ctx.new_node();
        let m = ctx.new_node();
        ctx.add_edge_with_deps(m, r, n, &[e]);
        ctx.add_label_with_deps(n, at_most_zero_inv, &[d]);
        assert_eq!(
            crate::rules::apply_forall(&mut ctx, n),
            RuleOutcome::Applied
        );
        assert_eq!(
            ctx.label_deps_of(m, not_c).map(DepSet::as_slice),
            Some(&[d, e][..]),
            "through the inverse edge, with its deps"
        );

        // No registered complement: unchanged (the choose rule skips it too).
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        let m = ctx.new_node();
        ctx.add_edge(n, r, m);
        ctx.add_label(n, at_most_zero);
        assert_eq!(
            crate::rules::apply_forall(&mut ctx, n),
            RuleOutcome::NoChange
        );

        // A data range (`dkey_range_of` is `Some`): unchanged, as in `apply_max`.
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(dkey, not_dkey);
        ctx.set_dkey_ranges(HashMap::from([(
            ClassId::new(1),
            owl_dl_datatypes::CardRange::Int(owl_dl_datatypes::IntInterval {
                min: None,
                max: None,
            }),
        )]));
        let n = ctx.new_node();
        let m = ctx.new_node();
        ctx.add_edge(n, r, m);
        ctx.add_label(n, at_most_zero_data);
        assert_eq!(
            crate::rules::apply_forall(&mut ctx, n),
            RuleOutcome::NoChange
        );
        assert!(!ctx.graph().node(m).has_label(not_dkey));
    }

    /// #896: a value of a data range that is demanded by count fires what reads its edge from
    /// the value, for the demanded range only, and for no count of zero.
    #[test]
    fn a_counted_data_value_fires_rules_on_its_range_only() {
        let mut pool = ConceptPool::new();
        let d = Role::named(RoleId::new(0));
        let (range, other) = (ClassId::new(1), ClassId::new(2));
        let key = pool.atomic(range);
        let not_key = pool.not(key);
        let bot = pool.bot();
        let t = pool.atomic(ClassId::new(3));
        let one = pool.min(1, d, key);
        let zero = pool.min(0, d, key);
        let none = pool.all(d, not_key);
        let nothing = pool.all(d, bot);
        let any = owl_dl_datatypes::CardRange::Int(owl_dl_datatypes::IntInterval {
            min: None,
            max: None,
        });
        for (guard, demand, fires) in [
            (None, one, true),
            (Some(range), one, true),
            (Some(other), one, false),
            (None, zero, false),
        ] {
            let tbox = AbsorbedTBox {
                role_rules: vec![RoleRule {
                    role: d.flip(),
                    guard,
                    target_label: t,
                }],
                ..AbsorbedTBox::default()
            };
            let mut ctx = TableauContext::with_tbox(&pool, &tbox);
            ctx.set_dkey_ranges(HashMap::from([(range, any.clone())]));
            let n = ctx.new_node();
            ctx.add_label(n, demand);
            let _ = crate::rules::apply_data_min_role_rules(&mut ctx, n);
            assert_eq!(ctx.graph().node(n).has_label(t), fires, "{guard:?}");
        }
        for (demand, filter, clash) in [
            (one, none, true),
            (one, nothing, true),
            (zero, none, false),
            (zero, nothing, false),
        ] {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_dkey_ranges(HashMap::from([(range, any.clone())]));
            let n = ctx.new_node();
            ctx.add_label(n, demand);
            ctx.add_label(n, filter);
            assert_eq!(ctx.data_min_filter_clash(n).is_some(), clash);
        }
        // `⊤ ⊑ ∀d.¬K` as a role rule.
        let tbox = AbsorbedTBox {
            role_rules: vec![RoleRule {
                role: d,
                guard: None,
                target_label: not_key,
            }],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        ctx.set_dkey_ranges(HashMap::from([(range, any)]));
        let n = ctx.new_node();
        ctx.add_label(n, one);
        assert!(ctx.data_min_filter_clash(n).is_some());
    }

    /// #498 (A2): a merge reads the `Nominal` label's deps where the label is when
    /// it merges. `fresh` names `m` (decision d0) and `a` (decision d1); the first
    /// merge moves `{a}` onto `m`'s node and adds d0 to it, so the second merge, of
    /// `m`'s node into `a`'s, depends on d0 and d1. A snapshot taken before the
    /// loop gave it {d1} alone: a clash between `m`'s and `a`'s labels then
    /// back-jumped past d0 (the false `unsat` of #498's `q5`).
    #[test]
    fn nominal_merge_reads_label_deps_after_an_earlier_merge() {
        let mut pool = ConceptPool::new();
        let (m, a) = (IndividualId::new(0), IndividualId::new(1));
        // `{m}` is interned first, so the rule visits it before `{a}`.
        let nom_m = pool.nominal(m);
        let nom_a = pool.nominal(a);
        let marker = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
        let m_node = ctx.new_node();
        ctx.add_label(m_node, nom_m);
        ctx.add_label(m_node, marker);
        ctx.assign_nominal(m, m_node);
        let a_node = ctx.new_node();
        ctx.add_label(a_node, nom_a);
        ctx.assign_nominal(a, a_node);
        let fresh = ctx.new_node();
        let d0 = ctx.push_branch();
        ctx.add_label_with_deps(fresh, nom_m, &[d0]);
        let d1 = ctx.push_branch();
        ctx.add_label_with_deps(fresh, nom_a, &[d1]);
        assert_eq!(
            crate::rules::apply_nominal_assignment(&mut ctx, fresh),
            RuleOutcome::Applied
        );
        assert_eq!(ctx.resolve(fresh), a_node);
        assert_eq!(ctx.resolve(m_node), a_node, "`m`'s node merged into `a`'s");
        assert_eq!(
            ctx.label_deps_of(a_node, marker).map(DepSet::as_slice),
            Some(&[d0, d1][..]),
            "the second merge rests on both decisions"
        );
    }

    /// #498 (A1): a refused merge leaves the node where it is. `fresh` names `m`
    /// (d0) and `a` (d1) but is distinct from `m`'s node, so `{m}` is refused (a
    /// `⊥`); `{a}` then merges `fresh` into `a`'s node. Moving the loop to `m`'s
    /// node instead merged `m` into `a` under {d1} alone (#498's `c5e`).
    #[test]
    fn refused_nominal_merge_leaves_the_node_in_place() {
        let mut pool = ConceptPool::new();
        let (m, a) = (IndividualId::new(0), IndividualId::new(1));
        let nom_m = pool.nominal(m);
        let nom_a = pool.nominal(a);
        let bot = pool.bot();
        // The node stays put with exact deps on (the default since #490) and off.
        // The `⊥`'s deps differ: {d0} (its own causes, #490) or every active
        // decision.
        for exact in [true, false] {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_merge_exact_deps(exact);
            assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
            let m_node = ctx.new_node();
            ctx.add_label(m_node, nom_m);
            ctx.assign_nominal(m, m_node);
            let a_node = ctx.new_node();
            ctx.add_label(a_node, nom_a);
            ctx.assign_nominal(a, a_node);
            let fresh = ctx.new_node();
            let d0 = ctx.push_branch();
            ctx.add_label_with_deps(fresh, nom_m, &[d0]);
            let d1 = ctx.push_branch();
            ctx.add_label_with_deps(fresh, nom_a, &[d1]);
            // A told mark (as `DifferentIndividuals` makes): no deps.
            ctx.mark_distinct_with_deps(fresh, m_node, &[]);
            crate::rules::apply_nominal_assignment(&mut ctx, fresh);
            let want: &[u32] = if exact { &[d0] } else { &[d0, d1] };
            assert_eq!(
                ctx.label_deps_of(m_node, bot).map(DepSet::as_slice),
                Some(want),
                "exact deps {exact}: the refused merge is a `⊥`"
            );
            assert_eq!(ctx.resolve(m_node), m_node, "`m` is not merged into `a`");
            assert_eq!(
                ctx.graph().nominal_node(m).map(|n| ctx.resolve(n)),
                Some(m_node),
                "`m` keeps its own node"
            );
            assert_eq!(ctx.resolve(fresh), a_node, "`fresh` merges into `a`'s node");
        }
    }

    /// #498: the rule reads the live representative's labels. `apply_max` earlier in
    /// the same saturation visit can merge the node away (a self-loop witness, with
    /// keep-older), so its `{x}` (d0) is now on the older node with the merge's d1
    /// too. Reading the dead node gave the nominal merge {d0} alone.
    #[test]
    fn nominal_assignment_on_a_merged_away_node_reads_the_representative() {
        let mut pool = ConceptPool::new();
        let x = IndividualId::new(0);
        let nom_x = pool.nominal(x);
        let marker = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
        let x_node = ctx.new_node();
        ctx.add_label(x_node, nom_x);
        ctx.assign_nominal(x, x_node);
        let older = ctx.new_node();
        ctx.add_label(older, marker);
        let node = ctx.new_node();
        let d0 = ctx.push_branch();
        ctx.add_label_with_deps(node, nom_x, &[d0]);
        let d1 = ctx.push_branch();
        assert!(ctx.merge_into_with_deps(node, older, &[d1]));
        crate::rules::apply_nominal_assignment(&mut ctx, node);
        assert_eq!(
            ctx.resolve(older),
            x_node,
            "the representative merges into `x`'s node"
        );
        assert_eq!(
            ctx.label_deps_of(x_node, marker).map(DepSet::as_slice),
            Some(&[d0, d1][..]),
            "the merge rests on the label's decision and on the earlier merge's"
        );
    }

    /// #490: with exact deps, a refused nominal merge's `⊥` rests on exactly its
    /// causes: the node's `{m}` (d0) and the distinctness mark (d1), not the
    /// unrelated decision d2. Every active decision made each such clash depend on
    /// the whole stack and stopped back-jumping on wine. Without exact deps the
    /// marks carry none, so the `⊥` keeps every active decision.
    #[test]
    fn refused_nominal_merge_rests_on_its_causes() {
        let mut pool = ConceptPool::new();
        let m = IndividualId::new(0);
        let nom_m = pool.nominal(m);
        let bot = pool.bot();
        for exact in [true, false] {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_merge_exact_deps(exact);
            assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
            let m_node = ctx.new_node();
            ctx.add_label(m_node, nom_m);
            ctx.assign_nominal(m, m_node);
            let fresh = ctx.new_node();
            let d0 = ctx.push_branch();
            ctx.add_label_with_deps(fresh, nom_m, &[d0]);
            let d1 = ctx.push_branch();
            ctx.mark_distinct_with_deps(fresh, m_node, &[d1]);
            let d2 = ctx.push_branch();
            crate::rules::apply_nominal_assignment(&mut ctx, fresh);
            let want: &[u32] = if exact { &[d0, d1] } else { &[d0, d1, d2] };
            assert_eq!(
                ctx.label_deps_of(m_node, bot).map(DepSet::as_slice),
                Some(want),
                "exact deps {exact}: the refused merge's `⊥`"
            );
        }
    }

    /// #498: when the individual's node does not carry its `Nominal` label, the
    /// merge's cause is not on the graph, so it rests on every active decision,
    /// not on none.
    #[test]
    fn nominal_merge_without_the_label_takes_every_active_decision() {
        let mut pool = ConceptPool::new();
        let x = IndividualId::new(0);
        let nom_x = pool.nominal(x);
        let marker = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
        let x_node = ctx.new_node();
        ctx.assign_nominal(x, x_node);
        let fresh = ctx.new_node();
        ctx.add_label(fresh, marker);
        let d0 = ctx.push_branch();
        let d1 = ctx.push_branch();
        ctx.add_label_with_deps(fresh, nom_x, &[d1]);
        crate::rules::apply_nominal_assignment(&mut ctx, fresh);
        assert_eq!(ctx.resolve(fresh), x_node);
        assert_eq!(
            ctx.label_deps_of(x_node, marker).map(DepSet::as_slice),
            Some(&[d0, d1][..]),
            "no label on `x`'s node: every active decision"
        );
    }

    /// #474: a node that merges into a nominal's canonical node has its blockable
    /// subtree pruned first, so the successor it built before the nominal arrived
    /// is not moved onto the nominal. With the flag off the old merge moves it. A
    /// pair marked distinct is never pruned (its merge is refused).
    #[test]
    fn nominal_merge_prunes_the_merging_nodes_subtree() {
        let mut pool = ConceptPool::new();
        let ind = IndividualId::new(0);
        let nom_a = pool.nominal(ind);
        let c = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        for prune in [true, false] {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_nominal_merge_prune(prune);
            let canonical = ctx.new_node();
            ctx.add_label(canonical, nom_a);
            ctx.assign_nominal(ind, canonical);
            let fresh = ctx.new_node();
            let child = ctx.new_successor(fresh, r);
            ctx.add_label(child, c);
            ctx.add_label(fresh, nom_a);
            assert_eq!(
                crate::rules::apply_nominal_assignment(&mut ctx, fresh),
                RuleOutcome::Applied
            );
            assert_eq!(
                ctx.resolve(fresh),
                canonical,
                "merged into the canonical node"
            );
            if prune {
                assert!(
                    ctx.graph().node(child).is_redirected(),
                    "the successor built before the nominal arrived is pruned"
                );
                assert!(
                    ctx.graph().node(canonical).edges.is_empty(),
                    "nothing is moved onto the nominal"
                );
            } else {
                assert!(
                    !ctx.graph().node(child).is_redirected(),
                    "flag off: the successor is moved, not pruned"
                );
                assert_eq!(ctx.graph().node(child).parent(), Some(canonical));
            }
        }
        // A distinct pair: the merge is refused (a `⊥` clash), and nothing is pruned.
        let mut pool = ConceptPool::new();
        let nom_a = pool.nominal(ind);
        let _bot = pool.bot();
        let c = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        let canonical = ctx.new_node();
        ctx.add_label(canonical, nom_a);
        ctx.assign_nominal(ind, canonical);
        let fresh = ctx.new_node();
        let child = ctx.new_successor(fresh, r);
        ctx.add_label(child, c);
        ctx.add_label(fresh, nom_a);
        ctx.mark_distinct(fresh, canonical);
        crate::rules::apply_nominal_assignment(&mut ctx, fresh);
        assert!(
            !ctx.graph().node(child).is_redirected(),
            "a refused merge prunes nothing"
        );
    }

    #[test]
    fn merge_into_does_not_create_parent_pointer_cycle() {
        // root —r→ s1 —r→ s2 —r→ s3. Merge s1 into s3: step 5 re-parents
        // s1's child s2 to s3 — but s3's ancestor chain already reaches
        // s2 (s3.parent = s2), so pointing s2.parent = s3 would close a
        // cycle s2 ⇄ s3. Pre-fix this happened and `is_blocked` looped
        // and tripped the `parent-pointer cycle` debug_assert (the SIO
        // closure-diff panic). The fix breaks the back-edge instead, so
        // the ancestor walk must terminate without panicking.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, a);
        let s1 = ctx.new_successor(root, r);
        ctx.add_label(s1, a);
        let s2 = ctx.new_successor(s1, r);
        ctx.add_label(s2, a);
        let s3 = ctx.new_successor(s2, r);
        ctx.add_label(s3, a);
        ctx.merge_into(s1, s3);
        // The fix breaks the back-edge: re-parenting s2 → s3 would cycle
        // (s3.parent = s2 already), so s2 becomes a root instead. Pre-fix
        // s2.parent was set to s3, producing the s2 ⇄ s3 cycle that made
        // `is_blocked` loop into the `parent-pointer cycle` debug_assert
        // (the SIO closure-diff panic). This assert fails without the fix.
        assert_eq!(
            ctx.graph.node(s2).parent(),
            None,
            "cycle-forming re-parent must break the back-edge (s2 → root)"
        );
        // And the ancestor walk terminates (no panic) for every node.
        let _ = ctx.is_blocked(s3);
        let _ = ctx.is_blocked(s2);
        let _ = ctx.is_blocked(root);
    }

    #[test]
    fn pair_blocking_skips_when_parent_role_differs() {
        // root —r→ s1 —s→ s2.  Label sets match, but the creating
        // role at s2 (Named(s)) ≠ creating role at s1 (Named(r)),
        // so pair blocking refuses.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let r = RoleId::new(0);
        let s_role = RoleId::new(1);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, a);
        let s1 = ctx.new_successor(root, r);
        ctx.add_label(s1, a);
        let s2 = ctx.new_successor(s1, s_role);
        ctx.add_label(s2, a);
        assert!(!ctx.is_blocked(s2));
    }

    #[test]
    fn pair_blocking_requires_parent_subset_too() {
        // root has {A,B}, s1 has {A}, s2 has {A}, both via r.
        // L(s2) ⊆ L(s1)  ✓  but L(parent(s2)=s1)={A} ⊆ L(root)={A,B} ✓
        // so this IS blocked. Now if root only carries {A} (no B):
        //   L(s2)={A,X} ⊄ L(s1)={A} when we add X to s2 — not blocked.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let x = pool.atomic(ClassId::new(2));
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        let root = ctx.new_node();
        ctx.add_label(root, a);
        let s1 = ctx.new_successor(root, r);
        ctx.add_label(s1, a);
        let s2 = ctx.new_successor(s1, r);
        ctx.add_label(s2, a);
        assert!(ctx.is_blocked(s2));
        ctx.add_label(s2, x);
        assert!(!ctx.is_blocked(s2));
    }

    #[test]
    fn residual_gci_applies_to_every_node() {
        // Residual ⊤ ⊑ B: every node ends up with B.
        let mut pool = ConceptPool::new();
        let b = pool.atomic(ClassId::new(0));
        let tbox = AbsorbedTBox {
            residual_gcis: vec![b],
            ..AbsorbedTBox::default()
        };
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        let y = ctx.new_node();
        let result = saturate(&mut ctx, 16);
        assert_eq!(result, SaturationResult::Stable);
        assert!(ctx.graph().node(x).has_label(b));
        assert!(ctx.graph().node(y).has_label(b));
    }

    /// #915: a data value is no `owl:Thing`: it gets neither a plain nor a deferred residual
    /// GCI, unless that is about data ranges. An individual gets them all.
    #[test]
    fn a_residual_gci_spares_a_value() {
        let mut vocabulary = owl_dl_core::Vocabulary::new();
        let d = vocabulary.intern_role("d");
        let r = vocabulary.intern_role("r");
        let key = vocabulary.intern_class(&format!("{}k", owl_dl_core::DKEY_IRI_PREFIX));
        let mut pool = ConceptPool::new();
        let key = pool.atomic(key);
        let [b, c, e] = [7, 8, 9].map(|i| pool.atomic(ClassId::new(i)));
        let either = pool.or([b, c]);
        let ranges = pool.or([key, e]);
        let mut tbox = AbsorbedTBox {
            residual_gcis: vec![e, either, ranges],
            values: std::sync::Arc::new(owl_dl_core::ValueSort::new(&vocabulary, ["d"], |_| false)),
            ..AbsorbedTBox::default()
        };
        tbox.finalize();
        // `e` satisfies `ranges` at an individual, so look for that at the value only.
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let x = ctx.new_node();
        let value = ctx.new_successor(x, d);
        let y = ctx.new_successor(x, r);
        assert!(ctx.is_value_node(value) && !ctx.is_value_node(x) && !ctx.is_value_node(y));
        assert_eq!(saturate(&mut ctx, 16), SaturationResult::Stable);
        for (node, individual) in [(x, true), (value, false), (y, true)] {
            assert_eq!(ctx.graph().node(node).has_label(e), individual);
            assert_eq!(ctx.graph().node(node).has_label(either), individual);
        }
        assert!(ctx.graph().node(value).has_label(ranges));
    }

    /// #490 lever B1: the data-demand pre-filter of `concrete_domain_clash` gives
    /// the full check's answer on every shape: a clash needs an `∃` / `≥` with a
    /// data-range filler. `K1` is the integer 1, `K2` the integer 2.
    #[test]
    fn data_demand_prefilter_matches_the_full_check() {
        let mut pool = ConceptPool::new();
        let p = Role::Named(RoleId::new(1));
        let r = Role::Named(RoleId::new(0));
        let (k1, k2, c, ks) = (
            pool.atomic(ClassId::new(1)),
            pool.atomic(ClassId::new(2)),
            pool.atomic(ClassId::new(3)),
            pool.atomic(ClassId::new(4)),
        );
        // an object `∃` interned before the data concepts, and one after (`some_r_c`)
        let some_q_c = pool.some(Role::Named(RoleId::new(2)), c);
        let some_k1 = pool.some(p, k1);
        let all_k2 = pool.all(p, k2);
        let all_k1 = pool.all(p, k1);
        let at_least_two_k1 = pool.min(2, p, k1);
        let at_least_one_k1 = pool.min(1, p, k1);
        let at_most_zero_k1 = pool.max(0, p, k1);
        let some_r_c = pool.some(r, c);
        // a string-valued data range: {"a"} (not an integer interval)
        let at_least_two_ks = pool.min(2, p, ks);
        let one = |v: i64| {
            owl_dl_datatypes::CardRange::Int(owl_dl_datatypes::IntInterval {
                min: Some(v),
                max: Some(v),
            })
        };
        let mut ctx = TableauContext::new(&pool);
        ctx.set_dkey_ranges(HashMap::from([
            (ClassId::new(1), one(1)),
            (ClassId::new(2), one(2)),
            (
                ClassId::new(4),
                owl_dl_datatypes::CardRange::Str(owl_dl_datatypes::StrRange::Set(
                    std::collections::BTreeSet::from(["a".to_string()]),
                )),
            ),
        ]));
        let node = |ctx: &mut TableauContext<'_, '_, '_>, labels: &[ConceptId]| {
            let n = ctx.new_node();
            for &l in labels {
                ctx.add_label(n, l);
            }
            n
        };
        // (label set, a clash expected)
        let cases: [(&[ConceptId], bool); 12] = [
            (&[some_k1, all_k2], true),         // ∃ demand outside the ∀ filter
            (&[at_least_one_k1, all_k2], true), // a ≥1 demand outside the filter
            // wine's shape: object `∃` labels beside a clashing data demand, in
            // both interning orders and both insertion orders
            (&[some_q_c, some_k1, all_k2], true),
            (&[some_r_c, some_k1, all_k2], true),
            (&[some_k1, some_r_c, all_k2], true),
            (&[at_least_two_k1], true), // a ≥-only demand: 2 values in {1}
            (&[some_k1, at_most_zero_k1], true), // a demand under a ≤0 limit
            (&[at_least_two_ks], true), // 2 strings in {"a"}: not an integer range
            (&[some_k1, all_k1], false), // a satisfiable demand
            (&[all_k2, at_most_zero_k1], false), // data ∀ / ≤ with no demand
            (&[some_r_c, all_k2], false), // an object ∃ only
            (&[], false),               // no constraint at all
        ];
        for (labels, clash) in cases {
            let n = node(&mut ctx, labels);
            let full = ctx.concrete_domain_clash_collect(n);
            assert_eq!(full.is_some(), clash, "the full check on {labels:?}");
            assert_eq!(
                ctx.concrete_domain_clash(n),
                full,
                "the pre-filter on {labels:?}"
            );
            assert_eq!(
                ctx.has_data_demand(n),
                labels.iter().any(|&l| [
                    some_k1,
                    at_least_one_k1,
                    at_least_two_k1,
                    at_least_two_ks
                ]
                .contains(&l))
            );
        }
    }

    /// #490 lever B2: `nominal_max_overfull`'s fast form equals its reference.
    /// `w` is the nominal `{a}` with `≤1 r.C`; its `r`-neighbours vary per case.
    #[test]
    fn nominal_max_overfull_fast_matches_the_reference() {
        let mut pool = ConceptPool::new();
        let (r, s) = (RoleId::new(0), RoleId::new(1));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let at_most_one = pool.max(1, Role::Named(r), c);
        let nom_a = pool.nominal(IndividualId::new(0));
        // (v's edge role from w, v has ¬C, other r-neighbours of w, a duplicate edge to v)
        let cases: [(RoleId, bool, usize, bool, Option<bool>); 6] = [
            (r, false, 1, false, Some(true)),  // v and one other: 2 > 1
            (r, false, 0, false, Some(false)), // v alone: not over-full
            (r, false, 0, true, Some(false)),  // v twice is still one candidate
            (r, true, 2, false, None),         // v has ¬C: not counted
            (s, false, 2, false, None),        // v hangs off another role
            (r, false, 3, false, Some(true)),  // the early exit at n + 1
        ];
        for (v_role, v_not_c, others, dup, want) in cases {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_complement(c, not_c);
            let w = ctx.new_node();
            ctx.add_label(w, nom_a);
            ctx.add_label(w, at_most_one);
            let v = ctx.new_node();
            ctx.add_edge(w, v_role, v);
            if dup {
                ctx.add_edge(w, v_role, v);
            }
            if v_not_c {
                ctx.add_label(v, not_c);
            }
            for _ in 0..others {
                let x = ctx.new_node();
                ctx.add_edge(w, r, x);
            }
            assert_eq!(ctx.nominal_max_overfull_reference(v), want, "the reference");
            assert_eq!(ctx.nominal_max_overfull_fast(v), want, "the fast form");
        }
    }

    /// #490 lever B2, the general shapes: two `≤` labels on one nominal (a skipped
    /// or not-over-full label before an over-full one, in both label orders), two
    /// nominal neighbours, an inverse-role `≤`, `≤0`, and `v` as the nominal itself.
    /// Each case gives the fast form, the reference and the expected answer.
    #[test]
    fn nominal_max_overfull_fast_matches_the_reference_on_general_shapes() {
        let mut pool = ConceptPool::new();
        let (r, s) = (RoleId::new(0), RoleId::new(1));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let le = |pool: &mut ConceptPool, n: u32, role: Role| pool.max(n, role, c);
        let (le1_r, le1_s, le2_r, le2_s) = (
            le(&mut pool, 1, Role::Named(r)),
            le(&mut pool, 1, Role::Named(s)),
            le(&mut pool, 2, Role::Named(r)),
            le(&mut pool, 2, Role::Named(s)),
        );
        let le1_r_inv = le(&mut pool, 1, Role::Inverse(r));
        let le0_r = le(&mut pool, 0, Role::Named(r));
        let le5_r = le(&mut pool, 5, Role::Named(r));
        let nom = |pool: &mut ConceptPool, i: u32| pool.nominal(IndividualId::new(i));
        let (nom_a, nom_b) = (nom(&mut pool, 0), nom(&mut pool, 1));
        type Build = fn(&mut TableauContext<'_, '_, '_>, [ConceptId; 9]) -> NodeId;
        // [le1_r, le1_s, le2_r, le2_s, le1_r_inv, le0_r, le5_r, nom_a, nom_b]
        let cases: [(&str, Build, Option<bool>); 9] = [
            // a label that does not reach v (role s), then an over-full one (role r);
            // and the same with the roles swapped, so either label comes first
            (
                "skipped, then over-full (r)",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[0], k[1]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), v);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), x);
                    v
                },
                Some(true),
            ),
            (
                "skipped, then over-full (s)",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[0], k[1]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(1), v);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(1), x);
                    v
                },
                Some(true),
            ),
            // v counted by a not-over-full label and by an over-full one, both orders
            (
                "not over-full (≤2 r), over-full (≤1 s)",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[2], k[1]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), v);
                    ctx.add_edge(w, RoleId::new(1), v);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(1), x);
                    v
                },
                Some(true),
            ),
            (
                "over-full (≤1 r), not over-full (≤2 s)",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[0], k[3]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), v);
                    ctx.add_edge(w, RoleId::new(1), v);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), x);
                    v
                },
                Some(true),
            ),
            // two nominal neighbours: one not over-full (≤5 r), one over-full (≤1 r)
            (
                "two nominals",
                |ctx, k| {
                    let v = ctx.new_node();
                    let w1 = ctx.new_node();
                    for l in [k[7], k[6]] {
                        ctx.add_label(w1, l);
                    }
                    ctx.add_edge(w1, RoleId::new(0), v);
                    let w2 = ctx.new_node();
                    for l in [k[8], k[0]] {
                        ctx.add_label(w2, l);
                    }
                    ctx.add_edge(w2, RoleId::new(0), v);
                    let x = ctx.new_node();
                    ctx.add_edge(w2, RoleId::new(0), x);
                    v
                },
                Some(true),
            ),
            // `≤1 r⁻.C` on w counts the nodes with an r-edge INTO w
            (
                "inverse role, over-full",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[4]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(v, RoleId::new(0), w);
                    let x = ctx.new_node();
                    ctx.add_edge(x, RoleId::new(0), w);
                    v
                },
                Some(true),
            ),
            (
                "inverse role, an outgoing r-edge does not count",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[4]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(v, RoleId::new(0), w);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), x);
                    v
                },
                Some(false),
            ),
            (
                "≤0: v alone is over-full",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[5]] {
                        ctx.add_label(w, l);
                    }
                    let v = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), v);
                    v
                },
                Some(true),
            ),
            // v is the nominal itself, with an r-self-loop and one other r-neighbour
            (
                "v == w, a self-loop",
                |ctx, k| {
                    let w = ctx.new_node();
                    for l in [k[7], k[0]] {
                        ctx.add_label(w, l);
                    }
                    ctx.add_edge(w, RoleId::new(0), w);
                    let x = ctx.new_node();
                    ctx.add_edge(w, RoleId::new(0), x);
                    w
                },
                Some(true),
            ),
        ];
        let k = [
            le1_r, le1_s, le2_r, le2_s, le1_r_inv, le0_r, le5_r, nom_a, nom_b,
        ];
        for (name, build, want) in cases {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_complement(c, not_c);
            let v = build(&mut ctx, k);
            assert_eq!(
                ctx.nominal_max_overfull_reference(v),
                want,
                "the reference: {name}"
            );
            assert_eq!(
                ctx.nominal_max_overfull_fast(v),
                want,
                "the fast form: {name}"
            );
        }
    }
}

// ── Phase 3b canaries ────────────────────────────────────────────────────────
//
// Canary 1 (`phase3b_inverse_heavy_classification_completes`) asserts that a
// synthetic with 5 declared inverse pairs remains satisfiable. Passes pre-fix
// (the linear scan and the future hashset both return the correct boolean).
//
// Canary 2 (`phase3b_inverse_pair_fast_path_consulted`) is gated behind
// `#[cfg(feature = "counters")]`. It references a counter field
// (`inverse_pair_fast_hits`) that does NOT yet exist on `RuleCounters`.
//
// Pre-T3: fails to compile under `--features counters` with
//   "no field `inverse_pair_fast_hits` on type `RuleCounters`"
// That compile failure IS the gap T3 closes. Without `--features counters`
// this block is never compiled, so `cargo test -p owl-dl-tableau` (default)
// stays clean.

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod phase3b_canaries {
    use super::*;
    use owl_dl_core::{
        AbsorbedTBox, ClassId, ConceptPool, ConceptRule, IndividualId, Role, RoleHierarchyBuilder,
        RoleId,
    };

    // ── Synthetic inverse-heavy fixture ─────────────────────────────────────
    //
    // Shape:
    //   - class A, B, C (ClassId 0, 1, 2)
    //   - roles r1..r5  (RoleId 0..4),  inverses s1..s5 (RoleId 5..9)
    //   - 5 InverseObjectProperties declarations: (r1,s1)..(r5,s5)
    //   - A ≡ Max(1, Inverse(s1), ⊤) ⊓ Some(Named(r1), B)
    //
    // When `apply_max` fires on A's root node it iterates its neighbours.
    // The `Some(Named(r1), B)` label forces one `Named(r1)` edge; `apply_max`
    // then calls `edge_satisfies(Named(r1), Inverse(s1))` which is
    // cross-polarity — the only branch that calls `are_declared_inverses`.
    // With exactly one such neighbour and Max(1, ...) the count never
    // exceeds 1, so no merge/clash fires and A is satisfiable.
    //
    // SIO has 84 inverse-pair declarations (Vec ~168 entries); this synthetic
    // pushes past the pizza-era "0-3 pairs" assumption with 5 pairs so the
    // new data-structure path is exercised. Verdict unchanged: A is consistent.
    struct InverseHeavySynth {
        pool: ConceptPool,
        a_expr: ConceptId,
        r1: RoleId,
        s1: RoleId,
        // r2..r5, s2..s5 are declared to reach 5 pairs but not used in axioms.
        r2: RoleId,
        s2: RoleId,
        r3: RoleId,
        s3: RoleId,
        r4: RoleId,
        s4: RoleId,
        r5: RoleId,
        s5: RoleId,
    }

    fn build_inverse_heavy_synth() -> InverseHeavySynth {
        let mut pool = ConceptPool::new();

        let _a_cls = ClassId::new(0);
        let b_cls = ClassId::new(1);
        let _c_cls = ClassId::new(2);

        let r1 = RoleId::new(0);
        let r2 = RoleId::new(1);
        let r3 = RoleId::new(2);
        let r4 = RoleId::new(3);
        let r5 = RoleId::new(4);
        let s1 = RoleId::new(5);
        let s2 = RoleId::new(6);
        let s3 = RoleId::new(7);
        let s4 = RoleId::new(8);
        let s5 = RoleId::new(9);

        let top = pool.top();
        let b = pool.atomic(b_cls);

        // A ≡ Max(1, Inverse(s1), ⊤) ⊓ Some(Named(r1), B)
        let max_inv_s1 = pool.max(1, Role::inverse(s1), top);
        let some_r1_b = pool.some(Role::named(r1), b);
        let a_expr = pool.and([max_inv_s1, some_r1_b]);

        InverseHeavySynth {
            pool,
            a_expr,
            r1,
            s1,
            r2,
            s2,
            r3,
            s3,
            r4,
            s4,
            r5,
            s5,
        }
    }

    // ── Canary 1: verdict preservation ──────────────────────────────────────
    //
    // A must be satisfiable: exactly one Named(r1) neighbour carries ⊤, and
    // Max(1, Inverse(s1), ⊤) counts it as 1 (≤ 1 = n) — no merge, no clash.
    // PASSES pre-fix and must CONTINUE to pass after T3 swaps in the hashset.
    #[test]
    fn phase3b_inverse_heavy_classification_completes() {
        let InverseHeavySynth {
            pool,
            a_expr,
            r1,
            s1,
            r2,
            s2,
            r3,
            s3,
            r4,
            s4,
            r5,
            s5,
        } = build_inverse_heavy_synth();

        let mut ctx = TableauContext::new(&pool);
        ctx.declare_inverse_pair(r1, s1)
            .declare_inverse_pair(r2, s2)
            .declare_inverse_pair(r3, s3)
            .declare_inverse_pair(r4, s4)
            .declare_inverse_pair(r5, s5);

        let result = ctx.is_satisfiable(a_expr);
        assert_eq!(
            result,
            Some(true),
            "A should be satisfiable under the inverse-heavy synthetic \
             (5 declared inverse pairs, Max(1,Inv(s1),⊤) + Some(Named(r1),B))"
        );
    }

    // ── Canary 2: inverse-pair fast-path is consulted (structural) ───────────
    //
    // This canary references `ctx.counters.inverse_pair_fast_hits` — a field
    // that does NOT yet exist on `RuleCounters`.
    //
    // Pre-T3: fails to compile under `--features counters` with
    //   "no field `inverse_pair_fast_hits` on type `RuleCounters`"
    // Post-T3 (once the field + hashset-contains logic are wired in): the
    // test compiles, runs, and asserts that at least one call to
    // `are_declared_inverses` consulted the new hashset.
    //
    // Without `--features counters` this block is never compiled, so
    // `cargo test -p owl-dl-tableau` (default) stays clean.
    #[cfg(feature = "counters")]
    #[test]
    fn phase3b_inverse_pair_fast_path_consulted() {
        let InverseHeavySynth {
            pool,
            a_expr,
            r1,
            s1,
            r2,
            s2,
            r3,
            s3,
            r4,
            s4,
            r5,
            s5,
        } = build_inverse_heavy_synth();

        let mut ctx = TableauContext::new(&pool);
        ctx.declare_inverse_pair(r1, s1)
            .declare_inverse_pair(r2, s2)
            .declare_inverse_pair(r3, s3)
            .declare_inverse_pair(r4, s4)
            .declare_inverse_pair(r5, s5);

        let _ = ctx.is_satisfiable(a_expr);

        // After classification, `apply_max` must have called
        // `edge_satisfies(Named(r1), Inverse(s1))` (cross-polarity), which
        // calls `are_declared_inverses(r1, s1)`. T3 bumps
        // `inverse_pair_fast_hits` on every `contains` call in the hashset
        // path. If the counter stays 0 the fast-path is silently dead code.
        let hits = ctx.counters.inverse_pair_fast_hits.get();
        assert!(
            hits > 0,
            "inverse-pair fast-path counter never bumped; \
             are_declared_inverses isn't consulting the new hashset. hits = {hits}"
        );
    }

    // ----- Anywhere (pairwise) blocking -------------------------------------

    #[test]
    fn anywhere_gate_defaults_off() {
        // With RUSTDL_ANYWHERE_BLOCKING unset (the test default) a fresh
        // context must report ancestor-only blocking. We don't poke the
        // environment (racy under parallel tests); we only assert the cached
        // field's *default* matches the opt-in helper's view. The helper is
        // false unless the env is exactly "1".
        assert!(
            !anywhere_blocking_enabled() || std::env::var_os("RUSTDL_ANYWHERE_BLOCKING").is_some()
        );
        let pool = ConceptPool::new();
        let ctx = TableauContext::new(&pool);
        assert_eq!(ctx.anywhere_blocking(), anywhere_blocking_enabled());
    }

    /// Build: roots p1, p2; then a `Named(r)`-successor of p2 (call it `xprime`,
    /// created FIRST so it has the smaller index), then a `Named(r)`-successor
    /// of p1 (call it `y`). `y` is NOT a tree-ancestor of `xprime` and vice
    /// versa — they are in disjoint subtrees. Labels are set so the pairwise
    /// conditions (3) `L(y) ⊆ L(xprime)` and (4) `L(p1) ⊆ L(p2)` hold.
    /// Returns `(ctx, y, xprime)` so individual tests can perturb labels.
    fn anywhere_disjoint_subtrees(
        pool: &ConceptPool,
        a: ConceptId,
        b: ConceptId,
    ) -> (TableauContext<'_, 'static, 'static>, NodeId, NodeId) {
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(pool);
        ctx.set_anywhere_blocking(true);
        let p1 = ctx.new_node();
        let p2 = ctx.new_node();
        // xprime created before y (smaller index → valid earlier blocker).
        let xprime = ctx.new_successor(p2, r);
        let y = ctx.new_successor(p1, r);
        // (4): L(p1) = L(p2), which every regime accepts. Put `a` and `b` on both
        // parents.
        ctx.add_label(p1, a);
        ctx.add_label(p1, b);
        ctx.add_label(p2, a);
        ctx.add_label(p2, b);
        // (3): L(y) ⊆ L(xprime). Put `a` on y, {a,b} on xprime.
        ctx.add_label(y, a);
        ctx.add_label(xprime, a);
        ctx.add_label(xprime, b);
        (ctx, y, xprime)
    }

    #[test]
    fn anywhere_blocks_non_ancestor_earlier_node() {
        // (a) anywhere blocking fires where ancestor-only would not.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        assert!(
            y.index() > xprime.index(),
            "xprime must be the earlier node"
        );
        // Under anywhere blocking: blocked by the disjoint-subtree earlier node.
        assert!(ctx.is_blocked(y), "anywhere should block y by xprime");
        // Under ancestor-only: NOT blocked (xprime is not an ancestor of y).
        ctx.set_anywhere_blocking(false);
        assert!(
            !ctx.is_blocked(y),
            "ancestor-only must NOT block across disjoint subtrees"
        );
    }

    /// #664 v5: in the blocking regime the parents must agree on what the blocker can
    /// read through its parent edge (`Rel(E)`). `∀r⁻.c` reads `c` at the parent of an
    /// `r`-successor, so `c` on the blocker's parent alone refuses the block.
    #[test]
    fn regime_does_not_block_when_parents_differ_on_a_read_concept() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let _reads_c = pool.all(Role::Inverse(RoleId::new(0)), c);
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        assert!(
            ctx.blocking_regime(),
            "an inverse restriction puts it in the regime"
        );
        assert!(ctx.is_blocked(y), "equal parents block");
        let p2 = ctx
            .graph()
            .node(xprime)
            .parent()
            .expect("xprime has a parent");
        ctx.add_label(p2, c);
        assert!(
            !ctx.is_blocked(y),
            "parents that differ on a read concept must not block (#664)"
        );
    }

    /// #664 v5: the direct and suspended verdicts outlive a trail generation only below
    /// the smallest node index it touched. A label on a later node keeps `y`'s verdict;
    /// a read label on the blocker's (earlier) parent drops it, and a rollback restores it.
    #[test]
    fn blocking_verdicts_follow_the_trail_across_generations() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let _reads_c = pool.all(Role::Inverse(RoleId::new(0)), c);
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        assert!(ctx.blocking_regime());
        assert!(ctx.is_blocked(y));
        let later = ctx.new_node();
        ctx.add_label(later, c);
        assert!(
            ctx.is_blocked(y),
            "a later node does not change y's verdict"
        );
        let p2 = ctx
            .graph()
            .node(xprime)
            .parent()
            .expect("xprime has a parent");
        let cp = ctx.checkpoint();
        ctx.add_label(p2, c);
        assert!(
            !ctx.is_blocked(y),
            "a read label on an earlier node drops the verdict"
        );
        ctx.rollback_to(cp);
        assert!(ctx.is_blocked(y), "the rollback restores it");
    }

    /// #664: a suspended node (under a directly blocked ancestor) is no blocker: its
    /// subtree has stopped, so its labels are stale. Here `w` is directly blocked by its
    /// sibling `u`, so `x'` under `w` is suspended, and `x'` is the only node `y` could
    /// be blocked by. `st_uv` pinned this end to end in v4; in v5 the `Rel(E)` parent
    /// condition already refuses its blocker, so this hand-built graph pins it.
    #[test]
    fn regime_refuses_a_suspended_blocker() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let r = RoleId::new(0);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_anywhere_blocking(true);
        ctx.force_blocking_regime(true);
        let n0 = ctx.new_node();
        let u = ctx.new_successor(n0, r);
        let w = ctx.new_successor(n0, r);
        let xprime = ctx.new_successor(w, r);
        let p = ctx.new_node();
        let y = ctx.new_successor(p, r);
        for n in [n0, u, w, p] {
            ctx.add_label(n, a);
        }
        for n in [xprime, y] {
            ctx.add_label(n, a);
            ctx.add_label(n, b);
        }
        assert!(ctx.is_blocked(w), "w is directly blocked by its sibling u");
        assert!(ctx.is_blocked(xprime), "x' is suspended under w");
        assert!(
            !ctx.is_blocked(y),
            "y must not be blocked by the suspended x' (#664, the anywhere refusal)"
        );
    }

    /// #664 v5: a parent label nothing reads through the edge does not refuse a block
    /// (v4 required full equality, which cost 100–360× on inverse-heavy inputs).
    #[test]
    fn regime_blocks_when_parents_differ_only_on_an_unread_concept() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        ctx.force_blocking_regime(true);
        let p2 = ctx
            .graph()
            .node(xprime)
            .parent()
            .expect("xprime has a parent");
        ctx.add_label(p2, c);
        assert!(
            ctx.is_blocked(y),
            "an unread parent label must not refuse the block"
        );
    }

    /// #671 PR 4: a chain (`t∘t ⊑ t`) leaves the regime unless the context reads the
    /// encoding with the gate lift on. A `∀` over `t` interned after the profile, or one the
    /// caller marks (an unencoded reader), takes the context back out, and with it
    /// endpoint-only chains. With no encoding the mark changes nothing.
    #[test]
    fn the_gate_lift_needs_the_encoding_and_no_late_reader() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let _reads_c = pool.all(Role::Inverse(RoleId::new(0)), c);
        let t = Role::Named(RoleId::new(1));
        let base_len = pool.len();
        let _late = pool.all(t, c);
        // (lift, profile base, marked by the caller, regime, endpoints only, late reader).
        // The marked rows have the `∀t` inside the profile, where the scan cannot see it
        // (Fable's review of #684, F2).
        for (ns, base, marked, regime, ends, late) in [
            (None, pool.len(), false, false, false, false),
            (None, pool.len(), true, false, false, false),
            (Some(false), pool.len(), false, false, true, false),
            (Some(true), pool.len(), false, true, true, false),
            (Some(true), base_len, false, false, false, true),
            (Some(true), pool.len(), true, false, false, true),
            (Some(false), pool.len(), true, false, false, true),
        ] {
            let (mut ctx, _, _) = anywhere_disjoint_subtrees(&pool, a, b);
            ctx.declare_chain_axiom(t, t, t);
            if let Some(lift) = ns {
                ctx.set_nonsimple(std::sync::Arc::new(NonSimpleRoles::new(
                    vec![false, true],
                    lift,
                )));
            }
            if marked {
                ctx.mark_unencoded_reader();
            }
            let profile = std::sync::Arc::new(BlockingProfile::build(&ctx, base));
            ctx.set_blocking_profile(profile);
            let case = format!("{ns:?} {base} {marked}");
            assert_eq!(ctx.blocking_regime(), regime, "{case}");
            assert_eq!(ctx.chains_endpoints_only(), ends, "{case}");
            assert_eq!(ctx.late_unencoded_reader(), late, "{case}");
        }
    }

    /// #671 PR 4: reading the encoding, `t∘t ⊑ t` gives an edge between two nominal nodes
    /// through an anonymous middle (`a —t→ y —t→ b`), and none between tree nodes
    /// (`x —t→ y' —t→ z`). Unencoded, both.
    #[test]
    fn encoded_chain_edges_join_nominal_nodes_only() {
        let mut pool = ConceptPool::new();
        let na = pool.nominal(IndividualId::new(0));
        let nb = pool.nominal(IndividualId::new(1));
        let t = RoleId::new(0);
        for encoded in [false, true] {
            let mut ctx = TableauContext::new(&pool);
            ctx.declare_chain_axiom(Role::Named(t), Role::Named(t), Role::Named(t));
            if encoded {
                ctx.set_nonsimple(std::sync::Arc::new(NonSimpleRoles::new(vec![true], true)));
            }
            let a = ctx.new_node();
            ctx.add_label(a, na);
            let b = ctx.new_node();
            ctx.add_label(b, nb);
            let y = ctx.new_successor(a, t);
            ctx.add_edge(y, t, b);
            let x = ctx.new_node();
            let y2 = ctx.new_successor(x, t);
            let z = ctx.new_successor(y2, t);
            let _ = crate::rules::apply_role_chains(&mut ctx, a);
            let _ = crate::rules::apply_role_chains(&mut ctx, x);
            let edge = |ctx: &TableauContext<'_, '_, '_>, from: NodeId, to: NodeId| {
                ctx.graph()
                    .node(from)
                    .edges()
                    .iter()
                    .any(|&(r, n)| r == t && ctx.resolve(n) == to)
            };
            assert!(edge(&ctx, a, b), "encoded={encoded}: a —t→ b");
            assert_eq!(edge(&ctx, x, z), !encoded, "encoded={encoded}: x —t→ z");
        }
    }

    /// #664 v5: outside the regime (no inverse reading) the subset condition stands.
    #[test]
    fn outside_the_regime_a_subset_parent_blocks() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        assert!(
            !ctx.blocking_regime(),
            "no inverse reading: not in the regime"
        );
        let p2 = ctx
            .graph()
            .node(xprime)
            .parent()
            .expect("xprime has a parent");
        ctx.add_label(p2, c);
        assert!(
            ctx.is_blocked(y),
            "a subset parent blocks outside the regime"
        );
    }

    /// #664: `label_hash` is the exact order-free hash of the label set after a
    /// rollback, as `label_sig` is (the regime's pre-check keys on it).
    #[test]
    fn rollback_keeps_label_hash_exact() {
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let c = pool.atomic(ClassId::new(2));
        let mut ctx = TableauContext::new(&pool);
        let n = ctx.new_node();
        ctx.add_label(n, a);
        let cp = ctx.checkpoint();
        ctx.add_label(n, b);
        ctx.add_label(n, c);
        assert_eq!(
            ctx.graph().blocking(n).label_hash,
            crate::graph::label_hash_of(ctx.graph().node(n).labels())
        );
        ctx.rollback_to(cp);
        assert_eq!(
            ctx.graph().blocking(n).label_hash,
            crate::graph::label_hash_of(ctx.graph().node(n).labels()),
            "rollback must restore the exact set hash"
        );
        assert_eq!(ctx.graph().node(n).labels(), &[a]);
    }

    #[test]
    fn anywhere_does_not_block_when_parent_condition_fails() {
        // (b) inverse-role soundness guard: condition (4) L(p1) ⊆ L(p2) fails.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let extra = pool.atomic(ClassId::new(2));
        let (mut ctx, y, _xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        // Add `extra` to L(p1) only — now L(p1) ⊄ L(p2), breaking (4).
        let p1 = ctx.graph().node(y).parent().expect("y has a parent");
        ctx.add_label(p1, extra);
        assert!(
            !ctx.is_blocked(y),
            "must not block when parent-label subset (cond 4) fails"
        );
    }

    #[test]
    fn anywhere_does_not_block_on_parent_role_mismatch() {
        // (b2) condition (2): parent_role must match.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let r = RoleId::new(0);
        let s = RoleId::new(1);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_anywhere_blocking(true);
        let p1 = ctx.new_node();
        let p2 = ctx.new_node();
        let _xprime = ctx.new_successor(p2, s); // role s
        let y = ctx.new_successor(p1, r); // role r ≠ s
        ctx.add_label(p1, a);
        ctx.add_label(p2, a);
        ctx.add_label(p2, b);
        ctx.add_label(y, a);
        let xprime = NodeId::new(2);
        ctx.add_label(xprime, a);
        ctx.add_label(xprime, b);
        assert!(
            !ctx.is_blocked(y),
            "must not block when parent_role (cond 2) differs"
        );
    }

    #[test]
    fn anywhere_excludes_nominal_candidate() {
        // (b3) a candidate carrying a Nominal label is never a blocker.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let nom = pool.nominal(IndividualId::new(0));
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        // Mark the candidate as nominal. (3) still holds: L(y)={a} ⊆ {a,b,nom}.
        ctx.add_label(xprime, nom);
        assert!(
            !ctx.is_blocked(y),
            "nominal candidate must be excluded as a blocker"
        );
    }

    #[test]
    fn anywhere_does_not_block_nominal_y() {
        // A nominal `y` (fixed individual) must not itself be blocked.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let nom = pool.nominal(IndividualId::new(0));
        let (mut ctx, y, _xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        ctx.add_label(y, nom);
        assert!(!ctx.is_blocked(y), "a nominal node must never be blocked");
    }

    #[test]
    fn anywhere_excludes_merged_candidate() {
        // (b4) a redirected (merged-away) candidate is skipped.
        let mut pool = ConceptPool::new();
        let a = pool.atomic(ClassId::new(0));
        let b = pool.atomic(ClassId::new(1));
        let (mut ctx, y, xprime) = anywhere_disjoint_subtrees(&pool, a, b);
        // Merge xprime into some other node so it becomes a redirect. Create a
        // fresh sink target (after y, so it is not itself a blocker for y).
        let sink = ctx.new_node();
        ctx.merge_into(xprime, sink);
        assert!(
            ctx.graph().node(xprime).is_redirected(),
            "xprime should be redirected after merge"
        );
        assert!(
            !ctx.is_blocked(y),
            "redirected candidate must be excluded as a blocker"
        );
    }

    #[test]
    fn anywhere_terminates_on_cyclic_existential() {
        // (c) A ⊑ ∃r.A — the canonical cyclic TBox. Under ancestor-only the
        // child blocks on its grandparent-chain ancestor; under anywhere the
        // SAME loop is caught (the repeated label set {A} on a same-role
        // successor of a same-label parent). Build the spine by hand and assert
        // the third generation is blocked under anywhere — termination follows
        // from blocking firing.
        let mut pool = ConceptPool::new();
        let r = RoleId::new(0);
        let a = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        ctx.set_anywhere_blocking(true);
        let n0 = ctx.new_node(); // root
        ctx.add_label(n0, a);
        let n1 = ctx.new_successor(n0, r);
        ctx.add_label(n1, a);
        let n2 = ctx.new_successor(n1, r);
        ctx.add_label(n2, a);
        // n2: parent n1 {A}, L(n2)={A}. Candidate n1: parent n0 {A}, L(n1)={A}.
        // (2) both Named(r); (3) {A}⊆{A}; (4) {A}⊆{A}. Blocked.
        assert!(
            ctx.is_blocked(n2),
            "cyclic existential must block under anywhere"
        );
    }

    #[test]
    fn anywhere_real_clash_stays_unsat() {
        // (d) Blocking must not hide a genuine clash. A ⊑ ∃r.(B ⊓ ¬B): the
        // generated r-successor carries {B, ¬B} → clash. The verdict must be
        // Unsat under BOTH ancestor-only and anywhere blocking (blocking only
        // suppresses GENERATION; the first witness is generated and clashes).
        let build = |anywhere: bool| -> search::SearchVerdict {
            let mut pool = ConceptPool::new();
            let a_cls = ClassId::new(0);
            let a = pool.atomic(a_cls);
            let b = pool.atomic(ClassId::new(1));
            let not_b = pool.not(b);
            let bad = pool.and([b, not_b]);
            let r = RoleId::new(0);
            let some_r_bad = pool.some(Role::named(r), bad);
            let mut tbox = AbsorbedTBox {
                concept_rules: vec![ConceptRule {
                    trigger: a_cls,
                    conclusion: some_r_bad,
                }],
                ..AbsorbedTBox::default()
            };
            tbox.finalize();
            let hierarchy = RoleHierarchyBuilder::with_roles(1).build();
            let mut ctx = TableauContext::with_tbox_and_hierarchy(&pool, &tbox, &hierarchy);
            ctx.set_anywhere_blocking(anywhere);
            let x = ctx.new_node();
            ctx.add_label(x, a);
            search::search(&mut ctx, 64)
        };
        assert!(
            matches!(build(false), search::SearchVerdict::Unsat(_)),
            "ancestor-only must find the clash"
        );
        assert!(
            matches!(build(true), search::SearchVerdict::Unsat(_)),
            "anywhere must still find the clash"
        );
    }

    #[test]
    fn anywhere_sat_verdict_matches_ancestor() {
        // A satisfiable cyclic existential (A ⊑ ∃r.A) must be Sat under both
        // modes — anywhere must not over-block into a spurious Unsat, nor
        // under-block into non-termination. (Same verdict is the invariant.)
        let build = |anywhere: bool| -> search::SearchVerdict {
            let mut pool = ConceptPool::new();
            let a_cls = ClassId::new(0);
            let a = pool.atomic(a_cls);
            let r = RoleId::new(0);
            let some_r_a = pool.some(Role::named(r), a);
            let mut tbox = AbsorbedTBox {
                concept_rules: vec![ConceptRule {
                    trigger: a_cls,
                    conclusion: some_r_a,
                }],
                ..AbsorbedTBox::default()
            };
            tbox.finalize();
            let hierarchy = RoleHierarchyBuilder::with_roles(1).build();
            let mut ctx = TableauContext::with_tbox_and_hierarchy(&pool, &tbox, &hierarchy);
            ctx.set_anywhere_blocking(anywhere);
            let x = ctx.new_node();
            ctx.add_label(x, a);
            search::search(&mut ctx, 256)
        };
        assert_eq!(build(false), search::SearchVerdict::Sat);
        assert_eq!(build(true), search::SearchVerdict::Sat);
    }

    #[test]
    fn anywhere_does_not_block_root_or_when_strictly_earlier_absent() {
        // The earliest non-root successor cannot be blocked (no earlier
        // qualifying candidate exists). Roots are never blocked.
        let mut pool = ConceptPool::new();
        let r = RoleId::new(0);
        let a = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        ctx.set_anywhere_blocking(true);
        let root = ctx.new_node();
        ctx.add_label(root, a);
        let first = ctx.new_successor(root, r);
        ctx.add_label(first, a);
        assert!(!ctx.is_blocked(root), "root is never blocked");
        assert!(
            !ctx.is_blocked(first),
            "the earliest successor has no earlier qualifying candidate"
        );
    }
}

/// Whether the wedge's open-rule scans (`find_open_disjunction`,
/// `find_open_at_most`) read the wall-clock deadline (`RUSTDL_OPEN_SCAN_DEADLINE`,
/// **default ON**, `=0` reverts).
///
/// Both scans visit every node and call `is_blocked` on each, so their cost grows
/// with the square of the graph, and before this they never read the clock. On
/// `ore_ont_15635`, once the classify consistency probe's graph reached ~247k
/// nodes, one scan ran 177 s past its budget. A passed deadline ends the scan and
/// the frame concludes `Stalled`, so this can only turn a late verdict into a
/// `Stalled`, never produce a `Sat` or an `Unsat`.
#[must_use]
pub fn hyper_open_scan_deadline_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_OPEN_SCAN_DEADLINE").is_none_or(|v| v != "0")
}

/// `RUSTDL_HYPER_MATCH_DEADLINE` — probe the deadline inside the wedge's match
/// cross-product. **Default ON** since v0.4.16; `=0` reverts.
///
/// Flipped because it repairs a CONTRACT VIOLATION, not because it recovers
/// ontologies: without it, `--pair-timeout-ms` and `--global-timeout-ms` are
/// silently unenforceable on this path. Measured on matched arms of one pinned
/// binary over the 400-ontology MISSED-net population: **ΔMISSED = +0, FP = 0**
/// (5194/0 both arms, 59 onts-with-MISSED both, and the 4 `arm_no_closure` drops
/// present in BOTH arms, so not attributable to the flag). Corpus sweep: **0
/// answer changes** over 1,747 both-arm completers. Wall, min-of-3 on an idle
/// host: neutral to marginally faster.
///
/// An earlier "+40%/+47% wall on two completers" reading was a MEASUREMENT
/// ARTIFACT — single runs taken under load. Clean min-of-3 gives `ore_ont_15491`
/// 62.8→62.0 s and `ore_ont_5617` 67.9→68.1 s. Label-heuristic prune rates are
/// *identical* between arms (13,469,242 / 16,428,289, misses=0), which also
/// refutes the "truncation starves the label cache" explanation offered for it.
///
/// `HyperEngine::solve` checks its deadline only at entry, so a frame whose work
/// stays inside `enumerate_matches` never re-consults it. Measured on
/// `ore_ont_16056`: two `classify_labels` calls ran ~17 s each against a 1 ms
/// label-cache budget, and `label_cache_build` was invariant (±0.3%) across ten
/// configurations because nothing could stop it. See
/// `docs/known-limitations/label-cache-build-unbounded.md`.
#[must_use]
pub fn hyper_match_deadline_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_HYPER_MATCH_DEADLINE").is_none_or(|v| v != "0")
}

/// Whether the `ABox`-seeded consistency engine lets its deadline, instead of the
/// fixed `horn_fixpoint` step cap, bound a deterministic drain
/// (`RUSTDL_SEEDED_FIXPOINT_UNCAPPED`, **default ON**, `=0` reverts).
///
/// On a graph with one node per individual the drain can need more than the cap's
/// 100,000 events, and the cap stopped it early with budget left. Only applied when
/// a deadline is set, so an unbudgeted run still terminates by step count. Read by
/// `owl-dl-reasoner`'s `ConsistencyCache::decide`; realize's witness model keeps the
/// cap.
#[must_use]
pub fn seeded_fixpoint_uncapped_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_SEEDED_FIXPOINT_UNCAPPED").is_none_or(|v| v != "0")
}

/// #362 `RUSTDL_NOMINAL_BLOCK_GUARD` (default ON, `=0` reverts), main tableau. Pair
/// blocking never blocks, and never blocks against, a node that is or stands for a
/// nominal individual: a node carrying a nominal (now also in ancestor blocking) or
/// a node counted by a `≤n R.C` at a nominal neighbour that is not over-full (the
/// case the SHOIQ NN-rule makes a nominal node). Unravelling a blocked copy of such a
/// node duplicates an edge into the nominal, so the copy can break the `≤n`: `sat`
/// missed `Q ⊑ ⊥` for `Q ⊑ ≥2 r.(∃s⁻.{a})` with `s` functional.
///
/// The same flag orders generation and merges, which the guard needs to terminate:
/// an `∃` into a nominal fires first and folds into the nominal's canonical node at
/// once; further `∃`/`≥n` at a node such a `≤` counts wait while it is over-full
/// (the SHOIQ priority of the `≤`/o-rules over the generating rules); and a `≤`
/// merge prunes the merged node's blockable subtree instead of reparenting it
/// ([`TableauContext::prune_subtree`]). Without the prune each merge left a child
/// nothing could block, which generated again without end.
///
/// A guard plus prune, not the NN-rule (no `≤m` guess, no new nominal nodes). It
/// looked one edge away; a nominal two or more edges away is #555's
/// [`nn_cascade_enabled`]. The wedge's half (a wedge blocker merely next to an
/// individual) is #376.
#[must_use]
pub fn nominal_block_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_NOMINAL_BLOCK_GUARD").is_none_or(|v| v != "0")
}

/// #555: an `nn_memo` entry.
#[derive(Clone, Copy, Debug)]
enum NnState {
    /// On [`TableauContext::nn_fill`]'s stack.
    Pending,
    /// [`TableauContext::nominal_max_overfull`]'s answer.
    Done(Option<bool>),
}

/// #555 `RUSTDL_NN_CASCADE` (default ON, `=0` reverts), main tableau: the
/// [`nominal_block_guard_enabled`] guard also follows the SHOIQ NN-rule's
/// cascade. A node `w` that the guard treats as a nominal's `≤`-witness acts as
/// a nominal itself for its tree parent `v`: a `≤n R.C` at `w` that counts `v`
/// and is not over-full guards `v` too, and over-full it defers `v`'s generation,
/// as a `≤` at a real nominal does. The guard looked one edge away only, so with
/// `Q ⊑ ≥2 r.A`, `A ⊑ ∃t.B`, `B ⊑ ∃s⁻.{a}`, `s` functional and `t`
/// inverse-functional, the second `A` was blocked by the first, `a` saw one `B`,
/// and `consistent` (with `Q(d)`) or `sat Q` reported a model: the two `B`s
/// merge at `a`, and then `≤1 t⁻` merges the two `A`s against their `≠`.
///
/// Only upward, as in SHOIQ (the nominal node is a successor of the node it
/// makes a nominal). On a pool without nominals nothing runs. With nominals, a
/// node's answer is memoised per trail generation and the walk down its counted
/// chain is iterative, so a deep inverse-functional chain costs each node once
/// per generation rather than once per call. Like the guard, it only refuses
/// blocking and orders rules; it adds no label, edge or clash.
#[must_use]
pub fn nn_cascade_enabled() -> bool {
    std::env::var_os("RUSTDL_NN_CASCADE").is_none_or(|v| v != "0")
}

/// #460 `RUSTDL_NOMINAL_MERGE_FIRST` (default ON, `=0` reverts), main tableau: a
/// node that carries a nominal `{a}` merges into `a`'s canonical node before it
/// generates `∃`/`≥n` successors (the SHOIQ priority of the o-rule over the
/// generating rules). The rule block ran the generating rules first, so with
/// `C ⊑ {a}` and `C ⊑ ∃r.C` each fresh `C` node built its successor, then merged;
/// the merge moved that successor onto the nominal, where it did the same, without
/// end, and each merge added duplicate edges that made the next round slower.
/// `sat` and `subclass` never finished on 4-axiom KBs that classify answers at once.
/// Merging first lets the nominal's self-loop witness the `∃`.
/// See [`TableauContext::awaits_nominal_merge`].
///
/// On a pool with nominals the same flag runs a node's node-local label rules to a
/// fixpoint before it generates ([`TableauContext::settles_labels_before_generating`]):
/// a nominal reached through a told chain (`⊤ ⊑ C1 ≡ C4 ⊑ C7 ⊑ C3 ≡ {a}`) otherwise
/// lands a pass or more after the `∃` it should hold back.
#[must_use]
pub fn nominal_merge_first_enabled() -> bool {
    std::env::var_os("RUSTDL_NOMINAL_MERGE_FIRST").is_none_or(|v| v != "0")
}

/// #473 `RUSTDL_NOMINAL_DISJUNCTION_WAIT` (default ON, `=0` reverts), main tableau:
/// a node that carries an open disjunction with a nominal disjunct (`{a} ⊔ {b}`,
/// `{a} ⊔ D`) does not generate `∃`/`≥n` successors until a disjunct is on it (the
/// search picked one, or a `∀` or concept rule added one). #460's merge-first
/// rule needs the node bound to one nominal; with `C ⊑ {a} ⊔ {b}` and `C ⊑ ∃r.C`
/// each fresh `C` node built its successor first, the search then merged it into
/// `a` or `b`, and the moved successor did the same, without end (generated case
/// 939: `sat` and `subclass` never finished). See
/// [`TableauContext::awaits_nominal_disjunction`].
///
/// This is the deferral half of `RUSTDL_NOMINAL_FIRST` (default OFF), without its
/// search preference for nominal disjunctions, which case 939 does not need.
#[must_use]
pub fn nominal_disjunction_wait_enabled() -> bool {
    std::env::var_os("RUSTDL_NOMINAL_DISJUNCTION_WAIT").is_none_or(|v| v != "0")
}

/// #474 `RUSTDL_NOMINAL_MERGE_PRUNE` (default ON, `=0` reverts), main tableau: when
/// a node merges into a nominal's canonical node ([`crate::rules::apply_nominal_assignment`]),
/// its blockable subtree is pruned first ([`TableauContext::prune_subtree`], the SHOIQ
/// o-rule's prune) instead of being moved onto the nominal. #460 and #473 make a node
/// merge before it generates when the nominal is already on it; a nominal that
/// arrives only after generation, from the node's own successor (`D ⊑ ∃r.E`,
/// `E ⊑ ∀r⁻.{a}`, `D ⊑ ∃s.D`), still moved each built successor onto the nominal,
/// where it did the same, until the node cap (`sat D` gave up with `NoVerdict`).
///
/// Sound: the prune only removes facts, and writes no deps. Every pruned node
/// descends from the merging node, whose labels move to the canonical node with the
/// merge deps, so what the subtree derived is derived again there; a label the
/// subtree had already passed up stays on the merging node and moves too. The prune
/// is trailed with the merge, and a distinct pair (a refused merge) is never pruned.
/// The canonical node carries its nominal, so if it lies inside the subtree it is
/// re-rooted, not pruned. Needs [`nominal_block_guard_enabled`] (otherwise
/// `prune_subtree` prunes nothing and the merge order is reversed).
#[must_use]
pub fn nominal_merge_prune_enabled() -> bool {
    std::env::var_os("RUSTDL_NOMINAL_MERGE_PRUNE").is_none_or(|v| v != "0")
}

/// #485 `RUSTDL_MAX_ZERO_FORALL` (default ON, `=0` reverts), main tableau:
/// [`crate::rules::apply_forall`] also reads a `≤0 R.C` label as `∀R.¬C`, and adds
/// `C`'s registered complement to every `R`-neighbour, with the `∀` rule's deps (the
/// label's deps and the edge's). Without it, that conclusion came only from the
/// search's choose rule, which runs after every open disjunction. A neighbour could
/// open `C5 ⊔ ∀r0.¬X` and, with #288's `forall_first`, take `∀r0.¬X` before the choose
/// rule put `C5` on it, then explore a subtree that could only clash, again under
/// every combination of the other choices (`C0 ≡ ≤0 r1.¬C5`,
/// `C5 ≡ ∃r0.(=2 r1.C2)`: `sat C5` never finished).
///
/// Sound: `≤0 R.C ≡ ∀R.¬C`, so every added label is entailed by the `≤0` label and
/// the edge, and its deps are exactly those of the `∀` rule. It removes only the
/// choose rule's `C` option, which always over-fills the `≤0`. A body with no
/// registered complement, or a data range, keeps the old path.
#[must_use]
pub fn max_zero_forall_enabled() -> bool {
    std::env::var_os("RUSTDL_MAX_ZERO_FORALL").is_none_or(|v| v != "0")
}

/// #361 `RUSTDL_WEDGE_NOMINAL_BLOCK_GUARD` (default ON, `=0` reverts): in the wedge's
/// pair blocking, a node that carries a nominal a blocked copy could contradict (one
/// a clause head forces, or any when a `≤` counts predecessors) is never a blocker
/// for a representative node. A nominal node is one individual, so a blocked copy of
/// it would be a second element with the same nominal. The wedge had no such
/// exclusion (the main tableau's anywhere blocking does), and called
/// `{a} : ≥3 s.{a,b}` consistent: two `≥3` witnesses were blocked by a third that had
/// then merged into `a`. Inert on classify's `HyperCache`, which has no nominal
/// classes. Only the label half: a blocker that is merely next to a nominal under
/// predecessor counting (the SHOIQ NN-rule case) is not refused. The main
/// tableau's half is `RUSTDL_NOMINAL_BLOCK_GUARD` (#362); the wedge's is #376.
#[must_use]
pub fn wedge_nominal_block_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_NOMINAL_BLOCK_GUARD").is_none_or(|v| v != "0")
}

/// #661 `RUSTDL_WEDGE_BLOCK_VALIDATE` (default OFF, `=1` turns it on): at every
/// top-level hypertableau `Sat` (classify's wedge and the consistency wedge), check the
/// graph's pair blocks against the clauses and count the exit as validated, invalid or
/// unvalidatable ([`wedge_block_validation`]). A diagnostic: it reads the final graph and
/// decides nothing. Its CPU (3.4x on `ore_ont_12698`, +15% on galen) can move a
/// deadline cut, so on a budget-truncated input a run with it on may differ from one
/// without, as two runs of one binary can; where nothing is cut, no answer changes. See `hyper/block_validate.rs` for what each verdict means; an exit
/// counted *validated* is only as good as that local check, and *invalid* means the graph
/// is not a model, not that the answer taken from it is wrong.
#[must_use]
pub fn wedge_block_validate_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_BLOCK_VALIDATE").is_some_and(|v| v == "1")
}

/// #896 `RUSTDL_WEDGE_DISTRUST_INVALID` (default ON, `=0` reverts, `=2` checks more): do not use
/// a wedge `Sat` whose graph is found not to be a model as evidence. Every engine whose
/// `Sat` would be trusted runs the check of [`wedge_block_validate_enabled`]. An *invalid*
/// `Sat` then prunes nothing and refutes nothing: the main tableau decides within its
/// budgets, and a cut is reported (`incomplete`, or `consistency_undetermined` for
/// classify's consistency). Nothing is ever concluded from the failed check itself. An
/// *unvalidatable* exit stays trusted and is counted.
#[must_use]
pub fn wedge_distrust_invalid_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_DISTRUST_INVALID").is_none_or(|v| v != "0")
}

/// #896 `RUSTDL_WEDGE_DISTRUST_INVALID=2` (default OFF): as the default `=1`, and where the block
/// check has no answer, match the clauses on the unravelled graph (`hyper/unravel.rs`). It finds
/// the #892 misses, at a price: a block can hide a nested witness from an ordinary `A ⊓ ∃r.(B ⊓
/// ∃s.C) ⊑ D` without costing an answer, and on `galen` that makes nearly every wedge graph
/// invalid, so the main tableau is asked thousands of times.
#[must_use]
pub fn wedge_check_unravelling_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_DISTRUST_INVALID").is_some_and(|v| v == "2")
}

/// #892 `RUSTDL_WEDGE_DEEP_BODIES` (default OFF, `=1` turns it on). It does nothing without
/// [`wedge_distrust_invalid_enabled`]. In an ontology with an axiom whose body reads two or more
/// steps (`∃r.∃s.B ⊑ D`) the block check leaves every wedge `Sat` with a block unjudged, and it
/// is trusted. With the flag such a graph is checked too, on its unravelling
/// (`hyper/unravel.rs`). Where a clause fails and a class added to a node can mend that, the
/// class is added and the search goes on, until the whole check passes. The result is a model
/// like any other, though not the least one: classes missing from it are not implied, and the
/// others are asked as usual. Otherwise the blocks at fault are taken away in a second search,
/// and the main tableau decides after that, as for any other invalid model.
#[must_use]
pub fn wedge_deep_bodies_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_DEEP_BODIES").is_some_and(|v| v == "1")
}

/// #896 `RUSTDL_WEDGE_INVALID_REPAIR` (default ON, `=0` reverts). It does nothing without
/// [`wedge_distrust_invalid_enabled`]. Before an *invalid* `Sat` is dropped, the wedge
/// searches once more and refuses the blocks that broke the model, for at most a multiple
/// of the first search's clause matches. Taken from that are an `Unsat` and, if the clauses
/// state the whole ontology (`owl_dl_core::clause_coverage`), a graph that passes the whole
/// check; otherwise the main tableau is asked as before. A class with a node in a graph
/// found that way takes it from there.
#[must_use]
pub fn wedge_invalid_repair_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_INVALID_REPAIR").is_none_or(|v| v != "0")
}

/// #896 `RUSTDL_WEDGE_DISTRUST_GAPS` (default OFF): which gaps in the wedge's clauses
/// count ([`owl_dl_core::clause_coverage::GapCheck`]). It does nothing without
/// [`wedge_distrust_invalid_enabled`]. `classify` and the subsumption queries then also
/// drop a wedge `Sat` whose graph touches such a gap, as they drop an invalid one: the
/// main tableau decides. `=1` leaves nominals out and `=2` has them too. `=3` also drops a
/// `Sat` that the block check could not judge. With `=any` a gap anywhere in the ontology
/// is enough (to measure what telling them apart is worth).
#[must_use]
pub fn wedge_distrust_gaps() -> Option<owl_dl_core::clause_coverage::GapLevel> {
    use owl_dl_core::clause_coverage::GapLevel;
    match std::env::var_os("RUSTDL_WEDGE_DISTRUST_GAPS")?.to_str()? {
        "1" => Some(GapLevel::AllButNominals),
        "2" => Some(GapLevel::All),
        "3" => Some(GapLevel::AllAndUnjudged),
        "any" => Some(GapLevel::EvenUntouched),
        _ => None,
    }
}

/// Whether [`wedge_distrust_gaps`] also drops what the block check could not judge.
#[must_use]
pub fn wedge_distrust_unjudged_enabled() -> bool {
    use owl_dl_core::clause_coverage::GapLevel::AllAndUnjudged;
    wedge_distrust_gaps() == Some(AllAndUnjudged)
}

/// Whether [`wedge_distrust_gaps`] is on.
#[must_use]
pub fn wedge_distrust_gaps_enabled() -> bool {
    wedge_distrust_gaps().is_some()
}

/// #896: whether more is checked than by default: `RUSTDL_WEDGE_DISTRUST_INVALID=2`, or
/// [`wedge_distrust_gaps`] beside the check.
#[must_use]
pub fn wedge_distrust_stricter_enabled() -> bool {
    wedge_check_unravelling_enabled()
        || (wedge_distrust_invalid_enabled() && wedge_distrust_gaps_enabled())
}

/// #661: process-wide counts of [`wedge_block_validate_enabled`]'s verdicts. The CLI runs
/// one command per process and reports them.
static WEDGE_BLOCK_COUNTS: [std::sync::atomic::AtomicU64; 12] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 12];

/// #661: the verdicts of `RUSTDL_WEDGE_BLOCK_VALIDATE` over this process, cumulative.
/// All zero with the flag off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WedgeBlockValidation {
    /// Top-level wedge `Sat`s checked.
    pub sat_exits: u64,
    /// Exits whose blocks all passed the local check and whose unravelled nodes all satisfy
    /// every clause (#753; an exit with no block is checked too).
    pub validated: u64,
    /// Exits with a block whose unravelling violates a clause, or a node of the unravelling
    /// a clause fails at (an unexpanded node, #754): the graph is not a model.
    pub invalid: u64,
    /// Exits with a block or a clause the check cannot decide (counted once, whatever the
    /// cause).
    pub unvalidatable: u64,
    /// Of `unvalidatable`, exits where the check's step budget ran out.
    pub truncated: u64,
    /// Exits checked under a clause set with a body that is not a star (or a clause with
    /// no match plan), where no exit holding a block is validatable.
    pub not_star_exits: u64,
    /// Exits checked under a clause set with a clause that reads a neighbour's class or
    /// counts neighbours (Fable's static bit: without one, and with star bodies, no subset
    /// block can be invalid).
    pub back_readable_exits: u64,
    /// #896: invalid exits whose search, repeated without the blocks at fault, gave an
    /// answer that was used ([`wedge_invalid_repair_enabled`]), and those of a class
    /// that a model found that way already has at some node. Counted in `invalid` too.
    pub repaired: u64,
    /// #896: exits not counted in `invalid` that were dropped because the graph touches
    /// something the clauses leave out ([`wedge_distrust_gaps_enabled`]), or because the
    /// check could not judge it ([`wedge_distrust_unjudged_enabled`]).
    pub uncovered: u64,
    /// Of `unvalidatable`, those in `uncovered`. The others were trusted.
    pub unvalidatable_dropped: u64,
    /// #892: of `validated`, the graphs that became a model with labels added
    /// ([`wedge_deep_bodies_enabled`]).
    pub completed: u64,
    /// #892: of `unvalidatable`, those beside an axiom whose body reads two or more steps.
    /// Counted with [`wedge_deep_bodies_enabled`] alone, which judges the others.
    pub deep_unjudged: u64,
}

/// #661: [`WedgeBlockValidation`] so far.
#[must_use]
pub fn wedge_block_validation() -> WedgeBlockValidation {
    use std::sync::atomic::Ordering::Relaxed;
    let c = |i: usize| WEDGE_BLOCK_COUNTS[i].load(Relaxed);
    WedgeBlockValidation {
        sat_exits: c(0),
        validated: c(1),
        invalid: c(2),
        unvalidatable: c(3),
        truncated: c(4),
        not_star_exits: c(5),
        back_readable_exits: c(6),
        repaired: c(7),
        uncovered: c(8),
        unvalidatable_dropped: c(9),
        completed: c(10),
        deep_unjudged: c(11),
    }
}

/// The numbers behind [`wedge_block_validation`], for [`take_back_counts`].
#[doc(hidden)]
#[must_use]
pub fn wedge_block_counts() -> [u64; 12] {
    std::array::from_fn(|i| WEDGE_BLOCK_COUNTS[i].load(std::sync::atomic::Ordering::Relaxed))
}

/// Take back what a run counted whose result is discarded: in [`unencoded_chain_block_sats`]
/// and in [`wedge_block_counts`]. Only for a process that runs nothing else.
#[doc(hidden)]
pub fn take_back_counts(chain_block_sats: u64, wedge_blocks: &[u64; 12]) {
    use std::sync::atomic::Ordering::Relaxed;
    UNENCODED_CHAIN_BLOCK_SATS.fetch_sub(chain_block_sats, Relaxed);
    for (count, n) in WEDGE_BLOCK_COUNTS.iter().zip(wedge_blocks) {
        count.fetch_sub(*n, Relaxed);
    }
}

pub(crate) fn note_wedge_model_repaired() {
    WEDGE_BLOCK_COUNTS[7].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn note_wedge_model_completed() {
    WEDGE_BLOCK_COUNTS[10].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn note_deep_body_unjudged() {
    WEDGE_BLOCK_COUNTS[11].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// Count one [`WedgeBlockValidation::uncovered`]; `unjudged`: an `unvalidatable` one.
pub fn note_wedge_model_uncovered(unjudged: bool) {
    WEDGE_BLOCK_COUNTS[8].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    WEDGE_BLOCK_COUNTS[9].fetch_add(u64::from(unjudged), std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn note_wedge_block_verdict(
    v: hyper::BlockExitVerdict,
    not_star: bool,
    back_readable: bool,
) {
    use std::sync::atomic::Ordering::Relaxed;
    let bump = |i: usize| {
        WEDGE_BLOCK_COUNTS[i].fetch_add(1, Relaxed);
    };
    bump(0);
    match v {
        hyper::BlockExitVerdict::Validated => bump(1),
        hyper::BlockExitVerdict::Invalid => bump(2),
        hyper::BlockExitVerdict::Unvalidatable { truncated } => {
            bump(3);
            if truncated {
                bump(4);
            }
        }
    }
    if not_star {
        bump(5);
    }
    if back_readable {
        bump(6);
    }
}

/// #675 `RUSTDL_WEDGE_NOMINAL_PARENT_GUARD` (default ON, `=0` reverts): the wedge's pair
/// blocking refuses a block when either pair's parent (resolved through merges) carries
/// a nominal. The pair condition compares parents by subset, so a parent that is a
/// nominal (`{i3}` plus whatever it holds) let a node block a copy whose own parent was
/// not that individual, and the copy never replayed what its subtree did to it (#675:
/// `∃r2.{i3}` on `i3`'s predecessor merged a functional successor into `i3`; the blocked
/// copy's did not, and an inconsistent `ABox` read consistent). The nominal instance of
/// #661; the general subset case is still open.
///
/// The guard alone does not terminate: the wedge kept a merged node's subtree and let
/// the younger node survive, so a nominal's representative moved down to each fresh
/// `{a}` copy and no pair under it could block again. Under the same flag a merge now
/// keeps the nominal (or the older of two nominal nodes), and a blockable node merged
/// into a nominal-carrying one has its subtree pruned and its `≥` witnesses regenerated
/// (the hypertableau merge rule). Pruned nodes never block, and merged-away nodes never
/// do when the engine has nominal classes (#680: a nominal-free pool blocks with them as
/// before #676).
#[must_use]
pub fn wedge_nominal_parent_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD").is_none_or(|v| v != "0")
}

/// #754, #661: scoped parent equality in wedge pair blocking, default ON.
/// Equal children require equal parents. For strict child inclusion,
/// check direct backwards obligations. Both cases guard joint parent
/// constraints (qualified ≤1 and multi-neighbour denials). Set
/// `RUSTDL_WEDGE_EQUAL_PARENT_LABELS=0` to turn it off.
#[must_use]
pub fn wedge_equal_parent_labels_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_EQUAL_PARENT_LABELS").is_none_or(|v| v != "0")
}

/// #765. Refuse a sibling folded into the parent as a blocker for a
/// witness known to be distinct from that parent. Set
/// `RUSTDL_WEDGE_FOLDED_SIBLING=0` to restore the previous blocking rule.
#[must_use]
pub fn wedge_folded_sibling_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_FOLDED_SIBLING").is_none_or(|v| v != "0")
}

/// #376 `RUSTDL_WEDGE_NN_GUARD` (default ON, `=0` reverts): in the wedge's pair
/// blocking, a would-be blocker that stands for an individual's `≤`-witness is
/// refused. A blocked copy of it would add one more witness to that individual,
/// which can break the `≤`: with `A ⊑ ∃s⁻.{a}`, `s` functional and two distinct `A`s,
/// the second `A` was blocked by the first, `a` saw one `s`-neighbour, and
/// `consistent` said consistent. The wedge half of the SHOIQ NN-rule case; the
/// main tableau's is `RUSTDL_NOMINAL_BLOCK_GUARD` (#362).
#[must_use]
pub fn wedge_nn_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_NN_GUARD").is_none_or(|v| v != "0")
}

/// #754 `RUSTDL_WEDGE_REFIRE_ALL` (default OFF, `=1` turns it on): record a generation the
/// wedge skipped because its node was blocked, and re-fire it in the #137 net (#376's
/// loop), on every pool, not only on pools with nominals (`RUSTDL_WEDGE_NN_GUARD`). Without
/// it, a node blocked when its `∃`/`≥` fires and unblocked later (its labels, or its
/// parent's, grew past its blocker) is never expanded on a nominal-free pool, and the
/// wedge's `Sat` rests on a graph that is not a model (`late1`, `vA_min`: classify reads
/// `P`, `PM`, `Q`, `X` satisfiable, `HermiT` unsat). A re-fired node gets every event
/// incident to it (creation, labels, edges both ways); a clause rooted further away (a
/// sibling, with the head two hops off) is not woken. A recorded node still blocked (or
/// pruned) when the loop reaches it is not woken: it stays recorded for a later pass
/// (`SearchStats::refire_skipped`; s759 measured +22–34% CPU on a tail of ORE files when
/// every recorded node was re-pushed each pass). Its events are no longer re-pushed while
/// it stays blocked. On a pool with nominals the extra `is_blocked` checks can add
/// NN-guard refusals (`SearchStats::nn_guard_refusals`), which feed the #564/#620 churn
/// stop, so a deadline-free decide can stop on churn earlier (`Stalled`, sound, counted in
/// `merge_churn_stops`). The re-fire runs
/// in the #137 net only, so the flag does nothing with `RUSTDL_RESEED_VERIFY=0` or with the
/// non-incremental fixpoint (`RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`). Known gap: a skip
/// record consumed inside a branch is not restored when that branch backtracks; the net's
/// full re-seed still reaches the node, but the #667 D′ scoped net (`probe_net_scope`)
/// re-seeds only the nodes a probe changed. Default-off until the 1,920-file sweep and the
/// MISSED net (#754's scoping).
#[must_use]
pub fn wedge_refire_all_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_REFIRE_ALL").is_some_and(|v| v == "1")
}

/// #465 B `RUSTDL_WEDGE_GENERATE_LAST` (default ON, `=0` reverts): on a pool with
/// nominals, the wedge fires a Horn clause that generates (`∃` / `≥n` head) only once
/// its event worklist is empty, so a node bound to a nominal merges into the
/// nominal's node before it builds successors. Before, a fresh node built them first,
/// merged, and the merged node rebuilt them, until the deadline: `consistent` waited
/// out `RUSTDL_CONSISTENCY_FALLBACK_MS` on small consistent inputs. The wedge half of
/// #460's `RUSTDL_NOMINAL_MERGE_FIRST`.
#[must_use]
pub fn wedge_generate_last_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_GENERATE_LAST").is_none_or(|v| v != "0")
}

/// #570 `RUSTDL_WEDGE_NOMINAL_GEN_FIRST` (default ON, `=0` reverts): among the
/// generating clauses #465 B defers, those whose target is a nominal (`∃R.{a}`,
/// `≥n R.{a}`, or a class Horn clauses force into one) fire before the others. On
/// the #564 `r`-cycle each new node used to build its `r`-successor before its
/// `∃s⁻.{a}` merge folded it back, so the fixpoint churned until the merge-churn
/// guard stopped it; with the nominal generator first, the node merges and then
/// finds the nominal's successors as witnesses.
#[must_use]
pub fn wedge_nominal_gen_first_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_NOMINAL_GEN_FIRST").is_none_or(|v| v != "0")
}

/// #564 `RUSTDL_WEDGE_MERGE_CHURN_GUARD` (default ON, `=0` reverts): a wedge Horn
/// fixpoint that has built at least `MERGE_CHURN_FLOOR` (128) nodes, merged nearly all
/// of them away again, and had the NN guard refuse their blockers, stops with
/// `Stalled` instead of running on (`HyperEngine::merge_churn`). On the F+IF nominal
/// cascade with an `r`-cycle (`Q ⊑ ≥2 r.A`, `A ⊑ ∃t.B`, `B ⊑ ∃s⁻.{a}`, `B ⊑ ∃r.A`,
/// `Functional(s)`, `InverseFunctional(t)`), every new `B` builds its `r`-successor
/// before its nominal merge folds it into the first `B`, so each round leaves one
/// fresh node behind, and the NN guard rightly refuses the blocker that would stop
/// it. The graph stayed at about six live nodes while the ghosts grew without end and
/// every step got slower, so an unbounded `classify` never returned. `Stalled` is
/// never `Sat`: the caller falls back to the main tableau, which decides the probe.
#[must_use]
pub fn wedge_merge_churn_guard_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_MERGE_CHURN_GUARD").is_none_or(|v| v != "0")
}

/// #680 `RUSTDL_WEDGE_CHURN_COUNTS_PRUNES` (default ON, `=0` reverts): the #564
/// merge-churn predicate counts the nodes a #675 merge into a nominal prunes, as well as
/// NN-guard refusals, once the stretch has built 16 times the nodes it started with. With
/// the #675 nominal-parent guard on, a generate / merge into the nominal / prune cycle
/// prunes the nodes the NN guard used to refuse, so the predicate never fired and the
/// fixpoint ran to the deadline. The growth condition keeps a finite `ABox` whose
/// individuals each prune a few nodes from reading as churn. The stop returns `Stalled`,
/// never `Sat` or `Unsat`. With the #675 guard off nothing is pruned and nothing changes.
#[must_use]
pub fn wedge_churn_counts_prunes_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_CHURN_COUNTS_PRUNES").is_none_or(|v| v != "0")
}

/// #620 `RUSTDL_WEDGE_REFIRE_BOUND` (default ON, `=0` reverts): in a wedge decide
/// with no deadline, the #376 re-fire loop stops with `Stalled` when it churns as
/// the #564 guard means across its passes (counted as merge churn), or after 1,024
/// passes. The #564 guard reads one Horn fixpoint at a time, and this loop runs a
/// short one per pass: under a generation order that fires ordinary generators
/// before the nominal-target one, the r-cycle `ABox` form ran it for 13 h. A decide
/// with a deadline is not touched. `Stalled` is never `Sat`. See
/// `HyperEngine::refire_bound_hit` for what else is and is not bounded.
#[must_use]
pub fn wedge_refire_bound_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_REFIRE_BOUND").is_none_or(|v| v != "0")
}

/// #580 `RUSTDL_WEDGE_PARTITION_STALL_STOP` (default ON, `=0` reverts): in a wedge
/// decide with no deadline, a `≤n` partition enumeration stops with `Stalled` at its
/// first `Stalled` child. Such a child already rules out `Unsat`; the remaining
/// partitions could only find a `Sat`, and each leaf can open nested enumerations
/// down to the depth bound, so the #569 graph never returned without a deadline. A
/// decide with a deadline is not touched (#569's probe bounds it). `Stalled` is
/// never `Sat`.
#[must_use]
pub fn wedge_partition_stall_stop_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_PARTITION_STALL_STOP").is_none_or(|v| v != "0")
}

/// #613 part B (B1) `RUSTDL_WEDGE_LAZY_BLOCK_CHECK` (default ON, `=0` reverts): the
/// wedge's open-disjunction scan asks whether a node is blocked only when the node
/// has an open disjunction, instead of for every node first. The candidates and
/// their order are unchanged, so the choice is the same; the blocking check's
/// one-time initialisations are idempotent and read only the clauses.
#[must_use]
pub fn wedge_lazy_block_check_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_LAZY_BLOCK_CHECK").is_none_or(|v| v != "0")
}

/// #613 part B (B2) `RUSTDL_WEDGE_BLOCK_WITNESS` (default ON, `=0` reverts): the wedge
/// remembers the node that last blocked each node and re-checks it, with the full
/// blocking predicate, before scanning every candidate. Only when no nominal guard
/// and no `≤`-on-a-nominal (`nn_possible`) is in play, where the scan's outcome is a
/// pure function of the labels (a skipped scan would otherwise skip counted
/// refusals that feed the merge-churn guard). Verdict-identical: `is_blocked`
/// returns a bool and no caller reads which node blocked.
#[must_use]
pub fn wedge_block_witness_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_BLOCK_WITNESS").is_none_or(|v| v != "0")
}

/// #613 part B (B4) `RUSTDL_WEDGE_BLOCK_LABEL_INDEX` (default ON, `=0` reverts): the
/// wedge keeps, per class, the nodes that carry it, and a blocking scan over a long
/// bucket walks only the nodes carrying the blocked node's rarest label (any blocker
/// carries every label of the blocked node), in the same ascending order as the
/// bucket. The first candidate that passes is the same node, so even the blocker
/// choice is unchanged. Debug builds re-run the full scan and assert the same node.
#[must_use]
pub fn wedge_block_label_index_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_BLOCK_LABEL_INDEX").is_none_or(|v| v != "0")
}

/// #613 part B (B3) `RUSTDL_WEDGE_BLOCK_MEMO` (default ON, `=0` reverts): the wedge
/// remembers the last node found NOT blocked and answers again without a scan while
/// no node ordered before it has been written (a blocker and its parent are both
/// older than the node, and the node's own and its parent's labels growing can only
/// make it harder to block), no merge happened and no branch was restored. Same
/// gate as the witness. Verdict-identical.
#[must_use]
pub fn wedge_block_memo_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_BLOCK_MEMO").is_none_or(|v| v != "0")
}

/// #480 `RUSTDL_WEDGE_NOMINAL_DISJUNCTION_WAIT` (default ON, `=0` reverts): the wedge
/// half of #473's `RUSTDL_NOMINAL_DISJUNCTION_WAIT`. A generating clause that
/// #465 B deferred does not fire while its node carries an open disjunction with a
/// nominal disjunct (`{a} ∨ {b}`, `{a} ∨ D`). It is parked until the search picks a
/// disjunct or a Horn rule closes the disjunction. Without this, a node that is about
/// to become `a` or `b` built its successors first; the search then merged it and
/// moved them, and the moved successor did the same, until the deadline (generated
/// case 939: `consistent` waited out `RUSTDL_CONSISTENCY_FALLBACK_MS`). Needs
/// `RUSTDL_WEDGE_GENERATE_LAST`, since only a deferred clause can be parked.
#[must_use]
pub fn wedge_nominal_disjunction_wait_enabled() -> bool {
    std::env::var_os("RUSTDL_WEDGE_NOMINAL_DISJUNCTION_WAIT").is_none_or(|v| v != "0")
}

/// #355 `RUSTDL_MRV_REFUTED` (default ON, `=0` reverts): when MRV ordering is on, the
/// wedge branches first on the open disjunction with the fewest VIABLE disjuncts (live
/// and not already refuted at the binding), then the fewest live ones. Without it a
/// disjunction whose every disjunct clashes ties with a generating one (`Aryl ∨ Alkyl`)
/// and loses the first-found tie-break, and the search dives into the generator:
/// `subclass SulfoxideGroup SulfinicAcidGeneralGroup` on `ore_ont_10019` ran >300 s.
/// Reordering is FP-safe; under a budget or depth cap it can change which pairs are cut.
#[must_use]
pub fn hyper_mrv_refuted_enabled() -> bool {
    std::env::var_os("RUSTDL_MRV_REFUTED").is_none_or(|v| v != "0")
}

/// #371 `RUSTDL_MRV_GEN_LOCAL` (default ON, `=0` reverts; only matters with
/// `RUSTDL_MRV_REFUTED` on): an open disjunction whose only viable disjuncts are
/// generating (`∃`, `≥n`) keeps the viable-first rank only when the best candidate found
/// so far in the scan is at its own node (or there is none yet), and otherwise ranks by
/// live disjuncts as before #355. The scan is in node order, so this stops it from
/// jumping past a candidate at an earlier node.
/// On `ore_ont_7610` the viable-first rank picked `C ∨ ∃r.D` disjunctions with `C`
/// already refuted on ~240 nodes in a row and never got back to node 0, where the clash
/// is, so `consistent` ended `Stalled` at the depth cap instead of `Unsat` (5.2 G
/// instructions vs 0.6 G). The #355 wins keep a class disjunct and are unaffected.
/// Reordering is FP-safe; under a budget or depth cap it can change which pairs are cut.
#[must_use]
pub fn hyper_mrv_gen_local_enabled() -> bool {
    std::env::var_os("RUSTDL_MRV_GEN_LOCAL").is_none_or(|v| v != "0")
}

/// Whether the wedge's `HF4a` NN rule finds the other holder of a nominal through
/// an index instead of scanning every node (`RUSTDL_NN_INDEX`, **default ON**,
/// `=0` reverts).
///
/// The scan is O(nodes) per nominal label event. On an `ABox`-seeded graph that is
/// one node per individual, so the classify consistency probe spent ~45% of its
/// time there on `ore_ont_10073` (~28k nodes). The index returns the same node as
/// the scan: same filter, same lowest-index choice, checked against the scan by a
/// `debug_assert` on every lookup in debug builds.
#[must_use]
pub fn hyper_nn_index_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_NN_INDEX").is_none_or(|v| v != "0")
}

/// Whether a branch restore undoes the NN index by an undo log rather than
/// restoring a cloned copy (`RUSTDL_NN_UNDO_LOG`, **default ON**, `=0` reverts).
///
/// With the clone, every branch save copied the whole index, and an index first
/// built inside a branch was dropped by its restore, so the next branch paid the
/// build scan again. The log records each holder `add_label` pushes; a restore
/// pops the branch's entries and keeps an index built inside the branch, whose
/// lists are a superset of the restored holders (labels only grow along a
/// branch). Lookups answer the same either way: they filter by the current
/// labels, and debug builds check every lookup against the full scan.
#[must_use]
pub fn hyper_nn_undo_log_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_NN_UNDO_LOG").is_none_or(|v| v != "0")
}

/// Whether a branch save shares the engine's nodes copy-on-write instead of
/// deep-copying them (`RUSTDL_COW_NODES`, **default ON**, `=0` reverts).
///
/// The deep copy held every node's label lists once per live snapshot, so a deep
/// branch chain grew peak RSS linearly with depth: `ore_ont_3077` reached branch
/// level 221 over ~7,000 nodes and peaked near 1.2 GB. Shared, a snapshot costs
/// a pointer per node, and a write clones only the node it touches. Answers are
/// unchanged either way; only who owns a node's memory differs. Measured on
/// `ore_ont_3077`: peak RSS 1,498 → 157 MB. Two-arm sweep over 1,920 ORE: no answer
/// changes outside two budget-truncated ontologies (which agree at a 1 s per-pair budget),
/// and the worst serial CPU-time recheck is ×1.11 (`ore_ont_13964`, +0.14 s).
#[must_use]
pub fn hyper_cow_nodes_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_COW_NODES").is_none_or(|v| v != "0")
}

/// Whether `horn_fixpoint`'s drain loop consults the wall-clock deadline.
///
/// The loop is bounded by a `max_iters` STEP count only, so a fixpoint whose
/// events are individually expensive overruns its time budget. Measured on
/// `ore_ont_6134`: 19,906 pairs cost 100-999 ms against a 50 ms per-pair budget,
/// and a stride sweep of the sibling `enumerate_matches` probe left that bucket
/// flat, excluding the match cross-product.
///
/// Sound by reuse: it returns the same `Stalled` every caller already handles
/// from the `max_iters` branch. `Stalled` is never `Sat`, so truncating can only
/// MISS a subsumption, never manufacture one.
///
/// **Default ON since 2026-08-10** (`=0` reverts). It shipped OFF on 2026-08-08 as a
/// documented NO-GO: both gates passed but it was corpus-NEUTRAL (0 recoveries, 0
/// regressions, +0.5% wall over 1,920 ontologies), so there was no reason to pay for
/// it. What changed is not the measurement but the arrival of a CALLER that needs its
/// budget honoured — the classify consistency probe. With the flag off, that probe
/// overshoots a 100 ms budget by **66-80 s** on `ore_ont_1966` (80.28 s at 100 ms,
/// 66.34 s at 1000 ms, against a 5.48 s baseline); with it on, the same probe costs
/// **0.4-1.0 s at any budget** (5.89 s / 6.50 s). Localised by stack-sampling the
/// overshoot, which showed `owl_dl_tableau::hyper::*` — the wedge, not the main
/// tableau, correcting an earlier guess.
#[must_use]
pub fn hyper_fixpoint_deadline_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_FIXPOINT_DEADLINE").is_none_or(|v| v != "0")
}

/// Whether `horn_fixpoint` adapts how many events pass between two reads of the
/// clock (`RUSTDL_FIXPOINT_ADAPTIVE_STRIDE`, **default ON**, `=0` reverts to a
/// fixed 256).
///
/// The fixed stride bounds the deadline overshoot in EVENTS. On a large `ABox`
/// graph an event can cost 10-25 ms, so the classify consistency probe ran up to
/// ~3 s past its budget on `ore_ont_10073` (wedge build + decide 3.4-3.7 s against
/// a 1 s budget in 5 of 6 runs). The adaptive stride targets one clock read per
/// millisecond of drain work and climbs back to 256 when events are cheap.
/// Timing only: a step derives the same facts either way, and a deadline exit is
/// the same `Stalled` as before.
#[must_use]
pub fn hyper_fixpoint_adaptive_stride_enabled() -> bool {
    // Default-ON idiom (house convention): an EMPTY value enables.
    std::env::var_os("RUSTDL_FIXPOINT_ADAPTIVE_STRIDE").is_none_or(|v| v != "0")
}

/// #137 completeness net for the incremental Horn drain (`RUSTDL_RESEED_VERIFY`,
/// **default ON**; `=0` reverts). See `hyper::HyperEngine::horn_fixpoint`.
#[must_use]
pub fn reseed_verify_enabled() -> bool {
    std::env::var_os("RUSTDL_RESEED_VERIFY").is_none_or(|v| v != "0" && !v.is_empty())
}

/// Where the #137 net runs inside the wedge search (`RUSTDL_RESEED_AT_LEAF`,
/// **default ON**; `=0` reverts to re-seeding at every frame's fixpoint). ON: the
/// branching search skips the net at intermediate frames and runs it once where a
/// frame would conclude `Sat`. Missing facts can only make a branch look MORE
/// satisfiable, so deferring the net to the `Sat` point loses no verdict; it only
/// stops every branch frame from paying a full re-seed (5-7x CPU on
/// `ore_ont_4903` / `ore_ont_8911`). Intermediate frames still re-seed on an
/// exponential back-off (every frame after a recovery, doubling the gap after
/// each empty re-seed), which keeps the early pruning on searches that do have a
/// missing trigger. See `hyper::HyperEngine::solve_inner`.
#[must_use]
pub fn reseed_at_leaf_enabled() -> bool {
    std::env::var_os("RUSTDL_RESEED_AT_LEAF").is_none_or(|v| v != "0")
}

/// #486: `nominal_max_overfull` counts the live individual a neighbour entry
/// stands for. The stale entries are planted by hand (see `live_neighbour`).
#[cfg(test)]
mod nn_cascade_555 {
    use super::*;

    /// #563 lever 1: with no nominal on the trail the guard answers `None`
    /// without walking, although the pool has nominals and every level holds a
    /// `≤` that counts its parent; the first nominal label turns the walk on, and
    /// rolling it back turns it off again.
    #[test]
    fn no_walk_until_a_node_is_nominal_563() {
        let mut pool = ConceptPool::new();
        let nom_o = pool.nominal(IndividualId::new(0));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let max_t_inv = pool.max(1, Role::Inverse(T), c);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let mut xs = vec![ctx.new_node()];
        for _ in 0..50 {
            let x = ctx.new_successor(xs[xs.len() - 1], T);
            ctx.add_label(x, max_t_inv);
            xs.push(x);
        }
        for &x in &xs {
            assert_eq!(each_form(&ctx, x), None);
        }
        assert_eq!(ctx.nn_levels.get(), 0, "no nominal on the trail: no walk");
        let cp = ctx.checkpoint();
        let a = ctx.new_node();
        ctx.add_label(a, nom_o);
        assert_eq!(
            each_form(&ctx, xs[0]),
            None,
            "a nominal, but not a neighbour"
        );
        assert!(
            ctx.nn_levels.get() > 0,
            "a nominal on the trail: the walk runs"
        );
        ctx.rollback_to(cp);
        assert_eq!(
            ctx.nominal_label_at, None,
            "the rollback took the nominal off"
        );
        let before = ctx.nn_levels.get();
        assert_eq!(each_form(&ctx, xs[0]), None);
        assert_eq!(ctx.nn_levels.get(), before, "no walk after the rollback");
    }

    /// #563 lever 2: the memo outlives labels no answer reads. The shape is the
    /// issue's: a counted chain with a nominal elsewhere, and a label climbing it
    /// from the bottom, each level asking the guard after its label lands (as the
    /// generating rules do). Each level is computed about once, not once per label.
    #[test]
    fn a_label_climbing_the_chain_reuses_the_walk_563() {
        let mut pool = ConceptPool::new();
        let e = pool.atomic(ClassId::new(7));
        let (mut ctx, xs) = chain(&mut pool, 200);
        for &x in xs.iter().rev() {
            ctx.add_label(x, e);
            assert_eq!(each_form(&ctx, x), Some(false), "{x:?} is guarded");
        }
        let levels = ctx.nn_levels.get();
        assert!(
            levels <= 2 * xs.len() as u64,
            "{levels} levels for a {}-deep chain: the walk is redone per label",
            xs.len()
        );
    }

    /// #563: the labels the guard reads still drop the memo: a `≤`, a nominal
    /// and the complement of a `≤` filler.
    #[test]
    fn labels_the_guard_reads_drop_the_memo_563() {
        let mut pool = ConceptPool::new();
        let e = pool.atomic(ClassId::new(7));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let nom_p = pool.nominal(IndividualId::new(1));
        let max_e = pool.max(2, Role::Named(S), e);
        let (mut ctx, xs) = chain(&mut pool, 4);
        assert_eq!(each_form(&ctx, xs[0]), Some(false));
        let quiet = ctx.trail().nn_generation();
        ctx.add_label(xs[2], e);
        assert_eq!(
            ctx.trail().nn_generation(),
            quiet,
            "an unread label is quiet"
        );
        for (what, label) in [
            ("a ≤", max_e),
            ("a nominal", nom_p),
            ("¬C of a ≤n R.C", not_c),
        ] {
            let g = ctx.trail().nn_generation();
            ctx.add_label(xs[1], label);
            assert_ne!(
                ctx.trail().nn_generation(),
                g,
                "{what} is read by the guard"
            );
        }
        // `¬C` on x1 stops x2's `≤1 t⁻.C` counting x1, so x1 is no longer guarded
        // through it; a stale memo would still say it is.
        assert_eq!(each_form(&ctx, xs[1]), None);
    }

    /// #563 (Fable's review of #567): a rollback changes the memo's key. Without
    /// that, the answer computed while `¬C` stood at `x1` (nothing counts `x1`
    /// through `x2`'s `≤1 t⁻.C`) would survive the rollback as a stale hit, and `x0`
    /// would lose its guard: a premature block, a MISS.
    #[test]
    fn a_rollback_drops_the_memo_563() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let (mut ctx, xs) = chain(&mut pool, 4);
        let before: Vec<_> = xs.iter().map(|&x| each_form(&ctx, x)).collect();
        assert_eq!(before[0], Some(false));
        let cp = ctx.checkpoint();
        ctx.add_label(xs[1], not_c);
        assert_eq!(each_form(&ctx, xs[0]), None, "¬C at x1: x0 is not guarded");
        ctx.rollback_to(cp);
        // The fast form alone: the debug differential would catch a stale hit
        // too, and this pins the memo itself.
        let after: Vec<_> = xs
            .iter()
            .map(|&x| ctx.nominal_max_overfull_fast(x))
            .collect();
        assert_eq!(
            after, before,
            "after the rollback, the pre-checkpoint answers"
        );
    }

    /// #563 note 3: the reconfiguring setters drop the memo.
    #[test]
    fn reconfiguring_setters_drop_the_memo_563() {
        let mut pool = ConceptPool::new();
        let d = pool.atomic(ClassId::new(9));
        let not_d = pool.not(d);
        let (mut ctx, xs) = chain(&mut pool, 3);
        type Setter = fn(&mut TableauContext<'_, '_, '_>, ConceptId, ConceptId);
        let setters: [(&str, Setter); 3] = [
            ("set_complement", |ctx, d, nd| {
                ctx.set_complement(d, nd);
            }),
            ("declare_inverse_pair", |ctx, _, _| {
                ctx.declare_inverse_pair(S, T);
            }),
            ("set_dkey_ranges", |ctx, _, _| {
                ctx.set_dkey_ranges(HashMap::new());
            }),
        ];
        for (what, set) in setters {
            assert_eq!(each_form(&ctx, xs[0]), Some(false));
            assert_ne!(ctx.nn_memo.borrow().0, u64::MAX, "{what}: memo filled");
            set(&mut ctx, d, not_d);
            assert_eq!(ctx.nn_memo.borrow().0, u64::MAX, "{what} drops the memo");
        }
    }

    /// #563 item 2: the debug differential's reference is independent of the
    /// memo, so a stale entry is caught rather than agreed with.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "from-scratch")]
    fn a_stale_memo_entry_is_caught_563() {
        let mut pool = ConceptPool::new();
        let (ctx, xs) = chain(&mut pool, 3);
        assert_eq!(ctx.nominal_max_overfull(xs[0]), Some(false));
        // A stale memo, consistent with itself: every level answered "nothing
        // counts me" for the current generation. A reference reading the memo's
        // holders would agree with it.
        for &x in &xs {
            ctx.nn_memo.borrow_mut().1.insert(x, NnState::Done(None));
        }
        let _ = ctx.nominal_max_overfull(xs[0]);
    }

    const S: RoleId = RoleId::new(0);
    const T: RoleId = RoleId::new(1);

    /// `a : {o} ⊓ ≤1 s.⊤'`; a chain `x0 -t-> x1 -t-> … -t-> xk`, each `xᵢ₊₁`
    /// carrying `≤1 t⁻.⊤'` and created as `xᵢ`'s child; `a -s-> xk`. (`⊤'` is an
    /// atomic class with a registered complement no node carries.)
    fn chain(pool: &mut ConceptPool, k: usize) -> (TableauContext<'_, '_, '_>, Vec<NodeId>) {
        let nom_o = pool.nominal(IndividualId::new(0));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let max_s = pool.max(1, Role::Named(S), c);
        let max_t_inv = pool.max(1, Role::Inverse(T), c);
        let mut ctx = TableauContext::new(pool);
        ctx.set_complement(c, not_c);
        let a = ctx.new_node();
        ctx.add_label(a, nom_o);
        ctx.add_label(a, max_s);
        ctx.assign_nominal(IndividualId::new(0), a);
        let mut xs = vec![ctx.new_node()];
        for _ in 0..k {
            let x = ctx.new_successor(xs[xs.len() - 1], T);
            ctx.add_label(x, max_t_inv);
            xs.push(x);
        }
        ctx.add_edge(a, S, xs[xs.len() - 1]);
        (ctx, xs)
    }

    fn each_form(ctx: &TableauContext<'_, '_, '_>, v: NodeId) -> Option<bool> {
        let got = ctx.nominal_max_overfull_fast(v);
        assert_eq!(
            got,
            ctx.nominal_max_overfull_reference(v),
            "fast = reference"
        );
        assert_eq!(got, ctx.nominal_max_overfull(v), "fast = wrapper");
        got
    }

    /// The guard reaches every level above the nominal's witness, and only with
    /// the cascade on.
    #[test]
    fn the_guard_climbs_the_counted_chain() {
        let mut pool = ConceptPool::new();
        let (mut ctx, xs) = chain(&mut pool, 5);
        for &x in &xs {
            assert_eq!(each_form(&ctx, x), Some(false), "{x:?} is guarded");
            assert!(ctx.nn_guarded(x));
        }
        ctx.nn_cascade = false;
        ctx.nn_memo.borrow_mut().0 = u64::MAX;
        assert_eq!(
            each_form(&ctx, xs[5]),
            Some(false),
            "level 1 needs no cascade"
        );
        assert_eq!(each_form(&ctx, xs[4]), None, "off: one edge away only");
        assert_eq!(each_form(&ctx, xs[0]), None);
    }

    /// Over-full at a holder (a second `t`-predecessor of `x2`): its parent's
    /// generation defers instead, and nothing above the holder is guarded through it.
    #[test]
    fn an_over_full_holder_defers_its_parent() {
        let mut pool = ConceptPool::new();
        let (mut ctx, xs) = chain(&mut pool, 3);
        let y = ctx.new_node();
        ctx.add_edge(y, T, xs[2]);
        assert_eq!(
            each_form(&ctx, xs[1]),
            Some(true),
            "x2's ≤1 t⁻ is over-full"
        );
        assert!(ctx.defer_generation_at_overfull_nominal(xs[1]));
        assert_eq!(
            each_form(&ctx, xs[0]),
            None,
            "x1 is not guarded, so not a holder"
        );
        assert_eq!(
            each_form(&ctx, xs[3]),
            Some(false),
            "below the holder: unchanged"
        );
    }

    /// A counted neighbour that is not the holder's tree parent is not guarded
    /// through it (the cascade only climbs), and a pool without nominals answers
    /// `None` without walking.
    #[test]
    fn the_cascade_only_climbs() {
        let mut pool = ConceptPool::new();
        let (mut ctx, xs) = chain(&mut pool, 2);
        // `z -t-> x1` with `z` not `x1`'s parent: `x1`'s `≤1 t⁻` counts `z`, too.
        let z = ctx.new_node();
        ctx.add_edge(z, T, xs[1]);
        assert_eq!(each_form(&ctx, z), None, "z is not x1's parent");
        let mut plain = ConceptPool::new();
        let c = plain.atomic(ClassId::new(0));
        let not_c = plain.not(c);
        let max_t_inv = plain.max(1, Role::Inverse(T), c);
        let mut ctx = TableauContext::new(&plain);
        ctx.set_complement(c, not_c);
        let x0 = ctx.new_node();
        let x1 = ctx.new_successor(x0, T);
        ctx.add_label(x1, max_t_inv);
        assert_eq!(each_form(&ctx, x0), None, "no nominal in the pool");
    }
}

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod stale_witness_486 {
    use super::*;

    const R: RoleId = RoleId::new(0);

    /// Each form on its own, since a release build runs only `_fast` (#490 B2),
    /// then the debug wrapper.
    fn assert_each_form(
        ctx: &TableauContext<'_, '_, '_>,
        v: NodeId,
        want: Option<bool>,
        what: &str,
    ) {
        assert_eq!(
            ctx.nominal_max_overfull_fast(v),
            want,
            "{what}: the fast form"
        );
        assert_eq!(
            ctx.nominal_max_overfull_reference(v),
            want,
            "{what}: the reference"
        );
        assert_eq!(ctx.nominal_max_overfull(v), want, "{what}: the wrapper");
    }

    /// A nominal `w` holds `≤2 r.C`. Its `r`-neighbours are `v` and `y_eff` (after
    /// `y` merged into `y_eff`). A stale `(r, y)` out-edge on `w` made the count
    /// 3, an over-full `≤` with two individuals present. That lifted the guard on
    /// `v` and deferred its generation.
    #[test]
    fn a_stale_entry_does_not_over_fill_a_nominal_at_most() {
        let mut pool = ConceptPool::new();
        let o = IndividualId::new(0);
        let nom_o = pool.nominal(o);
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let at_most_two = pool.max(2, Role::Named(R), c);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        assert!(ctx.nominal_block_guard(), "default: the #362 guard is on");
        let w = ctx.new_node();
        ctx.add_label(w, nom_o);
        ctx.add_label(w, at_most_two);
        ctx.assign_nominal(o, w);
        let v = ctx.new_node();
        let (y, y_eff) = (ctx.new_node(), ctx.new_node());
        ctx.add_edge(w, R, v);
        ctx.add_edge(w, R, y);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        assert_each_form(&ctx, v, Some(false), "two individuals, ≤2");
        let n = ctx.graph_mut().node_mut(w);
        n.edges.push((R, y));
        n.edge_deps.push(DepSet::new());
        assert_each_form(&ctx, v, Some(false), "still two individuals");
        assert!(!ctx.defer_generation_at_overfull_nominal(v));
    }

    /// The outer loop resolves too: `v`'s only entry to the nominal is a stale one
    /// to a node that merged into it, and the nominal's `≤` still counts `v`.
    #[test]
    fn a_stale_entry_to_a_merged_nominal_finds_its_live_node() {
        let mut pool = ConceptPool::new();
        let o = IndividualId::new(0);
        let nom_o = pool.nominal(o);
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let at_most_one = pool.max(1, Role::Inverse(R), c);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let w = ctx.new_node();
        ctx.add_label(w, nom_o);
        ctx.add_label(w, at_most_one);
        ctx.assign_nominal(o, w);
        let w_old = ctx.new_node();
        let v = ctx.new_node();
        ctx.add_edge(v, R, w_old);
        assert!(ctx.merge_into_with_deps(w_old, w, &[]));
        // Replace `v`'s live entry with the stale one.
        let n = ctx.graph_mut().node_mut(v);
        let pos = n
            .edges
            .iter()
            .position(|&e| e == (R, w))
            .expect("the planted live out-edge");
        n.edges[pos] = (R, w_old);
        assert_each_form(&ctx, v, Some(false), "`v` counted, ≤1 met");
    }

    /// The `v` precheck resolves too: the nominal's only entry for `v` is a stale
    /// one to a node that merged into `v`. With a second live `r`-neighbour `u`,
    /// `≤1 r.C` is over-full; a raw precheck skipped the label and lost that.
    #[test]
    fn a_stale_entry_for_v_on_the_nominal_still_counts_v() {
        let mut pool = ConceptPool::new();
        let o = IndividualId::new(0);
        let nom_o = pool.nominal(o);
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let at_most_one = pool.max(1, Role::Named(R), c);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let w = ctx.new_node();
        ctx.add_label(w, nom_o);
        ctx.add_label(w, at_most_one);
        ctx.assign_nominal(o, w);
        let v_old = ctx.new_node();
        let v = ctx.new_node();
        let u = ctx.new_node();
        ctx.add_edge(w, R, v_old);
        ctx.add_edge(w, R, u);
        assert!(ctx.merge_into_with_deps(v_old, v, &[]));
        // Replace the nominal's live entry for `v` with the stale one.
        let n = ctx.graph_mut().node_mut(w);
        let pos = n
            .edges
            .iter()
            .position(|&e| e == (R, v))
            .expect("the re-anchored live out-edge");
        n.edges[pos] = (R, v_old);
        assert!(
            ctx.graph().node(v).neighbours().any(|(_, x)| x == w),
            "`v` still reaches the nominal"
        );
        assert_each_form(&ctx, v, Some(true), "`v` and `u` under ≤1");
    }
    /// A nominal `w` with `≤1 r.C` and the live `r`-neighbour `v`, ready for one
    /// more entry on `w`.
    fn nominal_at_most_one(pool: &mut ConceptPool) -> [ConceptId; 4] {
        let nom_o = pool.nominal(IndividualId::new(0));
        let c = pool.atomic(ClassId::new(0));
        let not_c = pool.not(c);
        let at_most_one = pool.max(1, Role::Named(R), c);
        [c, not_c, nom_o, at_most_one]
    }

    /// Pruned entries count nothing in the nominal guard (Fable review 3, finding
    /// 1): an entry on `w` to a pruned node, and one to a node merged into a
    /// pruned one. Each is planted in its own graph, so each branch of
    /// `live_neighbour` is pinned on its own.
    #[test]
    fn a_pruned_entry_does_not_over_fill_a_nominal_at_most() {
        let mut pool = ConceptPool::new();
        let [c, not_c, nom_o, at_most_one] = nominal_at_most_one(&mut pool);
        let o = IndividualId::new(0);
        for merged in [false, true] {
            let mut ctx = TableauContext::new(&pool);
            ctx.set_complement(c, not_c);
            let w = ctx.new_node();
            ctx.add_label(w, nom_o);
            ctx.add_label(w, at_most_one);
            ctx.assign_nominal(o, w);
            let v = ctx.new_node();
            ctx.add_edge(w, R, v);
            if merged {
                let (q, q_eff) = (ctx.new_node(), ctx.new_node());
                ctx.add_edge(w, R, q);
                assert!(ctx.merge_into_with_deps(q, q_eff, &[]));
                ctx.graph_mut().node_mut(q_eff).pruned = true;
                // Leave only the stale entry, to `q`, which resolves to the
                // pruned `q_eff`.
                let n = ctx.graph_mut().node_mut(w);
                let pos = n
                    .edges
                    .iter()
                    .position(|&e| e == (R, q_eff))
                    .expect("the re-anchored out-edge");
                n.edges[pos] = (R, q);
            } else {
                let p = ctx.new_node();
                ctx.add_edge(w, R, p);
                ctx.graph_mut().node_mut(p).pruned = true;
            }
            let what = if merged {
                "merged into a pruned node"
            } else {
                "a pruned node"
            };
            assert_each_form(&ctx, v, Some(false), what);
        }
    }

    /// The outer loop drops a pruned nominal: `v`'s only nominal neighbour was
    /// pruned, and its `≤1` over `v` and `u` no longer counts.
    #[test]
    fn a_pruned_nominal_neighbour_is_not_consulted() {
        let mut pool = ConceptPool::new();
        let [c, not_c, nom_o, at_most_one] = nominal_at_most_one(&mut pool);
        let o = IndividualId::new(0);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let w = ctx.new_node();
        ctx.add_label(w, nom_o);
        ctx.add_label(w, at_most_one);
        ctx.assign_nominal(o, w);
        let (v, u) = (ctx.new_node(), ctx.new_node());
        ctx.add_edge(w, R, v);
        ctx.add_edge(w, R, u);
        assert_each_form(&ctx, v, Some(true), "live: `v` and `u` under ≤1");
        ctx.graph_mut().node_mut(w).pruned = true;
        // The direct write bypasses the trail, so drop #555's per-generation memo.
        ctx.nn_memo.borrow_mut().0 = u64::MAX;
        assert_each_form(&ctx, v, None, "the nominal is pruned");
    }
    /// A redirected `v` is never a candidate: `_fast`'s raw precheck would
    /// match the stale entry `(r, v)` itself, so `_fast` returns `None` up
    /// front, as `_reference` does by resolving.
    #[test]
    fn a_redirected_v_is_never_a_candidate() {
        let mut pool = ConceptPool::new();
        let [c, not_c, nom_o, at_most_one] = nominal_at_most_one(&mut pool);
        let o = IndividualId::new(0);
        let mut ctx = TableauContext::new(&pool);
        ctx.set_complement(c, not_c);
        let w = ctx.new_node();
        ctx.add_label(w, nom_o);
        ctx.add_label(w, at_most_one);
        ctx.assign_nominal(o, w);
        let (v, v_eff, u) = (ctx.new_node(), ctx.new_node(), ctx.new_node());
        ctx.add_edge(w, R, v);
        ctx.add_edge(w, R, u);
        assert_each_form(&ctx, v, Some(true), "live: `v` and `u` under ≤1");
        assert!(ctx.merge_into_with_deps(v, v_eff, &[]));
        // Leave the stale `(r, v)` on `w` and on `v` the stale in-entry from `w`.
        let n = ctx.graph_mut().node_mut(w);
        let pos = n
            .edges
            .iter()
            .position(|&e| e == (R, v_eff))
            .expect("the re-anchored out-edge");
        n.edges[pos] = (R, v);
        let n = ctx.graph_mut().node_mut(v);
        n.in_edges.push((R, w));
        n.in_edge_deps.push(DepSet::new());
        assert_each_form(&ctx, v, None, "`v` merged away");
    }
}

/// #667 D' (`RUSTDL_DPRIME_SCOPED_NET`, **default ON**, `=0` reverts): inside a D' probe
/// the #137 net re-seeds only the nodes the probe changed, their neighbours and the
/// base's blocked-generation nodes, instead of the whole shared base.
#[must_use]
pub fn dprime_scoped_net_enabled() -> bool {
    std::env::var_os("RUSTDL_DPRIME_SCOPED_NET").is_none_or(|v| v != "0")
}

#[test]
fn three_integer_sets_need_a_common_value_on_one_node() {
    use owl_dl_datatypes::{CardRange, FiniteSet};
    let mut pool = ConceptPool::new();
    let keys = [0, 1, 2].map(ClassId::new);
    let [a, b, c] = keys.map(|id| pool.atomic(id));
    let mut ctx = TableauContext::new(&pool);
    ctx.set_dkey_ranges(
        keys.into_iter()
            .zip([[2, 3], [3, 4], [2, 4]])
            .map(|(key, values)| {
                (
                    key,
                    CardRange::IntSet(FiniteSet::Set(values.into_iter().collect())),
                )
            })
            .collect(),
    );
    for (x, y, z) in [(a, b, c), (b, c, a), (c, a, b)] {
        let node = ctx.new_node();
        ctx.add_label(node, x);
        ctx.add_label(node, y);
        assert!(ctx.clash_deps_at(node).is_none());
        ctx.add_label(node, z);
        assert!(ctx.integer_value_clash(node).is_some());
        assert!(ctx.clash_deps_at(node).is_some());
    }
}
