//! Hyperresolution engine — hypertableau Phases H1 (Horn) + H2
//! (disjunctive-head branching).
//!
//! See [`docs/hypertableau-scoping.md`](../../docs/hypertableau-scoping.md).
//! This is the first phase that *reasons*: it runs Horn
//! hyperresolution (DL-clauses with ≤1 head atom — no branching)
//! over a minimal class-labelled completion graph, with anywhere
//! blocking to terminate cyclic `∃`. H2 adds backtracking search
//! over disjunctive-head clauses ([`HyperEngine::decide`]): Horn
//! propagation runs to fixpoint, then an open disjunction is split
//! and each disjunct tried in turn with save/restore of the graph.
//!
//! It is **not** wired into the reasoner facade or the default
//! tableau — it's a standalone engine, validated in isolation
//! against hand-built Horn ontologies and (in a later step) the EL
//! saturation closure. The existing path is untouched.
//!
//! ## Why Horn is deterministic
//!
//! A clause `U1 ∧ … ∧ Um → V` fires only when its *whole* body
//! matches at a node (binding the central variable `x` and, if the
//! body has a role atom `R(x,y)`, a successor `y`). A single head
//! atom is then asserted with no choice — that's the
//! demand-driven, branch-free propagation that makes the ~96 %
//! Horn fragment of the corpus cheap (see
//! `docs/hypertableau-scoping.md` §H0).

use owl_dl_core::RoleHierarchy;
use owl_dl_core::clause::{Atom, DlClause, MAX_BODY_VARS, Var, X};
use owl_dl_core::ir::{ClassId, Role};
use smallvec::{SmallVec, smallvec};
use std::collections::HashMap;
use std::time::Instant;

mod block_validate;
mod unravel;
mod value_disjoint;
pub use block_validate::BlockExitVerdict;
pub use value_disjoint::ValueDisjoint;

/// A match binding: the body's non-`X` successor variables mapped to
/// graph nodes, sorted by variable. `X` is implicit (always the match
/// root), so an empty binding is a body on `X` only. Bodies are trees
/// rooted at `X` (each non-`X` var is the target of exactly one role
/// atom whose source is already bound), so a binding is one complete
/// homomorphism of the body's variable-tree into the graph.
type Binding = SmallVec<[(Var, HNode); 4]>;

// The body-variable cap `match_body` enforces. **It is NOT a work budget — it
// deletes inferences.** A body over the cap makes [`eval_order`] refuse, which
// `match_body` reports as `None`, and all three consumers then *skip the clause
// entirely*: the clause never fires. Such clauses are counted
// (`ClauseIndexes::refused_clauses`, reported as `wedge_clauses_refused`), which
// is the only signal; `incomplete` does not cover it. See
// `docs/2026-08-03-max-body-vars.md`.
//
// The cap itself is [`MAX_BODY_VARS`], defined in `owl_dl_core::clause` (#353) so
// that the clausifier, which splits over-cap bodies into named branches before
// they reach this matcher, and this matcher share one value. Since that split,
// `RUSTDL_WIDE_BODY_VARS` only affects bodies the clausifier could not split.

/// The raised cap selected by `RUSTDL_WIDE_BODY_VARS=1` (default OFF).
/// 16 is the value `docs/2026-08-03-constant-audit.md` §6 measured as
/// sufficient for every ORE ontology observed to bind the cap
/// (`ore_ont_10140` needs 12).
const WIDE_BODY_VARS: usize = 16;

/// The effective body-variable cap. `RUSTDL_WIDE_BODY_VARS=1` raises it from
/// [`MAX_BODY_VARS`] to [`WIDE_BODY_VARS`]; anything else keeps the shipped
/// default, so the flag-off path is byte-identical.
///
/// Raising the cap makes previously-dead clauses fire, so unlike the
/// early-termination budgets elsewhere in this file it **adds** derived facts
/// and hence `Unsat` verdicts — the FP direction. Enabling it requires a
/// Konclude ∪ `HermiT` adjudication of any newly-derived pair, not merely a
/// superset check.
fn max_body_vars() -> usize {
    static CAP: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        if std::env::var("RUSTDL_WIDE_BODY_VARS")
            .ok()
            .is_some_and(|v| v == "1")
        {
            WIDE_BODY_VARS
        } else {
            MAX_BODY_VARS
        }
    })
}

/// `RUSTDL_TRACE_BODY_VARS=1` prints one stderr line per clause body whose
/// shape [`eval_order`] refuses, plus one per body accepted with more than
/// [`MAX_BODY_VARS`] variables. This is the instrumentation that proves
/// whether the var cap — as opposed to one of `eval_order`'s other refusal
/// branches — is the reason a clause never fires.
fn trace_body_vars() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        std::env::var("RUSTDL_TRACE_BODY_VARS")
            .ok()
            .is_some_and(|v| v == "1")
    })
}

/// Defensive cap on the Horn-fixpoint inner loop during branching
/// search. Anywhere blocking bounds the graph, so a real fixpoint is
/// reached well under this; hitting it yields `Stalled`, not `Unsat`.
/// Recursion steps between two `Instant::now()` reads in the match
/// cross-product ([`HyperEngine::enumerate_matches`]). Coarse on purpose: a
/// per-step clock read here is a measured cost in this codebase.
const MATCH_DEADLINE_STRIDE: u64 = 4096;

/// #569: `partition_rec` calls between two `Instant::now()` reads in the `≤n`
/// partition enumeration ([`HyperEngine::partition_deadline_passed`]). Each call
/// walks `must_be_distinct` over a block or, at a leaf, merges a whole partition
/// and runs a `solve`, so a read every 64 calls costs nothing measurable.
const PARTITION_DEADLINE_STRIDE: u64 = 64;

/// Nodes between two clock reads in the open-rule scans
/// (`find_open_disjunction`, `find_open_at_most`). See
/// [`HyperEngine::open_scan_deadline_passed`].
const OPEN_SCAN_DEADLINE_STRIDE: usize = 64;

/// How many blockers the guarded path check (#661) may refuse in one attempt
/// before `horn_fixpoint` stalls it. The probe then retries without that check.
/// Needed besides the #808 scan limit, which applies only once the graph has
/// more nodes than the ontology has clauses.
const PATH_REFUSAL_LIMIT: usize = 4_096;

/// The same limit for the parent obligation check (#839). These refusals are
/// cheaper than a path walk, and 4,096 cut off proofs that 8,192 finished. A pair
/// counts again only if the blocked node has no new class since the last time.
const PARENT_REFUSAL_LIMIT: usize = 16_384;

/// Stride for the `horn_fixpoint` wall-clock probe. Most drain-loop events are
/// cheap, so the clock read must be amortized; 256 keeps the check well under 1%
/// of loop cost while bounding overshoot to ~256 events.
///
/// That bound is in EVENTS, not time. On a large `ABox` graph one event can cost
/// 10-25 ms, so 256 of them overran the classify consistency probe's budget by
/// up to ~3 s (`ore_ont_10073`). Under `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE` (default
/// ON) this is the CEILING of an adaptive stride, see
/// `HyperEngine::fixpoint_deadline_passed`.
const FIXPOINT_DEADLINE_STRIDE: usize = 256;

/// Target wall time between two clock reads in `horn_fixpoint` under
/// `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE`. A window longer than this halves the
/// stride, one shorter than an eighth of it doubles the stride.
const FIXPOINT_CHECK_TARGET: std::time::Duration = std::time::Duration::from_millis(1);
const FIXPOINT_ITERS: usize = 100_000;
/// #667 D': candidate bindings the matcher may enumerate per step of a D' step budget.
const MATCHES_PER_STEP: u64 = 64;

/// #564 merge-churn guard (`RUSTDL_WEDGE_MERGE_CHURN_GUARD`): the fewest nodes one
/// Horn fixpoint must have built before the guard may call it churn. A real fixpoint
/// that builds this many nodes keeps most of them; the churn it catches keeps none.
const MERGE_CHURN_FLOOR: usize = 128;

/// #680: the nodes, merges, NN-guard refusals and pruned nodes at the start of a
/// stretch the #564 churn predicate measures (`HyperEngine::churn_base`).
type ChurnBase = (usize, u64, u64, u64);

/// #680 `RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`: pruned nodes count towards the #564 churn
/// predicate only once a stretch has built this many times the nodes it started with.
/// Fable's `adv_N` inputs (a finite `ABox` of N individuals, each pruning a few nodes)
/// stop at about 3×; #680's S2 regenerates from 2 nodes without end.
const PRUNE_CHURN_GROWTH: u64 = 16;
/// Steps between two [`HyperEngine::merge_churn`] checks.
const MERGE_CHURN_STRIDE: usize = 256;
/// #620 `RUSTDL_WEDGE_REFIRE_BOUND`: the most #376 re-fire passes one
/// `run_reseed_net` may run in a decide with no deadline before it stops with
/// `Stalled`. See [`HyperEngine::refire_bound_hit`].
const REFIRE_PASS_CAP: usize = 1024;
/// #877: independent of the graph-size gate and the #808 scan allowance.
const REFIRE_CHECK_LIMIT: usize = 16_384;

// Allow diagnostic runs to exhaust the allowance on a small ontology.
fn refire_check_limit() -> usize {
    static LIMIT: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("RUSTDL_REFIRE_CHECK_LIMIT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(REFIRE_CHECK_LIMIT)
            .min(REFIRE_CHECK_LIMIT)
    })
}

/// Upper bound on the back-off interval for intermediate-frame #137 re-seeds
/// under `RUSTDL_RESEED_AT_LEAF` (see `HyperEngine::solve_inner`).
const RESEED_MAX_INTERVAL: u32 = 1024;

/// The back-off's starting gap: a fresh `decide` skips this many frames before
/// its first intermediate re-seed, so the many short searches of a label-cache
/// build pay about one (leaf) re-seed each. A search with a missing trigger
/// meets it at its first leaf or first scheduled re-seed and drops to every
/// frame from there.
const RESEED_INITIAL_INTERVAL: u32 = 16;

// #465: work counters for the cost pin `nn_counted_work_is_bounded_on_a_dead_edge_hub`.
// Test builds only; a release build has neither the statics nor the increments.
#[cfg(test)]
thread_local! {
    /// #620 test seam: deferred generating clauses with these indices pop only when
    /// no other one waits, so a test can run the r-cycle under the generation order
    /// that looped (ordinary generators before the nominal-target one).
    static GEN_LAST: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
    static RESOLVE_STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static COUNT_SUCC_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Node id in the hyper completion graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HNode(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GenPriority {
    First,
    Ordinary,
    Repeating,
}

/// #465 B: the deferred generating clauses, `(clause, node)`, FIFO per priority, each
/// queued at most once.
///
/// A drain re-matches the whole body at the node, so one entry covers every
/// trigger that arrived while it waited. Without the dedup, a role-body clause at
/// a node with N such edges was queued N times (one per `Event::Edge`), and each
/// drain re-enumerated all N bindings with an O(N) witness scan: N³ where the
/// eager order was N² (Fable review of #483).
///
/// #570: entries with nominal priority (a generator whose target is a nominal, see
/// [`HyperEngine::gen_first`]) wait in a queue of their own that drains before the
/// others, so a node merges into its nominal's node before it builds its other
/// successors. With scoped blocking, repeated existential steps go
/// after ordinary work so sibling consequences can reach the parent.
/// Without nominals, #876 uses the first queue for a possible return
/// through a maximum. This changes ordering only.
#[derive(Debug, Clone, Default)]
struct PendingGen {
    repeating: std::collections::VecDeque<(usize, HNode)>,
    first: std::collections::VecDeque<(usize, HNode)>,
    queue: std::collections::VecDeque<(usize, HNode)>,
    queued: std::collections::HashSet<(usize, HNode)>,
}

impl PendingGen {
    /// Queues `(ci, node)` unless it is already waiting; `false` if it was.
    fn push(&mut self, ci: usize, node: HNode, priority: GenPriority) -> bool {
        let fresh = self.queued.insert((ci, node));
        if fresh {
            match priority {
                GenPriority::First => self.first.push_back((ci, node)),
                GenPriority::Ordinary => self.queue.push_back((ci, node)),
                GenPriority::Repeating => self.repeating.push_back((ci, node)),
            }
        }
        fresh
    }

    /// The oldest entry at the highest nonempty priority. It may be queued again
    /// from here on: a trigger that arrives after this point is not covered by the
    /// coming re-match.
    fn pop_front(&mut self) -> Option<(usize, HNode)> {
        if let Some(e) = self.first.pop_front() {
            self.queued.remove(&e);
            return Some(e);
        }
        #[cfg(test)]
        {
            let at = GEN_LAST.with(|last| {
                let last = last.borrow();
                if last.is_empty() {
                    None
                } else {
                    self.queue.iter().position(|(ci, _)| !last.contains(ci))
                }
            });
            if let Some(e) = at.and_then(|i| self.queue.remove(i)) {
                self.queued.remove(&e);
                return Some(e);
            }
        }
        let e = self
            .queue
            .pop_front()
            .or_else(|| self.repeating.pop_front())?;
        self.queued.remove(&e);
        Some(e)
    }

    fn clear(&mut self) {
        self.first.clear();
        self.queue.clear();
        self.repeating.clear();
        self.queued.clear();
    }

    fn is_empty(&self) -> bool {
        self.first.is_empty() && self.queue.is_empty() && self.repeating.is_empty()
    }

    fn iter(&self) -> impl Iterator<Item = &(usize, HNode)> {
        self.first
            .iter()
            .chain(self.queue.iter())
            .chain(self.repeating.iter())
    }
}

impl HNode {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// A defined class's body decomposed for the branch-free `∃`-composition
/// back-fold ([`HyperEngine::backfold_derived`]): `name ≡ ⊓atoms ⊓ ⊓∃(role,
/// filler)`. Only conjunctive bodies with ≥1 `∃`-conjunct over a named filler
/// are represented (built in `owl-dl-reasoner`'s `build_defined_exists_bodies`);
/// see `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md` §1.2.
#[derive(Debug, Clone)]
pub struct DefinedBody {
    /// The defined name itself (`D` in `D ≡ A ⊓ ∃r.C`).
    pub name: ClassId,
    /// Atomic (named-class) conjuncts of the body (`A` above).
    pub atoms: Vec<ClassId>,
    /// `∃`-conjuncts of the body, as `(role, named filler)` pairs (`(r, C)`).
    pub exists: Vec<(Role, ClassId)>,
}

/// A set of branch *decision levels* a derivation depends on, for
/// dependency-directed backjumping. A `u128` bitset (decision levels
/// 0..128) plus an `overflow` flag: once branching exceeds 128 levels
/// the set degrades to "depends on everything" — conservative, so the
/// solver falls back to chronological backtracking rather than risking
/// an unsound backjump. Empty (`EMPTY`) is the common case: every label
/// derived before any branching depends on no decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct DepSet {
    pub(crate) bits: u128,
    pub(crate) overflow: bool,
}

impl DepSet {
    const EMPTY: DepSet = DepSet {
        bits: 0,
        overflow: false,
    };

    /// "Depends on everything" — the conservative dep-set for clashes
    /// whose precise provenance isn't tracked (merge `≠`, NN-rule).
    /// Forces chronological backtracking (no backjump past), which is
    /// always sound.
    const ALL: DepSet = DepSet {
        bits: 0,
        overflow: true,
    };

    fn singleton(level: u32) -> DepSet {
        if level < 128 {
            DepSet {
                bits: 1u128 << level,
                overflow: false,
            }
        } else {
            DepSet {
                bits: 0,
                overflow: true,
            }
        }
    }

    /// `true` if `level` is in the set — conservatively `true` on
    /// overflow (so the solver won't backjump past it).
    fn contains(self, level: u32) -> bool {
        self.overflow || (level < 128 && (self.bits & (1u128 << level)) != 0)
    }

    fn union(self, other: DepSet) -> DepSet {
        DepSet {
            bits: self.bits | other.bits,
            overflow: self.overflow || other.overflow,
        }
    }

    fn insert(self, level: u32) -> DepSet {
        self.union(DepSet::singleton(level))
    }

    /// Drop `level` from the set (used when a decision is *exhausted* —
    /// proved Unsat for all its disjuncts). No-op on overflow (keeps the
    /// conservative "depends on all" — never under-counts).
    fn remove(self, level: u32) -> DepSet {
        if self.overflow || level >= 128 {
            self
        } else {
            DepSet {
                bits: self.bits & !(1u128 << level),
                overflow: false,
            }
        }
    }

    /// Highest decision level present, or `None` if empty. `ALL` ⇒ `Some(127)`.
    pub(crate) fn highest_level(self) -> Option<u32> {
        if self.overflow {
            Some(127)
        } else if self.bits == 0 {
            None
        } else {
            Some(self.bits.ilog2())
        }
    }

    /// Number of decision levels present (bit-count; `ALL`/overflow ⇒ 0 bits set).
    pub(crate) fn count(self) -> u32 {
        self.bits.count_ones()
    }

    /// Iterate the decision levels present, ascending.
    pub(crate) fn iter_levels(self) -> impl Iterator<Item = u32> {
        (0..128u32).filter(move |&i| self.bits & (1u128 << i) != 0)
    }
}

#[derive(Debug, Default, Clone)]
struct HyperNode {
    /// #683: the nodes whose `parent` is this one (set through `set_parent`), so a prune
    /// walks its subtree without scanning every node.
    kids: Vec<HNode>,
    /// #683: the nodes merged into this one, directly or through a node merged into it,
    /// so a prune reaches their children too.
    absorbed: Vec<HNode>,
    /// #675: pruned when its parent merged into a nominal-carrying node (the
    /// hypertableau merge rule). A pruned node generates nothing and blocks nothing;
    /// its labels stay (they were derived soundly), but no edge from the survivor
    /// reaches it.
    pruned: bool,
    /// Class atoms true at this node — sorted by id, deduped. Mutate only via
    /// [`HyperNode::add`], which keeps `label_sig` in step (or recompute it).
    labels: Vec<ClassId>,
    /// 64-bit Bloom signature of `labels` (bit `c mod 64` per label), kept in step
    /// by [`HyperNode::add`]. `is_blocked` uses it to reject a candidate blocker
    /// without walking both label lists: if `L(n) ⊆ L(m)` then
    /// `sig(n) & !sig(m) == 0`, so a nonzero result proves "not a subset". Rides
    /// the whole-node-clone `Snapshot`, so backtracking restores it with the labels.
    label_sig: u64,
    /// Backjumping dependency sets, parallel to `labels` (same index):
    /// `label_deps[i]` is the set of decision levels `labels[i]`'s
    /// derivation depends on. Empty before any branching.
    label_deps: Vec<DepSet>,
    /// Fix#2 Layer B semantic-branching exclusion set (`RUSTDL_SEMANTIC_BRANCHING`):
    /// classes asserted **false** at this node because a prior sibling `⊔`
    /// disjunct on this class returned a clean `Unsat`. `(ClassId, DepSet)` sorted
    /// by `ClassId::index()`; the `DepSet` is the sibling's Unsat clash deps, which
    /// any clash the exclusion manufactures must union (superset backjump
    /// discipline). Adding an excluded class as a label is a clash (see
    /// `process_event`). Rides the whole-node-clone `Snapshot` (no `trail.rs`
    /// change); scoped to the sibling loop that added it (the parent's `restore`
    /// clears it). Empty (inert) when the flag is off. Losing an exclusion (e.g.
    /// via a merge) is a MISS, never an FP — soundness rests only on never
    /// excluding a *stalled* sibling and on the superset dep.
    excluded: Vec<(ClassId, DepSet)>,
    /// Outgoing role edges `(role, target)`.
    edges: Vec<(Role, HNode)>,
    /// Incoming role edges `(role, source)` — the reverse of `edges`,
    /// so a label added here can re-queue its predecessors (the
    /// back-propagation wake-up for semi-naive evaluation).
    preds: Vec<(Role, HNode)>,
    /// `≤n` constraints `(role, qualifier, bound)` attached to this
    /// node (H3c). Enforced by the merge rule when the node has more
    /// matching `role`-successors than `bound`.
    at_most: Vec<(Role, Option<ClassId>, u32)>,
    /// Backjumping: union of the derivation dep-sets of the `≤n` constraints
    /// in `at_most` (the `body_deps` of the clause whose `AtMost` head fired
    /// onto this node). `at_most` itself is a dep-less tuple, so without this
    /// the constraint's own provenance is invisible to `card_clash_deps` —
    /// a `≤n` derived under a decision (e.g. a role-body domain/range clause
    /// `R(x,y) → ≤n(x)`) would be missed, causing an unsound backjump
    /// (Hole C). Captured by save/restore (whole-node clone); EMPTY for a
    /// snapshot-replayed node (which carries no `at_most`).
    at_most_dep: DepSet,
    /// Backjumping: set when a `merge` redirects another node's `at_most`
    /// onto this one. The merge *causation* dep (why the two nodes coincide)
    /// is not decision-tracked, so a merge-inherited `≤n` can depend on
    /// decisions absent from `at_most_dep`. `card_clash_deps` conservatively
    /// returns `DepSet::ALL` when this is set (sound; the precise-card-deps
    /// narrowing only applies to constraints derived directly on the node).
    at_most_tainted: bool,
    /// `≥n` constraints `(role, qualifier, bound)` already *generated*
    /// at this node (`HF3a`). Fire-once tracking: the `≥n`-rule creates
    /// `n` fresh pairwise-`≠` successors exactly once per constraint, so
    /// it can't regenerate (which would loop). Part of node state, so
    /// it's captured by save/restore with the rest of the node.
    at_least_done: Vec<(Role, Option<ClassId>, u32)>,
    /// Creation order index — used by anywhere blocking ("blocked
    /// by an *earlier* node"). Equal to the node's own index here.
    order: u32,
    /// Backjumping: the decision dep-set this node was *created* under
    /// (the `∃`/`≥n` that generated it). A clause matching this node via
    /// a role atom depends on the node existing, hence on `birth_deps` —
    /// without this, domain-style `R(x,y) → D(x)` clauses under-count
    /// their deps and cause unsound backjumps. Root node: `EMPTY`.
    birth_deps: DepSet,
    /// HF2-double-blocking: the node that created this one via `∃`/`≥n`
    /// (the parent in the completion tree). `None` for the root. Set
    /// once at node creation; merge doesn't change it (the merge target
    /// retains its own parent). Used by the double-blocking condition
    /// to require the *parents'* labels match too (not just the nodes').
    parent: Option<HNode>,
    /// HF2-double-blocking: the role of the edge from `parent` to this
    /// node. `None` for the root. Set once at creation. Used by the
    /// double-blocking condition to require equal incoming-edge labels.
    parent_role: Option<Role>,
    /// Backjumping: set when an `HF4a` NN-rule merge redirected another
    /// node's labels onto this one. Like `at_most_tainted` (the merge
    /// half of Hole C), the NN-merge *causation* dep (why the two nodes
    /// coincide — the branch decision that placed the shared nominal) is
    /// not folded into the copied labels' deps, so a downstream
    /// disjointness clash on a merge-inherited label can under-report
    /// its dep-set and trigger an UNSOUND backjump past the deciding
    /// disjunct (false `Unsat`). When this is set, the `body→⊥` clash
    /// site reports `DepSet::ALL` (chronological backtracking — always
    /// sound) instead of the precise `body_deps`. Captured by
    /// save/restore (whole-node clone).
    nn_tainted: bool,
    // ── Shadow precise-dependency probe fields ──────────────────────────────
    // These fields are ONLY written/read when `HyperEngine::shadow_dep_probe`
    // is `true`. They mirror the real dep fields but NEVER collapse to
    // `DepSet::ALL` due to taints — they carry the merge causation that the
    // real path discards. Saved and restored with the node (whole-node clone).
    // Never read by the real search path.
    /// Shadow mirror of `label_deps`: one `DepSet` per label (parallel
    /// index), carrying precise causation without taint-induced collapse.
    shadow_label_deps: Vec<DepSet>,
    /// Shadow mirror of `at_most_dep`: the precise derivation dep-set of
    /// the `≤n` constraints on this node, including merge-inherited ones.
    shadow_at_most_dep: DepSet,
    /// Shadow mirror of `birth_deps`: the precise dep-set for this node's
    /// creation, including merge-causation deps folded in by NN-merges.
    shadow_birth_deps: DepSet,
    /// Precise causation of all merges this node has absorbed — the dep-set
    /// that the real path discards when it sets `at_most_tainted`/`nn_tainted`.
    shadow_merge_cause: DepSet,
}

impl HyperNode {
    /// Siblings share all parent obligations. Skip the clause scan entirely.
    fn distinct_parents(&self, blocker: &Self) -> Option<(HNode, HNode, Role)> {
        let home = self.parent?;
        let peer = blocker.parent?;
        (home != peer).then_some((home, peer, self.parent_role?))
    }

    fn has(&self, c: ClassId) -> bool {
        // Labels are sorted, but the per-node set is tiny (profiled avg
        // ~5, max ~80), so a branch-predictable linear scan with an
        // early exit on overshoot beats binary search's mispredicted
        // `select_unpredictable` here. Same result (membership).
        for l in &self.labels {
            if l.index() == c.index() {
                return true;
            }
            if l.index() > c.index() {
                return false;
            }
        }
        false
    }

    /// Insert a class label with its backjumping dep-set; returns true
    /// if newly added. On an already-present label the existing dep-set
    /// is **kept** (the "keep first" rule — narrower is sound; widening
    /// to the union would defeat backjumping when a label is re-derived
    /// along multiple branches).
    fn add(&mut self, c: ClassId, deps: DepSet) -> bool {
        match self.labels.binary_search_by_key(&c.index(), |l| l.index()) {
            Ok(_) => false,
            Err(pos) => {
                self.labels.insert(pos, c);
                self.label_deps.insert(pos, deps);
                self.label_sig |= label_bit(c);
                true
            }
        }
    }

    /// The dep-set of label `c` at this node (`EMPTY` if absent).
    fn deps_of(&self, c: ClassId) -> DepSet {
        match self.labels.binary_search_by_key(&c.index(), |l| l.index()) {
            Ok(pos) => self.label_deps[pos],
            Err(_) => DepSet::EMPTY,
        }
    }

    /// Fix#2 Layer B: the exclusion dep-set for `c` if `c` is excluded here.
    fn is_excluded(&self, c: ClassId) -> Option<DepSet> {
        self.excluded
            .binary_search_by_key(&c.index(), |(e, _)| e.index())
            .ok()
            .map(|pos| self.excluded[pos].1)
    }

    /// Fix#2 Layer B: assert `c` false at this node with the justifying dep-set.
    /// Keep-first (the first exclusion's dep is a sound, tight justification);
    /// a re-exclusion is a no-op.
    fn exclude(&mut self, c: ClassId, deps: DepSet) {
        if let Err(pos) = self
            .excluded
            .binary_search_by_key(&c.index(), |(e, _)| e.index())
        {
            self.excluded.insert(pos, (c, deps));
        }
    }
}

/// The engine's node graph: one shared, copy-on-write box per node, so a branch
/// [`Snapshot`] costs a pointer per node instead of a deep copy of every label
/// list. Measured on `ore_ont_3077` (one chain to branch level 221 over ~7,000
/// nodes) the deep copy held ~5.4 MB per live snapshot, ~1.2 GB at peak.
///
/// Reads (`Index`, [`Self::iter`]) are a plain deref: no refcount touch. Every
/// write goes through `IndexMut` / [`Self::iter_mut`], which call
/// `Rc::make_mut`: a node a live snapshot still shares is cloned whole (labels,
/// deps and `label_sig` together) before the write lands, so the snapshot never
/// sees it and `label_sig` cannot drift from the labels it summarises. Mutate
/// labels via [`HyperNode::add`] as before.
///
/// `is_blocked` scans many candidate blockers and rejects most on `order`,
/// `parent`, label count and `label_sig` alone. Behind a pointer per node those
/// reads cost a cache miss each (`ore_ont_13078`: 1.3 → 2.2 CPU-s), so the four
/// fields are mirrored in the contiguous [`NodeHdr`] array. A write marks its
/// node dirty and [`Self::sync`] refreshes dirty headers from their nodes; the
/// header readers call it first. Since every mutable path marks, a header can
/// only be read stale through a missing `sync`, which debug builds assert.
#[derive(Debug, Default)]
struct Nodes {
    v: Vec<std::rc::Rc<HyperNode>>,
    hdr: Vec<NodeHdr>,
    /// Indices written since the last [`Self::sync`]; `is_dirty` dedupes them.
    dirty: Vec<u32>,
    is_dirty: Vec<bool>,
    /// #613 part B: the lowest node index written since it was last reset to `None`
    /// (the blocking memo's validity check).
    low_water: Option<usize>,
}

/// #613 B4: the shortest candidate scan (parent-role bucket, or node count under
/// anywhere blocking) for which the blocking scan uses the label index.
const LABEL_INDEX_MIN: usize = 32;

/// The fields of a [`HyperNode`] that `is_blocked` filters on, kept contiguous.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct NodeHdr {
    order: u32,
    labels_len: u32,
    parent: Option<HNode>,
    label_sig: u64,
}

impl NodeHdr {
    fn of(n: &HyperNode) -> Self {
        Self {
            order: n.order,
            labels_len: u32::try_from(n.labels.len()).expect("label count fits u32"),
            parent: n.parent,
            label_sig: n.label_sig,
        }
    }
}

impl Nodes {
    fn len(&self) -> usize {
        self.v.len()
    }

    fn push(&mut self, n: HyperNode) {
        self.hdr.push(NodeHdr::of(&n));
        self.is_dirty.push(false);
        self.v.push(std::rc::Rc::new(n));
    }

    fn clear(&mut self) {
        self.v.clear();
        // Everything is rewritten from here: no memo survives.
        self.low_water = Some(0);
        self.hdr.clear();
        self.dirty.clear();
        self.is_dirty.clear();
    }

    fn iter(&self) -> impl Iterator<Item = &HyperNode> {
        self.v.iter().map(|n| &**n)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut HyperNode> {
        for i in 0..self.v.len() {
            self.mark(i);
        }
        self.v.iter_mut().map(std::rc::Rc::make_mut)
    }

    #[inline]
    fn mark(&mut self, i: usize) {
        if self.low_water.is_none_or(|w| i < w) {
            self.low_water = Some(i);
        }
        if !self.is_dirty[i] {
            self.is_dirty[i] = true;
            self.dirty
                .push(u32::try_from(i).expect("node index fits u32"));
        }
    }

    /// Refresh the headers of the nodes written since the last call.
    #[inline]
    fn sync(&mut self) {
        if self.dirty.is_empty() {
            return;
        }
        for i in std::mem::take(&mut self.dirty) {
            let i = i as usize;
            self.hdr[i] = NodeHdr::of(&self.v[i]);
            self.is_dirty[i] = false;
        }
    }

    /// Node `i`'s header. Call [`Self::sync`] after the last write first.
    #[inline]
    fn hdr(&self, i: usize) -> &NodeHdr {
        debug_assert!(!self.is_dirty[i], "node {i} header read before sync");
        &self.hdr[i]
    }

    /// Branch save: share every node (`cow`, `RUSTDL_COW_NODES`) or deep-copy
    /// each one (the pre-CoW cost, kept as the `=0` fallback).
    fn snapshot(&mut self, cow: bool) -> Self {
        self.sync();
        let v = if cow {
            self.v.clone()
        } else {
            self.v
                .iter()
                .map(|n| std::rc::Rc::new(HyperNode::clone(n)))
                .collect()
        };
        Self {
            v,
            hdr: self.hdr.clone(),
            dirty: Vec::new(),
            is_dirty: vec![false; self.is_dirty.len()],
            low_water: None,
        }
    }
}

impl From<Vec<HyperNode>> for Nodes {
    fn from(v: Vec<HyperNode>) -> Self {
        let mut nodes = Self::default();
        for n in v {
            nodes.push(n);
        }
        nodes
    }
}

impl std::ops::Index<usize> for Nodes {
    type Output = HyperNode;
    #[inline]
    fn index(&self, i: usize) -> &HyperNode {
        &self.v[i]
    }
}

impl std::ops::IndexMut<usize> for Nodes {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut HyperNode {
        self.mark(i);
        std::rc::Rc::make_mut(&mut self.v[i])
    }
}

/// Branch save/restore snapshot — captures every mutable engine state
/// that branching can alter, so a failed branch fully reverts.
///
/// Note: `lazy_replay_state` is intentionally NOT saved — it's a
/// read-only contract from [`HyperEngine::from_snapshot_lazy`],
/// untouched by branching.
struct Snapshot {
    nodes: Nodes,
    representative: Vec<std::cell::Cell<HNode>>,
    neq: Vec<(HNode, HNode)>,
    block_index: Option<std::collections::HashMap<Role, Vec<HNode>>>,
    /// `nn_holders`, saved with the graph so a restore drops the holders the
    /// abandoned branch added. Only with `RUSTDL_NN_UNDO_LOG=0`; otherwise
    /// `None`, and `nn_log_len` does the job.
    nn_holders: Option<Vec<Vec<HNode>>>,
    /// `nn_log.len()` at save time: a restore pops the index back to it.
    nn_log_len: usize,
    /// #613 B4: `label_index_log.len()` at save time, `None` when the label index
    /// did not exist yet (a restore then drops the index; it is rebuilt lazily).
    label_index_log_len: Option<usize>,
    /// `nn_possible` at save time.
    nn_possible: Option<bool>,
    /// Per-node sentinel-origin bits, saved alongside `nodes` so they
    /// stay in sync after restore. The `snapshot_backprop_aborted`
    /// flag on the engine is intentionally NOT saved — once back-prop
    /// into a snapshot node was observed in any branch, the verdict
    /// for the whole query should be `BackPropAborted` regardless of
    /// whether the branch that observed it succeeded.
    origin: Vec<bool>,
    /// SP1: the pending event worklist, saved/restored only when
    /// `incremental_fixpoint` is on. Empty (and never read) when off.
    worklist: Vec<Event>,
    /// #465 B: the deferred generating clauses, carried like `worklist`.
    pending_gen: PendingGen,
    /// #480: the parked generating clauses, carried like `pending_gen`.
    parked: PendingGen,
    /// [`RefusalHistory::mark`] at save time.
    parent_refused_mark: (usize, usize),
}

/// Phase 1b.5 lazy expansion state for snapshot replay. When set
/// (via [`HyperEngine::from_snapshot_lazy`]), `horn_fixpoint`'s
/// re-seed loop consults this state to skip pushing
/// `Event::Label(n, c)` for snapshot-origin nodes whose `c` is in
/// `pre_capture_labels[n]` and `c` is not in `new_trigger_atoms`.
///
/// Soundness: pre-captured labels' effects are already realized
/// in the snapshot's saturated state (snapshot was captured at
/// `HyperResult::Sat`); new clauses appended at replay only trigger
/// on body atoms in `new_trigger_atoms`. Skipping re-seed for the
/// intersection is sound by construction. See spec §4.1 + Phase 1b.5
/// plan's soundness contract.
///
/// `None` means full-re-run mode (Phase 1b first-cut behavior; the
/// existing `from_snapshot` constructor leaves this `None`).
struct LazyReplayState {
    /// Per-node immutable labels at snapshot capture. Parallel to
    /// `HyperEngine.nodes` (indexed by `HNode.index()`). Snapshot-
    /// origin nodes have populated entries cloned from the snapshot;
    /// non-snapshot nodes (created during decide via `new_node`)
    /// have entries beyond this `Vec`'s length, which the guard's
    /// `pre_capture_labels.get(idx)` branch naturally handles
    /// (returns `None` → "not pre-captured" → seed normally).
    pre_capture_labels: Vec<Vec<ClassId>>,
    /// Body-atom class ids of every clause appended at replay (the
    /// caller's `neg_sup_clauses`). `std::collections::HashSet` for
    /// constant-time lookup in the re-seed loop. Constructed by
    /// `replay_with_neg_sup` (Task 3) from the new clauses' body
    /// `Atom::Class` entries.
    new_trigger_atoms: std::collections::HashSet<u32>,
}

/// Pre-resolved `ABox` seed for [`HyperEngine::new_seeded`] — the
/// multi-node graph an `ABox`-consistency check starts from.
///
/// **Soundness contract** (this is the false-`Unsat` surface): every
/// field must hold only what the `ABox` genuinely *asserts* / entails.
/// Over-seeding (a spurious label, a wrong merge, a phantom edge) can
/// fire a disjointness / cardinality clause that no model violates,
/// yielding a false `Unsat` = false-inconsistent = catastrophic. The
/// caller (`owl_dl_reasoner`) populates this from asserted `ABox`
/// axioms only:
/// - `num_individuals` — one node per individual is created, node `i`
///   for individual index `i`. Each is seeded with its nominal class
///   `nominal_base + i` (so the NN-rule + `DifferentIndividuals`
///   disjointness clauses fire on it). `nominal_base` is the engine's
///   nominal range start (= `num_classes`), so the labels coincide
///   with the clause set's nominal ids by construction.
/// - `property_assertions` — asserted `ObjectPropertyAssertion` edges,
///   role-polarity already normalised to forward by the caller.
/// - `same_pairs` — asserted `SameIndividual` pairs (merged). NEVER
///   inferred equivalence.
///
/// `ClassAssertion`s are **not** seeded here: the caller encodes each
/// as a `{a} ⊑ C` GCI in the clause set (exact equivalence), so the
/// class assertion fires via the seeded nominal label. Likewise
/// `DifferentIndividuals` lives in the clause set as `{a}⊓{b}⊑⊥`
/// disjointness — never as engine `neq` (double-seed hazard).
#[derive(Debug, Clone, Default)]
pub struct AboxSeed {
    /// Number of individuals — one graph node is created per index
    /// `0..num_individuals`.
    pub num_individuals: u32,
    /// Nominal class range start (the clausifier's `nominal_base`,
    /// equal to `num_classes`). Node `i` is labelled
    /// `ClassId::new(nominal_base + i)`.
    pub nominal_base: u32,
    /// Asserted `(from_index, role, to_index)` object-property edges.
    pub property_assertions: Vec<(u32, Role, u32)>,
    /// Asserted `(a_index, b_index)` `SameIndividual` merges.
    pub same_pairs: Vec<(u32, u32)>,
}

/// Outcome of a Horn hyperresolution run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HyperResult {
    /// A clash-free completion exists (the root concept is
    /// satisfiable in the Horn fragment).
    Sat,
    /// A `body → ⊥` clause fired — the root concept is unsat.
    Unsat,
    /// The iteration cap was hit (defensive; shouldn't happen on
    /// well-formed Horn input thanks to anywhere blocking).
    Stalled,
}

/// A snapshot of a `DepSet`'s information for diagnostic reporting.
/// Produced by the shadow precise-dependency probe (`RUSTDL_SHADOW_DEP_PROBE`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DepSetSnapshot {
    /// The highest decision level present, or `None` if the set is empty.
    /// `Some(127)` indicates an overflow (`ALL`) set.
    pub highest: Option<u32>,
    /// Number of distinct decision levels set (bit-count; `ALL`/overflow ⇒ 0).
    pub count: u32,
    /// The decision levels present, in ascending order.
    pub levels: Vec<u32>,
}

/// One recorded clash from the shadow precise-dependency probe
/// (`RUSTDL_SHADOW_DEP_PROBE`). Contains both the real (possibly collapsed
/// to `ALL`) dep-set and the shadow (precise, never collapses to `ALL`)
/// dep-set computed for the same clash. Comparing the two reveals whether
/// the `at_most_tainted`/`nn_tainted` path discards genuinely useful precision.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClashRecord {
    /// The branching depth at which the clash occurred.
    pub branch_depth: u32,
    /// The real dep-set snapshot (as reported by the engine's live path —
    /// may be `ALL` when taints are set).
    pub real: DepSetSnapshot,
    /// The shadow dep-set snapshot (precise over-set, never collapses to `ALL`
    /// due to taints — carries the merge causation the live path discards).
    pub shadow: DepSetSnapshot,
    /// Stable order-independent hash of the clashing node's label-set (for
    /// reusability / revisit measures in later analysis tasks).
    pub clash_label_key: u64,
}

impl DepSetSnapshot {
    fn from_dep_set(d: DepSet) -> Self {
        Self {
            highest: d.highest_level(),
            count: d.count(),
            levels: d.iter_levels().collect(),
        }
    }
}

/// Per-run search instrumentation, read after [`HyperEngine::decide`]
/// to interpret a wall measurement: a `Sat` reached with
/// `branches_taken == 0` was decided by pure Horn propagation and
/// says nothing about hypertableau branching (see
/// `docs/hypertableau-scoping.md` §H2b).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Independent observations, several can hold in one search.
pub struct SearchStats {
    /// This attempt stopped at a wall-clock deadline (#872). A depth,
    /// step or divergence stop alone does not set this flag.
    pub deadline_cut: bool,
    /// #675: blocks refused because a pair parent carries a nominal.
    pub nominal_parent_refusals: u64,
    /// #680 N2′: pair-blocking scans skipped whole because the blocked node's own parent
    /// carries a nominal, so every candidate would be refused (counted per scan, not per
    /// candidate; `nominal_parent_refusals` counts only the candidates a scan walks).
    pub nominal_parent_scan_skips: u64,
    /// #675: nodes pruned by merges into a nominal-carrying node (#683: counted per
    /// node, including the children of nodes merged into the pruned subtree).
    pub pruned_subtrees: u64,
    /// #683: extra #137 net passes run because the previous pass pruned something.
    pub prune_net_rounds: u64,
    /// #683: net loops that hit their round cap and returned `Stalled`.
    pub prune_net_caps: u64,
    /// #683: outermost `Sat`s refused (`Stalled`) because a live node's parent was
    /// pruned (an orphan) or an `∃` / `≥` head had no witness; detect only.
    pub prune_backstop_stalls: u64,
    /// #675: `Sat` verdicts not taken because a live node still linked to a pruned one.
    pub pruned_link_stalls: u64,
    /// #675: link strips after a merge that pruned something (#683: each visits only
    /// the pruned nodes' neighbours, counted in `strip_visits`).
    pub strip_scans: u64,
    /// #683: nodes visited by link strips (#680's N2′ chain: about the pruned count,
    /// not the node count per merge).
    pub strip_visits: u64,
    /// #754 `RUSTDL_WEDGE_REFIRE_ALL`: recorded blocked-generation skips the #376 re-fire
    /// loop woke (the node is no longer blocked, so its incident events were re-pushed).
    pub refire_done: u64,
    /// #754: recorded skips the re-fire loop passed over because the node is still
    /// blocked (or pruned). They stay recorded for a later pass; re-pushing their events
    /// only re-skipped the generation, and was most of the flag's cost (s759).
    pub refire_skipped: u64,
    /// Disjuncts asserted across the whole search (decisions made).
    pub branches_taken: u64,
    /// #533: NOT set by `decide`. Classify's wedge cache sets it after a `Sat` when
    /// the completion touches a nominal while some `ABox` fact was not given to the
    /// engine ([`HyperEngine::live_node_labelled_in`]), so the model may not be a
    /// model of the full `KB`.
    pub abox_blind: bool,
    /// #896: the `Sat` graph was found not to be a model, under
    /// `RUSTDL_WEDGE_DISTRUST_INVALID` (set by the reasoner; `false` with the flag off).
    pub invalid_model: bool,
    /// #896: that graph touches something the clauses leave out, under
    /// `RUSTDL_WEDGE_DISTRUST_GAPS` (set by the reasoner).
    pub uncovered_model: bool,
    /// #667 D': the blind model touches an individual with `ABox` facts (set by the
    /// reasoner alongside `abox_blind`). Only such a model can change on the full `ABox`.
    pub dprime_relevant: bool,
    /// #137: times the completeness net's re-seed recovered work the
    /// incremental delta drain had left undone. **Nonzero means a rule premise
    /// can arrive without a trigger** — the verdict is still correct (the net
    /// recovers it) but the missing trigger is a real bug worth locating.
    /// `RUSTDL_RESEED_PROBE=1` prints each occurrence.
    pub reseed_recovered: u64,
    /// #509: times a net re-seed turned the incremental drain's `Sat` into
    /// `Unsat` WITHOUT changing the graph, the case `reseed_recovered` cannot
    /// see. A refused merge (two `≠` nodes under a `≤1`) changes nothing it
    /// fingerprints, so before #509 a disjunct's dropped `≤1` clash was
    /// recovered here silently. Reporting only; the verdict is the same either
    /// way. `RUSTDL_RESEED_PROBE=1` prints each occurrence.
    pub reseed_clash_only: u64,
    /// #509: chosen `⊔` disjuncts refuted on application, because asserting
    /// them clashed at once (a `≤1` disjunct whose inline merge is refused by
    /// a `≠`). The branch is refuted without searching below it.
    pub head_clash_refutations: u64,
    /// Of `branches_taken`, those from the ⊔ disjunction rule
    /// (`find_open_disjunction`). Split out from `≤n` merge branches so
    /// search-quality work can tell which branch kind dominates a stall.
    pub disj_branches: u64,
    /// Of `branches_taken`, those from the `≤n` merge rule
    /// (`find_open_at_most`).
    pub merge_branches: u64,
    /// #569: times the `≤n` partition enumeration was cut by the deadline
    /// (`partition_deadline_passed` latching). At most one per decide.
    pub partition_deadline_cuts: u64,
    /// #580: `≤n` partition enumerations of a decide with no deadline that stopped
    /// at a `Stalled` child (`RUSTDL_WEDGE_PARTITION_STALL_STOP`), one per
    /// enumeration level. The verdict was `Stalled`.
    pub partition_stall_stops: u64,
    /// Failed branches whose graph was restored (`Unsat`/`Stalled`).
    pub restores: u64,
    /// Deepest branch nesting reached (0 ⇒ no branching).
    pub max_branch_depth: u32,
    /// `match_body` calls — every (clause × node) match attempt in the
    /// Horn fixpoint. Profiling counter for the search-quality work.
    pub match_attempts: u64,
    /// `self.nodes` clones (one per branch decision). Profiling
    /// counter: the save/restore cost the trail would remove.
    pub node_clones: u64,
    /// #465 B: generating clause firings deferred to an empty worklist.
    pub gen_deferred: u64,
    /// #465 B: deferred generating clauses fired from `pending_gen`.
    pub gen_drained: u64,
    /// #480: deferred generating clauses parked because their node awaited an
    /// open nominal disjunction.
    pub gen_parked: u64,
    /// #480: parked clauses moved back to `pending_gen` by the fixpoint's re-test
    /// (the disjunction closed, the node merged or became blocked).
    pub gen_unparked: u64,
    /// #480: predicate evaluations in the fixpoint's re-test of parked clauses.
    pub park_retests: u64,
    /// #480: times the leaf found a parked clause and fell back to #465 B's order
    /// for the rest of the decide. With the predicate a sub-case of
    /// `find_open_disjunction`, this stays 0; anything else is a finding.
    pub park_leaf_fallback: u64,
    /// `horn_fixpoint` worklist drains (one per call) across the search.
    pub fixpoint_passes: u64,
    /// `is_blocked` invocations. HF2 double-blocking profiling: if this
    /// dwarfs `match_attempts`, the blocking check is the bottleneck.
    pub is_blocked_calls: u64,
    /// Times `is_blocked` actually returned `true` (a node was blocked).
    /// `blocks_fired == 0` with large `is_blocked_calls` means blocking
    /// never caps the completion — the model grows unbounded until a
    /// deadline/stall (the pizza/SIO convergence problem).
    pub blocks_fired: u64,
    /// #613 part B (B2): `is_blocked` answered `true` from the witness cache.
    pub block_witness_hits: u64,
    /// #613 part B (B3): `is_blocked` answered `false` from the memo.
    pub block_memo_hits: u64,
    /// #376: would-be blocks checked by the nominal-witness guard.
    pub nn_guard_checks: u64,
    /// #376: would-be blocks the nominal-witness guard refused.
    pub nn_guard_refusals: u64,
    /// Times `is_blocked` was called on a non-root node (had a parent,
    /// so was *eligible* to be blocked). The meaningful denominator for
    /// `blocks_fired` (root calls can never block).
    pub block_eligible: u64,
    /// Label-vector equality / subset comparisons inside `is_blocked`.
    /// The expensive per-call cost (linear in label-set size).
    pub block_compares: u64,
    /// Times the lookahead was called (incremented once per disjunct
    /// candidate when `sat_lookahead` is `Some`).
    pub lookahead_calls: u64,
    /// Disjuncts proved dead by the lookahead and dropped.
    pub lookahead_dropped: u64,
    /// Times the lookahead reduced a ⊔ to a single forced disjunct.
    pub lookahead_forced_single: u64,
    /// Per-clash records from the shadow precise-dependency probe
    /// (`RUSTDL_SHADOW_DEP_PROBE`). Empty unless the probe is enabled via
    /// [`HyperEngine::with_shadow_dep_probe`]. Each entry carries the real
    /// vs shadow dep-sets at the moment of a clash, enabling post-run
    /// analysis of how much precision the taint paths discard.
    pub clash_records: Vec<ClashRecord>,
    /// Fix#2 Layer A (`RUSTDL_SEMANTIC_BRANCHING`): disjuncts dropped at the `⊔`
    /// decision because a told-disjoint class was already on the (resolved)
    /// node — the disjunct would clash on the very next `horn_fixpoint` pass.
    pub semantic_prunes: u64,
    /// Fix#2 Layer A: times a `⊔` decision collapsed to a single live disjunct
    /// after pruning and was unit-forced (asserted without a decision level).
    pub semantic_unit_forces: u64,
    /// #371: MRV candidates whose refutation checks stopped early because they could
    /// no longer beat the best key. The pick is the same either way; this only shows
    /// that the early stop ran.
    pub mrv_bail_skips: u64,
    /// #128 head-present skip: `fire_clause` calls short-circuited because the
    /// single head atom `Class(c, X)` was already on the node. **Non-vacuity signal
    /// for the identity test**: if this is 0 on a fixture, the skip never fired
    /// there, so an on/off comparison on that fixture proves nothing.
    pub head_present_skips: u64,
    /// Fix#2 Layer B: classes excluded (asserted false) after a sibling `⊔`
    /// disjunct returned a clean `Unsat`. Non-vacuity signal for the FP gate:
    /// if this is 0 on a fixture, Layer B did not fire there.
    pub semantic_exclusions: u64,
    /// Bound-the-tail: set `true` when the adaptive-budget `is_diverging`
    /// early-cut fired (the search thrashed at saturated depth), so the caller
    /// can distinguish a *divergence*-`Stalled` from a plain deadline-`Stalled`
    /// and skip a main-tableau fallthrough that would re-thrash the same pair.
    pub diverged: bool,
    /// #564: a Horn fixpoint stopped on the merge-churn guard
    /// (`RUSTDL_WEDGE_MERGE_CHURN_GUARD`): it had built `MERGE_CHURN_FLOOR` nodes,
    /// merged nearly all of them away and had their blockers refused by the NN guard
    /// (see `HyperEngine::merge_churn`). Since #620 this also counts a #376 re-fire
    /// loop of a deadline-free decide that churned the same way across its passes
    /// (`HyperEngine::refire_bound_hit`). The verdict was `Stalled`.
    pub merge_churn_stops: u64,
    /// #620: a #376 re-fire loop of a deadline-free decide ran [`REFIRE_PASS_CAP`]
    /// passes without churning (`HyperEngine::refire_bound_hit`). The verdict was
    /// `Stalled`. Also counts exhaustion of the independent #877 recheck allowance.
    pub refire_cap_stops: u64,
    /// `solve_at_most` partition-exhaustion probe (`RUSTDL_AT_MOST_EXHAUST_PROBE`,
    /// read-only / verdict-preserving): count of exhaustion clashes where the real
    /// narrowing candidate `card_clash_deps(node,succs) ∪ ⋃child_clash_deps` was
    /// computed (real `clash_deps` still `DepSet::ALL`).
    pub at_most_exhaust_total: u64,
    /// Of `at_most_exhaust_total`, those whose candidate dep is **bounded**
    /// (`!overflow`) — i.e. sub-`ALL`, so backjumping would have room to prune.
    /// `bounded == 0` ⇒ the site is a genuine structural `ALL` (wine frontier).
    pub at_most_exhaust_bounded: u64,
    /// Sum of `bits.count_ones()` over the bounded candidates — the mean decision
    /// count the narrowed clash would depend on (compare to `max_branch_depth`).
    pub at_most_exhaust_popcount_sum: u64,
    /// Of `at_most_exhaust_total`, those whose `card_clash_deps(node,succs)` ALONE
    /// (before the child-dep union) is bounded — disambiguates a local structural
    /// `ALL` (own-succ/≠/taint guard trips) from a Hole-A deeper-failure `ALL`.
    pub at_most_exhaust_local_bounded: u64,
    /// Guard attribution for a local `ALL` (which `card_clash_deps` early-return
    /// fired): `≤n` merge-inherited (`at_most_tainted`).
    pub at_most_exhaust_guard_taint: u64,
    /// Guard attribution: own-successor guard (`succ.parent != Some(p)` — an
    /// inverse-induced / merge-redirected successor; "Hole B").
    pub at_most_exhaust_guard_ownsucc: u64,
    /// Guard attribution: `≠`-only distinctness (`are_neq && !labels_disjoint`).
    pub at_most_exhaust_guard_neq: u64,
    /// Guard attribution: no early guard tripped — `over` itself overflowed (a
    /// component `birth`/`at_most`/`label` dep is already `ALL`, e.g. depth ≥128).
    pub at_most_exhaust_guard_over: u64,
    /// `≠`-provenance probe: of `at_most_exhaust_total`, those whose OPTIMISTIC
    /// candidate `card_clash_over_ignore_neq(node,succs) ∪ ⋃child_clash_deps`
    /// (bypassing the `≠`-guard) is bounded — the lower bound on backjump room.
    pub at_most_exhaust_opt_bounded: u64,
    /// Sum of `bits.count_ones()` over the opt-bounded candidates.
    pub at_most_exhaust_opt_popsum: u64,
    /// Sum of `current_branch_level` at the opt-bounded clashes — the decision
    /// depth to compare popcount against (`popcount << depth` ⇒ real backjump room).
    pub at_most_exhaust_opt_level_sum: u64,
}

/// #686: [`HyperEngine::nn_counted`]'s working set. `slot[node] = (epoch, region
/// index)` marks region membership without clearing between calls.
#[derive(Debug, Default)]
struct NnScratch {
    epoch: u32,
    slot: Vec<(u32, u32)>,
    region: Vec<HNode>,
    rev: Vec<Vec<(u32, Role, bool)>>,
    counted: Vec<bool>,
    newly: Vec<u32>,
    stack: Vec<u32>,
}

/// The hyperresolution engine. Holds the completion graph and the
/// clause set (borrowed), plus per-run search instrumentation.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent opt-in feature flags (double_blocking, precise_card_deps, \
              mrv_ordering, mrv_refuted, nn_taint_disabled, shadow_dep_probe, incremental_fixpoint, \
              semantic_branching) — orthogonal toggles, not a state enum"
)]
pub struct HyperEngine<'c> {
    /// #686: [`Self::nn_counted`]'s buffers, reused across calls (it runs once per
    /// would-be blocker, over a million times on some `ABox`es).
    nn_scratch: std::cell::RefCell<NnScratch>,
    clauses: &'c [DlClause],
    /// Per-pair clauses appended AFTER `clauses` (logical clause ids
    /// `clauses.len()..`). Empty for every constructor except
    /// [`Self::new_with_prebuilt_extras`] — the classify subsumption
    /// oracle's amortized path, which shares the base clause slice
    /// across pairs instead of cloning it. [`Self::clause`] branch-routes
    /// `ci` between the two slices.
    extra_clauses: &'c [DlClause],
    /// Pairwise class disjointness `(a, b)` (`a.index() < b.index()`),
    /// extracted once at construction from ⊥-headed two-`Class`-atom
    /// clauses. Read-only (never mutated during search); drives the `≤n`
    /// cardinality clash pre-check (two successors carrying disjoint
    /// labels can never be merged). Stored as `Arc` so
    /// `HyperCache::classify_labels` probes can share the pre-built
    /// set via an O(1) reference-count bump instead of an O(N) clone.
    disjoint_pairs: std::sync::Arc<DisjointPairs>,
    /// More pairwise disjointness, from values on functional roles, and the clause id
    /// before which it fires ([`Self::with_value_disjoint`]).
    value_disjoint: Option<(std::sync::Arc<ValueDisjoint>, usize)>,
    /// #915: which nodes are data values ([`Self::with_value_sort`]).
    value_sort: std::sync::Arc<owl_dl_core::ValueSort>,
    nodes: Nodes,
    stats: SearchStats,
    init_depth: usize,
    deadline: Option<Instant>,
    /// Deadline expiry seen inside the match enumeration. `enumerate_matches`
    /// takes `&self`, hence the `Cell`. **Load-bearing:** `horn_fixpoint` must
    /// consult this BEFORE returning `Sat`, or a truncated enumeration surfaces
    /// as a trusted `Sat` — FP-safe but silently incomplete, which this codebase
    /// treats as worse than a DNF.
    match_deadline_hit: std::cell::Cell<bool>,
    // Match scans borrow &self. Their existing stop bit also covers a
    // step cap, so keep the clock signal separate.
    match_clock_cut: std::cell::Cell<bool>,
    /// Stride counter for the match-enumeration deadline probe.
    match_steps: std::cell::Cell<u64>,
    /// #569: stride counter for the `≤n` partition-enumeration deadline probe.
    partition_steps: u64,
    /// #569: latched once that probe sees the deadline passed, so every
    /// enclosing `partition_rec` frame returns at once.
    partition_deadline_hit: bool,
    /// #580 `RUSTDL_WEDGE_PARTITION_STALL_STOP`: with no deadline, a `Stalled`
    /// partition leaf ends its enumeration. See [`Self::partition_rec`].
    partition_stall_stop: bool,
    /// Trigger indexes routing derivation events to the clauses they
    /// newly enable (see [`ClauseIndexes`]). Read-only after construction
    /// (never mutated during search). Stored as `Arc` so
    /// `HyperCache::classify_labels` probes can share the pre-built
    /// indexes via an O(1) reference-count bump instead of an O(N) clone.
    indexes: std::sync::Arc<ClauseIndexes>,
    /// Sparse trigger/match-plan delta for `extra_clauses` (see
    /// [`ClauseIndexDelta`]). Default-empty everywhere except the
    /// amortized classify path; every `indexes` consultation also
    /// consults this (base first, delta second — the combined view
    /// equals a full rebuild over `clauses ++ extra_clauses`).
    extra_indexes: ClauseIndexDelta,
    /// Semi-naive worklist of derivation *events* (LIFO). Each event
    /// fires only the clauses it newly enables (not all of a node's
    /// clauses), which is what prunes the re-fire cost. See
    /// `docs/hypertableau-seminaive-scoping.md`.
    worklist: Vec<Event>,
    /// Union-find over nodes for the `≤n` merge rule (H3c): when node
    /// `j` is merged into `i`, `representative[j] = i`. Identity for
    /// un-merged nodes. Resolve role-successors through this when
    /// counting/following edges so a merged node is seen once.
    ///
    /// A `Cell` so that [`Self::resolve`] can halve paths through `&self` (#465).
    /// Compression only shortens a chain; every `resolve` result, and whether a node
    /// is merged (`representative[i] != i`), is unchanged.
    representative: Vec<std::cell::Cell<HNode>>,
    /// HF2 role hierarchy: an `R`-edge satisfies an `S`-atom when
    /// `R ⊑* S`. Unlike inverse pairs (an equivalence, canonicalized in
    /// the clausifier), `⊑` is one-way, so it must be consulted at match
    /// time. `None` ⇒ reflexive only (every role subsumes just itself),
    /// the pre-HF2 behaviour.
    sub_roles: Option<RoleHierarchy>,
    /// `HF3a` node inequalities `x ≠ y`. Stored as resolved pairs at
    /// insert time; queried through `resolve` so merges keep the
    /// relation correct without rewriting. The `≥n`-rule marks its
    /// generated successors pairwise `≠`; the `≤n` merge rule refuses
    /// to merge a `≠` pair (a forced such merge is a clash — what makes
    /// `≥2 ⊓ ≤1` unsat). Captured by save/restore.
    neq: Vec<(HNode, HNode)>,
    /// HF2-double-blocking flag (opt-in via [`with_double_blocking`]).
    /// Match the incoming role and check both child and parent labels.
    /// The default inclusion tests are weaker than pairwise equality
    /// (Motik/Shearer/Horrocks 2009 §3.4). See #661 and #754.
    double_blocking: bool,
    /// `RUSTDL_WEDGE_NOMINAL_BLOCK_GUARD` (#361): see `is_blocked`. Cleared at the
    /// first blocking check when no nominal is visible.
    nominal_guard: bool,
    /// #675 `RUSTDL_WEDGE_NOMINAL_PARENT_GUARD`, cached: refuse a block under a nominal
    /// parent, and prune on a merge into a nominal (see `merge_with_cause`).
    nominal_parent_guard: bool,
    /// #765 `RUSTDL_WEDGE_FOLDED_SIBLING` (default ON): reject a sibling
    /// folded into the parent as a blocker for a distinct witness.
    folded_sibling_guard: bool,
    /// #754: scope parent equality in all three pair-block checks.
    equal_parent_labels: bool,
    // None disables this guard for a retry. Each cell also records
    // refusals on cached witnesses checked through &self.
    joint_refused: Option<std::cell::Cell<bool>>,
    /// Candidates the guarded path check refused in this attempt, over
    /// scans, cached witnesses and branches (see [`PATH_REFUSAL_LIMIT`]).
    path_refused: Option<std::cell::Cell<usize>>,
    /// The droppable checks this engine runs with.
    block_guards: BlockGuards,
    /// The same for the parent obligation check (see [`PARENT_REFUSAL_LIMIT`]).
    parent_refused: Option<std::cell::Cell<usize>>,
    /// How many classes a node had when the parent check last refused it this
    /// blocker. If it has more now, the refusal led to progress and is not counted
    /// again: a finite expansion must not reach the limit by rescanning.
    /// It follows the graph on a restore; the count does not.
    parent_refused_at: std::cell::RefCell<RefusalHistory>,
    /// A debug shadow scan is running: record no parent refusal.
    shadow_scan: bool,
    /// See [`Self::dropped_time`].
    dropped_time: std::time::Duration,
    /// #661: remember a backwards obligation seen by a real blocking
    /// scan. Later labels can erase it. Conservative across backtracking
    /// within one decision, never used to decide a block or infer a clash.
    saw_backwards_obligation: bool,
    /// Failed scans with a parent mismatch or joint reader refusal this decision.
    refused_parent_scans: usize,
    /// Rechecks have their own per-attempt limit. Never refund on restore.
    refire_checks: usize,
    refire_cut: bool,
    skip_parent_rechecks: bool,
    /// Failed scans on which the parent obligation guard itself refused.
    parent_driven_scans: usize,
    /// A parent-dominated #808 cut survives restore, as do the scan counts.
    parent_scan_stalled: bool,
    /// Shared by all descendants of one remaining alternative (#868).
    sibling_steps: Option<usize>,
    // Opt-in only on the fresh, deadline-bounded consistency retry.
    branch_scan_retry: bool,
    branch_scan_cut: bool,
    /// #661 `RUSTDL_WEDGE_BLOCK_VALIDATE` (default OFF), cached: check the pair blocks at
    /// every top-level `Sat` and count the verdict ([`crate::wedge_block_validation`]).
    /// Diagnostic only: it decides nothing (its cost can move a deadline cut).
    block_validate: bool,
    /// #896 `RUSTDL_WEDGE_DISTRUST_INVALID=2` (default OFF): where the block check has no
    /// answer, walk the unravelling ([`unravel`]). Set by the caller, which acts on the
    /// verdict ([`Self::enable_unravelling_check`]).
    check_unravelling: bool,
    /// #892 `RUSTDL_WEDGE_DEEP_BODIES`: judge a `Sat` beside a clause whose body reads two or
    /// more steps, too, and make its graph a model where that takes only labels
    /// ([`Self::judge_deep_bodies`]).
    judge_deep: Option<OutOfTime>,
    /// This graph has labels that were added to make it a model and need not be entailed.
    completed: bool,
    /// #896: search again when a `Sat`'s graph is not a model. Set by the caller, which
    /// acts on the verdict ([`Self::enable_invalid_repair`]).
    repair_invalid: bool,
    /// #896: what that may take ([`Self::limit_repair_time`]).
    repair_time: Option<std::sync::Arc<crate::check_time::CheckTime>>,
    /// #896: use a `Sat` of that search, too.
    repaired_sat: bool,
    /// #896: the clause matches ([`SearchStats::match_attempts`]) after which this search
    /// gives up ([`Self::stop_after_matches`]).
    most_matches: u64,
    /// #896: this is that second search ([`Self::repair_blocks`]): the nodes that only a
    /// pair the block check cannot object to may block ([`Self::blocks_equally`]). An entry
    /// that outlives its node (a branch restored) only refuses a block.
    equal_only: Option<Vec<Refuse>>,
    /// #896: where to look for a model of the probed class, and to leave those the repair
    /// finds ([`Self::share_verified_nodes`]).
    verified: Option<(std::sync::Arc<VerifiedNodes>, ClassId)>,
    /// #896: the labels of a node found there, in place of this graph's root.
    borrowed_labels: Option<std::sync::Arc<[ClassId]>>,
    /// Rounds of [`Self::repair_blocks`] so far plus nodes put in `equal_only`, and the
    /// graph at the last round.
    repair_work: usize,
    repaired_at: Option<(usize, usize, usize, usize, usize, usize)>,
    /// The clause-set facts `block_validate` reads, built at the first check and again
    /// when clauses were appended.
    block_validate_index: Option<std::sync::Arc<block_validate::ValidateIndex>>,
    /// The verdict at the last top-level `Sat` under `block_validate`.
    last_block_verdict: Option<BlockExitVerdict>,
    /// `RUSTDL_WEDGE_NN_GUARD` (#376): see `nn_counted`.
    nn_guard: bool,
    /// #754 `RUSTDL_WEDGE_REFIRE_ALL`: record and re-fire blocked generation skips on every
    /// pool, not only under `nn_guard` (which `is_blocked` turns off without nominals).
    refire_all: bool,
    /// `RUSTDL_WEDGE_GENERATE_LAST` (#465 B): on a nominal pool or under
    /// scoped pair blocking, a Horn clause whose head generates (`∃` / `≥n`) is not fired when its trigger
    /// pops. It waits in `pending_gen` until the worklist is empty, so a node's
    /// nominal label is merged before the node builds successors. See
    /// [`Self::fire_deferred_gen`].
    generate_last: bool,
    /// `RUSTDL_WEDGE_NOMINAL_GEN_FIRST` (#570): among deferred generating clauses,
    /// those whose target is a nominal fire first. See [`Self::gen_first`].
    nominal_gen_first: bool,
    /// #570: this engine's part of [`NominalImplying`]: the classes its own
    /// clauses (past the shared `built_len`, and the extras) add to the shared
    /// set, or the whole set when the shared one does not apply (`.1` false).
    /// Built on first use; `None` until then.
    nominal_implying: Option<(std::collections::HashSet<ClassId>, bool)>,
    /// #564 `RUSTDL_WEDGE_MERGE_CHURN_GUARD`: see [`Self::merge_churn`].
    merge_churn_guard: bool,
    /// #680 `RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`, cached: the #564 churn predicate counts
    /// nodes pruned by #675 merges into a nominal along with NN-guard refusals.
    churn_counts_prunes: bool,
    /// #564: successful node merges over the engine's life (never restored; only
    /// differences within one `horn_fixpoint`, or one #376 re-fire loop, are read).
    merges_done: u64,
    /// #620 `RUSTDL_WEDGE_REFIRE_BOUND`: see [`Self::refire_bound_hit`].
    refire_bound: bool,
    /// #620: [`REFIRE_PASS_CAP`]; a field so a test can lower it.
    refire_pass_cap: usize,
    /// #465 B: deferred generating clauses `(clause, node)`, FIFO per priority.
    pending_gen: PendingGen,
    /// #465 B: set while a deferred clause fires, so it generates now.
    draining_gen: bool,
    /// `RUSTDL_WEDGE_NOMINAL_DISJUNCTION_WAIT` (#480), cached: a deferred
    /// generating clause whose node awaits an open nominal disjunction is parked
    /// instead of fired. See [`Self::next_deferred_gen`].
    nominal_disj_wait: bool,
    /// #480: deferred generating clauses held back while their node carries an open
    /// disjunction with a nominal disjunct. Carried by `save`/`restore` under
    /// `incremental_fixpoint`, like `pending_gen`.
    parked: PendingGen,
    /// #480: set for the rest of a `decide` once the leaf found a parked clause
    /// (`park_leaf_fallback`). From then on nothing parks, and the search is
    /// #465 B's. Not in `Snapshot`; cleared by `decide_with_deadline`.
    park_disabled: bool,
    /// #480: true only while `decide_with_deadline` runs the search, so a bare
    /// [`Self::run`] never parks and keeps its `Sat` meaning.
    in_search: bool,
    /// #480 test seam: the predicate holds for this node regardless of the graph,
    /// so a test can park a clause the search's scan cannot see (the only way to
    /// reach the leaf rule).
    #[cfg(test)]
    park_force: Option<HNode>,
    /// [`Self::nn_counted_possible`], cached: `None` until first asked. Only a
    /// node gaining a `≤` while carrying a nominal, or a nominal while holding a
    /// `≤`, can turn it true, and those two sites set it; a restore puts back the
    /// saved value. Recomputing it per `is_blocked` call walked every node, which
    /// made a blocking pass over a large `ABox` quadratic.
    nn_possible: Option<bool>,
    /// #613 part B (B1): [`crate::wedge_lazy_block_check_enabled`].
    block_lazy_check: bool,
    /// #613 part B (B2): [`crate::wedge_block_witness_enabled`].
    block_witness_on: bool,
    /// #613 part B (B3): [`crate::wedge_block_memo_enabled`].
    block_memo_on: bool,
    /// B2: per node, the node that last blocked it (`u32::MAX`: none). A hint,
    /// re-checked on every use, so it needs no undo.
    block_witness: Vec<u32>,
    /// B3: the last node found not blocked, with `merges_done` at the time.
    block_memo: Option<(HNode, u64)>,
    /// #613 B4: [`crate::wedge_block_label_index_enabled`].
    block_label_index_on: bool,
    /// #613 B4: the shortest scan that uses the label index ([`LABEL_INDEX_MIN`];
    /// 0 in debug builds, so every test that blocks also runs the index under the
    /// shadow check).
    label_index_min: usize,
    /// #613 B4: per class, the nodes carrying it, ascending; built at the first
    /// scan that wants it ([`Self::ensure_label_index`]).
    label_index: Option<std::collections::HashMap<ClassId, Vec<u32>>>,
    /// #613 B4: the `(class, node)` entries added since the index was built, in
    /// order, so `restore` can take a branch's entries back out.
    label_index_log: Vec<(ClassId, u32)>,
    /// #376: nodes whose generation (`∃`, `≥n`) was skipped because they were
    /// blocked. A block can stop holding as the graph grows (the witness guard
    /// refuses a blocker once it becomes an individual's witness), and nothing
    /// else re-fires the skip; the leaf net re-fires these until stable. Stale
    /// entries after a branch restore are filtered on use.
    blocked_gen: Vec<HNode>,
    /// Membership marks for `blocked_gen`, by node index, so noting a skip is
    /// O(1). Cleared with the entries they mark.
    blocked_gen_mark: Vec<bool>,
    /// #361: per nominal in the `HF4a` range, whether a refused blocker must carry
    /// it (see `node_has_visible_nominal`). Computed at the first blocking check,
    /// after any per-query clauses are appended.
    visible_nominals: Option<Vec<bool>>,
    /// SP1 scaffold (`RUSTDL_HYPER_INCREMENTAL_FIXPOINT`, via
    /// [`with_incremental_fixpoint`]): opt-in incremental `horn_fixpoint` —
    /// process only the per-branch worklist delta instead of re-seeding the
    /// whole graph each solve frame. Default OFF until validated FP=0 AND
    /// MISSED=0.
    incremental_fixpoint: bool,
    /// #137 completeness net enabled (`RUSTDL_RESEED_VERIFY`, default ON).
    reseed_verify: bool,
    /// Re-entrancy guard for the #137 completeness net, keeping the re-seed
    /// recursion exactly one level deep.
    reseed_verify_active: bool,
    /// `RUSTDL_RESEED_AT_LEAF`: run the #137 net at the search's `Sat` points
    /// instead of at every frame's fixpoint.
    reseed_at_leaf: bool,
    /// Set by `solve_inner` around its own `horn_fixpoint` call when
    /// `reseed_at_leaf` is on, so that call skips the net (the frame runs it at
    /// its `Sat` point instead).
    reseed_deferred: bool,
    /// Back-off schedule for intermediate-frame re-seeds under `reseed_at_leaf`:
    /// frames skip the net while `reseed_skip_left > 0`, then one frame runs it.
    /// A useful pruning signal resets the interval to one frame (see
    /// `reseed_needs_retry`), otherwise it doubles up to `RESEED_MAX_INTERVAL`.
    /// Reset per `decide`.
    reseed_interval: u32,
    reseed_skip_left: u32,
    /// Set by `run_reseed_net` when the re-seed found something the incremental
    /// drain missed: new facts, OR a clash on the existing facts. The second
    /// case leaves the graph unchanged, so the fingerprint alone misses it —
    /// measured on `ore_ont_2182`, where ~10k leaf re-seeds returned `Unsat`
    /// with no change. Drives the back-off schedule.
    reseed_net_hit: bool,
    /// Set by `run_reseed_net`: a net re-seed actually ran (the drain can return
    /// `Unsat`/`Stalled` before reaching it). The schedule only learns from runs.
    reseed_net_ran: bool,
    /// Set when a frame re-enters itself straight after a leaf re-seed that
    /// returned `Sat`: the graph is at full fixpoint, so the re-entered frame
    /// skips both re-seed points and only re-runs the open checks. Consumed at
    /// frame entry, so child frames never see it.
    leaf_net_fresh: bool,
    /// Fix#2 Layer A (`RUSTDL_SEMANTIC_BRANCHING`, via
    /// [`with_semantic_branching`]): opt-in in-search boolean constraint
    /// propagation at the `⊔` decision point — drop told-disjoint disjuncts and
    /// unit-force a lone survivor. Verdict-preserving; default OFF.
    semantic_branching: bool,
    /// Opt-in (`RUSTDL_PRECISE_CARD_DEPS`, via [`with_precise_card_deps`]): at a
    /// `≤n` cardinality clash, report a **sound over-approximation** of the
    /// clash's true dependency set instead of `DepSet::ALL`, so backjumping can
    /// fire past decisions the clash provably doesn't depend on. The
    /// over-approx is `⋃(birth_deps ∪ label_deps of succs) ∪ parent(birth ∪
    /// label)` — a superset when distinctness is disjoint-label-derived. The
    /// `≠`-forced channel is *not* captured by birth/label deps, so the helper
    /// conservatively falls back to `DepSet::ALL` whenever a participating pair
    /// is distinct only via `are_neq && !labels_disjoint`. Sound by
    /// construction; off by default. See `docs/backjump-reconcile-2026-06-06.md`.
    precise_card_deps: bool,
    /// `RUSTDL_AT_MOST_EXHAUST_PROBE` (default OFF): read-only / verdict-preserving
    /// go-no-go probe for narrowing the `solve_at_most` partition-exhaustion clash
    /// (Hole A). At the exhaustion site, compute the candidate narrowing dep
    /// `card_clash_deps(node,succs) ∪ ⋃child_clash_deps` and record whether it is
    /// bounded (sub-`ALL`) — WITHOUT using it (real `clash_deps` stays `DepSet::ALL`
    /// ⇒ byte-identical verdicts). Set once per `decide_with_deadline` from env.
    at_most_exhaust_probe: bool,
    /// Hot-loop flags, read ONCE PER ENGINE rather than per iteration.
    ///
    /// `horn_fixpoint`'s drain loop and `enumerate_matches`' recursion consulted
    /// `crate::hyper_*_enabled()` directly, and each of those does a
    /// `std::env::var_os`, which takes the process-global `env_read_lock`. Under rayon
    /// that lock IS the bottleneck: profiling `ore_ont_12432` put **76% of self-time**
    /// in `env_read_lock` (`is_read_lockable` 244 / `read_unlock` 182 / `read` 75 of
    /// 660 samples) against ~3.5% in reasoning. Caching per engine (~1 read per class
    /// instead of millions) took its `label_cache_build` from 58,729 ms to 6,087 ms
    /// (**9.65×**).
    ///
    /// Per-ENGINE, deliberately not a process-wide `OnceLock`: the canaries set these
    /// vars per test, and a process-scoped cache makes the first test to run win.
    fixpoint_deadline: bool,
    match_deadline: bool,
    /// `RUSTDL_OPEN_SCAN_DEADLINE` (default ON, `=0` reverts): the open-rule
    /// scans read the clock. Per-engine cached like `match_deadline`.
    open_scan_deadline: bool,
    /// `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE` (default ON, `=0` reverts to the fixed
    /// 256-event stride). Per-engine cached like `fixpoint_deadline`.
    fixpoint_adaptive_stride: bool,
    /// Current events-between-clock-reads in `horn_fixpoint` under the adaptive
    /// stride. Starts at 1 and calibrates; persists across `horn_fixpoint` calls
    /// so one engine calibrates once. Reset by `decide_with_deadline`.
    fixpoint_stride: usize,
    /// When `horn_fixpoint` last read the clock, for calibrating
    /// `fixpoint_stride`. `None` until the first read.
    fixpoint_last_check: Option<Instant>,
    /// `RUSTDL_INVERSE_FUNC_MERGE` (**default ON**, `=0` reverts): fire deterministic `≤1`/
    /// functional merges INCREMENTALLY inside `horn_fixpoint` (via
    /// `process_event`) rather than routing them through the `solve`/
    /// `solve_at_most` search layer, and count inverse-induced successors in
    /// `distinct_role_succ`. When ON, the hot read paths that assume merges are
    /// root-successor-only additionally resolve-on-read so a folded predecessor
    /// is read via its representative (no physical in-edge rewrite). Cached at
    /// construction from [`crate::inverse_func_merge_enabled`] so the hot loops
    /// avoid a per-call env read; when OFF the default path is byte-for-byte
    /// unchanged. See the wedge-incremental-functional-merge design.
    inverse_func_merge: bool,
    /// HEAD-PRESENT SKIP (`RUSTDL_HEAD_PRESENT_SKIP`, **default ON**, `=0` reverts):
    /// in `fire_clause`, skip the whole body match when the clause's single head
    /// atom is `Class(c, X)` and the node already carries `c`. Every binding such a
    /// match could yield would call `add_label` on a label already present, and
    /// `HyperNode::add` is keep-first (returns false, does NOT widen the dep-set),
    /// so the result is `NoChange` either way — an identity, not a heuristic.
    /// Measured on ORE: ~21-23% of all `fire_clause` calls qualify. Cached at
    /// construction so the hot loop avoids a per-call env read.
    head_present_skip: bool,
    /// `RUSTDL_HYPER_EDGE_PIN` (default ON): edge-triggered matches enumerate only
    /// bindings that use the new edge. See [`crate::hyper_edge_pin_enabled`].
    edge_pin: bool,
    /// `RUSTDL_MRV_ORDERING` (default OFF): `find_open_disjunction` returns the open
    /// disjunctive clause with the fewest live disjuncts first (most-constrained-variable).
    /// Verdict-invariant (reordering only). See the MRV spec.
    mrv_ordering: bool,
    /// #355 `RUSTDL_MRV_REFUTED` (default ON, read when MRV is switched on): MRV ranks
    /// by VIABLE disjuncts first, i.e. live ones not already refuted at the binding
    /// ([`Self::mrv_disjunct_refuted`]), then by live count. Order only.
    mrv_refuted: bool,
    /// #371 `RUSTDL_MRV_GEN_LOCAL` (default ON, read when MRV is switched on): a
    /// disjunction whose only viable disjuncts generate (`∃`, `≥n`) keeps the
    /// viable-first rank only when the best candidate so far is at its own node (or
    /// there is none yet); otherwise it ranks by live disjuncts. Order only.
    mrv_gen_local: bool,
    /// TAUTOLOGY-SKIP (`RUSTDL_TAUTOLOGY_SKIP`, default OFF since #666, `=1` enables in
    /// the reasoner): unordered `(a,b)` index pairs of a complement pair `b ≡ ¬a`.
    /// `find_open_disjunction` skips a binary disjunction whose two `Class` disjuncts are
    /// such a pair. Never a false positive (it removes an obligation), but NOT complete:
    /// for `b ≡ ¬a` the skipped clause is `⊤ → a ∨ b`, the only encoding of `¬a ⊑ b`, and a
    /// model with neither label is not a model when both disjuncts have consequences
    /// (#666). The match reads the head classes only, not their variables or the body.
    tautology_pairs: Option<std::collections::HashSet<(u32, u32)>>,
    /// HF2-double-blocking performance index: nodes partitioned by
    /// `parent_role`. Skipping incompatible candidates without scanning
    /// the full nodes vec cuts `is_blocked` cost from O(n) to
    /// O(bucket-size). `None` unless double-blocking is enabled (no
    /// overhead on the default anywhere-blocking path).
    block_index: Option<std::collections::HashMap<Role, Vec<HNode>>>,
    /// `HF4a` NN-rule index (`RUSTDL_NN_INDEX`, default ON): for each nominal
    /// `{c}` (by offset from the nominal range start), every node that has
    /// carried it since the index was built. A superset: merged-away nodes stay
    /// listed and are filtered on read, exactly as the full scan filters them.
    /// Built lazily by one scan at the first NN lookup, which covers labels
    /// written directly by the constructors; `add_label` keeps it current
    /// after that. `None` until built.
    nn_holders: Option<Vec<Vec<HNode>>>,
    /// Undo log for `nn_holders` (`RUSTDL_NN_UNDO_LOG`): the nominal offset of
    /// every holder `add_label` pushed since the build, in push order. A restore
    /// pops the entries its branch added instead of the snapshot carrying a
    /// clone of the whole index.
    nn_log: Vec<u32>,
    /// `RUSTDL_NN_INDEX` (default ON, `=0` reverts to the full scan).
    nn_index: bool,
    /// `RUSTDL_NN_UNDO_LOG` (default ON, `=0` reverts to cloning `nn_holders`
    /// on every save and dropping an index built inside the restored branch).
    nn_undo_log: bool,
    /// `RUSTDL_COW_NODES`: a branch save shares the nodes copy-on-write instead
    /// of deep-copying them (see [`Nodes`]).
    cow_nodes: bool,
    /// #667 D': inside `probe_root`, the base's nodes (Rc-shared with the saved
    /// snapshot), so the #137 net re-seeds only nodes the probe changed and their
    /// neighbours. `None` outside a probe.
    probe_base: Option<Vec<std::rc::Rc<HyperNode>>>,
    /// #667 D': inside `probe_root`, the first node index the probe created. A node
    /// at or past it is never blocked by a node before it.
    /// #675: `solve` nesting depth (the pruned-link backstop runs at the outermost).
    solve_nesting: u32,
    probe_floor: Option<usize>,
    /// #667 D': a deterministic work budget (fixpoint events plus search frames) for
    /// `saturate_base` and `probe_root`, so their answers do not depend on the clock,
    /// the thread count or the load. `None` outside them.
    step_budget: Option<u64>,
    steps_used: u64,
    /// The caller's overall limit under a step budget. Not `deadline`: that one also
    /// turns off the limits a run without a clock has, which would change answers. Read
    /// at each fixpoint step.
    step_hard_deadline: Option<Instant>,
    /// Lift `horn_fixpoint`'s `max_iters` step cap while a deadline bounds the
    /// drain (see [`Self::with_deadline_bounded_fixpoint`]). Off by default.
    deadline_bounded_fixpoint: bool,
    /// Test-only: when `true`, BOTH NN-merge backjump-dep fixes are
    /// disabled — the merge-causation dep is dropped in
    /// [`Self::merge_with_cause`] (the source fix for residuals A+B) AND
    /// the `nn_tainted` clash-dep widening is skipped — reproducing the
    /// pre-fix backjump-dep hole. Set ONLY by the test helper
    /// [`Self::with_nn_taint_disabled`]; always `false` in production, so
    /// it has zero effect on any real query. Exists so the false-`Unsat`-
    /// direction regression tests can assert "Unsat without the fix, Sat
    /// with it" — the safety net for a fix the corpus can't validate.
    nn_taint_disabled: bool,
    /// `HF4a` nominal class range `[start, start + count)`. A class id in
    /// this range names a singleton `{a}`, so any two distinct nodes
    /// carrying it must be the *same* individual — the NN-rule merges
    /// them (clashing if they are `≠`). `None` ⇒ no nominals (every
    /// class is ordinary), the pre-HF4 behaviour.
    nominals: Option<(u32, u32)>,
    /// Backjumping: the dep-set of the most recent clash, set at each
    /// clash site just before returning [`FireOutcome::Clash`] and read
    /// by [`HyperEngine::solve`] after [`HyperEngine::horn_fixpoint`]
    /// reports `Unsat`. Decision-free clashes (the Horn-only path) leave
    /// it `EMPTY`, so a subsumption proved without branching propagates
    /// "depends on no decision".
    clash_deps: DepSet,
    /// Phase 1b snapshot-origin tracking: `snapshot_origin[i]` is `true`
    /// iff node `i` was reconstructed from a [`crate::snapshot::GraphSnapshot`]
    /// via [`Self::from_snapshot`], not created during the current decide
    /// run. Engines built via [`Self::new`] have `vec![false]` (the one
    /// root node is not snapshot-origin).
    ///
    /// Read by the `BackPropAborted` runtime sentinel — see spec §4.3.
    snapshot_origin: Vec<bool>,
    /// Phase 1b `BackPropAborted` runtime sentinel: set to `true` if any
    /// call to [`Self::add_label_via_backprop`] targets a node flagged
    /// `snapshot_origin`. Read by [`crate::replay::replay_with_neg_sup`]
    /// after `decide` returns; on a fired sentinel, replay returns
    /// `ReplayVerdict::BackPropAborted` instead of the raw verdict so
    /// the orchestrator falls through to the wedge/tableau path.
    ///
    /// Phase 1b: this flag rarely fires on Safe-classified seeds
    /// (`BackPropRisk` excludes inverse/nominal/cardinality hazards).
    /// The sentinel becomes load-bearing in Phase 3 when the
    /// per-class classifier loosens the Unsafe gate.
    snapshot_backprop_aborted: bool,
    /// Phase 1b.5: optional lazy-replay state. `None` for fresh
    /// engines (via [`Self::new`]) or full-re-run replays (via
    /// [`Self::from_snapshot`]). `Some` only via
    /// [`Self::from_snapshot_lazy`].
    lazy_replay_state: Option<LazyReplayState>,
    /// Lever #1: when `true`, [`Self::solve`] applies the divergence
    /// predicate every [`DIV_WINDOW`] branches and returns
    /// [`HyperResult::Stalled`] early if the search appears to be
    /// diverging (depth-saturated, model-growing, ~all branches failing).
    /// Off by default — preserves deadline-only behaviour + test calibration.
    /// Enable via [`Self::with_adaptive_budget`].
    adaptive_budget: bool,
    /// Lever #1 checkpoint: `(branches_taken, restores, nodes_len)` at
    /// the last divergence-window boundary. Reset to `(0, 0, 0)` on
    /// construction; updated each time a window of [`DIV_WINDOW`]
    /// branches is consumed without triggering a Stalled.
    div_checkpoint: (u64, u64, usize),
    /// `RUSTDL_SAT_LOOKAHEAD` (default OFF): at each ⊔ choice point,
    /// call the seed-saturator to drop disjuncts proved dead before
    /// branching. When `None` (the default), the branch loop runs all
    /// disjuncts unchanged. Enable via [`Self::with_sat_lookahead`].
    sat_lookahead: Option<std::sync::Arc<owl_dl_saturation::seed_sat::SeedSaturator>>,
    /// `RUSTDL_SHADOW_DEP_PROBE` (default OFF): when `true`, maintain a
    /// shadow precise-dependency layer (never collapses to `DepSet::ALL`
    /// due to taints) and record `(real, shadow)` dep-set snapshots at
    /// every clash into [`SearchStats::clash_records`].
    ///
    /// **Read-only invariant**: this flag MUST NOT influence any search
    /// decision, branch choice, merge, edge, or verdict. With this `true`,
    /// `verdict`, `branches_taken`, `restores`, and `max_branch_depth`
    /// are byte-identical to `false`. The ONLY observable difference is
    /// `clash_records` being populated.
    shadow_dep_probe: bool,
    /// Current branch decision level — the level of the innermost active
    /// disjunction / `≤n` branching frame. Updated by `track_depth` at
    /// every branch point. Used by `record_clash` so each `ClashRecord`
    /// carries the precise level at which the clash occurred rather than
    /// the run's peak `max_branch_depth`.
    current_branch_level: u32,
}

/// A derivation event driving semi-naive Horn evaluation.
#[derive(Debug, Clone, Copy)]
enum Event {
    /// Node `n` gained class `c`.
    Label(HNode, ClassId),
    /// A role edge `src —role→ tgt` was added.
    Edge(HNode, Role, HNode),
    /// Node `n` was created (fires empty-body / `⊤` clauses).
    NodeNew(HNode),
}

/// Per-clause-set trigger indexes for semi-naive evaluation. Each Horn
/// clause is indexed under **every** trigger atom in its body, so
/// whichever atom is satisfied *last* fires the (now-complete) clause.
/// Firing a clause whose other atoms aren't yet present is a cheap
/// `match_body` no-op (the duplicate-fire cost, bounded by body size).
#[derive(Debug, Default, Clone)]
pub struct ClauseIndexes {
    /// Per-clause (by global clause id) precomputed match plan; `None` ⟹ the
    /// body shape is unsupported (an equality/inverse-equality atom, or a
    /// non-tree variable structure) and [`HyperEngine::match_body`] returns
    /// `None`, exactly as the inline path did. Memoizes the node-INDEPENDENT
    /// body partition + `eval_order` out of the matcher hot loop (the body is
    /// immutable, so this is the same value every `(clause, node)` call).
    match_plans: Vec<Option<ClauseMatchPlan>>,
    guarded_paths: GuardedPaths,
    /// By class index: clauses with that class as an `X`-body atom.
    pub x_trigger: Vec<Vec<usize>>,
    /// By class index: clauses that read that class at another node than `X`.
    succ_trigger: Vec<Vec<SuccReader>>,
    /// By role index: clauses with a FIRST-leg (`u == X`) body atom on that role.
    role_trigger: Vec<Vec<usize>>,
    /// By role index: body role atoms `(r,u,v)` with `u != X`, a NON-FIRST leg such as
    /// `R₂(y,z)` in an HF3 chain. The new edge gives a node for `u`, and the clause
    /// fires at the nodes that can then be `X` ([`HyperEngine::push_roots`]).
    /// `match_body` re-verifies the whole body, so an extra root is a cheap no-op
    /// (perf only, never soundness).
    role_back_trigger: Vec<Vec<LegReader>>,
    /// By role index: clauses with a FIRST-leg (`u == X`) body role atom
    /// on an INVERSE role `Atom::Role(Inverse(_), X, v)`. Such a clause is
    /// satisfied by an INCOMING edge at the home node (the node's
    /// `Inverse(p)`-successor = its `p`-predecessor). `Event::Edge` fires
    /// `role_trigger` only at the edge SOURCE, so the home node (the edge
    /// TARGET) never re-fires. This index closes that gap: fire at `tgt`.
    /// `match_body` re-verifies, so an over-fire is a perf no-op.
    inverse_first_trigger: Vec<Vec<usize>>,
    /// By role index: clauses with a FIRST-leg body role atom on a POSITIVE
    /// (named, non-symmetric) role `Atom::Role(Named(r), X, v)`. The mirror of
    /// `inverse_first_trigger` (#135): an INVERSE-polarity edge `src —r⁻→ tgt`
    /// asserts `r(tgt, src)`, i.e. it gives the edge TARGET a positive
    /// `r`-successor — but `Event::Edge` fires `role_trigger` only at the edge
    /// SOURCE, so a positive first-leg clause (e.g. a chain `r∘p ⊑ p`) is never
    /// woken at `tgt` and the wedge silently misses the pair `classify` then
    /// omits. Dispatch is GATED on `role.is_inverse()`, so ontologies with no
    /// inverse-polarity edges pay nothing. `match_body` re-verifies, so an
    /// over-fire is a perf no-op, never soundness.
    pos_first_target_trigger: Vec<Vec<usize>>,
    /// Clauses with an empty body (`⊤ → …`) — fire at every node.
    empty_body: Vec<usize>,
    /// NON-Horn (disjunctive) clauses in ascending clause-id order, each paired
    /// with its FIRST `Atom::Class(c, X)` body atom (its "anchor"), or `None` for
    /// a role-only / empty body. A disjunctive clause can be an *open* ⊔ at a
    /// node only if its X-class atoms are in the node's label, so
    /// `find_open_disjunction` skips an anchored clause with an O(1) `has(anchor)`
    /// check (the test `match_body` would do before returning empty) and scans
    /// only this list instead of every clause at every node. Ascending order ⇒
    /// the MRV first-found tie-break is identical to the old full scan.
    nonhorn: Vec<(usize, Option<ClassId>)>,
    // #754: keep disjunctions out of Horn event dispatch. Only edge
    // returns with class alternatives can participate in the scoped guard.
    return_choices: hashbrown::HashMap<ClassId, SmallVec<[usize; 1]>>,
    parent_obligations: ParentObligations,
    /// #661: signed generating role -> oriented trigger edges.
    joint_readers: hashbrown::HashMap<Role, SmallVec<[JointReader; 1]>>,
    /// What [`HyperEngine::compute_visible_nominals`] reads from these base
    /// clauses, computed once and shared by every engine built on this index.
    /// Classify builds an engine per class and per pair, so scanning every
    /// clause per engine was quadratic on large ontologies.
    nominal_scan: std::sync::OnceLock<NominalScan>,
    /// Validator facts for exactly the immutable indexed prefix. Excludes the
    /// representative Q-clause, whose actual head varies between engines.
    validation: std::sync::OnceLock<std::sync::Arc<block_validate::ValidateIndex>>,
    /// #570: [`NominalImplying`] over the `built_len` indexed clauses, for the
    /// nominal range in the key. Computed once and shared like `nominal_scan`.
    nominal_implying: std::sync::OnceLock<NominalImplying>,
    /// #480: the `nonhorn` entries below `built_len` whose head has a nominal
    /// disjunct on `X`, for the nominal range in the key. Computed once and shared
    /// like `nominal_scan`; see [`HyperEngine::awaits_nominal_disjunction`].
    nominal_disj: std::sync::OnceLock<NominalDisj>,
    /// How many clauses [`build_clause_indexes`] indexed. Entries added later
    /// with [`index_extra_clause`] (the per-probe Q-clause) are not counted: an
    /// engine on this index may or may not carry that clause in its base slice.
    built_len: usize,
}

/// A `succ_trigger` entry: clause `ci` reads the class at variable `var`, which the body
/// atom `role(u, var)` binds. The rest rejects a neighbour without the match plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SuccReader {
    ci: u32,
    var: Var,
    role: Role,
    /// `u` is not `X`: the root is two or more edges away.
    deep: bool,
    /// `role` is inverse or symmetric, so a named edge can satisfy it backwards.
    turns: bool,
}

/// A `role_back_trigger` entry: the body atom `role(var, w)` of clause `ci`, with a
/// class the body needs at `var` and at `w`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LegReader {
    ci: u32,
    var: Var,
    role: Role,
    at_source: Option<ClassId>,
    at_target: Option<ClassId>,
}

/// A `nonhorn` index entry: `(clause id, anchor)`.
type NonHornEntry = (usize, Option<ClassId>);

/// #480: the disjunctive clauses with a nominal disjunct on `X`, for the nominal
/// range `(start, count)` (see [`ClauseIndexes::nominal_disj`]).
#[derive(Debug, Clone)]
struct NominalDisj {
    range: (u32, u32),
    /// As in `nonhorn`.
    list: Vec<NonHornEntry>,
}

/// #570: the classes Horn clauses alone force into a nominal: a chain of
/// single-class clauses `C(x) → D(x)` ending at a nominal in `start..start+count`.
/// `implied_by` keeps the reverse edges so an engine can extend the closure with
/// its own extra clauses without rescanning the shared ones.
#[derive(Debug, Clone, Default)]
struct NominalImplying {
    start: u32,
    count: u32,
    implied_by: std::collections::HashMap<ClassId, Vec<ClassId>>,
    set: std::collections::HashSet<ClassId>,
}

impl NominalImplying {
    fn is_nominal(start: u32, count: u32, c: ClassId) -> bool {
        c.index() >= start && c.index() < start.saturating_add(count)
    }

    /// Extend `set` (classes not already in `base`) with what `clauses` add, walking
    /// reverse edges through both `base` and `clauses`.
    fn extend<'a>(
        start: u32,
        count: u32,
        base: Option<&NominalImplying>,
        clauses: impl Iterator<Item = &'a DlClause>,
        implied_by: &mut std::collections::HashMap<ClassId, Vec<ClassId>>,
        set: &mut std::collections::HashSet<ClassId>,
    ) {
        let in_base = |c: &ClassId| base.is_some_and(|b| b.set.contains(c));
        let mut stack = Vec::new();
        for c in clauses {
            if let ([Atom::Class(b, X)], [Atom::Class(h, X)]) = (&c.body[..], &c.head[..]) {
                implied_by.entry(*h).or_default().push(*b);
                if (Self::is_nominal(start, count, *h) || in_base(h) || set.contains(h))
                    && !in_base(b)
                    && set.insert(*b)
                {
                    stack.push(*b);
                }
                if Self::is_nominal(start, count, *h) && !in_base(h) && set.insert(*h) {
                    stack.push(*h);
                }
            }
        }
        while let Some(x) = stack.pop() {
            let from_base = base
                .and_then(|b| b.implied_by.get(&x))
                .map_or(&[][..], Vec::as_slice);
            let from_here = implied_by.get(&x).cloned().unwrap_or_default();
            for &p in from_base.iter().chain(from_here.iter()) {
                if !in_base(&p) && set.insert(p) {
                    stack.push(p);
                }
            }
        }
    }

    fn build<'a>(start: u32, count: u32, clauses: impl Iterator<Item = &'a DlClause>) -> Self {
        let mut n = Self {
            start,
            count,
            ..Self::default()
        };
        Self::extend(start, count, None, clauses, &mut n.implied_by, &mut n.set);
        n
    }
}

/// The clause half of [`HyperEngine::compute_visible_nominals`] for one nominal
/// range `[start, start + count)`.
#[derive(Debug, Clone)]
struct NominalScan {
    start: u32,
    count: u32,
    /// Nominals some clause head forces.
    vis: Vec<bool>,
    /// Roles some `≤` counts.
    at_most: Vec<Role>,
    /// Inverse roles a clause atom can store an edge with.
    inverse: Vec<Role>,
}

impl NominalScan {
    fn new(start: u32, count: u32) -> Self {
        Self {
            start,
            count,
            vis: vec![false; count as usize],
            at_most: Vec::new(),
            inverse: Vec::new(),
        }
    }

    fn note_inverse(&mut self, r: Role) {
        if r.is_inverse() && !self.inverse.contains(&r) {
            self.inverse.push(r);
        }
    }

    fn add_clause(&mut self, clause: &DlClause) {
        let (start, count) = (self.start, self.count);
        let nominal = |c: ClassId| c.index().checked_sub(start).filter(|&k| k < count);
        for atom in &clause.body {
            if let Atom::Role(r, _, _) = *atom {
                self.note_inverse(r);
            }
        }
        for atom in &clause.head {
            let c = match *atom {
                Atom::Class(c, _) => Some(c),
                Atom::Exists(r, c, _) => {
                    self.note_inverse(r);
                    Some(c)
                }
                Atom::AtMost(r, q, _, _) => {
                    if !self.at_most.contains(&r) {
                        self.at_most.push(r);
                    }
                    q
                }
                Atom::AtLeast(r, q, _, _) => {
                    self.note_inverse(r);
                    q
                }
                Atom::Role(r, _, _) => {
                    self.note_inverse(r);
                    None
                }
                Atom::Equal(..) => None,
            };
            if let Some(k) = c.and_then(nominal) {
                self.vis[k as usize] = true;
            }
        }
    }
}

/// Whether `limit` has passed (`None`: no limit, and the clock is not read).
#[must_use]
pub fn past(limit: Option<Instant>) -> bool {
    limit.is_some_and(|end| Instant::now() >= end)
}

/// The earlier of two optional limits.
#[must_use]
pub fn earlier(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn role_id_index(r: Role) -> usize {
    match r {
        Role::Named(x) | Role::Inverse(x) => x.index() as usize,
    }
}

/// Precomputed, node-independent match metadata for one clause body
/// (memoized once at index-build, since the body is immutable). Eliminates
/// the per-`(clause, node)` body re-partition + `eval_order` recompute from
/// the `match_body` hot path — the matcher is the wedge's #1 hotspot.
/// `PartialEq` backs the base-vs-delta equivalence unit test.
#[derive(Debug, Clone, PartialEq)]
struct ClauseMatchPlan {
    /// `Atom::Class(c, X)` atoms — checked against the home node's label.
    x_classes: SmallVec<[ClassId; 4]>,
    /// Role atoms `(r, u, v)` (the variable-tree edges).
    role_atoms: SmallVec<[(Role, Var, Var); 4]>,
    /// `Atom::Class(c, v)` with `v != X` — successor-class constraints.
    other_classes: SmallVec<[(ClassId, Var); 4]>,
    /// Topological evaluation order over `role_atoms` (from `eval_order`).
    order: SmallVec<[usize; 8]>,
    /// Indices into `role_atoms` of atoms that are FILTERS rather than tree
    /// edges: both endpoints are already bound by the time they are reached, so
    /// there is nothing to enumerate — the atom is a check that the edge exists.
    /// A self-loop `R(y,y)` is the degenerate case (#90), and a join
    /// (`R(X,y) ∧ S(X,y)`) or a cycle-closing leg is the general one. Before
    /// this existed `eval_order` refused such a body outright and the clause got
    /// NO match plan, so it never fired and its constraint was silently ignored.
    filters: SmallVec<[usize; 2]>,
}

/// A trigger oriented from the compared parent to its child, independently
/// of the variable chosen as the clause root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct JointReader {
    ci: usize,
    centre: Var,
    arm: Var,
}

impl ClauseMatchPlan {
    /// The role atom that binds `v` in the evaluation order; `None` for `X`.
    fn binding_atom(&self, v: Var) -> Option<(Role, Var, Var)> {
        self.order
            .iter()
            .map(|&i| self.role_atoms[i])
            .find(|&(_, _, to)| to == v)
    }

    /// Removing a tree edge partitions the variables into its target's
    /// subtree and the complement (including X). Either side can supply
    /// the missing premise, as in A(y), U⁻(y,p), R(p,z) → Z(z).
    fn joint_trigger(&self, target: Var, reversed: bool, head: &[Atom]) -> bool {
        let mut subtree: SmallVec<[Var; 8]> = smallvec![target];
        for &idx in &self.order {
            let (_, from, to) = self.role_atoms[idx];
            if subtree.contains(&from) {
                subtree.push(to);
            }
        }
        let on_trigger = |v| subtree.contains(&v) != reversed;
        let premise = (reversed && !self.x_classes.is_empty())
            || self.other_classes.iter().any(|&(_, v)| on_trigger(v));
        premise
            && (head.is_empty()
                || head.iter().any(|atom| {
                    !matches!(
                        atom,
                        Atom::Class(_, v) | Atom::Exists(_, _, v)
                            | Atom::AtLeast(_, _, _, v) | Atom::AtMost(_, _, _, v)
                            if on_trigger(*v)
                    )
                }))
    }

    /// Other edges incident to a variable, oriented outwards. Filter-free
    /// plans have a single edge between adjacent variables.
    fn other_edges(&self, at: Var, except: Var) -> impl Iterator<Item = (Role, Var)> {
        self.role_atoms.iter().filter_map(move |&(role, from, to)| {
            if from == at && to != except {
                Some((role, to))
            } else if to == at && from != except {
                Some((role.flip(), from))
            } else {
                None
            }
        })
    }

    fn classes_hold(&self, var: Var, node: &HyperNode) -> bool {
        if var == X {
            self.x_classes.iter().all(|&a| node.has(a))
        } else {
            self.other_classes
                .iter()
                .all(|&(a, v)| v != var || node.has(a))
        }
    }
}

/// #661: for a linear body A(x) ∧ r(x,y) ∧ s(y,z) ∧ …, the
/// node at z may still have work to do for x. Index each prefix
/// by its last two signed generating roles and its length, then by one
/// of its guard classes, so that a lookup only meets clauses with an active
/// guard. Store only clause IDs, reusing the plan for the path and labels.
#[derive(Debug, Default, Clone)]
struct GuardedPaths {
    by_prefix: hashbrown::HashMap<(Role, Role, usize), ByGuard>,
    longest: usize,
}

/// Clause IDs by one of the classes they need at a given node.
type ByGuard = hashbrown::HashMap<ClassId, Vec<usize>>;

#[cfg(test)]
thread_local! {
    /// Guard lookups plus clauses visited by [`active`].
    static GUARD_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn note_guard_work() {
    GUARD_WORK.set(GUARD_WORK.get() + 1);
}

#[cfg(not(test))]
fn note_guard_work() {}

impl GuardedPaths {
    fn insert(&mut self, ci: usize, plan: &ClauseMatchPlan) {
        if plan.x_classes.is_empty() || plan.order.len() < 2 || !plan.filters.is_empty() {
            return;
        }
        let mut var = X;
        for &idx in &plan.order {
            let (_, from, to) = plan.role_atoms[idx];
            if from != var {
                return; // A branching body needs a different check.
            }
            var = to;
        }
        // Include the endpoint: blocking there can suppress a pending
        // disjunction whose alternatives would each trigger a clash.
        for (i, pair) in plan.order.windows(2).enumerate() {
            let len = i + 2;
            let key = (plan.role_atoms[pair[0]].0, plan.role_atoms[pair[1]].0, len);
            let paths = self.by_prefix.entry(key).or_default();
            file_by_guard(paths, plan.x_classes.iter().copied(), ci);
            self.longest = self.longest.max(len);
        }
    }

    /// The clauses with a prefix of `len` roles ending in `first`, `last` whose
    /// indexed guard is in `labels`, the labels of the prefix's starting node.
    fn active<'a>(
        &'a self,
        (first, last): (Role, Role),
        len: usize,
        labels: &'a [ClassId],
    ) -> impl Iterator<Item = usize> + 'a {
        let by_guard = self.by_prefix.get(&(first, last, len));
        by_guard.into_iter().flat_map(|g| active(g, labels))
    }
}

/// The entries of `by_class` whose class is in `labels`.
fn present<'a, T>(
    by_class: &'a hashbrown::HashMap<ClassId, T>,
    labels: &'a [ClassId],
) -> impl Iterator<Item = (ClassId, &'a T)> + 'a {
    // Walk the shorter side.
    let few = by_class.len() < labels.len();
    let entries = Some(by_class).filter(|_| few).into_iter().flatten();
    let looked_up = labels[if few { labels.len() } else { 0 }..].iter();
    let entries = entries
        .inspect(|_| note_guard_work())
        .filter(|(c, _)| labels.binary_search(c).is_ok());
    let looked_up = looked_up
        .inspect(|_| note_guard_work())
        .filter_map(|c| by_class.get_key_value(c));
    entries.chain(looked_up).map(|(&c, found)| (c, found))
}

/// The clauses of `by_guard` whose guard is in `labels`.
fn active<'a>(by_guard: &'a ByGuard, labels: &'a [ClassId]) -> impl Iterator<Item = usize> + 'a {
    present(by_guard, labels)
        .flat_map(|(_, clauses)| clauses)
        .copied()
        .inspect(|_| note_guard_work())
}

/// File `ci` under the one of its guards shared by the fewest clauses so far,
/// so that one common guard does not collect them all. False without a guard.
fn file_by_guard(by_guard: &mut ByGuard, guards: impl Iterator<Item = ClassId>, ci: usize) -> bool {
    let rarest = guards.min_by_key(|g| by_guard.get(g).map_or(0, Vec::len));
    rarest.is_some_and(|g| {
        by_guard.entry(g).or_default().push(ci);
        true
    })
}

/// `≤n role.qualifier`, as recorded on a node.
type Maximum = (Role, Option<ClassId>, u32);

/// For each node and blocker that the parent check refused, how many classes the
/// node had the last time. A log of the changes takes an abandoned branch back out.
#[derive(Debug, Default, Clone)]
struct RefusalHistory {
    classes: hashbrown::HashMap<(HNode, HNode), usize>,
    /// Each changed pair with the count it had before, oldest change first.
    log: Vec<((HNode, HNode), Option<usize>)>,
    /// How often the history was cleared. A mark from before a clear is void.
    clears: usize,
}

impl RefusalHistory {
    /// Record a refusal, and return the count of the pair's last one.
    fn note(&mut self, pair: (HNode, HNode), classes: usize) -> Option<usize> {
        let last = self.classes.insert(pair, classes);
        if last != Some(classes) {
            self.log.push((pair, last));
        }
        last
    }

    fn clear(&mut self) {
        self.classes.clear();
        self.log.clear();
        self.clears += 1;
    }

    fn mark(&self) -> (usize, usize) {
        (self.clears, self.log.len())
    }

    /// Undo the changes since `mark`. `classes_of` gives a node's restored number
    /// of classes, `None` for one that is gone. A pair first refused since then keeps
    /// an entry if both nodes remain, so that growth from here on is progress.
    fn undo_to(
        &mut self,
        (clears, len): (usize, usize),
        classes_of: impl Fn(HNode) -> Option<usize>,
    ) {
        let len = if clears == self.clears { len } else { 0 };
        if self.log.len() <= len {
            return;
        }
        let mut kept: Vec<((HNode, HNode), Option<usize>)> = Vec::new();
        for (pair, last) in self.log.drain(len..).rev() {
            if let Some(last) = last {
                self.classes.insert(pair, last);
                continue;
            }
            let restored = classes_of(pair.0).filter(|_| classes_of(pair.1).is_some());
            if let Some(restored) = restored {
                let classes = self.classes.get_mut(&pair).expect("a logged pair");
                *classes = restored.min(*classes);
                kept.push((pair, None));
            } else {
                self.classes.remove(&pair);
            }
        }
        // Still first refused since any earlier mark.
        self.log.append(&mut kept);
    }
}

/// #661: a blocked child may still owe its parent something: a rule over the
/// edge between them that puts a maximum on the parent, or demands a witness of
/// it. Index each such rule by its signed parent-to-child role and by what it
/// demands, so that a check meets only demands the two parents differ on.
#[derive(Debug, Default, Clone)]
struct ParentObligations {
    // #876: generation on these edges can become necessary after a
    // different child delivers a class or maximum to the blocker's parent.
    delivery_edges: hashbrown::HashSet<Role>,
    // A generator on this edge can trigger a maximum that counts
    // the predecessor. Used only for ordering (#876).
    return_maxima: hashbrown::HashMap<Role, hashbrown::HashSet<Role>>,
    maxima: hashbrown::HashMap<(Role, Maximum), Premises>,
    witnesses: hashbrown::HashMap<Role, WitnessRoles>,
}

/// The rules that demand a witness over one edge, by the role of the witness.
#[derive(Debug, Default, Clone)]
struct WitnessRoles {
    rules: Vec<(Role, Witnesses)>,
    /// The position in `rules`.
    at: hashbrown::HashMap<Role, usize>,
}

/// The rules that demand a witness on one role.
#[derive(Debug, Default, Clone)]
struct Witnesses {
    all: Premises,
    by_filler: hashbrown::HashMap<ClassId, Premises>,
}

/// Rules by a class they need at the parent.
#[derive(Debug, Default, Clone)]
struct Premises {
    guarded: ByGuard,
    /// Rules that need no class there.
    free: Vec<usize>,
}

impl Premises {
    fn insert(&mut self, ci: usize, cl: &DlClause, target: Var) {
        let guards = cl.body.iter().filter_map(|a| match a {
            Atom::Class(c, v) if *v == target => Some(*c),
            _ => None,
        });
        if !file_by_guard(&mut self.guarded, guards, ci) {
            self.free.push(ci);
        }
    }

    fn active<'a>(&'a self, labels: &'a [ClassId]) -> impl Iterator<Item = usize> + 'a {
        let free = self.free.iter().copied().inspect(|_| note_guard_work());
        free.chain(active(&self.guarded, labels))
    }
}

impl ParentObligations {
    fn insert(&mut self, edge: Role, ci: usize, cl: &DlClause) {
        match cl.head[0] {
            Atom::AtMost(role, qualifier, n, target) => {
                self.return_maxima.entry(edge).or_default().insert(role);
                let key = (edge, (role, qualifier, n));
                self.maxima.entry(key).or_default().insert(ci, cl, target);
            }
            Atom::Exists(role, filler, target) | Atom::AtLeast(role, Some(filler), _, target) => {
                let by_role = self.witnesses.entry(edge).or_default();
                let WitnessRoles { rules, at } = by_role;
                let at = *at.entry(role).or_insert_with(|| {
                    rules.push((role, Witnesses::default()));
                    rules.len() - 1
                });
                let rules = &mut rules[at].1;
                rules.all.insert(ci, cl, target);
                let same_filler = rules.by_filler.entry(filler).or_default();
                same_filler.insert(ci, cl, target);
            }
            _ => unreachable!("a parent obligation"),
        }
    }
}

/// Precompute one clause's [`ClauseMatchPlan`], or `None` if its body shape is
/// unsupported (mirrors the inline classification `match_body` used to do per
/// call): an equality body atom is unsupported, and a non-tree role-atom
/// structure makes `eval_order` refuse.
fn build_clause_match_plan(clause: &DlClause) -> Option<ClauseMatchPlan> {
    let mut x_classes: SmallVec<[ClassId; 4]> = SmallVec::new();
    let mut role_atoms: SmallVec<[(Role, Var, Var); 4]> = SmallVec::new();
    let mut other_classes: SmallVec<[(ClassId, Var); 4]> = SmallVec::new();
    for atom in &clause.body {
        match atom {
            Atom::Class(c, v) if *v == X => x_classes.push(*c),
            Atom::Role(r, u, v) => role_atoms.push((*r, *u, *v)),
            Atom::Class(c, v) => other_classes.push((*c, *v)),
            // Equality / inverse-equality bodies (and head-only atoms): later
            // phases — the inline matcher returned `None` here too.
            _ => return None,
        }
    }
    let (order, filters) = match eval_order(&role_atoms) {
        Ok((order, filters)) => {
            if trace_body_vars() {
                let vars = distinct_body_vars(&role_atoms);
                if vars > MAX_BODY_VARS {
                    eprintln!(
                        "[mbv] accepted body: vars={vars} role_atoms={} cap={}",
                        role_atoms.len(),
                        max_body_vars()
                    );
                }
            }
            (order, filters)
        }
        Err(reject) => {
            if trace_body_vars() {
                eprintln!(
                    "[mbv] refused body: vars={} role_atoms={} cap={} reason={reject:?}",
                    distinct_body_vars(&role_atoms),
                    role_atoms.len(),
                    max_body_vars()
                );
            }
            return None;
        }
    };
    Some(ClauseMatchPlan {
        x_classes,
        role_atoms,
        other_classes,
        order,
        filters,
    })
}

/// Sparse per-pair index **delta** for clauses appended AFTER a shared base
/// clause slice (the classify subsumption oracle's amortized path — see
/// `docs/superpowers/plans/2026-07-23-classify-clauseindex-amortization-plan.md`).
///
/// Where [`ClauseIndexes`] is dense (per-class / per-role `Vec`s over the whole
/// vocabulary), a delta holds only the handful of entries the appended clauses
/// contribute, grouped by trigger key. Trigger lookups consult the base index
/// first and then the delta, so the combined view is exactly what a full
/// [`build_clause_indexes`] over `base ++ extras` would produce (clause ids in
/// the delta are ascending and all `>=` the base length, matching the full
/// build's per-key ascending order). Both builders route every clause through
/// the SAME per-clause routine ([`index_one_clause`]) — the whole correctness
/// story for the amortization (advisor B1).
#[derive(Debug, Default, Clone)]
pub struct ClauseIndexDelta {
    /// Logical clause id of the first extra clause (`== base.len()`).
    base_len: usize,
    /// Match plan per extra clause, indexed by `ci - base_len`.
    match_plans: Vec<Option<ClauseMatchPlan>>,
    guarded_paths: GuardedPaths,
    /// `(key, clause ids)` pairs, one entry per distinct trigger key.
    x_trigger: Vec<(usize, Vec<usize>)>,
    succ_trigger: Vec<(usize, Vec<SuccReader>)>,
    role_trigger: Vec<(usize, Vec<usize>)>,
    role_back_trigger: Vec<(usize, Vec<LegReader>)>,
    inverse_first_trigger: Vec<(usize, Vec<usize>)>,
    pos_first_target_trigger: Vec<(usize, Vec<usize>)>,
    empty_body: Vec<usize>,
    nonhorn: Vec<(usize, Option<ClassId>)>,
    // #754: keep disjunctions out of Horn event dispatch. Only edge
    // returns with class alternatives can participate in the scoped guard.
    return_choices: hashbrown::HashMap<ClassId, SmallVec<[usize; 1]>>,
    parent_obligations: ParentObligations,
    /// #661: signed generating role -> oriented trigger edges.
    joint_readers: hashbrown::HashMap<Role, SmallVec<[JointReader; 1]>>,
    /// Pairwise disjointness contributed by the extra clauses (the per-pair
    /// `¬sup` clash pair; advisor B4 — consulted alongside the shared base
    /// set, never cloned into it).
    disjoint_pairs: Vec<(u32, u32)>,
}

impl ClauseIndexDelta {
    /// Position of `key` in one of the sparse trigger lists, or `None` when
    /// the key contributes nothing (the common case — a delta touches only a
    /// couple of keys, so this linear probe is one or two comparisons).
    #[inline]
    fn trigger_pos<T>(list: &[(usize, Vec<T>)], key: usize) -> Option<usize> {
        list.iter().position(|(k, _)| *k == key)
    }

    fn push_trigger<T: PartialEq>(list: &mut Vec<(usize, Vec<T>)>, key: usize, ci: T) {
        if let Some((_, cis)) = list.iter_mut().find(|(k, _)| *k == key) {
            // Same per-key dedup semantics as the dense builder: within one
            // clause the id repeats consecutively per key, so `last` suffices.
            if cis.last() != Some(&ci) {
                cis.push(ci);
            }
        } else {
            list.push((key, vec![ci]));
        }
    }
}

/// Storage-agnostic sink for the per-clause trigger selection: implemented by
/// the dense [`ClauseIndexes`] (base build) and the sparse [`ClauseIndexDelta`]
/// (per-pair extras), so both are populated by the IDENTICAL routine
/// ([`index_one_clause`]) and can never diverge on which entries a clause
/// shape contributes.
trait ClauseIndexSink {
    fn push_match_plan(&mut self, ci: usize, plan: Option<ClauseMatchPlan>);
    fn push_guarded_path(&mut self, ci: usize, plan: &ClauseMatchPlan);
    fn push_joint_reader(&mut self, role: Role, reader: JointReader);
    fn push_nonhorn(&mut self, ci: usize, anchor: Option<ClassId>);
    fn push_return_choice(&mut self, c: ClassId, ci: usize);
    fn push_parent_obligation(&mut self, edge: Role, ci: usize, cl: &DlClause);
    fn push_delivery_edge(&mut self, edge: Role);
    fn push_empty_body(&mut self, ci: usize);
    fn push_x_trigger(&mut self, key: usize, ci: usize);
    fn push_succ_trigger(&mut self, key: usize, reader: SuccReader);
    fn push_role_trigger(&mut self, key: usize, ci: usize);
    fn push_role_back_trigger(&mut self, key: usize, reader: LegReader);
    fn push_inverse_first_trigger(&mut self, key: usize, ci: usize);
    fn push_pos_first_target_trigger(&mut self, key: usize, ci: usize);
}

/// The entries filed under `key` in a base table and its per-pair delta.
fn triggered<'a, T: Copy>(
    table: &'a [Vec<T>],
    extra: &'a [(usize, Vec<T>)],
    key: usize,
) -> impl Iterator<Item = T> + Clone + 'a {
    let extra = ClauseIndexDelta::trigger_pos(extra, key).map(|at| &extra[at].1);
    table.get(key).into_iter().chain(extra).flatten().copied()
}

fn push_dense<T: Clone + PartialEq>(v: &mut Vec<Vec<T>>, key: usize, ci: T) {
    if key >= v.len() {
        v.resize(key + 1, Vec::new());
    }
    if v[key].last() != Some(&ci) {
        v[key].push(ci);
    }
}

/// How many of `clauses` the matcher refuses (no match plan, so they never fire):
/// [`ClauseIndexes::refused_clauses`] without building the indexes (#357).
#[must_use]
pub fn refused_clause_count(clauses: &[DlClause]) -> usize {
    clauses
        .iter()
        .filter(|c| build_clause_match_plan(c).is_none())
        .count()
}

impl ClauseIndexes {
    /// Clauses with no match plan: the matcher refuses their body (over the
    /// variable cap, disconnected, or an equality atom), so they never fire and
    /// their constraint is not enforced (#353). The clausifier splits over-cap
    /// bodies first, so this counts only what it could not split.
    #[must_use]
    pub fn refused_clauses(&self) -> usize {
        self.match_plans.iter().filter(|p| p.is_none()).count()
    }
}

impl ClauseIndexSink for ClauseIndexes {
    fn push_guarded_path(&mut self, ci: usize, plan: &ClauseMatchPlan) {
        self.guarded_paths.insert(ci, plan);
    }
    fn push_joint_reader(&mut self, role: Role, reader: JointReader) {
        self.joint_readers.entry(role).or_default().push(reader);
    }
    fn push_match_plan(&mut self, ci: usize, plan: Option<ClauseMatchPlan>) {
        debug_assert_eq!(
            self.match_plans.len(),
            ci,
            "match plans are pushed in clause order"
        );
        self.match_plans.push(plan);
    }
    fn push_nonhorn(&mut self, ci: usize, anchor: Option<ClassId>) {
        self.nonhorn.push((ci, anchor));
    }
    fn push_parent_obligation(&mut self, edge: Role, ci: usize, cl: &DlClause) {
        self.parent_obligations.insert(edge, ci, cl);
    }
    fn push_return_choice(&mut self, c: ClassId, ci: usize) {
        self.return_choices.entry(c).or_default().push(ci);
    }
    fn push_delivery_edge(&mut self, edge: Role) {
        self.parent_obligations.delivery_edges.insert(edge);
    }
    fn push_empty_body(&mut self, ci: usize) {
        self.empty_body.push(ci);
    }
    fn push_x_trigger(&mut self, key: usize, ci: usize) {
        push_dense(&mut self.x_trigger, key, ci);
    }
    fn push_succ_trigger(&mut self, key: usize, reader: SuccReader) {
        push_dense(&mut self.succ_trigger, key, reader);
    }
    fn push_role_trigger(&mut self, key: usize, ci: usize) {
        push_dense(&mut self.role_trigger, key, ci);
    }
    fn push_role_back_trigger(&mut self, key: usize, reader: LegReader) {
        push_dense(&mut self.role_back_trigger, key, reader);
    }
    fn push_inverse_first_trigger(&mut self, key: usize, ci: usize) {
        push_dense(&mut self.inverse_first_trigger, key, ci);
    }
    fn push_pos_first_target_trigger(&mut self, key: usize, ci: usize) {
        push_dense(&mut self.pos_first_target_trigger, key, ci);
    }
}

impl ClauseIndexSink for ClauseIndexDelta {
    fn push_guarded_path(&mut self, ci: usize, plan: &ClauseMatchPlan) {
        self.guarded_paths.insert(ci, plan);
    }
    fn push_joint_reader(&mut self, role: Role, reader: JointReader) {
        self.joint_readers.entry(role).or_default().push(reader);
    }
    fn push_match_plan(&mut self, ci: usize, plan: Option<ClauseMatchPlan>) {
        debug_assert_eq!(
            self.base_len + self.match_plans.len(),
            ci,
            "extra match plans are pushed in clause order from base_len"
        );
        self.match_plans.push(plan);
    }
    fn push_nonhorn(&mut self, ci: usize, anchor: Option<ClassId>) {
        self.nonhorn.push((ci, anchor));
    }
    fn push_parent_obligation(&mut self, edge: Role, ci: usize, cl: &DlClause) {
        self.parent_obligations.insert(edge, ci, cl);
    }
    fn push_return_choice(&mut self, c: ClassId, ci: usize) {
        self.return_choices.entry(c).or_default().push(ci);
    }
    fn push_delivery_edge(&mut self, edge: Role) {
        self.parent_obligations.delivery_edges.insert(edge);
    }
    fn push_empty_body(&mut self, ci: usize) {
        self.empty_body.push(ci);
    }
    fn push_x_trigger(&mut self, key: usize, ci: usize) {
        Self::push_trigger(&mut self.x_trigger, key, ci);
    }
    fn push_succ_trigger(&mut self, key: usize, reader: SuccReader) {
        Self::push_trigger(&mut self.succ_trigger, key, reader);
    }
    fn push_role_trigger(&mut self, key: usize, ci: usize) {
        Self::push_trigger(&mut self.role_trigger, key, ci);
    }
    fn push_role_back_trigger(&mut self, key: usize, reader: LegReader) {
        Self::push_trigger(&mut self.role_back_trigger, key, reader);
    }
    fn push_inverse_first_trigger(&mut self, key: usize, ci: usize) {
        Self::push_trigger(&mut self.inverse_first_trigger, key, ci);
    }
    fn push_pos_first_target_trigger(&mut self, key: usize, ci: usize) {
        Self::push_trigger(&mut self.pos_first_target_trigger, key, ci);
    }
}

/// Index ONE clause (logical id `ci`) into `sink`: the match-plan entry plus
/// every trigger entry its body contributes. This is the single copy of the
/// per-clause trigger-selection logic — the base [`build_clause_indexes`]
/// and the per-pair [`build_clause_index_delta`] both call it, so the delta
/// is consistent with the base build by construction (the amortization's
/// correctness crux; a missed entry here would be a clause that never fires
/// = a silently missed subsumption).
fn index_one_clause<S: ClauseIndexSink>(
    sink: &mut S,
    ci: usize,
    cl: &DlClause,
    sym: Option<&RoleHierarchy>,
) {
    // Per-clause match plan for ALL clauses (by global clause id) — `match_body`
    // fires on both Horn (`fire_clause`) and non-Horn (`find_open_disjunction`)
    // clauses, so this is not gated on `is_horn`.
    let plan = build_clause_match_plan(cl);
    // A one-edge body can read the child in either direction. Orient
    // the key from the head variable (parent) towards the trigger.
    if let [
        Atom::AtMost(_, _, _, target)
        | Atom::Exists(_, _, target)
        | Atom::AtLeast(_, Some(_), 1.., target),
    ] = cl.head.as_slice()
        && let Some(p) = &plan
        && let &[(role, from, to)] = p.role_atoms.as_slice()
        && from != to
        && (*target == from || *target == to)
        && p.other_classes.iter().all(|&(_, v)| v == from || v == to)
        && cl
            .body
            .iter()
            .any(|a| matches!(a, Atom::Class(_, v) if v != target))
    {
        let edge = if from == *target { role } else { role.flip() };
        sink.push_parent_obligation(edge, ci, cl);
        if let Some(h) = sym {
            for sub in h.signed_sub_roles(edge).filter(|&r| r != edge) {
                sink.push_parent_obligation(sub, ci, cl);
            }
        }
    }
    if let Some(p) = &plan
        && let &[(role, from, to)] = p.role_atoms.as_slice()
        && from != to
    {
        for h in &cl.head {
            let (Atom::Class(_, target) | Atom::AtMost(_, _, _, target)) = *h else {
                continue;
            };
            if (target == from || target == to)
                && cl
                    .body
                    .iter()
                    .any(|a| matches!(a, Atom::Class(_, v) if *v != target))
            {
                let edge = if from == target { role } else { role.flip() };
                sink.push_delivery_edge(edge);
                if let Some(h) = sym {
                    for sub in h.signed_sub_roles(edge).filter(|&r| r != edge) {
                        sink.push_delivery_edge(sub);
                    }
                }
            }
        }
    }
    // #876: a joint rule can constrain another node through any arm.
    // Ignore heads confined to the trigger itself.
    if let Some(p) = &plan
        && p.order.len() >= 2
        && p.filters.is_empty()
    {
        for &(role, from, to) in &p.role_atoms {
            for (edge, centre, arm, reversed) in
                [(role, from, to, false), (role.flip(), to, from, true)]
            {
                // Leave linear denials on the guard-class path index (#836).
                let context = if cl.head.is_empty() {
                    p.role_atoms
                        .iter()
                        .any(|&(_, u, v)| u == centre && v != arm)
                        && !reversed
                } else {
                    p.other_edges(centre, arm).next().is_some()
                };
                if !context || !p.joint_trigger(to, reversed, &cl.head) {
                    continue;
                }
                let reader = JointReader { ci, centre, arm };
                sink.push_joint_reader(edge, reader);
                if let Some(h) = sym {
                    for sub in h.signed_sub_roles(edge).filter(|&r| r != edge) {
                        sink.push_joint_reader(sub, reader);
                    }
                }
            }
        }
    }
    // Only a denial can clash directly at the end of the path. Tracking
    // every positive rule duplicates recursive subtrees even for a rule
    // whose premise can never fire (the #661 two-child regression).
    if cl.head.is_empty()
        && let Some(p) = &plan
    {
        sink.push_guarded_path(ci, p);
    }
    if cl.is_horn()
        && let Some(p) = &plan
    {
        push_neighbour_readers(sink, ci, p, sym);
    }
    sink.push_match_plan(ci, plan);
    if !cl.is_horn() {
        // Record the disjunctive clause with its first X-class anchor (or
        // `None`) so `find_open_disjunction` scans only this list and skips
        // anchored clauses absent from a node's label via an O(1) check.
        let anchor = cl.body.iter().find_map(|a| match a {
            Atom::Class(c, v) if *v == X => Some(*c),
            _ => None,
        });
        sink.push_nonhorn(ci, anchor);
        if cl.head.iter().all(|atom| matches!(atom, Atom::Class(..)))
            && cl.body.iter().any(|atom| matches!(atom, Atom::Role(..)))
        {
            for atom in &cl.body {
                if let Atom::Class(c, _) = atom {
                    sink.push_return_choice(*c, ci);
                }
            }
        }
        return;
    }
    if cl.body.is_empty() {
        sink.push_empty_body(ci);
        return;
    }
    for atom in &cl.body {
        match atom {
            Atom::Class(c, v) if *v == X => sink.push_x_trigger(c.index() as usize, ci),
            Atom::Role(r, u, _) if *u == X => {
                sink.push_role_trigger(role_id_index(*r), ci);
                // SUB-ROLE WIDENING (#128). `Event::Edge` dispatches on the EDGE's
                // role id, so a clause filed only under its body role `S` is never
                // woken by an `R`-edge with `R ⊑ S` — even though `role_matches`,
                // once the hierarchy is threaded, accepts that edge. File the clause
                // under every sub-role too, so the dispatch can find it.
                //
                // Trigger keys are POLARITY-FREE (`role_id_index` maps both
                // `Named(x)` and `Inverse(x)` to `x`), so only the role id matters
                // here; `role_matches` still enforces polarity at match time.
                //
                // `sub_roles` is reflexive, so `r` itself reappears — `push_trigger`
                // dedups consecutive repeats per key, and the explicit skip keeps the
                // intent readable rather than relying on that.
                if let Some(h) = sym {
                    // #177: widened over the SIGNED closure — a polarity-crossing sub
                    // (e.g. tpo⁻ ⊑ setRelation via an inverse pair) shares its
                    // polarity-free trigger KEY with its id, so filing under signed
                    // subs' ids is what lets the dispatch find the clause.
                    for sub in h.signed_sub_roles(*r).map(owl_dl_core::ir::Role::role_id) {
                        if sub != r.role_id() {
                            sink.push_role_trigger(sub.index() as usize, ci);
                        }
                    }
                }
                // First-leg inverse OR symmetric role: must fire at the
                // edge TARGET. For inverse roles, the incoming edge `src—p→tgt`
                // gives `tgt` an `Inverse(p)`-successor. For symmetric roles,
                // `p ≡ p⁻` so the incoming forward edge is also a reverse
                // traversal — trigger at `tgt` too.
                let is_symmetric = sym.is_some_and(|h| h.is_symmetric(r.role_id()));
                if r.is_inverse() || is_symmetric {
                    sink.push_inverse_first_trigger(role_id_index(*r), ci);
                    // Same sub-role widening as `role_trigger` above, and for the same
                    // reason: this table is ALSO looked up under the EDGE's role id at
                    // dispatch, so a clause filed only under `S` is never woken at the
                    // target by an `R`-edge with `R ⊑ S`. Missing this left the identical
                    // bug one indirection away, covered by
                    // `a_sub_role_edge_wakes_an_inverse_first_leg_clause`.
                    //
                    // Widening here can only cause EXTRA `fire_clause` calls, which
                    // `match_body` then rejects — sound. Under-widening is the bug.
                    if let Some(h) = sym {
                        // #177: widened over the SIGNED closure — a polarity-crossing sub
                        // (e.g. tpo⁻ ⊑ setRelation via an inverse pair) shares its
                        // polarity-free trigger KEY with its id, so filing under signed
                        // subs' ids is what lets the dispatch find the clause.
                        for sub in h.signed_sub_roles(*r).map(owl_dl_core::ir::Role::role_id) {
                            if sub != r.role_id() {
                                sink.push_inverse_first_trigger(sub.index() as usize, ci);
                            }
                        }
                    }
                }
                // #135, the MIRROR of the arm above: a POSITIVE first leg
                // `Role(Named(r), X, v)` is satisfied at the TARGET of an
                // INVERSE-polarity edge (`src —r⁻→ tgt` is `r(tgt, src)`), and
                // `role_trigger` only fires at the SOURCE — so a chain like
                // `r ∘ p ⊑ p` never wakes at the witness a `∃r⁻`-lowering
                // created, and the wedge misses a pair `subclass` proves.
                // Filed in a SEPARATE table whose dispatch is gated on
                // `role.is_inverse()`, so the (overwhelmingly common) ontology
                // with no inverse-polarity edges pays zero extra fires.
                // Symmetric first legs are excluded — the arm above already
                // files them target-side for every edge polarity.
                if !r.is_inverse() && !is_symmetric {
                    sink.push_pos_first_target_trigger(role_id_index(*r), ci);
                    // Same sub-role widening, same reason as both siblings above.
                    if let Some(h) = sym {
                        // #177: widened over the SIGNED closure — a polarity-crossing sub
                        // (e.g. tpo⁻ ⊑ setRelation via an inverse pair) shares its
                        // polarity-free trigger KEY with its id, so filing under signed
                        // subs' ids is what lets the dispatch find the clause.
                        for sub in h.signed_sub_roles(*r).map(owl_dl_core::ir::Role::role_id) {
                            if sub != r.role_id() {
                                sink.push_pos_first_target_trigger(sub.index() as usize, ci);
                            }
                        }
                    }
                }
            }
            // Atoms away from `X` are filed by `push_neighbour_readers`; head-only
            // atoms never appear in a (Horn) body.
            _ => {}
        }
    }
}

/// File the body atoms of clause `ci` that do not start at `X`: `succ_trigger` for a class
/// and `role_back_trigger` for a role.
fn push_neighbour_readers<S: ClauseIndexSink>(
    sink: &mut S,
    ci: usize,
    plan: &ClauseMatchPlan,
    sym: Option<&RoleHierarchy>,
) {
    let ci = u32::try_from(ci).expect("clause count fits u32");
    for &(c, var) in &plan.other_classes {
        // No atom binds `var`: the body never matches.
        let Some((role, u, _)) = plan.binding_atom(var) else {
            continue;
        };
        let reader = SuccReader {
            ci,
            var,
            role,
            deep: u != X,
            turns: role.is_inverse() || sym.is_some_and(|h| h.is_symmetric(role.role_id())),
        };
        sink.push_succ_trigger(c.index() as usize, reader);
    }
    let class_at = |v: Var| {
        let mut classes = plan.other_classes.iter();
        classes.find(|&&(_, w)| w == v).map(|&(c, _)| c)
    };
    for &(role, var, to) in plan.role_atoms.iter().filter(|&&(_, u, _)| u != X) {
        let reader = LegReader {
            ci,
            var,
            role,
            at_source: class_at(var),
            at_target: class_at(to),
        };
        sink.push_role_back_trigger(role_id_index(role), reader);
        // Widened over the signed sub-roles like `role_trigger` (#128, #177).
        for sub in sym.into_iter().flat_map(|h| h.signed_sub_roles(role)) {
            if sub.role_id() != role.role_id() {
                sink.push_role_back_trigger(role_id_index(sub), reader);
            }
        }
    }
}

/// Build the [`ClauseIndexes`] for the Horn clauses. Non-Horn clauses
/// are branch points handled by `find_open_disjunction`, not indexed.
///
/// `sym` supplies the role hierarchy so that first-leg forward atoms on
/// SYMMETRIC roles are also indexed in `inverse_first_trigger` — the same
/// mechanism that fires inverse first-legs at the edge target (Part 1).
/// Pass `None` when the hierarchy is not yet available (construction time);
/// call [`HyperEngine::with_sub_roles`] afterwards to rebuild with symmetry.
#[must_use]
pub fn build_clause_indexes(clauses: &[DlClause], sym: Option<&RoleHierarchy>) -> ClauseIndexes {
    let mut ix = ClauseIndexes {
        match_plans: Vec::with_capacity(clauses.len()),
        ..ClauseIndexes::default()
    };
    for (ci, cl) in clauses.iter().enumerate() {
        index_one_clause(&mut ix, ci, cl, sym);
    }
    ix.built_len = clauses.len();
    ix
}

/// What [`HyperEngine::new_seeded_shared`] reads off its clauses, built once for all
/// engines over them.
#[derive(Debug)]
pub struct SeededIndexes {
    clauses: std::sync::Arc<ClauseIndexes>,
    disjoint_pairs: std::sync::Arc<DisjointPairs>,
}

impl SeededIndexes {
    /// The indexes of `clauses` under `hierarchy`.
    #[must_use]
    pub fn build(clauses: &[DlClause], hierarchy: Option<&RoleHierarchy>) -> Self {
        Self {
            clauses: std::sync::Arc::new(build_clause_indexes(clauses, hierarchy)),
            disjoint_pairs: std::sync::Arc::new(build_disjoint_pairs(clauses)),
        }
    }
}

/// Append ONE extra clause's entries (logical id `ci`) to an already-built
/// dense [`ClauseIndexes`] — the shared-base pre-application hook used by
/// `HyperCache::build` for the classify-labels Q-clause. Routes through the
/// same [`index_one_clause`] as the base build, so the pre-applied entry
/// carries BOTH the trigger entries and the `match_plans[ci]` entry (a
/// trigger without a plan panics/no-ops in `match_body` — advisor B1).
pub fn index_extra_clause(
    ix: &mut ClauseIndexes,
    ci: usize,
    cl: &DlClause,
    sym: Option<&RoleHierarchy>,
) {
    index_one_clause(ix, ci, cl, sym);
}

/// Build the sparse per-pair [`ClauseIndexDelta`] for `extras` appended after
/// a base slice of length `base_len` (extra clause `i` has logical id
/// `base_len + i`). Every clause goes through [`index_one_clause`] — the
/// identical routine as [`build_clause_indexes`] — plus the same pairwise
/// disjointness extraction as [`build_disjoint_pairs`].
#[must_use]
pub fn build_clause_index_delta(
    base_len: usize,
    extras: &[DlClause],
    sym: Option<&RoleHierarchy>,
) -> ClauseIndexDelta {
    let mut delta = ClauseIndexDelta {
        base_len,
        ..ClauseIndexDelta::default()
    };
    for (i, cl) in extras.iter().enumerate() {
        index_one_clause(&mut delta, base_len + i, cl, sym);
        if let Some(pair) = disjoint_pair_of(cl)
            && !delta.disjoint_pairs.contains(&pair)
        {
            delta.disjoint_pairs.push(pair);
        }
    }
    delta
}

/// The normalized class-disjointness pairs [`build_disjoint_pairs`] returns, with
/// each class's partners listed. The MRV refutation check
/// ([`HyperEngine::mrv_disjunct_refuted`]) walks `c`'s partners instead of probing
/// every label of the node against `c` in a hashed set, which was about half of
/// `ore_ont_10517`'s classify (#371). The partner lists are built from the pairs on
/// first use: built eagerly they cost ~64 MB on `ore_ont_16632`, whose `consistent`
/// never reaches the check, and that was enough to push it over an 8 GB address-space
/// cap. Equality and membership are over the pairs.
#[derive(Clone, Debug, Default)]
pub struct DisjointPairs {
    set: hashbrown::HashSet<(u32, u32)>,
    partners: std::sync::OnceLock<hashbrown::HashMap<u32, smallvec::SmallVec<[u32; 2]>>>,
}

impl DisjointPairs {
    /// Whether the normalized pair `(lo, hi)` is disjoint.
    #[must_use]
    pub fn contains(&self, pair: &(u32, u32)) -> bool {
        self.set.contains(pair)
    }

    /// Whether there are no pairs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    /// The number of pairs.
    #[must_use]
    pub fn len(&self) -> usize {
        self.set.len()
    }

    /// Add the normalized pair `(lo, hi)`; `false` when it was already present.
    pub fn insert(&mut self, (lo, hi): (u32, u32)) -> bool {
        if !self.set.insert((lo, hi)) {
            return false;
        }
        // Rebuilt from the set on the next `partners` call.
        self.partners = std::sync::OnceLock::new();
        true
    }

    /// The class indices disjoint with class index `c`.
    #[must_use]
    pub fn partners(&self, c: u32) -> &[u32] {
        let map = self.partners.get_or_init(|| {
            let mut map: hashbrown::HashMap<u32, smallvec::SmallVec<[u32; 2]>> =
                hashbrown::HashMap::new();
            for &(lo, hi) in &self.set {
                map.entry(lo).or_default().push(hi);
                map.entry(hi).or_default().push(lo);
            }
            map
        });
        map.get(&c).map_or(&[], |v| v.as_slice())
    }
}

impl PartialEq for DisjointPairs {
    fn eq(&self, other: &Self) -> bool {
        self.set == other.set
    }
}

impl Eq for DisjointPairs {}

impl Extend<(u32, u32)> for DisjointPairs {
    fn extend<I: IntoIterator<Item = (u32, u32)>>(&mut self, iter: I) {
        for pair in iter {
            self.insert(pair);
        }
    }
}

/// Extract pairwise class disjointness from the clause set. A clause
/// encodes `a ⊓ b ⊑ ⊥` (disjointness of `a`, `b`) iff it is **⊥-headed**
/// (`head.is_empty()`) and its body is **exactly two `Class` atoms on the
/// same variable** with distinct classes. Nothing else qualifies: a unary
/// `{A(X)} → ⊥` means "A is unsatisfiable" (not a pair), and a role-spanning
/// body (`{A(X), R(X,Y), B(Y)} → ⊥`) is not a pairwise disjointness. Pairs
/// are stored normalized (`lo.index() < hi.index()`).
pub fn build_disjoint_pairs(clauses: &[DlClause]) -> DisjointPairs {
    let mut set = DisjointPairs::default();
    for cl in clauses {
        if let Some(pair) = disjoint_pair_of(cl) {
            set.insert(pair);
        }
    }
    set
}

/// The normalized disjointness pair one clause encodes, or `None` when the
/// clause is not a ⊥-headed two-`Class`-same-variable clash. The single copy
/// of the pair-extraction rule — shared by the base [`build_disjoint_pairs`]
/// and the per-pair [`build_clause_index_delta`] so both agree by construction.
fn disjoint_pair_of(cl: &DlClause) -> Option<(u32, u32)> {
    if !cl.head.is_empty() || cl.body.len() != 2 {
        return None;
    }
    if let (Atom::Class(a, va), Atom::Class(b, vb)) = (cl.body[0], cl.body[1])
        && va == vb
        && a != b
    {
        let (lo, hi) = (a.index().min(b.index()), a.index().max(b.index()));
        return Some((lo, hi));
    }
    None
}

/// Divergence predicate (Lever #1): a wedge search is making no progress toward a
/// satisfying completion when, over a window of `db` branches, ~all failed
/// (`dr`/`db` ≥ θ) at saturated branch depth. θ = 0.98.
///
/// NOTE: an earlier `model_grew` clause was DROPPED — the #2 reuse probe showed the
/// divergence is THRASHING through a tiny state set at STABLE node count (not
/// unbounded growth), so a growth clause never fires. The discriminator against a
/// converging Unsat proof (which also has restores≈branches at depth) is the WINDOW
/// SIZE `N`: a real proof terminates within `N` branches; only a search still
/// all-failing-at-cap after `N` branches is cut. `N` is tuned via the corpus MISSED
/// gate (raise until no real subsumption proof is cut).
fn is_diverging(db: u64, dr: u64, depth_saturated: bool) -> bool {
    depth_saturated && db > 0 && dr.saturating_mul(100) >= db.saturating_mul(98)
}

/// Which of the blocking guards that can be dropped after a stall an attempt runs
/// with, in the order in which attempts can come. An `Unsat` is sound under each:
/// a guard only decides how much of the graph is expanded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BlockGuards {
    /// All three checks: guarded paths (#836), parent obligations (#839) and
    /// joint readers (#837).
    All,
    /// Keep guarded paths and joint readers. If that stalls too, swap the path
    /// check for the parent check.
    WithoutParent,
    /// Keep parent obligations and joint readers. If that stalls too, swap the
    /// parent check for the path check.
    WithoutPath,
    /// The checks of [`Self::WithoutParent`], with nothing left to swap.
    WithoutParentLast,
    /// The checks of [`Self::WithoutPath`], with nothing left to swap.
    WithoutPathLast,
    /// The joint reader check only.
    JointOnly,
    /// No droppable guards: the blocking rule before #837.
    Neither,
}

impl BlockGuards {
    /// The guards to try after an attempt with these stalled on `refusals`, or
    /// `None` when no guard refused a block, so that a retry would repeat it.
    ///
    /// Of the path and parent checks, first drop the one that refused more
    /// candidates (the parent check on ties), since the other may hold an
    /// independent proof. If that one stalls the retry, swap the two, since
    /// the dropped one may have stalled only together with it. Without a refusal of its
    /// own it has nothing to add: the swap would repeat the first attempt.
    /// The joint reader goes last.
    #[must_use]
    pub fn weaker(self, refusals: GuardRefusals) -> Option<Self> {
        let GuardRefusals {
            path,
            parent,
            joint,
        } = refusals;
        if refusals.path_or_parent() {
            return Some(match self {
                Self::All if path == 0 => Self::WithoutParentLast,
                Self::All if parent == 0 => Self::WithoutPathLast,
                Self::All if parent >= path => Self::WithoutParent,
                Self::All => Self::WithoutPath,
                Self::WithoutParent => Self::WithoutPathLast,
                Self::WithoutPath => Self::WithoutParentLast,
                _ => Self::JointOnly,
            });
        }
        joint.then_some(Self::Neither)
    }
}

/// #896: for each class, the labels of a node that has it in some graph checked to be a
/// model. Shared by the probes of one clause set.
#[derive(Debug)]
pub struct VerifiedNodes {
    /// The probes' own class, which means nothing to another probe.
    query: ClassId,
    labels: std::sync::Mutex<hashbrown::HashMap<ClassId, std::sync::Arc<[ClassId]>>>,
}

impl VerifiedNodes {
    /// For probes that ask with `query` at the root.
    #[must_use]
    pub fn new(query: ClassId) -> Self {
        Self {
            query,
            labels: std::sync::Mutex::default(),
        }
    }

    fn get(&self, class: ClassId) -> Option<std::sync::Arc<[ClassId]>> {
        let known = self.labels.lock();
        let known = known.unwrap_or_else(std::sync::PoisonError::into_inner);
        known.get(&class).cloned()
    }

    /// The node with the fewest labels is kept: every other label has to be tested.
    fn add(&self, labels: &[ClassId]) {
        let own = labels.iter().copied().filter(|&c| c != self.query);
        let labels: std::sync::Arc<[ClassId]> = own.collect();
        let known = self.labels.lock();
        let mut known = known.unwrap_or_else(std::sync::PoisonError::into_inner);
        for &c in &*labels {
            let kept = known.entry(c).or_insert_with(|| labels.clone());
            if labels.len() < kept.len() {
                *kept = labels.clone();
            }
        }
    }
}

/// #892: what becomes of a graph that is not a model when the time runs out while labels are
/// added to make it one ([`HyperEngine::enable_deep_bodies`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutOfTime {
    /// It is invalid.
    Invalid,
    /// It counts as not judged, so the caller goes on trusting it and says so.
    Unjudged,
}

/// #896: which blockers the second search refuses for a node.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Refuse {
    #[default]
    None,
    /// All but those that [`HyperEngine::blocks_equally`] accepts.
    Unequal,
    /// Those too (#892): a body of two or more steps can tell such a pair apart.
    All,
}

/// #896: how many rounds plus nodes [`HyperEngine::repair_blocks`] may take. Where a repair
/// works, a dozen do. Where it needs more, the blocks it takes away come back one step
/// further down, hundreds of them, at ten times the cost of the first search
/// (`ore_ont_1603`).
const MOST_REPAIR_WORK: usize = 16;

/// #896: the second search may match clauses this many times as often as the first, or as
/// [`LEAST_REPAIR_MATCHES`] if that was less. A count, so the answer does not depend on the
/// clock; past it the first answer stands and the caller asks the main tableau.
const MOST_REPAIR_MATCHES: u64 = 64;
const LEAST_REPAIR_MATCHES: u64 = 1_000;

/// Refusals of the droppable guards in one attempt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuardRefusals {
    path: usize,
    parent: usize,
    joint: bool,
}

impl GuardRefusals {
    /// Those of an attempt that began on a graph built with `base`'s refusals.
    #[must_use]
    pub fn on(self, base: Self) -> Self {
        Self {
            path: self.path + base.path,
            parent: self.parent + base.parent,
            joint: self.joint || base.joint,
        }
    }

    /// Whether the path check or the parent obligation check refused a block.
    #[must_use]
    pub fn path_or_parent(self) -> bool {
        self.path + self.parent > 0
    }
}

impl<'c> HyperEngine<'c> {
    /// Choose the droppable guards. Set them before the engine runs, and build a
    /// fresh engine to weaken them: the graph keeps what the old guards expanded.
    pub fn set_block_guards(&mut self, guards: BlockGuards) {
        use BlockGuards::{JointOnly, Neither, WithoutParentLast, WithoutPathLast};
        use BlockGuards::{WithoutParent, WithoutPath};
        let count = std::cell::Cell::default;
        let few = matches!(guards, JointOnly | Neither);
        let path = !few && !matches!(guards, WithoutPath | WithoutPathLast);
        let parent = !few && !matches!(guards, WithoutParent | WithoutParentLast);
        self.block_guards = guards;
        self.path_refused = path.then(count);
        self.parent_refused = parent.then(count);
        self.joint_refused = (guards != Neither).then(std::cell::Cell::default);
    }

    /// The guards to retry a stalled run with, or `None` when no guard
    /// refused a block, so that a retry would repeat the same run.
    #[must_use]
    pub fn weaker_guards(&self) -> Option<BlockGuards> {
        self.block_guards.weaker(self.guard_refusals())
    }

    /// What the droppable guards refused in this attempt, cached witnesses included.
    #[must_use]
    pub fn guard_refusals(&self) -> GuardRefusals {
        GuardRefusals {
            path: self.path_refusals(),
            parent: self.parent_refusals(),
            joint: (self.joint_refused.as_ref()).is_some_and(std::cell::Cell::get),
        }
    }

    fn parent_refusals(&self) -> usize {
        self.parent_refused.as_ref().map_or(0, std::cell::Cell::get)
    }

    fn path_refusals(&self) -> usize {
        self.path_refused.as_ref().map_or(0, std::cell::Cell::get)
    }

    /// Decide on a fresh engine. On a stall, retry with
    /// [`Self::weaker_guards`]. Each attempt owns its graph, counters and slice.
    ///
    /// `deadline` ends the first attempt; a retry gets the same slice again, but
    /// never past `hard`, the caller's overall limit, and none starts after it.
    pub fn probe_with_fallback(
        build: impl Fn() -> Self,
        depth: usize,
        deadline: Option<Instant>,
        hard: Option<Instant>,
    ) -> (HyperResult, Self) {
        Self::probe_level_with_fallback(build, depth, deadline, hard, false)
    }

    /// Like [`Self::probe_with_fallback`], but a shallow pair probe can
    /// return a clock stall to iterative deepening for another guarded run.
    pub fn probe_level_with_fallback(
        build: impl Fn() -> Self,
        depth: usize,
        deadline: Option<Instant>,
        hard: Option<Instant>,
        has_deeper_level: bool,
    ) -> (HyperResult, Self) {
        Self::probe_attempts(build, deadline, hard, has_deeper_level, |engine, end| {
            engine.decide_with_deadline(depth, end)
        })
    }

    /// [`Self::probe_guarded`], and where its `Sat` rests on a graph that is not a model
    /// (#896, [`Self::enable_invalid_repair`]), the same search again, which now undoes the
    /// blocks at fault before it accepts a branch ([`Self::repair_blocks`]). The second
    /// answer replaces the first only if it is `Unsat`, which refusing a block cannot cause,
    /// or, where the clauses state the whole ontology, a `Sat` whose graph passes the whole
    /// check. Otherwise, also after [`MOST_REPAIR_MATCHES`], the first stands, invalid as it
    /// is.
    fn probe_attempts(
        build: impl Fn() -> Self,
        deadline: Option<Instant>,
        hard: Option<Instant>,
        has_deeper_level: bool,
        mut decide: impl FnMut(&mut Self, Option<Instant>) -> HyperResult,
    ) -> (HyperResult, Self) {
        let start = Instant::now();
        let budget = deadline.map(|end| end.saturating_duration_since(start));
        let (result, mut engine) =
            Self::probe_guarded(&build, deadline, hard, has_deeper_level, &mut decide);
        if result != HyperResult::Sat
            || !engine.repair_invalid
            || engine.last_block_verdict != Some(BlockExitVerdict::Invalid)
            || past(hard)
        {
            return (result, engine);
        }
        if engine.repaired_sat
            && let Some((nodes, class)) = &engine.verified
            && let Some(labels) = nodes.get(*class)
        {
            engine.borrowed_labels = Some(labels);
            engine.last_block_verdict = Some(BlockExitVerdict::Validated);
            crate::note_wedge_model_repaired();
            return (result, engine);
        }
        let ix = engine.validate_index();
        let faults = engine.block_faults(&ix);
        if faults.blocked.len() + faults.open.len() > MOST_REPAIR_WORK {
            return (result, engine);
        }
        let dropped_time = start.elapsed();
        let time = engine.repair_time.clone();
        let left = time.as_ref().map(|t| t.left());
        if left.is_some_and(|left| left.is_zero()) {
            return (result, engine);
        }
        let _charge = time.as_ref().map(|t| t.charge());
        let mut again = build();
        again.set_block_guards(engine.block_guards);
        again.equal_only = Some(Vec::new());
        let first = engine.stats.match_attempts.max(LEAST_REPAIR_MATCHES);
        let most = first.saturating_mul(MOST_REPAIR_MATCHES);
        again.most_matches = most.min(again.most_matches);
        let slice_end = budget.map(|slice| Instant::now() + slice);
        let limit_end = left.map(|left| Instant::now() + left);
        let end = earlier(earlier(slice_end, limit_end), hard);
        let answer = decide(&mut again, end);
        // Beside a deep body no model was checked before, so one that is checked now is worth
        // at least as much as the unchecked ones taken until then, whatever the clauses leave out.
        let model = (engine.repaired_sat || engine.judges_deep(&ix))
            && answer == HyperResult::Sat
            && again.last_block_verdict == Some(BlockExitVerdict::Validated);
        if answer != HyperResult::Unsat && !model {
            engine.dropped_time += start.elapsed().saturating_sub(dropped_time);
            return (result, engine);
        }
        again.dropped_time = dropped_time;
        crate::note_wedge_model_repaired();
        // A cut on the way to the first answer stays reported.
        again.refire_cut |= model && engine.refire_cut;
        if model && !again.refire_cut {
            again.leave_verified_nodes();
        }
        (answer, again)
    }

    /// Add the nodes of this graph to [`Self::share_verified_nodes`]'s, if the block check
    /// passes it: every clause holds at each of them.
    fn leave_verified_nodes(&mut self) {
        let Some((known, _)) = self.verified.clone() else {
            return;
        };
        let ix = self.validate_index();
        if let Some(nodes) = self.nodes_of_the_model(&ix) {
            for n in nodes {
                known.add(&self.nodes[n.index()].labels);
            }
        }
    }

    fn probe_guarded(
        build: impl Fn() -> Self,
        deadline: Option<Instant>,
        hard: Option<Instant>,
        has_deeper_level: bool,
        mut decide: impl FnMut(&mut Self, Option<Instant>) -> HyperResult,
    ) -> (HyperResult, Self) {
        let start = Instant::now();
        let budget = deadline.map(|end| end.saturating_duration_since(start));
        let mut dropped_time = std::time::Duration::ZERO;
        let mut engine = build();
        let mut result = decide(&mut engine, deadline);
        let mut cut = false;
        let mut woke_stall = false;
        while result == HyperResult::Stalled {
            // Neither a weaker Sat nor a replay without rechecks should
            // end deepening when the shallow slice cut a parent check.
            let parent_timeout = engine.parent_refusals() > 0 && engine.stats().deadline_cut;
            if parent_timeout && has_deeper_level {
                engine.dropped_time = dropped_time;
                return (result, engine);
            }
            // On the last level even a completed replay cannot recover
            // the guarded work cut by the clock.
            cut |= engine.refire_cut || parent_timeout;
            woke_stall |= engine.woke_parent_skip();
            let Some(guards) = engine.weaker_guards().filter(|_| !past(hard)) else {
                break;
            };
            drop(engine);
            dropped_time = start.elapsed();
            engine = build();
            engine.set_block_guards(guards);
            let slice_end = budget.map(|slice| Instant::now() + slice);
            result = decide(&mut engine, earlier(slice_end, hard));
        }
        engine.dropped_time = dropped_time;
        engine.refire_cut = result != HyperResult::Unsat && (engine.refire_cut || cut);
        if !woke_stall || result == HyperResult::Unsat {
            return (result, engine);
        }
        // Try the original guards once on the pre-recheck schedule.
        engine.replay_after_wake(result, start, hard, || {
            let mut replay = build();
            replay.skip_parent_rechecks = true;
            let slice_end = budget.map(|slice| Instant::now() + slice);
            let answer = decide(&mut replay, earlier(slice_end, hard));
            replay.skip_parent_rechecks = false;
            (answer, replay)
        })
    }

    fn replay_after_wake(
        mut self,
        fallback: HyperResult,
        start: Instant,
        hard: Option<Instant>,
        run: impl FnOnce() -> (HyperResult, Self),
    ) -> (HyperResult, Self) {
        if !past(hard) {
            let replay_start = Instant::now();
            let (answer, mut replay) = run();
            if answer != HyperResult::Stalled {
                replay.dropped_time = replay_start.duration_since(start);
                replay.refire_cut = answer == HyperResult::Sat
                    && (self.refire_cut || fallback == HyperResult::Stalled);
                return (answer, replay);
            }
            self.dropped_time += replay_start.elapsed();
        }
        // The deadline prevented replay or replay stalled. Keep the
        // fallback graph, but its weaker Sat cannot clear the cut.
        self.refire_cut |= fallback == HyperResult::Sat;
        (fallback, self)
    }

    /// Did a late parent recheck wake work in this attempt? The alternative
    /// re-fire net also counts wakes, but never runs the late check.
    #[must_use]
    pub fn woke_parent_skip(&self) -> bool {
        !self.refire_all && self.stats.refire_done != 0
    }

    /// Parent rechecks exhausted their allowance, a parent-guarded run
    /// timed out even if replay completed, or only one of fallback and
    /// required replay reached Sat. Unsat clears the signal.
    #[must_use]
    pub fn refire_cut(&self) -> bool {
        self.refire_cut
    }

    /// The time [`Self::probe_with_fallback`] spent on attempts it dropped
    /// because of a blocking guard. A caller with more work under the same
    /// deadline should extend the deadline by it, or the guard takes that time
    /// from the rest.
    #[must_use]
    pub fn dropped_time(&self) -> std::time::Duration {
        self.dropped_time
    }

    /// Build an engine for `clauses` seeded with a single root node
    /// labelled `root`.
    #[must_use]
    pub fn new(clauses: &'c [DlClause], root: ClassId) -> Self {
        let mut root_node = HyperNode {
            order: 0,
            ..HyperNode::default()
        };
        root_node.add(root, DepSet::EMPTY);
        Self {
            clauses,
            extra_clauses: &[],
            nn_scratch: std::cell::RefCell::default(),
            disjoint_pairs: std::sync::Arc::new(build_disjoint_pairs(clauses)),
            value_disjoint: None,
            value_sort: std::sync::Arc::default(),
            nodes: Nodes::from(vec![root_node]),
            stats: SearchStats::default(),
            init_depth: 0,
            deadline: None,
            match_deadline_hit: std::cell::Cell::new(false),
            match_clock_cut: std::cell::Cell::new(false),
            match_steps: std::cell::Cell::new(0),
            partition_steps: 0,
            partition_deadline_hit: false,
            partition_stall_stop: crate::wedge_partition_stall_stop_enabled(),
            indexes: std::sync::Arc::new(build_clause_indexes(clauses, None)),
            extra_indexes: ClauseIndexDelta::default(),
            worklist: Vec::new(),
            representative: vec![std::cell::Cell::new(HNode(0))],
            sub_roles: None,
            neq: Vec::new(),
            nominals: None,
            clash_deps: DepSet::EMPTY,
            double_blocking: false,
            nominal_guard: crate::wedge_nominal_block_guard_enabled(),
            nominal_parent_guard: crate::wedge_nominal_parent_guard_enabled(),
            folded_sibling_guard: crate::wedge_folded_sibling_enabled(),
            saw_backwards_obligation: false,
            refused_parent_scans: 0,
            refire_checks: 0,
            refire_cut: false,
            skip_parent_rechecks: false,
            parent_driven_scans: 0,
            parent_scan_stalled: false,
            sibling_steps: None,
            branch_scan_retry: false,
            branch_scan_cut: false,
            joint_refused: Some(std::cell::Cell::new(false)),
            path_refused: Some(std::cell::Cell::new(0)),
            block_guards: BlockGuards::All,
            parent_refused: Some(std::cell::Cell::new(0)),
            parent_refused_at: std::cell::RefCell::default(),
            shadow_scan: false,
            dropped_time: std::time::Duration::ZERO,
            equal_parent_labels: crate::wedge_equal_parent_labels_enabled(),
            block_validate: crate::wedge_block_validate_enabled(),
            check_unravelling: false,
            judge_deep: None,
            completed: false,
            repair_invalid: false,
            repair_time: None,
            repaired_sat: false,
            most_matches: u64::MAX,
            equal_only: None,
            verified: None,
            borrowed_labels: None,
            repair_work: 0,
            repaired_at: None,
            block_validate_index: None,
            last_block_verdict: None,
            nn_guard: crate::wedge_nn_guard_enabled(),
            refire_all: crate::wedge_refire_all_enabled(),
            generate_last: crate::wedge_generate_last_enabled(),
            nominal_gen_first: crate::wedge_nominal_gen_first_enabled(),
            nominal_implying: None,
            merge_churn_guard: crate::wedge_merge_churn_guard_enabled(),
            churn_counts_prunes: crate::wedge_churn_counts_prunes_enabled(),
            merges_done: 0,
            refire_bound: crate::wedge_refire_bound_enabled(),
            refire_pass_cap: REFIRE_PASS_CAP,
            pending_gen: PendingGen::default(),
            draining_gen: false,
            nominal_disj_wait: crate::wedge_nominal_disjunction_wait_enabled(),
            parked: PendingGen::default(),
            park_disabled: false,
            in_search: false,
            #[cfg(test)]
            park_force: None,
            nn_possible: None,
            block_lazy_check: crate::wedge_lazy_block_check_enabled(),
            block_witness_on: crate::wedge_block_witness_enabled(),
            block_memo_on: crate::wedge_block_memo_enabled(),
            block_witness: Vec::new(),
            block_memo: None,
            block_label_index_on: crate::wedge_block_label_index_enabled(),
            label_index_min: if cfg!(debug_assertions) {
                0
            } else {
                LABEL_INDEX_MIN
            },
            label_index: None,
            label_index_log: Vec::new(),
            blocked_gen: Vec::new(),
            blocked_gen_mark: Vec::new(),
            visible_nominals: None,
            incremental_fixpoint: false,
            reseed_verify: crate::reseed_verify_enabled(),
            reseed_verify_active: false,
            reseed_at_leaf: crate::reseed_at_leaf_enabled(),
            reseed_deferred: false,
            reseed_interval: 1,
            reseed_skip_left: 0,
            reseed_net_hit: false,
            reseed_net_ran: false,
            leaf_net_fresh: false,
            semantic_branching: false,
            precise_card_deps: false,
            at_most_exhaust_probe: false,
            fixpoint_deadline: crate::hyper_fixpoint_deadline_enabled(),
            match_deadline: crate::hyper_match_deadline_enabled(),
            open_scan_deadline: crate::hyper_open_scan_deadline_enabled(),
            fixpoint_adaptive_stride: crate::hyper_fixpoint_adaptive_stride_enabled(),
            fixpoint_stride: 1,
            fixpoint_last_check: None,
            inverse_func_merge: crate::inverse_func_merge_enabled(),
            head_present_skip: crate::head_present_skip_enabled(),
            edge_pin: crate::hyper_edge_pin_enabled(),
            mrv_ordering: false,
            mrv_refuted: false,
            mrv_gen_local: false,
            tautology_pairs: None,
            block_index: None,
            nn_holders: None,
            nn_log: Vec::new(),
            nn_index: crate::hyper_nn_index_enabled(),
            nn_undo_log: crate::hyper_nn_undo_log_enabled(),
            cow_nodes: crate::hyper_cow_nodes_enabled(),
            probe_base: None,
            probe_floor: None,
            solve_nesting: 0,
            step_budget: None,
            steps_used: 0,
            step_hard_deadline: None,
            deadline_bounded_fixpoint: false,
            nn_taint_disabled: false,
            snapshot_origin: vec![false],
            snapshot_backprop_aborted: false,
            lazy_replay_state: None,
            adaptive_budget: false,
            div_checkpoint: (0, 0, 0),
            sat_lookahead: None,
            shadow_dep_probe: false,
            current_branch_level: 0,
        }
    }

    /// Build an engine for `clauses` (a full clause slice including any
    /// per-probe Q-clause) with pre-built `ClauseIndexes` and `disjoint_pairs`
    /// supplied by the caller. Avoids the O(#clauses) `build_clause_indexes` +
    /// `build_disjoint_pairs` rebuild cost. Both are passed as `Arc` so the
    /// caller can share them across many probes via O(1) ref-count bumps.
    /// See `docs/superpowers/specs/2026-06-16-soundcaching-design-and-gonogo.md` §5.
    #[must_use]
    pub fn new_with_prebuilt(
        clauses: &'c [DlClause],
        root: ClassId,
        indexes: std::sync::Arc<ClauseIndexes>,
        disjoint_pairs: std::sync::Arc<DisjointPairs>,
    ) -> Self {
        let mut root_node = HyperNode {
            order: 0,
            ..HyperNode::default()
        };
        root_node.add(root, DepSet::EMPTY);
        Self {
            clauses,
            extra_clauses: &[],
            nn_scratch: std::cell::RefCell::default(),
            disjoint_pairs,
            value_disjoint: None,
            value_sort: std::sync::Arc::default(),
            nodes: Nodes::from(vec![root_node]),
            stats: SearchStats::default(),
            init_depth: 0,
            deadline: None,
            match_deadline_hit: std::cell::Cell::new(false),
            match_clock_cut: std::cell::Cell::new(false),
            match_steps: std::cell::Cell::new(0),
            partition_steps: 0,
            partition_deadline_hit: false,
            partition_stall_stop: crate::wedge_partition_stall_stop_enabled(),
            indexes,
            extra_indexes: ClauseIndexDelta::default(),
            worklist: Vec::new(),
            representative: vec![std::cell::Cell::new(HNode(0))],
            sub_roles: None,
            neq: Vec::new(),
            nominals: None,
            clash_deps: DepSet::EMPTY,
            double_blocking: false,
            nominal_guard: crate::wedge_nominal_block_guard_enabled(),
            nominal_parent_guard: crate::wedge_nominal_parent_guard_enabled(),
            folded_sibling_guard: crate::wedge_folded_sibling_enabled(),
            saw_backwards_obligation: false,
            refused_parent_scans: 0,
            refire_checks: 0,
            refire_cut: false,
            skip_parent_rechecks: false,
            parent_driven_scans: 0,
            parent_scan_stalled: false,
            sibling_steps: None,
            branch_scan_retry: false,
            branch_scan_cut: false,
            joint_refused: Some(std::cell::Cell::new(false)),
            path_refused: Some(std::cell::Cell::new(0)),
            block_guards: BlockGuards::All,
            parent_refused: Some(std::cell::Cell::new(0)),
            parent_refused_at: std::cell::RefCell::default(),
            shadow_scan: false,
            dropped_time: std::time::Duration::ZERO,
            equal_parent_labels: crate::wedge_equal_parent_labels_enabled(),
            block_validate: crate::wedge_block_validate_enabled(),
            check_unravelling: false,
            judge_deep: None,
            completed: false,
            repair_invalid: false,
            repair_time: None,
            repaired_sat: false,
            most_matches: u64::MAX,
            equal_only: None,
            verified: None,
            borrowed_labels: None,
            repair_work: 0,
            repaired_at: None,
            block_validate_index: None,
            last_block_verdict: None,
            nn_guard: crate::wedge_nn_guard_enabled(),
            refire_all: crate::wedge_refire_all_enabled(),
            generate_last: crate::wedge_generate_last_enabled(),
            nominal_gen_first: crate::wedge_nominal_gen_first_enabled(),
            nominal_implying: None,
            merge_churn_guard: crate::wedge_merge_churn_guard_enabled(),
            churn_counts_prunes: crate::wedge_churn_counts_prunes_enabled(),
            merges_done: 0,
            refire_bound: crate::wedge_refire_bound_enabled(),
            refire_pass_cap: REFIRE_PASS_CAP,
            pending_gen: PendingGen::default(),
            draining_gen: false,
            nominal_disj_wait: crate::wedge_nominal_disjunction_wait_enabled(),
            parked: PendingGen::default(),
            park_disabled: false,
            in_search: false,
            #[cfg(test)]
            park_force: None,
            nn_possible: None,
            block_lazy_check: crate::wedge_lazy_block_check_enabled(),
            block_witness_on: crate::wedge_block_witness_enabled(),
            block_memo_on: crate::wedge_block_memo_enabled(),
            block_witness: Vec::new(),
            block_memo: None,
            block_label_index_on: crate::wedge_block_label_index_enabled(),
            label_index_min: if cfg!(debug_assertions) {
                0
            } else {
                LABEL_INDEX_MIN
            },
            label_index: None,
            label_index_log: Vec::new(),
            blocked_gen: Vec::new(),
            blocked_gen_mark: Vec::new(),
            visible_nominals: None,
            incremental_fixpoint: false,
            reseed_verify: crate::reseed_verify_enabled(),
            reseed_verify_active: false,
            reseed_at_leaf: crate::reseed_at_leaf_enabled(),
            reseed_deferred: false,
            reseed_interval: 1,
            reseed_skip_left: 0,
            reseed_net_hit: false,
            reseed_net_ran: false,
            leaf_net_fresh: false,
            semantic_branching: false,
            precise_card_deps: false,
            at_most_exhaust_probe: false,
            fixpoint_deadline: crate::hyper_fixpoint_deadline_enabled(),
            match_deadline: crate::hyper_match_deadline_enabled(),
            open_scan_deadline: crate::hyper_open_scan_deadline_enabled(),
            fixpoint_adaptive_stride: crate::hyper_fixpoint_adaptive_stride_enabled(),
            fixpoint_stride: 1,
            fixpoint_last_check: None,
            inverse_func_merge: crate::inverse_func_merge_enabled(),
            head_present_skip: crate::head_present_skip_enabled(),
            edge_pin: crate::hyper_edge_pin_enabled(),
            mrv_ordering: false,
            mrv_refuted: false,
            mrv_gen_local: false,
            tautology_pairs: None,
            block_index: None,
            nn_holders: None,
            nn_log: Vec::new(),
            nn_index: crate::hyper_nn_index_enabled(),
            nn_undo_log: crate::hyper_nn_undo_log_enabled(),
            cow_nodes: crate::hyper_cow_nodes_enabled(),
            probe_base: None,
            probe_floor: None,
            solve_nesting: 0,
            step_budget: None,
            steps_used: 0,
            step_hard_deadline: None,
            deadline_bounded_fixpoint: false,
            nn_taint_disabled: false,
            snapshot_origin: vec![false],
            snapshot_backprop_aborted: false,
            lazy_replay_state: None,
            adaptive_budget: false,
            div_checkpoint: (0, 0, 0),
            sat_lookahead: None,
            shadow_dep_probe: false,
            current_branch_level: 0,
        }
    }

    /// Build an engine over the SHARED base clause slice plus a small
    /// per-pair `extra_clauses` slice (logical clause ids
    /// `base_clauses.len()..`), with the pre-built shared base
    /// [`ClauseIndexes`]/`disjoint_pairs` and a sparse per-pair
    /// [`ClauseIndexDelta`] covering exactly the extra clauses (build it
    /// with [`build_clause_index_delta`] over the same `extra_clauses`).
    /// The classify subsumption oracle's amortized path
    /// (`RUSTDL_CLASSIFY_AMORTIZE_IDX`, default ON): O(#extras) per-pair
    /// index work instead of the O(#clauses) clone + rebuild.
    #[must_use]
    pub fn new_with_prebuilt_extras(
        base_clauses: &'c [DlClause],
        extra_clauses: &'c [DlClause],
        root: ClassId,
        indexes: std::sync::Arc<ClauseIndexes>,
        disjoint_pairs: std::sync::Arc<DisjointPairs>,
        extra_indexes: ClauseIndexDelta,
    ) -> Self {
        debug_assert_eq!(
            extra_indexes.base_len,
            base_clauses.len(),
            "delta must be built at the base slice length"
        );
        debug_assert_eq!(
            extra_indexes.match_plans.len(),
            extra_clauses.len(),
            "delta must cover every extra clause"
        );
        let mut engine = Self::new_with_prebuilt(base_clauses, root, indexes, disjoint_pairs);
        engine.extra_clauses = extra_clauses;
        engine.extra_indexes = extra_indexes;
        engine
    }

    /// #915: tell data values from individuals. A clause without a body is an axiom about
    /// `owl:Thing` and does not apply to a data value.
    #[must_use]
    pub fn with_value_sort(mut self, sort: std::sync::Arc<owl_dl_core::ValueSort>) -> Self {
        self.value_sort = sort;
        self
    }

    /// #915: whether `n` is a data value ([`owl_dl_core::ValueSort`]). A node read from a
    /// snapshot has lost the role it was made for; its incoming edges tell.
    fn is_value_node(&self, n: HNode) -> bool {
        if self.value_sort.is_empty() {
            return false;
        }
        let node = &self.nodes[n.index()];
        let made_for = (node.parent_role).or_else(|| node.preds.first().map(|&(r, _)| r));
        let has_range = |v: &owl_dl_core::ValueSort| node.labels.iter().any(|&c| v.is_key(c));
        made_for.is_some_and(|r| self.value_sort.is_value(r, has_range))
    }

    /// #915: whether clause `ci` speaks of individuals only and `n` is a data value. Such a
    /// clause has no body: any other needs a label or an edge that a data value lacks. One
    /// that names a data range at `X` speaks of values.
    fn spares_value(&self, ci: usize, n: HNode) -> bool {
        if self.value_sort.is_empty() {
            return false;
        }
        let clause = self.clause(ci);
        let ranges = |a: &Atom| matches!(*a, Atom::Class(c, X) if self.value_sort.is_key(c));
        clause.body.is_empty() && self.is_value_node(n) && !clause.head.iter().any(ranges)
    }

    /// Add the disjointness `values` holds. It means exactly the clauses
    /// `a(X) ∧ b(X) → ⊥` for its pairs, inserted after the first `at` clauses.
    #[must_use]
    pub fn with_value_disjoint(mut self, values: std::sync::Arc<ValueDisjoint>, at: usize) -> Self {
        self.value_disjoint = Some((values, at));
        self
    }

    /// The values table, if class `c` is in any of its pairs.
    #[inline]
    fn values_for(&self, c: u32) -> Option<&ValueDisjoint> {
        let (values, _) = self.value_disjoint.as_ref()?;
        values.forces_value(c).then_some(&**values)
    }

    /// Clash if `n` carries `c` and a class whose value on some functional role differs.
    fn fire_value_disjoint(&mut self, n: HNode, c: ClassId) -> FireOutcome {
        let node = &self.nodes[n.index()];
        let partner = self
            .values_for(c.index())
            .filter(|_| node.has(c))
            .and_then(|values| values.first_partner(c, &node.labels));
        let Some(d) = partner else {
            return FireOutcome::NoChange;
        };
        let deps = node
            .birth_deps
            .union(node.deps_of(c))
            .union(node.deps_of(d));
        self.body_clash(n, deps)
    }

    /// The clause count the search limits scale with: a pair of [`Self::value_disjoint`]
    /// counts as the clause it stands for.
    fn logical_clause_count(&self) -> usize {
        let values = self.value_disjoint.as_ref();
        self.num_clauses() + values.map_or(0, |(v, _)| v.pair_count())
    }

    /// Total logical clause count: shared base + per-pair extras.
    #[inline]
    fn num_clauses(&self) -> usize {
        self.clauses.len() + self.extra_clauses.len()
    }

    /// Clause by logical id, branch-routed between the shared base slice
    /// and the per-pair extras (`ci >= base_len` ⟹ `extra_clauses[ci -
    /// base_len]`). The almost-always-true `ci < base_len` branch keeps
    /// this hot-path read predictable (advisor B3: branch-routing, not a
    /// map overlay).
    #[inline]
    fn clause(&self, ci: usize) -> &DlClause {
        let base = self.clauses.len();
        if ci < base {
            &self.clauses[ci]
        } else {
            &self.extra_clauses[ci - base]
        }
    }

    /// Match plan by logical clause id, branch-routed like [`Self::clause`]
    /// (advisor B1: an extra clause MUST resolve to its delta-built plan —
    /// a missing entry would panic or silently drop the clause).
    #[inline]
    fn match_plan(&self, ci: usize) -> Option<&ClauseMatchPlan> {
        let base = self.clauses.len();
        if ci < base {
            self.indexes.match_plans[ci].as_ref()
        } else {
            self.extra_indexes.match_plans[ci - base].as_ref()
        }
    }

    /// Pairwise-disjointness check over the shared base set plus the tiny
    /// per-pair delta (advisor B4 — never clone the base `HashSet` per
    /// pair). `(lo, hi)` must be normalized (`lo < hi`), as at every
    /// existing call site.
    #[inline]
    fn pair_disjoint(&self, lo: u32, hi: u32) -> bool {
        self.disjoint_pairs.contains(&(lo, hi))
            || self.extra_indexes.disjoint_pairs.contains(&(lo, hi))
            || self.values_for(lo).is_some_and(|v| v.disjoint(lo, hi))
    }

    /// Whether NO disjointness pair exists (base and delta both empty).
    #[inline]
    fn no_disjoint_pairs(&self) -> bool {
        self.disjoint_pairs.is_empty()
            && self.extra_indexes.disjoint_pairs.is_empty()
            && self
                .value_disjoint
                .as_ref()
                .is_none_or(|(v, _)| v.is_empty())
    }

    /// Opt into HF2 pair blocking. The production HF5 wedge enables
    /// this via `RUSTDL_HYPER_DOUBLE_BLOCK`. Label inclusion can still
    /// miss obligations along inverse roles (#661).
    #[must_use]
    pub fn with_double_blocking(mut self) -> Self {
        self.double_blocking = true;
        self.block_index = Some(std::collections::HashMap::new());
        self
    }

    /// Let a deadline, rather than the `max_iters` step cap, bound each
    /// `horn_fixpoint` drain. Applies only while a deadline is set and
    /// `RUSTDL_FIXPOINT_DEADLINE` is on; otherwise the cap stays, so a run
    /// without a deadline still terminates by step count.
    ///
    /// For the `ABox`-seeded consistency engine. Its graph has one node per
    /// individual, and a deterministic drain over thousands of individuals can
    /// need more than `FIXPOINT_ITERS` events. The cap then stopped it with
    /// time left: with the cap lifted, 100 of the 227 ORE ontologies whose
    /// classify consistency probe was undetermined are proved consistent. The
    /// cap's exit is the same `Stalled` as the deadline's, so lifting it changes
    /// when a drain stops, never what a step derives.
    #[must_use]
    pub fn with_deadline_bounded_fixpoint(mut self) -> Self {
        self.deadline_bounded_fixpoint = true;
        self
    }

    /// Enable incremental `horn_fixpoint` (SP1): process only the per-branch
    /// worklist delta instead of re-seeding the whole graph each solve frame.
    #[must_use]
    pub fn with_incremental_fixpoint(mut self) -> Self {
        self.incremental_fixpoint = true;
        self
    }

    /// Enable Fix#2 Layer A in-search boolean constraint propagation at the `⊔`
    /// decision point (`RUSTDL_SEMANTIC_BRANCHING`): drop told-disjoint disjuncts
    /// and unit-force a lone survivor. Verdict-preserving; default OFF.
    #[must_use]
    pub fn with_semantic_branching(mut self) -> Self {
        self.semantic_branching = true;
        self
    }

    /// Opt into precise (sound over-approx) `≤n`-cardinality clash deps in
    /// place of `DepSet::ALL`, unblocking dependency-directed backjumping on
    /// cardinality clashes. See [`Self::precise_card_deps`].
    #[must_use]
    pub fn with_precise_card_deps(mut self) -> Self {
        self.precise_card_deps = true;
        self
    }

    /// Opt into tautology-skip: a complement-pair index set `{(a,b) : b ≡ ¬a}`.
    /// `find_open_disjunction` skips binary `a ⊔ ¬a` disjunctions. See
    /// [`Self::tautology_pairs`].
    #[must_use]
    pub fn with_tautology_skip(mut self, pairs: std::collections::HashSet<(u32, u32)>) -> Self {
        self.tautology_pairs = Some(pairs);
        self
    }

    /// Opt into MRV (most-constrained-variable) ordering of open disjunctions.
    /// See [`Self::mrv_ordering`].
    #[must_use]
    pub fn with_mrv_ordering(mut self) -> Self {
        self.mrv_ordering = true;
        self.mrv_refuted = crate::hyper_mrv_refuted_enabled();
        self.mrv_gen_local = crate::hyper_mrv_gen_local_enabled();
        self
    }

    /// Opt into adaptive early-cut of diverging searches (Lever #1). Off by default
    /// (preserves deadline-only behavior + test calibration).
    #[must_use]
    pub fn with_adaptive_budget(mut self) -> Self {
        self.adaptive_budget = true;
        self
    }

    /// Enable the read-only shadow precise-dependency probe
    /// (`RUSTDL_SHADOW_DEP_PROBE`). When `on` is `true`, maintains a shadow
    /// dep layer that never collapses to `DepSet::ALL` due to taints and records
    /// `(real, shadow)` dep-set snapshots at every clash into
    /// [`SearchStats::clash_records`].
    ///
    /// **Read-only invariant**: this MUST NOT change any search decision,
    /// branch, merge, edge, or verdict. Guarded by `if self.shadow_dep_probe`.
    #[must_use]
    pub fn with_shadow_dep_probe(mut self, on: bool) -> Self {
        self.shadow_dep_probe = on;
        if on {
            // Retroactively populate shadow_label_deps for any labels already
            // present (e.g. the root label set at construction time), mirroring
            // their real label_deps. Post-construction, shadow_label_deps is
            // maintained in lock-step with labels/label_deps by add_label.
            for node in self.nodes.iter_mut() {
                if node.shadow_label_deps.len() != node.label_deps.len() {
                    node.shadow_label_deps = node.label_deps.clone();
                }
                // Shadow birth/at_most deps start as copies of real (they're
                // already set before any search runs, so causation hasn't been
                // discarded yet — shadow == real at construction time).
                node.shadow_birth_deps = node.birth_deps;
                node.shadow_at_most_dep = node.at_most_dep;
                // shadow_merge_cause starts EMPTY (no merges have happened yet).
            }
        }
        self
    }

    /// Attach a pre-built seed-saturator for the ⊔ failed-literal look-ahead.
    /// When set, each ⊔ branch loop calls `sat.seed_unsat` on each candidate
    /// disjunct and drops those proved dead before branching. Default: `None`
    /// (flag `RUSTDL_SAT_LOOKAHEAD`, default OFF). See [`SearchStats`] counters
    /// `lookahead_calls`, `lookahead_dropped`, `lookahead_forced_single`.
    #[must_use]
    pub fn with_sat_lookahead(
        mut self,
        s: std::sync::Arc<owl_dl_saturation::seed_sat::SeedSaturator>,
    ) -> Self {
        self.sat_lookahead = Some(s);
        self
    }

    /// Test-only: disable BOTH NN-merge backjump-dep fixes (the
    /// merge-causation-dep folding in `merge_with_cause` and the
    /// `nn_tainted` clash widening), reproducing the pre-fix backjump-dep
    /// hole. Used by the false-`Unsat`-direction regression tests to prove
    /// the fix is load-bearing (Unsat without it, Sat with it). Never
    /// called in production.
    #[cfg(test)]
    #[must_use]
    fn with_nn_taint_disabled(mut self) -> Self {
        self.nn_taint_disabled = true;
        self
    }

    /// Test-only accessor for [`Self::mrv_ordering`].
    #[cfg(test)]
    pub(crate) fn mrv_ordering_for_test(&self) -> bool {
        self.mrv_ordering
    }

    /// Test-only wrapper around [`Self::find_open_disjunction`].
    #[cfg(test)]
    pub(crate) fn find_open_disjunction_for_test(&mut self) -> Option<(usize, HNode, Binding)> {
        self.find_open_disjunction()
    }

    /// Sound over-approximation of a **structural** `≤n` cardinality clash's
    /// dependency set (used only at the `forced_distinct_exceeds` pre-check site,
    /// where the clash is "`>n` pairwise-must-distinct successors of `parent`"
    /// with no deeper search involved), gated by [`Self::precise_card_deps`].
    ///
    /// Returns `DepSet::ALL` (the conservative default — always sound) when the
    /// flag is off, or when the over-approx cannot be guaranteed a superset of
    /// the true clash deps. It IS a guaranteed superset, hence sound for
    /// backjumping, exactly when:
    ///  1. **every succ is generated directly by the canonical `parent`**
    ///     (`succ.parent == Some(parent)`), so its `birth_deps` carries the
    ///     decision under which `parent` made it an R-successor. A merge-redirected
    ///     edge (`merge()` pushes `s_j`'s edges onto `s_i` without updating target
    ///     `parent`) does NOT carry the redirect decision, so any such succ forces
    ///     the `DepSet::ALL` fallback; and
    ///  2. **no pair is distinct only via the uncaptured `≠` channel**
    ///     (`are_neq && !labels_disjoint`) — disjoint-label distinctness lives in
    ///     `label_deps`, but a decision-derived `≠` does not, so it forces fallback; and
    ///  3. **the `≤n` constraint was not merge-inherited** (`!parent.at_most_tainted`)
    ///     — a merge's causation dep is untracked (Hole C, merge half).
    ///
    /// Under (1)+(2)+(3), `⋃(birth ∪ label of succs) ∪ parent(birth ∪ label) ∪
    /// parent.at_most_dep` covers every contributor to the structural clash: succ
    /// existence + R-membership (`birth_deps`), pairwise distinctness
    /// (`label_deps`), and the `≤n` constraint's own derivation provenance
    /// (`at_most_dep` — Hole C, derivation half) ⟹ superset ⟹ sound. The
    /// `solve_at_most` partition-exhaustion site does NOT use this (its Unsat can
    /// depend on broader-graph decisions reached by the deeper search / inverse
    /// back-prop, which this local set need not cover); it keeps `DepSet::ALL`.
    fn card_clash_deps(&self, parent: HNode, succs: &[HNode]) -> DepSet {
        if !self.precise_card_deps {
            return DepSet::ALL;
        }
        let p = self.resolve(parent);
        // (3) merge-inherited `≤n`: causation dep untracked → conservative.
        if self.nodes[p.index()].at_most_tainted {
            return DepSet::ALL;
        }
        for &s in succs {
            // (1) own-successor guard: only edges generated directly by the
            // canonical parent carry the parent's decision in birth_deps.
            if self.nodes[s.index()].parent != Some(p) {
                return DepSet::ALL;
            }
        }
        // (2) uncaptured ≠-only distinctness forces the conservative fallback.
        for (i, &a) in succs.iter().enumerate() {
            for &b in &succs[i + 1..] {
                if self.are_neq(a, b) && !self.labels_disjoint(a, b) {
                    return DepSet::ALL;
                }
            }
        }
        // The `≤n` constraint's own derivation provenance (Hole C, derivation
        // half): `at_most` is a dep-less tuple, so this is the only place the
        // constraint's decision deps enter `over`.
        let mut over = self.nodes[p.index()].at_most_dep;
        for node in std::iter::once(p).chain(succs.iter().copied()) {
            let hn = &self.nodes[self.resolve(node).index()];
            over = over.union(hn.birth_deps);
            for &ld in &hn.label_deps {
                over = over.union(ld);
            }
        }
        over
    }

    /// Probe-only (`at_most_exhaust_probe`) twin of [`Self::card_clash_deps`] that
    /// SKIPS the `≠`-only distinctness guard and computes `over` anyway. Rationale
    /// under test: for `≥n R.C` (single filler) the successors are generated
    /// distinct *by the same `≥n` firing* that births them, so the successors'
    /// `birth_deps` may already justify the `≠` — making the guard's `ALL`
    /// fallback unnecessarily conservative here. This is an OPTIMISTIC lower bound
    /// on the sound narrowing (the true dep is `over ∪ neq_deps ⊇ over`); if even
    /// `over` has no backjump room, the `≠`-provenance lever is dead. Keeps the
    /// taint + own-successor guards (both genuinely needed for `birth_deps` to
    /// carry the parent's decisions); returns `ALL` if they trip. Read-only.
    fn card_clash_over_ignore_neq(&self, parent: HNode, succs: &[HNode]) -> DepSet {
        let p = self.resolve(parent);
        if self.nodes[p.index()].at_most_tainted {
            return DepSet::ALL;
        }
        for &s in succs {
            if self.nodes[s.index()].parent != Some(p) {
                return DepSet::ALL;
            }
        }
        let mut over = self.nodes[p.index()].at_most_dep;
        for node in std::iter::once(p).chain(succs.iter().copied()) {
            let hn = &self.nodes[self.resolve(node).index()];
            over = over.union(hn.birth_deps);
            for &ld in &hn.label_deps {
                over = over.union(ld);
            }
        }
        over
    }

    /// Shadow twin of [`Self::card_clash_deps`]: the precise over-set
    /// computed ALWAYS (no taint-induced collapse). It differs from the
    /// real path in that it uses the `shadow_*` fields which carry the
    /// merge causation the `at_most_tainted`/`nn_tainted` paths discard.
    ///
    /// Only called when `self.shadow_dep_probe` is `true`. Read-only;
    /// only used to populate [`ClashRecord`] in [`SearchStats::clash_records`].
    fn card_clash_deps_shadow(&self, parent: HNode, succs: &[HNode]) -> DepSet {
        let p = self.resolve(parent);
        let pn = &self.nodes[p.index()];
        let mut over = pn.shadow_at_most_dep.union(pn.shadow_merge_cause);
        for node in std::iter::once(p).chain(succs.iter().copied()) {
            let hn = &self.nodes[self.resolve(node).index()];
            over = over
                .union(hn.shadow_birth_deps)
                .union(hn.shadow_merge_cause);
            for &ld in &hn.shadow_label_deps {
                over = over.union(ld);
            }
        }
        over
    }

    /// Compute a stable, order-independent hash of the resolved node's
    /// label-set. Used as `ClashRecord::clash_label_key`. XOR-combines
    /// per-label hashes so insertion order doesn't matter.
    fn clash_label_key(&self, node: HNode) -> u64 {
        let resolved = self.resolve(node);
        let labels = &self.nodes[resolved.index()].labels;
        // Sort-free order-independent combination: XOR of FNV-1a per label id.
        let mut h: u64 = 0;
        for l in labels {
            // FNV-1a 64-bit: offset basis = 14695981039346656037, prime = 1099511628211
            let mut fh: u64 = 14_695_981_039_346_656_037;
            let id_bytes = l.index().to_le_bytes();
            for b in id_bytes {
                fh ^= u64::from(b);
                fh = fh.wrapping_mul(1_099_511_628_211);
            }
            h ^= fh;
        }
        h
    }

    /// Record a clash into `SearchStats::clash_records`. Only called when
    /// `self.shadow_dep_probe` is `true`. `real_deps` is the dep-set the
    /// live path just recorded in `self.clash_deps`; `shadow_deps` is the
    /// precise shadow twin; `clash_node` is the clashing node.
    fn record_clash(&mut self, real_deps: DepSet, shadow_deps: DepSet, clash_node: HNode) {
        let key = self.clash_label_key(clash_node);
        // Use the current decision level (updated at every branch point by
        // `track_depth`) rather than the run's peak `max_branch_depth`, so
        // each record captures the depth at which *this* clash fired.
        let depth = self.current_branch_level;
        self.stats.clash_records.push(ClashRecord {
            branch_depth: depth,
            real: DepSetSnapshot::from_dep_set(real_deps),
            shadow: DepSetSnapshot::from_dep_set(shadow_deps),
            clash_label_key: key,
        });
    }

    /// Supply the `HF4a` nominal class range `[start, start + count)` so
    /// the NN-rule merges distinct nodes carrying the same singleton.
    #[must_use]
    pub fn with_nominals(mut self, start: u32, count: u32) -> Self {
        self.nominals = Some((start, count));
        self
    }

    /// #608: start the run with one more node per class in `nominals`, each labelled
    /// with that nominal, beside the root. A named individual exists in every model,
    /// so its node belongs in every completion; without it a clause whose body needs
    /// `{b}` never fires in a completion that does not happen to create `b`. The nodes
    /// come after the root, which stays node 0 for the label readers. Call it on a
    /// freshly built engine, before `decide`.
    #[must_use]
    pub fn with_seeded_nominals(mut self, nominals: &[ClassId]) -> Self {
        for &c in nominals {
            let id = u32::try_from(self.nodes.len()).expect("node count fits u32");
            let mut hn = HyperNode {
                order: id,
                ..HyperNode::default()
            };
            hn.add(c, DepSet::EMPTY);
            self.nodes.push(hn);
            self.representative.push(std::cell::Cell::new(HNode(id)));
            self.snapshot_origin.push(false);
        }
        self
    }

    /// #361: which nominals a blocked copy could contradict. A copy of a node that
    /// carries `{a}` is a second element with `a`'s labels and `a`'s edges. Dropping
    /// `{a}` from it gives a model element unless
    /// * a clause HEAD forces `{a}` (a class, an `∃` filler, a `≥`/`≤` qualifier): a
    ///   `TBox` nominal. A body-only `{a}`, as in a class assertion `{a} → C` or
    ///   `DifferentIndividuals`' `{a} ⊓ {b} → ⊥`, only stops applying; or
    /// * a `≤` counts predecessors, which the engine does for an edge with an
    ///   inverse role, a symmetric role, or a polarity-crossing inclusion (see
    ///   `distinct_role_succ`): the copy's edges are then extra predecessors of
    ///   `a`'s successors. Then every nominal is visible.
    ///
    /// In the `ABox`-seeded engine every individual is a nominal, and refusing them
    /// all as blockers cost large `ABox`es their verdicts.
    fn compute_visible_nominals(&self, start: u32, count: u32) -> Vec<bool> {
        // The first `built_len` clauses are the ones `self.indexes` was built
        // over, shared by every engine on that index: scan them once.
        let built = self.indexes.built_len;
        let shared = (built <= self.clauses.len())
            .then(|| {
                self.indexes.nominal_scan.get_or_init(|| {
                    let mut scan = NominalScan::new(start, count);
                    for clause in &self.clauses[..built] {
                        scan.add_clause(clause);
                    }
                    scan
                })
            })
            .filter(|s| (s.start, s.count) == (start, count));
        let (mut scan, rest) = match shared {
            Some(s) => (s.clone(), &self.clauses[built..]),
            None => (NominalScan::new(start, count), self.clauses),
        };
        for clause in rest.iter().chain(self.extra_clauses) {
            scan.add_clause(clause);
        }
        let NominalScan {
            mut vis,
            at_most,
            mut inverse,
            ..
        } = scan;
        let note = |r: Role, inv: &mut Vec<Role>| {
            if r.is_inverse() && !inv.contains(&r) {
                inv.push(r);
            }
        };
        for n in self.nodes.iter() {
            for &(r, _) in &n.edges {
                note(r, &mut inverse);
            }
        }
        // A `≤ r` counts a predecessor over an edge stored as `e` when
        // `role_matches(e.flip(), r)` (`distinct_role_succ`): `e` inverse, or a
        // symmetric or polarity-crossing hierarchy.
        let hier = self.sub_roles.as_ref();
        let crossing = hier.is_some_and(|h| {
            h.has_polarity_crossing() || at_most.iter().any(|r| h.is_symmetric(r.role_id()))
        });
        let counts_predecessors = !at_most.is_empty()
            && (crossing
                || at_most.iter().any(|&r| {
                    r.is_inverse() || inverse.iter().any(|&e| role_matches(e.flip(), r, hier))
                }));
        if counts_predecessors {
            vis.fill(true);
        }
        vis
    }

    /// #675: whether either pair parent, resolved through merges, carries a nominal.
    fn parent_carries_nominal(&self, np: HNode, mp: HNode) -> bool {
        self.node_carries_nominal(self.resolve(np)) || self.node_carries_nominal(self.resolve(mp))
    }

    /// #661: two copies can jointly violate a parent constraint. Even an
    /// equal child may itself be blocked on a strict superset. Compare the
    /// contexts *before* accepting equality, without scanning siblings.
    fn joint_reader(&self, child: &HyperNode, blocker: &HyperNode) -> bool {
        let (Some(np), Some(mp), Some(edge)) = (child.parent, blocker.parent, child.parent_role)
        else {
            return false;
        };
        let home = &self.nodes[np.index()];
        let peer = &self.nodes[mp.index()];
        // A second qualified witness suffices for ≤1, even under the
        // same parent. Higher bounds need a count: treating every child
        // as critical makes wide satisfiable groups branch needlessly.
        if home.at_most.iter().any(|constraint| {
            let (role, Some(qualifier), 1) = *constraint else {
                return false;
            };
            !child.has(qualifier)
                && role_matches(edge, role, self.sub_roles.as_ref())
                && (blocker.has(qualifier) || (np != mp && !peer.at_most.contains(constraint)))
        }) {
            return true;
        }
        // These rules need existence, not multiplicity. On the same parent
        // a matching sibling already witnesses the arm.
        if np == mp
            || home.parent.is_none()
            || (self.indexes.joint_readers.is_empty()
                && self.extra_indexes.joint_readers.is_empty())
        {
            return false;
        }
        let base = &self.indexes.joint_readers;
        let extra = &self.extra_indexes.joint_readers;
        base.get(&edge)
            .into_iter()
            .chain(extra.get(&edge))
            .flatten()
            .any(|&JointReader { ci, centre, arm }| {
                let plan = self.match_plan(ci).expect("indexed joint reader");
                // Even a fully labelled child can lack an entire continuation.
                // `find_open_disjunction` skips blocked nodes, so a rule with
                // several heads can stay open at the child.
                if !plan.classes_hold(centre, home)
                    || (self.clause(ci).is_horn()
                        && plan.classes_hold(arm, child)
                        && plan.other_edges(arm, centre).next().is_none())
                {
                    return false;
                }
                plan.other_edges(centre, arm).any(|(back, source_var)| {
                    let source = |node: &HyperNode| {
                        let (id, incoming) = node.parent.zip(node.parent_role)?;
                        let predecessor = &self.nodes[id.index()];
                        (role_matches(incoming.flip(), back, self.sub_roles.as_ref())
                            && plan.classes_hold(source_var, predecessor))
                        .then_some(predecessor)
                    };
                    let Some(actual) = source(home) else {
                        return false;
                    };
                    let Some(template) = source(peer) else {
                        return true;
                    };
                    // Both return edges can match while only the actual
                    // target has a label incompatible with the conclusion.
                    home.parent != peer.parent
                        && self.clause(ci).head.iter().any(|atom| {
                            matches!(*atom, Atom::Class(c, v) if v == source_var && !actual.has(c))
                        })
                        && !subset_sorted(&actual.labels, &template.labels)
                })
            })
    }

    /// Whether `m` may not block `n` because of [`Self::missing_parent_constraint`].
    /// Costly and charged, so callers ask it last.
    fn owes_its_parent(&self, n: HNode, m: HNode) -> bool {
        let Some(hit) = &self.parent_refused else {
            return false;
        };
        let owes = self.equal_parent_labels
            && self.missing_parent_constraint(&self.nodes[n.index()], &self.nodes[m.index()]);
        if owes && !self.shadow_scan {
            let labels = self.nodes[n.index()].labels.len();
            let last = self.parent_refused_at.borrow_mut().note((n, m), labels);
            if last.is_none_or(|last| labels <= last) {
                hit.set(hit.get() + 1);
            }
        }
        owes
    }

    /// #661: the child copy may trigger a maximum or a witness at its
    /// parent even when parent class labels agree. An equal blocker can
    /// itself be blocked on a strict superset, so compare the obligations
    /// on both parents before accepting equality. Never assert a head.
    fn missing_parent_constraint(&self, child: &HyperNode, blocker: &HyperNode) -> bool {
        let Some((np, mp, edge)) = child.distinct_parents(blocker) else {
            return false;
        };
        let parents = (&self.nodes[np.index()], &self.nodes[mp.index()]);
        self.hides_a_maximum(child, parents, edge)
            || self.hides_a_forced_witness(child, parents, edge)
    }

    /// Whether the rule can still fire at the parent `home`: its classes there
    /// hold, and `child` lacks a class that its copy could supply.
    fn may_still_fire(&self, ci: usize, home: &HyperNode, child: &HyperNode) -> bool {
        let rule = self.clause(ci);
        let (Atom::AtMost(_, _, _, target)
        | Atom::Exists(_, _, target)
        | Atom::AtLeast(_, _, _, target)) = rule.head[0]
        else {
            unreachable!("an indexed parent obligation")
        };
        let mut undecided = false;
        for atom in &rule.body {
            if let Atom::Class(c, v) = *atom {
                if v != target {
                    undecided |= !child.has(c);
                } else if !home.has(c) {
                    return false;
                }
            }
        }
        undecided
    }

    /// A maximum the other parent has and this one lacks.
    fn hides_a_maximum(
        &self,
        child: &HyperNode,
        (home, peer): (&HyperNode, &HyperNode),
        edge: Role,
    ) -> bool {
        let base = &self.indexes.parent_obligations.maxima;
        let extra = &self.extra_indexes.parent_obligations.maxima;
        if base.is_empty() && extra.is_empty() {
            return false;
        }
        // Many maxima: do not walk one list for each entry of the other.
        let many = home.at_most.len() > 16;
        let set: hashbrown::HashSet<&Maximum> = home.at_most.iter().filter(|_| many).collect();
        let has = |bound| {
            if many {
                set.contains(bound)
            } else {
                home.at_most.contains(bound)
            }
        };
        peer.at_most
            .iter()
            .filter(|bound| !has(bound))
            .any(|&bound| {
                [base, extra]
                    .into_iter()
                    .filter_map(|ix| ix.get(&(edge, bound)))
                    .flat_map(|rules| rules.active(&home.labels))
                    .any(|ci| self.may_still_fire(ci, home, child))
            })
    }

    /// A witness that a maximum of one forces onto the predecessor of this parent,
    /// which lacks its class. Only the generating edge is read, never the siblings.
    /// Harmless where the other parent is under the same pressure.
    fn hides_a_forced_witness(
        &self,
        child: &HyperNode,
        (home, peer): (&HyperNode, &HyperNode),
        edge: Role,
    ) -> bool {
        let base = &self.indexes.parent_obligations.witnesses;
        let extra = &self.extra_indexes.parent_obligations.witnesses;
        let Some(above) = home.parent else {
            return false;
        };
        if home.at_most.is_empty() || (base.is_empty() && extra.is_empty()) {
            return false;
        }
        // The maxima of one that count the edge to the node's predecessor. One of
        // them that also counts a witness forces it up.
        let hierarchy = self.sub_roles.as_ref();
        let upward = |node: &HyperNode| -> SmallVec<[Role; 2]> {
            let Some(up) = node.parent_role.filter(|_| node.parent.is_some()) else {
                return SmallVec::new();
            };
            let one = node
                .at_most
                .iter()
                .filter(|(_, q, k)| *k == 1 && q.is_none());
            let roles = one.map(|&(r, ..)| r);
            roles
                .filter(|&r| role_matches(up.flip(), r, hierarchy))
                .collect()
        };
        let forces = |maxima: &[Role], witness: Role| {
            maxima.iter().any(|&r| role_matches(witness, r, hierarchy))
        };
        let (here, there) = (upward(home), upward(peer));
        if here.is_empty() {
            return false;
        }
        let above = &self.nodes[above.index()];
        let filler = |ci: usize| match self.clause(ci).head[0] {
            Atom::Exists(_, filler, _) | Atom::AtLeast(_, Some(filler), _, _) => filler,
            _ => unreachable!("an indexed witness"),
        };
        [base, extra]
            .into_iter()
            .filter_map(|ix| ix.get(&edge))
            .flat_map(|by_role| &by_role.rules)
            .inspect(|_| note_guard_work())
            .filter(|(witness, _)| forces(&here, *witness))
            .any(|(witness, rules)| {
                let Some(shown) = peer.parent.filter(|_| forces(&there, *witness)) else {
                    return rules
                        .all
                        .active(&home.labels)
                        .any(|ci| !above.has(filler(ci)) && self.may_still_fire(ci, home, child));
                };
                // Only a class that the other predecessor has can matter.
                present(&rules.by_filler, &self.nodes[shown.index()].labels)
                    .filter(|(c, _)| !above.has(*c))
                    .flat_map(|(_, rules)| rules.active(&home.labels))
                    .any(|ci| self.may_still_fire(ci, home, child))
            })
    }

    /// #754: callers have established child label inclusion. For equal
    /// children require equal parents, since a second delivery can still
    /// arrive. Check joint readers even with equal parents, then direct
    /// backwards obligations for strict inclusion. This is a guard, not a model certificate.
    fn parent_labels_match(
        &self,
        n: HNode,
        m: HNode,
        parent: &[ClassId],
        candidate: &[ClassId],
        obligation: &mut bool,
        refused: &mut bool,
    ) -> bool {
        if !subset_sorted(parent, candidate) {
            return false;
        }
        if !self.equal_parent_labels {
            return true;
        }
        let child = &self.nodes[n.index()];
        let blocker = &self.nodes[m.index()];
        if let Some(hit) = &self.joint_refused
            && self.joint_reader(child, blocker)
        {
            hit.set(true);
            *refused = true;
            return false;
        }
        if parent.len() == candidate.len() {
            return true;
        }
        if child.labels.len() == blocker.labels.len() {
            *refused = true;
            return false;
        }
        let Some(edge) = child.parent_role else {
            return false;
        };
        for &surplus in &blocker.labels {
            if child.has(surplus) {
                continue;
            }
            let key = surplus.index() as usize;
            // A class atom may be indexed at either endpoint, in the
            // shared base or in a per-query clause delta.
            let (ix, dx) = (&self.indexes, &self.extra_indexes);
            let own = triggered(&ix.x_trigger, &dx.x_trigger, key);
            let read = triggered(&ix.succ_trigger, &dx.succ_trigger, key).map(|r| r.ci as usize);
            for ci in own.chain(read) {
                if self.may_deliver_parent_label(ci, edge, surplus, blocker, parent, candidate) {
                    *obligation = true;
                    return false;
                }
            }
            for choices in [
                &self.indexes.return_choices,
                &self.extra_indexes.return_choices,
            ] {
                if let Some(ids) = choices.get(&surplus) {
                    for &ci in ids {
                        if self
                            .may_deliver_parent_label(ci, edge, surplus, blocker, parent, candidate)
                        {
                            *obligation = true;
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// #754: test a possible transfer on the candidate pair, binding
    /// the two variables by the signed generating edge. A disjunct that
    /// the older parent chose need not be forced. Refusing the block
    /// leaves that choice to the ordinary calculus, never adds a label.
    fn may_deliver_parent_label(
        &self,
        ci: usize,
        edge: Role,
        surplus: ClassId,
        blocker: &HyperNode,
        parent: &[ClassId],
        candidate: &[ClassId],
    ) -> bool {
        let clause = self.clause(ci);
        let missing = |label: &ClassId| !parent.contains(label) && candidate.contains(label);
        if let [Atom::Exists(role, filler, var) | Atom::AtLeast(role, Some(filler), 1.., var)] =
            clause.head.as_slice()
        {
            // The reverse edge and the witness must both count toward
            // the same maximum, possibly on a common super-role.
            return missing(filler)
                && matches!(clause.body.as_slice(), [Atom::Class(label, v)] if *label == surplus && v == var)
                && self.has_return_maximum(surplus, edge.flip(), *role);
        }
        let Some(Atom::Class(_, target)) = clause.head.first() else {
            return false;
        };
        let mut chosen = false;
        for head in &clause.head {
            let Atom::Class(label, var) = head else {
                return false;
            };
            if var != target || parent.contains(label) {
                return false;
            }
            chosen |= missing(label);
        }
        if !chosen {
            return false;
        }
        let Some((required, from, to)) = clause.body.iter().find_map(|a| match a {
            Atom::Role(role, from, to) => Some((*role, *from, *to)),
            _ => None,
        }) else {
            return false;
        };
        let (source, actual) = if to == *target && from != to {
            (from, edge.flip())
        } else if from == *target && from != to {
            (to, edge)
        } else {
            return false;
        };
        if !role_matches(actual, required, self.sub_roles.as_ref()) {
            return false;
        }
        let mut trigger = false;
        for atom in &clause.body {
            match atom {
                Atom::Class(label, v) if *v == source && blocker.has(*label) => {
                    trigger |= *label == surplus;
                }
                Atom::Class(label, v) if v == target && parent.contains(label) => {}
                Atom::Role(r, a, b) if (*r, *a, *b) == (required, from, to) => {}
                _ => return false,
            }
        }
        trigger
    }

    fn has_return_maximum(&self, trigger: ClassId, reverse: Role, witness: Role) -> bool {
        let key = trigger.index() as usize;
        let delta = &self.extra_indexes.x_trigger;
        let extra = ClauseIndexDelta::trigger_pos(delta, key).map(|i| &delta[i].1);
        self.indexes
            .x_trigger
            .get(key)
            .into_iter()
            .chain(extra)
            .flatten()
            .any(|&ci| {
                let cl = self.clause(ci);
                matches!((cl.body.as_slice(), cl.head.as_slice()),
                ([Atom::Class(label, v)], [Atom::AtMost(r, None, 1, w)])
                    if *label == trigger && v == w
                        && role_matches(reverse, *r, self.sub_roles.as_ref())
                        && role_matches(witness, *r, self.sub_roles.as_ref()))
            })
    }

    /// #765: a generated sibling may already have merged into the parent.
    /// Its old labels then hide the equality on which its expansion relied.
    /// Reusing it for an explicitly distinct witness can suppress a forced
    /// merge and the resulting clash. Keep #680's other ghost blocks.
    /// Shared with the read-only validator, so avoid path compression here.
    fn folded_sibling(&self, n: HNode, m: HNode, np: HNode, mp: HNode) -> bool {
        if !self.folded_sibling_guard
            || np != mp
            || self.neq.is_empty()
            || self.representative[m.index()].get() == m
        {
            return false;
        }
        let parent = self.resolve_ro(np);
        if self.resolve_ro(m) != parent {
            return false;
        }
        let child = self.resolve_ro(n);
        self.neq.iter().any(|&(a, b)| {
            let pair = (self.resolve_ro(a), self.resolve_ro(b));
            pair == (child, parent) || pair == (parent, child)
        })
    }

    /// #675: whether `m` may not serve as a blocker: it was pruned, or it was merged away
    /// while the engine has nominal classes. A merged-away node's labels are stale. With
    /// nominals that can hide an inconsistency even when its representative carries no
    /// nominal (#681 review: `R_c169`, `R_d17`) or is itself pruned
    /// (`G_ghost_pruned_rep_L5`), so every merged-away candidate is refused there.
    ///
    /// #680: apart from the separate #765 folded sibling check, in a pool
    /// with no nominal class a merged-away node blocks as it did before
    /// #676. Refusing them there (as #676 did) cost galen classify 2.4× (11.3 → 27 CPU-s,
    /// 369,000 refusals); its stale-label blocks are sound misses at worst (as before
    /// #676), not wrong answers.
    fn dead_blocker(&self, m: HNode) -> bool {
        if self.nodes[m.index()].pruned {
            return true;
        }
        self.resolve(m) != m && self.nominals.is_some_and(|(_, count)| count > 0)
    }

    /// #675: whether `n` can be blocked and pruned: a node with a parent that carries
    /// no nominal (a root or a nominal node is neither).
    fn is_blockable(&self, n: HNode) -> bool {
        self.nodes[n.index()].parent.is_some() && !self.node_carries_nominal(n)
    }

    /// #675/#683: prune below the dead parents `dead` (nodes merged into a nominal-carrying
    /// one, and nodes merged into them): every child of a dead parent, every child of a
    /// pruned node, and every child of a node merged into a pruned node, to a fixpoint.
    /// Never a node in `lineage` (the survivor and its ancestors), and never a
    /// nominal-carrying node (it may be its nominal's only holder), nor anything under it.
    /// Returns how many nodes it pruned.
    ///
    /// #683 route 2: the prune used to follow raw parent indices only, so the children of
    /// a node merged into the pruned subtree stayed live as orphans. Their subtrees then
    /// served as blockers for the regenerated nodes, and an inconsistent `ABox` read
    /// consistent (`g1088`, `g1354`).
    ///
    /// It walks each node's `kids` and `absorbed` lists, so a pruning merge costs the
    /// size of the pruned subtree, not a pass over every node (#680's N2′).
    fn prune_from(&mut self, dead: &[HNode], lineage: &[HNode]) -> Vec<HNode> {
        let mut queue: Vec<HNode> = dead.to_vec();
        let mut pruned = Vec::new();
        while let Some(x) = queue.pop() {
            let mut holders = self.nodes[x.index()].absorbed.clone();
            holders.push(x);
            for h in holders {
                for c in self.nodes[h.index()].kids.clone() {
                    if self.nodes[c.index()].pruned
                        || lineage.contains(&c)
                        || self.node_carries_nominal(c)
                    {
                        continue;
                    }
                    self.nodes[c.index()].pruned = true;
                    self.stats.pruned_subtrees += 1;
                    pruned.push(c);
                    queue.push(c);
                }
            }
        }
        pruned
    }

    /// #675: whether `n` (resolved) is pruned.
    fn is_pruned(&self, n: HNode) -> bool {
        self.nodes[self.resolve(n).index()].pruned
    }

    /// #675: drop every link from a live node into a pruned one, so nothing live
    /// reaches a pruned node (which generates nothing): a `≤` count, a back-propagation
    /// or a merge through such a link would treat a dead node as a model element.
    ///
    /// A node that loses a link also loses its `≥`-done marks, so its `≥n` fires again
    /// and regenerates a witness the prune took (#676 re-review N1: a fire-once mark
    /// outlived the witnesses it stood for).
    fn strip_links_to(&mut self, pruned: &[HNode]) {
        // #683: visit the pruned nodes' neighbours (and those of nodes merged into
        // them), each as its raw index and its representative, not every node (#680's
        // N2′). This misses a link held by a node that was merged away after the link
        // was written (neither the raw target nor the current representative). Main's
        // full scan removed those; `live_link_to_pruned` does not see them, since it
        // skips non-representatives. The #685 review found 3 such seeds in 2,900, all
        // on a merged-away node whose lists nothing copies on, with no change in any
        // answer; a current representative was never missed.
        let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let mut hood: Vec<usize> = Vec::new();
        for &p in pruned {
            let mut xs = self.nodes[p.index()].absorbed.clone();
            xs.push(p);
            for x in xs {
                let n = &self.nodes[x.index()];
                for &(_, t) in n.edges.iter().chain(n.preds.iter()) {
                    for y in [t, self.resolve(t)] {
                        if seen.insert(y.0) {
                            hood.push(y.index());
                        }
                    }
                }
            }
        }
        self.stats.strip_scans += 1;
        self.stats.strip_visits += hood.len() as u64;
        for i in hood {
            if self.nodes[i].pruned {
                continue;
            }
            let dead_edge = self.nodes[i].edges.iter().any(|&(_, t)| self.is_pruned(t));
            let dead_pred = self.nodes[i].preds.iter().any(|&(_, p)| self.is_pruned(p));
            if dead_edge || dead_pred {
                let edges: Vec<(Role, HNode)> = self.nodes[i]
                    .edges
                    .iter()
                    .copied()
                    .filter(|&(_, t)| !self.is_pruned(t))
                    .collect();
                let preds: Vec<(Role, HNode)> = self.nodes[i]
                    .preds
                    .iter()
                    .copied()
                    .filter(|&(_, p)| !self.is_pruned(p))
                    .collect();
                let n = &mut self.nodes[i];
                n.edges = edges;
                n.preds = preds;
                n.at_least_done.clear();
            }
        }
    }

    /// #683 backstop: whether a live, nominal-free node has a parent whose
    /// representative is pruned.
    fn has_orphan(&self) -> bool {
        (0..self.nodes.len()).any(|i| {
            let n = HNode(u32::try_from(i).expect("node index fits u32"));
            !self.nodes[i].pruned
                && self.resolve(n) == n
                && !self.node_carries_nominal(n)
                && self.nodes[i].parent.is_some_and(|p| self.is_pruned(p))
        })
    }

    /// #683 backstop: whether a live, unblocked node has a clause with an `∃` / `≥`
    /// head whose body matches and whose head has no witness.
    fn has_open_generator(&mut self) -> bool {
        let gens: Vec<usize> = (0..self.num_clauses())
            .filter(|&ci| {
                self.clause(ci)
                    .head
                    .iter()
                    .any(|a| matches!(a, Atom::Exists(..) | Atom::AtLeast(..)))
            })
            .collect();
        for i in 0..self.nodes.len() {
            let n = HNode(u32::try_from(i).expect("node index fits u32"));
            if self.resolve(n) != n || self.nodes[i].pruned || self.is_blocked(n) {
                continue;
            }
            let open = gens.iter().any(|&ci| {
                self.match_body(ci, n)
                    .is_some_and(|bs| bs.iter().any(|b| !self.any_head_satisfied(ci, n, b)))
            });
            if open {
                return true;
            }
        }
        false
    }

    /// #675 backstop: whether some live node still links to a pruned node. A `Sat`
    /// that would rest on such a link is not taken (see `solve`).
    fn live_link_to_pruned(&self) -> bool {
        (0..self.nodes.len()).any(|i| {
            let n = HNode(u32::try_from(i).expect("node index fits u32"));
            !self.nodes[i].pruned
                && self.resolve(n) == n
                && (self.nodes[i].edges.iter().any(|&(_, t)| self.is_pruned(t))
                    || self.nodes[i].preds.iter().any(|&(_, p)| self.is_pruned(p)))
        })
    }

    /// Whether `n` carries a nominal that a blocked copy could contradict
    /// ([`Self::compute_visible_nominals`]).
    /// Whether `n` carries any nominal class (`HF4a` range).
    fn node_carries_nominal(&self, n: HNode) -> bool {
        let Some((start, count)) = self.nominals else {
            return false;
        };
        let l = &self.nodes[n.index()].labels;
        let i = l.partition_point(|c| c.index() < start);
        i < l.len() && l[i].index() < start.saturating_add(count)
    }

    /// How many distinct `role`-witnesses carrying `qual` `node` has, as
    /// [`Self::distinct_role_succ`] counts them, stopping at `limit`.
    fn count_role_succ_upto(
        &self,
        node: HNode,
        role: Role,
        qual: Option<ClassId>,
        limit: usize,
    ) -> usize {
        #[cfg(test)]
        COUNT_SUCC_CALLS.with(|c| c.set(c.get() + 1));
        let hier = self.sub_roles.as_ref();
        let mut seen: SmallVec<[HNode; 4]> = SmallVec::new();
        let n = &self.nodes[node.index()];
        let fwd = n
            .edges
            .iter()
            .filter(|(er, _)| role_matches(*er, role, hier));
        let bwd = n
            .preds
            .iter()
            .filter(|(er, _)| self.inverse_func_merge && role_matches(er.flip(), role, hier));
        for &(_, t) in fwd.chain(bwd) {
            let rt = self.resolve(t);
            if qual.is_some_and(|q| !self.nodes[rt.index()].has(q)) || seen.contains(&rt) {
                continue;
            }
            seen.push(rt);
            if seen.len() >= limit {
                break;
            }
        }
        seen.len()
    }

    /// #376: whether `m` stands for a nominal individual's `≤`-witness, so a
    /// blocked copy of it could add one more witness to that individual: some
    /// nominal-like neighbour `w` has `≤k r.q`, the `m`–`w` edge is one `w`'s count
    /// reads (as [`Self::distinct_role_succ`] does), and `w` has at most `k`
    /// witnesses. "Nominal-like" is a nominal, or itself such a witness of one
    /// (the SHOIQ NN-rule makes it a nominal node).
    ///
    /// Each node's parent edge is skipped: a copy of `m` in place of another node
    /// does not duplicate it. Over-full, the guard lifts so ordinary blocking bounds
    /// the chain until the `≤` merges.
    ///
    /// #686: the cascade is followed to a fixpoint. #376 stopped at 4 steps, so a
    /// node 5 or more generated steps up a chain into a nominal under an inverse `≤`
    /// could block, and the merges that chain forces never reached it: an
    /// inconsistent `ABox` read `consistent`. The walk explores the nodes reachable
    /// from `m` through non-parent neighbours (not past a node that carries a
    /// nominal, whose nominal-likeness needs no walk), with an explicit stack, then
    /// propagates "counted" from the nominals back to `m`. Each node is visited once.
    ///
    /// The old recursion also shared one `visited` set across its whole search, so a
    /// node first reached on a branch that failed stayed "not counted" on every later
    /// branch: it could miss a witness even within its 4 steps (the #690 review's
    /// `g1079_L3`, 3 steps). The fixpoint finds those too; on g1079 that exposes the
    /// #680 S1 runaway (a sound `Stalled`).
    fn nn_counted(&self, m: HNode) -> bool {
        let rm = self.resolve(m);
        let mut guard = self.nn_scratch.borrow_mut();
        let sc = &mut *guard;
        // A fresh epoch makes every old `slot` entry stale without clearing it.
        if sc.epoch == u32::MAX {
            sc.slot.iter_mut().for_each(|e| *e = (0, 0));
            sc.epoch = 0;
        }
        sc.epoch += 1;
        let epoch = sc.epoch;
        if sc.slot.len() < self.nodes.len() {
            sc.slot.resize(self.nodes.len(), (0, 0));
        }
        // Region nodes by index; `rev[w]` lists `(v, edge role, stored_on_v)` for
        // each region node `v` that reads non-nominal region node `w`.
        sc.region.clear();
        sc.counted.clear();
        sc.newly.clear();
        sc.stack.clear();
        let enter = |sc: &mut NnScratch, w: HNode| -> u32 {
            let i = u32::try_from(sc.region.len()).expect("region fits u32");
            sc.slot[w.index()] = (epoch, i);
            sc.region.push(w);
            sc.counted.push(false);
            if sc.rev.len() <= i as usize {
                sc.rev.push(Vec::new());
            } else {
                sc.rev[i as usize].clear();
            }
            sc.stack.push(i);
            i
        };
        enter(sc, rm);
        while let Some(vi) = sc.stack.pop() {
            let v = sc.region[vi as usize];
            let node = &self.nodes[v.index()];
            // `(edge role as stored, neighbour, stored on v)`: an edge on `v` is read
            // at `w` through its pred branch; an edge on `w` (one of `v`'s preds) is
            // read through `w`'s own edges.
            let on_v = node.edges.iter().map(|&(e, w)| (e, w, true));
            let on_w = node
                .preds
                .iter()
                .filter(|&&(e, w)| !(node.parent == Some(w) && node.parent_role == Some(e)))
                .map(|&(e, w)| (e, w, false));
            // #465: `(resolved w, edge role, stored_on_v)` triples already examined at
            // this `v`. A repeat cannot change the answer. Without this, a nominal
            // whose merged-away neighbours all resolve to one node re-ran
            // `count_role_succ_upto` over its whole edge list once per dead edge.
            let mut examined: SmallVec<[(HNode, Role, bool); 8]> = SmallVec::new();
            for (e, w, stored_on_v) in on_v.chain(on_w) {
                let w = self.resolve(w);
                if w == v || examined.contains(&(w, e, stored_on_v)) {
                    continue;
                }
                examined.push((w, e, stored_on_v));
                if self.node_carries_nominal(w) {
                    if !sc.counted[vi as usize] && self.nn_reads(v, w, e, stored_on_v) {
                        if vi == 0 {
                            return true;
                        }
                        sc.counted[vi as usize] = true;
                        sc.newly.push(vi);
                    }
                    continue;
                }
                let (ep, idx) = sc.slot[w.index()];
                let wi = if ep == epoch { idx } else { enter(sc, w) };
                sc.rev[wi as usize].push((vi, e, stored_on_v));
            }
        }
        while let Some(wi) = sc.newly.pop() {
            for k in 0..sc.rev[wi as usize].len() {
                let (vi, e, stored_on_v) = sc.rev[wi as usize][k];
                if !sc.counted[vi as usize]
                    && self.nn_reads(
                        sc.region[vi as usize],
                        sc.region[wi as usize],
                        e,
                        stored_on_v,
                    )
                {
                    if vi == 0 {
                        return true;
                    }
                    sc.counted[vi as usize] = true;
                    sc.newly.push(vi);
                }
            }
        }
        false
    }

    /// #376: whether a `≤` on `w` counts its neighbour `v` over the edge `e`
    /// (stored on `v` when `stored_on_v`) and still has room (at most `k` witnesses).
    fn nn_reads(&self, v: HNode, w: HNode, e: Role, stored_on_v: bool) -> bool {
        let hier = self.sub_roles.as_ref();
        let node = &self.nodes[v.index()];
        self.nodes[w.index()].at_most.iter().any(|&(r, q, k)| {
            let counts = if stored_on_v {
                self.inverse_func_merge && role_matches(e.flip(), r, hier)
            } else {
                role_matches(e, r, hier)
            };
            counts
                && q.is_none_or(|q| node.has(q))
                && self.count_role_succ_upto(w, r, q, k as usize + 1) <= k as usize
        })
    }

    /// Whether [`Self::nn_counted`] can return true anywhere in the graph. It
    /// returns true only for a `≤` on a nominal-like neighbour, and nominal-likeness
    /// bottoms out at a node carrying a nominal, so that `≤` chain starts at a node
    /// that carries a nominal and has a `≤`. Without one it is false everywhere.
    fn nn_counted_possible(&self) -> bool {
        if let Some(p) = self.nn_possible {
            return p;
        }
        (0..self.nodes.len()).any(|i| {
            let n = HNode(u32::try_from(i).expect("fits u32"));
            !self.nodes[i].at_most.is_empty() && self.node_carries_nominal(n)
        })
    }

    /// [`Self::nn_counted_possible`], computed once and then kept current by the
    /// two sites that can turn it true (see `nn_possible`).
    fn nn_possible_now(&mut self) -> bool {
        let p = self.nn_counted_possible();
        self.nn_possible = Some(p);
        p
    }

    fn node_has_visible_nominal(&self, n: HNode) -> bool {
        let Some((start, count)) = self.nominals else {
            return false;
        };
        let l = &self.nodes[n.index()].labels;
        let i = l.partition_point(|c| c.index() < start);
        l[i..]
            .iter()
            .take_while(|c| c.index() < start.saturating_add(count))
            .any(|c| {
                self.visible_nominals
                    .as_ref()
                    .is_none_or(|v| v[(c.index() - start) as usize])
            })
    }

    /// Whether class `c` names a singleton nominal `{a}` (`HF4a`).
    fn is_nominal(&self, c: ClassId) -> bool {
        match self.nominals {
            Some((start, count)) => {
                let i = c.index();
                i >= start && i < start.saturating_add(count)
            }
            None => false,
        }
    }

    /// Override the #128 head-present skip (normally cached from
    /// `RUSTDL_HEAD_PRESENT_SKIP` at construction). Lets a test set the flag
    /// DIRECTLY rather than mutating process env, which is global and would race
    /// across parallel test threads.
    #[must_use]
    pub fn with_head_present_skip(mut self, on: bool) -> Self {
        self.head_present_skip = on;
        self
    }

    /// Override the #137 re-seed net (`RUSTDL_RESEED_VERIFY`, normally cached at
    /// construction). Tests use it to observe the incremental drain on its own.
    #[must_use]
    pub fn with_reseed_verify(mut self, on: bool) -> Self {
        self.reseed_verify = on;
        self
    }

    /// Override `RUSTDL_HYPER_EDGE_PIN` (normally cached at construction), so a
    /// test can set it without mutating process env.
    #[must_use]
    pub fn with_edge_pin(mut self, on: bool) -> Self {
        self.edge_pin = on;
        self
    }

    /// Supply the HF2 role hierarchy so `R`-edges satisfy `S`-atoms
    /// when `R ⊑* S`. Without it, role matching is reflexive only.
    ///
    /// Also rebuilds `ClauseIndexes` with symmetric-role awareness (Variant R):
    /// first-leg forward atoms on symmetric roles are added to
    /// `inverse_first_trigger` so they fire at the edge TARGET as well as
    /// the source. This is a zero-cost no-op when no role is symmetric.
    #[must_use]
    pub fn with_sub_roles(mut self, hierarchy: RoleHierarchy) -> Self {
        // Rebuild the index now that we have the hierarchy. The `new()` /
        // `new_seeded()` constructors pass `None` (hierarchy not yet available);
        // this call is the first moment both clauses and the hierarchy are in scope.
        self.indexes = std::sync::Arc::new(build_clause_indexes(self.clauses, Some(&hierarchy)));
        self.sub_roles = Some(hierarchy);
        self
    }

    /// Set the role hierarchy WITHOUT rebuilding `ClauseIndexes`. Use only when
    /// the engine's index was already built hierarchy-aware
    /// (`build_clause_indexes(.., Some(&h))`), e.g. the amortized classify-label
    /// path that supplies a prebuilt index via `new_with_prebuilt`. Setting the
    /// hierarchy enables `role_matches` symmetry + sub-role matching; the index
    /// (trigger sets) must already reflect the same hierarchy.
    #[must_use]
    pub fn with_sub_roles_keep_index(mut self, hierarchy: RoleHierarchy) -> Self {
        self.sub_roles = Some(hierarchy);
        self
    }

    /// Resolve a node through the merge union-find to its canonical
    /// representative (H3c). Identity for un-merged nodes.
    fn resolve(&self, n: HNode) -> HNode {
        let mut r = n;
        // Path halving (#465): each step points a node at its grandparent, so a chain
        // walked once is about half as long next time. Without it, an NN-rule merge,
        // which makes the new node the survivor, lengthened the chain behind every
        // earlier ghost, and `nn_counted` spent most of its time walking those chains.
        // Exact: a node is only ever repointed to another node on its own chain, so
        // the root that `resolve` returns does not change.
        loop {
            #[cfg(test)]
            RESOLVE_STEPS.with(|c| c.set(c.get() + 1));
            let p = self.representative[r.index()].get();
            if p == r {
                return r;
            }
            let gp = self.representative[p.index()].get();
            self.representative[r.index()].set(gp);
            r = gp;
        }
    }

    /// Add class `c` to node `n` with backjumping dep-set `deps`,
    /// emitting a [`Event::Label`] on a *first* add (so its newly-enabled
    /// clauses fire). Returns whether the label was newly added.
    fn add_label(&mut self, n: HNode, c: ClassId, deps: DepSet) -> bool {
        // Resolve-on-read (advisor §4): a head derived onto a folded node must
        // land on the survivor, not be stranded on the ghost. Identity /
        // byte-identical when the flag is off.
        let n = if self.inverse_func_merge {
            self.resolve(n)
        } else {
            n
        };
        // Check through a read first: `add` is a no-op on a present label, and
        // taking the node mutably would copy it if a snapshot still shares it.
        if self.nodes[n.index()].has(c) {
            return false;
        }
        if self.nodes[n.index()].add(c, deps) {
            // #613 B4: keep the label index in step (ascending, no duplicates).
            if let Some(ix) = self.label_index.as_mut() {
                let i = n.0;
                let list = ix.entry(c).or_default();
                if let Err(pos) = list.binary_search(&i) {
                    list.insert(pos, i);
                    self.label_index_log.push((c, i));
                }
            }
            if let (Some(holders), Some((start, count))) = (self.nn_holders.as_mut(), self.nominals)
                && let Some(k) = c.index().checked_sub(start)
                && k < count
            {
                holders[k as usize].push(n);
                if self.nn_undo_log {
                    self.nn_log.push(k);
                }
            }
            if !self.nodes[n.index()].at_most.is_empty() && self.node_carries_nominal(n) {
                self.nn_possible = Some(true);
            }
            // Shadow: mirror the insertion into shadow_label_deps at the same
            // sorted position so the two vecs stay parallel. Guard: flag-off
            // does zero work here.
            if self.shadow_dep_probe {
                // `add` already inserted `c` into `labels` at its sorted position.
                // Find that position by binary search (guaranteed to succeed).
                let node = &mut self.nodes[n.index()];
                if let Ok(pos) = node.labels.binary_search_by_key(&c.index(), |l| l.index()) {
                    node.shadow_label_deps.insert(pos, deps);
                }
            }
            self.worklist.push(Event::Label(n, c));
            true
        } else {
            false
        }
    }

    /// Widen an EXISTING label `c`'s dep-set at node `n` by unioning in
    /// `extra` (no-op if `c` is absent). Overrides [`HyperNode::add`]'s
    /// keep-first rule for the one place it must be widened: folding the
    /// merge-causation dep into a merge-copied label that was already
    /// present (see [`Self::merge_with_cause`]). Sound — widening a
    /// label's dep only reduces backjumping, never the reverse. Does NOT
    /// re-enqueue the label (its clauses already fired on first add).
    fn fold_label_dep(&mut self, n: HNode, c: ClassId, extra: DepSet) {
        // Skip through a read when the fold changes nothing, so a node a
        // snapshot shares is not copied for a no-op (see [`Nodes`]).
        {
            let node = &self.nodes[n.index()];
            match node.labels.binary_search_by_key(&c.index(), |l| l.index()) {
                Err(_) => return,
                Ok(pos) => {
                    let same = node.label_deps[pos].union(extra) == node.label_deps[pos]
                        && node
                            .shadow_label_deps
                            .get(pos)
                            .is_none_or(|d| d.union(extra) == *d);
                    if same {
                        return;
                    }
                }
            }
        }
        let node = &mut self.nodes[n.index()];
        if let Ok(pos) = node.labels.binary_search_by_key(&c.index(), |l| l.index()) {
            node.label_deps[pos] = node.label_deps[pos].union(extra);
            // Shadow: mirror the fold. Only when probe is on (shadow_label_deps
            // is only populated then; `pos < len` guard handles the off case too
            // if somehow the vecs diverge).
            if pos < node.shadow_label_deps.len() {
                node.shadow_label_deps[pos] = node.shadow_label_deps[pos].union(extra);
            }
        }
    }

    /// Phase 1b `BackPropAborted` runtime sentinel hook. Adds a label
    /// identically to [`Self::add_label`], but additionally sets the
    /// `snapshot_backprop_aborted` flag whenever `n` is a snapshot-
    /// origin node (i.e., reconstructed via [`Self::from_snapshot`]).
    ///
    /// Phase 1b ships the infrastructure (this method, the flag, the
    /// accessor) but no production code path invokes it yet —
    /// `BackPropRisk::Safe` already excludes the hazards that would
    /// trigger genuine back-propagation. Phase 3 will hook this at
    /// the inverse-role / nominal / cardinality back-prop sites
    /// (`fire_clause`'s `succ_trigger` path and `merge`'s label
    /// propagation) when the per-class classifier loosens the gate.
    ///
    /// Replay reads the flag after `decide` and returns
    /// `ReplayVerdict::BackPropAborted` if it fired — see
    /// [`crate::replay::replay_with_neg_sup`]. See spec §4.3.
    #[allow(
        dead_code,
        reason = "Phase 1b infrastructure for Phase 3 back-prop site hooks"
    )]
    pub(crate) fn add_label_via_backprop(&mut self, n: HNode, c: ClassId, deps: DepSet) -> bool {
        if self
            .snapshot_origin
            .get(n.index())
            .copied()
            .unwrap_or(false)
        {
            self.snapshot_backprop_aborted = true;
        }
        self.add_label(n, c, deps)
    }

    /// Phase 1b `BackPropAborted` runtime sentinel accessor. Read after
    /// `decide` to detect whether any back-propagation event during
    /// the run targeted a snapshot-origin node. See
    /// [`Self::add_label_via_backprop`] and spec §4.3.
    #[must_use]
    pub(crate) fn snapshot_backprop_aborted(&self) -> bool {
        self.snapshot_backprop_aborted
    }

    /// #564: fixpoints the merge-churn guard stopped (`SearchStats::merge_churn_stops`),
    /// without cloning the stats.
    #[must_use]
    pub fn merge_churn_stops(&self) -> u64 {
        self.stats.merge_churn_stops
    }

    /// #661, #754: keep the consistency safety check at least as broad
    /// as the ordinary subset rule, even when generation refused a pair.
    /// A newly admitted candidate necessarily has unequal parent labels,
    /// so it triggers rechecking immediately. All other candidates retain
    /// their order. If a backwards obligation prevented a block earlier
    /// in this decision, verify even if the labels have since caught up.
    /// Otherwise use one scan under the existing deadline. Neither path
    /// authorizes blocking or changes the validator's predicate.
    pub fn needs_consistency_recheck(&mut self, deadline: Option<Instant>) -> Option<bool> {
        if self.saw_backwards_obligation {
            return Some(true);
        }
        self.scan_non_equality::<true>(deadline)
    }

    /// #661: whether the graph holds a block that is not an *equality* block. Call it
    /// only after a `Sat`, on the graph that `Sat` left.
    ///
    /// Default pair-blocking is a *subset* condition, `L(n) ⊆ L(m)` and `L(np) ⊆ L(mp)`
    /// (see `blocked_scan_with`). Unravelling a blocked node into a copy of its blocker
    /// gives the copy the blocker's surplus labels, and a clause that reads them across
    /// the edge (`R(x,y) ∧ B(y) → X(x)` from `∃R.B ⊑ X`, an inverse `∀`, a `≤` on the
    /// parent) can fire at the parent with a head the parent lacks. The graph is then not
    /// a model and its `Sat` is wrong (#661: `pair2`, `inv1t`, `ch2`). An *equality*
    /// block, where node labels, parent labels, the roles on the parent edge and the
    /// parent's `at_most` list are all equal, gives the copy nothing its blocker's
    /// neighbourhood did not already satisfy, but only for clauses that read a node and
    /// its direct neighbours. Generation now checks guarded linear paths
    /// (#661), but this independent scan does not certify deeper bodies
    /// or transitive edges. `Some(false)` means "no subset block".
    ///
    /// Every live, unpruned node with a parent is checked with the scan's own predicate
    /// on the final labels: its cached blocker (`block_witness`) first, where the scan is
    /// label-pure (the condition [`Self::is_blocked`] uses for that cache), else a scan.
    /// Conservative: a node that already generated its successors but now finds a
    /// blocker counts too. Read-only: the search statistics are restored.
    ///
    /// Returns `None` if `deadline` passes first, checked before the first node and every
    /// 256 after it. The scans are not free: on graphs of ~250k blocked nodes they took 48
    /// to 170+ s unbounded (`ore_ont_11053`, `4033`; the s708 sweep). A caller must read
    /// `None` as "may have one".
    ///
    /// Known gaps (Fable's #708 review), theoretical, not seen on a fixture:
    /// - a `≤` merge can leave a node's `parent` pointing at the pre-merge parent; the
    ///   comparison then reads that parent's labels, not the merged node's;
    /// - with double blocking off (`hyper_double_block_enabled() == false`) the scan
    ///   blocks on node labels alone, and a parentless node is skipped here, so a block
    ///   that never compared parents is not reported.
    pub fn has_non_equality_block(&mut self, deadline: Option<Instant>) -> Option<bool> {
        self.scan_non_equality::<false>(deadline)
    }

    fn scan_non_equality<const RECHECK: bool>(
        &mut self,
        deadline: Option<Instant>,
    ) -> Option<bool> {
        let saved = self.stats.clone();
        self.nodes.sync();
        let guard_inert = !self.nominal_guard || self.nominals.is_none_or(|(_, c)| c == 0);
        let witness_usable =
            self.block_witness_on && guard_inert && !(self.nn_guard && self.nn_possible_now());
        let mut found = Some(false);
        for i in 0..self.nodes.len() {
            if i % 256 == 0 && deadline.is_some_and(|d| Instant::now() >= d) {
                found = None;
                break;
            }
            let n = HNode(u32::try_from(i).expect("node count fits u32"));
            if self.resolve(n) != n || self.nodes[i].pruned {
                continue;
            }
            let Some(np) = self.nodes[i].parent else {
                continue;
            };
            let order = self.nodes.hdr(i).order;
            let witness = witness_usable
                .then(|| self.block_witness.get(i).copied())
                .flatten()
                .filter(|&w| w != u32::MAX)
                .map(HNode)
                .filter(|&w| self.witness_still_blocks(n, w, order));
            let Some(m) =
                witness.or_else(|| self.blocked_scan::<RECHECK>(n, order, &mut false, &mut false))
            else {
                continue;
            };
            let mp = self.nodes[m.index()].parent.unwrap_or(m);
            if self.nodes[i].labels != self.nodes[m.index()].labels
                || (np != mp && self.nodes[np.index()].labels != self.nodes[mp.index()].labels)
                || self.parent_edge_roles(np, n) != self.parent_edge_roles(mp, m)
                || (np != mp && self.nodes[np.index()].at_most != self.nodes[mp.index()].at_most)
            {
                found = Some(true);
                break;
            }
        }
        self.stats = saved;
        found
    }

    /// #661: the roles on the edge between `p` and its child `c`, either direction (an
    /// edge from `c` to `p` counted inverted), sorted and deduplicated, through merges.
    fn parent_edge_roles(&self, p: HNode, c: HNode) -> Vec<Role> {
        let (rp, rc) = (self.resolve(p), self.resolve(c));
        let mut roles: Vec<Role> = self.nodes[p.index()]
            .edges
            .iter()
            .filter(|&&(_, t)| self.resolve(t) == rc)
            .map(|&(r, _)| r)
            .chain(
                self.nodes[c.index()]
                    .edges
                    .iter()
                    .filter(|&&(_, t)| self.resolve(t) == rp)
                    .map(|&(r, _)| r.flip()),
            )
            .collect();
        roles.sort_unstable_by_key(|r| (r.role_id().index(), r.is_inverse()));
        roles.dedup();
        roles
    }

    /// Clauses this engine's matcher refuses ([`ClauseIndexes::refused_clauses`]):
    /// they never fire, so their constraint is not enforced. Read off the engine's
    /// own indexes, which can differ from [`refused_clause_count`] under
    /// `RUSTDL_WIDE_BODY_VARS` (#387).
    #[must_use]
    pub fn refused_clauses(&self) -> usize {
        self.indexes.refused_clauses()
    }

    /// Search instrumentation from the last [`decide`] call.
    #[must_use]
    pub fn stats(&self) -> SearchStats {
        let mut stats = self.stats.clone();
        stats.deadline_cut |= self.match_clock_cut.get() || self.partition_deadline_hit;
        stats
    }

    /// True iff every clause is Horn (≤1 head atom). H1 only
    /// handles this fragment; callers gate on it.
    #[must_use]
    pub fn all_horn(clauses: &[DlClause]) -> bool {
        clauses.iter().all(DlClause::is_horn)
    }

    /// #683: set `child`'s generating parent and record it in the parent's `kids`.
    fn set_parent(&mut self, child: HNode, parent: HNode) {
        self.nodes[child.index()].parent = Some(parent);
        self.nodes[parent.index()].kids.push(child);
    }

    fn new_node(&mut self) -> HNode {
        let id = u32::try_from(self.nodes.len()).expect("node count fits u32");
        self.nodes.push(HyperNode {
            order: id,
            ..HyperNode::default()
        });
        let n = HNode(id);
        self.representative.push(std::cell::Cell::new(n));
        // Nodes created during decide are NOT snapshot-origin; the
        // sentinel only fires on labels propagated INTO the original
        // snapshot's reconstructed nodes.
        self.snapshot_origin.push(false);
        // Fire empty-body (`⊤ → …`) clauses at the new node.
        if !self.indexes.empty_body.is_empty() || !self.extra_indexes.empty_body.is_empty() {
            self.worklist.push(Event::NodeNew(n));
        }
        n
    }

    /// Anywhere blocking: `n` is blocked if some *earlier-created*
    /// node `m` has `L(n) ⊆ L(m)`. A blocked node generates no
    /// successors (the witness `m` already realises everything `n`
    /// would). Sound for the Horn fragment (no inverse roles enter
    /// the blocking condition here; that refinement is H3).
    fn is_blocked(&mut self, n: HNode) -> bool {
        self.stats.is_blocked_calls += 1;
        // #675: a pruned node generates nothing.
        if self.nominal_parent_guard && self.nodes[n.index()].pruned {
            return true;
        }
        // #376: no nominal classes, nothing for the witness guard to find.
        self.nn_guard &= self.nominals.is_some_and(|(_, count)| count > 0);
        if self.nominal_guard
            && self.visible_nominals.is_none()
            && let Some((start, count)) = self.nominals
        {
            let vis = self.compute_visible_nominals(start, count);
            // Nothing visible: the guard has nothing to refuse, so skip its
            // per-call label scans.
            self.nominal_guard = vis.iter().any(|&v| v);
            self.visible_nominals = Some(vis);
        }
        self.nodes.sync();
        let ln_order = self.nodes.hdr(n.index()).order;
        // #613 part B: the witness and the memo answer without a scan only where the
        // scan is a pure function of the labels: no nominal guard and no `≤` on a
        // nominal (`nn_possible`), whose refusals feed the merge-churn guard.
        // The nominal guard is inert without nominal classes (`node_has_visible_nominal`
        // is then false for every node).
        let guard_inert = !self.nominal_guard || self.nominals.is_none_or(|(_, c)| c == 0);
        let cacheable = (self.block_witness_on || self.block_memo_on)
            && guard_inert
            && !(self.nn_guard && self.nn_possible_now());
        if cacheable && let Some(answer) = self.blocked_from_cache(n, ln_order) {
            #[cfg(debug_assertions)]
            {
                // Shadow: the full scan must agree. It runs without touching the
                // stats or the guard refusals, so debug and release builds take
                // the same decisions.
                let saved = self.stats.clone();
                let refusals = (self.path_refused.clone(), self.joint_refused.clone());
                self.shadow_scan = true;
                let scanned = self
                    .blocked_scan::<false>(n, ln_order, &mut false, &mut false)
                    .is_some();
                self.stats = saved;
                self.shadow_scan = false;
                (self.path_refused, self.joint_refused) = refusals;
                debug_assert_eq!(
                    scanned, answer,
                    "#613 part B: the blocking cache disagrees with the scan at {n:?}"
                );
            }
            return answer;
        }
        let mut obligation = false;
        let mut refused = false;
        let before = self.parent_refusals();
        let blocker = self.blocked_scan::<false>(n, ln_order, &mut obligation, &mut refused);
        // #808: a wide bucket can contain hundreds of equal children.
        // Charge the failed scan once, independent of candidate count.
        if blocker.is_none() && refused {
            self.refused_parent_scans += 1;
            self.parent_driven_scans += usize::from(self.parent_refusals() > before);
        }
        if blocker.is_none() && obligation {
            self.saw_backwards_obligation = true;
        }
        // The extra witnesses are only hints for disjunction ranking.
        // Generation retains the original cache gate and refusal accounting.
        if cacheable || (self.equal_parent_labels && self.double_blocking && blocker.is_some()) {
            match blocker {
                Some(m) if self.block_witness_on => {
                    let i = n.index();
                    if self.block_witness.len() <= i {
                        self.block_witness.resize(i + 1, u32::MAX);
                    }
                    self.block_witness[i] = m.0;
                }
                None if self.block_memo_on => {
                    self.block_memo = Some((n, self.merges_done));
                    self.nodes.low_water = None;
                }
                _ => {}
            }
        }
        blocker.is_some()
    }

    /// #613 part B: a cached answer to [`Self::is_blocked`], or `None` to scan. Called
    /// only where the scan is label-pure (see `is_blocked`), after `nodes.sync()`.
    ///
    /// * B3, the memo: `n` was found not blocked and since then no node ordered
    ///   before it was written (`Nodes::low_water`), no merge happened and no branch
    ///   was restored (which clears the memo). A blocker and its parent are both
    ///   older than `n`. Under ordinary inclusion, growing `n` only makes
    ///   blocking harder. With #754 it can consume a surplus trigger, so
    ///   a write to `n` itself must also invalidate the negative memo.
    /// * B2, the witness: the node that last blocked `n`, re-checked with the same
    ///   predicate the scan applies to each candidate. If it still holds, the scan
    ///   would also find a blocker, so the answer is `true`.
    ///
    /// The stats a scan would bump for the decision are bumped here too.
    fn blocked_from_cache(&mut self, n: HNode, ln_order: u32) -> Option<bool> {
        let pair_eligible = self.double_blocking && self.nodes.hdr(n.index()).parent.is_some();
        if self.block_memo_on
            && self.block_memo == Some((n, self.merges_done))
            && self.nodes.low_water.is_none_or(|w| {
                let growth_cannot_block = !self.equal_parent_labels && self.equal_only.is_none();
                w > n.index() || (growth_cannot_block && w == n.index())
            })
        {
            self.stats.block_memo_hits += 1;
            if pair_eligible {
                self.stats.block_eligible += 1;
            }
            return Some(false);
        }
        if !self.block_witness_on {
            return None;
        }
        let m = *self.block_witness.get(n.index())?;
        if m == u32::MAX {
            return None;
        }
        let m = HNode(m);
        if !self.witness_still_blocks(n, m, ln_order) {
            return None;
        }
        self.stats.block_witness_hits += 1;
        if pair_eligible {
            self.stats.block_eligible += 1;
        }
        self.stats.blocks_fired += 1;
        Some(true)
    }

    /// Pair blocking already compares the immediate parents. Beyond
    /// them, refuse reuse if a matching tree path starts at a guarded
    /// ancestor of n but the same obligation is absent above m. Read
    /// live labels, since a cached witness can predate an ancestor write.
    fn preserves_guarded_paths(&self, n: HNode, np: HNode, mp: HNode) -> bool {
        let Some(hit) = &self.path_refused else {
            return true;
        };
        if !self.equal_parent_labels {
            return true;
        }
        // Two children of one node share every ancestor.
        if np == mp {
            return true;
        }
        let base = &self.indexes.guarded_paths;
        let extra = &self.extra_indexes.guarded_paths;
        let longest = base.longest.max(extra.longest);
        let parent = &self.nodes[np.index()];
        let (Some(first), Some(last), Some(root)) = (
            parent.parent_role,
            self.nodes[n.index()].parent_role,
            parent.parent,
        ) else {
            return true;
        };
        let other = &self.nodes[mp.index()];
        let peer = other.parent.filter(|_| other.parent_role == Some(first));
        let step = |node: HNode, role| {
            let child = &self.nodes[node.index()];
            child.parent.filter(|_| child.parent_role == Some(role))
        };
        // The starting node of a prefix of `len` roles is `len` edges above n.
        let mut start = Some(root);
        for len in 2..=longest {
            let Some(source) = start else { break };
            let labels = &self.nodes[source.index()].labels;
            let key = (first, last);
            'clause: for ci in base
                .active(key, len, labels)
                .chain(extra.active(key, len, labels))
            {
                let plan = self.match_plan(ci).expect("indexed linear plan");
                let mut above = root;
                let mut candidate = peer;
                for &idx in plan.order[..len - 2].iter().rev() {
                    let role = plan.role_atoms[idx].0;
                    let Some(next) = step(above, role) else {
                        continue 'clause;
                    };
                    above = next;
                    candidate = candidate.and_then(|k| step(k, role));
                }
                debug_assert_eq!(above, source);
                let guarded =
                    |k: HNode| plan.x_classes.iter().all(|&a| self.nodes[k.index()].has(a));
                if guarded(source) && !candidate.is_some_and(guarded) {
                    hit.set(hit.get() + 1);
                    return false;
                }
            }
            start = self.nodes[source.index()].parent;
        }
        true
    }

    /// B2: whether `m` still blocks `n` under the scan's per-candidate predicate, with
    /// the nominal guard and the nn guard off (the caller's gate).
    fn witness_still_blocks(&self, n: HNode, m: HNode, ln_order: u32) -> bool {
        if m.index() >= self.nodes.len() {
            return false;
        }
        let hm = self.nodes.hdr(m.index());
        if hm.order >= ln_order {
            return false;
        }
        if self
            .probe_floor
            .is_some_and(|f| n.index() >= f && m.index() < f)
        {
            return false;
        }
        let (ln, lm) = (&self.nodes[n.index()], &self.nodes[m.index()]);
        if !self.double_blocking {
            return subset_sorted(&ln.labels, &lm.labels);
        }
        let (Some(np), Some(mp)) = (ln.parent, hm.parent) else {
            return false;
        };
        // #675: the scan's dead-blocker and nominal-parent refusals. Defensive: no test
        // pins it. The witness cache runs only when no nominal is visible, and every
        // #675 fixture forces one, so removing this check changes no test outcome.
        if self.nominal_parent_guard
            && (self.dead_blocker(m) || self.parent_carries_nominal(np, mp))
        {
            return false;
        }
        // Bucket membership: the scan iterates `block_index[parent_role(n)]`, and a
        // node with a parent is pushed into its own parent role's bucket when it is
        // created; `restore` moves the buckets with the nodes.
        ln.parent_role.is_some()
            && lm.parent_role == ln.parent_role
            && !self.folded_sibling(n, m, np, mp)
            && self.may_block_unequally(n, m)
            && subset_sorted(&ln.labels, &lm.labels)
            && self.parent_labels_match(
                n,
                m,
                &self.nodes[np.index()].labels,
                &self.nodes[mp.index()].labels,
                &mut false,
                &mut false,
            )
            // Last, as in the scan: a witness that cannot block anyway must
            // not use up the path refusal allowance.
            && self.preserves_guarded_paths(n, np, mp)
            && !self.owes_its_parent(n, m)
    }

    /// The blocking scan behind [`Self::is_blocked`]: the first blocker found, if any.
    fn blocked_scan<const RECHECK: bool>(
        &mut self,
        n: HNode,
        ln_order: u32,
        obligation: &mut bool,
        refused: &mut bool,
    ) -> Option<HNode> {
        let indexed = self.block_label_index_on && self.wants_label_index(n);
        if indexed {
            self.ensure_label_index();
        }
        let found = self.blocked_scan_with::<RECHECK>(n, ln_order, indexed, obligation, refused);
        #[cfg(debug_assertions)]
        if indexed {
            // Shadow (#613 B4): the indexed scan must return the very node the full
            // scan returns. Re-run without the index, stats and guard refusals
            // untouched.
            let saved = self.stats.clone();
            let refusals = (self.path_refused.clone(), self.joint_refused.clone());
            self.shadow_scan = true;
            let full =
                self.blocked_scan_with::<RECHECK>(n, ln_order, false, &mut false, &mut false);
            self.stats = saved;
            self.shadow_scan = false;
            (self.path_refused, self.joint_refused) = refusals;
            debug_assert_eq!(
                found, full,
                "#613 B4: the label index changed the blocker of {n:?}"
            );
        }
        found
    }

    /// #613 B4: whether the candidate scan for `n` is long enough for the label
    /// index to pay: a parent-role bucket (pair blocking) or a node count (anywhere
    /// blocking) of at least [`LABEL_INDEX_MIN`].
    fn wants_label_index(&self, n: HNode) -> bool {
        if self.nodes[n.index()].labels.is_empty() {
            return false;
        }
        if self.double_blocking {
            let Some(nr) = self.nodes[n.index()].parent_role else {
                return false;
            };
            self.block_index
                .as_ref()
                .and_then(|ix| ix.get(&nr))
                .is_some_and(|b| b.len() >= self.label_index_min)
        } else {
            self.nodes.len() >= self.label_index_min
        }
    }

    /// #613 B4: build the label index from the current graph, once. Every later
    /// new label reaches it through `add_label` (all other label writes happen at
    /// construction, before any scan), and `restore` undoes the branch's entries.
    fn ensure_label_index(&mut self) {
        if self.label_index.is_some() {
            return;
        }
        let mut ix: std::collections::HashMap<ClassId, Vec<u32>> = std::collections::HashMap::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let i = u32::try_from(i).expect("node index fits u32");
            for &c in &node.labels {
                ix.entry(c).or_default().push(i);
            }
        }
        self.label_index = Some(ix);
        self.label_index_log.clear();
    }

    /// #613 B4: the label index's list for `n`'s rarest label (ascending node
    /// indices). Any blocker carries every label of `n`, so it is on this list.
    fn rarest_label_list(&self, n: HNode) -> Option<&[u32]> {
        let ix = self.label_index.as_ref()?;
        self.nodes[n.index()]
            .labels
            .iter()
            .map(|c| ix.get(c).map_or(&[][..], Vec::as_slice))
            .min_by_key(|l| l.len())
    }

    /// The scan itself. With `indexed`, the candidates are the rarest-label list of
    /// `n`, restricted to the bucket (pair blocking): the same nodes as the bucket
    /// scan's that can pass the subset test, in the same (ascending) order, so the
    /// first that passes is the same node.
    fn blocked_scan_with<const RECHECK: bool>(
        &mut self,
        n: HNode,
        ln_order: u32,
        indexed: bool,
        obligation: &mut bool,
        refused: &mut bool,
    ) -> Option<HNode> {
        if self.double_blocking {
            // HF2 pair blocking uses label inclusion at both endpoints
            // and equal incoming roles. #754 can tighten the parent check.
            // The root is never blocked (no parent). Performance:
            // iterate only same-parent-role nodes via `block_index`
            // (O(bucket) vs O(n) for the full scan).
            let (np, nr) = {
                let ln = &self.nodes[n.index()];
                let np = ln.parent?;
                let nr = ln.parent_role.expect("non-root has parent_role");
                (np, nr)
            };
            // #361: a node carrying a nominal is one individual, so it is never a
            // blocker (below), as in the main tableau's anywhere blocking: a blocked
            // copy of it would be a second element with the same nominal, and
            // `{a} : ≥3 s.{a,b}` read consistent with two witnesses blocked by a third
            // that had merged into `a`. Only nominals a copy could contradict
            // (`compute_visible_nominals`), and only for a representative `n`: a
            // merged-away node's labels are stale, and blocking it costs nothing.
            // Checked only on a candidate that would otherwise block, so a block
            // costs one label scan; that also covers a nominal `n` (`L(n) ⊆ L(m)`
            // puts its nominal on `m`).
            let guard = self.nominal_guard && self.resolve(n) == n;
            self.stats.block_eligible += 1;
            // #680 N2′: with `n`'s own parent carrying a nominal, `parent_carries_nominal(np,
            // mp)` below holds for every candidate `mp`, so the walk cannot find a blocker.
            // Return at once: the same `None`, without walking the bucket. That walk is
            // O(bucket) per scan, and quadratic on a chain of individuals whose witnesses
            // share a parent role. `np` is read under `&self` here and in the loop, so the
            // check cannot change between the two.
            if self.nominal_parent_guard && self.node_carries_nominal(self.resolve(np)) {
                self.stats.nominal_parent_scan_skips += 1;
                return None;
            }
            // Iterate the candidate bucket in place (no per-call clone — the
            // immutable borrow of `block_index` coexists with the immutable
            // borrows of `nodes`; `stats` is written only after the loop, so no
            // conflicting mutable borrow is held during it). Behaviour-identical
            // to the old clone-then-scan.
            let mut compares: u64 = 0;
            let (mut nn_checks, mut nn_refusals) = (0u64, 0u64);
            let mut parent_refusals: u64 = 0;
            let nn_possible = self.nn_guard && self.nn_possible_now();
            let mut blocker: Option<HNode> = None;
            if let Some(bucket) = self.block_index.as_ref().and_then(|ix| ix.get(&nr)) {
                // Candidates are filtered on their contiguous headers; only a
                // survivor's labels are walked (see [`Nodes`]).
                let (hn, hnp) = (*self.nodes.hdr(n.index()), *self.nodes.hdr(np.index()));
                // #613 B4: the bucket, or (indexed) the bucket members on the list of
                // `n`'s rarest label. A node is in the bucket iff its `parent_role`
                // is `nr` (pushed there when created); the list may hold stale
                // entries past the graph, which are skipped.
                let len = self.nodes.len();
                let label_list = if indexed {
                    self.rarest_label_list(n)
                } else {
                    None
                };
                let via_index = label_list
                    .into_iter()
                    .flatten()
                    .copied()
                    .take_while(|&i| i < ln_order)
                    .filter(|&i| {
                        (i as usize) < len && self.nodes[i as usize].parent_role == Some(nr)
                    })
                    .map(HNode);
                let via_bucket = label_list
                    .is_none()
                    .then_some(bucket)
                    .into_iter()
                    .flatten()
                    .copied();
                for m_hnode in via_index.chain(via_bucket) {
                    let hm = self.nodes.hdr(m_hnode.index());
                    if hm.order >= ln_order {
                        continue;
                    }
                    let Some(mp) = hm.parent else {
                        continue;
                    };
                    if self
                        .probe_floor
                        .is_some_and(|f| n.index() >= f && m_hnode.index() < f)
                    {
                        continue;
                    }
                    // #675: a pruned candidate never blocks, nor does a merged-away one
                    // in a pool with nominal classes (`dead_blocker`), nor a pair with a
                    // nominal-carrying parent (see `wedge_nominal_parent_guard_enabled`).
                    if self.nominal_parent_guard {
                        if self.dead_blocker(m_hnode) {
                            continue;
                        }
                        if self.parent_carries_nominal(np, mp) {
                            parent_refusals += 1;
                            continue;
                        }
                    }
                    compares += 1;
                    // Cheap rejects before the label walks: a subset cannot be
                    // longer, and its Bloom signature must be covered. Both are
                    // exact consequences of `L(n) ⊆ L(m)`, so the verdict is
                    // unchanged; they only skip walks that would return false.
                    let hmp = self.nodes.hdr(mp.index());
                    if hn.labels_len > hm.labels_len
                        || hn.label_sig & !hm.label_sig != 0
                        || hnp.labels_len > hmp.labels_len
                        || hnp.label_sig & !hmp.label_sig != 0
                    {
                        let (ln, lm) = (&self.nodes[n.index()], &self.nodes[m_hnode.index()]);
                        let (lnp, lmp) = (&self.nodes[np.index()], &self.nodes[mp.index()]);
                        // A signature out of step with its labels could reject a real
                        // blocker. Debug builds re-run the walk this skipped, which
                        // costs what a candidate cost before the prefilter (the walk
                        // usually exits at the first missing label). Recomputing all
                        // four signatures here instead scans every label of every
                        // candidate and made the debug test suite hang in CI.
                        debug_assert!(
                            !(subset_sorted(&ln.labels, &lm.labels)
                                && subset_sorted(&lnp.labels, &lmp.labels)),
                            "label_sig rejected a real blocker"
                        );
                        continue;
                    }
                    // The child still uses inclusion, even with equal parent
                    // labels. Surplus child labels can invalidate a Sat under
                    // back-propagation (#661).
                    if subset_sorted(
                        &self.nodes[n.index()].labels,
                        &self.nodes[m_hnode.index()].labels,
                    ) && (if RECHECK {
                        subset_sorted(
                            &self.nodes[np.index()].labels,
                            &self.nodes[mp.index()].labels,
                        )
                    } else {
                        self.parent_labels_match(
                            n,
                            m_hnode,
                            &self.nodes[np.index()].labels,
                            &self.nodes[mp.index()].labels,
                            obligation,
                            refused,
                        )
                    }) && !(guard && self.node_has_visible_nominal(m_hnode))
                    {
                        // #376: a would-be blocker that stands for an individual's
                        // `≤`-witness is refused (see `nn_counted`).
                        if nn_possible {
                            nn_checks += 1;
                            if self.nn_counted(m_hnode) {
                                nn_refusals += 1;
                                continue;
                            }
                        }
                        if self.folded_sibling(n, m_hnode, np, mp)
                            || !self.may_block_unequally(n, m_hnode)
                        {
                            continue;
                        }
                        // Keep the independent consistency scan on its broader predicate.
                        if !RECHECK && !self.preserves_guarded_paths(n, np, mp) {
                            // Share #808's per-failed-scan budget across candidates.
                            *refused = true;
                            continue;
                        }
                        if !RECHECK && self.owes_its_parent(n, m_hnode) {
                            *obligation = true;
                            *refused = true;
                            continue;
                        }
                        blocker = Some(m_hnode);
                        break;
                    }
                }
            }
            self.stats.block_compares += compares;
            self.stats.nn_guard_checks += nn_checks;
            self.stats.nn_guard_refusals += nn_refusals;
            self.stats.nominal_parent_refusals += parent_refusals;
            if blocker.is_some() {
                self.stats.blocks_fired += 1;
            }
            blocker
        } else {
            // Anywhere blocking (legacy; sound for SHIQ-no-inverse).
            // Snapshot the node count and iterate by index to keep
            // mutating `stats` clean of borrow conflicts.
            let guard = self.nominal_guard && self.resolve(n) == n;
            let nn_possible = self.nn_guard && self.nn_possible_now();
            let n_nodes = self.nodes.len();
            // #613 B4: every node, or (indexed) the nodes on the list of `n`'s rarest
            // label, in ascending order either way. Counted in locals, so the
            // iteration can borrow the index.
            let label_list = if indexed {
                self.rarest_label_list(n)
            } else {
                None
            };
            let via_index = label_list
                .into_iter()
                .flatten()
                .map(|&i| i as usize)
                .filter(|&i| i < n_nodes);
            let via_all = 0..if label_list.is_none() { n_nodes } else { 0 };
            let (mut compares, mut nn_checks, mut nn_refusals) = (0u64, 0u64, 0u64);
            let mut blocker = None;
            for i in via_index.chain(via_all) {
                let m_order = self.nodes.hdr(i).order;
                if m_order >= ln_order {
                    continue;
                }
                let m = HNode(u32::try_from(i).expect("fits u32"));
                if self.probe_floor.is_some_and(|f| n.index() >= f && i < f) {
                    continue;
                }
                compares += 1;
                let ln_labels = &self.nodes[n.index()].labels;
                let m_labels = &self.nodes[i].labels;
                // #915: what holds for a data value need not hold for an individual.
                if subset_sorted(ln_labels, m_labels)
                    && self.is_value_node(n) == self.is_value_node(m)
                    && !(guard && self.node_has_visible_nominal(m))
                {
                    if nn_possible {
                        nn_checks += 1;
                        if self.nn_counted(m) {
                            nn_refusals += 1;
                            continue;
                        }
                    }
                    blocker = Some(m);
                    break;
                }
            }
            self.stats.block_compares += compares;
            self.stats.nn_guard_checks += nn_checks;
            self.stats.nn_guard_refusals += nn_refusals;
            if blocker.is_some() {
                self.stats.blocks_fired += 1;
                return blocker;
            }
            None
        }
    }

    /// Run Horn hyperresolution to fixpoint. `max_iters` bounds the
    /// outer loop defensively. Disjunctive (non-Horn) clauses are
    /// skipped here — use [`HyperEngine::decide`] for branching.
    ///
    /// FOOTGUN: this calls `horn_fixpoint` directly, bypassing the one-time
    /// worklist seed that `decide_with_deadline` performs under
    /// `incremental_fixpoint`. It must NOT be used on an engine with
    /// `incremental_fixpoint` enabled unless the caller has already seeded the
    /// worklist (e.g. via `seed_worklist_from_graph`) — otherwise the first
    /// drain sees an empty worklist and returns `Sat` immediately (a total
    /// MISS). In production `run` is only used on non-incremental engines.
    #[must_use]
    pub fn run(&mut self, max_iters: usize) -> HyperResult {
        self.horn_fixpoint(max_iters)
    }

    /// Did the decision exhaust the guarded scan limit after branching?
    /// A pure Horn runaway is not a candidate for a deeper search.
    #[must_use]
    pub fn branch_scan_cut(&self) -> bool {
        self.branch_scan_cut
    }

    /// #754: allow a bounded second pass for wide branching consistency
    /// graphs. The original limit still applies within each Horn drain.
    /// No scan can authorize a block that the ordinary pass would reject.
    #[must_use]
    pub fn with_branch_scan_retry(mut self) -> Self {
        self.branch_scan_retry = true;
        self
    }

    fn sibling_budget_exhausted(&mut self) -> bool {
        let Some(left) = &mut self.sibling_steps else {
            return false;
        };
        if *left == 0 {
            return true;
        }
        *left -= 1;
        false
    }

    fn parent_scan_limit(&self) -> usize {
        let allowance = self.logical_clause_count().max(128);
        if self.branch_scan_retry && self.deadline.is_some() {
            // At most eight drains' worth across the whole search, including
            // failed branches. Never reset on restore or admit a runaway
            // within a single drain.
            allowance
                .saturating_mul(8)
                .min(self.refused_parent_scans.saturating_add(allowance))
        } else {
            allowance
        }
    }

    /// Saturate under the Horn fragment by a semi-naive event drain:
    /// re-seed the worklist from the current graph, then process each
    /// derivation event by firing only the clauses it newly enables.
    /// Firings emit more events (via [`add_label`]/edge creation),
    /// cascading to fixpoint. Non-Horn clauses are branch points
    /// ([`solve`]). `max_iters` caps total events processed defensively
    /// (anywhere blocking bounds the graph; hitting it yields
    /// `Stalled`). See `docs/hypertableau-seminaive-scoping.md`.
    fn horn_fixpoint(&mut self, max_iters: usize) -> HyperResult {
        self.stats.fixpoint_passes += 1;
        // Non-incremental mode: re-seed from scratch every pass (keeps the
        // worklist out of the cloned branch state — seminaive scoping §4).
        // A failed branch may have left stale events; clearing here discards
        // them and the (restored) graph re-seeds correctly.
        //
        // Incremental mode (`incremental_fixpoint`): do NOT clear or re-seed.
        // The parent's saturated worklist is carried across `save`/`restore`
        // (Task 1.3); this frame drains only the delta its own decision
        // pushed (via `apply_head_atom`/merge/`add_label`/`add_edge`). The
        // very first call is seeded once by `decide_with_deadline` (the root
        // query graph is built by direct field writes that bypass
        // `worklist.push`, so without that seed the first drain would be a
        // no-op — a silent total MISS).
        if !self.incremental_fixpoint {
            self.seed_worklist_from_graph();
        }
        let scan_limit = self.parent_scan_limit();
        let mut steps = 0usize;
        let churn_base = self.churn_base();
        let mut next_check = if self.fixpoint_adaptive_stride {
            self.fixpoint_stride
        } else {
            FIXPOINT_DEADLINE_STRIDE
        };
        // #465 B: a deferred generating clause runs only once the worklist is
        // empty, one at a time, so the events it causes (a new node's labels,
        // a nominal merge) are drained before the next one generates.
        loop {
            let (ev, deferred) = match self.worklist.pop() {
                Some(ev) => (Some(ev), None),
                None => match self.next_deferred_gen() {
                    Some(g) => (None, Some(g)),
                    None => break,
                },
            };
            steps += 1;
            // #808: generating a witness can grow the parent's label after
            // the scan. The next frontier then sees only older, richer
            // parents. Bound failed scans across reseeds and branches
            // of this decision, never accept a weaker block. This is a work
            // limit, not a proof of divergence or a logical verdict.
            // Finite inputs can need many scans (ORE 15108) or many
            // clauses before the graph grows (SIO). Allow one failed scan
            // per logical clause, with a floor for small recursive pools.
            if self.equal_parent_labels
                && self.refused_parent_scans >= scan_limit
                && self.nodes.len() > self.logical_clause_count()
            {
                // #880: a weaker retry may block the child that delivered
                // a maximum. Check for an already proved clash before
                // abandoning this graph, even if an earlier violation is
                // mergeable. Keep every decision on this unfinished branch.
                if self.find_at_most_violation::<true>().is_some() {
                    self.clash_deps = DepSet::ALL;
                    return HyperResult::Unsat;
                }
                self.branch_scan_cut |= self.stats.branches_taken > 0;
                // Count failed scans, not candidates: one wide bucket or an
                // incidental earlier refusal must not shorten other searches.
                self.parent_scan_stalled |=
                    self.parent_driven_scans > self.refused_parent_scans / 2;
                return HyperResult::Stalled;
            }
            // #836: the limit above also waits for the graph to outgrow the
            // clause set, so a few hundred unrelated axioms switch it off.
            // Path and parent refusals have limits of their own.
            if self.path_refusals() >= PATH_REFUSAL_LIMIT
                || self.parent_refusals() >= PARENT_REFUSAL_LIMIT
            {
                return HyperResult::Stalled;
            }
            if self.sibling_budget_exhausted() {
                return HyperResult::Stalled;
            }
            if steps > max_iters && !self.deadline_bounds_fixpoint() {
                return HyperResult::Stalled;
            }
            if let Some(b) = self.step_budget {
                self.steps_used += 1;
                if self.steps_used > b || past(self.step_hard_deadline) {
                    return HyperResult::Stalled;
                }
            }
            if self.stats.match_attempts > self.most_matches {
                return HyperResult::Stalled;
            }
            if steps.is_multiple_of(MERGE_CHURN_STRIDE) && self.merge_churn(churn_base) {
                self.stats.merge_churn_stops += 1;
                if std::env::var_os("RUSTDL_TRACE").is_some() {
                    eprintln!(
                        "wedge: merge-churn guard stopped a fixpoint ({} nodes built, {} merged)",
                        self.nodes.len() - churn_base.0,
                        self.merges_done - churn_base.1
                    );
                }
                return HyperResult::Stalled;
            }
            // WALL-CLOCK bound (2026-08-08, `RUSTDL_FIXPOINT_DEADLINE`). This loop
            // was bounded ONLY by the `max_iters` STEP count above, so a fixpoint
            // whose events are individually expensive ran unbounded in time:
            // measured on `ore_ont_6134`, 19,906 pairs cost 100-999 ms against a
            // 50 ms per-pair budget, and a stride sweep of the
            // `enumerate_matches` probe (4096/256/64) left that bucket flat —
            // excluding the match cross-product as the cause.
            //
            // SOUNDNESS: this reuses the `Stalled` exit two lines above, which
            // every caller already handles because `max_iters` reaches it. No new
            // verdict and no new soundness surface — a clock-truncated fixpoint is
            // indistinguishable, to callers, from a step-truncated one. `Stalled`
            // is never `Sat`, so a truncated proof can only MISS.
            // One integer compare per event; the probe runs only every
            // `next_check` steps (see `fixpoint_deadline_passed` for the stride).
            if steps >= next_check {
                if self.fixpoint_deadline_passed() {
                    self.stats.deadline_cut = true;
                    return HyperResult::Stalled;
                }
                next_check = steps
                    + if self.fixpoint_adaptive_stride {
                        self.fixpoint_stride
                    } else {
                        FIXPOINT_DEADLINE_STRIDE
                    };
            }
            let outcome = match (ev, deferred) {
                (Some(ev), _) => self.process_event(ev),
                (None, Some((ci, node))) => self.fire_deferred_gen(ci, node),
                (None, None) => unreachable!("the loop breaks when both are empty"),
            };
            if matches!(outcome, FireOutcome::Clash) {
                return HyperResult::Unsat;
            }
        }
        // THE load-bearing line: a truncated match enumeration must never
        // surface as `Sat`. A clash found BEFORE truncation is still returned as
        // `Unsat` above and stays sound.
        if self.match_deadline_hit.get() {
            return HyperResult::Stalled;
        }
        // #137 completeness net for the INCREMENTAL drain. Incremental mode
        // drains only the delta its own decision pushed, which is correct only
        // if every rule has a trigger for every way its premises can arrive. A
        // single missing trigger is then a SILENT incompleteness: the
        // non-incremental path re-seeds from the graph every pass and so
        // recovers it, while incremental mode simply never fires the rule and
        // reports `Sat`. With `trust_sat` on (the default) that spurious `Sat`
        // is believed and the subsumption is lost with no signal — measured on
        // `ontologies/real/pizza.ofn`, where `SpicySalamiPizza ⊑ SpicyPizza`
        // (confirmed by HermiT and Konclude) was dropped on the DEFAULT config.
        //
        // So before concluding `Sat`, re-seed once from the saturated graph and
        // re-drain. Quiescence-triggered, not per-pass: the fast path still pays
        // no re-seed while it is making progress, and the guard makes the
        // recursion exactly one level deep. Any work this recovers was a missing
        // trigger, and recovering it can only ADD entailed facts, so the net is
        // sound by construction and can only turn a wrong `Sat` into `Unsat`.
        //
        // This is a safety net, not a licence to skip triggers: a rule reached
        // only through it costs a full re-seed. Two genuine holes are fixed
        // directly in this change (the qualified-`≤1` label trigger and the
        // merge-inherited `≤1`), and any further one the net catches should be
        // fixed at its trigger and pinned by
        // `owl-dl-cli/tests/incremental_fixpoint_identity.rs`.
        //
        // Inside the branching search (`solve_inner`) the net is deferred to the
        // frame's `Sat` point when `reseed_at_leaf` is on; see there.
        if self.reseed_net_due() && !self.reseed_deferred {
            let (r, changed) = self.run_reseed_net(max_iters);
            if matches!(r, HyperResult::Unsat) && !changed {
                self.note_reseed_clash_only();
            }
            if !matches!(r, HyperResult::Sat) {
                return r;
            }
            if changed {
                self.note_reseed_recovered();
            }
        }
        HyperResult::Sat
    }

    /// Whether the #137 net applies at this point: incremental drain, net
    /// enabled, and not already inside a net re-drain.
    fn reseed_net_due(&self) -> bool {
        self.incremental_fixpoint && self.reseed_verify && !self.reseed_verify_active
    }

    /// #754: a change to a parent can release generators throughout the
    /// frontier. On 4903 a successful re-seed then finds more witnesses
    /// after almost every branch. That is work to keep, but poor evidence
    /// that another full graph replay one frame later will prune anything.
    /// After a guarded refusal, accelerate only for an actual clash.
    /// A changed graph still requires a leaf check. Preserve `reseed_net_hit`.
    fn reseed_needs_retry(&self, result: HyperResult) -> bool {
        let guarded = self.equal_parent_labels
            && (self.refused_parent_scans > 0 || self.saw_backwards_obligation);
        self.reseed_net_hit && (!guarded || matches!(result, HyperResult::Unsat))
    }

    /// One pass of the #137 net: re-seed from the graph and re-drain. Returns
    /// the drain's verdict and whether the graph changed.
    fn run_reseed_net(&mut self, max_iters: usize) -> (HyperResult, bool) {
        let before = self.graph_fingerprint();
        self.reseed_verify_active = true;
        // #683 route 1: a pass that pruned is not a fixpoint. The prune can take the only
        // witness of an `∃` whose clause nothing re-fires (the label was already on the
        // survivor), so the net repeats while a pass pruned, at most
        // `PRUNE_NET_ROUNDS` more times, then `Stalled` (sound). The repeat runs here,
        // inside the leaf frame, so an `Unsat` closes only this branch.
        const PRUNE_NET_ROUNDS: usize = 8;
        let mut seen = self.stats.pruned_subtrees;
        let mut rounds = 0usize;
        let mut r = self.reseed_pass(max_iters);
        while matches!(r, HyperResult::Sat) && self.stats.pruned_subtrees != seen {
            seen = self.stats.pruned_subtrees;
            rounds += 1;
            self.stats.prune_net_rounds += 1;
            if rounds > PRUNE_NET_ROUNDS {
                self.stats.prune_net_caps += 1;
                r = HyperResult::Stalled;
                break;
            }
            r = self.reseed_pass(max_iters);
        }
        self.reseed_verify_active = false;
        let changed = self.graph_fingerprint() != before;
        self.reseed_net_ran = true;
        self.reseed_net_hit = changed || matches!(r, HyperResult::Unsat);
        (r, changed)
    }

    /// One pass of the #137 net: re-seed from the graph, drain, and re-fire the
    /// blocked skips (#376) until nothing changes.
    fn reseed_pass(&mut self, max_iters: usize) -> HyperResult {
        self.seed_worklist_from_graph();
        let mut r = self.horn_fixpoint(max_iters);
        // #376: one pass re-fires each blocked skip once, but a pass can itself
        // unblock another (a blocker that became an individual's witness is
        // refused), so re-fire the recorded skips until nothing changes.
        // #564: only a `Sat` pass re-fires. A `Stalled` one (the merge-churn guard,
        // the step cap or the deadline) ends the loop: each `horn_fixpoint` takes a
        // fresh churn baseline, so re-draining a churn would restart it every pass.
        // #620: for the same reason a churn spread over many short passes never
        // trips that guard, so the loop keeps its own baseline and pass count.
        let refire_base = self.churn_base();
        let mut passes = 0usize;
        while (self.nn_guard || self.refire_all)
            && matches!(r, HyperResult::Sat)
            && !self.blocked_gen.is_empty()
        {
            passes += 1;
            if self.refire_bound_hit(refire_base, passes) {
                r = HyperResult::Stalled;
                break;
            }
            let mark = self.graph_fingerprint();
            let mut kept = Vec::new();
            let mut woke = 0usize;
            for n in std::mem::take(&mut self.blocked_gen) {
                if let Some(b) = self.blocked_gen_mark.get_mut(n.index()) {
                    *b = false;
                }
                if n.index() >= self.nodes.len() || self.resolve(n) != n {
                    continue;
                }
                if self.refire_all {
                    // #754 (cheaper re-fire): a node still blocked (or pruned) would only
                    // skip its generation again, so wake it only once it has unblocked.
                    // It stays recorded: a later pass, or a later net, re-checks it.
                    if self.is_blocked(n) {
                        self.stats.refire_skipped += 1;
                        kept.push(n);
                        continue;
                    }
                    self.stats.refire_done += 1;
                    woke += 1;
                    // #754 review F1: every event incident to `n`, as
                    // `seed_worklist_from_graph` pushes them: its creation (empty-body
                    // clauses), its labels, its edges both ways (role-triggered clauses,
                    // and those anchored at a neighbour with the head on `n`). A clause
                    // rooted further away (a sibling, the head two hops off) is not woken.
                    self.push_node_events(n);
                } else {
                    for c in self.nodes[n.index()].labels.clone() {
                        self.worklist.push(Event::Label(n, c));
                    }
                }
            }
            for n in kept {
                self.note_blocked_gen(n);
            }
            if self.refire_all && woke == 0 {
                // Nothing woke (every recorded node is still blocked): nothing was
                // queued, so the graph cannot change.
                break;
            }
            r = self.horn_fixpoint(max_iters);
            if self.graph_fingerprint() == mark
                || self.deadline.is_some_and(|dl| Instant::now() >= dl)
            {
                break;
            }
        }
        r
    }

    /// #754: queue every event incident to `n`: its creation, its labels, and its edges in
    /// both directions.
    fn push_node_events(&mut self, n: HNode) {
        let i = n.index();
        if !self.indexes.empty_body.is_empty() || !self.extra_indexes.empty_body.is_empty() {
            self.worklist.push(Event::NodeNew(n));
        }
        for c in self.nodes[i].labels.clone() {
            self.worklist.push(Event::Label(n, c));
        }
        for (r, m) in self.nodes[i].edges.clone() {
            self.worklist.push(Event::Edge(n, r, m));
        }
        for (r, s) in self.nodes[i].preds.clone() {
            let s = self.resolve(s);
            self.worklist.push(Event::Edge(s, r, n));
        }
    }

    // #877: only recheck parent deliveries after all choices have closed.
    // A wakeup queues real work, so run the ordinary search again before
    // accepting Sat. Never restart a branch or replenish its budgets.
    fn recheck_parent_skips(&mut self) -> Result<bool, ()> {
        let mut woke = false;
        for n in std::mem::take(&mut self.blocked_gen) {
            self.blocked_gen_mark[n.index()] = false;
            if n.index() >= self.nodes.len() || self.resolve(n) != n {
                continue;
            }
            if self.refire_checks >= refire_check_limit() {
                self.refire_cut = true;
                self.stats.refire_cap_stops += 1;
                return Err(());
            }
            self.refire_checks += 1;
            let charged = (self.refused_parent_scans, self.parent_driven_scans);
            let still = self.is_blocked(n);
            (self.refused_parent_scans, self.parent_driven_scans) = charged;
            if still {
                self.stats.refire_skipped += 1;
                self.note_blocked_gen(n);
            } else {
                self.stats.refire_done += 1;
                self.push_node_events(n);
                woke = true;
            }
        }
        Ok(woke)
    }

    /// #896: where this finished branch is not a model, take away the blocks at fault and
    /// queue the work they held back. `false`: it is one, or there is nothing (more) to do.
    /// What follows is the ordinary search, so a clash it finds closes the branch as usual.
    fn repair_blocks(&mut self) -> bool {
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            return false;
        }
        let ix = self.validate_index();
        let faults = self.block_faults(&ix);
        // An open node can still count as blocked for the search, which reads the labels of
        // a parent merged away where the check reads the survivor's.
        let mut fresh = faults.blocked;
        fresh.extend_from_slice(&faults.open);
        fresh.sort_unstable();
        fresh.dedup();
        let last = if self.judges_deep(&ix) {
            Refuse::All
        } else {
            Refuse::Unequal
        };
        fresh.retain(|&n| self.refused(n) != last);
        self.repair_work += 1 + fresh.len();
        if self.repair_work > MOST_REPAIR_WORK {
            return false;
        }
        let only = self.equal_only.get_or_insert_default();
        only.resize(only.len().max(self.nodes.len()), Refuse::None);
        for n in &fresh {
            let refuse = &mut only[n.index()];
            *refuse = match refuse {
                Refuse::None => Refuse::Unequal,
                _ => Refuse::All,
            };
        }
        let mut woke = false;
        for n in fresh {
            let mut blocked = self.is_blocked(n);
            // By an equal pair, which a deep body can tell apart.
            if blocked && last == Refuse::All && self.refused(n) != last {
                self.equal_only.get_or_insert_default()[n.index()] = last;
                blocked = self.is_blocked(n);
            }
            if !blocked {
                self.push_node_events(n);
                woke = true;
            }
        }
        // Their generation was skipped while they were blocked. If the last round changed
        // nothing, waking them again will not either.
        let now = Some(self.graph_fingerprint());
        if !faults.open.is_empty() && std::mem::replace(&mut self.repaired_at, now) != now {
            for n in faults.open {
                self.push_node_events(n);
            }
            woke = true;
        }
        woke
    }

    fn refused(&self, n: HNode) -> Refuse {
        let only = self.equal_only.as_ref().and_then(|o| o.get(n.index()));
        only.copied().unwrap_or_default()
    }

    /// #896: whether the repair lets `m` block `n`.
    fn may_block_unequally(&self, n: HNode, m: HNode) -> bool {
        match self.refused(n) {
            Refuse::None => true,
            Refuse::Unequal => self.blocks_equally(n, m),
            Refuse::All => false,
        }
    }

    fn may_deliver_to_parent(&self, n: HNode) -> bool {
        self.equal_parent_labels
            && self.parent_refused.is_some()
            && self.nodes[n.index()].parent_role.is_some_and(|edge| {
                let base = &self.indexes.parent_obligations;
                let extra = &self.extra_indexes.parent_obligations;
                base.delivery_edges.contains(&edge) || extra.delivery_edges.contains(&edge)
            })
    }

    /// #376: record that `n`'s generation was skipped because it was blocked.
    fn note_blocked_gen(&mut self, n: HNode) {
        // #876: a replacement blocker can itself expand later in the
        // same drain. Keep its dependents for the existing re-fire loop
        // only on edges that can deliver a class or maximum to the parent.
        if !(self.nn_guard || self.refire_all || self.may_deliver_to_parent(n)) {
            return;
        }
        let i = n.index();
        if self.blocked_gen_mark.len() <= i {
            self.blocked_gen_mark.resize(i + 1, false);
        }
        if !self.blocked_gen_mark[i] {
            self.blocked_gen_mark[i] = true;
            self.blocked_gen.push(n);
        }
    }

    /// Count, do NOT assert. A nonzero count means a trigger is still missing
    /// somewhere — which is true today, so an assert here would fire on `pizza`.
    /// The count is the tracking signal for finding the remaining hole; the
    /// verdict is already correct either way.
    fn note_reseed_recovered(&mut self) {
        self.stats.reseed_recovered += 1;
        if std::env::var_os("RUSTDL_RESEED_PROBE").is_some() {
            eprintln!(
                "RESEED_PROBE: incremental drain left work undone \
                 (recovered by the #137 net); a rule premise arrived \
                 without a trigger"
            );
        }
    }

    /// #509: count a net re-seed that found a clash the incremental drain
    /// missed while changing nothing in the graph (see
    /// [`SearchStats::reseed_clash_only`]). Like `note_reseed_recovered`, a
    /// nonzero count points at a clash that arrived without its trigger's
    /// verdict being honoured; the answer is already correct.
    fn note_reseed_clash_only(&mut self) {
        self.stats.reseed_clash_only += 1;
        if std::env::var_os("RUSTDL_RESEED_PROBE").is_some() {
            eprintln!(
                "RESEED_PROBE: the #137 net found a clash with no graph change \
                 (a clash the incremental drain did not honour)"
            );
        }
    }

    /// Clear the worklist and re-seed it from the full current graph
    /// (every canonical node's `NodeNew`/`Label`/`Edge` events). Shared by
    /// the non-incremental `horn_fixpoint` re-seed (every pass) and the
    /// one-time root seed in `decide_with_deadline` under
    /// `incremental_fixpoint`.
    /// Cheap O(nodes) structural fingerprint — total labels, total out-edges,
    /// node count, merged-node count. Used by the #137 completeness net to tell
    /// whether a re-seed recovered work the delta drain missed.
    fn graph_fingerprint(&self) -> (usize, usize, usize, usize, usize, usize) {
        let mut l = 0usize;
        let mut e = 0usize;
        let mut m = 0usize;
        let mut am = 0usize;
        for (i, n) in self.nodes.iter().enumerate() {
            l += n.labels.len();
            e += n.edges.len();
            am += n.at_most.len();
            if self.representative[i].get() != HNode(u32::try_from(i).expect("fits")) {
                m += 1;
            }
        }
        // `at_most` and `neq` change no label, edge, node or merge: a re-seed
        // that recovers only a `≤n` head would otherwise read as no change.
        (l, e, self.nodes.len(), m, am, self.neq.len())
    }

    /// The `horn_fixpoint` deadline probe: `true` once the deadline has passed.
    /// Reads the clock only when `RUSTDL_FIXPOINT_DEADLINE` is on and a deadline
    /// is set, so an unbudgeted engine never pays for it.
    ///
    /// Under `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE` it also retunes the stride from the
    /// wall time since the previous read: halve it past `FIXPOINT_CHECK_TARGET`,
    /// double it below an eighth of that, within `1..=FIXPOINT_DEADLINE_STRIDE`.
    /// Cheap events therefore climb to the old 256-event stride after nine
    /// reads (eight doublings; the first read has nothing to compare with),
    /// and expensive ones are checked about every millisecond. With no deadline,
    /// or `RUSTDL_FIXPOINT_DEADLINE=0`, the stride goes straight to 256. The stride
    /// changes only WHEN the deadline is noticed, never what a step derives.
    fn fixpoint_deadline_passed(&mut self) -> bool {
        let dl = match self.deadline {
            Some(dl) if self.fixpoint_deadline => dl,
            _ => {
                // No clock to read: probe as rarely as the fixed stride does.
                self.fixpoint_stride = FIXPOINT_DEADLINE_STRIDE;
                return false;
            }
        };
        let now = Instant::now();
        if now >= dl {
            return true;
        }
        if self.fixpoint_adaptive_stride {
            if let Some(prev) = self.fixpoint_last_check {
                let dt = now.duration_since(prev);
                if dt > FIXPOINT_CHECK_TARGET {
                    self.fixpoint_stride = (self.fixpoint_stride / 2).max(1);
                } else if dt < FIXPOINT_CHECK_TARGET / 8 {
                    self.fixpoint_stride = (self.fixpoint_stride * 2).min(FIXPOINT_DEADLINE_STRIDE);
                }
            }
            self.fixpoint_last_check = Some(now);
        }
        false
    }

    fn seed_worklist_from_graph(&mut self) {
        self.worklist.clear();
        // A re-seed re-fires every clause from the graph, the deferred
        // generating ones included.
        self.pending_gen.clear();
        // #667 D': inside `probe_root`, re-seed only what the probe can have changed.
        let scope = self.probe_net_scope();
        for idx in 0..self.nodes.len() {
            let n = HNode(u32::try_from(idx).expect("fits u32"));
            // Skip merged-away (non-canonical) nodes — their facts live
            // on the representative.
            if self.resolve(n) != n {
                continue;
            }
            if scope.as_ref().is_some_and(|sc| !sc[idx]) {
                continue;
            }
            if !self.indexes.empty_body.is_empty() || !self.extra_indexes.empty_body.is_empty() {
                self.worklist.push(Event::NodeNew(n));
            }
            for c in self.nodes[idx].labels.clone() {
                // Phase 1b.5 lazy expansion guard: skip Event::Label
                // seeding for snapshot-origin nodes whose label `c`
                // was pre-captured AND not a new-clause trigger. The
                // label's effects under the capture-time clause set
                // are already realized in the snapshot; skipping the
                // event saves the redundant rule firings (~89% CPU
                // reduction projected on GALEN per
                // docs/phase1b5-recon.md).
                if let Some(ref lazy) = self.lazy_replay_state {
                    let was_pre_captured = lazy
                        .pre_capture_labels
                        .get(idx)
                        .is_some_and(|pre| pre.binary_search(&c).is_ok());
                    let is_new_trigger = lazy.new_trigger_atoms.contains(&c.index());
                    if was_pre_captured && !is_new_trigger {
                        continue;
                    }
                }
                self.worklist.push(Event::Label(n, c));
            }
            for (r, m) in self.nodes[idx].edges.clone() {
                self.worklist.push(Event::Edge(n, r, m));
            }
        }
    }

    /// Fire the clauses an event newly enables. Reuses [`fire_clause`]
    /// (which re-verifies the full body), so over-firing on a not-yet-
    /// complete clause is a cheap no-op.
    fn process_event(&mut self, ev: Event) -> FireOutcome {
        match ev {
            Event::Label(n, c) => {
                // Fix#2 Layer B: adding an EXCLUDED class here is a clash (an
                // earlier sibling ⊔ disjunct on `c` was refuted, so `¬c` holds
                // in this subtree). Checked before any other rule so an excluded
                // nominal clashes immediately. Dep-set = the just-added label's
                // deps ∪ the exclusion's justifying deps (`child_depsⱼ`) — a
                // SUPERSET, so backjumping accounts for every decision the
                // exclusion rests on. `deps_of(c)` is valid here: `add_label`
                // inserts the label+deps before pushing `Event::Label`.
                if self.semantic_branching {
                    let rn = if self.inverse_func_merge {
                        self.resolve(n)
                    } else {
                        n
                    };
                    if let Some(xd) = self.nodes[rn.index()].is_excluded(c) {
                        self.clash_deps = self.nodes[rn.index()].deps_of(c).union(xd);
                        return FireOutcome::Clash;
                    }
                }
                // `HF4a` NN-rule: a singleton nominal on `n` merges any
                // other node carrying it (clashing if they are `≠`).
                if matches!(self.apply_nn_rule(n, c), FireOutcome::Clash) {
                    return FireOutcome::Clash;
                }
                // #137 label trigger for QUALIFIED `≤1`. `n` gaining `c` grows the
                // `≤1 r.c`-relevant successor set of every NEIGHBOUR of `n`, in
                // both directions, mirroring the `Event::Edge` trigger's src/tgt
                // symmetry: `distinct_role_succ` counts an out-edge `p —r→ n` at
                // `p`, and (under `inverse_func_merge`) counts the pred `n —r→ m`
                // at `m` via `r.flip()`.
                if self.inverse_func_merge {
                    let nbrs: SmallVec<[(HNode, Role); 8]> = self.nodes[n.index()]
                        .preds
                        .iter()
                        .map(|&(r, p)| (p, r))
                        .chain(
                            self.nodes[n.index()]
                                .edges
                                .iter()
                                .map(|&(r, m)| (m, r.flip())),
                        )
                        .collect();
                    for (holder, via) in nbrs {
                        for (cr, q) in self.at_most_ones_qualified(holder, via, c) {
                            if matches!(self.enforce_at_most_one(holder, cr, q), FireOutcome::Clash)
                            {
                                return FireOutcome::Clash;
                            }
                        }
                    }
                }
                let key = c.index() as usize;
                // Clauses with `c` as an `X`-class fire at `n`.
                let n_x = self.indexes.x_trigger.get(key).map_or(0, Vec::len);
                // The clause id the value disjointness of `c` fires before, until it has.
                let mut values_at = self
                    .values_for(c.index())
                    .and(self.value_disjoint.as_ref().map(|&(_, at)| at));
                for i in 0..n_x {
                    let ci = self.indexes.x_trigger[key][i];
                    if values_at.take_if(|at| ci >= *at).is_some()
                        && matches!(self.fire_value_disjoint(n, c), FireOutcome::Clash)
                    {
                        return FireOutcome::Clash;
                    }
                    if matches!(self.fire_clause(ci, n), FireOutcome::Clash) {
                        return FireOutcome::Clash;
                    }
                }
                if values_at.is_some()
                    && matches!(self.fire_value_disjoint(n, c), FireOutcome::Clash)
                {
                    return FireOutcome::Clash;
                }
                // Per-pair extras (amortized classify decide) with `c` as an
                // `X`-class. Delta clause ids are all ≥ base_len and ascending,
                // so base-then-delta preserves the ascending firing order a
                // full rebuild over base ++ extras would give.
                if let Some(dp) = ClauseIndexDelta::trigger_pos(&self.extra_indexes.x_trigger, key)
                {
                    let d_x = self.extra_indexes.x_trigger[dp].1.len();
                    for i in 0..d_x {
                        let ci = self.extra_indexes.x_trigger[dp].1[i];
                        if matches!(self.fire_clause(ci, n), FireOutcome::Clash) {
                            return FireOutcome::Clash;
                        }
                    }
                }
                // Clauses that read `c` at a neighbour fire at every root that can
                // reach `n` through the body (back-propagation, #902).
                for (ci, root) in self.label_readers(n, c) {
                    if matches!(self.fire_clause(ci, root), FireOutcome::Clash) {
                        return FireOutcome::Clash;
                    }
                }
            }
            Event::Edge(src, role, tgt) => {
                // A merge may have folded an endpoint since the edge was stored, and
                // a clause rooted there must match on the survivor's labels (#902).
                let (src, tgt) = (self.read_node(src), self.read_node(tgt));
                // Clauses with a body atom on this role fire at `src`;
                // these re-check the (now-present) successor's labels,
                // covering the edge-added-after-label case.
                let key = role_id_index(role);
                let n_r = self.indexes.role_trigger.get(key).map_or(0, Vec::len);
                for i in 0..n_r {
                    let ci = self.indexes.role_trigger[key][i];
                    if matches!(
                        self.fire_edge_clause(ci, src, src, role, tgt),
                        FireOutcome::Clash
                    ) {
                        return FireOutcome::Clash;
                    }
                }
                // Per-pair extras on this role (empty for the classify-decide
                // extras, which are all class-body — kept for generality).
                if let Some(dp) =
                    ClauseIndexDelta::trigger_pos(&self.extra_indexes.role_trigger, key)
                {
                    let d_r = self.extra_indexes.role_trigger[dp].1.len();
                    for i in 0..d_r {
                        let ci = self.extra_indexes.role_trigger[dp].1[i];
                        if matches!(
                            self.fire_edge_clause(ci, src, src, role, tgt),
                            FireOutcome::Clash
                        ) {
                            return FireOutcome::Clash;
                        }
                    }
                }
                // HF3 back-trigger: this edge may be a NON-FIRST leg of a multi-role
                // body (e.g. `R₁(x,src) ∧ R₂(src,tgt) → …`), in either direction. Such
                // a clause fires at the chain roots `x`.
                for (ci, root) in self.leg_readers(src, role, tgt) {
                    if matches!(
                        self.fire_edge_clause(ci, root, src, role, tgt),
                        FireOutcome::Clash
                    ) {
                        return FireOutcome::Clash;
                    }
                }
                // Inverse first-leg trigger: this edge `src—role→tgt` gives
                // `tgt` an `Inverse(role)`-successor (`src`). A clause
                // `Atom::Role(Inverse(role), X, y) → …` rooted at `tgt` can now
                // fire; `Event::Edge` otherwise only fires at `src`.
                let n_inv = self
                    .indexes
                    .inverse_first_trigger
                    .get(key)
                    .map_or(0, Vec::len);
                for i in 0..n_inv {
                    let ci = self.indexes.inverse_first_trigger[key][i];
                    if matches!(
                        self.fire_edge_clause(ci, tgt, src, role, tgt),
                        FireOutcome::Clash
                    ) {
                        return FireOutcome::Clash;
                    }
                }
                // Per-pair extras: inverse/symmetric first-legs (empty for the
                // classify-decide extras — class-body only).
                if let Some(dp) =
                    ClauseIndexDelta::trigger_pos(&self.extra_indexes.inverse_first_trigger, key)
                {
                    let d_inv = self.extra_indexes.inverse_first_trigger[dp].1.len();
                    for i in 0..d_inv {
                        let ci = self.extra_indexes.inverse_first_trigger[dp].1[i];
                        if matches!(
                            self.fire_edge_clause(ci, tgt, src, role, tgt),
                            FireOutcome::Clash
                        ) {
                            return FireOutcome::Clash;
                        }
                    }
                }
                // #135: an INVERSE-polarity edge gives its TARGET a positive
                // `role_id`-successor, so positive first-leg clauses must wake
                // there too. Gated on the edge's polarity: a forward edge gives
                // the target only an inverse successor, which the table above
                // already covers, and gating keeps this free when no
                // inverse-polarity edge is ever created.
                if role.is_inverse()
                    || self
                        .sub_roles
                        .as_ref()
                        .is_some_and(owl_dl_core::RoleHierarchy::has_polarity_crossing)
                {
                    let n_pos = self
                        .indexes
                        .pos_first_target_trigger
                        .get(key)
                        .map_or(0, Vec::len);
                    for i in 0..n_pos {
                        let ci = self.indexes.pos_first_target_trigger[key][i];
                        if matches!(
                            self.fire_edge_clause(ci, tgt, src, role, tgt),
                            FireOutcome::Clash
                        ) {
                            return FireOutcome::Clash;
                        }
                    }
                    if let Some(dp) = ClauseIndexDelta::trigger_pos(
                        &self.extra_indexes.pos_first_target_trigger,
                        key,
                    ) {
                        let d_pos = self.extra_indexes.pos_first_target_trigger[dp].1.len();
                        for i in 0..d_pos {
                            let ci = self.extra_indexes.pos_first_target_trigger[dp].1[i];
                            if matches!(
                                self.fire_edge_clause(ci, tgt, src, role, tgt),
                                FireOutcome::Clash
                            ) {
                                return FireOutcome::Clash;
                            }
                        }
                    }
                }
                // Incremental ≤1/functional merge (behind the flag). This edge
                // changes `src`'s `role`-successor set AND `tgt`'s
                // `role.flip()`-successor set (inverse), so re-check a `≤1` on
                // BOTH endpoints — the funcmerge inverse case is exactly why the
                // `tgt` check is needed. `merge_with_cause` re-queues events, so
                // the cascade runs to fixpoint in this same `horn_fixpoint`.
                if self.inverse_func_merge {
                    for (cr, q) in self.at_most_ones(src, role) {
                        if matches!(self.enforce_at_most_one(src, cr, q), FireOutcome::Clash) {
                            return FireOutcome::Clash;
                        }
                    }
                    for (cr, q) in self.at_most_ones(tgt, role.flip()) {
                        if matches!(self.enforce_at_most_one(tgt, cr, q), FireOutcome::Clash) {
                            return FireOutcome::Clash;
                        }
                    }
                }
            }
            Event::NodeNew(n) => {
                for i in 0..self.indexes.empty_body.len() {
                    let ci = self.indexes.empty_body[i];
                    if matches!(self.fire_clause(ci, n), FireOutcome::Clash) {
                        return FireOutcome::Clash;
                    }
                }
                // Per-pair extras with an empty (`⊤`) body (none for the
                // classify-decide extras — kept for generality).
                for i in 0..self.extra_indexes.empty_body.len() {
                    let ci = self.extra_indexes.empty_body[i];
                    if matches!(self.fire_clause(ci, n), FireOutcome::Clash) {
                        return FireOutcome::Clash;
                    }
                }
            }
        }
        FireOutcome::NoChange
    }

    /// The `(clause, root)` pairs that can read class `c` at `n`: the stored
    /// predecessors first, then the targets of `n`'s own edges read backwards, then
    /// the roots two or more edges away.
    fn label_readers(&self, n: HNode, c: ClassId) -> FireList {
        let (ix, dx) = (&self.indexes, &self.extra_indexes);
        let readers = triggered(&ix.succ_trigger, &dx.succ_trigger, c.index() as usize);
        let mut out = FireList::new();
        // One pass over the entries tells which of the walks below can find anything.
        let (mut near, mut turns, mut deep) = (false, false, false);
        for r in readers.clone() {
            near |= !r.deep;
            turns |= !r.deep && r.turns;
            deep |= r.deep;
        }
        let hier = self.sub_roles.as_ref();
        let node = &self.nodes[n.index()];
        if near {
            for &(er, p) in &node.preds {
                let p = self.resolve(p);
                for r in readers.clone() {
                    if !r.deep && role_matches(er, r.role, hier) {
                        out.push((r.ci as usize, p));
                    }
                }
            }
            let cross = hier.is_some_and(RoleHierarchy::has_polarity_crossing);
            for &(er, t) in &node.edges {
                // A named role reads a named edge backwards only across polarities.
                let any = cross || er.is_inverse();
                if !any && !turns {
                    continue;
                }
                for r in readers.clone() {
                    if !r.deep && (any || r.turns) && role_matches(er.flip(), r.role, hier) {
                        push_new(&mut out, (r.ci as usize, self.resolve(t)));
                    }
                }
            }
        }
        if deep {
            for r in readers.filter(|r| r.deep) {
                let reached = |(er, _): &(Role, HNode)| role_matches(*er, r.role, hier);
                let back = |(er, _): &(Role, HNode)| role_matches(er.flip(), r.role, hier);
                if node.preds.iter().any(reached) || node.edges.iter().any(back) {
                    self.push_roots(r.ci as usize, r.var, n, &mut out);
                }
            }
        }
        out
    }

    /// The `(clause, root)` pairs for which the edge `src —role→ tgt`, read either way,
    /// can be a body atom that does not start at `X`.
    fn leg_readers(&self, src: HNode, role: Role, tgt: HNode) -> FireList {
        let (ix, dx) = (&self.indexes, &self.extra_indexes);
        let hier = self.sub_roles.as_ref();
        let has = |n: HNode, c: Option<ClassId>| c.is_none_or(|c| self.nodes[n.index()].has(c));
        let mut out = FireList::new();
        let key = role_id_index(role);
        for r in triggered(&ix.role_back_trigger, &dx.role_back_trigger, key) {
            for (edge, from, to) in [(role, src, tgt), (role.flip(), tgt, src)] {
                if role_matches(edge, r.role, hier)
                    && has(from, r.at_source)
                    && has(to, r.at_target)
                {
                    self.push_roots(r.ci as usize, r.var, from, &mut out);
                }
            }
        }
        out
    }

    /// `n`'s representative where matching reads through merges, else `n`.
    fn read_node(&self, n: HNode) -> HNode {
        if self.inverse_func_merge {
            self.resolve(n)
        } else {
            n
        }
    }

    /// Append the nodes `X` can be when variable `v` of clause `ci` is `n`: walk the
    /// body tree from `v` back to `X`, reading each stored edge both ways. A node
    /// without the classes its variable needs is dropped.
    fn push_roots(&self, ci: usize, mut v: Var, n: HNode, out: &mut FireList) {
        let Some(plan) = self.match_plan(ci) else {
            return;
        };
        let hier = self.sub_roles.as_ref();
        let mut at: SmallVec<[HNode; 4]> = smallvec![n];
        while v != X {
            let Some((role, u, _)) = plan.binding_atom(v) else {
                return;
            };
            let carries = |m: HNode| {
                let node = &self.nodes[m.index()];
                if u == X {
                    plan.x_classes.iter().all(|&c| node.has(c))
                } else {
                    let mut classes = plan.other_classes.iter();
                    classes.all(|&(c, w)| w != u || node.has(c))
                }
            };
            let mut next: SmallVec<[HNode; 4]> = SmallVec::new();
            for m in at {
                let node = &self.nodes[m.index()];
                let into = node.preds.iter().map(|&(er, p)| (er, p));
                let back = node.edges.iter().map(|&(er, t)| (er.flip(), t));
                for (er, m) in into.chain(back) {
                    if role_matches(er, role, hier) {
                        // A root is always the survivor of a merge.
                        let m = if u == X {
                            self.resolve(m)
                        } else {
                            self.read_node(m)
                        };
                        if carries(m) {
                            next.push(m);
                        }
                    }
                }
            }
            next.sort_unstable();
            next.dedup();
            at = next;
            v = u;
        }
        for root in at {
            push_new(out, (ci, root));
        }
    }

    /// #675: switch the nominal-parent guard (and its merge rule) for this engine. D′'s
    /// base runs without it: its `Sat` certifies nothing, and the merge rule changes
    /// which individual stays live, which its open-disjunction gate reads.
    pub fn set_nominal_parent_guard(&mut self, on: bool) {
        self.nominal_parent_guard = on;
    }

    /// Decide satisfiability of the root concept over the **full**
    /// (Horn + disjunctive) clause set by backtracking search.
    ///
    /// Each step saturates under Horn propagation, then if an *open*
    /// disjunctive clause remains (body matched, no head disjunct yet
    /// satisfied) it branches: each disjunct is asserted in turn over
    /// a saved copy of the graph, recursing. Restore happens only on
    /// a failed (`Unsat`/`Stalled`) branch, so a `Sat` branch keeps
    /// its completion intact (and `root_labels` is meaningful after).
    ///
    /// `max_depth` bounds branching recursion. The three-valued
    /// result respects it: `Sat` if any branch is satisfiable;
    /// `Unsat` only if **every** branch is decisively unsatisfiable;
    /// `Stalled` if a branch hit the depth/iteration bound and no
    /// branch decisively succeeded (so we must not claim `Unsat`).
    #[must_use]
    pub fn decide(&mut self, max_depth: usize) -> HyperResult {
        self.decide_with_deadline(max_depth, None)
    }

    /// As [`decide`], but abort with `Stalled` once `deadline` passes
    /// (wall-clock budget per call). Resets [`stats`].
    #[must_use]
    pub fn decide_with_deadline(
        &mut self,
        max_depth: usize,
        deadline: Option<Instant>,
    ) -> HyperResult {
        self.stats = SearchStats::default();
        self.completed = false;
        self.saw_backwards_obligation = false;
        self.reset_guard_refusals();
        self.refused_parent_scans = 0;
        self.refire_checks = 0;
        self.refire_cut = false;
        self.parent_driven_scans = 0;
        self.parent_scan_stalled = false;
        self.sibling_steps = None;
        self.branch_scan_cut = false;
        self.init_depth = max_depth;
        self.deadline = deadline;
        // A truncation flag belongs to the decide that set it.
        self.match_deadline_hit.set(false);
        self.match_clock_cut.set(false);
        self.match_steps.set(0);
        self.partition_steps = 0;
        self.partition_deadline_hit = false;
        self.reseed_interval = RESEED_INITIAL_INTERVAL;
        self.reseed_skip_left = RESEED_INITIAL_INTERVAL;
        self.fixpoint_stride = 1;
        self.fixpoint_last_check = None;
        self.reseed_deferred = false;
        self.leaf_net_fresh = false;
        // #376: skips recorded by an earlier decide on this engine belong to it.
        self.blocked_gen.clear();
        self.blocked_gen_mark.clear();
        // #480: so do parked clauses and the leaf fallback.
        self.parked.clear();
        self.park_disabled = false;
        self.at_most_exhaust_probe = std::env::var_os("RUSTDL_AT_MOST_EXHAUST_PROBE")
            .is_some_and(|v| v != "0" && !v.is_empty());
        // Incremental mode: the root query graph is built by direct field
        // writes (`HyperNode::add`, `edges.push`) in `new`/`new_with_prebuilt`/
        // `new_seeded`/`from_snapshot`, which bypass `worklist.push`. Seed the
        // worklist once here (mirroring the non-incremental re-seed) so the
        // first `horn_fixpoint` drain sees the initial graph; every later
        // `solve` frame drains only its own delta.
        if self.incremental_fixpoint {
            self.seed_worklist_from_graph();
        }
        self.in_search = true;
        let verdict = self.solve(max_depth);
        self.in_search = false;
        if self.at_most_exhaust_probe && self.stats.at_most_exhaust_total > 0 {
            eprintln!(
                "AT_MOST_EXHAUST_PROBE total={} local_bounded={} bounded={} popcount_sum={} \
                 guard_taint={} guard_ownsucc={} guard_neq={} guard_over={} \
                 opt_bounded={} opt_popsum={} opt_level_sum={} max_depth={}",
                self.stats.at_most_exhaust_total,
                self.stats.at_most_exhaust_local_bounded,
                self.stats.at_most_exhaust_bounded,
                self.stats.at_most_exhaust_popcount_sum,
                self.stats.at_most_exhaust_guard_taint,
                self.stats.at_most_exhaust_guard_ownsucc,
                self.stats.at_most_exhaust_guard_neq,
                self.stats.at_most_exhaust_guard_over,
                self.stats.at_most_exhaust_opt_bounded,
                self.stats.at_most_exhaust_opt_popsum,
                self.stats.at_most_exhaust_opt_level_sum,
                self.stats.max_branch_depth,
            );
        }
        // #613 B4 / #550: opt-in blocking telemetry, one line per decide, so the
        // compares per `is_blocked` call can be read against the node count.
        if std::env::var_os("RUSTDL_TRACE_BLOCK_STATS").is_some() {
            eprintln!(
                "block-stats: nodes={} calls={} compares={} fired={} witness_hits={} memo_hits={} indexed={} refire_done={} refire_skipped={}",
                self.nodes.len(),
                self.stats.is_blocked_calls,
                self.stats.block_compares,
                self.stats.blocks_fired,
                self.stats.block_witness_hits,
                self.stats.block_memo_hits,
                self.label_index.is_some(),
                self.stats.refire_done,
                self.stats.refire_skipped,
            );
        }
        verdict
    }

    fn reset_guard_refusals(&mut self) {
        if let Some(hit) = &self.joint_refused {
            hit.set(false);
        }
        for hit in [&self.path_refused, &self.parent_refused]
            .into_iter()
            .flatten()
        {
            hit.set(0);
        }
        self.parent_refused_at.get_mut().clear();
    }

    /// #667 D' prototype: reset the per-decide state exactly as
    /// [`Self::decide_with_deadline`] does, without seeding the worklist.
    fn reset_for_decide(&mut self, max_depth: usize, deadline: Option<Instant>) {
        self.stats = SearchStats::default();
        self.completed = false;
        self.saw_backwards_obligation = false;
        self.reset_guard_refusals();
        self.refused_parent_scans = 0;
        self.refire_checks = 0;
        self.refire_cut = false;
        self.parent_driven_scans = 0;
        self.parent_scan_stalled = false;
        self.sibling_steps = None;
        self.branch_scan_cut = false;
        self.init_depth = max_depth;
        self.deadline = deadline;
        self.match_deadline_hit.set(false);
        self.match_clock_cut.set(false);
        self.match_steps.set(0);
        self.partition_steps = 0;
        self.partition_deadline_hit = false;
        self.reseed_interval = RESEED_INITIAL_INTERVAL;
        self.reseed_skip_left = RESEED_INITIAL_INTERVAL;
        self.fixpoint_stride = 1;
        self.fixpoint_last_check = None;
        self.reseed_deferred = false;
        self.leaf_net_fresh = false;
        self.blocked_gen.clear();
        self.blocked_gen_mark.clear();
        self.parked.clear();
        self.park_disabled = false;
    }

    /// #667 D' prototype: saturate the seeded graph by Horn propagation only, with no
    /// branch. Every fact it derives carries `DepSet::EMPTY`, so on `Sat` the graph is
    /// the deterministic part of every model of the clauses plus the seed: a base that
    /// [`Self::probe_root`] can start each probe from. `Unsat` means the clauses and the
    /// seed are inconsistent; `Stalled` means the base is unusable, or `hard` passed.
    pub fn saturate_base(&mut self, step_budget: u64, hard: Option<Instant>) -> HyperResult {
        self.reset_for_decide(0, None);
        self.step_budget = Some(step_budget);
        self.step_hard_deadline = hard;
        self.steps_used = 0;
        if self.incremental_fixpoint {
            self.seed_worklist_from_graph();
        }
        self.in_search = true;
        let r = self.horn_fixpoint(usize::MAX);
        self.in_search = false;
        self.step_budget = None;
        if matches!(r, HyperResult::Sat) && self.match_deadline_hit.get() {
            return HyperResult::Stalled;
        }
        r
    }

    /// Replay one D′ probe on its original base without late parent rechecks.
    /// The next probe on this worker uses the normal schedule again.
    pub fn replay_root(
        &mut self,
        cs: &[ClassId],
        max_depth: usize,
        step_budget: u64,
        hard: Option<Instant>,
    ) -> (HyperResult, Vec<ClassId>) {
        self.skip_parent_rechecks = true;
        let answer = self.probe_root(cs, max_depth, step_budget, hard);
        self.skip_parent_rechecks = false;
        answer
    }

    /// #667 D' prototype: decide a fresh root labelled `c` on top of the saturated base
    /// (see [`Self::saturate_base`]), then put the base back. Returns the verdict and,
    /// on `Sat`, the root's labels (through the union-find). The base's facts are
    /// entailed, so a `Sat` here is a completion of the clauses, the seed and `x : c`.
    /// `Stalled` once `hard` has passed.
    pub fn probe_root(
        &mut self,
        cs: &[ClassId],
        max_depth: usize,
        step_budget: u64,
        hard: Option<Instant>,
    ) -> (HyperResult, Vec<ClassId>) {
        let saved = self.save();
        if crate::dprime_scoped_net_enabled() {
            self.probe_base = Some(self.nodes.v.clone());
        }
        // The base's own skipped generations and parked clauses belong to the base:
        // the probe keeps them (a probe can unblock a base node) and every probe
        // starts from them again (`reset_for_decide` would clear them for good).
        let base_blocked = (self.blocked_gen.clone(), self.blocked_gen_mark.clone());
        let base_parked = self.parked.clone();
        self.reset_for_decide(max_depth, None);
        self.step_budget = Some(step_budget);
        self.step_hard_deadline = hard;
        self.steps_used = 0;
        self.blocked_gen.clone_from(&base_blocked.0);
        self.blocked_gen_mark.clone_from(&base_blocked.1);
        self.parked.clone_from(&base_parked);
        // A probe node is never blocked by a base node: the base is richer than the
        // probe's model at that point, and a subset block against it hid labels the
        // probe's own expansion would have derived (Fable's s1, the #661 shape).
        // Load-bearing: without it fuzz seed 36398 loses three subsumptions
        // (`floor_36398_a_base_node_does_not_block_a_probe_node` in
        // `dprime_abox_recovery.rs`). s1/s3 alone do not pin it.
        self.probe_floor = Some(self.nodes.len());
        let root = self.new_node();
        for &c in cs {
            self.add_label(root, c, DepSet::EMPTY);
        }
        self.in_search = true;
        let verdict = self.solve(max_depth);
        self.in_search = false;
        let labels = if matches!(verdict, HyperResult::Sat) {
            let r = self.resolve(root);
            self.nodes[r.index()].labels.clone()
        } else {
            Vec::new()
        };
        self.probe_base = None;
        self.probe_floor = None;
        self.step_budget = None;
        self.restore(saved);
        self.blocked_gen = base_blocked.0;
        self.blocked_gen_mark = base_blocked.1;
        self.parked = base_parked;
        (verdict, labels)
    }

    /// #667 D': the nodes the #137 net must re-seed inside `probe_root`: every node
    /// the probe created or wrote (copy-on-write: its `Rc` is no longer the base's), and their
    /// neighbours. Clause instances on unchanged nodes only were closed in the base,
    /// whose own saturation ran the net. `None` outside a probe (re-seed everything).
    fn probe_net_scope(&self) -> Option<Vec<bool>> {
        let base = self.probe_base.as_ref()?;
        let len = self.nodes.len();
        let changed: Vec<bool> = (0..len)
            .map(|i| i >= base.len() || !std::rc::Rc::ptr_eq(&self.nodes.v[i], &base[i]))
            .collect();
        let mut scope = changed.clone();
        // A base node whose generation was skipped as blocked may be unblocked by the
        // probe without itself changing: re-seed it too.
        for n in &self.blocked_gen {
            if n.index() < len {
                scope[n.index()] = true;
            }
        }
        for (i, &c) in changed.iter().enumerate() {
            if !c {
                continue;
            }
            let node = &self.nodes[i];
            for &(_, t) in node.edges.iter().chain(node.preds.iter()) {
                for m in [t, self.resolve(t)] {
                    if m.index() < len {
                        scope[m.index()] = true;
                    }
                }
            }
            let r = self.resolve(HNode(u32::try_from(i).expect("fits u32")));
            scope[r.index()] = true;
        }
        Some(scope)
    }

    /// On a successful satisfiability search, return the labels of the
    /// node seeded with `seed`. Returns `None` if the search hasn't
    /// returned Sat OR if no node is labeled with `seed` (shouldn't
    /// happen for a well-formed Q-clause setup — Q's seed is always
    /// asserted at node 0 by `new`, but the seed-node may have been
    /// merged into another representative during the search; we
    /// resolve through the union-find to find the canonical owner).
    ///
    /// The returned set is the basis for the per-class label heuristic
    /// in `owl-dl-reasoner::classify_top_down_internal`: any atomic
    /// class D ∈ this set is a candidate subsumer of `seed`; any
    /// D ∉ this set is a sound non-subsumer (this completion graph IS
    /// a counterexample model). See
    /// `docs/superpowers/specs/2026-06-02-per-class-label-heuristic-design.md`.
    #[must_use]
    pub fn satisfiability_labels(&self, seed: ClassId) -> Option<Vec<ClassId>> {
        if let Some(labels) = &self.borrowed_labels {
            return Some(labels.to_vec());
        }
        // The seed is asserted at node 0 by `new`. Merges redirect the
        // union-find but leave stale labels on the merged-away node;
        // resolve through the union-find to read the canonical
        // (post-merge) label set, then verify it actually contains
        // the seed (defensive).
        let rep = self.resolve(HNode(0));
        let labels = &self.nodes[rep.index()].labels;
        if labels.contains(&seed) {
            Some(labels.clone())
        } else {
            None
        }
    }

    /// After a `Sat` verdict on a [`Self::new_seeded`] (`ABox`) engine, the
    /// COMPLETE atomic-class label set of the nominal node for individual
    /// index `individual_idx` in the witness completion. `None` if there was
    /// no satisfying completion — call only after [`Self::decide`] /
    /// [`Self::decide_with_deadline`] returned [`HyperResult::Sat`].
    ///
    /// Mirrors [`Self::satisfiability_labels`], but for the per-individual
    /// node [`Self::new_seeded`] creates — node `i` ↔ individual index `i`
    /// (see the [`AboxSeed`] doc) — instead of the root node 0.
    ///
    /// **Soundness (load-bearing):** a `SameIndividual` merge (`AboxSeed`'s
    /// `same_pairs`) or a functional/`≤1` merge folds `individual_idx`'s node
    /// into another node's survivor via the union-find, and `merge` leaves
    /// STALE labels behind on the merged-away node (it copies `s_j`'s labels
    /// onto the survivor `s_i` but never clears `s_j`'s own `labels`). Reading
    /// `self.nodes[individual_idx].labels` directly would silently return the
    /// pre-merge label set for a merged-away individual — an under-report
    /// that, propagated downstream, prunes a genuine class member (a MISS,
    /// not merely stale data). So this resolves through the union-find
    /// (`resolve`) exactly like `satisfiability_labels` resolves node 0.
    ///
    /// Returns the labels **raw, unfiltered** — like `satisfiability_labels`
    /// (over-inclusion of nominal/Tseitin ids is harmless: a query `class_id`
    /// is always a real named class, so extras never match; filtering risks
    /// dropping a genuine class, the completeness landmine).
    ///
    /// Defensive `None` if `individual_idx` is out of range for this
    /// engine's node set (shouldn't happen for a `new_seeded` engine whose
    /// caller passes an index `< AboxSeed::num_individuals`).
    #[must_use]
    pub fn seeded_individual_labels(&self, individual_idx: u32) -> Option<Vec<ClassId>> {
        let idx = individual_idx as usize;
        if idx >= self.nodes.len() {
            return None;
        }
        let rep = self.resolve(HNode(individual_idx));
        Some(self.nodes[rep.index()].labels.clone())
    }

    /// Whether some node is in one of `classes`. Merged and pruned nodes count too, so the answer can
    /// be `true` for a graph that has no such node any more.
    #[must_use]
    pub fn has_member_of(&self, classes: &[ClassId]) -> bool {
        let last = classes.iter().map(|c| c.index() as usize).max();
        let mut wanted = vec![false; last.map_or(0, |last| last + 1)];
        for c in classes {
            wanted[c.index() as usize] = true;
        }
        let is = |c: &ClassId| wanted.get(c.index() as usize).is_some_and(|&w| w);
        (0..self.nodes.len()).any(|i| self.nodes[i].labels.iter().any(is))
    }

    /// Capture a [`crate::snapshot::GraphSnapshot`] of the current
    /// completion graph. Soundly callable only after [`Self::decide`]
    /// (or [`Self::decide_with_deadline`]) has returned
    /// [`HyperResult::Sat`] — otherwise the graph state may carry an
    /// incomplete or post-clash structure that violates the snapshot's
    /// "witness model" contract.
    ///
    /// Returns `None` if the seed isn't present at the resolved root
    /// (defensive: matches the [`Self::satisfiability_labels`] guard).
    ///
    /// Phase 1a: `fired` fingerprint slots are placeholder `0`; the
    /// real fingerprint computation lands in Phase 1b alongside the
    /// lazy replay driver. `risk` is stamped `Safe` here — the Phase
    /// 1b orchestrator runs `BackPropRisk::classify_ontology` once
    /// and overrides this per snapshot.
    #[must_use]
    pub fn satisfiability_snapshot(&self, seed: ClassId) -> Option<crate::snapshot::GraphSnapshot> {
        use crate::snapshot::{GraphSnapshot, SnapshotEdge, SnapshotNode};

        let root_rep = self.resolve(HNode(0));
        if !self.nodes[root_rep.index()].labels.contains(&seed) {
            return None;
        }

        // Walk every node, resolving through the union-find. Skip
        // merged-away nodes (those whose resolve != self).
        let n_nodes = self.nodes.len();
        let mut canonical: Vec<HNode> = Vec::with_capacity(n_nodes);
        let mut hnode_to_snap: Vec<Option<u32>> = vec![None; n_nodes];
        for (i, slot) in hnode_to_snap.iter_mut().enumerate().take(n_nodes) {
            let h = HNode(u32::try_from(i).expect("node count fits u32"));
            if self.resolve(h) == h {
                let snap_id = u32::try_from(canonical.len()).expect("snap node count fits u32");
                *slot = Some(snap_id);
                canonical.push(h);
            }
        }
        // Aliased nodes inherit their representative's snap id.
        // Two-pass borrow split: collect the rep mapping for slots that
        // need filling, then write them back. Keeps the `&self.resolve`
        // and `&mut hnode_to_snap` borrows disjoint without spuriously
        // indexing in a loop body.
        let fills: Vec<(usize, Option<u32>)> = (0..n_nodes)
            .filter(|&i| hnode_to_snap[i].is_none())
            .map(|i| {
                let rep = self.resolve(HNode(u32::try_from(i).expect("fits u32")));
                (i, hnode_to_snap[rep.index()])
            })
            .collect();
        for (i, mapped) in fills {
            hnode_to_snap[i] = mapped;
        }

        let root_snap_idx = hnode_to_snap[root_rep.index()].expect("root mapped") as usize;
        let mut nodes = Vec::with_capacity(canonical.len());
        let mut edges: Vec<Vec<SnapshotEdge>> = Vec::with_capacity(canonical.len());
        let mut fired = Vec::with_capacity(canonical.len());
        for (snap_id, h) in canonical.iter().enumerate() {
            let hn = &self.nodes[h.index()];
            nodes.push(SnapshotNode {
                labels: hn.labels.clone(),
                is_root: snap_id == root_snap_idx,
                birth_deps: hn.birth_deps,
                pre_capture_labels: hn.labels.clone(),
            });
            let mut snap_edges = Vec::with_capacity(hn.edges.len());
            for (role, tgt) in &hn.edges {
                let tgt_rep = self.resolve(*tgt);
                if let Some(snap_tgt) = hnode_to_snap[tgt_rep.index()] {
                    snap_edges.push(SnapshotEdge {
                        role: *role,
                        target: snap_tgt,
                    });
                }
            }
            edges.push(snap_edges);
            fired.push(0); // Phase 1a placeholder; Phase 1b computes real fingerprint.
        }

        Some(GraphSnapshot::from_parts(
            nodes,
            edges,
            fired,
            seed,
            crate::snapshot::BackPropRisk::Safe,
            std::sync::Arc::clone(&self.value_sort),
        ))
    }

    /// Reconstruct a `HyperEngine` from a captured `GraphSnapshot`,
    /// suitable as the seed state for a snapshot-replay query.
    ///
    /// The returned engine has the snapshot's `node` / `edge` / `label` /
    /// `birth_deps` state populated, and the clause set ready to receive
    /// additional query clauses (e.g., a `¬sup` injection) before `decide`
    /// is called.
    ///
    /// Note: this is the first half of the snapshot-replay path. Replay
    /// proper lives in `crate::replay::replay_with_neg_sup` (Task 2).
    /// Phase 1b first-cut uses full-re-run (no lazy expansion skip);
    /// Phase 1b.5 will add fingerprint-gated lazy firing.
    ///
    /// Fields NOT round-tripped (deferred to a future phase):
    /// `parent`/`parent_role` (HF2 double-blocking will conservatively
    /// skip blocking on these nodes — sound, possibly slower);
    /// `at_most`/`at_least_done`/`neq` (cardinality state — snapshots
    /// of cardinality-bearing seeds aren't replayed today because the
    /// `BackPropRisk` gate flags them `Unsafe`, so this gap is moot
    /// at the orchestrator layer); `block_index` (rebuilt lazily by the
    /// engine when double-blocking is enabled).
    #[must_use]
    pub fn from_snapshot(
        clauses: &'c [DlClause],
        snapshot: &crate::snapshot::GraphSnapshot,
    ) -> Self {
        // Start with a fresh engine, then overwrite the graph state with
        // the snapshot's nodes/edges/labels/deps. The clause set, indexes,
        // and other run-state default to the same shape as a brand-new
        // engine.
        let mut engine = Self::new(clauses, snapshot.seed())
            .with_value_sort(std::sync::Arc::clone(&snapshot.value_sort));

        // Reset graph state (Self::new initialized one node carrying the
        // seed; we replace with the snapshot's full graph).
        engine.nodes.clear();
        engine.representative.clear();
        engine.neq.clear();
        engine.worklist.clear();
        engine.pending_gen.clear();
        engine.parked.clear();
        engine.clash_deps = DepSet::EMPTY;
        engine.snapshot_origin.clear();
        engine.snapshot_backprop_aborted = false;
        if let Some(ix) = engine.block_index.as_mut() {
            ix.clear();
        }

        let n_nodes = snapshot.nodes().len();
        for (i, snap_node) in snapshot.nodes().iter().enumerate() {
            let order = u32::try_from(i).expect("node count fits u32");
            let mut hn = HyperNode {
                order,
                birth_deps: snap_node.birth_deps,
                ..HyperNode::default()
            };
            hn.labels.clone_from(&snap_node.labels);
            hn.label_sig = label_sig_of(&hn.labels);
            hn.label_deps = vec![snap_node.birth_deps; snap_node.labels.len()];
            // parent / parent_role: unknown from snapshot (Phase 1b.5
            // will capture them); leave None. Double-blocking is a
            // soundness-completeness lever, not a soundness requirement,
            // so the engine will conservatively skip blocking decisions
            // that lack parent info — sound, possibly slower.
            engine.nodes.push(hn);
        }
        for i in 0..n_nodes {
            engine.representative.push(std::cell::Cell::new(HNode(
                u32::try_from(i).expect("node count fits u32"),
            )));
        }
        // Sentinel infrastructure: every reconstructed node is
        // snapshot-origin. Any add_label_via_backprop call targeting
        // one of them sets snapshot_backprop_aborted (read by replay).
        engine.snapshot_origin = vec![true; n_nodes];
        // from_snapshot is the full-re-run path: lazy_replay_state
        // stays None. from_snapshot_lazy populates it after delegating
        // here.
        engine.lazy_replay_state = None;
        for (i, edges) in snapshot.edges_per_node().iter().enumerate() {
            for edge in edges {
                let src = HNode(u32::try_from(i).expect("fits u32"));
                let tgt = HNode(edge.target);
                engine.nodes[i].edges.push((edge.role, tgt));
                // Mirror as a pred on the target for back-propagation
                // bookkeeping (matches the inline comment on
                // HyperNode.preds).
                engine.nodes[edge.target as usize]
                    .preds
                    .push((edge.role, src));
            }
        }
        engine
    }

    /// Phase 1b.5: lazy-expansion constructor for snapshot replay.
    /// Same shape as [`Self::from_snapshot`] but additionally populates
    /// `lazy_replay_state` with the snapshot's `pre_capture_labels`
    /// plus the caller's `new_trigger_atoms`. `horn_fixpoint` re-seed
    /// (Task 3) will skip `Event::Label` events for pre-captured labels
    /// at snapshot-origin nodes when those labels are not in
    /// `new_trigger_atoms`.
    ///
    /// Sound iff the snapshot was built from a `Sat` verdict and the
    /// caller's `new_trigger_atoms` is a complete enumeration of body
    /// class-atom ids in clauses appended since capture. See spec §4.1
    /// + the Phase 1b.5 plan's soundness contract.
    ///
    /// `new_trigger_atoms` is a `std::collections::HashSet<u32>` of
    /// `ClassId` indices for constant-time lookup. Caller (typically
    /// [`crate::replay::replay_with_neg_sup`]) derives it from the new
    /// clauses' body `Atom::Class` entries.
    #[must_use]
    pub fn from_snapshot_lazy(
        clauses: &'c [DlClause],
        snapshot: &crate::snapshot::GraphSnapshot,
        new_trigger_atoms: std::collections::HashSet<u32>,
    ) -> Self {
        let mut engine = Self::from_snapshot(clauses, snapshot);
        let pre_capture_labels: Vec<Vec<ClassId>> = snapshot
            .nodes()
            .iter()
            .map(|n| n.pre_capture_labels.clone())
            .collect();
        engine.lazy_replay_state = Some(LazyReplayState {
            pre_capture_labels,
            new_trigger_atoms,
        });
        engine
    }

    /// Build an engine seeded with a pre-resolved `ABox` ([`AboxSeed`]) —
    /// the multi-node graph an `ABox`-consistency check runs over. Mirrors
    /// the main-tableau `ABox` seeding order:
    /// 1. one nominal node per individual (labelled `{a}`),
    /// 2. `ObjectPropertyAssertion` edges (both `edges` + reverse
    ///    `preds`, like [`Self::from_snapshot`]),
    /// 3. `SameIndividual` merges (via the engine's [`Self::merge`], so
    ///    union-find / label / edge redirection stay consistent).
    ///
    /// `DifferentIndividuals` distinctness and `ClassAssertion`s are
    /// **not** seeded here — they are encoded in `clauses` (disjointness
    /// `{a}⊓{b}⊑⊥` and `{a}⊑C` GCIs respectively) and fire through the
    /// normal Horn fixpoint once the nominal labels are present. This
    /// keeps the seeding to exactly the asserted-and-only-asserted `ABox`
    /// state (the false-`Unsat` contract on [`AboxSeed`]).
    ///
    /// The engine is left in a valid pre-`decide` state: `nodes`,
    /// `representative`, `snapshot_origin` stay length-consistent;
    /// `horn_fixpoint` re-seeds every node's labels/edges from the
    /// graph on the first `solve` pass. Apply the `with_*` configurators
    /// (nominals / sub-roles / blocking) to the returned engine exactly
    /// as the classify wedge does, then call [`Self::decide_with_deadline`].
    ///
    /// Soundness note: `merge` here only ever runs on `same_pairs`
    /// (asserted `SameIndividual`); since distinctness is clause-only
    /// (no engine `neq`), `merge` cannot observe a `≠` and always
    /// succeeds — a `Different(a,b)+Same(a,b)` clash is caught by the
    /// `{a}⊓{b}⊑⊥` clause firing on the merged representative during
    /// `decide`, not by `merge`'s return.
    #[must_use]
    pub fn new_seeded(clauses: &'c [DlClause], seed: &AboxSeed) -> Self {
        Self::new_seeded_with(clauses, seed, &SeededIndexes::build(clauses, None))
    }

    /// [`Self::new_seeded`] on indexes built before, so that engines over the same
    /// clauses share them. `indexes` must be [`SeededIndexes::build`] of `clauses` and
    /// `hierarchy`, which the engine then has: do not call [`Self::with_sub_roles`] on it.
    #[must_use]
    pub fn new_seeded_shared(
        clauses: &'c [DlClause],
        seed: &AboxSeed,
        indexes: &SeededIndexes,
        hierarchy: RoleHierarchy,
    ) -> Self {
        if seed.num_individuals == 0 {
            // A single root, with indexes of its own.
            return Self::new_seeded(clauses, seed).with_sub_roles(hierarchy);
        }
        Self::new_seeded_with(clauses, seed, indexes).with_sub_roles_keep_index(hierarchy)
    }

    fn new_seeded_with(clauses: &'c [DlClause], seed: &AboxSeed, indexes: &SeededIndexes) -> Self {
        debug_assert_eq!(indexes.clauses.built_len, clauses.len());
        let n = seed.num_individuals as usize;
        if n == 0 {
            // Degenerate: no individuals. Fall back to a single root so
            // empty-body (`⊤ → …`) clauses still get a node to fire at.
            return Self::new(clauses, ClassId::new(0));
        }
        // Build N empty nodes (node i ↔ individual index i), each
        // labelled with its nominal class `nominal_base + i`.
        let mut nodes: Vec<HyperNode> = Vec::with_capacity(n);
        for i in 0..n {
            let order = u32::try_from(i).expect("individual count fits u32");
            let mut hn = HyperNode {
                order,
                ..HyperNode::default()
            };
            let nominal = ClassId::new(seed.nominal_base + order);
            hn.add(nominal, DepSet::EMPTY);
            nodes.push(hn);
        }
        let representative: Vec<std::cell::Cell<HNode>> = (0..n)
            .map(|i| std::cell::Cell::new(HNode(u32::try_from(i).expect("fits u32"))))
            .collect();
        let mut engine = Self {
            clauses,
            extra_clauses: &[],
            nn_scratch: std::cell::RefCell::default(),
            disjoint_pairs: std::sync::Arc::clone(&indexes.disjoint_pairs),
            value_disjoint: None,
            value_sort: std::sync::Arc::default(),
            nodes: Nodes::from(nodes),
            stats: SearchStats::default(),
            init_depth: 0,
            deadline: None,
            match_deadline_hit: std::cell::Cell::new(false),
            match_clock_cut: std::cell::Cell::new(false),
            match_steps: std::cell::Cell::new(0),
            partition_steps: 0,
            partition_deadline_hit: false,
            partition_stall_stop: crate::wedge_partition_stall_stop_enabled(),
            indexes: std::sync::Arc::clone(&indexes.clauses),
            extra_indexes: ClauseIndexDelta::default(),
            worklist: Vec::new(),
            representative,
            sub_roles: None,
            neq: Vec::new(),
            nominals: None,
            clash_deps: DepSet::EMPTY,
            double_blocking: false,
            nominal_guard: crate::wedge_nominal_block_guard_enabled(),
            nominal_parent_guard: crate::wedge_nominal_parent_guard_enabled(),
            folded_sibling_guard: crate::wedge_folded_sibling_enabled(),
            saw_backwards_obligation: false,
            refused_parent_scans: 0,
            refire_checks: 0,
            refire_cut: false,
            skip_parent_rechecks: false,
            parent_driven_scans: 0,
            parent_scan_stalled: false,
            sibling_steps: None,
            branch_scan_retry: false,
            branch_scan_cut: false,
            joint_refused: Some(std::cell::Cell::new(false)),
            path_refused: Some(std::cell::Cell::new(0)),
            block_guards: BlockGuards::All,
            parent_refused: Some(std::cell::Cell::new(0)),
            parent_refused_at: std::cell::RefCell::default(),
            shadow_scan: false,
            dropped_time: std::time::Duration::ZERO,
            equal_parent_labels: crate::wedge_equal_parent_labels_enabled(),
            block_validate: crate::wedge_block_validate_enabled(),
            check_unravelling: false,
            judge_deep: None,
            completed: false,
            repair_invalid: false,
            repair_time: None,
            repaired_sat: false,
            most_matches: u64::MAX,
            equal_only: None,
            verified: None,
            borrowed_labels: None,
            repair_work: 0,
            repaired_at: None,
            block_validate_index: None,
            last_block_verdict: None,
            nn_guard: crate::wedge_nn_guard_enabled(),
            refire_all: crate::wedge_refire_all_enabled(),
            generate_last: crate::wedge_generate_last_enabled(),
            nominal_gen_first: crate::wedge_nominal_gen_first_enabled(),
            nominal_implying: None,
            merge_churn_guard: crate::wedge_merge_churn_guard_enabled(),
            churn_counts_prunes: crate::wedge_churn_counts_prunes_enabled(),
            merges_done: 0,
            refire_bound: crate::wedge_refire_bound_enabled(),
            refire_pass_cap: REFIRE_PASS_CAP,
            pending_gen: PendingGen::default(),
            draining_gen: false,
            nominal_disj_wait: crate::wedge_nominal_disjunction_wait_enabled(),
            parked: PendingGen::default(),
            park_disabled: false,
            in_search: false,
            #[cfg(test)]
            park_force: None,
            nn_possible: None,
            block_lazy_check: crate::wedge_lazy_block_check_enabled(),
            block_witness_on: crate::wedge_block_witness_enabled(),
            block_memo_on: crate::wedge_block_memo_enabled(),
            block_witness: Vec::new(),
            block_memo: None,
            block_label_index_on: crate::wedge_block_label_index_enabled(),
            label_index_min: if cfg!(debug_assertions) {
                0
            } else {
                LABEL_INDEX_MIN
            },
            label_index: None,
            label_index_log: Vec::new(),
            blocked_gen: Vec::new(),
            blocked_gen_mark: Vec::new(),
            visible_nominals: None,
            incremental_fixpoint: false,
            reseed_verify: crate::reseed_verify_enabled(),
            reseed_verify_active: false,
            reseed_at_leaf: crate::reseed_at_leaf_enabled(),
            reseed_deferred: false,
            reseed_interval: 1,
            reseed_skip_left: 0,
            reseed_net_hit: false,
            reseed_net_ran: false,
            leaf_net_fresh: false,
            semantic_branching: false,
            precise_card_deps: false,
            at_most_exhaust_probe: false,
            fixpoint_deadline: crate::hyper_fixpoint_deadline_enabled(),
            match_deadline: crate::hyper_match_deadline_enabled(),
            open_scan_deadline: crate::hyper_open_scan_deadline_enabled(),
            fixpoint_adaptive_stride: crate::hyper_fixpoint_adaptive_stride_enabled(),
            fixpoint_stride: 1,
            fixpoint_last_check: None,
            inverse_func_merge: crate::inverse_func_merge_enabled(),
            head_present_skip: crate::head_present_skip_enabled(),
            edge_pin: crate::hyper_edge_pin_enabled(),
            mrv_ordering: false,
            mrv_refuted: false,
            mrv_gen_local: false,
            tautology_pairs: None,
            block_index: None,
            nn_holders: None,
            nn_log: Vec::new(),
            nn_index: crate::hyper_nn_index_enabled(),
            nn_undo_log: crate::hyper_nn_undo_log_enabled(),
            cow_nodes: crate::hyper_cow_nodes_enabled(),
            probe_base: None,
            probe_floor: None,
            solve_nesting: 0,
            step_budget: None,
            steps_used: 0,
            step_hard_deadline: None,
            deadline_bounded_fixpoint: false,
            nn_taint_disabled: false,
            snapshot_origin: vec![false; n],
            snapshot_backprop_aborted: false,
            lazy_replay_state: None,
            adaptive_budget: false,
            div_checkpoint: (0, 0, 0),
            sat_lookahead: None,
            shadow_dep_probe: false,
            current_branch_level: 0,
        };
        // Asserted ObjectPropertyAssertion edges: mirror as edge +
        // reverse pred (matches `from_snapshot` bookkeeping). Indices
        // out of range (defensive) are skipped — a missing edge only
        // under-detects (sound).
        for &(from, role, to) in &seed.property_assertions {
            let (fi, ti) = (from as usize, to as usize);
            if fi >= n || ti >= n {
                continue;
            }
            let (src, tgt) = (HNode(from), HNode(to));
            engine.nodes[fi].edges.push((role, tgt));
            engine.nodes[ti].preds.push((role, src));
        }
        // Asserted SameIndividual merges. `merge` resolves through the
        // union-find, redirects edges/labels, and (in this design) never
        // clashes since distinctness is clause-only. Out-of-range indices
        // are skipped (sound under-seed).
        for &(a, b) in &seed.same_pairs {
            if (a as usize) >= n || (b as usize) >= n {
                continue;
            }
            // `merge` returns `true` only on a `≠` violation, which cannot
            // happen here (no engine `neq`); the boolean is ignored on
            // purpose — a real `Same+Different` clash surfaces via the
            // disjointness clause during `decide`.
            let _ = engine.merge(HNode(a), HNode(b));
        }
        engine
    }

    /// Compute the live (non-dead) disjunct indices for clause `ci` at `node`,
    /// using the seed-saturator to drop disjuncts proved unsatisfiable.
    ///
    /// Each disjunct `Dk` in `ci`'s head is tested by building a seed that
    /// combines the node's current atomic labels with the atom `Dk` (a `Class`
    /// atom on var `X`) or an existential `Exists` atom on var `X`.  Only
    /// atoms bound to the home variable `X` are seeded (anything else is left
    /// in the live set — conservative/sound under-seeding).
    ///
    /// Returns `(0..head_len).collect()` when no lookahead saturator is set.
    /// Returns the live disjunct indices and the dep-set of the facts the seed was
    /// built from. A dropped disjunct is dead because of those facts, so its
    /// flag-OFF clash would carry their deps: the caller must fold them into the
    /// branch's `prune_deps`, or backjumping skips a decision the clash depended on
    /// (false `Unsat`). Per-edge deps are not tracked, so a seed that used any edge
    /// fact, or a tainted node, reports `DepSet::ALL`.
    fn lookahead_live_disjuncts(
        &mut self,
        sat: &owl_dl_saturation::seed_sat::SeedSaturator,
        ci: usize,
        node: HNode,
    ) -> (Vec<usize>, DepSet) {
        let head_len = self.clause(ci).head.len();
        let rep = self.resolve(node);
        let seed_deps = if self.nodes[rep.index()].nn_tainted && !self.nn_taint_disabled {
            DepSet::ALL
        } else {
            // Node existence too: labels normally carry it already, but say so in
            // code rather than rely on that (#243 re-review).
            self.nodes[rep.index()]
                .label_deps
                .iter()
                .fold(self.nodes[rep.index()].birth_deps, |acc, &dep| {
                    acc.union(dep)
                })
        };
        // Base seed: atomic labels of the resolved node.
        let atomic_base: Vec<owl_dl_core::ir::ClassId> = self.nodes[rep.index()].labels.clone();
        // Base existential seed: non-inverse outgoing edges with atomic targets.
        let mut exists_base: Vec<(owl_dl_core::ir::RoleId, owl_dl_core::ir::ClassId)> = Vec::new();
        let edges: Vec<(Role, HNode)> = self.nodes[rep.index()].edges.clone();
        for (role, tgt) in edges {
            if role.is_inverse() {
                continue; // conservative: skip inverse edges
            }
            let tgt_rep = self.resolve(tgt);
            for &cls in &self.nodes[tgt_rep.index()].labels.clone() {
                exists_base.push((role.role_id(), cls));
            }
        }

        let mut live = Vec::with_capacity(head_len);
        for k in 0..head_len {
            self.stats.lookahead_calls += 1;
            let mut atomic_k = atomic_base.clone();
            let mut exists_k = exists_base.clone();
            // Only seed atoms that are on the home variable X (soundness guard).
            match &self.clause(ci).head[k] {
                Atom::Class(cls, v) if *v == X => {
                    atomic_k.push(*cls);
                }
                Atom::Exists(role, cls, v) if *v == X && !role.is_inverse() => {
                    exists_k.push((role.role_id(), *cls));
                }
                _ => {
                    // Any other atom shape: leave it live (conservative).
                    live.push(k);
                    continue;
                }
            }
            if sat.seed_unsat(&atomic_k, &exists_k) {
                self.stats.lookahead_dropped += 1;
            } else {
                live.push(k);
            }
        }
        if live.len() == 1 {
            self.stats.lookahead_forced_single += 1;
        }
        let seed_deps = if exists_base.is_empty() {
            seed_deps
        } else {
            DepSet::ALL
        };
        (live, seed_deps)
    }

    /// Stack guard for the branch recursion (#147).
    ///
    /// `solve` recurses once per ⊔ branch and its depth is capped
    /// (`HYPER_WEDGE_DEPTH`, deepening to 512), so the requirement is bounded at
    /// roughly `depth × frame` — but HOW deep a given run goes varies with the
    /// wall-clock per-pair budget, so the high-water mark is not fixed run to run.
    /// A rayon worker aborted with `fatal runtime error: stack overflow` on
    /// `ore_ont_9890`, and sizing the pool's stack to a constant only moved the
    /// failure rate: 2/6 aborts at 32 MiB, 1/5 at 64 MiB, 0/5 at 128 MiB. A constant
    /// is a bet on the tail — the same mistake this codebase already records for
    /// `HYPER_WEDGE_DEPTH` ("a fixed constant, and a fixed constant is wrong in both
    /// directions").
    ///
    /// `stacker::maybe_grow` removes the bet: when less than `RED_ZONE` remains it
    /// allocates a fresh segment on the HEAP and continues there, so the ceiling is
    /// heap capacity rather than a thread-stack guess. On the overwhelmingly common
    /// shallow path it is a stack-pointer comparison and nothing else.
    fn solve(&mut self, depth: usize) -> HyperResult {
        /// Grow when under this much stack remains.
        const RED_ZONE: usize = 512 * 1024;
        /// Size of each heap-allocated segment.
        const SEGMENT: usize = 8 * 1024 * 1024;
        self.solve_nesting += 1;
        let r = stacker::maybe_grow(RED_ZONE, SEGMENT, || {
            loop {
                let mut woke = false;
                let result = self.solve_inner(depth, &mut woke);
                if !woke {
                    break result;
                }
            }
        });
        self.solve_nesting -= 1;
        if r == HyperResult::Sat && self.solve_nesting == 0 && self.stopped_by_a_backstop() {
            return HyperResult::Stalled;
        }
        if r == HyperResult::Sat && self.solve_nesting == 0 && self.block_validate {
            self.record_block_validation(depth);
        }
        r
    }

    /// Whether a top-level `Sat` must not be taken.
    fn stopped_by_a_backstop(&mut self) -> bool {
        // #675 backstop: a `Sat` whose graph still links a live node to a pruned one
        // could rest on a node that never generated; it is not taken. Reachable in
        // principle (a merge of two pruned nodes writes a pred for the pruned survivor on
        // a live target), but it fired 0 times in 3,700 review seeds and no test pins it.
        if self.nominal_parent_guard && self.live_link_to_pruned() {
            self.stats.pruned_link_stalls += 1;
            return true;
        }
        // #683 backstops, detect only (never re-fire here: this frame's inner choices
        // are still in the graph, with no frame left to backtrack them). After a prune,
        // a `Sat` with an orphan (a live node whose parent is pruned) or with an `∃` / `≥`
        // head that has no witness is not taken.
        if self.nominal_parent_guard
            && self.stats.pruned_subtrees > 0
            && (self.has_orphan() || self.has_open_generator())
        {
            self.stats.prune_backstop_stalls += 1;
            return true;
        }
        false
    }

    fn validate_index(&mut self) -> std::sync::Arc<block_validate::ValidateIndex> {
        let n = self.num_clauses();
        match &self.block_validate_index {
            Some(ix) if ix.nclauses == n => std::sync::Arc::clone(ix),
            _ => {
                let ix = block_validate::ValidateIndex::for_engine(self);
                self.block_validate_index = Some(std::sync::Arc::clone(&ix));
                ix
            }
        }
    }

    /// #661 `RUSTDL_WEDGE_BLOCK_VALIDATE`: check this top-level `Sat`'s pair blocks and the
    /// completeness of its unravelled nodes (#753), and count the verdict. The check itself ([`Self::validate_blocks`]) takes `&self`; only
    /// the clause-set index is (re)built here.
    fn record_block_validation(&mut self, depth: usize) {
        let ix = self.validate_index();
        let mut verdict = self.validate_blocks(&ix);
        if self.judges_deep(&ix)
            && matches!(
                verdict,
                BlockExitVerdict::Invalid | BlockExitVerdict::Unvalidatable { truncated: false }
            )
        {
            verdict = self.judge_deep_bodies(&ix, depth);
        }
        if self.judges_deep(&ix) && matches!(verdict, BlockExitVerdict::Unvalidatable { .. }) {
            crate::note_deep_body_unjudged();
        }
        if self.check_unravelling
            && verdict == (BlockExitVerdict::Unvalidatable { truncated: false })
        {
            verdict = match self.check_unravelling(&ix, unravel::UNRAVEL_STEP_BUDGET) {
                unravel::Unravelled::Holds => BlockExitVerdict::Validated,
                unravel::Unravelled::Fails => BlockExitVerdict::Invalid,
                unravel::Unravelled::Unknown { truncated } => {
                    BlockExitVerdict::Unvalidatable { truncated }
                }
            };
        }
        self.last_block_verdict = Some(verdict);
        crate::note_wedge_block_verdict(verdict, ix.not_star, ix.back_readable);
    }

    /// Validate this engine's top-level Sat exits for a classify label probe.
    pub fn enable_block_validation(&mut self) {
        self.block_validate = true;
    }

    /// #896: also walk the unravelling where the block check has no answer. Only for an
    /// engine that has the whole role hierarchy: the walk matches role atoms with it, so a
    /// blind engine misses violations and would call its graph a model.
    pub fn enable_unravelling_check(&mut self) {
        self.block_validate = true;
        self.check_unravelling = true;
    }

    /// #892: judge a `Sat` beside a deep body, too ([`Self::judge_deep_bodies`]).
    pub fn enable_deep_bodies(&mut self, out_of_time: OutOfTime) {
        self.block_validate = true;
        self.judge_deep = Some(out_of_time);
    }

    /// #896: for a caller that will not use an invalid `Sat`: have the
    /// `probe_with_fallback` family look for a model before giving up
    /// ([`Self::probe_attempts`]). Needs one of the two checks above. `sat`: the clauses
    /// state the whole ontology, so a graph that satisfies them is a model; without it
    /// only an `Unsat` of the second search is used.
    pub fn enable_invalid_repair(&mut self, sat: bool) {
        self.repair_invalid = true;
        self.repaired_sat = sat;
    }

    /// #896: charge the second searches to `time`, and make none once it is used up.
    pub fn limit_repair_time(&mut self, time: std::sync::Arc<crate::check_time::CheckTime>) {
        self.repair_time = Some(time);
    }

    /// #896: for a probe of `class` alone. Many classes can share the part of the graph
    /// that breaks, so where this one's model is invalid, take a node with `class` from a
    /// model an earlier repair found, before repairing again: it shows as well as a root
    /// that `class` is satisfiable, and which classes it does not imply.
    pub fn share_verified_nodes(&mut self, nodes: std::sync::Arc<VerifiedNodes>, class: ClassId) {
        self.verified = Some((nodes, class));
    }

    /// #661: the verdict of `RUSTDL_WEDGE_BLOCK_VALIDATE` at the last top-level `Sat` of
    /// this engine, `None` with the flag off or before any `Sat`.
    #[must_use]
    pub fn last_block_verdict(&self) -> Option<BlockExitVerdict> {
        self.last_block_verdict
    }

    /// #661 test support: run the block check on the current graph without recording it.
    #[cfg(test)]
    fn validate_blocks_now(&self) -> BlockExitVerdict {
        self.validate_blocks(&block_validate::ValidateIndex::build(self))
    }

    fn solve_inner(&mut self, depth: usize, woke: &mut bool) -> HyperResult {
        // Consume the fresh mark FIRST, before any early return: a mark left set by
        // a `Stalled` exit below would make the next sibling frame skip both
        // re-seed points with no net ever run on its graph.
        let fresh = std::mem::take(&mut self.leaf_net_fresh);
        if self.sibling_budget_exhausted() {
            return HyperResult::Stalled;
        }
        if let Some(b) = self.step_budget {
            self.steps_used += 1;
            if self.steps_used > b {
                return HyperResult::Stalled;
            }
        }
        if let Some(dl) = self.deadline
            && Instant::now() >= dl
        {
            self.stats.deadline_cut = true;
            return HyperResult::Stalled;
        }
        if self.adaptive_budget {
            // Lever #1: divergence early-cut.  Sampled every DIV_WINDOW
            // branches so the check itself costs O(1) amortized.
            const DIV_WINDOW: u64 = 500;
            let (b0, r0, _) = self.div_checkpoint;
            let db = self.stats.branches_taken.saturating_sub(b0);
            if db >= DIV_WINDOW {
                let dr = self.stats.restores.saturating_sub(r0);
                // depth counts DOWN (init_depth→0); track_depth records
                // level = init_depth - depth + 1, peaking at init_depth (256)
                // when a branch was taken at depth=1 (the last allowed level
                // before depth==0 early-returns Stalled).  Saturated iff any
                // branch reached that cap.
                let cap = u32::try_from(self.init_depth).unwrap_or(u32::MAX);
                let depth_saturated = self.stats.max_branch_depth >= cap;
                if is_diverging(db, dr, depth_saturated) {
                    self.stats.diverged = true;
                    return HyperResult::Stalled;
                }
                self.div_checkpoint = (
                    self.stats.branches_taken,
                    self.stats.restores,
                    self.nodes.len(),
                );
            }
        }
        // #137 net placement (`RUSTDL_RESEED_AT_LEAF`): skip it in this frame's
        // fixpoint and run it once at the `Sat` point at the end of this function.
        let prev_deferred = self.reseed_deferred;
        let frame_reseeds = !fresh && (!self.reseed_at_leaf || self.reseed_skip_left == 0);
        self.reseed_deferred = !frame_reseeds;
        self.reseed_net_hit = false;
        self.reseed_net_ran = false;
        let fixpoint = self.horn_fixpoint(FIXPOINT_ITERS);
        self.reseed_deferred = prev_deferred;
        // This frame's own fixpoint re-seeded and found nothing. Only read-only
        // open checks run between here and the leaf, so the leaf re-seed would
        // re-drain an unchanged, already-complete graph.
        let head_net_clean = frame_reseeds && self.reseed_net_ran && !self.reseed_net_hit;
        if self.reseed_at_leaf && !fresh {
            if frame_reseeds {
                // Learn only from a re-seed that ran: the drain can return
                // `Unsat`/`Stalled` first, which says nothing about the net.
                if self.reseed_net_ran {
                    self.reseed_interval = if self.reseed_needs_retry(fixpoint) {
                        1
                    } else {
                        (self.reseed_interval * 2).min(RESEED_MAX_INTERVAL)
                    };
                    self.reseed_skip_left = self.reseed_interval - 1;
                }
            } else {
                self.reseed_skip_left -= 1;
            }
        }
        match fixpoint {
            HyperResult::Unsat => return HyperResult::Unsat,
            HyperResult::Stalled => return HyperResult::Stalled,
            HyperResult::Sat => {}
        }
        // Disjunctive-head branching (H2) with dependency-directed
        // backjumping. The decision level of this frame is `d`; the
        // asserted disjunct inherits the clause body's dep-set ∪ {d}.
        if let Some((ci, node, binding)) = self.find_open_disjunction() {
            if depth == 0 {
                return HyperResult::Stalled;
            }
            self.track_depth(depth);
            let d = u32::try_from(self.init_depth - depth).unwrap_or(u32::MAX);
            let body_deps = self.clause_body_deps(ci, node, &binding);
            let decision_deps = body_deps.insert(d);
            let head_len = self.clause(ci).head.len();
            let (mut live, lookahead_seed_deps): (Vec<usize>, DepSet) =
                if let Some(sat) = self.sat_lookahead.clone() {
                    self.lookahead_live_disjuncts(&sat, ci, node)
                } else {
                    ((0..head_len).collect(), DepSet::EMPTY)
                };
            // Disjuncts the look-ahead dropped would each have clashed, flag-OFF,
            // with `decision_deps` plus the deps of the facts that killed them.
            let lookahead_prune = if live.len() < head_len {
                decision_deps.union(lookahead_seed_deps)
            } else {
                DepSet::EMPTY
            };
            // Fix#2 Layer A (`RUSTDL_SEMANTIC_BRANCHING`, default OFF): in-search
            // disjointness pruning + unit-forcing. Drop each atomic `Class(c,_)`
            // disjunct whose (resolved) target node already carries a told-
            // disjoint label `e` — the disjunct would clash on the very next
            // `horn_fixpoint` pass anyway, so pruning it changes no verdict.
            //
            // SOUNDNESS (load-bearing): the dep-set Layer A emits must be a
            // SUPERSET of what the flag-OFF engine computes at the same clash,
            // or backjumping is unsound (subset → false Unsat → FP subsumption,
            // since `is_subclass_of` reduces to unsat of `sub ⊓ ¬sup`). Flag-OFF
            // asserts the dropped disjunct `c`, then `fire_clause` clashes
            // `c ⊓ e → ⊥` with `decision_deps ∪ deps(e)` (or `DepSet::ALL` when
            // the clashing node is `nn_tainted`). So we fold exactly that per
            // dropped disjunct into `prune_deps`; unioning over ALL disjoint
            // partners `e` is deliberately wider (still a superset, still
            // sound). See the wedge-semantic-branching design +
            // `docs/backjump-reconcile-2026-06-06.md`.
            // Accumulates the flag-OFF clash dep-set of every disjunct Layer A
            // drops. It seeds the branch loop's `combined` below so that, when
            // the surviving disjuncts all fail, the propagated Unsat dep-set is
            // a SUPERSET of flag-OFF's (which folds the child dep-set of the
            // dropped-but-branched-and-clashed disjuncts too). Dropping those
            // disjuncts without carrying their deps forward narrows `combined`
            // → unsound backjump past an ancestor decision → false Unsat → FP.
            // EMPTY (hence inert) when the flag is off. Seeded with the look-ahead's
            // contribution (`RUSTDL_SAT_LOOKAHEAD`), for the same reason.
            let mut prune_deps = lookahead_prune;
            if self.semantic_branching {
                let mut kept: Vec<usize> = Vec::with_capacity(live.len());
                for &k in &live {
                    let mut dropped = false;
                    if let Atom::Class(c, v) = self.clause(ci).head[k]
                        && let Some(t0) = resolve_var(v, node, &binding)
                    {
                        // Check labels on the SAME node the disjunct would land
                        // on. `add_label` resolves through the merge union-find
                        // only when `inverse_func_merge` is on (hyper.rs `add_label`);
                        // mirror that exactly, else with the flag off a `≤n` merge
                        // could put `c` on `t0` while `e` was read on `resolve(t0)`
                        // — different physical nodes, so the same-variable
                        // disjointness clause need not fire → unsound drop.
                        let t = if self.inverse_func_merge {
                            self.resolve(t0)
                        } else {
                            t0
                        };
                        // Fix#2 Layer B: an EXCLUDED class is dead (a prior sibling
                        // `⊔` disjunct on `c` was cleanly refuted, so `¬c` holds).
                        // Asserting `c` here would clash on the exclusion (see
                        // `process_event`) with `decision_deps ∪ xd`; fold that
                        // superset into `prune_deps`.
                        if let Some(xd) = self.nodes[t.index()].is_excluded(c) {
                            prune_deps = prune_deps.union(decision_deps.union(xd));
                            self.stats.semantic_prunes += 1;
                            dropped = true;
                        } else {
                            let tainted =
                                self.nodes[t.index()].nn_tainted && !self.nn_taint_disabled;
                            let mut kill = DepSet::EMPTY;
                            let mut dead = false;
                            let n_labels = self.nodes[t.index()].labels.len();
                            for li in 0..n_labels {
                                let e = self.nodes[t.index()].labels[li];
                                if e == c {
                                    continue;
                                }
                                let (lo, hi) = (c.index().min(e.index()), c.index().max(e.index()));
                                if self.pair_disjoint(lo, hi) {
                                    dead = true;
                                    kill = kill.union(self.nodes[t.index()].deps_of(e));
                                }
                            }
                            if dead {
                                let contribution = if tainted {
                                    DepSet::ALL
                                } else {
                                    decision_deps.union(kill)
                                };
                                prune_deps = prune_deps.union(contribution);
                                self.stats.semantic_prunes += 1;
                                dropped = true;
                            }
                        }
                    }
                    if !dropped {
                        kept.push(k);
                    }
                }
                live = kept;
                // All disjuncts pruned → immediate clash. Propagate the superset
                // dep-set with the exhausted decision `d` removed — matching the
                // flag-OFF loop's `combined.remove(d)` when every disjunct is a
                // disjointness clash. `body_deps.union(..)` guards the degenerate
                // case where a co-enabled lookahead (not this prune) emptied
                // `live` (`prune_deps` EMPTY): the dep must still cover the body.
                if live.is_empty() {
                    self.clash_deps = body_deps.union(prune_deps).remove(d);
                    return HyperResult::Unsat;
                }
                // Exactly one live disjunct → unit-force it WITHOUT a decision
                // level: all siblings are immediate clashes, so the search was
                // compelled to take this one. `forced_deps ⊇ body_deps ∪
                // ⋃ⱼ deps(eⱼ)` (the body + what justified killing every other
                // disjunct); no `d`, since no decision was made. Recurse at the
                // SAME `depth` — the assertion is monotone and now head-
                // satisfied, so `find_open_disjunction` will not re-pick this
                // clause (terminating). `track_depth` above stays harmless: its
                // level `init_depth - depth + 1` is constant across this same-
                // depth recursion, so `max_branch_depth` is not inflated.
                if live.len() == 1 {
                    let head_atom = self.clause(ci).head[live[0]];
                    let forced_deps = body_deps.union(prune_deps.remove(d));
                    let applied = self.apply_head_atom(head_atom, node, &binding, forced_deps);
                    self.stats.semantic_unit_forces += 1;
                    // #509: asserting the forced disjunct can clash on the spot
                    // (see the branch loop below). Then this frame is refuted.
                    // Deps: the trigger's own unioned with `forced_deps`, which
                    // covers the `≤1`'s assertion. The other causes (the `≠`, the
                    // successors, their edges and labels) are covered only by the
                    // trigger's own deps, today the refusal's `DepSet::ALL`.
                    if matches!(applied, FireOutcome::Clash) {
                        self.stats.head_clash_refutations += 1;
                        self.clash_deps = self.clash_deps.union(forced_deps);
                        return HyperResult::Unsat;
                    }
                    return self.solve(depth);
                }
            }
            // If the lookahead proved ALL disjuncts dead, treat it as a clash
            // on this branch (same as if every branch returned Unsat): the
            // dropped disjuncts' clash deps, decision `d` removed as exhausted.
            // `body_deps` alone was too narrow and backjumped past decisions the
            // killing labels depended on (false `Unsat`).
            if live.is_empty() {
                self.clash_deps = body_deps.union(prune_deps).remove(d);
                return HyperResult::Unsat;
            }
            let mut any_stalled = false;
            // Seed with the dropped disjuncts' clash deps (see `prune_deps`): the
            // flag-OFF loop would have branched and clashed those, folding their
            // dep-sets into `combined`. EMPTY when the flag is off (byte-identical).
            let mut combined = prune_deps;
            for k in live {
                // #868: try each sibling after a parent-driven stall. A
                // choice-independent clash still backjumps past this split.
                // Nested splits share the allowance; never replenish it or
                // replace a caller's step budget or deadline.
                let limited =
                    any_stalled && self.parent_scan_stalled && self.sibling_steps.is_none();
                if limited {
                    self.sibling_steps = Some(1_024);
                }
                let head_atom = self.clause(ci).head[k];
                let saved = self.save();
                self.stats.branches_taken += 1;
                self.stats.disj_branches += 1;
                // #509: asserting the disjunct can clash at once. A `≤1`
                // disjunct (the NNF of `¬(≥2 …)`) runs its merge inline, and a
                // merge refused by `≠` returns `Clash` while queueing nothing,
                // so the child's drain would see nothing. Before #509 this
                // outcome was dropped: the branch searched on with the `≤1`
                // violated (`find_open_at_most` skips n == 1) until the #137
                // leaf net re-found the clash, or, with the net off, it ended
                // in a wrong `Sat`. Refute the branch here instead, exactly as
                // if `solve` had returned `Unsat`. Deps: the trigger's own (the
                // refused merge's) unioned with this disjunct's
                // `decision_deps`, under which the `≤1` was asserted, which
                // keeps `d` and the clause body's deps in the set. The union
                // covers only the `≤1`'s assertion. The other causes (the `≠`,
                // which records no provenance, the successors, their edges and
                // labels) are covered only by the trigger's own deps, today the
                // refusal's `DepSet::ALL`. Narrowing that refusal needs its own
                // proof; `le1_disjunct_clash_under_an_outer_decision_*` guards it.
                let applied = self.apply_head_atom(head_atom, node, &binding, decision_deps);
                let child = if matches!(applied, FireOutcome::Clash) {
                    self.stats.head_clash_refutations += 1;
                    self.clash_deps = self.clash_deps.union(decision_deps);
                    HyperResult::Unsat
                } else {
                    self.solve(depth - 1)
                };
                if limited {
                    self.sibling_steps = None;
                }
                match child {
                    HyperResult::Sat => return HyperResult::Sat,
                    HyperResult::Unsat => {
                        let child_deps = self.clash_deps;
                        self.restore(saved);
                        if !child_deps.contains(d) {
                            // This decision wasn't responsible for the
                            // clash — backjump: propagate the child's
                            // dep-set up, skipping the remaining
                            // disjuncts (and this whole decision).
                            self.clash_deps = child_deps;
                            return HyperResult::Unsat;
                        }
                        // Fix#2 Layer B: this sibling was cleanly refuted under
                        // decision `d`, so `¬c` holds for the remaining siblings
                        // (`D₁∨…` split on `c` vs `¬c`). Exclude `c` on its
                        // landing node — asserted AFTER `restore` and BEFORE the
                        // next iteration's `save`, so it rides into the next
                        // sibling's snapshot and is cleared by the parent's
                        // restore when this frame returns. ⚠️ ONLY on a clean
                        // `Unsat` (this arm) — NEVER `Stalled` (unproven `¬c` →
                        // FP). Carries `child_deps` (⊇ `d`): any clash the
                        // exclusion manufactures unions it (superset backjump).
                        // Atomic `Class` disjuncts only.
                        if self.semantic_branching
                            && let Atom::Class(c, v) = head_atom
                            && let Some(t0) = resolve_var(v, node, &binding)
                        {
                            let t = if self.inverse_func_merge {
                                self.resolve(t0)
                            } else {
                                t0
                            };
                            // Keep-first: an existing exclusion makes this a no-op,
                            // so skip it through a read (no CoW copy).
                            if self.nodes[t.index()].is_excluded(c).is_none() {
                                self.nodes[t.index()].exclude(c, child_deps);
                            }
                            self.stats.semantic_exclusions += 1;
                        }
                        combined = combined.union(child_deps);
                    }
                    HyperResult::Stalled => {
                        self.restore(saved);
                        any_stalled = true;
                    }
                }
            }
            if any_stalled {
                return HyperResult::Stalled;
            }
            // Every disjunct failed with `d` in its clash deps: the
            // decision is exhausted, so drop `d` from the propagated set.
            self.clash_deps = combined.remove(d);
            return HyperResult::Unsat;
        }
        // `≤n` merge branching (H3c): merge one pair of the violating
        // node's successors per branch, recursing.
        if let Some((node, succs, n)) = self.find_open_at_most() {
            // Algebraic cardinality clash pre-check: if more than `n`
            // successors are pairwise must-distinct (`≠`-forced or
            // disjoint-labelled, hence unmergeable), the `≤n` is violated
            // with no possible merge — conclude Unsat directly, no
            // branching. Sound: this only ever *adds* a clash the merge
            // search below would also reach. See
            // `docs/wedge-cardinality-clash-precheck.md`.
            if self.forced_distinct_exceeds(&succs, n) {
                self.clash_deps = self.card_clash_deps(node, &succs);
                // Shadow: record (real, shadow) dep-set pair at this clash.
                if self.shadow_dep_probe {
                    let real = self.clash_deps;
                    let shadow = self.card_clash_deps_shadow(node, &succs);
                    // Debug-assert shadow ⊇ real (overflow/ALL in real is allowed).
                    debug_assert!(
                        real.overflow || real.bits & !shadow.bits == 0,
                        "shadow dep must be a superset of real dep (non-ALL)"
                    );
                    self.record_clash(real, shadow, node);
                }
                return HyperResult::Unsat;
            }
            if depth == 0 {
                return HyperResult::Stalled;
            }
            self.track_depth(depth);
            // `≤n` satisfaction by *canonical partition enumeration*
            // (increment 2): rather than merge one pair per branch and
            // recurse — which reaches each partition of the successors via
            // many merge orders (the redundancy behind the pizza
            // `InterestingPizza` merge blow-up) — enumerate each partition
            // into ≤ n mutually-mergeable blocks exactly once, merge it,
            // and recurse. Verdict-preserving: the set of reachable
            // partitions (hence the Sat/Unsat outcome) is identical; only
            // the order-redundancy is removed. See
            // `docs/wedge-cardinality-clash-precheck.md`.
            return self.solve_at_most(node, &succs, n as usize, depth);
        }
        // #137 net, at the point this frame would conclude `Sat`. Facts only
        // accumulate along a branch, so one re-seed here sees every premise an
        // earlier frame's re-seed would have, and it can only ADD entailed facts:
        // a clash means this branch is closed after all. Otherwise the frame is
        // re-examined once, since recovered facts may open a disjunction or
        // violate a `≤n`. That terminates: the re-entered frame skips this block
        // (`leaf_net_fresh`) and either concludes `Sat` or branches, and its
        // children run the net normally.
        //
        // Intermediate frames also re-seed, on the back-off schedule in this
        // function's head: a clash the net finds near the root prunes the whole
        // subtree below it, which is what keeps small nominal-heavy searches
        // (`ore_ont_2182`, `16481`, `6272`) fast. Guarded searches can back
        // off even when a non-clashing replay adds witnesses (#754).
        // This leaf re-seed is the guarantee; the schedule is only pruning.
        // A deadline that cut `find_open_disjunction` or `find_open_at_most`
        // short (the scans above, or the match enumeration inside them) may
        // have hidden an open rule, so this frame has not shown a model. Same
        // rule as the load-bearing check at the end of `horn_fixpoint`: a
        // truncated examination is `Stalled`, never `Sat`. Checked before the
        // leaf re-seed, which would only re-drain the graph to reach the same
        // `Stalled`.
        if self.match_deadline_hit.get() {
            return HyperResult::Stalled;
        }
        if self.reseed_at_leaf && self.reseed_net_due() && !fresh && !head_net_clean {
            let (r, changed) = self.run_reseed_net(FIXPOINT_ITERS);
            if changed {
                self.note_reseed_recovered();
            } else if matches!(r, HyperResult::Unsat) {
                self.note_reseed_clash_only();
            }
            if self.reseed_needs_retry(r) {
                self.reseed_interval = 1;
                self.reseed_skip_left = 0;
            }
            match r {
                HyperResult::Unsat => return HyperResult::Unsat,
                HyperResult::Stalled => return HyperResult::Stalled,
                HyperResult::Sat => {}
            }
            // Re-examine the frame whether or not anything visibly changed: the
            // re-seed can add constraints no fingerprint component tracks (a
            // `≤n` head lands in `at_most`, with no label, edge or event), and the
            // open checks above are what read them. Deciding by the fingerprint
            // was a completeness hole in review. The re-entered frame skips both
            // re-seed points, so this costs one pass of the read-only checks.
            self.leaf_net_fresh = true;
            return self.solve(depth);
        }
        // #480 leaf rule: no `Sat` while a generating clause is parked. A parked
        // clause's node awaits an open nominal disjunction, which the scan above
        // would have branched on; reaching here with one means the predicate and the
        // scan disagree. Fall back to #465 B's order for the rest of this decide
        // (sticky, so a re-seed cannot park it again), let every parked clause fire,
        // and examine the frame again with both nets running as usual. This happens
        // at most once per decide.
        if !self.parked.is_empty() {
            debug_assert_eq!(
                self.stats.park_leaf_fallback, 0,
                "#480: the leaf fell back twice in one decide (`park_disabled` must stop parking)"
            );
            self.park_disabled = true;
            self.stats.park_leaf_fallback += 1;
            // #570: the same recompute as the not-allowed drain in
            // `next_deferred_gen` (pinned by `a_parked_nominal_generator_comes_out_first`);
            // this copy is reachable only from a full search leaf, which no unit test builds.
            while let Some((ci, n)) = self.parked.pop_front() {
                let priority = self.gen_priority(ci, n);
                self.pending_gen.push(ci, n, priority);
            }
            return self.solve(depth);
        }
        debug_assert!(
            self.parked.is_empty() && self.pending_gen.is_empty(),
            "#480: `Sat` with a deferred or parked generating clause left"
        );
        if !self.skip_parent_rechecks
            && !self.nn_guard
            && !self.refire_all
            && !self.blocked_gen.is_empty()
        {
            let Ok(retry) = self.recheck_parent_skips() else {
                return HyperResult::Stalled;
            };
            *woke = retry;
        }
        if !*woke && self.equal_only.is_some() {
            *woke = self.repair_blocks();
        }
        HyperResult::Sat
    }

    fn track_depth(&mut self, depth: usize) {
        let level = u32::try_from(self.init_depth - depth + 1).unwrap_or(u32::MAX);
        if level > self.stats.max_branch_depth {
            self.stats.max_branch_depth = level;
        }
        // Keep the per-clash depth current so `record_clash` reports the
        // decision level active when the clash fires, not the run's peak.
        self.current_branch_level = level;
    }

    /// Snapshot the mutable graph state for branch save/restore: the
    /// nodes, the merge union-find, the `≠` relation, and (when
    /// double-blocking is on) the parent-role partition index. All
    /// revert on a failed branch.
    fn save(&mut self) -> Snapshot {
        // Only `horn_fixpoint` fills the deferred-generation queue (through
        // `process_event`), and it returns `Sat` only once the queue is empty; both
        // `save` sites run after a `Sat` fixpoint (#465 B).
        debug_assert!(
            self.pending_gen.is_empty(),
            "#465 B: a branch saved with deferred generating clauses"
        );
        self.stats.node_clones += 1;
        // Settle `nn_possible` before saving it: a snapshot holding `None` would
        // put `None` back on every restore, and each branch would rescan every node.
        let nn_possible = if self.nn_guard {
            Some(self.nn_possible_now())
        } else {
            self.nn_possible
        };
        Snapshot {
            parent_refused_mark: self.parent_refused_at.get_mut().mark(),
            nodes: self.nodes.snapshot(self.cow_nodes),
            representative: self.representative.clone(),
            neq: self.neq.clone(),
            block_index: self.block_index.clone(),
            nn_holders: if self.nn_undo_log {
                None
            } else {
                self.nn_holders.clone()
            },
            nn_log_len: self.nn_log.len(),
            label_index_log_len: self
                .label_index
                .as_ref()
                .map(|_| self.label_index_log.len()),
            nn_possible,
            origin: self.snapshot_origin.clone(),
            worklist: if self.incremental_fixpoint {
                self.worklist.clone()
            } else {
                Vec::new()
            },
            // Empty here (asserted above); carried anyway, like `worklist`.
            pending_gen: if self.incremental_fixpoint {
                self.pending_gen.clone()
            } else {
                PendingGen::default()
            },
            // #480: may be non-empty: a parked clause waits for the branch this
            // save precedes.
            parked: if self.incremental_fixpoint {
                self.parked.clone()
            } else {
                PendingGen::default()
            },
        }
    }

    fn restore(&mut self, saved: Snapshot) {
        self.nodes = saved.nodes;
        let nodes = &self.nodes;
        self.parent_refused_at
            .get_mut()
            .undo_to(saved.parent_refused_mark, |n| {
                (n.index() < nodes.len()).then(|| nodes[n.index()].labels.len())
            });
        // #613 part B: the memo names a state this restore abandons.
        self.block_memo = None;
        // #613 B4: take the abandoned branch's label-index entries back out (labels
        // only grow along a branch, so each one is absent in the restored state).
        if let Some(keep) = saved.label_index_log_len {
            if let Some(ix) = self.label_index.as_mut() {
                while self.label_index_log.len() > keep {
                    let (c, i) = self.label_index_log.pop().expect("len checked");
                    if let Some(list) = ix.get_mut(&c)
                        && let Ok(pos) = list.binary_search(&i)
                    {
                        list.remove(pos);
                    }
                }
            }
        } else {
            self.label_index = None;
            self.label_index_log.clear();
        }
        self.representative = saved.representative;
        self.neq = saved.neq;
        self.block_index = saved.block_index;
        if self.nn_undo_log {
            // Pop the holders the abandoned branch added. An index first built
            // inside that branch is kept: labels only grow along a branch, so
            // its build-time lists are a superset of the restored holders, and
            // the lookup filters by the current labels exactly as the scan does.
            // That spares the rebuild scan in the next branch.
            if let Some(holders) = self.nn_holders.as_mut() {
                while self.nn_log.len() > saved.nn_log_len {
                    let k = self.nn_log.pop().expect("len checked");
                    holders[k as usize].pop();
                }
            }
        } else {
            self.nn_holders = saved.nn_holders;
        }
        self.snapshot_origin = saved.origin;
        self.nn_possible = saved.nn_possible;
        if self.incremental_fixpoint {
            self.worklist = saved.worklist;
            self.pending_gen = saved.pending_gen;
            self.parked = saved.parked;
        } else {
            // The next pass re-seeds; an entry of the abandoned branch may
            // name a node that no longer exists.
            self.pending_gen.clear();
            self.parked.clear();
        }
        // #480: an entry kept from the abandoned branch would name a node past
        // the restored graph.
        debug_assert!(
            self.parked
                .iter()
                .all(|&(_, n)| n.index() < self.nodes.len()),
            "#480: a parked clause names a node the restored graph does not have"
        );
        self.stats.restores += 1;
    }

    /// Find an *open* disjunctive clause: one whose body matches at
    /// some node-binding and **none** of whose head disjuncts is
    /// already satisfied there. A clause with a satisfied disjunct is
    /// not a branch point — skipping it avoids redundant branching.
    /// TAUTOLOGY-SKIP (opt-in): true iff clause `ci`'s head is exactly two `Class`
    /// atoms forming a registered complement pair (`tautology_pairs`). Skipping it is
    /// NOT complete (#666): for `b ≡ ¬a` the clause is `⊤ → a ∨ b`, the only encoding of
    /// `¬a ⊑ b`. Reads the head classes only, not their variables or the body.
    fn is_tautology_clause(&self, ci: usize) -> bool {
        let Some(pairs) = &self.tautology_pairs else {
            return false;
        };
        let head = &self.clause(ci).head;
        head.len() == 2
            && matches!((&head[0], &head[1]),
                (Atom::Class(a, _), Atom::Class(b, _)) if pairs.contains(&(a.index(), b.index())))
    }

    // #754: wide graphs can revisit the same blocked nodes on every
    // disjunction branch. A positive proof lets us skip even matching
    // their disjunctions. Never reuse a negative result here. Ranking
    // runs outside the fixpoint and re-fire churn windows, so the count
    // of rejected candidates before a valid witness is immaterial.
    fn still_blocked_for_ranking(&mut self, n: HNode, counted: &mut Vec<Option<bool>>) -> bool {
        if !self.equal_parent_labels || !self.block_witness_on || !self.double_blocking {
            return false;
        }
        let Some(&m) = self.block_witness.get(n.index()) else {
            return false;
        };
        if m == u32::MAX {
            return false;
        }
        self.nodes.sync();
        let m = HNode(m);
        if self.witness_still_blocks(n, m, self.nodes.hdr(n.index()).order)
            && !(self.nominal_guard && self.resolve(n) == n && self.node_has_visible_nominal(m))
        {
            // The graph is fixed for this scan. Multiple children can
            // share the same witness, even when nominal counting is live.
            if self.nn_guard && self.nn_possible_now() {
                counted.resize(self.nodes.len(), None);
                if *counted[m.index()].get_or_insert_with(|| self.nn_counted(m)) {
                    return false;
                }
            }
            self.stats.block_witness_hits += 1;
            return true;
        }
        false
    }

    fn find_open_disjunction(&mut self) -> Option<(usize, HNode, Binding)> {
        if self.mrv_ordering {
            // ((viable, live), candidate)
            type Ranked = ((usize, usize), (usize, HNode, Binding));
            let mut best: Option<Ranked> = None;
            // #613 part B (B1): with the lazy check, a node's blocking is asked only
            // when it has an open candidate, just before the first one is ranked, so
            // a blocked node still contributes nothing.
            let lazy = self.block_lazy_check;
            // Owned, so the lazy `is_blocked` (`&mut self`) can run inside the scan.
            let extra_nonhorn = self.extra_indexes.nonhorn.clone();
            let mut counted = Vec::new();
            'node: for idx in 0..self.nodes.len() {
                if self.open_scan_deadline_passed(idx) {
                    return None;
                }
                let node = HNode(u32::try_from(idx).expect("fits u32"));
                if lazy && self.still_blocked_for_ranking(node, &mut counted) {
                    continue;
                }
                if !lazy && self.is_blocked(node) {
                    continue;
                }
                let mut node_blocked: Option<bool> = None;
                // Restricted scan: only the disjunctive clauses, skipping any
                // whose X-anchor class is absent from this node's label (it would
                // `match_body`-empty anyway — so no open ⊔ is missed; termination-
                // preserving). The list is ascending clause-id, so the MRV
                // first-found tie-break is identical to the old full scan.
                // Per-pair extras chain AFTER the base list: their ids are all
                // ≥ base_len and ascending, so the combined scan order equals
                // the full-rebuild scan order.
                let nonhorn = std::sync::Arc::clone(&self.indexes);
                for &(ci, anchor) in nonhorn.nonhorn.iter().chain(extra_nonhorn.iter()) {
                    if let Some(a) = anchor
                        && !self.nodes[node.index()].has(a)
                    {
                        continue;
                    }
                    if self.is_tautology_clause(ci) {
                        continue;
                    }
                    let Some(bindings) = self.match_body(ci, node) else {
                        continue;
                    };
                    for binding in bindings {
                        if self.any_head_satisfied(ci, node, &binding) {
                            continue;
                        }
                        if lazy {
                            let blocked = if let Some(b) = node_blocked {
                                b
                            } else {
                                let b = self.is_blocked(node);
                                node_blocked = Some(b);
                                b
                            };
                            if blocked {
                                continue 'node;
                            }
                        }
                        // No head is satisfied, so every disjunct is live.
                        let live = self.clause(ci).head.len();
                        let mut viable = live;
                        if self.mrv_refuted {
                            // Count viable disjuncts. The count so far is a lower bound
                            // on the final one, and every adjustment below only raises
                            // it, so once `(so_far, live)` is not strictly below the best
                            // key this candidate cannot win (ties keep the first found)
                            // and its remaining refutation checks are skipped (#371).
                            viable = 0;
                            let mut generating_only = true;
                            let mut beaten = false;
                            for k in 0..live {
                                if best.as_ref().is_some_and(|(b, _)| (viable, live) >= *b) {
                                    beaten = true;
                                    break;
                                }
                                if self.mrv_disjunct_refuted(ci, k, node, &binding) {
                                    continue;
                                }
                                viable += 1;
                                if !matches!(
                                    self.clause(ci).head[k],
                                    Atom::Exists(..) | Atom::AtLeast(..)
                                ) {
                                    generating_only = false;
                                }
                            }
                            if beaten {
                                self.stats.mrv_bail_skips += 1;
                                continue;
                            }
                            // #371: a disjunction left only with generating disjuncts
                            // forces a successor, not a clash. Promoting it past the
                            // best candidate at an earlier node walked `ore_ont_7610`
                            // across ~240 nodes to the depth cap. So it keeps the
                            // viable-first rank only against a best at its own node.
                            // The scan is in node order, so a best at another node is
                            // at an earlier one. The best can itself have moved to a
                            // later node (a class survivor there, scanned earlier at that
                            // node, beat it); a generating-only disjunction scanned after
                            // it then competes with it on the viable-first rank. One
                            // scanned before the survivor is still demoted, so the rank
                            // depends on clause order within a node (a heuristic; the
                            // choice affects only cost, never a verdict).
                            if self.mrv_gen_local
                                && viable > 0
                                && generating_only
                                && best.as_ref().is_some_and(|(_, (_, bn, _))| *bn != node)
                            {
                                viable = live;
                            }
                        }
                        // Lexicographic (viable, live); with `mrv_refuted` off
                        // `viable == live`, which is the old key exactly.
                        let key = (viable, live);
                        let better = match &best {
                            None => true,
                            Some((b, _)) => key < *b,
                        };
                        if better {
                            best = Some((key, (ci, node, binding)));
                        }
                    }
                }
            }
            return best.map(|(_, cand)| cand);
        }
        'node: for idx in 0..self.nodes.len() {
            if self.open_scan_deadline_passed(idx) {
                return None;
            }
            let node = HNode(u32::try_from(idx).expect("fits u32"));
            // A directly-blocked node gets NO rule applied — including the ⊔
            // rule. Generation (∃/≥n) already skips blocked nodes
            // (`apply_exists` / `generate_at_least`), but the disjunction rule
            // did not: applying ⊔ to a blocked node mutated its label, could
            // *unblock* it, and resumed generation — defeating blocking's
            // termination guarantee. On disjunction-heavy SROIQ (ore-15672,
            // sio, ore-10908, alehif) this drove the search to arbitrary depth
            // without ever finding the (existing, finite) model: depth 256→32768
            // all Stalled, ~115k all-clashing branches on a *satisfiable* class.
            // Sound under the established (double-)pair-blocking unravelling: a
            // directly-blocked `n` (blocker `m`, L(n)⊆L(m)) realises its model
            // via `m`'s expansion, and `m` — being unblocked — has its own ⊔
            // applied here, so skipping `n`'s ⊔ drops no clash. Skipping rule
            // applications can only *remove* clashes, never add one ⟹ FP=0 by
            // construction; corpus closure stays byte-identical to the
            // Konclude∩HermiT oracle (FP=0/MISSED=0) across every fixture, and
            // the disjunctive-`Unsat` path still proves subsumptions with
            // blocking live (`blocked_disjunction_soundness` canary). Scope: the
            // same `is_blocked` predicate already gates generation
            // (`apply_exists`/`generate_at_least`) in BOTH blocking modes, so
            // extending it to ⊔ is no more unsound than that existing gating;
            // the default double-blocking mode is the corpus-validated one.
            // #613 part B (B1): as in the MRV branch, asked lazily.
            let lazy = self.block_lazy_check;
            if !lazy && self.is_blocked(node) {
                continue;
            }
            for ci in 0..self.num_clauses() {
                if self.clause(ci).is_horn() {
                    continue;
                }
                if self.is_tautology_clause(ci) {
                    continue;
                }
                let Some(bindings) = self.match_body(ci, node) else {
                    continue;
                };
                for binding in bindings {
                    if !self.any_head_satisfied(ci, node, &binding) {
                        if lazy && self.is_blocked(node) {
                            continue 'node;
                        }
                        return Some((ci, node, binding));
                    }
                }
            }
        }
        None
    }

    /// #355: head atom `k` of clause `ci` would clash on assertion at this binding,
    /// read off the current graph. It is ONLY an ordering key for MRV, never a prune,
    /// so a wrong answer costs search time, not a verdict. Three cheap cases:
    /// * `Class(c, v)`: `v` already carries a class `pair_disjoint` with `c`, or `c`
    ///   is excluded there (the semantic-branching dead-disjunct test);
    /// * `AtLeast(r, q, n, v)`: `v` has a `≤m` on `r` with `m < n` and the same
    ///   qualifier, or an unqualified one;
    /// * `AtMost(r, q, 0, v)`: `v` already has a matching `r`-successor.
    ///
    /// Read on both the raw node and its union-find survivor, as
    /// [`Self::head_atom_satisfied`] does, since heads land on either.
    fn mrv_disjunct_refuted(&self, ci: usize, k: usize, xnode: HNode, binding: &Binding) -> bool {
        let atom = self.clause(ci).head[k];
        let (Atom::Class(_, var) | Atom::AtLeast(_, _, _, var) | Atom::AtMost(_, _, _, var)) = atom
        else {
            return false;
        };
        let Some(t0) = resolve_var(var, xnode, binding) else {
            return false;
        };
        let t1 = self.resolve(t0);
        let on = |t: HNode| -> bool {
            let n = &self.nodes[t.index()];
            match atom {
                Atom::Class(c, _) => {
                    let ci = c.index();
                    n.is_excluded(c).is_some()
                        || self
                            .disjoint_pairs
                            .partners(ci)
                            .iter()
                            .any(|&e| n.has(ClassId::new(e)))
                        || self.extra_indexes.disjoint_pairs.iter().any(|&(lo, hi)| {
                            (lo == ci && n.has(ClassId::new(hi)))
                                || (hi == ci && n.has(ClassId::new(lo)))
                        })
                        || self
                            .values_for(ci)
                            .is_some_and(|v| v.first_partner(c, &n.labels).is_some())
                }
                Atom::AtLeast(r, q, need, _) => n
                    .at_most
                    .iter()
                    .any(|&(r2, q2, m)| r2 == r && m < need && (q2.is_none() || q2 == q)),
                // A live `≤0 r.q` is unsatisfied, i.e. has a matching successor on the
                // raw node (`head_atom_satisfied_on`), so it is always refuted.
                Atom::AtMost(_, _, 0, _) => true,
                _ => false,
            }
        };
        on(t0) || (t1 != t0 && on(t1))
    }

    /// True iff some head disjunct of clause `ci` already holds at
    /// the given binding (class label present, or `∃` witness found).
    /// True iff head atom `k` of clause `ci` is already satisfied at the given binding.
    /// Extracted from [`Self::any_head_satisfied`] to allow per-atom inspection (e.g.
    /// counting live disjuncts for MRV ordering in Task 2).
    fn head_atom_satisfied(&self, ci: usize, k: usize, xnode: HNode, binding: &Binding) -> bool {
        // A disjunct asserted at a node that a `≤1` merge has folded does not
        // always land where it was asserted: `add_label` resolves through the
        // union-find and writes the SURVIVOR, while `fire_exists` and the `≤n`
        // head write the raw (ghost) node. `find_open_disjunction` still scans
        // ghosts, so a read on only one of the two leaves the `⊔` permanently
        // open for the other kind of head, and the search re-picks the same
        // disjunction at every level until the depth cap, returning `Stalled`
        // on a satisfiable class (#139: all 350 label-cache stalls were the
        // label case). So a disjunct counts as satisfied if it holds on the raw
        // node OR on its representative. A superset of either read alone, so it
        // can only remove `⊔` branch points, never add a clash. Identity when
        // `inverse_func_merge` is off.
        self.head_atom_satisfied_on(ci, k, xnode, binding, false)
            || (self.inverse_func_merge && self.head_atom_satisfied_on(ci, k, xnode, binding, true))
    }

    /// [`Self::head_atom_satisfied`] reading every bound node raw
    /// (`resolve_nodes == false`) or through the merge union-find (`true`).
    fn head_atom_satisfied_on(
        &self,
        ci: usize,
        k: usize,
        xnode: HNode,
        binding: &Binding,
        resolve_nodes: bool,
    ) -> bool {
        let resolve = |v: Var| {
            resolve_var(v, xnode, binding).map(|t| if resolve_nodes { self.resolve(t) } else { t })
        };
        let resolve_reads = resolve_nodes;
        match &self.clause(ci).head[k] {
            Atom::Class(c, v) => matches!(resolve(*v), Some(t) if self.nodes[t.index()].has(*c)),
            Atom::Exists(role, cls, v) => matches!(resolve(*v), Some(src) if
            self.nodes[src.index()].edges.iter().any(|(er, t)| {
                let t = if resolve_reads { self.resolve(*t) } else { *t };
                role_matches(*er, *role, self.sub_roles.as_ref()) && self.nodes[t.index()].has(*cls)
            })),
            Atom::AtMost(role, qual, n, v) => matches!(resolve(*v), Some(src) if
                self.nodes[src.index()].at_most.contains(&(*role, *qual, *n))
                || self.distinct_role_succ(src, *role, *qual).len() <= *n as usize),
            // `≥n` holds once `n` distinct qualified neighbours exist — the same
            // count `generate_at_least`'s guard uses to decline, so a picked
            // `≥n` disjunct it declines no longer leaves the `⊔` open (#190).
            // Inverse roles count predecessors as well as generated
            // `R⁻`-children (`distinct_role_succ`). Re-evaluated on every scan, so a later `≤n` merge that
            // lowers the count reopens the clause.
            Atom::AtLeast(role, qual, n, v) => matches!(resolve(*v), Some(src) if
                self.distinct_role_succ(src, *role, *qual).len() >= *n as usize),
            Atom::Equal(..) | Atom::Role(..) => false,
        }
    }

    /// True iff some head disjunct of clause `ci` already holds at
    /// the given binding (class label present, or `∃` witness found).
    fn any_head_satisfied(&self, ci: usize, xnode: HNode, binding: &Binding) -> bool {
        (0..self.clause(ci).head.len()).any(|k| self.head_atom_satisfied(ci, k, xnode, binding))
    }

    /// SOUND, branch-free EL `∃`-composition over the already-built `sat`
    /// graph: for each defined body `D ≡ ⊓atoms ⊓ ⊓∃(rⱼ,Cⱼ)`, derive `D` at the
    /// root iff every `atom` labels the (resolved) root AND every `(rⱼ,Cⱼ)` has
    /// a resolved `rⱼ`-successor carrying `Cⱼ`. Returns the entailed names.
    ///
    /// **Load-bearing soundness gate — the whole FP-safety argument:** returns
    /// `vec![]` unless the run is branch-free (`branches_taken == 0`). A
    /// branch-free run made no decisions, so its least Horn model *is* the
    /// canonical model and every label/edge carries `DepSet::EMPTY` — a genuine
    /// entailment (design §2a). If the run branched, a label/edge may be
    /// branch-relative (true only in the chosen disjunct), so the composition
    /// would be unsound; refuse to fire.
    ///
    /// Zero tableau/wedge/search calls — a pure structural scan reusing
    /// [`Self::resolve`] (union-find) + [`Self::distinct_role_succ`] (which
    /// honours the role hierarchy and, under `inverse_func_merge`, scans `preds`
    /// so a merged survivor is found). Candidate enumeration scans ALL `bodies`:
    /// the `genus` index omits atom-less bodies (a known Task-1 gap), and every
    /// `∃`-bearing body must be considered, so correctness beats the genus
    /// optimization here; `genus` is reserved for a future pruning pass.
    ///
    /// See `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md`
    /// §1.2 / §2.
    #[must_use]
    pub fn backfold_derived(
        &self,
        root: HNode,
        bodies: &[DefinedBody],
        genus: &HashMap<ClassId, Vec<usize>>,
    ) -> Vec<ClassId> {
        // The load-bearing soundness gate: only a branch-free run yields the
        // least (canonical) Horn model, where every derivation is entailed.
        if self.stats.branches_taken != 0 || self.completed {
            return Vec::new();
        }
        let _ = genus; // reserved (see doc): v1 scans all bodies for correctness.
        let x = self.resolve(root);
        let node = &self.nodes[x.index()];
        let mut derived = Vec::new();
        for body in bodies {
            // Every atomic conjunct must label the root.
            if !body.atoms.iter().all(|&a| node.has(a)) {
                continue;
            }
            // Every ∃-conjunct must have a resolved role-successor carrying its
            // (literal) named filler — no closure widening in v1.
            if body
                .exists
                .iter()
                .all(|&(r, c)| !self.distinct_role_succ(x, r, Some(c)).is_empty())
            {
                derived.push(body.name);
            }
        }
        derived
    }

    /// The *distinct* (representative-resolved) `role`-successors of
    /// `node`, filtered by the optional class qualifier.
    fn distinct_role_succ(&self, node: HNode, role: Role, qual: Option<ClassId>) -> Vec<HNode> {
        let hier = self.sub_roles.as_ref();
        let mut seen: Vec<HNode> = Vec::new();
        for (er, t) in &self.nodes[node.index()].edges {
            if !role_matches(*er, role, hier) {
                continue;
            }
            let rt = self.resolve(*t);
            if let Some(q) = qual
                && !self.nodes[rt.index()].has(q)
            {
                continue;
            }
            if !seen.contains(&rt) {
                seen.push(rt);
            }
        }
        if self.inverse_func_merge {
            for (er, s) in &self.nodes[node.index()].preds {
                if !role_matches(er.flip(), role, hier) {
                    continue;
                }
                let rs = self.resolve(*s);
                if let Some(q) = qual
                    && !self.nodes[rs.index()].has(q)
                {
                    continue;
                }
                if !seen.contains(&rs) {
                    seen.push(rs);
                }
            }
        }
        seen
    }

    /// The `(role, qual)` keys of `node`'s active `≤1`/functional constraints
    /// that an edge on `edge_role` can now violate — the `n == 1` entries of
    /// `node.at_most` whose role is a super-role of `edge_role` (so the edge
    /// counts toward the bound). Used to trigger [`Self::enforce_at_most_one`]
    /// from an `Event::Edge`. Only the constraint's OWN role/qualifier is
    /// returned (the counting must use it, not the possibly-narrower edge role).
    fn at_most_ones(&self, node: HNode, edge_role: Role) -> SmallVec<[(Role, Option<ClassId>); 2]> {
        let hier = self.sub_roles.as_ref();
        self.nodes[self.resolve(node).index()]
            .at_most
            .iter()
            .filter(|&&(cr, _, n)| n == 1 && role_matches(edge_role, cr, hier))
            .map(|&(cr, q, _)| (cr, q))
            .collect()
    }

    /// The `(role, qual)` keys of `node`'s active QUALIFIED `≤1` constraints
    /// that a neighbour newly labelled `c` can now violate.
    ///
    /// Companion to [`Self::at_most_ones`], which triggers off an `Event::Edge`.
    /// An edge trigger alone is not enough for a QUALIFIED bound: `≤1 r.C`
    /// counts only the `r`-successors carrying `C`, and the label can arrive
    /// *after* the edge, at which point the successor set grows with no
    /// `Event::Edge` to notice. That was #137 — the missing label trigger let a
    /// genuine `≤1` violation survive the incremental drain and reach
    /// `find_open_at_most`, which asserts it cannot.
    fn at_most_ones_qualified(
        &self,
        node: HNode,
        edge_role: Role,
        c: ClassId,
    ) -> SmallVec<[(Role, Option<ClassId>); 2]> {
        let hier = self.sub_roles.as_ref();
        self.nodes[self.resolve(node).index()]
            .at_most
            .iter()
            .filter(|&&(cr, q, n)| n == 1 && q == Some(c) && role_matches(edge_role, cr, hier))
            .map(|&(cr, q, _)| (cr, q))
            .collect()
    }

    /// Fire a deterministic `≤1`/functional merge for the `(role, qual)`
    /// constraint at `node`, INCREMENTALLY inside the Horn fixpoint — mirroring
    /// [`Self::apply_nn_rule`] (nominals). A `≤1` is deterministic: two
    /// (representative-resolved) matching successors are entailed equal, so
    /// merge the extras into the survivor via [`Self::merge_with_cause`] — no
    /// `save`/`restore`, no `solve` recursion; the merge re-queues the
    /// survivor's edge/label events so the cascade runs to a proper fixpoint
    /// within the single `horn_fixpoint` call.
    ///
    /// Survivor = the older/lower-index node (`min`), keeping root/ancestors as
    /// survivors. Merge-causation dep-set is CONSERVATIVE — `card_clash_deps`
    /// (a sound over-approximation, `DepSet::ALL` under any untracked-provenance
    /// fallback), never a narrow "births ∪ level" union, which would risk an
    /// unsound backjump on non-Horn inputs (advisor §6).
    ///
    /// Returns [`FireOutcome::Clash`] if a merge clashes (the successors are
    /// `≠`-forced ⇒ the `≤1` is unsatisfiable — the same verdict
    /// `forced_distinct_exceeds` gives, reached incrementally), else
    /// [`FireOutcome::NoChange`]. A no-op unless [`Self::inverse_func_merge`].
    fn enforce_at_most_one(
        &mut self,
        node: HNode,
        role: Role,
        qual: Option<ClassId>,
    ) -> FireOutcome {
        if !self.inverse_func_merge {
            return FireOutcome::NoChange;
        }
        let node = self.resolve(node);
        let succs = self.distinct_role_succ(node, role, qual);
        if succs.len() < 2 {
            return FireOutcome::NoChange;
        }
        // Conservative merge-causation dep (advisor §6): `card_clash_deps` is a
        // sound over-approx and collapses to `DepSet::ALL` under any
        // untracked-provenance fallback (incl. the inverse-pred successor, which
        // is not `parent`-generated). Widening deps only ever reduces
        // backjumping ⇒ sound; moot for galen (Horn, no decisions).
        let cause = self.card_clash_deps(node, &succs);
        let head = *succs.iter().min().expect("succs.len() >= 2");
        for &other in &succs {
            if other == head {
                continue;
            }
            // merge_with_cause resolves its args, so a successor already folded
            // by an earlier iteration is a no-op (s_i == s_j ⇒ false).
            if self.merge_with_cause(head, other, cause) {
                return FireOutcome::Clash;
            }
        }
        FireOutcome::NoChange
    }

    /// Whether merging `a` and `b` would necessarily clash because they
    /// carry disjoint labels (`∃ ca ∈ L(a), cb ∈ L(b) : ca ⊓ cb ⊑ ⊥`).
    /// Labels are resolved through the merge union-find.
    fn labels_disjoint(&self, a: HNode, b: HNode) -> bool {
        if self.no_disjoint_pairs() {
            return false;
        }
        let la = &self.nodes[self.resolve(a).index()].labels;
        let lb = &self.nodes[self.resolve(b).index()].labels;
        for &ca in la {
            for &cb in lb {
                if ca == cb {
                    continue;
                }
                let (lo, hi) = (ca.index().min(cb.index()), ca.index().max(cb.index()));
                if self.pair_disjoint(lo, hi) {
                    return true;
                }
            }
        }
        false
    }

    /// Whether `a` and `b` can never be merged: either `≠`-forced, or
    /// carrying disjoint labels. Both make the `≤n` merge of the pair a
    /// clash, so such a pair is a "forced-distinct" edge.
    fn must_be_distinct(&self, a: HNode, b: HNode) -> bool {
        self.are_neq(a, b) || self.labels_disjoint(a, b)
    }

    /// Sound lower bound on the number of pairwise-must-distinct (hence
    /// unmergeable) successors among `succs`: `true` iff a clique of size
    /// `> n` exists, in which case the `≤n` is violated with no possible
    /// merge → a clash certificate. Greedy: finding *a* clique past `n`
    /// suffices; missing the maximum one just falls through to the merge
    /// loop (still sound).
    fn forced_distinct_exceeds(&self, succs: &[HNode], n: u32) -> bool {
        let mut clique: Vec<HNode> = Vec::new();
        for &s in succs {
            if clique.iter().all(|&c| self.must_be_distinct(c, s)) {
                clique.push(s);
                if clique.len() > n as usize {
                    return true;
                }
            }
        }
        false
    }

    /// Satisfy a violated `≤n` (`succs.len() > n`) by enumerating every
    /// partition of `succs` into at most `n` mutually-mergeable blocks
    /// (restricted-growth order, so each partition is generated exactly
    /// once), merging the partition, and recursing. Returns `Sat` on the
    /// first partition that completes a model (state kept), `Stalled` if
    /// some partition hit the depth bound and none succeeded, else `Unsat`
    /// with conservative `DepSet::ALL` deps. This site keeps `DepSet::ALL`
    /// (NOT the `card_clash_deps` over-approx): partition-exhaustion Unsat can
    /// depend on decisions reached by the deeper `solve(depth-1)` / inverse
    /// back-propagation that the local `succs`/`parent` dep set need not cover,
    /// so narrowing here is not provably sound. See `card_clash_deps`.
    fn solve_at_most(
        &mut self,
        node: HNode,
        succs: &[HNode],
        n: usize,
        depth: usize,
    ) -> HyperResult {
        let mut groups: Vec<Vec<HNode>> = Vec::with_capacity(n);
        let mut any_stalled = false;
        // Probe-only accumulator: union of the child (partition) clash deps, the
        // "deeper failures" Hole A said `card_clash_deps(node,succs)` omits.
        let mut child_acc = DepSet::EMPTY;
        if let Some(sat) = self.partition_rec(
            succs,
            0,
            &mut groups,
            n,
            depth,
            &mut any_stalled,
            &mut child_acc,
        ) {
            // `Sat`: completed model kept (no restore). `Stalled`: the deadline
            // cut the enumeration (#569); every branch was already restored.
            return sat;
        }
        if any_stalled {
            return HyperResult::Stalled;
        }
        self.clash_deps = DepSet::ALL;
        // GO/NO-GO PROBE (read-only, verdict-preserving): compute the candidate
        // narrowing dep `card_clash_deps(node,succs) ∪ ⋃child_clash_deps` and
        // record whether it is bounded (sub-`ALL`). Real `clash_deps` stays `ALL`
        // above ⇒ behaviour byte-identical. `card_clash_deps` returns `ALL` unless
        // `precise_card_deps` is on (enabled on the classify/probe path).
        if self.at_most_exhaust_probe {
            let local = self.card_clash_deps(node, succs);
            let candidate = local.union(child_acc);
            self.stats.at_most_exhaust_total += 1;
            if local.overflow {
                // Attribute the local `ALL` to the first `card_clash_deps` guard
                // that would trip (same order as the helper). Read-only mirror.
                let p = self.resolve(node);
                let neq_only = {
                    let mut hit = false;
                    'pairs: for (i, &a) in succs.iter().enumerate() {
                        for &b in &succs[i + 1..] {
                            if self.are_neq(a, b) && !self.labels_disjoint(a, b) {
                                hit = true;
                                break 'pairs;
                            }
                        }
                    }
                    hit
                };
                if self.nodes[p.index()].at_most_tainted {
                    self.stats.at_most_exhaust_guard_taint += 1;
                } else if succs
                    .iter()
                    .any(|&s| self.nodes[s.index()].parent != Some(p))
                {
                    self.stats.at_most_exhaust_guard_ownsucc += 1;
                } else if neq_only {
                    // ≥n successors pairwise `≠`-forced but NOT disjoint-labelled
                    // (e.g. `≥2 R.C` → two same-labelled C-successors): the `≠`
                    // provenance is untracked ⇒ conservative `ALL`.
                    self.stats.at_most_exhaust_guard_neq += 1;
                } else {
                    // No guard tripped ⇒ `over` itself overflowed (a component
                    // birth/at_most/label dep is already `ALL`, e.g. a decision
                    // level ≥128 exceeding the 128-bit `DepSet`).
                    self.stats.at_most_exhaust_guard_over += 1;
                }
            } else {
                self.stats.at_most_exhaust_local_bounded += 1;
            }
            if !candidate.overflow {
                self.stats.at_most_exhaust_bounded += 1;
                self.stats.at_most_exhaust_popcount_sum += u64::from(candidate.bits.count_ones());
            }
            // `≠`-provenance probe: optimistic candidate bypassing the `≠`-guard.
            let opt = self
                .card_clash_over_ignore_neq(node, succs)
                .union(child_acc);
            if !opt.overflow {
                self.stats.at_most_exhaust_opt_bounded += 1;
                self.stats.at_most_exhaust_opt_popsum += u64::from(opt.bits.count_ones());
                self.stats.at_most_exhaust_opt_level_sum += u64::from(self.current_branch_level);
            }
        }
        // Shadow: record the partition-exhaustion clash. This is a genuinely
        // structural ALL (exhausted all partitions) — not a taint artifact.
        // Use ALL for both real and shadow so Task-2 analysis sees "genuine
        // structural ALL" (real=ALL, shadow=ALL) vs "taint-ALL" (real=ALL,
        // shadow=precise). Writing EMPTY would falsely look like "full recovery".
        if self.shadow_dep_probe {
            // No specific clashing node — use the first succ if available, else node 0.
            let clash_node = succs.first().copied().unwrap_or(HNode(0));
            self.record_clash(DepSet::ALL, DepSet::ALL, clash_node);
        }
        HyperResult::Unsat
    }

    /// Recursive restricted-growth enumeration backing [`Self::solve_at_most`].
    /// Assigns `succs[idx]` to each existing block it is mergeable with
    /// (no `must_be_distinct` member), or opens a new block while under
    /// the `n` cap. At a complete assignment it merges each block into its
    /// first member and recurses via [`Self::solve`]. Returns `Some(Sat)`
    /// to short-circuit the whole enumeration (model found, state kept);
    /// `Some(Stalled)` once the deadline has passed (#569: the enumeration is
    /// exponential and must stop itself; nothing is kept), or, in a decide with
    /// no deadline, at the first `Stalled` leaf (#580); `None` to keep
    /// enumerating (sets `*any_stalled` on a depth-bound hit). Every branch
    /// is restored before the next partition.
    #[allow(
        clippy::too_many_arguments,
        reason = "recursive restricted-growth enumeration; the read-only probe accumulator \
                  (`child_acc`) is threaded alongside the existing search params"
    )]
    fn partition_rec(
        &mut self,
        succs: &[HNode],
        idx: usize,
        groups: &mut Vec<Vec<HNode>>,
        n: usize,
        depth: usize,
        any_stalled: &mut bool,
        child_acc: &mut DepSet,
    ) -> Option<HyperResult> {
        // #569: the enumeration itself must read the clock. Past the deadline
        // every leaf's `solve` returns `Stalled` at entry, but the partitions of
        // `succs` into `≤ n` blocks are exponentially many (101 witnesses into
        // ≤100 blocks ran for minutes after a 5 s deadline), so without this the
        // loop below never ends. Stopping returns `Stalled` (never `Sat`), and
        // no state is held here: a leaf restores before it returns, and each
        // caller pops its `groups` push.
        if self.partition_deadline_passed() {
            *any_stalled = true;
            return Some(HyperResult::Stalled);
        }
        if idx == succs.len() {
            // Complete partition (≤ n blocks). Merge each block into its
            // representative, then continue the search one level down.
            let saved = self.save();
            self.stats.branches_taken += 1;
            self.stats.merge_branches += 1;
            let mut clashed = false;
            'blocks: for block in groups.iter() {
                let rep = block[0];
                for &other in &block[1..] {
                    if self.merge(rep, other) {
                        clashed = true; // defensive: pre-pruned by must_be_distinct
                        break 'blocks;
                    }
                }
            }
            if clashed {
                // Probe: the merge itself clashed — its dep is in `self.clash_deps`.
                if self.at_most_exhaust_probe {
                    *child_acc = child_acc.union(self.clash_deps);
                }
            } else {
                match self.solve(depth - 1) {
                    HyperResult::Sat => return Some(HyperResult::Sat),
                    HyperResult::Unsat => {
                        // Probe: accumulate this failed partition's clash dep (the
                        // "deeper failure" dep) BEFORE `restore`. Read-only.
                        if self.at_most_exhaust_probe {
                            *child_acc = child_acc.union(self.clash_deps);
                        }
                    }
                    HyperResult::Stalled => {
                        *any_stalled = true;
                        // #580: with no deadline nothing else ends this loop. A
                        // `Stalled` child already rules out `Unsat` for the whole
                        // enumeration, so the rest could only find a `Sat`; but
                        // a leaf regrows the graph, nested `≤n` enumerations open
                        // under it down to the depth bound, and every level above
                        // a stalled one ran all its partitions (the #569 graph did
                        // not return). Stop here with `Stalled`, never `Sat`; the
                        // enclosing level sees a `Stalled` child and stops too.
                        // With a deadline, #569's probe bounds it instead.
                        if self.partition_stall_stop && self.deadline.is_none() {
                            self.stats.partition_stall_stops += 1;
                            self.restore(saved);
                            return Some(HyperResult::Stalled);
                        }
                    }
                }
            }
            self.restore(saved);
            return None;
        }
        let s = succs[idx];
        for gi in 0..groups.len() {
            // Mergeable with this block iff distinct from no member.
            if groups[gi].iter().all(|&m| !self.must_be_distinct(s, m)) {
                groups[gi].push(s);
                let r =
                    self.partition_rec(succs, idx + 1, groups, n, depth, any_stalled, child_acc);
                groups[gi].pop();
                if r.is_some() {
                    return r;
                }
            }
        }
        if groups.len() < n {
            groups.push(vec![s]);
            let r = self.partition_rec(succs, idx + 1, groups, n, depth, any_stalled, child_acc);
            groups.pop();
            if r.is_some() {
                return r;
            }
        }
        None
    }

    /// #569: the [`Self::partition_rec`] deadline probe, reading the clock once
    /// every [`PARTITION_DEADLINE_STRIDE`] calls. With no deadline it is false and
    /// never reads the clock. Once it has seen the deadline passed it latches, so
    /// the enclosing frames (and any outer `≤n` enumeration) return at once.
    fn partition_deadline_passed(&mut self) -> bool {
        if self.partition_deadline_hit {
            return true;
        }
        let Some(dl) = self.deadline else {
            return false;
        };
        self.partition_steps = self.partition_steps.wrapping_add(1);
        if self
            .partition_steps
            .is_multiple_of(PARTITION_DEADLINE_STRIDE)
            && Instant::now() >= dl
        {
            self.partition_deadline_hit = true;
            self.stats.partition_deadline_cuts += 1;
        }
        self.partition_deadline_hit
    }

    /// Find a node with a violated `≤n` constraint: more distinct
    /// matching `role`-successors than the bound. Returns the
    /// canonical node and its (resolved, distinct) successor list to
    /// branch merges over. Only canonical (un-merged) nodes are checked.
    fn find_open_at_most(&self) -> Option<(HNode, Vec<HNode>, u32)> {
        self.find_at_most_violation::<false>()
    }

    /// During a drain, deterministic merges may still be pending. Only
    /// return a violation then if no merge can repair it.
    fn find_at_most_violation<const CLASH_ONLY: bool>(&self) -> Option<(HNode, Vec<HNode>, u32)> {
        for idx in 0..self.nodes.len() {
            if self.open_scan_deadline_passed(idx) {
                return None;
            }
            let node = HNode(u32::try_from(idx).expect("fits u32"));
            if self.resolve(node) != node {
                continue;
            }
            for &(role, qual, n) in &self.nodes[idx].at_most {
                if !CLASH_ONLY && self.inverse_func_merge && n == 1 {
                    // Deterministic ≤1/functional merges fire incrementally in
                    // `horn_fixpoint` (both the edge and constraint-add
                    // triggers), so no `n == 1` violation should survive to the
                    // branch layer; only genuine nondeterministic `n ≥ 2` does.
                    debug_assert!(
                        self.distinct_role_succ(node, role, qual).len() <= 1,
                        "≤1 violation reached find_open_at_most under inverse_func_merge"
                    );
                    continue;
                }
                let succs = self.distinct_role_succ(node, role, qual);
                if succs.len() > n as usize
                    && (!CLASH_ONLY || self.forced_distinct_exceeds(&succs, n))
                {
                    return Some((node, succs, n));
                }
            }
        }
        None
    }

    /// Merge node `s_j` into `s_i` for the `≤n` rule (H3c): union
    /// `s_j`'s labels (through [`add_label`], so the disjointness clause
    /// fires on incompatible merges), redirect its out-edges, and union
    /// the `≤n`/`≥n`-done constraints. Returns `true` if the merge is a
    /// **clash** because `s_i ≠ s_j` is forced (`HF3a`) — what makes
    /// `≥2 ⊓ ≤1` unsat. First-phase scope: merges happen only among a
    /// root's direct successors, whose sole predecessor is the root
    /// (already linked to `s_i`), so predecessor redirection is
    /// unnecessary.
    fn merge(&mut self, s_i: HNode, s_j: HNode) -> bool {
        self.merge_with_cause(s_i, s_j, DepSet::EMPTY)
    }

    /// As [`Self::merge`], but folds `cause_deps` (the **merge-causation**
    /// dep — why the two nodes coincide) into every label copied from
    /// `s_j` onto the survivor `s_i`. For an NN-merge the causation is the
    /// dep-set of the triggering nominal on both nodes (it carries the
    /// branch decision that placed the shared nominal); without folding
    /// it in, a merge-copied label keeps its original (possibly `EMPTY`)
    /// dep, and a downstream clause that PROPAGATES that label onto
    /// another node (`R(x,y) ∧ L(y) → M(x)`) under-reports its dep ⟹
    /// unsound backjump past the deciding disjunct ⟹ false `Unsat`
    /// (residual (B) — closes it at the source, subsuming the
    /// `nn_tainted` taint which only covered clashes *directly on* the
    /// merged node). Sound: widening deps only ever reduces backjumping.
    /// The `≤n` caller passes `EMPTY` (its clash deps are handled
    /// separately via `card_clash_deps` / `DepSet::ALL`), so classify is
    /// unaffected.
    fn merge_with_cause(&mut self, s_i: HNode, s_j: HNode, cause_deps: DepSet) -> bool {
        // Test-only: `nn_taint_disabled` reproduces the pre-fix engine by
        // dropping the merge-causation dep entirely (so the white-box
        // regression tests can assert the false-`Unsat` the fix prevents).
        let cause_deps = if self.nn_taint_disabled {
            DepSet::EMPTY
        } else {
            cause_deps
        };
        let (mut s_i, mut s_j) = (self.resolve(s_i), self.resolve(s_j));
        if s_i == s_j {
            return false;
        }
        // #675: a nominal or root node survives a merge with a blockable one, and of two
        // nominal nodes the older survives, so a nominal's representative never moves
        // down to a fresh `{a}` copy (which left no pair under it blockable once the
        // nominal-parent guard refused them).
        if self.nominal_parent_guard {
            let (bi, bj) = (self.is_blockable(s_i), self.is_blockable(s_j));
            let both_nominal = self.node_carries_nominal(s_i) && self.node_carries_nominal(s_j);
            if (bi && !bj) || (both_nominal && s_j.index() < s_i.index()) {
                std::mem::swap(&mut s_i, &mut s_j);
            }
            // A pruned node never survives a merge with a live one. With the nominal stop
            // in `prune_from` it keeps `F2_classify_pruned_nominal` right: each covers
            // the other there, so no test pins either one alone.
            if self.nodes[s_i.index()].pruned && !self.nodes[s_j.index()].pruned {
                std::mem::swap(&mut s_i, &mut s_j);
            }
        }
        if self.are_neq(s_i, s_j) {
            // ≠ violated — merging is impossible. Conservative deps
            // (precise `≠`/merge provenance isn't tracked).
            self.clash_deps = DepSet::ALL;
            // Shadow: record the ≠-clash. The shadow dep is the union of
            // both nodes' shadow birth/merge deps + cause_deps (the precise
            // causation that the real path discards via ALL).
            if self.shadow_dep_probe {
                let real = self.clash_deps;
                let shadow = self.nodes[s_i.index()]
                    .shadow_birth_deps
                    .union(self.nodes[s_i.index()].shadow_merge_cause)
                    .union(self.nodes[s_j.index()].shadow_birth_deps)
                    .union(self.nodes[s_j.index()].shadow_merge_cause)
                    .union(cause_deps);
                self.record_clash(real, shadow, s_i);
            }
            return true;
        }
        // #683: `s_i` absorbs `s_j` and everything merged into it. `s_j`'s own list
        // stays, so a prune of `s_j` below still reaches those nodes' children.
        self.representative[s_j.index()].set(s_i);
        let mut gone = self.nodes[s_j.index()].absorbed.clone();
        gone.push(s_j);
        self.nodes[s_i.index()].absorbed.extend(gone);
        self.merges_done += 1;
        if cause_deps != DepSet::EMPTY {
            // Fold the merge-causation dep into the survivor's `birth_deps`.
            // `clause_body_deps` unions `birth_deps` of the firing node AND
            // every bound node, and the survivor is the firing node for its
            // (merge-copied) outgoing edges and a bound node for its incoming
            // edges. So this one fold makes any clause matching an edge the
            // merge created inherit the causation dep — for BOTH edge
            // directions, and transitively for any head derived off the
            // survivor. Closes the merge-copied-edge backjump hole (residual
            // C, opus re-review): a back-prop `R(x,y) ∧ L(y) → M(x)` firing
            // over a copied edge no longer under-reports its dep-set and so
            // cannot trigger an unsound backjump past the deciding disjunct.
            // The label-copy fold below and the `nn_tainted` direct-clash
            // catch-all (residuals A/B) are retained as defence in depth.
            // Widening `birth_deps` only reduces backjumping ⇒ sound; EMPTY
            // (the `≤n` merge / classify path) ⇒ no-op.
            let bi = &mut self.nodes[s_i.index()];
            bi.birth_deps = bi.birth_deps.union(cause_deps);
            // Shadow: mirror the birth_deps fold, also recording the precise
            // merge causation in shadow_merge_cause (the dep the real path
            // discards via taint). Guard: flag-off does zero work.
            if self.shadow_dep_probe {
                let bi = &mut self.nodes[s_i.index()];
                bi.shadow_birth_deps = bi.shadow_birth_deps.union(cause_deps);
                bi.shadow_merge_cause = bi.shadow_merge_cause.union(cause_deps);
            }
        }
        let s_j_labels: Vec<(ClassId, DepSet)> = {
            let nj = &self.nodes[s_j.index()];
            nj.labels
                .iter()
                .copied()
                .zip(nj.label_deps.iter().copied())
                .collect()
        };
        for (c, c_deps) in s_j_labels {
            let merged_deps = c_deps.union(cause_deps);
            if !self.add_label(s_i, c, merged_deps) && cause_deps != DepSet::EMPTY {
                // Label already present on `s_i` with a (kept-first,
                // possibly narrower) dep. Fold the causation in anyway —
                // otherwise the propagate-then-clash hole reopens. Sound:
                // widening a label's dep only reduces backjumping.
                self.fold_label_dep(s_i, c, cause_deps);
            }
        }
        // #675: a blockable node merged into a nominal-carrying one loses its subtree
        // (the hypertableau merge rule): the survivor regenerates what it needs from
        // the merged labels, and the old subtree no longer hangs under a node that is
        // now an individual. Never the survivor or one of its ancestors.
        // Decided from `s_j` being a tree node, not from its labels: on the NN path `s_j`
        // is merged because it carries the nominal, and its children must go too.
        let prune = self.nominal_parent_guard
            && self.nodes[s_j.index()].parent.is_some()
            && !self.nodes[s_j.index()].pruned
            && self.node_carries_nominal(s_i);
        if prune {
            let mut lineage = vec![s_i];
            let mut c = s_i;
            while let Some(p) = self.nodes[c.index()].parent {
                lineage.push(p);
                c = p;
            }
            // #683: the children of `s_j` and of every node merged into it, and below
            // them to a fixpoint every child of a pruned node or of a node merged into
            // one (`prune_from`).
            let pruned_now = self.prune_from(&[s_j], &lineage);
            // The strip runs only when this merge pruned something, and visits only
            // the pruned nodes' neighbours (#676 re-review N2, #680's N2′).
            if !pruned_now.is_empty() {
                self.strip_links_to(&pruned_now);
            }
        }
        for (r, t) in self.nodes[s_j.index()].edges.clone() {
            if self.nominal_parent_guard && self.is_pruned(t) {
                continue;
            }
            self.nodes[s_i.index()].edges.push((r, t));
            // #669: the reverse half goes on the target's REPRESENTATIVE. Written on
            // `t` itself it landed on a dead node whenever `t` was merged away, and
            // always for a self-loop on `s_j` (`t == s_j`, just merged into `s_i`), so
            // the survivor lost the `preds` entry that `distinct_role_succ` counts for
            // an inverse role: `r(a,a)` plus `r(x,a)` with inverse-functional `r` never
            // merged `x` into `a`.
            let rt = self.resolve(t);
            if !self.nodes[rt.index()].preds.contains(&(r, s_i)) {
                self.nodes[rt.index()].preds.push((r, s_i));
            }
            self.worklist.push(Event::Edge(s_i, r, t));
        }
        // Absorb `s_j`'s INCOMING edges too (review round 1): the out-edge copy
        // above lets a survivor's edges be read via `s_i`, but back-propagation
        // (`succ_trigger` on `Event::Label`) reads only the survivor's OWN
        // `preds`. Without copying them, a label derived on `s_i` AFTER the
        // merge never back-propagates to `s_j`'s former predecessors — and on
        // the pure-Horn single-drain path (galen) there is no full reseed to
        // recover it. We do NOT rewrite the predecessors' out-edges (they still
        // point at `s_j` and are read via resolve-on-read); we only extend
        // `s_i.preds` and re-queue a back-trigger so any label already on `s_i`
        // re-fires at the newly-absorbed predecessors. Skip self-loops
        // (`s_i → s_i`) and dedup.
        //
        // Gated by `inverse_func_merge || incremental_fixpoint`. The
        // `inverse_func_merge` arm is the original galen driver. The
        // `incremental_fixpoint` arm is REQUIRED for incremental correctness
        // independent of `inverse_func_merge`: `apply_nn_rule` (nominal
        // NN-merge) merges two nodes with distinct predecessors regardless of
        // `inverse_func_merge`, and in incremental mode there is no full
        // reseed to recover a dropped back-prop firing — so with
        // `incremental_fixpoint=ON` + `inverse_func_merge=OFF` + nominals a
        // back-prop clause at the folded node's former parent could silently
        // fail to fire (a MISS). Copying in-edges on a merge is always sound
        // merge semantics (every `x→j` must become `x→i`). When BOTH flags are
        // OFF (default tableau path) this block is skipped exactly as before —
        // byte-for-byte unchanged.
        if self.inverse_func_merge || self.incremental_fixpoint {
            for (r, p) in self.nodes[s_j.index()].preds.clone() {
                if self.nominal_parent_guard && self.is_pruned(p) {
                    continue;
                }
                let rp = self.resolve(p);
                // #669: an edge `s_i → s_j` is now the self-loop `s_i → s_i`, whose
                // reverse half the survivor must carry too (it used to be skipped).
                if !self.nodes[s_i.index()].preds.contains(&(r, rp)) {
                    self.nodes[s_i.index()].preds.push((r, rp));
                }
                self.worklist.push(Event::Edge(rp, r, s_i));
            }
        }
        let mut inherited_at_most_ones: SmallVec<[(Role, Option<ClassId>); 2]> = SmallVec::new();
        for c in self.nodes[s_j.index()].at_most.clone() {
            if !self.nodes[s_i.index()].at_most.contains(&c) {
                self.nodes[s_i.index()].at_most.push(c);
                if self.node_carries_nominal(s_i) {
                    self.nn_possible = Some(true);
                }
                // #137: a MERGE-inherited `≤1` needs the same constraint-added
                // trigger the `Atom::AtMost` head path gets — the survivor may
                // already hold ≥2 matching successors (its own plus those just
                // absorbed) and no `Event::Edge` describes the constraint's
                // arrival. Fired below, once these borrows have ended.
                if c.2 == 1 {
                    inherited_at_most_ones.push((c.0, c.1));
                }
            }
        }
        for (cr, q) in inherited_at_most_ones {
            if matches!(self.enforce_at_most_one(s_i, cr, q), FireOutcome::Clash) {
                return true;
            }
        }
        if !self.nodes[s_j.index()].at_most.is_empty() {
            // A merge-inherited `≤n`: its causation dep isn't tracked, so taint
            // `s_i` — `card_clash_deps` falls back to `DepSet::ALL` for it.
            let sj_dep = self.nodes[s_j.index()].at_most_dep;
            let ni = &mut self.nodes[s_i.index()];
            ni.at_most_tainted = true;
            ni.at_most_dep = ni.at_most_dep.union(sj_dep);
            // Shadow: record the precise sj_dep + cause_deps into the shadow
            // at_most field (the real path sets at_most_tainted → ALL; the
            // shadow carries the actual dep without collapsing).
            if self.shadow_dep_probe {
                let sj_shadow_dep = self.nodes[s_j.index()].shadow_at_most_dep;
                let ni = &mut self.nodes[s_i.index()];
                ni.shadow_at_most_dep =
                    ni.shadow_at_most_dep.union(sj_shadow_dep).union(cause_deps);
                ni.shadow_merge_cause =
                    ni.shadow_merge_cause.union(sj_shadow_dep).union(cause_deps);
            }
        }
        // Propagate the NN-merge taint: if either node carried an
        // under-dep'd NN-merge-inherited label, the survivor does too
        // (this `≤n`/NN merge folds `s_j`'s labels — with their possibly
        // `EMPTY` deps — onto `s_i`). Without this, a `≤n` merge in
        // `solve_at_most` folding a tainted node into an untainted
        // survivor would lose the taint and reopen the backjump hole on a
        // later clash on `s_i`. Over-taint is sound (only widens the
        // clash dep-set to `DepSet::ALL` = chronological backtracking).
        // Propagates the EXISTING bit only — never set on the classify
        // path (no nominals ⇒ NN-rule never fires), so classify is
        // unaffected.
        if self.nodes[s_j.index()].nn_tainted {
            self.nodes[s_i.index()].nn_tainted = true;
            // Shadow: propagate merge_cause from s_j to s_i so the precise
            // NN-taint causation is preserved.
            if self.shadow_dep_probe {
                let sj_mc = self.nodes[s_j.index()].shadow_merge_cause;
                let si = &mut self.nodes[s_i.index()];
                si.shadow_merge_cause = si.shadow_merge_cause.union(sj_mc);
            }
        }
        // #675: after a prune the merged node's `≥` witnesses are gone, so its
        // `≥`-done marks are not inherited and the survivor regenerates them.
        // Nor are a pruned node's marks: its witnesses generate nothing (N1). Defensive:
        // the review's suspected third route (a live node absorbing a pruned one) was
        // not constructed, and no test pins this.
        let s_j_pruned = self.nodes[s_j.index()].pruned;
        for c in self.nodes[s_j.index()].at_least_done.clone() {
            if prune || s_j_pruned {
                break;
            }
            if !self.nodes[s_i.index()].at_least_done.contains(&c) {
                self.nodes[s_i.index()].at_least_done.push(c);
            }
        }
        false
    }

    /// Fire one clause with `x = node`. Handles the two body shapes
    /// the clausifier produces: class atoms on `x`, and at most one
    /// role atom `R(x,y)` binding a successor `y` (with optional
    /// class atoms on `y` — the EL back-propagation shape
    /// `R(x,y) ∧ E(y) → F(x)` from `∃R.E ⊑ F`). Bodies with two
    /// role atoms, equality, or a class on a third variable are not
    /// matched (deferred to later phases).
    fn fire_clause(&mut self, ci: usize, node: HNode) -> FireOutcome {
        self.fire_clause_with(ci, node, None)
    }

    /// #465 B: whether firing Horn clause `ci` now is deferred to `pending_gen`.
    ///
    /// Generating rules go last, as in `HermiT`. On a pool with nominals, a
    /// node's label rules can still be about to give it a nominal `{a}` (a
    /// queued `Event::Label`) when one of its labels fires `∃` / `≥n`. Fired at
    /// once, the node builds its successors and only then merges into `a`'s
    /// node. Since the merge keeps the new node, each round can rebuild them,
    /// which ran until the deadline (#465's case 01976, #473's case 00939).
    /// Deferred, the node merges first and then finds `a`'s successors as
    /// witnesses. With scoped pair blocking (#754) a queued label can also
    /// change a block without a nominal merge. Drain labels before generating
    /// there too, so re-firing does not keep expanding a partial label set.
    fn defers_generation(&self, ci: usize) -> bool {
        self.generate_last
            && !self.draining_gen
            && (self.nominals.is_some_and(|(_, count)| count > 0)
                || (self.double_blocking && self.equal_parent_labels))
            // The drain re-matches at the representative, which is complete only if
            // a merge carries the absorbed node's preds over; it does under either
            // flag (both default ON).
            && (self.inverse_func_merge || self.incremental_fixpoint)
            && matches!(
                self.clause(ci).head.first(),
                Some(Atom::Exists(..) | Atom::AtLeast(..))
            )
    }

    /// #754: give other generators a chance to deliver labels before
    /// extending a path through the same signed role to a class already
    /// on the source (ORE 12698). This is only an ordering hint. The
    /// drain re-matches the body and checks witnesses and blocking anew.
    fn gen_priority(&mut self, ci: usize, node: HNode) -> GenPriority {
        if self.gen_first(ci) {
            return GenPriority::First;
        }
        if self.double_blocking
            && self.equal_parent_labels
            && let Some(Atom::Exists(role, filler, X)) = self.clause(ci).head.first()
        {
            let source = &self.nodes[self.resolve_ro(node).index()];
            if source.parent_role == Some(*role) && source.has(*filler) {
                return GenPriority::Repeating;
            }
            // #876: resolve a possible return to the predecessor before
            // siblings create a tree of choices unrelated to that return.
            if let Some(incoming) = source.parent_role
                && self.parent_refused.is_some()
                && self.nominals.is_none_or(|(_, count)| count == 0)
                && [
                    &self.indexes.parent_obligations,
                    &self.extra_indexes.parent_obligations,
                ]
                .iter()
                .any(|ix| {
                    ix.return_maxima.get(role).is_some_and(|roles| {
                        roles
                            .iter()
                            .any(|&r| role_matches(incoming.flip(), r, self.sub_roles.as_ref()))
                    })
                })
            {
                return GenPriority::First;
            }
        }
        GenPriority::Ordinary
    }

    /// #570: whether deferred generating clause `ci` jumps the queue: its head is
    /// `∃R.C` or `≥n R.C` with `C` a nominal, or a class that Horn clauses alone
    /// force into one (`∃R.(D ⊓ {a})` clausifies to `∃R.Q`, `Q → {a}`). Firing it
    /// first merges the node into the nominal's node before its other generators
    /// build successors there, so they find the nominal's successors as witnesses.
    /// Only the order of deferred clauses changes: every one still fires.
    fn gen_first(&mut self, ci: usize) -> bool {
        if !self.nominal_gen_first {
            return false;
        }
        let Some((start, count)) = self.nominals else {
            return false;
        };
        let target = match self.clause(ci).head.first() {
            Some(Atom::Exists(_, c, _) | Atom::AtLeast(_, Some(c), _, _)) => *c,
            _ => return false,
        };
        let is_nominal = |c: ClassId| c.index() >= start && c.index() < start.saturating_add(count);
        if is_nominal(target) {
            return true;
        }
        // The shared closure over the indexed clauses, built once per index (as
        // `compute_visible_nominals` shares its scan); this engine scans only its
        // own clauses past `built_len` and its extras.
        let indexes = std::sync::Arc::clone(&self.indexes);
        let built = indexes.built_len;
        let shared = (built <= self.clauses.len())
            .then(|| {
                indexes.nominal_implying.get_or_init(|| {
                    NominalImplying::build(start, count, self.clauses[..built].iter())
                })
            })
            .filter(|n| (n.start, n.count) == (start, count));
        if self.nominal_implying.is_none() {
            let mut implied_by = std::collections::HashMap::new();
            let mut set = std::collections::HashSet::new();
            let rest = match shared {
                Some(_) => &self.clauses[built..],
                None => self.clauses,
            };
            NominalImplying::extend(
                start,
                count,
                shared,
                rest.iter().chain(self.extra_clauses.iter()),
                &mut implied_by,
                &mut set,
            );
            self.nominal_implying = Some((set, shared.is_some()));
        }
        let local = self
            .nominal_implying
            .as_ref()
            .is_some_and(|(s, _)| s.contains(&target));
        local || shared.is_some_and(|n| n.set.contains(&target))
    }

    /// #465 B: fire a deferred generating clause.
    ///
    /// It re-matches the body at `node`'s representative, on the graph as it
    /// is now: the binding, the body's dep-set (merge causes included), the
    /// witness check and blocking are all read then, as for any other firing.
    /// A clause whose body no longer matches, or whose `∃` now has a witness,
    /// does nothing.
    fn fire_deferred_gen(&mut self, ci: usize, node: HNode) -> FireOutcome {
        self.stats.gen_drained += 1;
        let n = self.resolve(node);
        self.draining_gen = true;
        let outcome = self.fire_clause(ci, n);
        self.draining_gen = false;
        outcome
    }

    /// #480: whether this fixpoint parks deferred generating clauses at all: the
    /// flag is on, the pool has nominals, the search is running (a bare
    /// [`Self::run`] never parks), and the leaf has not fallen back.
    ///
    /// Also only where a blocked skip is re-fired (Fable F5). The re-test releases
    /// a parked clause whose node became blocked, and that firing is a blocked
    /// no-op. If the node is unblocked later, only #376's `blocked_gen` (recorded
    /// under `nn_guard`) re-fires it, and only the #137 net consumes `blocked_gen`,
    /// which runs in incremental mode alone. The non-incremental drain was admitted
    /// earlier on the argument that "a full re-seed fires the clause again", but
    /// that holds only if another pass follows, and a non-incremental leaf runs no
    /// net (Fable's final review, finding 1). So parking needs the incremental
    /// fixpoint AND the #137 net. Every production engine is incremental by
    /// default (`RUSTDL_HYPER_INCREMENTAL_FIXPOINT`, `RUSTDL_RESEED_VERIFY`, both
    /// ON), so the default behaviour is unchanged; the default-OFF snapshot path
    /// and `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0` simply never park.
    fn parking_allowed(&self) -> bool {
        self.nominal_disj_wait
            && self.in_search
            && !self.park_disabled
            && self.nominals.is_some_and(|(_, count)| count > 0)
            && self.nn_guard
            && self.incremental_fixpoint
            && self.reseed_verify
    }

    /// #480: the next deferred generating clause to fire, or `None` once the
    /// fixpoint may end.
    ///
    /// A clause whose node awaits an open nominal disjunction
    /// ([`Self::awaits_nominal_disjunction`]) is parked instead of fired. At
    /// quiescence (`pending_gen` empty) every parked clause is re-tested: those whose
    /// node no longer awaits (a Horn rule closed the disjunction, the node merged into
    /// a nominal's node, or it became blocked) go back to `pending_gen` and the drain
    /// goes on. The fixpoint ends with only awaiting clauses parked. Each of those
    /// is an open disjunction on an unblocked node, so `find_open_disjunction`
    /// returns a candidate and the frame branches; the child's fixpoint re-tests
    /// them. The leaf rule in [`Self::solve_inner`] makes sure no `Sat` is reached
    /// with a clause still parked.
    ///
    /// When parking is not allowed, every parked clause goes back to `pending_gen`,
    /// so it fires as any deferred clause does.
    fn next_deferred_gen(&mut self) -> Option<(usize, HNode)> {
        if !self.parking_allowed() {
            while let Some((ci, n)) = self.parked.pop_front() {
                let priority = self.gen_priority(ci, n);
                self.pending_gen.push(ci, n, priority);
            }
            return self.pending_gen.pop_front();
        }
        loop {
            while let Some((ci, node)) = self.pending_gen.pop_front() {
                if self.awaits_nominal_disjunction(node) {
                    // #570: this priority (and `still.push`'s below) only orders the
                    // re-tests inside `parked`; every exit from `parked` recomputes it,
                    // so no test can observe it.
                    let priority = self.gen_priority(ci, node);
                    if self.parked.push(ci, node, priority) {
                        self.stats.gen_parked += 1;
                    }
                    continue;
                }
                return Some((ci, node));
            }
            if self.parked.is_empty() {
                return None;
            }
            let mut still = PendingGen::default();
            let mut moved = false;
            while let Some((ci, node)) = self.parked.pop_front() {
                self.stats.park_retests += 1;
                let priority = self.gen_priority(ci, node);
                if self.awaits_nominal_disjunction(node) {
                    still.push(ci, node, priority);
                } else {
                    self.stats.gen_unparked += 1;
                    self.pending_gen.push(ci, node, priority);
                    moved = true;
                }
            }
            self.parked = still;
            if !moved {
                return None;
            }
        }
    }

    /// #480: whether `node`'s representative carries an open disjunction with a
    /// nominal disjunct on it (`{a} ∨ {b}`, `{a} ∨ D`), so that a generating clause
    /// there should wait for the search to pick a disjunct. The wedge counterpart of
    /// the main tableau's `awaits_nominal_disjunction` (#473).
    ///
    /// Every test here is one `find_open_disjunction` makes before it returns a
    /// candidate: an unblocked node, a non-tautological disjunctive clause from the
    /// same `nonhorn` lists, its anchor in the label, and a body binding with no
    /// head satisfied. So a node that awaits always gives that scan a candidate
    /// (with MRV, `best` is `None` only when no candidate was seen). Liveness does
    /// not rest on that match, though: the leaf rule catches any drift.
    fn awaits_nominal_disjunction(&mut self, node: HNode) -> bool {
        if node.index() >= self.representative.len() {
            return false;
        }
        let n = self.resolve(node);
        #[cfg(test)]
        if self.park_force == Some(n) {
            return true;
        }
        let Some((start, count)) = self.nominals else {
            return false;
        };
        if n.index() >= self.nodes.len() {
            return false;
        }
        let ix = std::sync::Arc::clone(&self.indexes);
        let built = ix.built_len;
        // The base clauses below `built` are shared by every engine on this index
        // (as for `nominal_scan`); entries at or past it, and the per-pair extras,
        // are checked per call.
        let shared = (built <= self.clauses.len())
            .then(|| {
                ix.nominal_disj.get_or_init(|| NominalDisj {
                    range: (start, count),
                    list: ix
                        .nonhorn
                        .iter()
                        .filter(|&&(ci, _)| ci < built && self.has_nominal_disjunct(ci))
                        .copied()
                        .collect(),
                })
            })
            .filter(|d| d.range == (start, count));
        let (base, rest): (&[NonHornEntry], &[NonHornEntry]) = match shared {
            Some(d) => {
                let cut = ix.nonhorn.partition_point(|&(ci, _)| ci < built);
                (&d.list, &ix.nonhorn[cut..])
            }
            None => (&[], &ix.nonhorn),
        };
        let this = &*self;
        let open_here = |&(ci, anchor): &(usize, Option<ClassId>)| {
            if anchor.is_some_and(|a| !this.nodes[n.index()].has(a)) || this.is_tautology_clause(ci)
            {
                return false;
            }
            this.match_body(ci, n)
                .is_some_and(|bindings| bindings.iter().any(|b| !this.any_head_satisfied(ci, n, b)))
        };
        let open = base.iter().any(open_here)
            || rest
                .iter()
                .chain(this.extra_indexes.nonhorn.iter())
                .filter(|&&(ci, _)| this.has_nominal_disjunct(ci))
                .any(open_here);
        // Blocking last (Fable C1): the answer is the same, and a node with no open
        // nominal disjunction, which is every node on most nominal pools, pays no
        // extra `is_blocked` call.
        open && !self.is_blocked(n)
    }

    /// #480: whether disjunctive clause `ci` has a nominal disjunct on `X`.
    fn has_nominal_disjunct(&self, ci: usize) -> bool {
        let cl = self.clause(ci);
        !cl.is_horn()
            && cl
                .head
                .iter()
                .any(|a| matches!(*a, Atom::Class(c, v) if v == X && self.is_nominal(c)))
    }

    /// Fire clause `ci` at `node` for the edge event `src —role→ tgt`. Under
    /// `RUSTDL_HYPER_EDGE_PIN` only bindings that use that edge are enumerated (a
    /// binding using it at two atom positions is emitted twice, see
    /// [`Self::match_body_pinned`]); otherwise this is exactly [`Self::fire_clause`].
    fn fire_edge_clause(
        &mut self,
        ci: usize,
        node: HNode,
        src: HNode,
        role: Role,
        tgt: HNode,
    ) -> FireOutcome {
        if self.edge_pin {
            self.fire_clause_with(ci, node, Some((src, role, tgt)))
        } else {
            self.fire_clause(ci, node)
        }
    }

    fn fire_clause_with(
        &mut self,
        ci: usize,
        node: HNode,
        edge: Option<(HNode, Role, HNode)>,
    ) -> FireOutcome {
        // Disjunctive clauses are branch points, not Horn-fired here.
        if !self.clause(ci).is_horn() {
            return FireOutcome::NoChange;
        }
        if self.defers_generation(ci) {
            let priority = self.gen_priority(ci, node);
            if self.pending_gen.push(ci, node, priority) {
                self.stats.gen_deferred += 1;
            }
            return FireOutcome::NoChange;
        }
        self.stats.match_attempts += 1;
        // #128: the head is already there, so every binding this body match could
        // produce would call `add_label` on a label the node already carries.
        // `HyperNode::add` is KEEP-FIRST — it returns false without widening the
        // dep-set — so all of that work provably resolves to `NoChange`. Skip it.
        //
        // Restricted to a single `Class(c, X)` head on purpose: `X` resolves to
        // `node` independently of the binding (`resolve_var`), which is what makes
        // the outcome predictable BEFORE enumerating. A head on a body-bound var
        // lands on a node this check cannot name yet, and an `Exists`/`AtMost` head
        // has effects beyond a label, so neither is skippable here.
        //
        // Not applicable to `body → ⊥` (empty head): that clause reports a CLASH,
        // which is a real outcome, and `is_horn`/`head.len() == 1` excludes it.
        // NB: `v == X` is written as a comparison, NOT as a const pattern
        // `Atom::Class(c, X)`. If the `X` import were ever dropped, that pattern
        // would silently become a fresh binding matching EVERY head var, skipping
        // clauses whose head lands on a body-bound node — a silent completeness bug.
        if self.head_present_skip
            && let Some(Atom::Class(c, v)) = self.clause(ci).head.first().copied()
            && v == X
        {
            let n = if self.inverse_func_merge {
                self.resolve(node)
            } else {
                node
            };
            if self.nodes[n.index()].has(c) {
                self.stats.head_present_skips += 1;
                return FireOutcome::NoChange;
            }
        }
        let matched = match edge {
            None => self.match_body(ci, node),
            Some(e) => self.match_body_pinned(ci, node, e),
        };
        let Some(bindings) = matched else {
            return FireOutcome::NoChange;
        };
        let mut changed = false;
        for binding in bindings {
            let body_deps = self.clause_body_deps(ci, node, &binding);
            match self.fire_head(ci, node, &binding, body_deps) {
                FireOutcome::Clash => return FireOutcome::Clash,
                FireOutcome::Changed => changed = true,
                FireOutcome::NoChange => {}
            }
        }
        if changed {
            FireOutcome::Changed
        } else {
            FireOutcome::NoChange
        }
    }

    /// The backjumping dep-set of clause `ci`'s body under `binding`:
    /// the union of the dep-sets of every body *class* atom at its bound
    /// node (role atoms carry no decision dependency). This is the
    /// dep-set a derived head inherits, and the clash dep-set for a
    /// `body → ⊥` clause.
    fn clause_body_deps(&self, ci: usize, xnode: HNode, binding: &Binding) -> DepSet {
        // Every node the clause body touches contributes its `birth_deps`
        // (a role atom depends on its successor existing), and every body
        // class atom contributes its label deps.
        let mut deps = self.nodes[xnode.index()].birth_deps;
        for &(_, node) in binding {
            deps = deps.union(self.nodes[node.index()].birth_deps);
        }
        for atom in &self.clause(ci).body {
            if let Atom::Class(c, v) = atom
                && let Some(node) = resolve_var(*v, xnode, binding)
            {
                deps = deps.union(self.nodes[node.index()].deps_of(*c));
            }
        }
        deps
    }

    /// Match clause `ci`'s body with `x = node`, enumerating every
    /// homomorphism of the body's variable-tree into the graph.
    ///
    /// Returns `None` when the body shape is **unsupported** (an
    /// equality/inverse atom, or a non-tree variable structure — a var
    /// that isn't reachable from `X` through role atoms, a var bound by
    /// two role atoms, or more than [`MAX_BODY_VARS`] vars). Otherwise
    /// returns every complete [`Binding`] (the non-`X` vars mapped to
    /// nodes) satisfying all role and class atoms — an **empty** vec
    /// when the shape is fine but nothing matches (a missing `X`-class
    /// or a role with no qualifying successor). This `None`-vs-empty
    /// distinction is the unsupported-vs-no-match boundary.
    fn match_body(&self, ci: usize, node: HNode) -> Option<Vec<Binding>> {
        // The body partition (role/class/X-class atoms) and the variable-tree
        // evaluation order are node-INDEPENDENT and the body is immutable, so
        // they are precomputed once at index-build (`build_clause_match_plan`).
        // `None` ⟹ unsupported body shape (equality atom or non-tree), exactly
        // as the old inline path returned. This is the matcher hot loop.
        let plan = self.match_plan(ci)?;
        if self.spares_value(ci, node) {
            return Some(Vec::new());
        }

        // X-class atoms are the only node-dependent check: a missing X-class on
        // the home node means the shape is fine but nothing matches.
        for &c in &plan.x_classes {
            if !self.nodes[node.index()].has(c) {
                return Some(Vec::new());
            }
        }

        let mp = MatchPlan {
            role_atoms: plan.role_atoms.as_slice(),
            order: plan.order.as_slice(),
            other_classes: plan.other_classes.as_slice(),
            filters: plan.filters.as_slice(),
            pinned: false,
        };

        let mut out = Vec::new();
        let mut binding: Binding = SmallVec::new();
        self.enumerate_matches(node, &mp, 0, &mut binding, &mut out);
        Some(out)
    }

    /// As [`Self::match_body`], but only bindings in which the edge
    /// `src —role→ tgt` occupies some role-atom position of the body
    /// (`RUSTDL_HYPER_EDGE_PIN`).
    ///
    /// For each atom `r(u, v)` the edge satisfies — read forward
    /// (`u = src, v = tgt`) or backward (`u = tgt, v = src`), the same two
    /// readings `enumerate_matches` takes from `edges` and from `preds` — the
    /// endpoints are pre-bound and the usual X-rooted enumeration runs, keeping
    /// only targets equal to a pre-bound variable's node. An endpoint on `X` must
    /// equal `node`. Each emitted binding is still a full homomorphism checked
    /// atom by atom, so the result is a subset of `match_body`'s. A binding that
    /// uses the edge at two positions is emitted twice; firing is idempotent
    /// (keep-first labels, witness reuse), so that costs only time.
    fn match_body_pinned(
        &self,
        ci: usize,
        node: HNode,
        (src, role, tgt): (HNode, Role, HNode),
    ) -> Option<Vec<Binding>> {
        let plan = self.match_plan(ci)?;
        for &c in &plan.x_classes {
            if !self.nodes[node.index()].has(c) {
                return Some(Vec::new());
            }
        }
        let hier = self.sub_roles.as_ref();
        let resolve_reads = self.inverse_func_merge;
        let read = |n: HNode| if resolve_reads { self.resolve(n) } else { n };
        let (src, tgt, root) = (read(src), read(tgt), read(node));
        let mp = MatchPlan {
            role_atoms: plan.role_atoms.as_slice(),
            order: plan.order.as_slice(),
            other_classes: plan.other_classes.as_slice(),
            filters: plan.filters.as_slice(),
            pinned: true,
        };
        let mut out = Vec::new();
        for &(r, u, v) in &plan.role_atoms {
            let fwd = role_matches(role, r, hier).then_some((src, tgt));
            let bwd = role_matches(role.flip(), r, hier).then_some((tgt, src));
            for (a, b) in [fwd, bwd].into_iter().flatten() {
                let mut binding: Binding = SmallVec::new();
                let mut ok = true;
                for (var, n) in [(u, a), (v, b)] {
                    if var == X {
                        ok &= n == root;
                    } else if let Some(&(_, prev)) = binding.iter().find(|(bv, _)| *bv == var) {
                        // Self-loop atom `r(y, y)`: both readings must agree.
                        ok &= prev == n;
                    } else {
                        binding.push((var, n));
                    }
                }
                if ok {
                    self.enumerate_matches(node, &mp, 0, &mut binding, &mut out);
                }
            }
        }
        Some(out)
    }

    /// Recursively bind role-atom targets to graph successors in
    /// `plan.order`, then (when all are bound) emit the binding if
    /// every class-on-successor constraint holds.
    fn enumerate_matches(
        &self,
        node: HNode,
        plan: &MatchPlan<'_>,
        i: usize,
        binding: &mut Binding,
        out: &mut Vec<Binding>,
    ) {
        if i == plan.order.len() {
            let ok = plan.other_classes.iter().all(|(c, v)| {
                resolve_var(*v, node, binding).is_some_and(|m| self.nodes[m.index()].has(*c))
            }) && plan.filters.iter().all(|&fi| {
                let (role, u, v) = plan.role_atoms[fi];
                match (resolve_var(u, node, binding), resolve_var(v, node, binding)) {
                    (Some(su), Some(tv)) => self.role_atom_holds(role, su, tv),
                    // An unbound endpoint cannot be checked; refuse the match
                    // rather than treat the atom as satisfied — an unenforced
                    // body atom is what this whole change exists to remove.
                    _ => false,
                }
            });
            if ok {
                let mut b = binding.clone();
                b.sort_unstable_by_key(|&(v, _)| v);
                out.push(b);
            }
            return;
        }
        let (role, src_var, tgt_var) = plan.role_atoms[plan.order[i]];
        let Some(src) = resolve_var(src_var, node, binding) else {
            return;
        };
        // `RUSTDL_HYPER_EDGE_PIN`: a target variable pre-bound to the new edge's
        // endpoint is already in `binding`. The atom is then a check that the edge
        // `role(src, want)` exists — `role_atom_holds` reads exactly the edges and
        // flipped preds collected below — and the variable is not bound twice.
        if plan.pinned
            && let Some(want) = binding
                .iter()
                .find(|(bv, _)| *bv == tgt_var)
                .map(|&(_, n)| n)
        {
            if self.role_atom_holds(role, src, want) {
                self.enumerate_matches(node, plan, i + 1, binding, out);
            }
            return;
        }
        let hier = self.sub_roles.as_ref();
        let src_data = &self.nodes[src.index()];
        // Innermost recursive hot loop: most nodes have few role-matching
        // successors, so keep the match set inline to avoid a heap
        // allocation per recursion frame (profiling: allocator churn here
        // dominated self-time on wedge-heavy classification).
        // Resolve-on-read (advisor §4): once ≤1 merges fold nodes, an edge/pred
        // target may be non-canonical; bind the representative so a clause body
        // matches on the survivor's (superset) labels. `resolve` is identity
        // when nothing is merged, and the whole read is gated so the flag-off
        // path is byte-for-byte unchanged.
        let resolve_reads = self.inverse_func_merge;
        let mut targets: SmallVec<[HNode; 8]> = src_data
            .edges
            .iter()
            .filter(|(er, _)| role_matches(*er, role, hier))
            .map(|(_, t)| if resolve_reads { self.resolve(*t) } else { *t })
            .collect();
        // Inverse-role matching (HF2): an incoming edge `s —er→ src`
        // asserts `er⁻(src, s)`, so it satisfies the wanted `role`
        // when `er.flip() == role` — i.e. following `R⁻` walks `src`'s
        // `R`-predecessors. (Merge does not redirect in-edges yet, but
        // merges are root-successor-only, so a stale pred is still a
        // sound R-relationship — TODO(HF3) when general merge lands.)
        for (er, s) in &src_data.preds {
            if role_matches(er.flip(), role, hier) {
                targets.push(if resolve_reads { self.resolve(*s) } else { *s });
            }
        }
        for m in targets {
            // `solve` checks the deadline only at ENTRY, so a frame whose work
            // stays inside this recursion never re-consults it: measured on
            // `ore_ont_16056`, two `classify_labels` calls ran ~17 s each against
            // a 1 ms label-cache budget. Strided so the clock read is amortized
            // (cf. the saturator's shipped `DEADLINE_CHECK_STRIDE`). Gated,
            // **default ON** (`hyper_match_deadline_enabled`) -- this comment said
            // "default OFF" until 2026-09-14, which misled a benchmarking run into
            // treating truncated counter values as stable. Truncating here is sound
            // ONLY because `horn_fixpoint`
            // turns the flag into `Stalled` before it can return `Sat`.
            // #667 D': under a step budget the matcher's own work counts too (one
            // budget step per `MATCHES_PER_STEP` candidate bindings), so a fixpoint whose
            // single events enumerate huge match sets is still bounded, deterministically.
            if let Some(b) = self.step_budget {
                let k = self.match_steps.get().wrapping_add(1);
                self.match_steps.set(k);
                if k > b.saturating_mul(MATCHES_PER_STEP) {
                    self.match_deadline_hit.set(true);
                    return;
                }
            }
            if self.match_deadline
                && let Some(dl) = self.deadline
            {
                let k = self.match_steps.get().wrapping_add(1);
                self.match_steps.set(k);
                if k.is_multiple_of(MATCH_DEADLINE_STRIDE) && Instant::now() >= dl {
                    self.match_clock_cut.set(true);
                    self.match_deadline_hit.set(true);
                }
                if self.match_deadline_hit.get() {
                    return;
                }
            }
            binding.push((tgt_var, m));
            self.enumerate_matches(node, plan, i + 1, binding, out);
            binding.pop();
        }
    }

    /// Does the role atom `role(src, tgt)` hold between two ALREADY-BOUND
    /// nodes? Used for `MatchPlan::filters` (#90).
    ///
    /// Deliberately mirrors `enumerate_matches`' own target collection —
    /// forward `edges` first, then `preds` with `er.flip()` for inverse/
    /// symmetric traversal, both under the same resolve-on-read gate — so a
    /// filter accepts exactly the pairs enumeration would have bound. Any
    /// divergence between the two would be a completeness or FP bug depending
    /// on its direction, so they must stay in step.
    fn role_atom_holds(&self, role: Role, src: HNode, tgt: HNode) -> bool {
        let hier = self.sub_roles.as_ref();
        let resolve_reads = self.inverse_func_merge;
        let read = |n: HNode| if resolve_reads { self.resolve(n) } else { n };
        let src_data = &self.nodes[src.index()];
        src_data
            .edges
            .iter()
            .any(|(er, t)| role_matches(*er, role, hier) && read(*t) == tgt)
            || src_data
                .preds
                .iter()
                .any(|(er, sp)| role_matches(er.flip(), role, hier) && read(*sp) == tgt)
    }

    /// The clash of a matched `body → ⊥`, with the body's dep-set.
    fn body_clash(&mut self, xnode: HNode, body_deps: DepSet) -> FireOutcome {
        // body → ⊥ : the body matched, so this is a clash. Record
        // the dep-set so `solve` can backjump. If the clashing node
        // inherited labels via an NN-merge (`nn_tainted`), the
        // merge-causation dep is untracked, so report `DepSet::ALL`
        // (chronological backtracking — sound) to avoid an unsound
        // backjump past the disjunct that forced the merge.
        let xn = self.resolve(xnode);
        self.clash_deps = if self.nodes[xn.index()].nn_tainted && !self.nn_taint_disabled {
            DepSet::ALL
        } else {
            body_deps
        };
        // Shadow: record (real, shadow) dep-set pair at this label/disjoint clash.
        // The shadow dep-set is body_deps ∪ the clashing node's shadow merge cause
        // (the precise dep the nn_tainted path discards). Guard: flag-off does zero work.
        if self.shadow_dep_probe {
            let real = self.clash_deps;
            // Shadow: precise body_deps ∪ shadow_merge_cause (never ALL due to taint).
            let shadow = body_deps.union(self.nodes[xn.index()].shadow_merge_cause);
            self.record_clash(real, shadow, xn);
        }
        FireOutcome::Clash
    }

    /// Assert the (single, Horn) head atom. `binding` maps the body's
    /// non-`X` variables to nodes; `body_deps` is the clause body's
    /// backjumping dep-set (the head inherits it; a `body → ⊥` clash
    /// records it).
    fn fire_head(
        &mut self,
        ci: usize,
        xnode: HNode,
        binding: &Binding,
        body_deps: DepSet,
    ) -> FireOutcome {
        let clause = &self.clause(ci);
        if clause.head.is_empty() {
            return self.body_clash(xnode, body_deps);
        }
        // Horn: exactly one head atom (caller gated on is_horn).
        let head = clause.head[0];
        self.apply_head_atom(head, xnode, binding, body_deps)
    }

    /// Assert one head atom (`Class` label or `∃` successor) at the
    /// resolved binding. Shared by Horn firing and disjunctive
    /// branching. Never reports a clash itself — clashes surface when
    /// a `body → ⊥` clause subsequently fires in [`horn_fixpoint`].
    fn apply_head_atom(
        &mut self,
        head: Atom,
        xnode: HNode,
        binding: &Binding,
        deps: DepSet,
    ) -> FireOutcome {
        match head {
            Atom::Class(c, v) => {
                let Some(target) = resolve_var(v, xnode, binding) else {
                    return FireOutcome::NoChange;
                };
                if self.add_label(target, c, deps) {
                    FireOutcome::Changed
                } else {
                    FireOutcome::NoChange
                }
            }
            Atom::Exists(role, cls, v) => {
                let Some(src) = resolve_var(v, xnode, binding) else {
                    return FireOutcome::NoChange;
                };
                self.fire_exists(src, role, cls, deps)
            }
            Atom::AtMost(role, qual, n, v) => {
                let Some(target) = resolve_var(v, xnode, binding) else {
                    return FireOutcome::NoChange;
                };
                let c = (role, qual, n);
                if self.nodes[target.index()].at_most.contains(&c) {
                    FireOutcome::NoChange
                } else {
                    if self.node_carries_nominal(target) {
                        self.nn_possible = Some(true);
                    }
                    {
                        let tn = &mut self.nodes[target.index()];
                        tn.at_most.push(c);
                        // Record the constraint's derivation deps (closes Hole C):
                        // `card_clash_deps` unions this into the clash dep-set, so a
                        // `≤n` derived under a decision contributes that decision.
                        tn.at_most_dep = tn.at_most_dep.union(deps);
                        // Shadow: mirror the at_most_dep fold (no taint here — this is
                        // the direct-derivation path, not the merge-inherited one).
                        // The `self.shadow_dep_probe` check would require splitting the
                        // mutable `tn` borrow, so we rely on the zero-overhead property:
                        // unioning EMPTY into EMPTY is a no-op, and shadow_at_most_dep
                        // starts EMPTY and is only written when probe is on (the write is
                        // unconditional here for borrow-checker simplicity, but costs
                        // only two u128 ops when probe is off — acceptable).
                        tn.shadow_at_most_dep = tn.shadow_at_most_dep.union(deps);
                    }
                    // Constraint-added trigger (advisor §2): `Atom::AtMost` emits
                    // no event, so a `≤1` attached to a node that ALREADY has ≥2
                    // matching successors would be missed once `find_open_at_most`
                    // is narrowed to n ≥ 2. Enforce the merge inline here.
                    if n == 1
                        && self.inverse_func_merge
                        && matches!(
                            self.enforce_at_most_one(target, role, qual),
                            FireOutcome::Clash
                        )
                    {
                        return FireOutcome::Clash;
                    }
                    FireOutcome::Changed
                }
            }
            Atom::AtLeast(role, qual, n, v) => {
                let Some(target) = resolve_var(v, xnode, binding) else {
                    return FireOutcome::NoChange;
                };
                self.generate_at_least(target, role, qual, n, deps)
            }
            // HF3 role-chain head `R(u,v)`: derive the role edge between
            // the two bound nodes (the consequence of a chain / transitivity
            // clause `R₁(X,y) ∧ R₂(y,z) → R₃(X,z)`).
            Atom::Role(role, u, v) => {
                let (Some(src0), Some(tgt0)) = (
                    resolve_var(u, xnode, binding),
                    resolve_var(v, xnode, binding),
                ) else {
                    return FireOutcome::NoChange;
                };
                self.derive_role_edge(role, src0, tgt0, deps)
            }
            // TODO(HF3): `≈` equality heads not yet realised — no-op
            // (sound for `Unsat`: an unenforced head only weakens the
            // theory).
            Atom::Equal(_, _) => FireOutcome::NoChange,
        }
    }

    /// Add a derived role edge `role(src, tgt)` between two existing
    /// nodes (the head of a chain / transitivity clause). Mirrors the
    /// edge bookkeeping of [`Self::fire_exists`] but adds NO new node.
    ///
    /// SOUNDNESS:
    /// - **Polarity normalisation.** Clause roles are already
    ///   `canon_role`'d, so `role` is canonical. The engine's edges are
    ///   always stored *forward* (`Named`), with inverse satisfied via
    ///   `preds` at match time. So an inverse head `R⁻(src,tgt)` is the
    ///   forward edge `R(tgt,src)` — store it flipped.
    /// - **Backjump deps (the centerpiece).** A chain-derived edge runs
    ///   between two *pre-existing* nodes, neither born to carry the
    ///   clause body's dep-set. `clause_body_deps` reconstructs deps from
    ///   bound nodes' `birth_deps`; an edge carries none. So fold `deps`
    ///   into the edge *target*'s `birth_deps`. The edge is only ever
    ///   traversed with the target as a bound node (forward: target is the
    ///   role-atom's bound successor; inverse-via-preds: the stored
    ///   target — original `src` — is the source-side, also bound), so
    ///   `clause_body_deps` then always includes `deps`. Widening
    ///   `birth_deps` only *reduces* backjumping ⇒ sound (the same
    ///   argument `merge_with_cause` relies on), and never causes a MISS.
    /// - **Termination.** Each `(role, src, tgt)` edge is added at most
    ///   once (dedup below). Finite nodes ⇒ finite edges. Blocking is
    ///   untouched (no node is created).
    ///
    /// The edge event wakes the readers of the edge in both directions, so an
    /// inverse super-role propagates like a named one.
    fn derive_role_edge(
        &mut self,
        role: Role,
        src: HNode,
        tgt: HNode,
        deps: DepSet,
    ) -> FireOutcome {
        // Store the edge forward: an inverse head `R⁻(src,tgt)` is the
        // forward edge `R(tgt,src)`.
        let (rstore, from, to) = if role.is_inverse() {
            (role.flip(), tgt, src)
        } else {
            (role, src, tgt)
        };
        let from = self.resolve(from);
        let to = self.resolve(to);
        // Dedup: skip if an identical forward edge already exists (exact
        // role id + endpoints). Conservative — we only skip the exact
        // edge, never a merely sub/super-role one, so no derivation is
        // lost.
        if self.nodes[from.index()].edges.iter().any(|(er, t)| {
            *t == to && er.is_inverse() == rstore.is_inverse() && er.role_id() == rstore.role_id()
        }) {
            return FireOutcome::NoChange;
        }
        self.nodes[from.index()].edges.push((rstore, to));
        self.nodes[to.index()].preds.push((rstore, from));
        // Edge-dep fold (backjump soundness centerpiece — see fn docs).
        // Fold into BOTH endpoints' `birth_deps`: the edge can be matched
        // forward (target `to` bound) OR via `preds` (source `from`
        // bound), so whichever endpoint a later clause binds, its
        // `birth_deps` then carries `deps`. Widening only reduces
        // backjumping ⇒ sound; can never cause a MISS.
        let bf = self.nodes[from.index()].birth_deps.union(deps);
        self.nodes[from.index()].birth_deps = bf;
        let bt = self.nodes[to.index()].birth_deps.union(deps);
        self.nodes[to.index()].birth_deps = bt;
        // Shadow: mirror the birth_deps fold at both endpoints.
        if self.shadow_dep_probe {
            self.nodes[from.index()].shadow_birth_deps =
                self.nodes[from.index()].shadow_birth_deps.union(deps);
            self.nodes[to.index()].shadow_birth_deps =
                self.nodes[to.index()].shadow_birth_deps.union(deps);
        }
        self.worklist.push(Event::Edge(from, rstore, to));
        FireOutcome::Changed
    }

    // #754: A cyclic existential can propagate a different label back on
    // every turn. Prove a bounded prefix of these consequences from the
    // filler alone, so that blocking sees them before extending the path.
    // No graph labels or branch choices participate in this derivation.
    fn filler_consequences(&self, seed: ClassId, depth: usize, fuel: &mut usize) -> Vec<ClassId> {
        let mut labels = vec![seed];
        let mut pos = 0;
        while pos < labels.len() && *fuel > 0 {
            let label = labels[pos];
            pos += 1;
            let ids = self.indexes.x_trigger.get(label.index() as usize);
            for &ci in ids.into_iter().flatten() {
                if *fuel == 0 {
                    return labels;
                }
                *fuel -= 1;
                let rule = self.clause(ci);
                if !rule
                    .body
                    .iter()
                    .all(|trigger| matches!(trigger, Atom::Class(class_id, X) if labels.contains(class_id)))
                {
                    continue;
                }
                match rule.head.as_slice() {
                    [Atom::Class(class_id, X)] if !labels.contains(class_id) => {
                        labels.push(*class_id);
                    }
                    [Atom::Exists(role, class_id, X)] if depth > 0 => {
                        for child in self.filler_consequences(*class_id, depth - 1, fuel) {
                            let key = child.index() as usize;
                            let ix = &self.indexes;
                            for (own, values) in [(true, 0), (false, self.value_degree(child))] {
                                *fuel = fuel.saturating_sub(values);
                                let at_x = ix.x_trigger.get(key).filter(|_| own);
                                let read = ix.succ_trigger.get(key).filter(|_| !own);
                                let at_x = at_x.into_iter().flatten().copied();
                                let read = read.into_iter().flatten().map(|r| r.ci as usize);
                                for j in at_x.chain(read) {
                                    if *fuel == 0 {
                                        return labels;
                                    }
                                    *fuel -= 1;
                                    let cl = self.clause(j);
                                    let [Atom::Class(out, target)] = cl.head.as_slice() else {
                                        continue;
                                    };
                                    let ([
                                        Atom::Class(trigger, source),
                                        Atom::Role(edge, from, to),
                                    ]
                                    | [
                                        Atom::Role(edge, from, to),
                                        Atom::Class(trigger, source),
                                    ]) = cl.body.as_slice()
                                    else {
                                        continue;
                                    };
                                    if *trigger != child || source == target || labels.contains(out)
                                    {
                                        continue;
                                    }
                                    if (target == from
                                        && source == to
                                        && role_matches(*role, *edge, self.sub_roles.as_ref()))
                                        || (target == to
                                            && source == from
                                            && role_matches(
                                                role.flip(),
                                                *edge,
                                                self.sub_roles.as_ref(),
                                            ))
                                    {
                                        labels.push(*out);
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            *fuel = fuel.saturating_sub(self.value_degree(label));
        }
        labels
    }

    /// The fuel [`Self::filler_consequences`] charges for `c`'s value disjointness: one
    /// per pair, as for the clause it stands for.
    fn value_degree(&self, c: ClassId) -> usize {
        self.value_disjoint
            .as_ref()
            .map_or(0, |(v, _)| v.degree(c.index()))
    }

    /// `∃role.cls` at `src`: reuse an existing role-successor that
    /// already carries `cls`; otherwise (if `src` isn't blocked)
    /// create trigger fresh successor seeded with `cls`.
    fn fire_exists(&mut self, src: HNode, role: Role, cls: ClassId, deps: DepSet) -> FireOutcome {
        // Witness reuse: any role-matching successor already in cls.
        // Resolve-on-read (advisor §4): a folded witness is read via its
        // representative. No-op / byte-identical when the flag is off.
        let resolve_reads = self.inverse_func_merge;
        let has_witness = self.nodes[src.index()].edges.iter().any(|(er, t)| {
            let t = if resolve_reads { self.resolve(*t) } else { *t };
            role_matches(*er, role, self.sub_roles.as_ref()) && self.nodes[t.index()].has(cls)
        });
        if has_witness {
            return FireOutcome::NoChange;
        }
        if self.is_blocked(src) {
            // Blocked: the witness ancestor already realises this
            // existential; don't generate.
            self.note_blocked_gen(src);
            return FireOutcome::NoChange;
        }
        let succ = self.new_node();
        self.nodes[succ.index()].birth_deps = deps;
        // Shadow: new successor birth_deps = deps (same as real).
        if self.shadow_dep_probe {
            self.nodes[succ.index()].shadow_birth_deps = deps;
        }
        self.set_parent(succ, src);
        self.nodes[succ.index()].parent_role = Some(role);
        if let Some(ix) = self.block_index.as_mut() {
            ix.entry(role).or_default().push(succ);
        }
        self.nodes[src.index()].edges.push((role, succ));
        self.nodes[succ.index()].preds.push((role, src));
        // The new edge fires role-triggered clauses at `src`; the seed
        // label fires the successor's clauses (and, via Event::Label,
        // back-prop at `src`).
        self.worklist.push(Event::Edge(src, role, succ));
        // The seed label inherits the ∃'s body dep-set.
        self.add_label(succ, cls, deps);
        // Only after a refused return. Each proof starts from the new
        // witness's own seed, so inherits exactly the existential's deps.
        // Limit both recursion and trigger visits. Exhaustion simply
        // leaves further propagation to the ordinary worklist.
        if self.equal_parent_labels && self.saw_backwards_obligation {
            for c in self.filler_consequences(cls, 5, &mut 8192) {
                self.add_label(succ, c, deps);
            }
        }
        FireOutcome::Changed
    }

    /// Record `a ≠ b` (`HF3a`), resolved to representatives. Idempotent.
    /// Test-only: production `≠` pairs come from `generate_at_least`, which
    /// pushes them directly (its successors are fresh, so no scan is needed).
    #[cfg(test)]
    fn add_neq(&mut self, a: HNode, b: HNode) {
        let (a, b) = (self.resolve(a), self.resolve(b));
        if a == b {
            return;
        }
        let pair = (a.min(b), a.max(b));
        if !self.neq.contains(&pair) {
            self.neq.push(pair);
        }
    }

    /// Whether `a ≠ b` is forced. Resolves both args *and* each stored
    /// pair through the merge union-find, so the relation stays correct
    /// after merges without rewriting the store.
    fn are_neq(&self, a: HNode, b: HNode) -> bool {
        let (ra, rb) = (self.resolve(a), self.resolve(b));
        if ra == rb {
            return false;
        }
        self.neq.iter().any(|&(p, q)| {
            let (rp, rq) = (self.resolve(p), self.resolve(q));
            (rp == ra && rq == rb) || (rp == rb && rq == ra)
        })
    }

    /// `HF3a` `≥n role.qual` generation at `x`: create `n` fresh,
    /// pairwise-`≠` `role`-successors seeded with `qual`. Deterministic
    /// (not a branch point), so it runs in the Horn fixpoint via
    /// [`Self::apply_head_atom`]. Three guards, in order: **count-based**
    /// (skip if `x` already has `n` distinct `qual`-successors — the
    /// load-bearing one for performance), **fire-once** per
    /// `(role, qual, n)` (regen defense), and **blocking** (a blocked
    /// node generates nothing — termination). An inverse `role` is
    /// generated the same way: each fresh node hangs off `x` by an
    /// `R⁻`-labelled edge, which is how `fire_exists` already builds an
    /// `∃R⁻` witness, and `distinct_role_succ` counts it. This used to be
    /// skipped, which left a plain Horn head `≥n R⁻` silently unenforced
    /// and let the run end in a trusted `Sat` (#190 gap 1).
    fn generate_at_least(
        &mut self,
        x: HNode,
        role: Role,
        qual: Option<ClassId>,
        n: u32,
        deps: DepSet,
    ) -> FireOutcome {
        if n == 0 {
            return FireOutcome::NoChange;
        }
        let x = self.resolve(x);
        // Count-based guard: if `x` already has `n` distinct `qual`-R-
        // successors (e.g. from `∃`), `≥n` is already satisfied — don't
        // generate. This keeps cardinality-rich refutations (pizza
        // `InterestingPizza`, which already has its toppings via `∃`)
        // from ballooning the `≤n` merge tree past the search budget.
        // `distinct_role_succ` resolves through the merge map.
        //
        // Regen-hole invariant (verified by probes A–D in tests):
        // count-based skip + generate-`n`-fresh + fire-once-only-on-fire
        // jointly avoid an incomplete `Sat`. Generation never sets
        // fire-once without also adding the `≠`-witnesses, so once it has
        // fired a later `≤n` merge can't drop `distinct < n`; and if it
        // was *skipped*, fire-once is unset, so the rule can still fire
        // after a merge reduces the count. Scope of this claim: HF3a
        // (no nominal-induced cardinality, anywhere blocking) — not a
        // general SROIQ termination theorem.
        if self.distinct_role_succ(x, role, qual).len() >= n as usize {
            return FireOutcome::NoChange;
        }
        let key = (role, qual, n);
        if self.nodes[x.index()].at_least_done.contains(&key) {
            return FireOutcome::NoChange;
        }
        if self.is_blocked(x) {
            self.note_blocked_gen(x);
            return FireOutcome::NoChange;
        }
        self.nodes[x.index()].at_least_done.push(key);
        let mut fresh = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let succ = self.new_node();
            self.nodes[succ.index()].birth_deps = deps;
            // Shadow: new successor birth_deps = deps (same as real).
            if self.shadow_dep_probe {
                self.nodes[succ.index()].shadow_birth_deps = deps;
            }
            self.set_parent(succ, x);
            self.nodes[succ.index()].parent_role = Some(role);
            if let Some(ix) = self.block_index.as_mut() {
                ix.entry(role).or_default().push(succ);
            }
            self.nodes[x.index()].edges.push((role, succ));
            self.nodes[succ.index()].preds.push((role, x));
            self.worklist.push(Event::Edge(x, role, succ));
            if let Some(q) = qual {
                self.add_label(succ, q, deps);
            }
            fresh.push(succ);
        }
        // The successors were created just above, so they are their own
        // representatives and no stored pair can mention them: push the pairs
        // directly. A duplicate scan here is O(|neq|) per pair, which made
        // a large `≥n` cost O(n² · |neq|) (`ore_ont_5107` spent 97% of a 9 s run
        // there, overrunning its 5 ms pair deadlines).
        debug_assert!(fresh.iter().all(|&f| self.resolve(f) == f));
        self.neq
            .reserve(fresh.len() * fresh.len().saturating_sub(1) / 2);
        for i in 0..fresh.len() {
            for j in (i + 1)..fresh.len() {
                let (a, b) = (fresh[i], fresh[j]);
                self.neq.push((a.min(b), a.max(b)));
            }
        }
        FireOutcome::Changed
    }

    /// `HF4a` NN-rule: node `n` just gained the singleton nominal `c`, so
    /// any *other* node also carrying `{c}` is the same individual and
    /// must merge into `n` (a forced merge — clashes if they are `≠`,
    /// which is exactly how `≥2 R.{o}` becomes unsat). Deterministic, so
    /// it runs in the Horn fixpoint on the triggering `Label` event.
    ///
    /// `HF4b` (the deferred cousins) turns out to be achieved by
    /// composition, not extra rules — verified by three probes:
    /// nominal-under-`∀` propagation works because `∀R.{o}` clausifies
    /// to `R(x,y) → {o}(y)`, whose `Label` event triggers this rule;
    /// nominal-aware blocking is moot because same-nominal nodes *merge*
    /// rather than one blocking the other; and multi-predecessor merge
    /// needs no in-edge redirect because each `{o}` node back-propagates
    /// to its own predecessor *before* the merge collapses identity. The
    /// in-edge redirect would still be principled for inverse-heavy
    /// ontologies with post-merge label derivation (corpus-inert, no
    /// constructible canary fails) — deliberately not built on
    /// speculation; revisit when HF2 double-blocking exercises in-edges.
    fn apply_nn_rule(&mut self, n: HNode, c: ClassId) -> FireOutcome {
        if !self.is_nominal(c) {
            return FireOutcome::NoChange;
        }
        let rn = self.resolve(n);
        let other = if self.nn_index {
            let found = self.nn_other_holder(rn, c);
            debug_assert_eq!(
                found,
                self.nn_other_holder_scan(rn, c),
                "NN index diverged from the scan"
            );
            found
        } else {
            self.nn_other_holder_scan(rn, c)
        };
        match other {
            Some(m) => {
                // Merge-causation dep: the two nodes coincide *because*
                // both carry the singleton `{c}`, so the merge depends on
                // every decision that placed `{c}` on either node — the
                // union of `c`'s dep-set at both. Folding this into the
                // copied labels (via `merge_with_cause`) makes a later
                // clause that propagates a copied label carry the
                // deciding-disjunct dep, so backjumping stops at the
                // disjunct (closes residuals A + B at the source).
                let cause = self.nodes[rn.index()]
                    .deps_of(c)
                    .union(self.nodes[m.index()].deps_of(c));
                if self.merge_with_cause(rn, m, cause) {
                    FireOutcome::Clash
                } else {
                    // Belt-and-suspenders: also taint the survivor so a
                    // clash *directly on* the merged node falls back to
                    // chronological backtracking even if some label's
                    // causation was not captured above. (The source fix
                    // in `merge_with_cause` is the primary guard;
                    // `nn_tainted` covers the direct-clash case.)
                    let surv = self.resolve(rn);
                    self.nodes[surv.index()].nn_tainted = true;
                    // Shadow: record the NN-merge causation in the survivor's
                    // shadow_merge_cause so the clash probe can see the precise
                    // dep that nn_tainted conservatively collapses to ALL.
                    if self.shadow_dep_probe {
                        let si = &mut self.nodes[surv.index()];
                        si.shadow_merge_cause = si.shadow_merge_cause.union(cause);
                    }
                    FireOutcome::Changed
                }
            }
            None => FireOutcome::NoChange,
        }
    }

    /// Whether a deadline, not `max_iters`, bounds `horn_fixpoint` right now.
    fn deadline_bounds_fixpoint(&self) -> bool {
        self.deadline_bounded_fixpoint && self.fixpoint_deadline && self.deadline.is_some()
    }

    /// #564 merge-churn guard: since `base` (the node, merge and NN-guard-refusal
    /// counts when this `horn_fixpoint` began), the fixpoint built at least
    /// [`MERGE_CHURN_FLOOR`] nodes, merged at least 15/16 as many away, and the NN
    /// guard refused a blocker at least once per 16 nodes built. That is a cycle
    /// blocking cannot stop (the NN guard refuses the blocker, rightly) and that a
    /// deadline-free run would never leave: each ghost makes every later step slower.
    /// A fixpoint that converges keeps most of what it builds; one that folds what it
    /// builds into nominals (`hasValue` over a seeded `ABox`) is not refused blockers,
    /// since its nodes merge before anything tries to block them. The caller gets
    /// `Stalled`, so this can only turn a verdict into a fall-through, never into
    /// `Sat` or `Unsat`.
    fn merge_churn(&self, base: ChurnBase) -> bool {
        self.merge_churn_guard && self.churned_since(base)
    }

    /// The counts the #564 churn predicate measures from: nodes, merges, NN-guard
    /// refusals and pruned nodes, now.
    fn churn_base(&self) -> ChurnBase {
        (
            self.nodes.len(),
            self.merges_done,
            self.stats.nn_guard_refusals,
            self.stats.pruned_subtrees,
        )
    }

    /// The #564 churn predicate since `base` (see [`Self::churn_base`]), whatever the
    /// flag says. Meaningful only over a stretch with no `restore`: one
    /// `horn_fixpoint`, or one #376 re-fire loop.
    ///
    /// The refusals it reads are NN-guard refusals, plus (#680,
    /// `RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`) the nodes pruned by a merge into a
    /// nominal-carrying node (#675), but only once the stretch has built
    /// [`PRUNE_CHURN_GROWTH`] times the nodes it started with. With the #675
    /// nominal-parent guard on, a generate / merge into the nominal / prune cycle prunes
    /// the nodes the NN guard used to refuse, so a predicate that read only refusals
    /// never fired and the fixpoint ran to the deadline (#680's S2: 35,573 nodes built,
    /// 35,573 merges, 11,858 pruned, 0 NN-guard refusals). A prune alone is not
    /// evidence of a cycle: the consistency wedge makes every `ABox` individual a
    /// nominal, and a finite `ABox` whose individuals each build, merge and prune a few
    /// nodes looks the same over one fixpoint (Fable's `adv_N` review inputs:
    /// 2,912 built, 2,735 merged from 1,001 nodes). The growth condition separates a
    /// regeneration, which grows without bound from a small start, from per-individual
    /// work, which stays within a small multiple of the nodes present at the start.
    fn churned_since(&self, base: ChurnBase) -> bool {
        let built = self.nodes.len().saturating_sub(base.0) as u64;
        let merged = self.merges_done.saturating_sub(base.1);
        let mut refused = self.stats.nn_guard_refusals.saturating_sub(base.2);
        if self.churn_counts_prunes && built >= (base.0 as u64).saturating_mul(PRUNE_CHURN_GROWTH) {
            refused = refused.saturating_add(self.stats.pruned_subtrees.saturating_sub(base.3));
        }
        built >= MERGE_CHURN_FLOOR as u64
            && merged.saturating_mul(16) >= built.saturating_mul(15)
            && refused.saturating_mul(16) >= built
    }

    /// #620 `RUSTDL_WEDGE_REFIRE_BOUND` (default ON): whether the #376 re-fire loop in
    /// `run_reseed_net`, at pass `passes`, must stop with `Stalled`. Only in a decide
    /// with no deadline; a deadline already ends the loop, and budgeted runs (the CLI's
    /// default among them) stay as they were. Counts and traces the stop.
    ///
    /// The loop runs one `horn_fixpoint` per pass, and each takes a fresh churn
    /// baseline. Under a generation order that fires ordinary generators before the
    /// nominal-target one, the r-cycle `ABox` form ran it for 13 h: every pass unblocked
    /// one node and built three that merged away, so no single fixpoint reached the
    /// #564 floor. Two stops, both over this one loop, which has no `restore` inside,
    /// so the #564 predicate keeps its meaning:
    ///
    /// - **churn** (also needs `RUSTDL_WEDGE_MERGE_CHURN_GUARD`): the #564 predicate
    ///   since the loop began. It stops that run after about 45 passes and counts
    ///   in `merge_churn_stops`, so `classify --json` attributes the stall.
    /// - **a pass cap**, [`REFIRE_PASS_CAP`]: the general bound for this loop, which had
    ///   no bound on its iterations. Elsewhere, a `horn_fixpoint` with no deadline is
    ///   step-capped, the branch and partition recursions lower the depth, and the
    ///   leaf re-examination and the #480 park fallback run once. Not covered: the
    ///   unit-force step in `solve_inner` recurses at the same depth and relies on the
    ///   graph being finite, which an NN-guard churn breaks. A review probe did not
    ///   make it loop, but nothing here bounds it. The search can also still be
    ///   exponential. At the CLI's defaults, where this loop runs under a deadline,
    ///   every one of the 46,267 loops over the 448 ORE ontologies with a nominal ran
    ///   a single pass (2026-11-27; 45 cut at 32 s, 9 rejected), so the cap leaves
    ///   three orders of magnitude of headroom.
    ///
    /// `Stalled` is never `Sat`, and every caller already handles it (the deadline and
    /// the step cap return it).
    fn refire_bound_hit(&mut self, base: ChurnBase, passes: usize) -> bool {
        if !self.refire_bound || self.deadline.is_some() {
            return false;
        }
        let churn = self.merge_churn_guard && self.churned_since(base);
        if !churn && passes <= self.refire_pass_cap {
            return false;
        }
        if churn {
            self.stats.merge_churn_stops += 1;
        } else {
            self.stats.refire_cap_stops += 1;
        }
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!(
                "wedge: re-fire bound stopped a deadline-free decide after {passes} passes \
                 ({} nodes built, {} merged; {})",
                self.nodes.len() - base.0,
                self.merges_done - base.1,
                if churn { "churn" } else { "pass cap" }
            );
        }
        true
    }

    /// The lowest-index representative other than `rn` carrying nominal `c`,
    /// by scanning every node. The reference the index must agree with.
    fn nn_other_holder_scan(&self, rn: HNode, c: ClassId) -> Option<HNode> {
        (0..self.nodes.len())
            .map(|i| HNode(u32::try_from(i).expect("fits u32")))
            .find(|&m| self.resolve(m) == m && m != rn && self.nodes[m.index()].has(c))
    }

    /// [`Self::nn_other_holder_scan`] through `nn_holders`: same predicate, same
    /// lowest-index choice, over the nodes that have carried `c` instead of all
    /// nodes. The scan was O(nodes) per nominal label event, which on an `ABox`
    /// graph of ~28k individuals was ~45% of the classify consistency probe
    /// (`ore_ont_10073`).
    fn nn_other_holder(&mut self, rn: HNode, c: ClassId) -> Option<HNode> {
        let (start, count) = self.nominals?;
        if self.nn_holders.is_none() {
            let mut holders: Vec<Vec<HNode>> = vec![Vec::new(); count as usize];
            for (i, node) in self.nodes.iter().enumerate() {
                for l in &node.labels {
                    if let Some(k) = l.index().checked_sub(start)
                        && k < count
                    {
                        holders[k as usize].push(HNode(u32::try_from(i).expect("fits u32")));
                    }
                }
            }
            self.nn_holders = Some(holders);
            self.nn_log.clear();
        }
        let k = c.index().checked_sub(start)? as usize;
        let holders = self.nn_holders.as_ref()?.get(k)?;
        holders
            .iter()
            .copied()
            .filter(|&m| {
                m.index() < self.nodes.len()
                    && self.resolve(m) == m
                    && m != rn
                    && self.nodes[m.index()].has(c)
            })
            .min()
    }

    /// The open-rule scans' deadline probe, read every
    /// `OPEN_SCAN_DEADLINE_STRIDE` nodes. Those scans walk every node and call
    /// `is_blocked` on each, which is quadratic in the graph, and they never
    /// read the clock: on `ore_ont_15635`, once the consistency probe's graph
    /// reached ~247k nodes, one `find_open_disjunction` ran 177 s past a 3 s
    /// budget. On a passed deadline this sets `match_deadline_hit`, the scan
    /// returns `None`, and `solve_inner` then concludes `Stalled` rather than
    /// `Sat`.
    fn open_scan_deadline_passed(&self, idx: usize) -> bool {
        if !idx.is_multiple_of(OPEN_SCAN_DEADLINE_STRIDE) || !self.open_scan_deadline {
            return self.match_deadline_hit.get() && self.open_scan_deadline;
        }
        let Some(dl) = self.deadline else {
            return false;
        };
        if Instant::now() >= dl {
            self.match_clock_cut.set(true);
            self.match_deadline_hit.set(true);
        }
        self.match_deadline_hit.get()
    }

    /// Number of nodes in the completion graph (diagnostic).
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Class labels of the root node — the derived subsumers of the root
    /// concept, for EL-closure cross-checks. Resolves the root through the
    /// merge union-find first: a `≤n` merge can fold node 0 into another
    /// representative, so reading `self.nodes[0].labels` directly would be
    /// stale after such a merge.
    #[must_use]
    pub fn root_labels(&self) -> &[ClassId] {
        &self.nodes[self.resolve(HNode(0)).index()].labels
    }

    /// #667 D': on a seeded engine, individual `i`'s labels (through the union-find) and
    /// whether its node has any edge, predecessor or merge.
    #[must_use]
    pub fn individual_summary(&self, i: u32) -> (Vec<ClassId>, bool) {
        let n = HNode(i);
        if n.index() >= self.nodes.len() {
            return (Vec::new(), true);
        }
        let r = self.resolve(n);
        let node = &self.nodes[r.index()];
        let linked = r != n || !node.edges.is_empty() || !node.preds.is_empty();
        (node.labels.clone(), linked)
    }

    /// #667 D': whether some node among the first `n` (on a seeded engine, the
    /// individuals) has an open disjunction: a non-Horn clause whose body matches there
    /// and none of whose head disjuncts holds. Read after `saturate_base`: such a base
    /// leaves `ABox` case analysis to every probe.
    #[must_use]
    pub fn individual_has_open_disjunction(&self, n: usize) -> bool {
        let n = n.min(self.nodes.len());
        let lists: Vec<(usize, Option<ClassId>)> = self
            .indexes
            .nonhorn
            .iter()
            .chain(self.extra_indexes.nonhorn.iter())
            .copied()
            .collect();
        (0..n).any(|idx| {
            let node = HNode(u32::try_from(idx).unwrap_or(u32::MAX));
            if self.resolve(node) != node {
                return false;
            }
            lists.iter().any(|&(ci, anchor)| {
                if anchor.is_some_and(|a| !self.nodes[idx].has(a)) || self.is_tautology_clause(ci) {
                    return false;
                }
                self.match_body(ci, node)
                    .is_some_and(|bs| bs.iter().any(|b| !self.any_head_satisfied(ci, node, b)))
            })
        })
    }

    /// #667 D': in one pass, every live (representative) node's nominal ids in
    /// `[start, start + count)` with that node's labels.
    #[must_use]
    pub fn live_nominal_labels(&self, start: u32, count: u32) -> Vec<(u32, Vec<ClassId>)> {
        let end = start.saturating_add(count);
        let mut out = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let n = HNode(u32::try_from(i).unwrap_or(u32::MAX));
            if self.resolve(n) != n {
                continue;
            }
            for c in &node.labels {
                if (start..end).contains(&c.index()) {
                    out.push((c.index(), node.labels.clone()));
                }
            }
        }
        out
    }

    /// #533: the nominal classes (ids in `[start, start + count)`, the range
    /// [`Self::with_nominals`] takes) that some live node of the current completion
    /// carries, sorted and duplicate-free. Empty means the completion shares no
    /// element with the named individuals, so it can be united disjointly with any
    /// model of the full `KB` (`ABox` included); one that touches a nominal cannot,
    /// since a fact about an individual the engine was not given, or one that applies
    /// only on a node this completion lacks, may contradict it.
    ///
    /// Merged-away nodes are skipped: `merge_with_cause` copies their labels onto the
    /// survivor, so counting them would change nothing. No test pins the `resolve`
    /// filter; a sabotage that drops it passes the suite.
    #[must_use]
    pub fn live_labels_in(&self, start: u32, count: u32) -> Vec<u32> {
        let end = start.saturating_add(count);
        let mut out: Vec<u32> = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let n = HNode(u32::try_from(i).unwrap_or(u32::MAX));
            if self.resolve(n) == n {
                out.extend(
                    node.labels
                        .iter()
                        .map(|c| c.index())
                        .filter(|c| (start..end).contains(c)),
                );
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// #896: the labels and roles of this graph, to tell which parts of the ontology it
    /// touches. Pruned nodes are included: that can only make it touch more.
    #[must_use]
    pub fn touched(&self) -> owl_dl_core::clause_coverage::Graph<'_> {
        let live = |&(i, _): &(usize, &HyperNode)| {
            let n = HNode(u32::try_from(i).unwrap_or(u32::MAX));
            self.resolve(n) == n
        };
        let nodes = || self.nodes.iter().enumerate().filter(live);
        owl_dl_core::clause_coverage::Graph::new(
            nodes().map(|(_, n)| n.labels.as_slice()).collect(),
            nodes()
                .flat_map(|(_, n)| n.edges.iter().chain(&n.preds))
                .map(|(r, _)| r.role_id())
                .collect(),
        )
    }

    /// Give up ([`HyperResult::Stalled`]) after this many clause matches.
    pub fn stop_after_matches(&mut self, most: u64) {
        self.most_matches = most;
    }

    /// The seed (root) node — node `0`, where [`Self::new`] asserts the
    /// probed concept. Callers in other crates cannot name `HNode`
    /// directly, so this hands them the root to pass to
    /// [`Self::backfold_derived`].
    #[must_use]
    pub fn root_node(&self) -> HNode {
        HNode(0)
    }
}

/// Clauses to fire, each with its root.
type FireList = SmallVec<[(usize, HNode); 8]>;

/// Append `fire` unless it is there already. Firing twice is harmless, so the check
/// stops at a length where it would cost more than it saves.
fn push_new(out: &mut FireList, fire: (usize, HNode)) {
    if out.len() > 64 || !out.contains(&fire) {
        out.push(fire);
    }
}

enum FireOutcome {
    Clash,
    Changed,
    NoChange,
}

/// The fixed structure of a body match: the role atoms, a
/// topological evaluation order over them, and the class-on-successor
/// constraints. Built once per `match_body` call, borrowed by the
/// recursive [`HyperEngine::enumerate_matches`].
struct MatchPlan<'p> {
    role_atoms: &'p [(Role, Var, Var)],
    order: &'p [usize],
    other_classes: &'p [(ClassId, Var)],
    /// See [`ClauseMatchPlan::filters`] — role atoms checked at the leaf.
    filters: &'p [usize],
    /// `RUSTDL_HYPER_EDGE_PIN`: `binding` arrives holding the new edge's
    /// endpoints for some non-`X` variables. `false` on every unpinned match, which
    /// keeps the hot loop's extra work to one branch per frame.
    pinned: bool,
}

/// Why [`eval_order`] refused a body. [`OrderReject::VarCap`] is the variable
/// cap; [`OrderReject::Disconnected`] is a genuine shape restriction that
/// raising the cap cannot reach. Keeping them apart is what lets
/// `RUSTDL_TRACE_BODY_VARS=1` attribute a never-firing clause.
///
/// A third variant, `NotTree`, was removed in the #90 fix: a body whose role
/// atom targets an already-bound variable — a self-loop `R(y,y)`, a join
/// `R(X,y) ∧ S(X,y)`, a cycle-closing leg — is no longer refused. Such an atom
/// is a FILTER (see [`ClauseMatchPlan::filters`]), and refusing it discarded the
/// whole clause, leaving its constraint silently unenforced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrderReject {
    /// The body's variable count exceeded [`max_body_vars`]. `vars` is the
    /// count at the moment of refusal (i.e. `cap + 1`), not the body's full
    /// requirement — see [`distinct_body_vars`] for that.
    VarCap { vars: usize, cap: usize },
    /// Some role atom's source variable is unreachable from `X`.
    Disconnected,
}

/// Total distinct variables a body mentions, counting `X`. Used only by the
/// `RUSTDL_TRACE_BODY_VARS` diagnostic, which needs the body's *full*
/// requirement rather than the cap-truncated count [`OrderReject::VarCap`]
/// carries. The same count the clausifier uses (`owl_dl_core::clause::distinct_vars`).
fn distinct_body_vars(role_atoms: &[(Role, Var, Var)]) -> usize {
    owl_dl_core::clause::distinct_vars(role_atoms.iter().map(|(_, u, v)| (*u, *v)))
}

/// Order role atoms so every atom's source variable is bound before
/// it (BFS from `X`). `Err` if the variables don't form a tree rooted
/// at `X` (unbindable source, duplicate target, or more than
/// [`max_body_vars`] vars) — an unsupported shape. The caller turns any
/// `Err` into the `None` that makes `match_body` skip the clause.
type EvalOrder = (SmallVec<[usize; 8]>, SmallVec<[usize; 2]>);

fn eval_order(role_atoms: &[(Role, Var, Var)]) -> Result<EvalOrder, OrderReject> {
    eval_order_with_cap(role_atoms, max_body_vars())
}

/// [`eval_order`] against an explicit cap. Split out so the unit tests can
/// exercise the ordering logic at widths the shipped cap refuses — that is what
/// establishes the buffers spill *correctly* rather than truncate, which is the
/// whole FP-safety question for raising the cap.
fn eval_order_with_cap(
    role_atoms: &[(Role, Var, Var)],
    cap: usize,
) -> Result<EvalOrder, OrderReject> {
    // The scratch buffers stay inline for the ordinary 1–3-var body and spill
    // to the heap above that (`SmallVec` grows; it is not a fixed array), so a
    // raised `cap` costs an allocation, never correctness.
    let mut bound: SmallVec<[Var; 8]> = smallvec![X];
    let mut order: SmallVec<[usize; 8]> = SmallVec::with_capacity(role_atoms.len());
    let mut used: SmallVec<[bool; 8]> = SmallVec::from_elem(false, role_atoms.len());
    let mut filters: SmallVec<[usize; 2]> = SmallVec::new();
    while order.len() + filters.len() < role_atoms.len() {
        let mut progressed = false;
        for (i, (_, u, v)) in role_atoms.iter().enumerate() {
            if used[i] || !bound.contains(u) {
                continue;
            }
            if bound.contains(v) {
                // Both endpoints bound ⇒ nothing to enumerate: this atom is a
                // CHECK that the edge exists, not a tree edge. It used to be
                // `Err(NotTree)`, which threw away the WHOLE clause — so a
                // self-loop `R(y,y)` (#90), a join `R(X,y) ∧ S(X,y)` and a
                // cycle-closing leg were all silently unenforced rather than
                // refused loudly. `enumerate_matches` evaluates these at the
                // leaf, beside `other_classes`.
                used[i] = true;
                filters.push(i);
                progressed = true;
                continue;
            }
            used[i] = true;
            bound.push(*v);
            order.push(i);
            progressed = true;
            if bound.len() > cap {
                return Err(OrderReject::VarCap {
                    vars: bound.len(),
                    cap,
                });
            }
        }
        if !progressed {
            // Remaining atoms have unbindable sources (disconnected
            // from `X`). Unsupported.
            return Err(OrderReject::Disconnected);
        }
    }
    Ok((order, filters))
}

/// Resolve a clause variable to a graph node: `X` is the match root
/// `xnode`; any other variable is looked up in `binding`. `None` if an
/// unbound non-`X` variable (e.g. a head var with no body role atom).
fn resolve_var(v: Var, xnode: HNode, binding: &[(Var, HNode)]) -> Option<HNode> {
    if v == X {
        Some(xnode)
    } else {
        binding.iter().find(|(bv, _)| *bv == v).map(|&(_, n)| n)
    }
}

/// An `edge` satisfies a `wanted` role atom when their polarities agree
/// and the edge's role is a sub-role of (or equal to) the wanted role.
/// `R ⊑ S` implies `R⁻ ⊑ S⁻`, so the same-polarity + sub-role-id test
/// covers both axes. With no hierarchy (`None`), this is reflexive —
/// equal ids only, the pre-HF2 behaviour.
fn role_matches(edge: Role, wanted: Role, sub_roles: Option<&RoleHierarchy>) -> bool {
    // #177: with a hierarchy, matching is the SIGNED inclusion, which subsumes
    // every case the old three-step test accepted — same-id symmetric at any
    // polarity (symmetry seeds `p ≡ p⁻`), and same-polarity id-space sub-roles
    // (every id edge is seeded signed with its mirror) — and additionally the
    // polarity-CROSSING inclusions the id-space hierarchy could not express:
    // `r ⊑ s`, `Inverse(s, t)`, `t ⊑ u` makes an `r`-edge read backwards a
    // `u`-edge (`r⁻ ⊑ s⁻ ⊑ t ⊑ u`), which is the SWEET `Range(setRelation)`
    // mechanism owning 49% of the remaining ORE misses. Sound: each closure
    // edge is an asserted axiom, its mirror (`R ⊑ S ⟹ R⁻ ⊑ S⁻`), or an
    // inverse-pair identity, so an accepted edge is genuinely entailed to
    // carry the wanted role — and `match_body` re-verifies bindings anyway.
    match sub_roles {
        Some(h) => h.is_signed_sub(edge, wanted),
        None => edge == wanted,
    }
}

/// The [`HyperNode::label_sig`] bit for class `c`.
fn label_bit(c: ClassId) -> u64 {
    1u64 << (c.index() % 64)
}

/// [`HyperNode::label_sig`] recomputed from scratch.
fn label_sig_of(labels: &[ClassId]) -> u64 {
    labels.iter().fold(0, |s, &c| s | label_bit(c))
}

/// `a ⊆ b` for sorted-by-index class-id slices.
fn subset_sorted(a: &[ClassId], b: &[ClassId]) -> bool {
    let mut bi = b.iter();
    'outer: for x in a {
        for y in bi.by_ref() {
            if y.index() == x.index() {
                continue 'outer;
            }
            if y.index() > x.index() {
                return false;
            }
        }
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::{ClassId, Role, RoleId};

    fn cls(i: u32) -> ClassId {
        ClassId::new(i)
    }

    /// A star of `n` role atoms out of `X`, i.e. a variable-tree body with
    /// `n + 1` distinct variables — the shape
    /// `∃r1.A1 ⊓ … ⊓ ∃rn.An ⊑ …` clausifies to.
    fn star_body(n: u32) -> Vec<(Role, Var, Var)> {
        (0..n)
            .map(|i| (Role::Named(RoleId::new(i)), X, i + 1))
            .collect()
    }

    /// Data property `d` = role 0, object property `r` = role 1, class 1 a data range.
    fn value_sort() -> std::sync::Arc<owl_dl_core::ValueSort> {
        let mut v = owl_dl_core::Vocabulary::new();
        v.intern_role("d");
        v.intern_role("r");
        v.intern_class("U");
        v.intern_class(&format!("{}k", owl_dl_core::DKEY_IRI_PREFIX));
        std::sync::Arc::new(owl_dl_core::ValueSort::new(&v, ["d"], |_| false))
    }

    /// #915: a value gets no clause on every individual, Horn or not, and the two checks
    /// of a finished graph agree with the search. An individual gets them all, and a clause
    /// on data ranges reaches a value.
    #[test]
    fn a_clause_on_every_individual_spares_a_value() {
        let (d, r) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (u, key, not_key) = (cls(0), cls(1), cls(5));
        let clause = |body: Vec<Atom>, head| DlClause { body, head };
        let on_u = || vec![Atom::Class(u, X)];
        let clauses = [
            clause(on_u(), vec![Atom::Exists(d, key, X)]),
            clause(on_u(), vec![Atom::Exists(d, not_key, X)]),
            clause(on_u(), vec![Atom::Exists(d, cls(7), X)]),
            clause(on_u(), vec![Atom::Exists(r, cls(2), X)]),
            clause(vec![], vec![Atom::Class(cls(3), X)]),
            clause(vec![], vec![Atom::Class(cls(4), X), Atom::Class(cls(6), X)]),
            clause(vec![], vec![Atom::Class(key, X), Atom::Class(not_key, X)]),
        ];
        let mut e = HyperEngine::new(&clauses, u)
            .with_double_blocking()
            .with_value_sort(value_sort());
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.nodes.len(), 5);
        for node in e.nodes.iter() {
            let value = node.parent_role == Some(d);
            assert_eq!(node.has(cls(3)), !value);
            assert_eq!(node.has(cls(4)) || node.has(cls(6)), !value);
            assert!(node.has(key) || node.has(not_key));
        }
        let ix = block_validate::ValidateIndex::build(&e);
        assert_eq!(e.validate_blocks(&ix), BlockExitVerdict::Validated);
        let unravelled = e.check_unravelling(&ix, u64::MAX);
        assert!(
            matches!(unravelled, unravel::Unravelled::Holds),
            "{unravelled:?}"
        );
    }

    /// #915: with anywhere blocking an individual labelled like an older value is not
    /// blocked by it: the disjunction on every individual was never open at the value.
    #[test]
    fn a_value_blocks_no_individual() {
        let (d, r) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (u, key) = (cls(0), cls(1));
        let clause = |body: Vec<Atom>, head| DlClause { body, head };
        let on_u = || vec![Atom::Class(u, X)];
        let clash = |c| clause(vec![Atom::Class(c, X), Atom::Class(key, X)], vec![]);
        let clauses = [
            clause(on_u(), vec![Atom::Exists(d, key, X)]),
            clause(on_u(), vec![Atom::Exists(r, key, X)]),
            clause(vec![], vec![Atom::Class(cls(2), X), Atom::Class(cls(3), X)]),
            clash(cls(2)),
            clash(cls(3)),
        ];
        let mut e = HyperEngine::new(&clauses, u).with_value_sort(value_sort());
        assert_eq!(e.decide(64), HyperResult::Unsat);
        let mut e = HyperEngine::new(&clauses[..1], u).with_value_sort(value_sort());
        assert_eq!(e.decide(64), HyperResult::Sat);
    }

    /// #915: a stored graph keeps its values apart from its individuals.
    #[test]
    fn a_value_of_a_snapshot_is_still_a_value() {
        let d = Role::Named(RoleId::new(0));
        let (u, key) = (cls(0), cls(1));
        let clauses = [
            DlClause {
                body: vec![Atom::Class(u, X)],
                head: vec![Atom::Exists(d, key, X)],
            },
            DlClause {
                body: vec![],
                head: vec![Atom::Class(cls(2), X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, u).with_value_sort(value_sort());
        assert_eq!(e.decide(64), HyperResult::Sat);
        let stored = e.satisfiability_snapshot(u).expect("Sat");
        let mut e = HyperEngine::from_snapshot(&clauses, &stored);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let value = e.nodes.iter().find(|n| n.has(key)).expect("the value");
        assert!(!value.has(cls(2)));
    }

    /// `eval_order` refuses an over-cap body through the VARIABLE branch,
    /// distinguishably from its two shape branches. The `vars`/`cap` payload is
    /// what `RUSTDL_TRACE_BODY_VARS` attribution rests on, and a cap refusal
    /// mis-labelled `NotTree` would make the diagnostic lie.
    fn assert_var_cap_refusal(n: u32) {
        match eval_order(&star_body(n)) {
            Err(OrderReject::VarCap { vars, cap }) => {
                assert_eq!(cap, MAX_BODY_VARS, "unexpected effective cap");
                assert_eq!(
                    vars,
                    cap + 1,
                    "refusal should fire the instant the cap is passed"
                );
            }
            other => panic!("expected a VarCap refusal for {n} role atoms, got {other:?}"),
        }
    }

    #[test]
    fn eval_order_accepts_up_to_the_cap_and_refuses_past_it() {
        // `bound` starts holding `X`, so `n` successors means `n + 1` vars: the
        // largest accepted star has `MAX_BODY_VARS - 1` role atoms.
        let widest_ok = u32::try_from(MAX_BODY_VARS - 1).expect("cap fits u32");
        let (order, filters) =
            eval_order(&star_body(widest_ok)).expect("at-cap body must be accepted");
        assert_eq!(order.len(), widest_ok as usize);
        assert!(
            filters.is_empty(),
            "a star body has no already-bound targets"
        );
        assert_var_cap_refusal(widest_ok + 1);
    }

    /// The scratch buffers in `eval_order` are `SmallVec`s, not fixed arrays, so
    /// a body far wider than any inline capacity must still be ordered
    /// CORRECTLY once the cap admits it — it spills to the heap rather than
    /// truncating or corrupting. This is the load-bearing check behind "raising
    /// the cap is perf-only for the buffers": 40 vars is 5× the inline `[Var; 8]`.
    #[test]
    fn eval_order_orders_a_far_wider_body_correctly_when_admitted() {
        // A CHAIN, presented in REVERSE, at 40 variables — 5× the `[Var; 8]`
        // inline capacity and well past `WIDE_BODY_VARS`. Every atom must be
        // ordered after its predecessor, so a buffer that truncated or
        // corrupted on spill shows up as a wrong `order` (or a bogus refusal),
        // not merely as a slow one.
        let n: u32 = 40;
        let mut reversed: Vec<(Role, Var, Var)> = (0..n)
            .map(|i| (Role::Named(RoleId::new(i)), i, i + 1))
            .collect();
        reversed.reverse();
        let (order, filters) =
            eval_order_with_cap(&reversed, 64).expect("well-formed 41-var chain");
        assert!(
            filters.is_empty(),
            "a chain body has no already-bound targets"
        );
        // `reversed[k]` is atom `n-1-k`, so a correct BFS from `X` emits
        // indices n-1, n-2, …, 0.
        let expect: Vec<usize> = (0..n as usize).rev().collect();
        assert_eq!(order.to_vec(), expect);
        // The shipped cap refuses exactly this body — that refusal is what the
        // lever withholds, and it is a VarCap refusal, not a shape complaint.
        assert!(matches!(
            eval_order(&reversed),
            Err(OrderReject::VarCap { .. })
        ));
        // A star of the same width spills identically.
        let wide_star = star_body(n);
        assert_eq!(
            eval_order_with_cap(&wide_star, 64)
                .expect("well-formed 41-var star")
                .0
                .to_vec(),
            (0..n as usize).collect::<Vec<_>>()
        );
    }

    /// The lever's own value: `WIDE_BODY_VARS` must admit the 12-variable body
    /// `ore_ont_10140` and the committed synthetic both need. A cap of 16 that
    /// silently behaved like 8 would leave every measurement in
    /// `docs/2026-08-03-max-body-vars.md` meaningless.
    #[test]
    fn wide_cap_admits_the_twelve_variable_body_the_default_refuses() {
        let body = star_body(11);
        assert_eq!(distinct_body_vars(&body), 12);
        assert!(matches!(
            eval_order_with_cap(&body, MAX_BODY_VARS),
            Err(OrderReject::VarCap { .. })
        ));
        assert!(eval_order_with_cap(&body, WIDE_BODY_VARS).is_ok());
    }

    /// `distinct_body_vars` reports the body's FULL requirement, not the
    /// cap-truncated count the refusal carries. Without this the trace would
    /// under-report how far over the cap an ontology actually sits — the exact
    /// figure the audit needed (`ore_ont_10140` needs 12, not 9).
    #[test]
    fn distinct_body_vars_counts_the_full_requirement() {
        assert_eq!(distinct_body_vars(&[]), 1, "a body on X alone has one var");
        assert_eq!(distinct_body_vars(&star_body(11)), 12);
        let chain: Vec<(Role, Var, Var)> = (0..11)
            .map(|i| (Role::Named(RoleId::new(i)), i, i + 1))
            .collect();
        assert_eq!(distinct_body_vars(&chain), 12);
    }

    /// The remaining shape refusal must stay distinguishable from the cap —
    /// raising the cap cannot reach it, so conflating them would make the lever
    /// look applicable where it is not.
    #[test]
    fn shape_refusals_are_not_reported_as_the_cap() {
        let r = Role::Named(RoleId::new(0));
        // A source unreachable from X: still refused, and NOT as the cap.
        assert_eq!(eval_order(&[(r, 7, 8)]), Err(OrderReject::Disconnected));
    }

    /// A role atom whose target is ALREADY BOUND is a filter, not a refusal
    /// (#90). This test previously asserted `Err(NotTree)` for the join below —
    /// it was pinning the defect, since refusing the body threw the clause away
    /// and left its constraint unenforced.
    #[test]
    fn an_already_bound_target_becomes_a_filter_not_a_refusal() {
        let r = Role::Named(RoleId::new(0));
        let s = Role::Named(RoleId::new(1));
        // Join: `R(X,1) ∧ S(X,1)` — the second atom checks the edge.
        let (order, filters) = eval_order(&[(r, X, 1), (s, X, 1)]).expect("join is supported");
        assert_eq!(order.as_slice(), &[0], "only the first atom binds `1`");
        assert_eq!(filters.as_slice(), &[1], "the second atom is a filter");

        // Self-loop on the root: `R(X,X)` — the #90 shape outside any `∀`.
        let (order, filters) = eval_order(&[(r, X, X)]).expect("self-loop is supported");
        assert!(order.is_empty(), "a self-loop binds nothing");
        assert_eq!(filters.as_slice(), &[0]);

        // Self-loop on a successor: `P(X,y) ∧ R(y,y)` — the #90 shape under `∀`.
        let (order, filters) =
            eval_order(&[(r, X, 1), (s, 1, 1)]).expect("successor self-loop is supported");
        assert_eq!(order.as_slice(), &[0]);
        assert_eq!(filters.as_slice(), &[1]);
    }

    /// Assert that the sparse per-pair delta for `extra` (appended after
    /// `base`) is entry-for-entry equivalent to what a FULL
    /// `build_clause_indexes` / `build_disjoint_pairs` over `base ++ [extra]`
    /// produces — the §5.3 correctness gate for the classify clause-index
    /// amortization (`x_trigger` AND `match_plans` per advisor B1, plus every
    /// other trigger family, `nonhorn`, `empty_body`, and disjoint pairs).
    fn assert_delta_matches_full_build(base: &[DlClause], extra: &DlClause) {
        let mut all: Vec<DlClause> = base.to_vec();
        all.push(extra.clone());
        let full = build_clause_indexes(&all, None);
        let delta = build_clause_index_delta(base.len(), std::slice::from_ref(extra), None);
        let ci = base.len();
        // B1: the appended clause's match plan must be present in the delta
        // and identical to the full build's entry at the same clause id.
        assert_eq!(
            full.match_plans[ci], delta.match_plans[0],
            "match_plans[{ci}] differs between full build and delta"
        );
        // Every dense trigger family: the full build's entries with id >= ci
        // (i.e. the extra clause's contributions) must equal the delta's
        // sparse entries, key by key — no missing AND no spurious keys.
        type Family<'a> = (&'a str, &'a [Vec<usize>], &'a [(usize, Vec<usize>)]);
        let families: [Family<'_>; 3] = [
            ("x_trigger", &full.x_trigger, &delta.x_trigger),
            ("role_trigger", &full.role_trigger, &delta.role_trigger),
            (
                "inverse_first_trigger",
                &full.inverse_first_trigger,
                &delta.inverse_first_trigger,
            ),
        ];
        for (name, full_t, delta_t) in families {
            for (key, bucket) in full_t.iter().enumerate() {
                let expect: Vec<usize> = bucket.iter().copied().filter(|&c| c >= ci).collect();
                let got: Vec<usize> = ClauseIndexDelta::trigger_pos(delta_t, key)
                    .map_or_else(Vec::new, |p| delta_t[p].1.clone());
                assert_eq!(expect, got, "{name}[{key}] extra entries differ");
            }
            for (key, cis) in delta_t {
                assert!(
                    *key < full_t.len() && !cis.is_empty(),
                    "{name}: delta key {key} not present in the full build"
                );
            }
        }
        for (key, bucket) in full.succ_trigger.iter().enumerate() {
            let expect = bucket.iter().copied().filter(|r| r.ci as usize >= ci);
            let got = triggered(&[], &delta.succ_trigger, key);
            assert!(expect.eq(got), "succ_trigger[{key}] differs");
        }
        for (key, bucket) in full.role_back_trigger.iter().enumerate() {
            let expect = bucket.iter().copied().filter(|r| r.ci as usize >= ci);
            let got = triggered(&[], &delta.role_back_trigger, key);
            assert!(expect.eq(got), "role_back_trigger[{key}] differs");
        }
        // Non-Horn scan list and empty-body list.
        let expect_nonhorn: Vec<(usize, Option<ClassId>)> = full
            .nonhorn
            .iter()
            .copied()
            .filter(|&(c, _)| c >= ci)
            .collect();
        assert_eq!(expect_nonhorn, delta.nonhorn, "nonhorn entries differ");
        let expect_empty: Vec<usize> = full
            .empty_body
            .iter()
            .copied()
            .filter(|&c| c >= ci)
            .collect();
        assert_eq!(expect_empty, delta.empty_body, "empty_body entries differ");
        // Disjoint pairs: base ∪ delta must equal the full build's set (the
        // read is `base.contains || delta.contains` — advisor B4).
        let full_dis = build_disjoint_pairs(&all);
        let base_dis = build_disjoint_pairs(base);
        let mut union = base_dis;
        union.extend(delta.disjoint_pairs.iter().copied());
        assert_eq!(full_dis, union, "disjoint pairs differ");
    }

    /// §5.3 equivalence gate: for each of the six per-pair clause shapes the
    /// classify subsumption oracle appends (plan §4 delta table), the sparse
    /// The BASE-LENGTH BOUNDARY of the shipped per-pair delta path
    /// (`HyperCache::decide_with_stats`, v0.3.39).
    ///
    /// **Why this exists.** `clause(ci)` / `match_plan(ci)` branch-route on
    /// `ci < self.clauses.len()` and index `extra_*[ci - base]`. The only thing
    /// tying the routing base to the `base_len` the delta was BUILT at is a pair
    /// of `debug_assert_eq!`s in [`HyperEngine::new_with_prebuilt_extras`] — and
    /// `debug_assert` is compiled OUT of release, which is where classify runs.
    /// A misdirected edit to that arithmetic PANICKED on `ore_ont_10019` in a
    /// release build with **no in-tree test catching it**: the sibling
    /// `classify_extra_clause_delta_matches_full_index_build` compares the delta
    /// to a full rebuild but never drives the engine's boundary routing, and
    /// every clause-id it checks is computed from the same `base.len()` an
    /// off-by-one would corrupt on both sides.
    ///
    /// So this walks the engine over EVERY logical clause id — the last base id,
    /// the first extra id, and the last extra id are the three that an
    /// off-by-one moves — and demands the routed clause and match plan equal a
    /// full `base ++ extras` build. Non-vacuity was verified by INTRODUCING the
    /// **Non-vacuity, measured — 4 off-by-one variants introduced, all 4 now
    /// FAIL this test:** `ci - base + 1` in `clause`, `ci - base + 1` in
    /// `match_plan`, `build_clause_index_delta(base.len() - 1, ..)` at the
    /// caller, and `index_one_clause(.., base_len + i + 1, ..)` inside the delta
    /// builder. All four were also run in RELEASE, where the `debug_assert_eq!`s
    /// are compiled out — that is the profile the `ore_ont_10019` panic occurred
    /// in. The third and fourth SURVIVED the first version of this test (which
    /// only checked `clause`/`match_plan` routing, both positional and hence
    /// blind to a wrong `base_len`); the trigger-clause-id block below was added
    /// to catch them.
    #[test]
    fn engine_routes_every_clause_id_across_the_base_extra_boundary() {
        let q = cls(100);
        let r = Role::Named(RoleId::new(0));
        // Base spans several index families so a family mix-up cannot cancel out.
        let base: Vec<DlClause> = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Role(r, X, 1), Atom::Class(cls(2), 1)],
                head: vec![Atom::Class(cls(3), X)],
            },
            DlClause {
                body: vec![],
                head: vec![Atom::Class(cls(7), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(8), X), Atom::Class(cls(9), X)],
                head: vec![],
            },
        ];
        // Exactly the per-pair shapes `decide_with_stats` appends: a Q seed, a
        // Q→sub implication, a disjunctive one, and a ⊥-headed ¬sup clash.
        let extras: Vec<DlClause> = vec![
            DlClause {
                body: vec![],
                head: vec![Atom::Class(q, X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(cls(0), X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(cls(5), X), Atom::Class(cls(6), X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X), Atom::Class(cls(1), X)],
                head: vec![],
            },
        ];
        assert!(
            base.len() > 1 && extras.len() > 1,
            "the boundary is only observable with >1 clause on each side"
        );

        let mut all: Vec<DlClause> = base.clone();
        all.extend(extras.iter().cloned());
        let full_indexes = build_clause_indexes(&all, None);

        let delta = build_clause_index_delta(base.len(), &extras, None);
        let base_indexes = std::sync::Arc::new(build_clause_indexes(&base, None));
        let engine = HyperEngine::new_with_prebuilt_extras(
            &base,
            &extras,
            q,
            std::sync::Arc::clone(&base_indexes),
            std::sync::Arc::new(build_disjoint_pairs(&base)),
            delta,
        );

        assert_eq!(
            engine.num_clauses(),
            all.len(),
            "logical clause count must be base + extras"
        );
        // The whole range, so the three boundary ids are covered by construction
        // rather than by a hand-picked index that an off-by-one would also move.
        for (ci, expected) in all.iter().enumerate() {
            assert_eq!(
                engine.clause(ci),
                expected,
                "clause({ci}) routed to the wrong clause (base_len={}, extras={})",
                base.len(),
                extras.len()
            );
            assert_eq!(
                engine.match_plan(ci),
                full_indexes.match_plans[ci].as_ref(),
                "match_plan({ci}) disagrees with a full base++extras build"
            );
        }
        // TRIGGER CLAUSE IDS. `clause`/`match_plan` route POSITIONALLY
        // (`ci - base`), so they are blind to the delta having been built at the
        // WRONG `base_len` — verified by sabotage: `base.len() - 1` left the loop
        // above entirely green. What a wrong `base_len` corrupts is the clause
        // IDS recorded in the trigger buckets (`index_one_clause` stores
        // `base_len + i`), i.e. the engine looks up a valid-but-wrong clause. So
        // compare the base ∪ delta trigger ids against the full build, key by key.
        for (key, full_bucket) in full_indexes.x_trigger.iter().enumerate() {
            let mut got: Vec<usize> = base_indexes.x_trigger.get(key).cloned().unwrap_or_default();
            if let Some(pos) = ClauseIndexDelta::trigger_pos(&engine.extra_indexes.x_trigger, key) {
                got.extend(engine.extra_indexes.x_trigger[pos].1.iter().copied());
            }
            got.sort_unstable();
            let mut expect = full_bucket.clone();
            expect.sort_unstable();
            assert_eq!(
                expect, got,
                "x_trigger[{key}] clause ids differ from a full base++extras build \
                 — the delta was built at the wrong base length"
            );
        }
        // The ⊥-headed extra contributes a disjointness pair; it must be visible
        // through the base+delta overlay, at the delta end of the boundary.
        let (lo, hi) = if q.index() < cls(1).index() {
            (q.index(), cls(1).index())
        } else {
            (cls(1).index(), q.index())
        };
        assert!(
            engine.pair_disjoint(lo, hi),
            "the per-pair ⊥-headed clause's disjointness pair must be visible \
             through the overlay"
        );
        assert!(
            engine.pair_disjoint(cls(8).index(), cls(9).index()),
            "the BASE disjointness pair must still be visible"
        );
    }

    /// delta must index the clause exactly as a full rebuild would. The base
    /// includes one clause of every indexed kind so a family mix-up (e.g.
    /// x-vs-succ trigger) cannot cancel out.
    #[test]
    fn classify_extra_clause_delta_matches_full_index_build() {
        let q = cls(100); // fresh-Q analog
        let r = Role::Named(RoleId::new(0));
        let base: Vec<DlClause> = vec![
            // Horn class rule: A(X) → B(X)  (x_trigger)
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            // Back-prop: R(X,y) ∧ E(y) → F(X)  (role_trigger + succ_trigger)
            DlClause {
                body: vec![Atom::Role(r, X, 1), Atom::Class(cls(2), 1)],
                head: vec![Atom::Class(cls(3), X)],
            },
            // Disjunctive: C(X) → D(X) ∨ E(X)  (nonhorn)
            DlClause {
                body: vec![Atom::Class(cls(4), X)],
                head: vec![Atom::Class(cls(5), X), Atom::Class(cls(6), X)],
            },
            // Empty body: ⊤ → T(X)  (empty_body)
            DlClause {
                body: vec![],
                head: vec![Atom::Class(cls(7), X)],
            },
            // Base disjointness: P(X) ∧ Q(X) → ⊥  (disjoint_pairs)
            DlClause {
                body: vec![Atom::Class(cls(8), X), Atom::Class(cls(9), X)],
                head: vec![],
            },
        ];
        let shapes: Vec<DlClause> = vec![
            // 1. Q → sub
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            // 2. Q → D (sat_seed)
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(cls(2), X)],
            },
            // 3. Q → ∃R.t (exists_seed; heads are never indexed)
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Exists(r, cls(3), X)],
            },
            // 4. value_disjoint: a(X) ∧ b(X) → ⊥ (both atoms trigger + pair)
            DlClause {
                body: vec![Atom::Class(cls(10), X), Atom::Class(cls(11), X)],
                head: vec![],
            },
            // 5. ¬sup head-only (sup_neg expansion) — the disjunct atoms can
            //    be one (Horn) or several (non-Horn ⊔); cover the multi-atom
            //    variant here (the Horn variant is shapes 1/2).
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(cls(12), X), Atom::Class(cls(13), X)],
            },
            // 6. ¬sup empty-head clash: Q(X) ∧ sup(X) → ⊥
            DlClause {
                body: vec![Atom::Class(q, X), Atom::Class(cls(14), X)],
                head: vec![],
            },
        ];
        for (i, extra) in shapes.iter().enumerate() {
            eprintln!("shape {}", i + 1);
            assert_delta_matches_full_build(&base, extra);
        }
        // All six shapes appended together (the real per-pair composition):
        // the delta must match the full rebuild as a whole, too.
        let mut all = base.clone();
        all.extend(shapes.iter().cloned());
        let full = build_clause_indexes(&all, None);
        let delta = build_clause_index_delta(base.len(), &shapes, None);
        for (k, extra) in shapes.iter().enumerate() {
            let ci = base.len() + k;
            assert_eq!(
                full.match_plans[ci], delta.match_plans[k],
                "composed match_plans[{ci}]"
            );
            assert!(
                delta.match_plans[k].is_some() || extra.body.is_empty(),
                "every classify extra shape must yield a usable match plan"
            );
        }
        for (key, bucket) in full.x_trigger.iter().enumerate() {
            let expect: Vec<usize> = bucket
                .iter()
                .copied()
                .filter(|&c| c >= base.len())
                .collect();
            let got: Vec<usize> = ClauseIndexDelta::trigger_pos(&delta.x_trigger, key)
                .map_or_else(Vec::new, |p| delta.x_trigger[p].1.clone());
            assert_eq!(expect, got, "composed x_trigger[{key}]");
        }
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    #[allow(unsafe_code)]
    fn distinct_role_succ_counts_inverse_predecessors() {
        // Build a minimal engine graph directly via the private node/edge
        // API — this `tests` module is a descendant of the module that
        // defines `HyperEngine`/`HyperNode`/`HNode`, so it has access to
        // their private fields/methods (`new_node`, `.edges`, `.preds`)
        // without needing dedicated `for_test_*`/`push_test_*` helpers.
        //
        // Node `n` (the root) gets one forward `g`-edge to `m`, and one
        // incoming edge from `a` whose role flips to `g` (i.e. a stored
        // `g⁻` pred — the shape produced when `f ≡ g⁻` and `a —f→ n` is
        // asserted). Both `m` and `a` are genuine `g`-successors of `n`,
        // but counting the inverse pred (`a`) is gated behind
        // `RUSTDL_INVERSE_FUNC_MERGE` (default off; see
        // `crate::inverse_func_merge_enabled`), so this test opts in for
        // its duration.
        let key = "RUSTDL_INVERSE_FUNC_MERGE";
        // SAFETY: set_var is unsafe under edition 2024; restored before
        // returning. Not serialized against other tests via a mutex like
        // the reasoner-crate env-mutating tests do, since this crate's
        // test suite has no other test reading this var.
        let prior = std::env::var_os(key);
        unsafe {
            std::env::set_var(key, "1");
        }
        let g = Role::Named(RoleId::new(0));
        let mut eng = HyperEngine::new(&[], cls(0));
        let n = HNode(0); // root
        let m = eng.new_node();
        let a = eng.new_node();
        eng.nodes[n.index()].edges.push((g, m)); // n —g→ m  (n.edges)
        eng.nodes[n.index()].preds.push((g.flip(), a)); // incoming a —g⁻→ n  ⇒ n —g→ a (n.preds)
        let succ = eng.distinct_role_succ(n, g, None);
        unsafe {
            match &prior {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        assert_eq!(
            succ.len(),
            2,
            "n has two g-successors: m (edge) and a (inverse pred)"
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    #[allow(unsafe_code)]
    fn le1_merge_fires_across_inverse_edge_in_fixpoint() {
        // Incremental ≤1/functional merge must fire INSIDE `horn_fixpoint`
        // (via `process_event`), not only through the `solve`/`solve_at_most`
        // search layer. Graph shape (mirroring `funcmerge_inverse`):
        //   N —g→ M    (M carries Y)
        //   A —g⁻→ N   (an inverse-induced g-successor of N)
        //   Functional(g) on N  ⇒  ≤1 g
        // The two distinct g-successors {M, A} under `≤1 g` are entailed
        // equal, so the merge must fire and A's representative must carry Y.
        // Today the merge is routed through `solve`, so a bare `horn_fixpoint`
        // (`run`) does NOT fire it → RED until the incremental trigger lands.
        let key = "RUSTDL_INVERSE_FUNC_MERGE";
        // SAFETY: set_var is unsafe under edition 2024; restored before
        // returning. This crate's test suite has no other reader of this var.
        let prior = std::env::var_os(key);
        unsafe {
            std::env::set_var(key, "1");
        }
        let g = Role::Named(RoleId::new(0));
        let y = cls(1);
        let mut eng = HyperEngine::new(&[], cls(0));
        let n = HNode(0); // root
        let m = eng.new_node();
        let a = eng.new_node();
        // N —g→ M
        eng.nodes[n.index()].edges.push((g, m));
        eng.nodes[m.index()].preds.push((g, n));
        // A —g⁻→ N (mirror of an asserted `f ≡ g⁻` edge A —f→ N)
        eng.nodes[a.index()].edges.push((g.flip(), n));
        eng.nodes[n.index()].preds.push((g.flip(), a));
        // M carries Y; Functional(g) on N.
        eng.nodes[m.index()].add(y, DepSet::EMPTY);
        eng.nodes[n.index()].at_most.push((g, None, 1));
        let r = eng.run(FIXPOINT_ITERS);
        unsafe {
            match &prior {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        assert_eq!(r, HyperResult::Sat, "≤1 g merge of {{M,A}} is satisfiable");
        assert_eq!(
            eng.resolve(a),
            eng.resolve(m),
            "≤1 g must merge the two distinct g-successors A and M in the fixpoint"
        );
        assert!(
            eng.nodes[eng.resolve(a).index()].has(y),
            "after the merge, A's representative must carry Y"
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    #[allow(unsafe_code)]
    fn le1_merge_backprops_label_to_folded_node_predecessor() {
        // Review round 1: after a ≤1 merge folds node A into survivor M, a label
        // derived on the SURVIVOR must back-propagate to A's former PREDECESSOR
        // P. Back-prop (`succ_trigger` on `Event::Label`) reads only the
        // survivor's own `preds`, so unless the merge copies A's `preds` onto M
        // the label never reaches P — and on the pure-Horn single-drain path
        // (galen) there is no full reseed to recover it. This test drives the
        // event drain DIRECTLY (no `horn_fixpoint` reseed) to reproduce that
        // path; it FAILS without the preds-copy and PASSES with it.
        //
        //   Clause: r(x,y) ∧ e(y) → f(x)
        //   P —r→ A ; fold A into M ; add `e` to M ; expect `f` on P.
        let (r, e, f) = (Role::Named(RoleId::new(0)), cls(1), cls(2));
        // Y is body variable 1 (X is 0).
        let clauses = vec![DlClause {
            body: vec![Atom::Role(r, X, 1), Atom::Class(e, 1)],
            head: vec![Atom::Class(f, X)],
        }];
        let key = "RUSTDL_INVERSE_FUNC_MERGE";
        // SAFETY: set_var is unsafe under edition 2024; restored before return.
        let prior = std::env::var_os(key);
        unsafe {
            std::env::set_var(key, "1");
        }
        let mut eng = HyperEngine::new(&clauses, cls(0));
        let m = eng.new_node(); // HNode(1): survivor (lower index)
        let a = eng.new_node(); // HNode(2): folded node
        let p = eng.new_node(); // HNode(3): predecessor reachable only via A
        // P —r→ A
        eng.nodes[p.index()].edges.push((r, a));
        eng.nodes[a.index()].preds.push((r, p));
        // Clean slate for the manual single-drain.
        eng.worklist.clear();
        // Fold A into M (survivor = M). This is the ≤1 merge.
        assert!(
            !eng.merge_with_cause(m, a, DepSet::EMPTY),
            "merge must not clash"
        );
        // A label arrives on the SURVIVOR after the merge.
        eng.add_label(m, e, DepSet::EMPTY);
        // Drain WITHOUT re-seeding (the single-drain / galen path).
        while let Some(ev) = eng.worklist.pop() {
            assert!(
                !matches!(eng.process_event(ev), FireOutcome::Clash),
                "no clash expected on this fixture"
            );
        }
        unsafe {
            match &prior {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        assert!(
            eng.nodes[eng.resolve(p).index()].has(f),
            "a label on the survivor must back-propagate to the folded node's \
             predecessor P (needs the merge's preds-copy)"
        );
    }

    /// #669: the reverse half of an edge copied by a merge goes on the target's
    /// representative. Out of the in-edge absorption's reach (both of its gates off),
    /// only the out-edge copy can give the survivor its self-loop's `preds` entry; a
    /// raw write put it on the merged-away node, and an inverse role then missed the
    /// survivor as its own neighbour.
    #[test]
    fn a_merged_self_loop_is_its_own_inverse_neighbour() {
        let r = Role::Named(RoleId::new(0));
        let clauses: Vec<DlClause> = Vec::new();
        let mut eng = HyperEngine::new(&clauses, cls(0));
        eng.inverse_func_merge = false;
        eng.incremental_fixpoint = false;
        let a = eng.new_node();
        let b = eng.new_node();
        // b —r→ b
        eng.nodes[b.index()].edges.push((r, b));
        eng.nodes[b.index()].preds.push((r, b));
        assert!(
            !eng.merge_with_cause(a, b, DepSet::EMPTY),
            "merge must not clash"
        );
        assert!(
            eng.nodes[a.index()].preds.contains(&(r, a)),
            "the survivor carries the self-loop's reverse half: {:?}",
            eng.nodes[a.index()].preds
        );
    }

    /// Positive canary for the branch-free `∃`-composition back-fold: build the
    /// funcmerge-shaped `sat` graph — root `x : Eminence`, `x —g→ w`, `x —g→ u`,
    /// `u : TibialPlateau`, `Functional(g)` on `x` — so the deterministic `≤1`
    /// merge folds `u` into `w` and `w` gains `TibialPlateau`. Over that
    /// merge-enriched, branch-free (`branches_taken == 0`) Horn model,
    /// `backfold_derived` must recognize `TICE ≡ Eminence ⊓ ∃g.TibialPlateau`.
    #[test]
    #[allow(clippy::many_single_char_names)]
    #[allow(unsafe_code)]
    fn backfold_derives_defined_exists_over_forward_inverse_merge() {
        // The incremental `≤1`/functional merge inside `horn_fixpoint` is gated
        // on `inverse_func_merge`, read at construction — set it BEFORE `new`.
        let key = "RUSTDL_INVERSE_FUNC_MERGE";
        // SAFETY: set_var is unsafe under edition 2024; restored before return.
        let prior = std::env::var_os(key);
        unsafe {
            std::env::set_var(key, "1");
        }
        let g = Role::Named(RoleId::new(0));
        let eminence = cls(0);
        let tibial_plateau = cls(1);
        let tice = cls(2);
        let mut eng = HyperEngine::new(&[], eminence); // node 0 seeded : Eminence
        let x = HNode(0);
        let w = eng.new_node(); // HNode(1): survivor (lower index)
        let u = eng.new_node(); // HNode(2): folded, carries TibialPlateau
        // x —g→ w and x —g→ u (two distinct g-successors)
        eng.nodes[x.index()].edges.push((g, w));
        eng.nodes[w.index()].preds.push((g, x));
        eng.nodes[x.index()].edges.push((g, u));
        eng.nodes[u.index()].preds.push((g, x));
        // u : TibialPlateau ; Functional(g) on x ⇒ ≤1 g.
        eng.nodes[u.index()].add(tibial_plateau, DepSet::EMPTY);
        eng.nodes[x.index()].at_most.push((g, None, 1));
        let r = eng.run(FIXPOINT_ITERS);
        unsafe {
            match &prior {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
        assert_eq!(r, HyperResult::Sat, "≤1 g merge of {{w,u}} is satisfiable");
        assert_eq!(
            eng.stats().branches_taken,
            0,
            "the ≤1 merge is deterministic — no decisions taken"
        );
        assert!(
            eng.nodes[eng.resolve(u).index()].has(tibial_plateau),
            "the merge must transfer TibialPlateau onto w (survivor)"
        );
        let bodies = vec![DefinedBody {
            name: tice,
            atoms: vec![eminence],
            exists: vec![(g, tibial_plateau)],
        }];
        let genus = std::collections::HashMap::new();
        let derived = eng.backfold_derived(eng.root_node(), &bodies, &genus);
        assert!(
            derived.contains(&tice),
            "backfold must derive TICE ≡ Eminence ⊓ ∃g.TibialPlateau over the merge model, \
             got {derived:?}"
        );
    }

    /// FP tripwire — the load-bearing soundness gate. Force a genuinely-open
    /// disjunction `A ⊑ P ⊔ Q` where the engine takes the `P` branch, and
    /// `P ⊑ ∃g.F` gives the root a `g`-successor carrying `F`. The structural
    /// precondition of `D ≡ A ⊓ ∃g.F` then holds at the root **in the chosen
    /// branch** — but `A ⊑ D` is NOT entailed (the `Q` model has no `g.F`
    /// successor). Because the run branched (`branches_taken > 0`), the model is
    /// no longer the least Horn model, so `backfold_derived` MUST refuse to fire.
    /// This is genuinely non-vacuous: the precondition is asserted to hold, yet
    /// the gate suppresses the (unsound) derivation.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn backfold_does_not_fire_when_branched() {
        let g = Role::Named(RoleId::new(0));
        let a = cls(0);
        let p = cls(1);
        let q = cls(2);
        let f = cls(3);
        let d = cls(4);
        let clauses = vec![
            // A ⊑ P ⊔ Q  — a genuinely-open 2-disjunct head ⇒ forces a decision.
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(p, X), Atom::Class(q, X)],
            },
            // P ⊑ ∃g.F  — the chosen branch materialises a g-successor with F.
            DlClause {
                body: vec![Atom::Class(p, X)],
                head: vec![Atom::Exists(g, f, X)],
            },
        ];
        let mut eng = HyperEngine::new(&clauses, a);
        assert_eq!(
            eng.decide(64),
            HyperResult::Sat,
            "A is satisfiable (via P or Q)"
        );
        assert!(
            eng.stats().branches_taken > 0,
            "the open A ⊑ P ⊔ Q disjunction must have forced a branch decision"
        );
        let root = eng.root_node();
        let x = eng.resolve(root);
        // Non-vacuity: the structural precondition of D ≡ A ⊓ ∃g.F HOLDS in the
        // chosen branch (A present, a g-successor carries F) — so an ungated
        // rule WOULD (unsoundly) derive D here.
        assert!(eng.nodes[x.index()].has(a), "root carries A");
        assert!(
            !eng.distinct_role_succ(x, g, Some(f)).is_empty(),
            "chosen (P) branch gives the root a g-successor carrying F — precondition holds"
        );
        let bodies = vec![DefinedBody {
            name: d,
            atoms: vec![a],
            exists: vec![(g, f)],
        }];
        let genus = std::collections::HashMap::new();
        let derived = eng.backfold_derived(root, &bodies, &genus);
        assert!(
            derived.is_empty(),
            "branch-free gate MUST suppress the back-fold on a branched run \
             (A ⊑ D is not entailed — the Q model has no g.F), got {derived:?}"
        );
    }

    #[test]
    fn is_diverging_fires_only_on_no_progress() {
        assert!(is_diverging(5000, 4990, true)); // ~all failing at saturated depth
        assert!(!is_diverging(5000, 1000, true)); // progressing (restores ≪ branches)
        assert!(!is_diverging(5000, 4990, false)); // depth not saturated → not (yet) diverging
        assert!(!is_diverging(0, 0, true)); // empty window
    }

    #[test]
    fn horn_chain_derives_transitive_subsumers() {
        // A(x)→B(x), B(x)→C(x). Root A ⇒ root labels {A,B,C}, Sat.
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![Atom::Class(cls(2), X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.run(1024), HyperResult::Sat);
        assert_eq!(e.root_labels(), &[cls(0), cls(1), cls(2)]);
    }

    #[test]
    fn disjointness_clause_makes_root_unsat() {
        // A(x)→B(x), A(x)∧B(x)→⊥. Root A ⇒ Unsat.
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(0), X), Atom::Class(cls(1), X)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.run(1024), HyperResult::Unsat);
    }

    /// Soundness guard for `with_precise_card_deps` / `card_clash_deps`: the
    /// `≤n`-clash dep over-approx must NEVER change a verdict — it only prunes
    /// search via backjumping. This is the ONLY flag-ON tableau test (the other
    /// 96 run flag-OFF), so it pins the soundness property against refactors of
    /// `card_clash_deps`. Per `docs/backjump-reconcile-2026-06-06.md`.
    ///
    /// Unsat case exercising the pre-check NARROWING branch: `A ⊑ ∃R.B`,
    /// `A ⊑ ∃R.C`, `B ⊓ C ⊑ ⊥`, `A ⊑ ≤1 R` ⇒ two disjoint-labelled
    /// root-generated R-successors under `≤1` ⇒ Unsat via `forced_distinct_
    /// exceeds`. The succs are own-generated (own-succ guard passes), distinct
    /// via disjoint labels not `≠` (no fallback), and the `≤n` is derived
    /// directly (not merge-tainted) — so the over-approx branch is taken. The
    /// `A ⊑ D1 ⊔ D2` disjunction adds a decision the clash is independent of, so
    /// flag-ON backjumps past it and flag-OFF does not — the verdict must match.
    #[test]
    fn precise_card_deps_preserves_unsat_verdict() {
        let role = Role::Named(RoleId::new(0));
        let (a, b, c, d1, d2) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X), Atom::Class(c, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, None, 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
        ];
        let off = HyperEngine::new(&clauses, a).decide(64);
        let on = HyperEngine::new(&clauses, a)
            .with_precise_card_deps()
            .decide(64);
        assert_eq!(
            off,
            HyperResult::Unsat,
            "baseline: ≤1 R with two disjoint-labelled R-succs is Unsat"
        );
        assert_eq!(on, off, "precise-card-deps changed the verdict — UNSOUND");
    }

    /// Companion Sat case: same shape but `B`/`C` are NOT disjoint, so the two
    /// R-successors merge to satisfy `≤1 R` ⇒ Sat. Pins that the over-approx
    /// (and the `solve_at_most` fallback it does NOT touch) never flips a Sat to
    /// a spurious Unsat.
    #[test]
    fn precise_card_deps_preserves_sat_verdict() {
        let role = Role::Named(RoleId::new(0));
        let (a, b, c) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, None, 1, X)],
            },
        ];
        let off = HyperEngine::new(&clauses, a).decide(64);
        let on = HyperEngine::new(&clauses, a)
            .with_precise_card_deps()
            .decide(64);
        assert_eq!(off, HyperResult::Sat, "baseline: mergeable R-succs ⇒ Sat");
        assert_eq!(on, off, "precise-card-deps changed the verdict — UNSOUND");
    }

    /// `with_deadline_bounded_fixpoint`: a drain longer than `max_iters` runs to
    /// its end while a deadline bounds it, and stops at the cap otherwise (no
    /// deadline, the option off, or the fixpoint not reading the clock). A 100-clause told chain drained with a cap
    /// of 10 events.
    #[test]
    fn deadline_bounded_fixpoint_lifts_the_step_cap_only_under_a_deadline() {
        let clauses: Vec<DlClause> = (0..100)
            .map(|i| DlClause {
                body: vec![Atom::Class(cls(i), X)],
                head: vec![Atom::Class(cls(i + 1), X)],
            })
            .collect();
        let far = Instant::now() + std::time::Duration::from_secs(60);
        let run = |bounded: bool, deadline: Option<Instant>, clock: bool| {
            let mut engine = HyperEngine::new(&clauses, cls(0));
            if bounded {
                engine = engine.with_deadline_bounded_fixpoint();
            }
            engine.fixpoint_deadline = clock;
            engine.incremental_fixpoint = false;
            engine.deadline = deadline;
            engine.horn_fixpoint(10)
        };
        assert_eq!(run(true, Some(far), true), HyperResult::Sat);
        assert_eq!(run(true, None, true), HyperResult::Stalled);
        assert_eq!(run(false, Some(far), true), HyperResult::Stalled);
        // With the fixpoint's clock reads off, a deadline does not bound the
        // drain, so the cap must stay.
        assert_eq!(run(true, Some(far), false), HyperResult::Stalled);
    }

    /// `RUSTDL_NN_INDEX`: the index finds the same holder as the full scan
    /// through the three ways it changes after it is built. Nominals are class
    /// ids 10..12. The index is built by the first lookup, from labels written
    /// directly; later holders arrive through `add_label`; a restore drops the
    /// holders its branch added; and a merged-away node is not returned.
    #[test]
    fn nn_index_tracks_holders_like_the_scan() {
        let (a, b) = (cls(10), cls(11));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 2);
        eng.nn_index = true;
        let n1 = eng.new_node();
        let n2 = eng.new_node();
        let n3 = eng.new_node();
        // Written directly, as the seeded constructor does: the lazy build must see it.
        eng.nodes[n1.index()].add(a, DepSet::EMPTY);
        let check = |eng: &mut HyperEngine<'_>, rn: HNode, c: ClassId| {
            let scan = eng.nn_other_holder_scan(rn, c);
            assert_eq!(eng.nn_other_holder(rn, c), scan);
            scan
        };
        assert_eq!(check(&mut eng, n2, a), Some(n1));
        assert!(
            eng.nn_holders.is_some(),
            "the first lookup builds the index"
        );
        // A holder added after the build arrives through `add_label`.
        eng.add_label(n2, b, DepSet::EMPTY);
        assert_eq!(check(&mut eng, n3, b), Some(n2));
        // A restore drops the holder its branch added.
        let saved = eng.save();
        eng.add_label(n3, a, DepSet::EMPTY);
        assert_eq!(check(&mut eng, n1, a), Some(n3));
        eng.restore(saved);
        assert_eq!(check(&mut eng, n1, a), None);
        // A merged-away holder is skipped, the survivor is found.
        eng.add_label(n3, a, DepSet::EMPTY);
        eng.representative[n1.index()].set(n3);
        assert_eq!(check(&mut eng, n2, a), Some(n3));
        // Two live holders: the lowest index wins, as in the scan.
        let n4 = eng.new_node();
        eng.add_label(n2, a, DepSet::EMPTY);
        assert_eq!(check(&mut eng, n4, a), Some(n2));
    }

    /// #465: `resolve` halves paths through `&self`. A branch restore must bring the
    /// union-find back exactly, with no link the abandoned branch compressed: after
    /// merging, compressing, restoring and resolving, every node resolves to what it
    /// resolved to at the save, and nodes merged only inside the branch are their own
    /// representatives again.
    #[test]
    fn path_halving_is_invisible_after_a_restore() {
        let mut eng = HyperEngine::new(&[], cls(0));
        let n: Vec<HNode> = (0..6).map(|_| eng.new_node()).collect();
        // Before the save: n0 → n1 → n2 (each merge makes the first argument the
        // survivor). Resolve once so a compressed link is part of the saved state.
        assert!(!eng.merge(n[1], n[0]));
        assert!(!eng.merge(n[2], n[1]));
        assert_eq!(eng.resolve(n[0]), n[2]);
        let before: Vec<HNode> = n.iter().map(|&x| eng.resolve(x)).collect();
        let saved = eng.save();
        // Inside the branch: n2 → n3 → n4 → n5, then resolve from the far end of the
        // chain, which repoints n0, n1 and n3 past nodes that are unmerged at the save.
        assert!(!eng.merge(n[3], n[2]));
        assert!(!eng.merge(n[4], n[3]));
        assert!(!eng.merge(n[5], n[4]));
        assert_eq!(eng.resolve(n[0]), n[5]);
        assert_eq!(eng.resolve(n[1]), n[5]);
        // Precondition: halving inside the branch repointed n0 and n1 (both at n2
        // after the save) to n3, and n3 to n5, all nodes unmerged at the save.
        let rep = |x: HNode| eng.representative[x.index()].get();
        assert_eq!(
            (rep(n[0]), rep(n[1]), rep(n[3])),
            (n[3], n[3], n[5]),
            "precondition: halving must have rewritten these links inside the branch"
        );
        eng.restore(saved);
        let after: Vec<HNode> = n.iter().map(|&x| eng.resolve(x)).collect();
        assert_eq!(
            after, before,
            "a restore must undo every link the branch wrote"
        );
        for &x in &n[2..] {
            assert_eq!(
                eng.representative[x.index()].get(),
                x,
                "a node unmerged at the save must be its own representative again"
            );
        }
    }

    /// #465 cost pin, deterministic (counts work, not time). A nominal hub `w` with
    /// `≤1 r` reaches `m` through 1,000 dead `r`-preds: merged-away nodes chained one
    /// behind the other into `w`, as repeated NN-rule merges leave them. Before #465,
    /// one `nn_counted(m)` walked every chain to its end (~500,000 resolve steps) and
    /// re-counted `w`'s successors once per dead pred (1,000 calls). The per-`m` dedup
    /// counts once, and path halving keeps the walks short.
    #[test]
    fn nn_counted_work_is_bounded_on_a_dead_edge_hub() {
        let r = Role::Named(RoleId::new(0));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        let w = eng.new_node();
        eng.nodes[w.index()].add(cls(10), DepSet::EMPTY);
        eng.nodes[w.index()].at_most.push((r, None, 1));
        let m = eng.new_node();
        // Two live `r`-successors, so `w`'s `≤1` is over-full: no early `true`, and
        // `nn_counted` scans every pred.
        let other = eng.new_node();
        eng.nodes[w.index()].edges.push((r, m));
        eng.nodes[w.index()].edges.push((r, other));
        let ghosts: Vec<HNode> = (0..1000).map(|_| eng.new_node()).collect();
        for (i, &g) in ghosts.iter().enumerate() {
            let next = ghosts.get(i + 1).copied().unwrap_or(w);
            eng.representative[g.index()].set(next);
            eng.nodes[m.index()].preds.push((r, g));
        }
        RESOLVE_STEPS.with(|c| c.set(0));
        COUNT_SUCC_CALLS.with(|c| c.set(0));
        assert!(!eng.nn_counted(m));
        let steps = RESOLVE_STEPS.with(std::cell::Cell::get);
        let calls = COUNT_SUCC_CALLS.with(std::cell::Cell::get);
        assert_eq!(
            calls, 1,
            "w's successors are counted once, not once per dead pred"
        );
        assert!(
            steps < 20_000,
            "{steps} resolve steps: chains are walked without halving"
        );
    }

    /// #686: a 40-node generated chain into a nominal under `≤1 t⁻` (inverse-functional
    /// `t`) makes its top node a counted witness. #376's walk stopped at 4 steps.
    #[test]
    fn nn_counted_follows_a_long_chain_to_the_nominal_686() {
        let t = Role::Named(RoleId::new(0));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        eng.inverse_func_merge = true;
        let o = eng.new_node();
        eng.nodes[o.index()].add(cls(10), DepSet::EMPTY);
        let chain: Vec<HNode> = (0..40).map(|_| eng.new_node()).collect();
        for (i, &v) in chain.iter().enumerate() {
            let next = chain.get(i + 1).copied().unwrap_or(o);
            eng.nodes[v.index()].edges.push((t, next));
            eng.nodes[next.index()].preds.push((t, v));
            if next != o {
                eng.set_parent(next, v);
                eng.nodes[next.index()].parent_role = Some(t);
            }
        }
        for &v in chain.iter().chain([o].iter()) {
            eng.nodes[v.index()].at_most.push((t.flip(), None, 1));
        }
        assert!(
            eng.nn_counted(chain[0]),
            "the top of the chain is a counted witness"
        );
        assert!(
            eng.nn_counted(chain[35]),
            "and so is a node 5 steps from the nominal"
        );
        // Over-full: a second `t`-predecessor of `o` lifts the guard all the way up.
        let extra = eng.new_node();
        eng.nodes[extra.index()].edges.push((t, o));
        eng.nodes[o.index()].preds.push((t, extra));
        assert!(!eng.nn_counted(chain[0]), "an over-full `≤` counts nobody");
    }

    /// #686: the meaning of `nn_counted`, computed naively as a least fixpoint over
    /// every node (no region, no dedup, no early exit): `v` is counted iff some
    /// non-parent neighbour `w` of `v` carries a nominal or is counted, and a `≤` on
    /// `w` reads `v` with room. The reference for the differential test below.
    fn nn_counted_reference(eng: &HyperEngine<'_>, m: HNode) -> bool {
        let n = eng.nodes.len();
        let mut counted = vec![false; n];
        loop {
            let mut changed = false;
            for i in 0..n {
                let v = HNode(u32::try_from(i).expect("fits"));
                if counted[i] || eng.resolve(v) != v {
                    continue;
                }
                let node = &eng.nodes[i];
                let on_v = node.edges.iter().map(|&(e, w)| (e, w, true));
                let on_w = node
                    .preds
                    .iter()
                    .filter(|&&(e, w)| !(node.parent == Some(w) && node.parent_role == Some(e)))
                    .map(|&(e, w)| (e, w, false));
                let hit = on_v.chain(on_w).any(|(e, w, stored_on_v)| {
                    let w = eng.resolve(w);
                    w != v
                        && (eng.node_carries_nominal(w) || counted[w.index()])
                        && eng.nn_reads(v, w, e, stored_on_v)
                });
                if hit {
                    counted[i] = true;
                    changed = true;
                }
            }
            if !changed {
                return counted[eng.resolve(m).index()];
            }
        }
    }

    /// #465, #686: `nn_counted` (dedup, region walk, fixpoint) agrees with the naive
    /// fixpoint reference on random graphs. The graphs are dense in what the dedup collapses: merged-away
    /// nodes that resolve to one nominal, the same neighbour reached through
    /// different roles and from both sides, and `≤` constraints on nominals.
    #[test]
    fn nn_counted_agrees_with_the_undeduplicated_reference() {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move |bound: u32| -> u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            u32::try_from(state % u64::from(bound)).expect("bounded")
        };
        let roles = [
            Role::Named(RoleId::new(0)),
            Role::Named(RoleId::new(1)),
            Role::Named(RoleId::new(0)).flip(),
        ];
        let (nominal_start, nominal_count) = (10u32, 2u32);
        let (mut trues, mut checked) = (0usize, 0usize);
        for _ in 0..800 {
            let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(nominal_start, nominal_count);
            eng.inverse_func_merge = next(2) == 0;
            let n_u32 = 4 + next(10);
            let n_nodes = n_u32 as usize;
            let nodes: Vec<HNode> = (0..n_nodes).map(|_| eng.new_node()).collect();
            for &x in &nodes {
                for c in [1, 2, nominal_start, nominal_start + 1] {
                    if next(3) == 0 {
                        eng.nodes[x.index()].add(cls(c), DepSet::EMPTY);
                    }
                }
                if next(3) == 0 {
                    let r = roles[next(3) as usize];
                    let q = if next(2) == 0 {
                        None
                    } else {
                        Some(cls(1 + next(2)))
                    };
                    eng.nodes[x.index()].at_most.push((r, q, next(4)));
                }
            }
            for _ in 0..(2 * n_nodes + next(20) as usize) {
                let (a, b) = (nodes[next(n_u32) as usize], nodes[next(n_u32) as usize]);
                let r = roles[next(3) as usize];
                eng.nodes[a.index()].edges.push((r, b));
                eng.nodes[b.index()].preds.push((r, a));
                if eng.nodes[b.index()].parent.is_none() && next(2) == 0 {
                    eng.set_parent(b, a);
                    eng.nodes[b.index()].parent_role = Some(r);
                }
            }
            // Merge some nodes into later ones (acyclic), so many raw neighbours
            // resolve to one representative.
            for i in 0..n_nodes - 1 {
                if next(3) == 0 {
                    let j = i + 1 + next(u32::try_from(n_nodes - i - 1).expect("fits")) as usize;
                    let target = eng.resolve(nodes[j]);
                    if target != nodes[i] && eng.resolve(nodes[i]) == nodes[i] {
                        eng.representative[nodes[i].index()].set(target);
                    }
                }
            }
            for &m in &nodes {
                let got = eng.nn_counted(m);
                let want = nn_counted_reference(&eng, m);
                assert_eq!(got, want, "nn_counted({m:?}) diverged");
                trues += usize::from(want);
                checked += 1;
            }
        }
        // The generator must exercise both answers, or the test proves little.
        assert!(
            trues >= 200 && checked - trues >= 200,
            "{trues}/{checked} true"
        );
    }

    /// `RUSTDL_NN_INDEX` with `RUSTDL_NN_UNDO_LOG=0`: restoring a snapshot saved
    /// before the index existed drops the index, and the next lookup rebuilds it
    /// from the restored labels.
    /// #473's case 00939, minimised, as wedge clauses: `⊤ ⊑ C0 ⊔ C1`,
    /// `C0 ⊑ ∃r1.Q`, `Q ⊑ ∃r0.C0`, `C0 ⊑ C1`, `C1 ⊑ {a}`, seeded with `C0`.
    fn min_939_clauses() -> Vec<DlClause> {
        let (r0, r1) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (c0, c1, q, a) = (cls(0), cls(1), cls(2), cls(10));
        vec![
            DlClause {
                body: vec![],
                head: vec![Atom::Class(c0, X), Atom::Class(c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r1, q, X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Exists(r0, c0, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Class(c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(c1, X)],
                head: vec![Atom::Class(a, X)],
            },
        ]
    }

    /// #564: the F+IF nominal cascade with an `r`-cycle, satisfiability of `A`:
    /// `A ⊑ ∃t.B`, `B ⊑ ∃s⁻.{a}`, `B ⊑ ∃r.A`, `≤1 s` at `{a}` (`Functional(s)`),
    /// `≤1 t⁻` at `B` (`InverseFunctional(t)`). Every new `B` builds its `r`- and
    /// `s⁻`-successors before the nominal merge folds it into the first `B`, so each
    /// round leaves one fresh node, and the NN guard refuses the blocker.
    fn r_cycle_clauses() -> Vec<DlClause> {
        let (role_t, role_r, role_s) = (
            Role::Named(RoleId::new(0)),
            Role::Named(RoleId::new(1)),
            Role::Named(RoleId::new(2)),
        );
        let (class_a, class_b, nom) = (cls(0), cls(1), cls(10));
        vec![
            DlClause {
                body: vec![Atom::Class(class_a, X)],
                head: vec![Atom::Exists(role_t, class_b, X)],
            },
            // `∃r.A` before `∃s⁻.{a}`: deferred generation fires them in this order.
            DlClause {
                body: vec![Atom::Class(class_b, X)],
                head: vec![Atom::Exists(role_r, class_a, X)],
            },
            DlClause {
                body: vec![Atom::Class(class_b, X)],
                head: vec![Atom::Exists(role_s.flip(), nom, X)],
            },
            DlClause {
                body: vec![Atom::Class(nom, X)],
                head: vec![Atom::AtMost(role_s, None, 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(class_b, X)],
                head: vec![Atom::AtMost(role_t.flip(), None, 1, X)],
            },
        ]
    }

    /// #564 merge-churn guard: the fixpoint stops with `Stalled`
    /// once it has built `MERGE_CHURN_FLOOR` nodes and merged them all away. Without
    /// the guard the same fixpoint is still churning (nearly every node it built is
    /// a ghost) when a deadline cuts it, so the guard, not blocking, is what ends it;
    /// an unbounded run did not return.
    #[test]
    fn merge_churn_guard_ends_the_r_cycle_fixpoint() {
        let clauses = r_cycle_clauses();
        // As the classify wedge builds it.
        let engine = || {
            HyperEngine::new(&clauses, cls(0))
                .with_incremental_fixpoint()
                .with_double_blocking()
                .with_nominals(10, 1)
        };
        // #570's nominal-first order removes this churn at its root, so the guard is
        // pinned on the old order.
        let mut on = engine();
        on.nominal_gen_first = false;
        on.merge_churn_guard = true;
        // A long deadline only so that a broken guard fails here instead of hanging.
        let far = Instant::now() + std::time::Duration::from_secs(60);
        assert_eq!(
            on.decide_with_deadline(64, Some(far)),
            HyperResult::Stalled,
            "the guard stops it"
        );
        assert!(
            on.stats.merge_churn_stops > 0,
            "the guard fired, not the deadline"
        );

        let mut off = engine();
        off.nominal_gen_first = false;
        off.merge_churn_guard = false;
        let deadline = Instant::now() + std::time::Duration::from_millis(300);
        assert_eq!(
            off.decide_with_deadline(64, Some(deadline)),
            HyperResult::Stalled,
            "without the guard only the deadline stops it"
        );
        assert_eq!(off.stats.merge_churn_stops, 0);
        let live = (0..off.nodes.len())
            .filter(|&i| {
                let n = HNode(u32::try_from(i).expect("fits u32"));
                off.resolve(n) == n
            })
            .count();
        assert!(
            off.nodes.len() > 64 && live * 16 < off.nodes.len(),
            "precondition: it churned ({} built, {live} live)",
            off.nodes.len()
        );
    }

    /// #570: the r-cycle (and its variants) with the merge-churn guard OFF, as the
    /// classify wedge builds it. Returns `(verdict, nodes built, live nodes,
    /// merges)`.
    fn r_cycle_run(clauses: &[DlClause], nominal_first: bool) -> (HyperResult, usize, usize, u64) {
        let mut e = HyperEngine::new(clauses, cls(0))
            .with_incremental_fixpoint()
            .with_double_blocking()
            .with_nominals(10, 1);
        e.merge_churn_guard = false;
        e.nominal_gen_first = nominal_first;
        let deadline = Instant::now() + std::time::Duration::from_millis(500);
        let r = e.decide_with_deadline(64, Some(deadline));
        let live = (0..e.nodes.len())
            .filter(|&i| {
                let n = HNode(u32::try_from(i).expect("fits u32"));
                e.resolve(n) == n
            })
            .count();
        (r, e.nodes.len(), live, e.merges_done)
    }

    /// #570: with nominal generators first, each new `B` merges into `a`'s `s`-
    /// successor before `∃r.A` fires, which then finds that node's `r`-successor as
    /// its witness. The fixpoint ends `Sat` on a handful of nodes, with no guard.
    /// On the old order the same run is still churning at the deadline.
    #[test]
    fn nominal_generators_first_end_the_r_cycle_without_churn() {
        let clauses = r_cycle_clauses();
        let (r, built, live, merges) = r_cycle_run(&clauses, true);
        assert_eq!(
            r,
            HyperResult::Sat,
            "built {built}, live {live}, merges {merges}"
        );
        assert!(
            built <= 10,
            "a handful of nodes, not churn: built {built}, live {live}"
        );
        assert!(merges > 0, "the nominal merge happened");
        let (r, built, live, _) = r_cycle_run(&clauses, false);
        assert_eq!(r, HyperResult::Stalled, "old order: churns to the deadline");
        assert!(
            built > 64 && live * 16 < built,
            "old order churned: built {built}, live {live}"
        );
    }

    /// #570 control: with `∃s⁻.{a}` listed before `∃r.A`, the old FIFO order
    /// already fires the nominal generator first, and the fixpoint converges with
    /// the flag off too. The positive above depends on the clause order, which is
    /// what the flag removes.
    #[test]
    fn r_cycle_with_the_nominal_generator_listed_first_converges_either_way() {
        let mut clauses = r_cycle_clauses();
        clauses.swap(1, 2);
        for flag in [true, false] {
            let (r, built, live, _) = r_cycle_run(&clauses, flag);
            assert_eq!(
                r,
                HyperResult::Sat,
                "flag {flag}: built {built}, live {live}"
            );
            assert!(built <= 10, "flag {flag}: built {built}");
        }
    }

    /// #570: a nominal behind a name. `∃s⁻.N` with `N → {a}` (as `∃s⁻.(D ⊓ {a})`
    /// clausifies, or a told `N ⊑ {a}`) is a nominal generator too.
    #[test]
    fn a_nominal_behind_a_name_is_fired_first() {
        let mut clauses = r_cycle_clauses();
        let named = cls(5);
        if let Atom::Exists(role, _, v) = clauses[2].head[0] {
            clauses[2].head[0] = Atom::Exists(role, named, v);
        } else {
            panic!("fixture: clause 2 is `B → ∃s⁻.{{a}}`");
        }
        clauses.push(DlClause {
            body: vec![Atom::Class(named, X)],
            head: vec![Atom::Class(cls(10), X)],
        });
        let (r, built, live, _) = r_cycle_run(&clauses, true);
        assert_eq!(r, HyperResult::Sat, "built {built}, live {live}");
        assert!(built <= 12, "built {built}, live {live}");
        let (r, ..) = r_cycle_run(&clauses, false);
        assert_eq!(r, HyperResult::Stalled, "old order churns here too");
    }

    /// #570: `≥1 s⁻.{a}` (`ObjectMinCardinality(1 s⁻ {a})`) is a nominal generator.
    #[test]
    fn an_at_least_with_a_nominal_qualifier_is_fired_first() {
        let mut clauses = r_cycle_clauses();
        if let Atom::Exists(role, nom, v) = clauses[2].head[0] {
            clauses[2].head[0] = Atom::AtLeast(role, Some(nom), 1, v);
        } else {
            panic!("fixture: clause 2 is `B → ∃s⁻.{{a}}`");
        }
        let (r, built, live, _) = r_cycle_run(&clauses, true);
        assert_eq!(r, HyperResult::Sat, "built {built}, live {live}");
        assert!(built <= 12, "built {built}, live {live}");
        let (r, ..) = r_cycle_run(&clauses, false);
        assert_eq!(r, HyperResult::Stalled, "old order churns here too");
    }

    /// #620: sets the [`GEN_LAST`] seam and clears it on drop, so a panicking test
    /// cannot leave it set for the next test on the same thread.
    struct GenLast;

    impl GenLast {
        fn set(last: &[usize]) -> Self {
            GEN_LAST.with(|l| *l.borrow_mut() = last.to_vec());
            GenLast
        }
    }

    impl Drop for GenLast {
        fn drop(&mut self) {
            GEN_LAST.with(|l| l.borrow_mut().clear());
        }
    }

    /// #620: the classify wedge's label probe for `B` on the r-cycle `ABox` form, as
    /// `classify` clausified it (`ClassAssertion(:A :d)`; dumped from the run that
    /// hung). Classes `A` = 0, `B` = 1, `Q` = 3, nominals `{a}`, `{b}`, `{d}` = 4..7,
    /// the probe root's fresh class = 7; roles `r` = 0, `s` = 1, `t` = 2. Clause 1 is
    /// the nominal-target generator `B → ∃s⁻.{a}`.
    /// #613 part B: #564's r-cycle, for `block_cache_parity_tests`.
    pub(super) fn r_cycle_clauses_for_parity() -> Vec<DlClause> {
        r_cycle_clauses()
    }

    /// #613 part B: the fixture for `block_cache_parity_tests`.
    pub(super) fn reversed_r_cycle_clauses_for_parity() -> Vec<DlClause> {
        reversed_r_cycle_clauses()
    }

    /// #613 part B: the engine for `block_cache_parity_tests`.
    pub(super) fn reversed_r_cycle_engine_for_parity(clauses: &[DlClause]) -> HyperEngine<'_> {
        reversed_r_cycle_engine(clauses)
    }

    fn reversed_r_cycle_clauses() -> Vec<DlClause> {
        let (role_r, role_s, role_t) = (
            Role::Named(RoleId::new(0)),
            Role::Named(RoleId::new(1)),
            Role::Named(RoleId::new(2)),
        );
        let (class_a, class_b, class_q, nom_a, root) = (cls(0), cls(1), cls(3), cls(4), cls(7));
        let clause = |body: Vec<Atom>, head: Vec<Atom>| DlClause { body, head };
        vec![
            clause(
                vec![Atom::Class(class_b, X)],
                vec![Atom::Exists(role_r, class_a, X)],
            ),
            clause(
                vec![Atom::Class(class_b, X)],
                vec![Atom::Exists(role_s.flip(), nom_a, X)],
            ),
            clause(
                vec![Atom::Class(class_a, X)],
                vec![Atom::Exists(role_t, class_b, X)],
            ),
            clause(
                vec![Atom::Class(class_q, X)],
                vec![Atom::AtLeast(role_r, Some(class_a), 2, X)],
            ),
            clause(
                vec![Atom::Role(role_s, X, 1)],
                vec![Atom::AtMost(role_s, None, 1, X)],
            ),
            clause(
                vec![Atom::Role(role_t.flip(), X, 1)],
                vec![Atom::AtMost(role_t.flip(), None, 1, X)],
            ),
            clause(vec![Atom::Class(root, X)], vec![Atom::Class(class_b, X)]),
            clause(
                vec![Atom::Class(root, X)],
                vec![Atom::Exists(role_r, class_a, X)],
            ),
        ]
    }

    fn reversed_r_cycle_engine(clauses: &[DlClause]) -> HyperEngine<'_> {
        let mut e = HyperEngine::new(clauses, cls(7))
            .with_incremental_fixpoint()
            .with_double_blocking()
            .with_nominals(4, 3);
        e.merge_churn_guard = true;
        e.refire_bound = true;
        // #570 fires nominal-target generators first, which removes the churn this
        // fixture exists to produce: `GEN_LAST` defers the nominal generator
        // (`B → ∃s⁻.{a}`, clause 1) to reproduce #620's looping order, and #570's
        // `first` queue would fire it before the hook is consulted. The #620 bounds
        // are pinned on the order that needs them, so the fixture runs without #570.
        e.nominal_gen_first = false;
        // #754's guard defers generators too, which also removes the churn.
        e.equal_parent_labels = false;
        e
    }

    /// Runs `f` on a worker thread with the looping order set, and gives up after
    /// 60 s, so a broken bound fails the test instead of hanging the suite (the loop
    /// ran 13 h in #620).
    fn decide_reversed<F>(f: F) -> (HyperResult, SearchStats, usize)
    where
        F: FnOnce(&mut HyperEngine<'_>) + Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _last = GenLast::set(&[1]);
            let clauses = reversed_r_cycle_clauses();
            let mut eng = reversed_r_cycle_engine(&clauses);
            f(&mut eng);
            let r = eng.decide(64);
            let _ = tx.send((r, eng.stats.clone(), eng.nodes.len()));
        });
        rx.recv_timeout(std::time::Duration::from_secs(60))
            .expect("the decide ends")
    }

    /// #620: under the order that looped, with no deadline, the re-fire loop's churn
    /// stop ends the decide: `Stalled`, counted as merge churn, long before the cap.
    /// No single fixpoint churns enough for the #564 guard, so it is this stop.
    #[test]
    fn refire_bound_ends_the_reversed_order_r_cycle() {
        let (r, stats, nodes) = decide_reversed(|_| {});
        assert_eq!(r, HyperResult::Stalled, "Stalled, never Sat");
        assert!(
            stats.merge_churn_stops > 0 && stats.refire_cap_stops == 0,
            "the re-fire churn stop fired: {stats:?}"
        );
        assert!(
            nodes < 4 * MERGE_CHURN_FLOOR,
            "it stopped near the floor: {nodes} nodes"
        );
    }

    /// #620: the pass cap alone (the churn check off) ends the same loop, and only
    /// after it has built more than the churn stop would have allowed: the cap is the
    /// general bound, the churn stop the fast one. Deterministic: a pass count, no
    /// clock.
    #[test]
    fn refire_pass_cap_ends_it_without_the_churn_check() {
        let (r, stats, nodes) = decide_reversed(|e| {
            e.merge_churn_guard = false;
            e.refire_pass_cap = 200;
        });
        assert_eq!(r, HyperResult::Stalled);
        assert!(
            stats.refire_cap_stops > 0 && stats.merge_churn_stops == 0,
            "{stats:?}"
        );
        assert!(
            nodes > MERGE_CHURN_FLOOR,
            "precondition: it was still churning at the cap ({nodes} nodes)"
        );
    }

    /// #620: with the bound off the order still loops: a 2 s deadline, not a guard,
    /// is what ends it (it ran 13 h in #620 with none).
    #[test]
    fn without_the_refire_bound_the_reversed_order_runs_on() {
        let _last = GenLast::set(&[1]);
        let clauses = reversed_r_cycle_clauses();
        let mut eng = reversed_r_cycle_engine(&clauses);
        eng.refire_bound = false;
        let t = Instant::now();
        let r = eng.decide_with_deadline(64, Some(t + std::time::Duration::from_secs(2)));
        assert_eq!(r, HyperResult::Stalled);
        assert!(
            t.elapsed() >= std::time::Duration::from_millis(1900),
            "ran to the deadline"
        );
        // Past the 44th pass, where the churn stop ends it: the deadline cut a
        // re-fire loop, not something else.
        assert!(
            eng.stats.fixpoint_passes > 50,
            "the re-fire loop ran on: {:?}",
            eng.stats
        );
        assert_eq!(
            (eng.stats.merge_churn_stops, eng.stats.refire_cap_stops),
            (0, 0),
            "no guard fired"
        );
    }

    /// #620: a decide with a deadline is left alone even with the bound on: the same
    /// probe under a short deadline ends on the deadline.
    #[test]
    fn refire_bound_leaves_a_budgeted_decide_alone() {
        let _last = GenLast::set(&[1]);
        let clauses = reversed_r_cycle_clauses();
        let mut eng = reversed_r_cycle_engine(&clauses);
        let t = Instant::now();
        let r = eng.decide_with_deadline(64, Some(t + std::time::Duration::from_millis(300)));
        assert_eq!(r, HyperResult::Stalled);
        assert_eq!(
            (eng.stats.merge_churn_stops, eng.stats.refire_cap_stops),
            (0, 0),
            "{:?}",
            eng.stats
        );
    }

    /// The FIFO order (the shipped order before #570, which now fires nominal-target
    /// generators first) on the same probe needs no re-fire bound: it churns within
    /// one fixpoint, and the #564 per-fixpoint guard stops it.
    #[test]
    fn the_fifo_order_needs_no_refire_bound() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let clauses = reversed_r_cycle_clauses();
            let mut eng = reversed_r_cycle_engine(&clauses);
            eng.refire_bound = false;
            let r = eng.decide(64);
            let _ = tx.send((r, eng.stats.clone()));
        });
        let (r, stats) = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("FIFO ends on its own");
        assert_eq!(r, HyperResult::Stalled);
        assert!(
            stats.merge_churn_stops > 0 && stats.refire_cap_stops == 0,
            "{stats:?}"
        );
    }

    /// The guard leaves a fixpoint that keeps what it builds alone: a long told
    /// `∃`-chain with no merges builds past the floor and still ends `Sat`.
    #[test]
    fn merge_churn_guard_ignores_a_chain_that_keeps_its_nodes() {
        let role = Role::Named(RoleId::new(0));
        let n = u32::try_from(MERGE_CHURN_FLOOR).expect("fits u32") + 200;
        let clauses: Vec<DlClause> = (0..n)
            .map(|i| DlClause {
                body: vec![Atom::Class(cls(i), X)],
                head: vec![Atom::Exists(role, cls(i + 1), X)],
            })
            .collect();
        let mut eng = HyperEngine::new(&clauses, cls(0));
        eng.merge_churn_guard = true;
        assert_eq!(eng.decide(64), HyperResult::Sat);
        assert_eq!(eng.stats.merge_churn_stops, 0);
        assert!(
            eng.nodes.len() > MERGE_CHURN_FLOOR,
            "precondition: past the floor"
        );
    }

    /// Guard control, merges without refusals: 200 `∃r.Bᵢ` under `≤1 r` build 200
    /// successors and merge 199 of them away (past the floor and the 15/16 ratio),
    /// with no nominal, so the NN guard refuses nothing. That is a converging
    /// fixpoint (`hasValue` over a seeded `ABox` folds the same way), and the guard
    /// leaves it alone: without the refusal conjunct it would stop it.
    #[test]
    fn merge_churn_guard_needs_refusals() {
        let role = Role::Named(RoleId::new(0));
        let root = cls(0);
        let mut clauses: Vec<DlClause> = (1..=200)
            .map(|i| DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cls(i), X)],
            })
            .collect();
        clauses.push(DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::AtMost(role, None, 1, X)],
        });
        let mut eng = HyperEngine::new(&clauses, root)
            .with_incremental_fixpoint()
            .with_double_blocking();
        eng.merge_churn_guard = true;
        let far = Instant::now() + std::time::Duration::from_secs(60);
        assert_eq!(eng.decide_with_deadline(64, Some(far)), HyperResult::Sat);
        assert_eq!(eng.stats.merge_churn_stops, 0, "the guard stayed out");
        assert_eq!(eng.stats.nn_guard_refusals, 0, "precondition: no refusals");
        assert!(
            eng.nodes.len() > MERGE_CHURN_FLOOR && eng.merges_done * 16 >= 15 * 200,
            "precondition: past the floor and the merge ratio ({} built, {} merged)",
            eng.nodes.len(),
            eng.merges_done
        );
    }

    /// The guard's predicate, one conjunct at a time, on counters set by hand: each of
    /// the three conditions alone keeps it off. (`merge_churn_guard_needs_refusals` is
    /// the behavioural control for the refusal-free case. A graph with refusals that
    /// keeps its nodes, `X ⊑ ∃t.X ⊓ ∃s.{a}`, `{a} ⊑ ≤100 s⁻`, ran past its 10 s
    /// deadline in a debug build, so it is not used here.)
    #[test]
    fn merge_churn_predicate_needs_every_conjunct() {
        let clauses: Vec<DlClause> = Vec::new();
        let mut eng = HyperEngine::new(&clauses, cls(0));
        eng.merge_churn_guard = true;
        let base = eng.churn_base();
        for _ in 0..200 {
            eng.new_node();
        }
        // All three hold: 200 built, 200 merged, 13 refusals (13 * 16 >= 200).
        eng.merges_done = 200;
        eng.stats.nn_guard_refusals = 13;
        assert!(eng.merge_churn(base), "all three conditions: churn");
        // Ratio fails: half merged.
        eng.merges_done = 100;
        assert!(!eng.merge_churn(base), "most nodes kept: no churn");
        eng.merges_done = 200;
        // Refusals fail: 12 * 16 < 200.
        eng.stats.nn_guard_refusals = 12;
        assert!(!eng.merge_churn(base), "too few refusals: no churn");
        // Floor fails: 100 built since a later base.
        eng.stats.nn_guard_refusals = 100;
        let late = (base.0 + 100, base.1, base.2, base.3);
        assert!(!eng.merge_churn(late), "under the floor: no churn");
        eng.merge_churn_guard = false;
        assert!(!eng.merge_churn(base), "flag off");
    }

    /// #680: pruned nodes stand in for NN-guard refusals, but only those pruned since the
    /// stretch began (`churn_base` records them), and only once the stretch has built
    /// [`PRUNE_CHURN_GROWTH`] times the nodes it started with. A finite `ABox` whose
    /// individuals each prune a few nodes (Fable's `adv_N`) must not read as churn.
    #[test]
    fn merge_churn_counts_prunes_only_since_the_base_and_past_the_growth() {
        let clauses: Vec<DlClause> = Vec::new();
        let mut eng = HyperEngine::new(&clauses, cls(0));
        eng.merge_churn_guard = true;
        eng.churn_counts_prunes = true;
        // Prunes before the stretch began do not count.
        eng.stats.pruned_subtrees = 1_000;
        let base = eng.churn_base();
        let start = eng.nodes.len() as u64;
        let grown = usize::try_from((start * PRUNE_CHURN_GROWTH).max(200)).expect("fits usize");
        for _ in 0..grown {
            eng.new_node();
        }
        eng.merges_done = grown as u64;
        assert!(!eng.merge_churn(base), "prunes before the base: no churn");
        // Prunes since the base, past the growth: churn.
        eng.stats.pruned_subtrees += (grown as u64).div_ceil(16);
        assert!(
            eng.merge_churn(base),
            "prunes since the base, past the growth: churn"
        );
        eng.churn_counts_prunes = false;
        assert!(!eng.merge_churn(base), "prunes not counted: no churn");
        eng.churn_counts_prunes = true;
        // Under the growth: a stretch that started with many nodes and built only a
        // few times as many does not count its prunes.
        let mut big = HyperEngine::new(&clauses, cls(0));
        big.merge_churn_guard = true;
        big.churn_counts_prunes = true;
        for _ in 0..1_000 {
            big.new_node();
        }
        let base = big.churn_base();
        let start = base.0;
        for _ in 0..3 * start {
            big.new_node();
        }
        big.merges_done = (3 * start) as u64;
        big.stats.pruned_subtrees = (3 * start) as u64;
        assert!(
            !big.merge_churn(base),
            "3x the start nodes: prunes do not count"
        );
        let growth = usize::try_from(PRUNE_CHURN_GROWTH).expect("fits usize");
        for _ in 3 * start..growth * start {
            big.new_node();
        }
        big.merges_done = (growth * start) as u64;
        big.stats.pruned_subtrees = (growth * start).div_ceil(16) as u64;
        assert!(big.merge_churn(base), "16x the start nodes: prunes count");
    }

    /// #465 B: with generation deferred, every node merges into `{a}` before it
    /// builds successors, so the wedge settles at once on a tiny model. With the
    /// old order it rebuilt the successors after every merge and never settled.
    #[test]
    fn generation_waits_for_the_nominal_merge() {
        let clauses = min_939_clauses();
        let run = |generate_last: bool, budget_ms: u64| {
            let mut eng = HyperEngine::new(&clauses, cls(0)).with_nominals(10, 1);
            eng.generate_last = generate_last;
            // #675's NN-path prune settles the old order too, so it is off in that arm
            // to keep pinning #465.
            if !generate_last {
                eng.nominal_parent_guard = false;
            }
            let deadline = Instant::now() + std::time::Duration::from_millis(budget_ms);
            let r = eng.decide_with_deadline(64, Some(deadline));
            (r, eng)
        };
        let (r, eng) = run(true, 10_000);
        assert_eq!(r, HyperResult::Sat, "the deferred order settles");
        assert!(
            eng.stats.gen_deferred > 0 && eng.stats.gen_drained > 0,
            "precondition: generation was deferred and drained ({} / {})",
            eng.stats.gen_deferred,
            eng.stats.gen_drained
        );
        assert!(
            eng.pending_gen.is_empty(),
            "`Sat` with a deferred clause left"
        );
        assert!(
            eng.node_count() <= 8,
            "the model is the nominal and a few successors, not {} nodes",
            eng.node_count()
        );
        let (r_old, _) = run(false, 300);
        assert_ne!(
            r_old,
            HyperResult::Sat,
            "the old order does not settle (if it now does, this test no longer pins #465)"
        );
    }

    /// #480's case 00939, minimised (5 axioms), as wedge clauses: `⊤ ⊑ C0 ⊔ C1`,
    /// `C0 ⊑ ∃r1.Q`, `Q ⊑ ∃r0.C0`, `C0 ⊑ C1`, `C1 ⊑ {a} ⊔ {b}`, seeded with `C0`.
    /// Every node must become `a` or `b`, by a disjunction the search decides.
    fn min_939_two_nominal_clauses() -> Vec<DlClause> {
        let (r0, r1) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (c0, c1, q, a, b) = (cls(0), cls(1), cls(2), cls(10), cls(11));
        vec![
            DlClause {
                body: vec![],
                head: vec![Atom::Class(c0, X), Atom::Class(c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r1, q, X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Exists(r0, c0, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Class(c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(c1, X)],
                head: vec![Atom::Class(a, X), Atom::Class(b, X)],
            },
        ]
    }

    /// #480: one decide with the wait on or off, in either fixpoint mode, with the
    /// #137 net on or off, with or without MRV branch ordering (whose candidate scan
    /// the predicate must match too, Fable C4). Nominals are classes 10 and 11.
    #[allow(clippy::fn_params_excessive_bools)]
    fn decide_480(
        clauses: &[DlClause],
        wait: bool,
        incremental: bool,
        net: bool,
        budget_ms: u64,
        force: Option<HNode>,
        mrv: bool,
    ) -> (HyperResult, HyperEngine<'_>) {
        let mut eng = HyperEngine::new(clauses, cls(0)).with_nominals(10, 2);
        if incremental {
            eng = eng.with_incremental_fixpoint();
        }
        if mrv {
            eng = eng.with_mrv_ordering();
        }
        eng = eng.with_reseed_verify(net);
        eng.generate_last = true;
        eng.nominal_disj_wait = wait;
        // #675's NN-path prune settles case 939 without the wait too, so it is off in the
        // no-wait arm to keep pinning #480.
        if !wait {
            eng.nominal_parent_guard = false;
        }
        eng.park_force = force;
        let deadline = Instant::now() + std::time::Duration::from_millis(budget_ms);
        let r = eng.decide_with_deadline(64, Some(deadline));
        (r, eng)
    }

    /// #480 T1: a node that must become `{a}` or `{b}` waits to generate until the
    /// search picks one, so the wedge settles on a tiny model. Without the wait it
    /// built successors before every pick, the pick moved them, and it ran to the
    /// deadline (case 939's `Stalled` consistency wedge).
    #[test]
    fn generation_waits_for_an_open_nominal_disjunction() {
        let clauses = min_939_two_nominal_clauses();
        // Parking is incremental-only (finding 1); `parking_needs_the_blocked_skip_refire`
        // pins that the non-incremental drain never parks.
        for (incremental, mrv) in [(true, false), (true, true)] {
            let (r, eng) = decide_480(&clauses, true, incremental, true, 10_000, None, mrv);
            assert_eq!(
                r,
                HyperResult::Sat,
                "incremental={incremental} mrv={mrv}: the wait settles"
            );
            assert!(
                eng.stats.gen_parked > 0 && eng.stats.gen_unparked > 0,
                "incremental={incremental} mrv={mrv}: precondition: a clause was parked and released ({} / {})",
                eng.stats.gen_parked,
                eng.stats.gen_unparked
            );
            assert_eq!(
                eng.stats.park_leaf_fallback, 0,
                "incremental={incremental} mrv={mrv}: the leaf found a parked clause (predicate and scan disagree)"
            );
            assert!(eng.parked.is_empty() && eng.pending_gen.is_empty());
            assert!(
                eng.node_count() <= 8,
                "incremental={incremental} mrv={mrv}: the model is the two nominals and a successor, not {} nodes",
                eng.node_count()
            );
            let (r_off, _) = decide_480(&clauses, false, incremental, true, 300, None, mrv);
            assert_ne!(
                r_off,
                HyperResult::Sat,
                "incremental={incremental} mrv={mrv}: without the wait it does not settle (if it now does, \
                 this test no longer pins #480)"
            );
        }
    }

    /// #480 T2: a parked clause is released by the fixpoint's re-test when a later
    /// Horn rule closes the disjunction, with no branching. The root builds `s`
    /// (`C ⊑ {a} ⊔ {b}`, `C ⊑ ∃p.D`), so `s` parks `∃p.D`. Then `s`'s back-
    /// propagation gives the root `M`, `M ⊑ ∃t.K` builds `k`, `k` gives the root `L`
    /// over `t⁻`, and `L ⊓ ∃r.⊤` puts `{a}` on `s`. That closes the disjunction, and
    /// the re-test fires `∃p.D` at `s`.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn a_horn_closed_nominal_disjunction_releases_the_parked_clause() {
        let (r, p, t) = (
            Role::Named(RoleId::new(0)),
            Role::Named(RoleId::new(1)),
            Role::Named(RoleId::new(2)),
        );
        let (c0, c, d, m, k, l, a, b) = (
            cls(0),
            cls(1),
            cls(2),
            cls(3),
            cls(4),
            cls(5),
            cls(10),
            cls(11),
        );
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Class(a, X), Atom::Class(b, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Exists(p, d, X)],
            },
            DlClause {
                body: vec![
                    Atom::Class(c, X),
                    Atom::Role(Role::Inverse(RoleId::new(0)), X, 1),
                ],
                head: vec![Atom::Class(m, 1)],
            },
            DlClause {
                body: vec![Atom::Class(m, X)],
                head: vec![Atom::Exists(t, k, X)],
            },
            DlClause {
                body: vec![
                    Atom::Class(k, X),
                    Atom::Role(Role::Inverse(RoleId::new(2)), X, 1),
                ],
                head: vec![Atom::Class(l, 1)],
            },
            DlClause {
                body: vec![Atom::Class(l, X), Atom::Role(r, X, 1)],
                head: vec![Atom::Class(a, 1)],
            },
        ];
        {
            let incremental = true;
            let (r_on, on) = decide_480(&clauses, true, incremental, true, 10_000, None, false);
            let (r_off, off) = decide_480(&clauses, false, incremental, true, 10_000, None, false);
            assert_eq!(r_on, HyperResult::Sat, "incremental={incremental}");
            assert_eq!(r_off, HyperResult::Sat, "incremental={incremental}");
            assert!(
                on.stats.gen_parked > 0 && on.stats.gen_unparked > 0,
                "incremental={incremental}: precondition: `s` parked and was released ({} / {})",
                on.stats.gen_parked,
                on.stats.gen_unparked
            );
            assert_eq!(
                on.stats.branches_taken, 0,
                "incremental={incremental}: released by the Horn rule, not by branching"
            );
            assert_eq!(on.stats.park_leaf_fallback, 0, "incremental={incremental}");
            assert_eq!(
                on.node_count(),
                off.node_count(),
                "incremental={incremental}: the parked `∃p.D` fired: `s` has its `p`-successor"
            );
        }
    }

    /// #480 T3, the leaf rule: no `Sat` while a clause is parked. The test seam
    /// parks the root's `∃r.D` although the search sees no open disjunction, and
    /// `D ⊑ ⊥` makes the KB unsatisfiable only through that successor. The leaf
    /// must find the parked clause, fall back to #465 B's order and fire it.
    /// Without the leaf rule this frame would answer `Sat` (the `debug_assert`
    /// on `Sat` names it).
    #[test]
    fn the_leaf_fires_a_parked_clause_before_sat() {
        let r = Role::Named(RoleId::new(0));
        let (c0, d) = (cls(0), cls(1));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r, d, X)],
            },
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![],
            },
        ];
        {
            let incremental = true;
            let (res, eng) = decide_480(
                &clauses,
                true,
                incremental,
                true,
                10_000,
                Some(HNode(0)),
                false,
            );
            assert_eq!(res, HyperResult::Unsat, "incremental={incremental}");
            assert_eq!(
                eng.stats.park_leaf_fallback, 1,
                "incremental={incremental}: the leaf rule fired once"
            );
            assert!(
                eng.stats.gen_parked > 0,
                "incremental={incremental}: precondition"
            );
        }
    }

    /// #480 T4: a disjunction with one nominal and one ordinary disjunct
    /// (`C1 ⊑ {a} ⊔ D`) also parks, and the verdict is unchanged, satisfiable and
    /// unsatisfiable. In the unsatisfiable variant `{a}` may not have an
    /// `r1`-successor and `D ⊑ ⊥`.
    #[test]
    fn a_mixed_nominal_disjunction_parks_with_the_same_verdict() {
        let (r0, r1) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (c0, c1, q, d, a) = (cls(0), cls(1), cls(2), cls(3), cls(10));
        let base = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r1, q, X)],
            },
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Exists(r0, c0, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Class(c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(c1, X)],
                head: vec![Atom::Class(a, X), Atom::Class(d, X)],
            },
        ];
        let mut unsat = base.clone();
        unsat.push(DlClause {
            body: vec![Atom::Class(d, X)],
            head: vec![],
        });
        unsat.push(DlClause {
            body: vec![Atom::Class(a, X), Atom::Role(r1, X, 1)],
            head: vec![],
        });
        for (clauses, want) in [(base, HyperResult::Sat), (unsat, HyperResult::Unsat)] {
            for (incremental, mrv) in [(true, false), (true, true)] {
                let (r_on, on) = decide_480(&clauses, true, incremental, true, 10_000, None, mrv);
                let (r_off, _) = decide_480(&clauses, false, incremental, true, 10_000, None, mrv);
                assert_eq!(r_on, want, "incremental={incremental} mrv={mrv}");
                assert_eq!(r_off, want, "incremental={incremental} mrv={mrv}");
                assert!(
                    on.stats.gen_parked > 0,
                    "incremental={incremental} mrv={mrv}: precondition"
                );
                assert_eq!(
                    on.stats.park_leaf_fallback, 0,
                    "incremental={incremental} mrv={mrv}"
                );
            }
        }
    }

    /// #480 T6: a parked clause survives a failed branch. The root must be `{a}` or
    /// `{b}` and has `∃r.E`; an `r`-successor in `E` clashes with either. Each branch
    /// releases the parked clause and finds the clash, so the KB is unsatisfiable.
    /// If `restore` lost the parked clause, the second branch would have no
    /// `r`-successor until the #137 leaf net re-seeded and re-fired it, which would
    /// hide the loss in the verdict; so the test asserts the net recovered nothing
    /// (Fable F3). Parking needs the net in incremental mode, so it cannot be off.
    #[test]
    fn a_parked_clause_is_restored_with_its_branch() {
        let r = Role::Named(RoleId::new(0));
        let (c0, e, a, b) = (cls(0), cls(1), cls(10), cls(11));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Class(a, X), Atom::Class(b, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r, e, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r, X, 1), Atom::Class(e, 1)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(b, X), Atom::Role(r, X, 1), Atom::Class(e, 1)],
                head: vec![],
            },
        ];
        let (res, eng) = decide_480(&clauses, true, true, true, 10_000, None, false);
        assert_eq!(res, HyperResult::Unsat);
        assert!(
            eng.stats.gen_parked > 0 && eng.stats.branches_taken >= 2,
            "precondition: parked before branching on both disjuncts ({} / {})",
            eng.stats.gen_parked,
            eng.stats.branches_taken
        );
        // Released once in each branch, the second time from the restored queue
        // (Fable C3: the `reseed_recovered` pin alone depends on which net recovers
        // a loss).
        assert!(
            eng.stats.gen_unparked >= 2,
            "the parked clause was released in only {} branch(es)",
            eng.stats.gen_unparked
        );
        assert_eq!(
            eng.stats.reseed_recovered, 0,
            "the #137 net recovered work: a parked clause was lost on restore"
        );
    }

    /// #480 T1≥ (Fable's final review, finding 2): `defers_generation` defers an
    /// at-least head too, so a `≥n` clause parks like `∃`. T1's clauses with the
    /// root's `∃r1.Q` written as `≥2 r1.Q`: the wait still settles, a clause parked
    /// and was released, and the leaf found nothing parked.
    #[test]
    fn an_at_least_clause_parks_like_an_existential() {
        let mut clauses = min_939_two_nominal_clauses();
        let (r1, q) = (Role::Named(RoleId::new(1)), cls(2));
        clauses[1].head = vec![Atom::AtLeast(r1, Some(q), 2, X)];
        let (r, eng) = decide_480(&clauses, true, true, true, 10_000, None, false);
        assert_eq!(r, HyperResult::Sat);
        assert!(
            eng.stats.gen_parked > 0 && eng.stats.gen_unparked > 0,
            "precondition: the `≥2` clause parked and was released ({} / {})",
            eng.stats.gen_parked,
            eng.stats.gen_unparked
        );
        assert_eq!(eng.stats.park_leaf_fallback, 0);
        assert!(eng.parked.is_empty() && eng.pending_gen.is_empty());
    }

    /// #480 T6≥ (Fable's final review, finding 2): T6 with the root's `∃r.E` written
    /// as `≥3 r.E`. The KB is unsatisfiable only through the parked at-least
    /// clause's successors: an `r`-successor in `E` clashes with `{a}` and with
    /// `{b}`. Each branch must release the parked `≥3` and find the clash, with
    /// nothing recovered by the #137 net.
    #[test]
    fn a_parked_at_least_clause_is_restored_with_its_branch() {
        let r = Role::Named(RoleId::new(0));
        let (c0, e, a, b) = (cls(0), cls(1), cls(10), cls(11));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Class(a, X), Atom::Class(b, X)],
            },
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::AtLeast(r, Some(e), 3, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r, X, 1), Atom::Class(e, 1)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(b, X), Atom::Role(r, X, 1), Atom::Class(e, 1)],
                head: vec![],
            },
        ];
        let (res, eng) = decide_480(&clauses, true, true, true, 10_000, None, false);
        assert_eq!(res, HyperResult::Unsat);
        assert!(
            eng.stats.gen_parked > 0 && eng.stats.gen_unparked >= 2,
            "precondition: the `≥3` parked and was released in both branches ({} / {})",
            eng.stats.gen_parked,
            eng.stats.gen_unparked
        );
        assert_eq!(
            eng.stats.reseed_recovered, 0,
            "the #137 net recovered work: a parked `≥3` was lost on restore"
        );
        assert_eq!(eng.stats.park_leaf_fallback, 0);
    }

    /// #480 T5: a node that is blocked does not park, even with its nominal
    /// disjunction open: the search's scan skips blocked nodes, so a parked clause
    /// there would only be found at the leaf. A chain `C ⊑ ∃r.C`, `C ⊑ E ⊔ {a} ⊔ {b}`
    /// with `{a}`, `{b}` unsatisfiable: the search picks `E`, and the chain is cut
    /// by blocking.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn a_blocked_node_does_not_park() {
        let r = Role::Named(RoleId::new(0));
        let (c0, c, e, a, b) = (cls(0), cls(1), cls(2), cls(10), cls(11));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Exists(r, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Class(e, X), Atom::Class(a, X), Atom::Class(b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![],
            },
        ];
        for (incremental, mrv) in [(true, false), (true, true)] {
            let (r_on, on) = decide_480(&clauses, true, incremental, true, 10_000, None, mrv);
            let (r_off, off) = decide_480(&clauses, false, incremental, true, 10_000, None, mrv);
            assert_eq!(
                r_on,
                HyperResult::Sat,
                "incremental={incremental} mrv={mrv}"
            );
            assert_eq!(
                r_off,
                HyperResult::Sat,
                "incremental={incremental} mrv={mrv}"
            );
            assert!(
                on.stats.gen_parked > 0 && on.stats.blocks_fired > 0,
                "incremental={incremental} mrv={mrv}: precondition: a park and a block ({} / {})",
                on.stats.gen_parked,
                on.stats.blocks_fired
            );
            assert_eq!(
                on.stats.park_leaf_fallback, 0,
                "incremental={incremental} mrv={mrv}: a blocked node's clause was parked and found at the leaf"
            );
            assert_eq!(
                on.node_count(),
                off.node_count(),
                "incremental={incremental} mrv={mrv}"
            );
        }
    }

    /// #480 T5b (Fable F5): parking happens only where a blocked node's skipped
    /// generation is re-fired later (#376's `blocked_gen` under `nn_guard`, and the
    /// #137 net in incremental mode). Without them nothing parks, and the search is
    /// #465 B's.
    #[test]
    fn parking_needs_the_blocked_skip_refire() {
        let clauses = min_939_two_nominal_clauses();
        let run_mode = |nn_guard: bool, net: bool, incremental: bool| {
            let mut eng = HyperEngine::new(&clauses, cls(0)).with_nominals(10, 2);
            if incremental {
                eng = eng.with_incremental_fixpoint();
            }
            eng = eng.with_reseed_verify(net);
            eng.generate_last = true;
            eng.nominal_disj_wait = true;
            eng.nn_guard = nn_guard;
            let deadline = Instant::now() + std::time::Duration::from_millis(300);
            let _ = eng.decide_with_deadline(64, Some(deadline));
            eng.stats.gen_parked
        };
        let run = |nn_guard: bool, net: bool| run_mode(nn_guard, net, true);
        assert!(run(true, true) > 0, "precondition: the default parks");
        assert_eq!(run(false, true), 0, "parked without `nn_guard`");
        assert_eq!(
            run(true, false),
            0,
            "parked without the #137 net (incremental)"
        );
        // Fable's final review, finding 1: the non-incremental drain has no net to
        // re-fire a blocked-then-unblocked node's clause, so it never parks.
        for net in [true, false] {
            assert_eq!(
                run_mode(true, net, false),
                0,
                "parked in the non-incremental drain (net={net})"
            );
        }
    }

    /// #754 (cheaper re-fire): under `RUSTDL_WEDGE_REFIRE_ALL` the net's re-fire loop
    /// passes over a recorded node that is still blocked (it would only skip its
    /// generation again) instead of re-pushing its events. `A ⊑ ∃r.A`: the root's chain
    /// ends in a node blocked for good, so every re-fire is a skip.
    #[test]
    fn refire_all_skips_a_still_blocked_node() {
        let r = Role::Named(RoleId::new(0));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Exists(r, cls(0), X)],
        }];
        let run = |refire_all: bool| {
            let mut eng = HyperEngine::new(&clauses, cls(0))
                .with_incremental_fixpoint()
                .with_reseed_verify(true);
            eng.refire_all = refire_all;
            let v = eng.decide(64);
            (v, eng.stats.clone(), eng.blocked_gen.len())
        };
        let (v_on, on, recorded) = run(true);
        assert_eq!(v_on, HyperResult::Sat);
        assert!(
            on.blocks_fired > 0,
            "precondition: a node is blocked: {on:?}"
        );
        assert!(on.refire_skipped > 0, "the skip fired: {on:?}");
        assert_eq!(on.refire_done, 0, "nothing unblocks here: {on:?}");
        // #778 review F1: a skipped node stays recorded (the loop re-records `kept`), so a
        // later pass or net wakes it once it unblocks. Dropping the record loses that
        // wake-up; on the CLI fixtures and canaries the next net's full re-seed happens to
        // recover it, so only this pins it.
        assert!(recorded > 0, "the skipped node stays recorded: {on:?}");
        let (v_off, off, _) = run(false);
        assert_eq!(v_off, HyperResult::Sat);
        assert_eq!(
            (off.refire_skipped, off.refire_done),
            (0, 0),
            "no re-fire loop without the flag on a pool without nominals"
        );
    }

    /// #480 T8: a nominal disjunction that only a per-pair extra clause carries
    /// (the classify oracle's amortized path) parks too. T1's clauses, with
    /// `C1 ⊑ {a} ⊔ {b}` moved into the extras.
    #[test]
    fn a_per_pair_nominal_disjunction_parks() {
        let mut base = min_939_two_nominal_clauses();
        let extras = vec![base.pop().expect("the nominal disjunction is last")];
        assert!(!extras[0].is_horn());
        let delta = build_clause_index_delta(base.len(), &extras, None);
        let mut eng = HyperEngine::new_with_prebuilt_extras(
            &base,
            &extras,
            cls(0),
            std::sync::Arc::new(build_clause_indexes(&base, None)),
            std::sync::Arc::new(build_disjoint_pairs(&base)),
            delta,
        )
        .with_nominals(10, 2)
        .with_incremental_fixpoint()
        .with_reseed_verify(true);
        eng.generate_last = true;
        eng.nominal_disj_wait = true;
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        assert_eq!(
            eng.decide_with_deadline(64, Some(deadline)),
            HyperResult::Sat
        );
        assert!(
            eng.stats.gen_parked > 0,
            "the extra clause's disjunction parked"
        );
        assert_eq!(eng.stats.park_leaf_fallback, 0);
        assert!(eng.node_count() <= 8, "{} nodes", eng.node_count());
    }

    /// #480 T7: a bare `run` (the Horn-only entry point) never parks, so its `Sat`
    /// keeps its meaning. The seam would park the root's `∃r.D` inside a search.
    #[test]
    fn a_bare_run_never_parks() {
        let r = Role::Named(RoleId::new(0));
        let (c0, d) = (cls(0), cls(1));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(c0, X)],
            head: vec![Atom::Exists(r, d, X)],
        }];
        let mut eng = HyperEngine::new(&clauses, c0).with_nominals(10, 2);
        eng.generate_last = true;
        eng.nominal_disj_wait = true;
        eng.park_force = Some(HNode(0));
        assert_eq!(eng.run(1024), HyperResult::Sat);
        assert_eq!(eng.stats.gen_parked, 0);
        assert_eq!(eng.node_count(), 2, "the `∃r.D` successor was built");
    }

    /// #465 B cost pin (Fable review of #483): a role-body generating clause
    /// (`∃r.⊤ ⊑ ∃s.E`) at a node with N `r`-edges is queued once, not once per edge.
    /// Each drain re-matches every binding, so N entries cost N³.
    #[test]
    fn a_role_body_clause_is_deferred_once_per_node() {
        const N: u32 = 150;
        let (r, s) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (c0, e) = (cls(0), cls(1));
        let mut clauses: Vec<DlClause> = (0..N)
            .map(|i| DlClause {
                body: vec![Atom::Class(c0, X)],
                head: vec![Atom::Exists(r, cls(100 + i), X)],
            })
            .collect();
        clauses.push(DlClause {
            body: vec![Atom::Role(r, X, 1)],
            head: vec![Atom::Exists(s, e, X)],
        });
        let mut eng = HyperEngine::new(&clauses, c0).with_nominals(10, 1);
        eng.generate_last = true;
        assert_eq!(eng.decide(8), HyperResult::Sat);
        // The N `∃r.Bᵢ` clauses drain once each at the root, and the role-body clause
        // once or twice per node it fires at. Without the dedup it drained once per
        // `r`-edge, about 2N in all.
        let drained = eng.stats.gen_drained;
        assert!(
            drained <= u64::from(N) + 10,
            "{drained} deferred firings for {N} edges: the role-body clause was queued per edge"
        );
        assert!(
            drained >= u64::from(N),
            "precondition: every `∃r.Bᵢ` was deferred ({drained})"
        );
    }

    #[test]
    fn nn_index_rebuilds_after_restoring_a_pre_build_snapshot() {
        let a = cls(10);
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        eng.nn_index = true;
        eng.nn_undo_log = false;
        let n1 = eng.new_node();
        let n2 = eng.new_node();
        eng.nodes[n1.index()].add(a, DepSet::EMPTY);
        let saved = eng.save();
        assert!(eng.nn_holders.is_none());
        eng.add_label(n2, a, DepSet::EMPTY);
        assert_eq!(
            eng.nn_other_holder(n1, a),
            Some(n2),
            "built inside the branch"
        );
        eng.restore(saved);
        assert!(eng.nn_holders.is_none(), "restored to the pre-build state");
        assert_eq!(eng.nn_other_holder(n1, a), eng.nn_other_holder_scan(n1, a));
        assert_eq!(eng.nn_other_holder(n2, a), Some(n1));
    }

    /// `RUSTDL_NN_UNDO_LOG`: a save carries no copy of the index, and each
    /// restore, nested or not, puts the index back exactly as it was at its save,
    /// across several nominals. Lookups agree with the scan throughout.
    #[test]
    fn nn_undo_log_restores_the_index_exactly() {
        let (a, b) = (cls(10), cls(11));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 2);
        eng.nn_index = true;
        eng.nn_undo_log = true;
        let n: Vec<HNode> = (0..4).map(|_| eng.new_node()).collect();
        eng.nodes[n[0].index()].add(a, DepSet::EMPTY);
        let agree = |eng: &mut HyperEngine<'_>| {
            for &rn in &n {
                for c in [a, b] {
                    let scan = eng.nn_other_holder_scan(rn, c);
                    assert_eq!(eng.nn_other_holder(rn, c), scan);
                }
            }
        };
        agree(&mut eng);
        eng.add_label(n[1], b, DepSet::EMPTY);
        let before_outer = eng.nn_holders.clone();
        let outer = eng.save();
        assert!(outer.nn_holders.is_none(), "no clone in the snapshot");
        eng.add_label(n[2], a, DepSet::EMPTY);
        eng.add_label(n[2], b, DepSet::EMPTY);
        agree(&mut eng);
        let before_inner = eng.nn_holders.clone();
        let inner = eng.save();
        let n4 = eng.new_node();
        eng.add_label(n4, a, DepSet::EMPTY);
        eng.add_label(n[3], b, DepSet::EMPTY);
        agree(&mut eng);
        eng.restore(inner);
        assert_eq!(eng.nn_holders, before_inner, "inner restore");
        agree(&mut eng);
        eng.add_label(n[3], a, DepSet::EMPTY);
        eng.restore(outer);
        assert_eq!(eng.nn_holders, before_outer, "outer restore");
        assert!(eng.nn_log.len() <= 1, "log back to its save-time length");
        agree(&mut eng);
    }

    /// Every node's `label_sig` equals a fresh recompute from its labels, and every
    /// synced blocking header matches its node. Debug
    /// builds no longer recompute it on each `is_blocked` comparison (#267), so
    /// the copy-on-write tests check it explicitly.
    fn assert_label_sigs(eng: &mut HyperEngine<'_>) {
        for (i, n) in eng.nodes.iter().enumerate() {
            assert_eq!(
                n.label_sig,
                label_sig_of(&n.labels),
                "label_sig drifted at node {i}"
            );
        }
        // The contiguous blocking headers mirror their nodes once synced.
        eng.nodes.sync();
        for i in 0..eng.nodes.len() {
            assert_eq!(
                *eng.nodes.hdr(i),
                NodeHdr::of(&eng.nodes[i]),
                "header stale at node {i}"
            );
        }
    }

    fn node_dump(eng: &HyperEngine<'_>) -> Vec<String> {
        eng.nodes.iter().map(|n| format!("{n:?}")).collect()
    }

    /// `RUSTDL_COW_NODES`: a snapshot is unaffected by writes made after it, a
    /// restore brings back the exact saved nodes, and `label_sig` stays in step
    /// through the copy a write triggers. Same under the deep-copy fallback.
    #[test]
    fn cow_nodes_snapshot_and_restore_are_exact() {
        for cow in [true, false] {
            let (ca, cb, cc) = (cls(10), cls(11), cls(12));
            let role = Role::Named(RoleId::new(0));
            let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 2);
            eng.cow_nodes = cow;
            let n: Vec<HNode> = (0..4).map(|_| eng.new_node()).collect();
            eng.add_label(n[0], ca, DepSet::EMPTY);
            let dump_outer = node_dump(&eng);
            let outer = eng.save();
            eng.add_label(n[1], cb, DepSet::EMPTY);
            eng.nodes[n[1].index()].edges.push((role, n[2]));
            eng.nodes[n[2].index()].preds.push((role, n[1]));
            assert_label_sigs(&mut eng);
            let dump_inner = node_dump(&eng);
            let inner = eng.save();
            let n5 = eng.new_node();
            eng.add_label(n5, cc, DepSet::EMPTY);
            eng.add_label(n[0], cc, DepSet::EMPTY);
            eng.add_label(n[1], ca, DepSet::EMPTY);
            assert_label_sigs(&mut eng);
            let saved: Vec<String> = inner.nodes.iter().map(|x| format!("{x:?}")).collect();
            assert_eq!(
                saved, dump_inner,
                "cow={cow}: writes after save leaked into it"
            );
            if cow {
                assert!(
                    std::rc::Rc::ptr_eq(&inner.nodes.v[n[3].index()], &eng.nodes.v[n[3].index()]),
                    "an untouched node stays shared"
                );
                assert!(
                    !std::rc::Rc::ptr_eq(&inner.nodes.v[n[0].index()], &eng.nodes.v[n[0].index()]),
                    "a written node is copied"
                );
            }
            eng.restore(inner);
            assert_eq!(node_dump(&eng), dump_inner, "cow={cow}: inner restore");
            assert_label_sigs(&mut eng);
            eng.add_label(n[3], cb, DepSet::EMPTY);
            assert_label_sigs(&mut eng);
            eng.restore(outer);
            assert_eq!(node_dump(&eng), dump_outer, "cow={cow}: outer restore");
            assert_label_sigs(&mut eng);
        }
    }

    /// A write that changes nothing must not copy a node a snapshot shares:
    /// re-adding a present label and re-folding a covered dep leave the node
    /// shared, and a real change still copies. (The semantic-branching exclude
    /// guard is not reached here; that path is off by default.)
    #[test]
    fn cow_no_op_writes_keep_the_node_shared() {
        let (ca, cb) = (cls(10), cls(11));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 2);
        eng.cow_nodes = true;
        let n = eng.new_node();
        eng.add_label(n, ca, DepSet::EMPTY);
        eng.nodes[n.index()].exclude(cb, DepSet::EMPTY);
        let saved = eng.save();
        let shared = |eng: &HyperEngine<'_>, saved: &Snapshot| {
            std::rc::Rc::ptr_eq(&saved.nodes.v[n.index()], &eng.nodes.v[n.index()])
        };
        assert!(
            !eng.add_label(n, ca, DepSet::EMPTY),
            "label already present"
        );
        eng.fold_label_dep(n, ca, DepSet::EMPTY);
        eng.fold_label_dep(n, cb, DepSet::EMPTY); // absent label: no-op
        assert!(shared(&eng, &saved), "no-op writes copied the node");
        assert!(eng.add_label(n, cb, DepSet::EMPTY));
        assert!(!shared(&eng, &saved), "a real write must copy");
        assert_label_sigs(&mut eng);
        eng.restore(saved);
        assert!(
            !eng.nodes[n.index()].has(cb),
            "restore drops the branch's label"
        );
    }

    /// `RUSTDL_NN_UNDO_LOG`: an index first built inside a branch survives that
    /// branch's restore, trimmed to its build-time lists, so the next branch does
    /// not rescan. Those lists still contain the holder the abandoned branch
    /// wrote directly, which the lookup filters out by its current labels.
    #[test]
    fn nn_undo_log_keeps_an_index_built_inside_a_branch() {
        let a = cls(10);
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        eng.nn_index = true;
        eng.nn_undo_log = true;
        let n1 = eng.new_node();
        let n2 = eng.new_node();
        let n3 = eng.new_node();
        eng.nodes[n1.index()].add(a, DepSet::EMPTY);
        let saved = eng.save();
        eng.nodes[n2.index()].add(a, DepSet::EMPTY);
        assert_eq!(
            eng.nn_other_holder(n1, a),
            Some(n2),
            "built inside the branch"
        );
        let built = eng.nn_holders.clone();
        eng.add_label(n3, a, DepSet::EMPTY);
        eng.restore(saved);
        assert_eq!(eng.nn_holders, built, "kept at its build-time lists");
        assert_eq!(eng.nn_other_holder(n1, a), None, "n2 is filtered out");
        assert_eq!(eng.nn_other_holder(n1, a), eng.nn_other_holder_scan(n1, a));
        assert_eq!(eng.nn_other_holder(n2, a), Some(n1));
    }

    /// The cached `nn_possible` (#383) must agree with a full scan after each
    /// change that can flip it: a nominal reaching a node that holds a `≤`, and a
    /// restore that drops it again. Recomputing per `is_blocked` call was quadratic
    /// over a large `ABox`, so the cache is what `is_blocked` reads.
    #[test]
    fn nn_possible_cache_tracks_labels_and_restores() {
        fn scan(e: &mut HyperEngine<'_>) -> bool {
            let cached = e.nn_possible.take();
            let p = e.nn_counted_possible();
            e.nn_possible = cached;
            p
        }
        let a = cls(10);
        let r = Role::Named(RoleId::new(0));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        let n1 = eng.new_node();
        eng.nodes[n1.index()].at_most.push((r, None, 1));
        assert!(!eng.nn_possible_now(), "a `≤` alone, no nominal");
        let saved = eng.save();
        eng.add_label(n1, a, DepSet::EMPTY);
        assert!(scan(&mut eng));
        assert_eq!(eng.nn_counted_possible(), scan(&mut eng));
        eng.restore(saved);
        assert!(!scan(&mut eng));
        assert_eq!(eng.nn_counted_possible(), scan(&mut eng));
        // And a value saved as true comes back true.
        eng.add_label(n1, a, DepSet::EMPTY);
        let saved = eng.save();
        eng.nn_possible = Some(false);
        eng.restore(saved);
        assert!(eng.nn_counted_possible());
    }

    /// A snapshot taken before any `is_blocked` call must not hold `None`, or
    /// every restore to it would discard the cache and rescan every node.
    #[test]
    fn nn_possible_is_settled_by_save() {
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        eng.new_node();
        assert_eq!(eng.nn_possible, None);
        let saved = eng.save();
        eng.restore(saved);
        assert_eq!(eng.nn_possible, Some(false));
    }

    /// #680: a merged-away node is refused as a blocker exactly when the engine has
    /// nominal classes, even if its representative carries none (#681 review: a
    /// narrower rule reopened false `consistent` answers). With no nominal class it
    /// blocks as before #676 (refusing it there cost galen classify 2.4×). A pruned node
    /// is always refused.
    #[test]
    fn a_merged_away_blocker_is_refused_only_in_a_nominal_pool() {
        let merged = |eng: &mut HyperEngine<'_>| {
            let (s_i, s_j) = (eng.new_node(), eng.new_node());
            assert!(!eng.merge(s_i, s_j), "no clash");
            if eng.resolve(s_i) == s_i { s_j } else { s_i }
        };
        let mut free = HyperEngine::new(&[], cls(0));
        free.nominal_parent_guard = true;
        let gone = merged(&mut free);
        assert!(
            !free.dead_blocker(gone),
            "no nominal class: still a blocker"
        );

        let mut pool = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        pool.nominal_parent_guard = true;
        let gone = merged(&mut pool);
        assert!(
            !pool.node_carries_nominal(pool.resolve(gone)),
            "precondition: the representative carries no nominal"
        );
        assert!(pool.dead_blocker(gone), "a nominal pool: refused anyway");
        let p = pool.new_node();
        pool.nodes[p.index()].pruned = true;
        assert!(pool.dead_blocker(p), "a pruned node: refused");
    }

    /// The third site that can turn `nn_possible` true: a merge hands a `≤` to a
    /// survivor that already carries a nominal. The merged-away node has no labels,
    /// so nothing reaches `add_label`, and only the merge's own hook can set it.
    #[test]
    fn nn_possible_cache_tracks_a_merge_inherited_at_most() {
        let a = cls(10);
        let r = Role::Named(RoleId::new(0));
        let mut eng = HyperEngine::new(&[], cls(0)).with_nominals(10, 1);
        let (s_i, s_j) = (eng.new_node(), eng.new_node());
        eng.add_label(s_i, a, DepSet::EMPTY);
        eng.nodes[s_j.index()].at_most.push((r, None, 1));
        assert!(
            !eng.nn_possible_now(),
            "the nominal and the `≤` sit on different nodes"
        );
        assert!(!eng.merge(s_i, s_j), "no clash");
        assert!(eng.nn_counted_possible(), "the survivor now has both");
    }

    /// `RUSTDL_OPEN_SCAN_DEADLINE`: with the deadline passed, both open-rule
    /// scans stop and report nothing open, and they record the truncation in
    /// `match_deadline_hit`, which is what makes `solve_inner` conclude
    /// `Stalled` instead of `Sat`. Here an open `⊔` (`A → B ⊔ C` at a node
    /// labelled `A`) and a violated `≤1` are both present, so an untruncated
    /// scan finds them; with the option off the scans ignore the clock.
    #[test]
    fn open_rule_scans_stop_and_flag_at_a_passed_deadline() {
        let (a, b, c) = (cls(0), cls(1), cls(2));
        let r = Role::Named(RoleId::new(0));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Class(b, X), Atom::Class(c, X)],
        }];
        let build = |scan: bool, deadline: Option<Instant>| {
            let mut eng = HyperEngine::new(&clauses, a);
            eng.open_scan_deadline = scan;
            eng.deadline = deadline;
            let (s1, s2) = (eng.new_node(), eng.new_node());
            let root = HNode(0);
            for s in [s1, s2] {
                eng.nodes[root.index()].edges.push((r, s));
                eng.nodes[s.index()].preds.push((r, root));
            }
            eng.nodes[root.index()].at_most.push((r, None, 1));
            eng.inverse_func_merge = false;
            eng
        };
        let passed = Some(Instant::now());
        let mut eng = build(true, passed);
        assert!(eng.find_open_disjunction().is_none());
        assert!(eng.match_deadline_hit.get(), "the truncation is recorded");
        let eng = build(true, passed);
        assert!(eng.find_open_at_most().is_none());
        assert!(eng.match_deadline_hit.get());
        // Controls: no deadline, or the option off, and both scans find their rule.
        let far = Some(Instant::now() + std::time::Duration::from_secs(60));
        for (scan, dl) in [(true, None), (true, far), (false, passed)] {
            let mut eng = build(scan, dl);
            assert!(eng.find_open_disjunction().is_some());
            assert!(eng.find_open_at_most().is_some());
            assert!(!eng.match_deadline_hit.get());
        }
    }

    /// `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE`: a fresh engine reads the clock from the
    /// FIRST drain event, so a deadline that has already passed stops a fixpoint
    /// shorter than the fixed 256-event stride. The fixed stride never reads the
    /// clock inside that drain and runs it to the end. A 100-clause told chain is
    /// the drain; the flags are set on the fields so the env cannot interfere.
    #[test]
    fn adaptive_stride_notices_a_passed_deadline_inside_a_short_drain() {
        let clauses: Vec<DlClause> = (0..100)
            .map(|i| DlClause {
                body: vec![Atom::Class(cls(i), X)],
                head: vec![Atom::Class(cls(i + 1), X)],
            })
            .collect();
        let run = |adaptive: bool| {
            let mut engine = HyperEngine::new(&clauses, cls(0));
            engine.fixpoint_deadline = true;
            engine.match_deadline = false;
            engine.incremental_fixpoint = false;
            engine.fixpoint_adaptive_stride = adaptive;
            engine.deadline = Some(Instant::now());
            engine.horn_fixpoint(FIXPOINT_ITERS)
        };
        assert_eq!(run(true), HyperResult::Stalled);
        assert_ne!(run(false), HyperResult::Stalled);
    }

    #[test]
    fn wedge_deadline_flag_is_per_attempt() {
        let mut engine = HyperEngine::new(&[], cls(0));
        assert_eq!(
            engine.decide_with_deadline(64, Some(Instant::now())),
            HyperResult::Stalled
        );
        assert!(engine.stats().deadline_cut);
        assert_eq!(engine.decide_with_deadline(64, None), HyperResult::Sat);
        assert!(!engine.stats().deadline_cut);
    }

    /// The stride's three moves, driven directly: a window over
    /// `FIXPOINT_CHECK_TARGET` halves it (floor 1), a window under an eighth of it
    /// doubles it (cap 256), and with no deadline it goes straight to the cap.
    #[test]
    fn adaptive_stride_halves_doubles_and_caps() {
        let clauses: Vec<DlClause> = Vec::new();
        let mut engine = HyperEngine::new(&clauses, cls(0));
        engine.fixpoint_deadline = true;
        engine.fixpoint_adaptive_stride = true;
        engine.deadline = Some(Instant::now() + std::time::Duration::from_secs(60));
        let slow = std::time::Duration::from_millis(5);

        engine.fixpoint_stride = 64;
        engine.fixpoint_last_check = Instant::now().checked_sub(slow);
        assert!(!engine.fixpoint_deadline_passed());
        assert_eq!(engine.fixpoint_stride, 32, "a slow window halves");

        engine.fixpoint_stride = 1;
        engine.fixpoint_last_check = Instant::now().checked_sub(slow);
        assert!(!engine.fixpoint_deadline_passed());
        assert_eq!(engine.fixpoint_stride, 1, "the floor is 1");

        engine.fixpoint_stride = 64;
        engine.fixpoint_last_check = Some(Instant::now());
        assert!(!engine.fixpoint_deadline_passed());
        assert_eq!(engine.fixpoint_stride, 128, "a fast window doubles");

        engine.fixpoint_stride = FIXPOINT_DEADLINE_STRIDE;
        engine.fixpoint_last_check = Some(Instant::now());
        assert!(!engine.fixpoint_deadline_passed());
        assert_eq!(
            engine.fixpoint_stride, FIXPOINT_DEADLINE_STRIDE,
            "the cap is 256"
        );

        engine.fixpoint_stride = 1;
        engine.deadline = None;
        assert!(!engine.fixpoint_deadline_passed());
        assert_eq!(
            engine.fixpoint_stride, FIXPOINT_DEADLINE_STRIDE,
            "no deadline, no probing"
        );
    }

    /// Each `decide_with_deadline` restarts the calibration: stride 1, no
    /// previous read. A stride left high by an earlier decide would skip the
    /// first expensive window of the next one, which is the overshoot this fixes.
    #[test]
    fn decide_resets_the_adaptive_stride() {
        let clauses: Vec<DlClause> = Vec::new();
        let mut engine = HyperEngine::new(&clauses, cls(0));
        engine.fixpoint_stride = FIXPOINT_DEADLINE_STRIDE;
        engine.fixpoint_last_check = Some(Instant::now());
        // An already-passed deadline: `solve` stops at entry, before any probe.
        let _ = engine.decide_with_deadline(4, Some(Instant::now()));
        assert_eq!(engine.fixpoint_stride, 1);
        assert_eq!(engine.fixpoint_last_check, None);
    }

    /// #139: a `⊔` whose body sits on a node the `≤1` merge has FOLDED must be
    /// read as satisfied once its disjunct holds on the survivor. `add_label`
    /// resolves through the union-find, so an asserted disjunct lands on the
    /// survivor; if `head_atom_satisfied` reads the ghost, the clause never
    /// closes and the search re-picks it at every level until the depth cap,
    /// returning `Stalled` on a satisfiable class.
    ///
    /// The two successors arrive by DIFFERENT roles (`sub ⊑ sup` gives the `sub`-one a
    /// `sup` edge too), so pairwise blocking cannot block the ghost — with a shared
    /// incoming role, or under anywhere blocking, the ghost is label-subsumed by
    /// the survivor and gets blocked, which masks the bug. Both `B` and `C` carry
    /// a disjunction so the test does not depend on which successor survives.
    #[test]
    fn disjunction_on_a_merged_ghost_closes_on_the_survivor() {
        if !crate::inverse_func_merge_enabled() {
            return; // the incremental merge (and so the ghost) only exists with it on
        }
        let (sup, sub) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (a, b, c, d1, d2) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(sub, b, X)],
            },
            DlClause {
                body: vec![Atom::Role(sub, X, 1)],
                head: vec![Atom::Role(sup, X, 1)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(sup, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(sup, None, 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, a).with_double_blocking();
        // Deadline so a regression FAILS rather than hangs: without the fix the
        // re-picked `⊔` multiplies with its sibling disjuncts and never returns.
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let verdict = engine.decide_with_deadline(16, Some(deadline));
        assert!(
            engine
                .representative
                .iter()
                .enumerate()
                .any(|(i, rep)| rep.get().index() != i),
            "precondition: the ≤1 merge must fold a node, or this test proves nothing"
        );
        assert_eq!(
            verdict,
            HyperResult::Sat,
            "a disjunction on a folded node must close on the survivor"
        );
        assert!(
            engine.stats().branches_taken <= 2,
            "the same ⊔ was re-picked: {} branches",
            engine.stats().branches_taken
        );
    }

    // ── new_seeded (ABox-consistency) constructor ─────────────────────

    /// 2 individuals, `nominal_base` = 2 (classes 0,1 ordinary; nominals
    /// `{0}`=cls(2), `{1}`=cls(3)). DifferentIndividuals(0,1) as a
    /// `{0}⊓{1}⊑⊥` disjointness clause + SameIndividual(0,1) merge: the
    /// merge brings both nominals onto one node ⟹ Unsat (inconsistent).
    #[test]
    fn new_seeded_different_then_same_is_unsat() {
        let (n0, n1) = (cls(2), cls(3));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(n0, X), Atom::Class(n1, X)],
            head: vec![],
        }];
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: 2,
            property_assertions: vec![],
            same_pairs: vec![(0, 1)],
        };
        let r = HyperEngine::new_seeded(&clauses, &seed)
            .with_nominals(2, 2)
            .decide(64);
        assert_eq!(
            r,
            HyperResult::Unsat,
            "Different(a,b)+Same(a,b) seeded ABox should be Unsat"
        );
    }

    /// Engines on shared indexes read the hierarchy as one with its own indexes does: here
    /// the last clause matches at individual 1 once individual 0 has its class, which comes
    /// late, and over an edge that only symmetry turns round.
    #[test]
    fn new_seeded_shared_answers_as_an_engine_with_its_own_indexes() {
        let p = Role::named(owl_dl_core::ir::RoleId::new(0));
        let step = |from, to| DlClause {
            body: vec![Atom::Class(cls(from), X)],
            head: vec![Atom::Class(cls(to), X)],
        };
        let (nominal_0, nominal_1) = (5, 6);
        let clauses = vec![
            step(nominal_1, 0),
            step(nominal_0, 1),
            step(1, 2),
            step(2, 3),
            step(3, 4),
            DlClause {
                body: vec![
                    Atom::Class(cls(0), X),
                    Atom::Role(p, X, 1),
                    Atom::Class(cls(4), 1),
                ],
                head: vec![],
            },
        ];
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: nominal_0,
            property_assertions: vec![(0, p, 1)],
            same_pairs: vec![],
        };
        for (symmetric, expected) in [(false, HyperResult::Sat), (true, HyperResult::Unsat)] {
            let hierarchy = || {
                let mut roles = owl_dl_core::RoleHierarchyBuilder::with_roles(1);
                if symmetric {
                    roles.mark_symmetric(p.role_id());
                }
                roles.build()
            };
            let indexes = SeededIndexes::build(&clauses, Some(&hierarchy()));
            let own = HyperEngine::new_seeded(&clauses, &seed).with_sub_roles(hierarchy());
            let engines = [
                own,
                HyperEngine::new_seeded_shared(&clauses, &seed, &indexes, hierarchy()),
                HyperEngine::new_seeded_shared(&clauses, &seed, &indexes, hierarchy()),
            ];
            for engine in engines {
                assert_eq!(engine.with_nominals(nominal_0, 2).decide(64), expected);
            }
        }
    }

    /// Same disjointness clause but NO `SameIndividual` merge: the two
    /// nominal nodes stay distinct ⟹ Sat (consistent). Guards against an
    /// over-eager clash on the seeded nominal topology.
    #[test]
    fn new_seeded_distinct_individuals_is_sat() {
        let (n0, n1) = (cls(2), cls(3));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(n0, X), Atom::Class(n1, X)],
            head: vec![],
        }];
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: 2,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        let r = HyperEngine::new_seeded(&clauses, &seed)
            .with_nominals(2, 2)
            .decide(64);
        assert_eq!(
            r,
            HyperResult::Sat,
            "two distinct seeded individuals (no merge) should be Sat"
        );
    }

    /// **False-`Unsat`-direction regression** (the catastrophic guard the
    /// corpus can't validate — wine is the only black-box witness, so
    /// this is the white-box safety net). A CONSISTENT clause set where a
    /// disjunctive decision `D` (`q → {0} ⊔ Q`) places nominal `{0}` on
    /// the root in branch 1, the NN-rule merges the root into the seeded
    /// `{0}` node copying that node's `EMPTY`-dep label `k`, and a
    /// `k ⊓ m → ⊥` clause then clashes with `body_deps` that OMIT `D`
    /// (both `k` and `m` are `EMPTY`-dep). Naive backjumping prunes past
    /// `D` and never tries branch 2 (`Q`, which is clash-free) ⟹ false
    /// `Unsat`. The `nn_tainted` fix forces the clash to report
    /// `DepSet::ALL` ⇒ chronological backtracking ⇒ branch 2 ⇒ `Sat`.
    /// Asserts BOTH: Unsat with the taint disabled (bug reproduced), Sat
    /// with it on (bug fixed).
    #[test]
    fn nn_merge_backjump_hole_false_unsat_is_fixed() {
        // nominal_base = 4: ordinary k=cls(0), q=cls(1)=Q-disjunct,
        // m=cls(2), p=cls(3); nominals {0}=cls(4), {1}=cls(5).
        let (k, q, m, p) = (cls(0), cls(1), cls(2), cls(3));
        let (nom0, nom1) = (cls(4), cls(5));
        let clauses = vec![
            // Seeded `{0}` node carries `k` (EMPTY-dep, pre-branch):
            DlClause {
                body: vec![Atom::Class(nom0, X)],
                head: vec![Atom::Class(k, X)],
            },
            // Root q always carries `m` (EMPTY-dep, Horn):
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(m, X)],
            },
            // The disjunctive decision D: q → {0} ⊔ p. Branch 1 = {0}
            // (forces the NN-merge); branch 2 = p (clash-free ⇒ Sat).
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(nom0, X), Atom::Class(p, X)],
            },
            // The clash: k ⊓ m → ⊥. In branch 1, `k` arrives on the root
            // via the NN-merge with EMPTY dep, `m` is EMPTY-dep, so the
            // naive clash dep-set omits D.
            DlClause {
                body: vec![Atom::Class(k, X), Atom::Class(m, X)],
                head: vec![],
            },
        ];
        // Seed two individuals so node 0 = {0}, node 1 = {1}.
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: 4,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        // Root carries q (the decision driver). Seed it by also asserting
        // q on individual node 1 (≠ the {0} node, so no premature merge).
        // Simpler: run from a fresh root labelled q via `new`, but we need
        // the seeded {0} node present — so build via new_seeded and add q
        // to node 1's slot through a Horn clause keyed on {1}.
        let mut clauses_with_q = clauses.clone();
        clauses_with_q.push(DlClause {
            body: vec![Atom::Class(nom1, X)],
            head: vec![Atom::Class(q, X)],
        });
        // Bug reproduced (taint disabled) ⇒ false Unsat:
        let buggy = HyperEngine::new_seeded(&clauses_with_q, &seed)
            .with_nominals(4, 2)
            .with_nn_taint_disabled()
            .decide(64);
        // Fixed (taint on) ⇒ Sat:
        let fixed = HyperEngine::new_seeded(&clauses_with_q, &seed)
            .with_nominals(4, 2)
            .decide(64);
        assert_eq!(
            buggy,
            HyperResult::Unsat,
            "without the nn_tainted fix the consistent graph should false-Unsat \
             (if this is Sat, the test no longer reproduces the hole)"
        );
        assert_eq!(
            fixed,
            HyperResult::Sat,
            "with the nn_tainted fix the consistent graph must be Sat — \
             a false-Unsat here is catastrophic (false-inconsistent)"
        );
    }

    /// **Residual (B) probe — propagate-then-clash.** Adjudicates whether
    /// the taint-the-merged-node fix is SUFFICIENT or whether the clash
    /// can escape it onto a *different* (untainted) node via a back-prop
    /// clause `R(x,y) ∧ L(y) → M(x)`: G (tainted, carrying the merge-
    /// copied under-dep `L`) is the successor `y`; `M` lands on the
    /// predecessor `H` (untainted); a `M ⊓ … → ⊥` clash then fires on `H`
    /// and reads `H.nn_tainted == false`. If this graph false-`Unsat`s
    /// even WITH the taint on, (B) is a real residual and the
    /// merge-causation-dep source fix is needed. This test pins the
    /// current behaviour so a future regression / fix is visible.
    #[test]
    fn nn_merge_propagate_then_clash_residual_b() {
        // ordinary: g_drv=cls(0) (drives G's existence + branch),
        // q=cls(1), mm=cls(2) (back-prop head), ll=cls(3) (seeded label),
        // p=cls(4) (clash-free disjunct), guard=cls(5) (always on H).
        // nominal_base = 6: {0}=cls(6), {1}=cls(7).
        let (g_drv, q, mm, ll, p, guard) = (cls(0), cls(1), cls(2), cls(3), cls(4), cls(5));
        let nom0 = cls(6);
        let role = Role::Named(RoleId::new(0));
        let clauses = vec![
            // Seeded {0} node carries `ll` (EMPTY-dep, pre-branch):
            DlClause {
                body: vec![Atom::Class(nom0, X)],
                head: vec![Atom::Class(ll, X)],
            },
            // H (root, labelled q) always carries `guard` (EMPTY):
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(guard, X)],
            },
            // H creates an R-successor G seeded with `g_drv`:
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Exists(role, g_drv, X)],
            },
            // Decision D at G: g_drv → {0} ⊔ p. Branch 1 forces nominal
            // {0} on G (⇒ NN-merge with the seeded {0} node, copying
            // `ll`); branch 2 (`p`) is clash-free.
            DlClause {
                body: vec![Atom::Class(g_drv, X)],
                head: vec![Atom::Class(nom0, X), Atom::Class(p, X)],
            },
            // Back-prop: R(x,y) ∧ ll(y) → mm(x). Lands `mm` on H (the
            // predecessor, NOT a merge survivor ⇒ untainted).
            DlClause {
                body: vec![Atom::Role(role, X, 1), Atom::Class(ll, 1)],
                head: vec![Atom::Class(mm, X)],
            },
            // Clash on H: guard ⊓ mm → ⊥ (both EMPTY-dep at H ⇒ naive
            // body_deps omits D).
            DlClause {
                body: vec![Atom::Class(guard, X), Atom::Class(mm, X)],
                head: vec![],
            },
        ];
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: 6,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        // Seed q (the H driver) onto a node so H exists carrying q. Use
        // the root from `new` is not available via new_seeded; instead key
        // q on {1} so individual node 1 plays H.
        let mut cl = clauses.clone();
        cl.push(DlClause {
            body: vec![Atom::Class(cls(7), X)],
            head: vec![Atom::Class(q, X)],
        });
        // Bug reproduced (both NN-merge dep fixes disabled) ⇒ false Unsat:
        let buggy = HyperEngine::new_seeded(&cl, &seed)
            .with_nominals(6, 2)
            .with_nn_taint_disabled()
            .decide(64);
        // Fixed (merge-causation-dep source fix on) ⇒ Sat:
        let fixed = HyperEngine::new_seeded(&cl, &seed)
            .with_nominals(6, 2)
            .decide(64);
        assert_eq!(
            buggy,
            HyperResult::Unsat,
            "without the fix the propagate-then-clash graph should false-Unsat \
             (taint-the-node alone does NOT cover this — residual B)"
        );
        // The whole graph is CONSISTENT (branch 2 = `p` is clash-free).
        // A false-`Unsat` here = residual (B) escaping the fix.
        assert_eq!(
            fixed,
            HyperResult::Sat,
            "propagate-then-clash must be Sat with the merge-causation-dep \
             source fix; an Unsat = catastrophic false-inconsistent"
        );
    }

    /// **Residual (C) probe — merge-copied-edge escape (opus re-review).**
    /// The back-prop clause fires over an edge COPIED by the NN-merge
    /// (the seeded `{0}` node's `R({0}, {1})` assertion), whose target's
    /// `birth_deps` never received the merge-causation dep. The derived
    /// head then escapes the `nn_tainted` catch-all onto a fresh `∃`
    /// successor that clashes untainted ⇒ false-`Unsat`. Discriminator:
    /// the same graph with a Horn (non-disjunctive) decision is provably
    /// `Sat`, so the disjunctive version MUST also be `Sat`.
    #[test]
    fn nn_merge_edge_copy_residual_c() {
        let (q, ll, mm, zz, p, g) = (cls(0), cls(1), cls(2), cls(3), cls(4), cls(5));
        let nom0 = cls(6);
        let role = Role::Named(RoleId::new(0));
        let role_s = Role::Named(RoleId::new(1));
        // Decision D (disjunctive): q → {0} ⊔ p. Branch 1 places {0} on
        // node2 (carrying q) ⇒ NN-merge node2 into the seeded {0}=node0,
        // copying node0's seeded edge R(node0, node1). Branch 2 (p) is
        // clash-free ⇒ the graph is consistent.
        let disjunctive_d = DlClause {
            body: vec![Atom::Class(q, X)],
            head: vec![Atom::Class(nom0, X), Atom::Class(p, X)],
        };
        // Discriminator: Horn decision q → p (no branching, real model).
        let nondisj_d = DlClause {
            body: vec![Atom::Class(q, X)],
            head: vec![Atom::Class(p, X)],
        };
        let base = |decision: DlClause| {
            vec![
                // {1}=node1 carries `ll` (EMPTY-dep seeded label):
                DlClause {
                    body: vec![Atom::Class(cls(7), X)],
                    head: vec![Atom::Class(ll, X)],
                },
                // {2}=node2 carries `q` (the decision driver):
                DlClause {
                    body: vec![Atom::Class(cls(8), X)],
                    head: vec![Atom::Class(q, X)],
                },
                // Guard G keyed on q ⇒ only on node2 (gates the back-prop
                // so the INITIAL fixpoint over node0's own edge is
                // clash-free; the clash arises only inside branch 1):
                DlClause {
                    body: vec![Atom::Class(q, X)],
                    head: vec![Atom::Class(g, X)],
                },
                decision,
                // Guarded back-prop over the COPIED edge:
                // R(x,y) ∧ ll(y) ∧ G(x) → mm(x):
                DlClause {
                    body: vec![
                        Atom::Role(role, X, 1),
                        Atom::Class(ll, 1),
                        Atom::Class(g, X),
                    ],
                    head: vec![Atom::Class(mm, X)],
                },
                // mm spawns a fresh untainted ∃-successor that clashes:
                DlClause {
                    body: vec![Atom::Class(mm, X)],
                    head: vec![Atom::Exists(role_s, zz, X)],
                },
                DlClause {
                    body: vec![Atom::Class(zz, X)],
                    head: vec![],
                },
            ]
        };
        let seed = AboxSeed {
            num_individuals: 3,
            nominal_base: 6,
            property_assertions: vec![(0, role, 1)],
            same_pairs: vec![],
        };
        let discriminator = HyperEngine::new_seeded(&base(nondisj_d), &seed)
            .with_nominals(6, 3)
            .decide(64);
        let exploit = HyperEngine::new_seeded(&base(disjunctive_d), &seed)
            .with_nominals(6, 3)
            .decide(64);
        assert_eq!(
            discriminator,
            HyperResult::Sat,
            "Horn discriminator proves the graph is consistent"
        );
        assert_eq!(
            exploit,
            HyperResult::Sat,
            "merge-copied-edge back-prop must not false-Unsat a consistent graph (residual C)"
        );
    }

    /// `nn_tainted` backjump-soundness pin: an NN-merge that forces two
    /// genuinely-disjoint nominals onto one node must STILL be Unsat (the
    /// taint only widens the clash dep-set to `DepSet::ALL`; it must
    /// never lose a real refutation). Class `a`(cls 0) implies
    /// `∃R.{0}` and `∃R.{1}`, `≤1 R`, and `{0}⊓{1}⊑⊥` — the two
    /// nominal successors are merged by `≤1`, the NN-rule then tries to
    /// coincide them with the seeded nominal nodes, and the disjointness
    /// clashes. Real Unsat, preserved with and without the taint path.
    #[test]
    fn nn_merge_real_clash_stays_unsat() {
        let role = Role::Named(RoleId::new(0));
        let (a, n0, n1) = (cls(0), cls(2), cls(3));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, n0, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, n1, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, None, 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(n0, X), Atom::Class(n1, X)],
                head: vec![],
            },
        ];
        let r = HyperEngine::new(&clauses, a).with_nominals(2, 2).decide(64);
        assert_eq!(
            r,
            HyperResult::Unsat,
            "≤1 R merging two disjoint nominal successors must stay Unsat"
        );
    }

    #[test]
    fn guarded_reseed_keeps_recovered_work_but_only_accelerates_on_clash() {
        let mut engine = HyperEngine::new(&[], cls(0)).with_double_blocking();
        engine.equal_parent_labels = true;
        engine.reseed_net_hit = true;
        assert!(engine.reseed_needs_retry(HyperResult::Sat));
        engine.refused_parent_scans = 1;
        assert!(!engine.reseed_needs_retry(HyperResult::Sat));
        assert!(engine.reseed_needs_retry(HyperResult::Unsat));
        engine.refused_parent_scans = 0;
        engine.saw_backwards_obligation = true;
        assert!(!engine.reseed_needs_retry(HyperResult::Sat));
        assert!(engine.reseed_needs_retry(HyperResult::Unsat));
        engine.equal_parent_labels = false;
        assert!(engine.reseed_needs_retry(HyperResult::Sat));
    }

    #[test]
    fn guarded_cycle_closes_after_backward_propagation() {
        // Each node on A -> B -> C -> A eventually carries all three
        // markers. At the frontier its parent still lacks the third one.
        let r = Role::Named(RoleId::new(0));
        let mut clauses = vec![];
        for i in 0..3 {
            clauses.push(DlClause {
                body: vec![Atom::Class(cls(i), X)],
                head: vec![Atom::Exists(r, cls((i + 1) % 3), X)],
            });
            let marker = cls(i + 3);
            clauses.push(DlClause {
                body: vec![Atom::Class(cls(i), X)],
                head: vec![Atom::Class(marker, X)],
            });
            clauses.push(DlClause {
                body: vec![Atom::Class(marker, X), Atom::Role(r.flip(), X, 1)],
                head: vec![Atom::Class(marker, 1)],
            });
        }
        let mut engine = HyperEngine::new(&clauses, cls(0)).with_double_blocking();
        engine.equal_parent_labels = true;
        assert_eq!(engine.run(1024), HyperResult::Sat);
        assert!(engine.saw_backwards_obligation);
        assert!(engine.node_count() < 12);
        for i in 3..6 {
            assert!(engine.root_labels().contains(&cls(i)));
        }
    }

    #[test]
    fn filler_proof_tracks_the_existential_across_backtracking() {
        let r = Role::Named(RoleId::new(0));
        let clauses = [DlClause {
            body: vec![Atom::Class(cls(1), X)],
            head: vec![Atom::Class(cls(2), X)],
        }];
        let mut e = HyperEngine::new(&clauses, cls(0));
        e.equal_parent_labels = true;
        e.saw_backwards_obligation = true;
        let before = e.save();
        let decision = DepSet::singleton(3);
        e.fire_exists(HNode(0), r, cls(1), decision);
        assert!(e.nodes[1].has(cls(2)));
        assert_eq!(e.nodes[1].deps_of(cls(2)), decision);
        e.restore(before);
        assert_eq!(e.nodes.len(), 1);
        // Reuse the same node slot on the alternative branch.
        e.fire_exists(HNode(0), r, cls(3), DepSet::EMPTY);
        assert!(!e.nodes[1].has(cls(2)));
    }

    #[test]
    fn backjump_retracts_the_existential_and_its_proof() {
        let r = Role::Named(RoleId::new(0));
        let clauses = [
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(r, cls(1), X), Atom::Class(cls(3), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(2), X)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        e.reset_for_decide(64, None);
        e.equal_parent_labels = true;
        e.saw_backwards_obligation = true;
        e.seed_worklist_from_graph();
        assert_eq!(e.solve(64), HyperResult::Sat);
        assert!(e.stats.restores > 0);
        assert_eq!(e.nodes.len(), 1);
        assert!(e.nodes[0].edges.is_empty());
        assert!(e.nodes[0].has(cls(3)));
        assert!(!e.nodes[0].has(cls(2)));
    }

    #[test]
    fn ranking_rechecks_visible_and_counted_nominal_witnesses() {
        let role = Role::Named(RoleId::new(0));
        for counted in [false, true] {
            let mut engine = HyperEngine::new(&[], cls(0))
                .with_double_blocking()
                .with_nominals(10, 1);
            engine.equal_parent_labels = true;
            engine.block_witness_on = true;
            engine.nominal_guard = true;
            engine.nn_guard = true;
            let witness = engine.new_node();
            let child = engine.new_node();
            for node in [witness, child] {
                engine.set_parent(node, HNode(0));
                engine.nodes[node.index()].parent_role = Some(role);
                engine.add_label(node, cls(1), DepSet::EMPTY);
            }
            engine.block_witness.resize(engine.nodes.len(), u32::MAX);
            engine.block_witness[child.index()] = witness.0;
            assert!(engine.still_blocked_for_ranking(child, &mut Vec::new()));
            if counted {
                let nominal = engine.new_node();
                engine.nodes[witness.index()].edges.push((role, nominal));
                engine.nodes[nominal.index()].preds.push((role, witness));
                engine.nodes[nominal.index()]
                    .at_most
                    .push((role.flip(), None, 1));
                engine.add_label(nominal, cls(10), DepSet::EMPTY);
                assert!(engine.nn_counted(witness));
            } else {
                engine.add_label(witness, cls(10), DepSet::EMPTY);
            }
            assert!(
                !engine.still_blocked_for_ranking(child, &mut Vec::new()),
                "counted={counted}"
            );
        }
    }

    #[test]
    fn filler_proof_requires_signed_edge_and_deterministic_head() {
        let r = Role::Named(RoleId::new(0));
        let clauses = [
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(r, cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), 1), Atom::Role(r, X, 1)],
                head: vec![Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), 1), Atom::Role(r.flip(), X, 1)],
                head: vec![Atom::Class(cls(3), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), 1), Atom::Role(r, X, 1)],
                head: vec![Atom::Class(cls(4), X), Atom::Class(cls(5), X)],
            },
        ];
        let engine = HyperEngine::new(&clauses, cls(0));
        assert_eq!(
            engine.filler_consequences(cls(0), 1, &mut 100),
            [cls(0), cls(2)]
        );
        assert_eq!(engine.filler_consequences(cls(0), 1, &mut 0), [cls(0)]);
    }

    #[test]
    fn cyclic_existential_terminates_via_blocking() {
        // A(x)→∃R.A(x). Naively infinite; anywhere blocking caps it.
        let r = Role::Named(RoleId::new(0));
        let clauses = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Exists(r, cls(0), X)],
        }];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.run(1024), HyperResult::Sat);
        // Root + one successor, then the successor is blocked by the
        // root (same label set {A}).
        assert!(
            e.node_count() <= 2,
            "blocking should cap at 2 nodes, got {}",
            e.node_count()
        );
    }

    #[test]
    fn forall_propagates_into_successor() {
        // A(x)→∃R.B(x); A(x)∧R(x,y)→C(y). The R-successor (seeded B)
        // also gains C. Root stays sat.
        let r = Role::Named(RoleId::new(0));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(r, cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(0), X), Atom::Role(r, X, 1)],
                head: vec![Atom::Class(cls(2), 1)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.run(1024), HyperResult::Sat);
        // Two nodes: root {A}, successor {B,C}.
        assert_eq!(e.node_count(), 2);
    }

    #[test]
    fn existential_backprop_derives_subsumer_on_root() {
        // The EL `∃R.E ⊑ F` shape, hand-clausified as
        // `R(x,y) ∧ E(y) → F(x)`. With C ⊑ ∃R.D, D ⊑ E, the root
        // (C) must gain F via back-propagation from its successor.
        // Proves the engine handles class-atoms on the successor
        // variable in a body (the fire_clause class-on-y fix),
        // independent of the clausifier (which doesn't yet produce
        // this clause from ∃-on-LHS — see hyper Phase H1b note).
        let r = Role::Named(RoleId::new(0));
        let c = cls(0);
        let d = cls(1);
        let e_cls = cls(2);
        let f = cls(3);
        let clauses = vec![
            // C(x) → ∃R.D(x)
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Exists(r, d, X)],
            },
            // D(x) → E(x)
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![Atom::Class(e_cls, X)],
            },
            // R(x,y) ∧ E(y) → F(x)
            DlClause {
                body: vec![Atom::Role(r, X, 1), Atom::Class(e_cls, 1)],
                head: vec![Atom::Class(f, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, c);
        assert_eq!(engine.run(1024), HyperResult::Sat);
        assert!(
            engine.root_labels().contains(&f),
            "root must gain F via ∃R.E⊑F back-prop; labels={:?}",
            engine.root_labels()
        );
    }

    #[test]
    fn universal_body_fires_everywhere() {
        // ⊤(x)→T(x): every node gains T. Root A ⇒ {A,T}.
        let clauses = vec![DlClause {
            body: vec![],
            head: vec![Atom::Class(cls(9), X)],
        }];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.run(1024), HyperResult::Sat);
        assert_eq!(e.root_labels(), &[cls(0), cls(9)]);
    }

    #[test]
    fn all_horn_detects_disjunctive_clause() {
        let horn = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X)],
        }];
        assert!(HyperEngine::all_horn(&horn));
        let disj = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
        }];
        assert!(!HyperEngine::all_horn(&disj));
    }

    // ---- H2: disjunctive-head branching ----

    #[test]
    fn one_parent_refusal_does_not_limit_siblings_after_an_unrelated_cut() {
        let mut e = HyperEngine::new(&[], cls(0)).with_double_blocking();
        e.equal_parent_labels = true;
        e.refused_parent_scans = e.parent_scan_limit();
        e.parent_refused
            .as_ref()
            .expect("parent guard enabled")
            .set(1);
        e.parent_driven_scans = 1;
        e.stats.branches_taken = 1;
        e.seed_worklist_from_graph();
        assert_eq!(e.horn_fixpoint(FIXPOINT_ITERS), HyperResult::Stalled);
        assert!(e.branch_scan_cut);
        assert!(!e.parent_scan_stalled);
    }

    // #868: begin at the growth gate with the scan allowance spent.
    // Taking B creates a witness and trips the gate. Taking C instead
    // exposes the independent contradiction A -> D or E, D -> ⊥, E -> ⊥.
    #[test]
    fn parent_stall_still_finds_independent_sibling_clash() {
        sibling_clash(None);
    }

    #[test]
    fn nested_choices_spend_the_outer_sibling_allowance() {
        let left = sibling_clash(Some(256)).expect("outer allowance");
        assert!(left < 256);
    }

    #[test]
    fn sibling_allowance_ends_before_backjump() {
        assert_eq!(sibling_clash(None), None);
    }

    fn sibling_clash(outer: Option<usize>) -> Option<usize> {
        let c = |i| Atom::Class(cls(i), X);
        let clauses = vec![
            DlClause {
                body: vec![c(0)],
                head: vec![c(1), c(2)],
            },
            DlClause {
                body: vec![c(1)],
                head: vec![Atom::Exists(Role::Named(RoleId::new(0)), cls(5), X)],
            },
            DlClause {
                body: vec![c(0)],
                head: vec![c(3), c(4)],
            },
            DlClause {
                body: vec![c(3)],
                head: vec![],
            },
            DlClause {
                body: vec![c(4)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0)).with_double_blocking();
        e.equal_parent_labels = true;
        e.mrv_ordering = false;
        while e.nodes.len() < e.num_clauses() {
            e.new_node();
        }
        e.refused_parent_scans = e.parent_scan_limit();
        e.parent_refused
            .as_ref()
            .expect("parent guard enabled")
            .set(e.refused_parent_scans);
        e.parent_driven_scans = e.refused_parent_scans;
        e.sibling_steps = outer;
        e.init_depth = 64;
        e.seed_worklist_from_graph();
        let result = e.solve(64);
        assert!(e.branch_scan_cut);
        assert_eq!(result, HyperResult::Unsat);
        assert_eq!(e.clash_deps, DepSet::EMPTY);
        e.sibling_steps
    }

    /// `A ⊑ B ⊔ C` with no further constraint: both disjuncts lead to
    /// a clash-free completion, so the root is Sat. Neither B nor C is
    /// *forced* — the first disjunct (B) is chosen and the search
    /// succeeds immediately, so the completion carries B (not C).
    #[test]
    fn disjunction_sat_takes_first_branch() {
        let clauses = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
        }];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(e.root_labels().contains(&cls(1)));
        assert!(!e.root_labels().contains(&cls(2)));
    }

    /// `A ⊑ B ⊔ C`, `B ⊑ ⊥`: the first disjunct clashes, the search
    /// restores and takes the second, so the root is Sat carrying C.
    /// Exercises the restore-on-Unsat path.
    #[test]
    fn disjunction_backtracks_to_second_branch() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
            // B ⊑ ⊥
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(
            e.root_labels().contains(&cls(2)),
            "second disjunct C must survive; labels={:?}",
            e.root_labels()
        );
        assert!(
            !e.root_labels().contains(&cls(1)),
            "first disjunct B must have been restored away; labels={:?}",
            e.root_labels()
        );
    }

    /// `A ⊑ B ⊔ C`, `B ⊑ ⊥`, `C ⊑ ⊥`: both disjuncts clash, so the
    /// root is decisively Unsat (exhaustive branch failure).
    #[test]
    fn disjunction_both_branches_clash_is_unsat() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(cls(2), X)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// Multi-level backtracking — the test that catches restore bugs.
    /// `A ⊑ B ⊔ C`, `B ⊑ D ⊔ E`, `D ⊑ ⊥`, `E ⊑ ⊥`, `C ⊑ ⊥`.
    /// Taking B forces a nested split (D⊔E) whose disjuncts both
    /// clash, so B is unsat; C also clashes, so the root is Unsat.
    #[test]
    fn nested_disjunction_exhaustive_failure_is_unsat() {
        let bot = |c: u32| DlClause {
            body: vec![Atom::Class(cls(c), X)],
            head: vec![],
        };
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![Atom::Class(cls(3), X), Atom::Class(cls(4), X)],
            },
            bot(3),
            bot(4),
            bot(2),
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// Nested split where the deep branch is satisfiable: same shape
    /// as above but `E` is left clash-free. Taking B then E yields a
    /// completion, so the root is Sat carrying B and E.
    #[test]
    fn nested_disjunction_finds_deep_model() {
        let bot = |c: u32| DlClause {
            body: vec![Atom::Class(cls(c), X)],
            head: vec![],
        };
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![Atom::Class(cls(3), X), Atom::Class(cls(4), X)],
            },
            bot(3), // D ⊑ ⊥ — first nested disjunct fails
            bot(2), // C ⊑ ⊥ — outer second disjunct fails
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(e.root_labels().contains(&cls(1)));
        assert!(e.root_labels().contains(&cls(4)));
    }

    /// Depth-bound respect: when *every* branch needs a split deeper
    /// than `max_depth`, the result is `Stalled` (undetermined) —
    /// never a false `Unsat`. `A ⊑ B ⊔ C`, `B ⊑ D ⊔ E`, `C ⊑ F ⊔ G`:
    /// both outer disjuncts leave a nested disjunction open, and
    /// `max_depth = 1` permits only the first split. Both sub-branches
    /// stall, so the overall result is Stalled (the ontology is in
    /// fact satisfiable — Stalled is the conservative "don't know").
    #[test]
    fn shallow_depth_bound_yields_stalled_not_unsat() {
        let split = |a: u32, l: u32, r: u32| DlClause {
            body: vec![Atom::Class(cls(a), X)],
            head: vec![Atom::Class(cls(l), X), Atom::Class(cls(r), X)],
        };
        let clauses = vec![split(0, 1, 2), split(1, 3, 4), split(2, 5, 6)];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(1), HyperResult::Stalled);
        // With enough depth the same ontology is decisively Sat.
        let mut e2 = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e2.decide(64), HyperResult::Sat);
    }

    /// Disjunction already satisfied is not a branch point: if a head
    /// disjunct is forced true by Horn propagation, `decide` must not
    /// branch on it. `A ⊑ B`, `A ⊑ B ⊔ C` ⇒ Sat, and `find_open`
    /// finds nothing because B is already present.
    #[test]
    fn satisfied_disjunct_is_not_a_branch_point() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        // Horn propagation forces B before any branching, so the
        // disjunction is already satisfied — `decide` must not branch
        // and therefore must not add the unforced second disjunct C.
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(e.root_labels().contains(&cls(1)));
        assert!(!e.root_labels().contains(&cls(2)));
    }

    /// Multi-role body (two-role chain): `A(x) ∧ R(x,y) ∧ B(y) ∧
    /// S(y,z) ∧ C(z) → D(x)`. With `A ⊑ ∃R.B`, `B ⊑ ∃S.C` the root
    /// (A) gains a chain `x —R→ y(B) —S→ z(C)`, so the chain clause
    /// fires and the root gains D. The `SpicyPizzaEquivalent` shape.
    #[test]
    fn multi_role_chain_body_fires() {
        let role_r = Role::Named(RoleId::new(0));
        let role_s = Role::Named(RoleId::new(1));
        let (ca, cb, cc, cd) = (cls(0), cls(1), cls(2), cls(3));
        let clauses = vec![
            // A(x) → ∃R.B(x)
            DlClause {
                body: vec![Atom::Class(ca, X)],
                head: vec![Atom::Exists(role_r, cb, X)],
            },
            // B(x) → ∃S.C(x)
            DlClause {
                body: vec![Atom::Class(cb, X)],
                head: vec![Atom::Exists(role_s, cc, X)],
            },
            // A(x) ∧ R(x,y) ∧ B(y) ∧ S(y,z) ∧ C(z) → D(x)
            DlClause {
                body: vec![
                    Atom::Class(ca, X),
                    Atom::Role(role_r, X, 1),
                    Atom::Class(cb, 1),
                    Atom::Role(role_s, 1, 2),
                    Atom::Class(cc, 2),
                ],
                head: vec![Atom::Class(cd, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, ca);
        assert_eq!(engine.run(1024), HyperResult::Sat);
        assert!(
            engine.root_labels().contains(&cd),
            "root must gain D via the two-role chain; labels={:?}",
            engine.root_labels()
        );
    }

    // ---- H3c: ≤n merge ----

    /// `≤1 R` with two disjoint `R`-successors is Unsat: the merge
    /// rule must identify them, and `A ⊓ B → ⊥` clashes. `C ⊑ ∃R.A`,
    /// `C ⊑ ∃R.B`, `A ⊓ B ⊑ ⊥`, `C ⊑ ≤1 R`.
    #[test]
    fn at_most_one_with_two_disjoint_successors_is_unsat() {
        let role = Role::Named(RoleId::new(0));
        let (root, ca, cb) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, ca, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cb, X)],
            },
            DlClause {
                body: vec![Atom::Class(ca, X), Atom::Class(cb, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// `HF3a` canary: `≥2 R.⊤ ⊓ ≤1 R.⊤` is unsat. `≥2` must generate two
    /// pairwise-`≠` R-successors; `≤1` then forces a merge, but the `≠`
    /// makes the merge clash. Today `≥n` is a no-op, so this wrongly
    /// reports Sat. See `docs/hypertableau-hf3-scoping.md` §2.
    #[test]
    fn at_least_two_with_at_most_one_is_unsat() {
        let role = Role::Named(RoleId::new(0));
        let root = cls(0);
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtLeast(role, None, 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// #190 gap 2: a `≥n` disjunct whose count already holds must close its `⊔`.
    /// `generate_at_least` declines when `n` distinct successors exist, so if
    /// `head_atom_satisfied` never counts `AtLeast` as satisfied, picking that
    /// disjunct is a no-op that leaves the clause open and the search re-picks
    /// it at every level until the depth cap (`Stalled` on a satisfiable class).
    #[test]
    fn at_least_disjunct_already_met_closes_its_disjunction() {
        let role = Role::Named(RoleId::new(0));
        let (a, b, c, d) = (cls(0), cls(1), cls(2), cls(3));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            // `b ⊓ c ⊑ ⊥` keeps the two witnesses distinct nodes.
            DlClause {
                body: vec![Atom::Class(b, X), Atom::Class(c, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(role, None, 2, X), Atom::Class(d, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, a);
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        assert_eq!(
            engine.decide_with_deadline(16, Some(deadline)),
            HyperResult::Sat
        );
        assert_eq!(
            engine.stats().branches_taken,
            0,
            "the `⊔` is already satisfied by the two `∃` witnesses and must not branch"
        );
    }

    /// #190 gap 1/2: an INVERSE `≥n` disjunct must count as satisfied when the
    /// node already has `n` distinct predecessors — here the `r`-predecessor
    /// that generated it — rather than branch or generate more.
    #[test]
    fn inverse_at_least_disjunct_met_by_a_predecessor_closes_its_disjunction() {
        if !crate::inverse_func_merge_enabled() {
            return; // `distinct_role_succ` counts predecessors only with it on
        }
        let role = RoleId::new(0);
        let (a, b, d) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(Role::Named(role), b, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![
                    Atom::AtLeast(Role::Inverse(role), Some(a), 1, X),
                    Atom::Class(d, X),
                ],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, a);
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        assert_eq!(
            engine.decide_with_deadline(16, Some(deadline)),
            HyperResult::Sat
        );
        assert_eq!(
            engine.stats().branches_taken,
            0,
            "`b`'s `a`-predecessor already satisfies `≥1 r⁻.a`; the `⊔` must not branch"
        );
    }

    /// `HF3a` boundary canary: `≥2 R.⊤ ⊓ ≤2 R.⊤` is **Sat** (n == m, no
    /// clash). Two `≠` successors generated, `≤2` is satisfied without
    /// merging. Pins the off-by-one in the count comparison: `≥n` fires
    /// at count 0 < 2, and `find_open_at_most` does not flag 2 ≤ 2.
    #[test]
    fn at_least_two_with_at_most_two_is_sat() {
        let role = Role::Named(RoleId::new(0));
        let root = cls(0);
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtLeast(role, None, 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Sat);
    }

    /// `HF3a` termination canary: cyclic `A ⊑ ≥2 R.A` is **Sat** and must
    /// terminate. Generation creates two `A`-successors; each carries
    /// `{A} ⊆ {A}` of the root, so anywhere blocking blocks them and
    /// they generate nothing further. Proves the blocking-gates-`≥n`
    /// invariant (a no-block design would loop forever). See
    /// `docs/hypertableau-hf3-scoping.md` §1 `HF3b`.
    #[test]
    fn at_least_cyclic_terminates_sat() {
        let role = Role::Named(RoleId::new(0));
        let a = cls(0);
        let clauses = vec![DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::AtLeast(role, Some(a), 2, X)],
        }];
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(e.decide(64), HyperResult::Sat);
    }

    /// `HF3b` probe A: count-based hole. `A ⊑ ∃R.C`, `A ⊑ ≥2 R.C`,
    /// `A ⊑ ≤1 R.C` — should be Unsat (≥2 ⊓ ≤1 contradict) even with a
    /// pre-existing `∃` successor.
    #[test]
    fn hf3b_probe_existing_succ_plus_geq_leq_is_unsat() {
        let role = Role::Named(RoleId::new(0));
        let (a, c) = (cls(0), cls(1));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(role, Some(c), 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, Some(c), 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// `HF3b` probe B: non-root cardinality. `A ⊑ ∃R.B`, `B ⊑ ≥2 S.C`,
    /// `B ⊑ ≤1 S.C` — the `B`-node is a *successor* of the root; its
    /// `≥2 ⊓ ≤1` clash must propagate (making `A` unsat).
    #[test]
    fn hf3b_probe_nonroot_cardinality_clash_is_unsat() {
        let (role_r, role_s) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (ca, cb, cc) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(ca, X)],
                head: vec![Atom::Exists(role_r, cb, X)],
            },
            DlClause {
                body: vec![Atom::Class(cb, X)],
                head: vec![Atom::AtLeast(role_s, Some(cc), 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(cb, X)],
                head: vec![Atom::AtMost(role_s, Some(cc), 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, ca);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// `HF3b` probe C: termination ping-pong. Cyclic `A ⊑ ≥2 R.A` with
    /// `A ⊑ ≤1 R.A` — generation then forced `≠` merge clash; must
    /// terminate as Unsat (not loop via generate↔merge).
    #[test]
    fn hf3b_probe_cyclic_geq_leq_terminates_unsat() {
        let role = Role::Named(RoleId::new(0));
        let a = cls(0);
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(role, Some(a), 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, Some(a), 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// `HF3b` probe D: the exact `TODO`-warned skip case. Two *distinct*
    /// `∃` successors both `C` (so `≥2 R.C` is count-satisfied and
    /// generation is skipped, leaving them un-`≠`), then `≤1 R.C`
    /// merges them — must still be Unsat. Works because the count-based
    /// skip does **not** set fire-once, so after the merge drops the
    /// count, generation fires (creating `≠` successors) and the next
    /// `≤1` merge clashes. Confirms the regen hole flagged for `HF3b`
    /// is not reachable under the generate-`n`-fresh design.
    #[test]
    fn hf3b_probe_skip_then_merge_is_unsat() {
        let role = Role::Named(RoleId::new(0));
        let (a, c, c1, c2) = (cls(0), cls(1), cls(2), cls(3));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c1, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c2, X)],
            },
            DlClause {
                body: vec![Atom::Class(c1, X)],
                head: vec![Atom::Class(c, X)],
            },
            DlClause {
                body: vec![Atom::Class(c2, X)],
                head: vec![Atom::Class(c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(role, Some(c), 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, Some(c), 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    /// `≤2 R` with two successors is Sat — no merge needed.
    #[test]
    fn at_most_two_with_two_successors_is_sat() {
        let role = Role::Named(RoleId::new(0));
        let (root, ca, cb) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, ca, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cb, X)],
            },
            DlClause {
                body: vec![Atom::Class(ca, X), Atom::Class(cb, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Sat);
    }

    /// `≤2 R` with three *non*-disjoint successors is Sat: two of them
    /// can merge into one group, leaving 2 ≤ 2. This is the case the
    /// partition enumerator must solve (the increment-1 clique check does
    /// not fire — no forced-distinct clique exceeds 2). Guards that the
    /// enumerator finds a valid partition (Sat) rather than spuriously
    /// concluding Unsat, and that it doesn't explode the branch count.
    #[test]
    fn at_most_two_with_three_mergeable_successors_is_sat() {
        let role = Role::Named(RoleId::new(0));
        let (root, ca, cb, cd) = (cls(0), cls(1), cls(2), cls(3));
        // No disjointness among ca/cb/cd, so any two can merge.
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, ca, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cb, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cd, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Sat);
        // Partitions of 3 items into ≤2 blocks = 4; the enumerator tries
        // each once and stops at the first Sat — far below the pairwise
        // loop's order-redundant exploration.
        assert!(
            e.stats().merge_branches <= 4,
            "partition dedup should bound merge branches; got {}",
            e.stats().merge_branches
        );
    }

    /// `≤2 R` with three pairwise-disjoint successors is Unsat (the
    /// `InterestingPizza` shape): every pairwise merge clashes.
    #[test]
    fn at_most_two_with_three_disjoint_successors_is_unsat() {
        let role = Role::Named(RoleId::new(0));
        let (root, ca, cb, cd) = (cls(0), cls(1), cls(2), cls(3));
        let bot2 = |lhs, rhs| DlClause {
            body: vec![Atom::Class(lhs, X), Atom::Class(rhs, X)],
            head: vec![],
        };
        let exists = |inner| DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::Exists(role, inner, X)],
        };
        let clauses = vec![
            exists(ca),
            exists(cb),
            exists(cd),
            bot2(ca, cb),
            bot2(ca, cd),
            bot2(cb, cd),
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Unsat);
    }

    #[test]
    fn scan_limit_requires_a_proven_cardinality_clash() {
        let role = Role::Named(RoleId::new(0));
        let other = Role::Named(RoleId::new(1));
        let clauses = [DlClause {
            body: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            head: vec![],
        }];
        for (second, expected) in [(cls(1), HyperResult::Stalled), (cls(2), HyperResult::Unsat)] {
            let mut e = HyperEngine::new(&clauses, cls(0)).with_double_blocking();
            e.equal_parent_labels = true;
            // A pending merge on the first role neither proves a clash nor
            // rules one out on the second role.
            for (edge, label) in [
                (role, cls(1)),
                (role, cls(1)),
                (other, cls(1)),
                (other, second),
            ] {
                let child = e.new_node();
                e.add_label(child, label, DepSet::EMPTY);
                e.nodes[0].edges.push((edge, child));
            }
            e.nodes[0]
                .at_most
                .extend([(role, None, 1), (other, None, 1)]);
            e.refused_parent_scans = e.parent_scan_limit();
            e.seed_worklist_from_graph();
            assert_eq!(e.horn_fixpoint(100), expected);
        }
    }

    /// The cardinality clash pre-check fires on the `InterestingPizza`
    /// shape (`≤2` with three pairwise-disjoint successors): the verdict
    /// is `Unsat` and **no merge branching happens** — the clique
    /// certificate short-circuits it. Guards that the new path is live
    /// (not silently dead) and actually collapses the blow-up.
    #[test]
    fn at_most_clash_precheck_collapses_branching() {
        let role = Role::Named(RoleId::new(0));
        let (root, ca, cb, cd) = (cls(0), cls(1), cls(2), cls(3));
        let bot2 = |lhs, rhs| DlClause {
            body: vec![Atom::Class(lhs, X), Atom::Class(rhs, X)],
            head: vec![],
        };
        let exists = |inner| DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::Exists(role, inner, X)],
        };
        let clauses = vec![
            exists(ca),
            exists(cb),
            exists(cd),
            bot2(ca, cb),
            bot2(ca, cd),
            bot2(cb, cd),
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, None, 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(64), HyperResult::Unsat);
        assert_eq!(
            e.stats().branches_taken,
            0,
            "clash pre-check should fire with zero merge branching"
        );
    }

    /// Soundness guard (advisor's discriminating negative): `≤1 R.C`
    /// with two `R`-successors that are mutually disjoint but where only
    /// **one** is forced to be `C` must stay **Sat**. The candidate set
    /// is `distinct_role_succ(.., Some(C))` (definitely-`C` only), so the
    /// non-`C` successor is not counted and there is no false clash.
    #[test]
    fn at_most_precheck_does_not_overcount_unqualified_successors() {
        let role = Role::Named(RoleId::new(0));
        // root: ∃R.C and ∃R.D ; C ⊓ D ⊑ ⊥ ; ≤1 R.C
        let (root, cc, cd) = (cls(0), cls(1), cls(2));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cc, X)],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cd, X)],
            },
            // C and D disjoint — but the ≤1 is qualified on C only.
            DlClause {
                body: vec![Atom::Class(cc, X), Atom::Class(cd, X)],
                head: vec![],
            },
            DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::AtMost(role, Some(cc), 1, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(
            e.decide(64),
            HyperResult::Sat,
            "only one successor is forced to be C, so ≤1 R.C holds"
        );
    }

    /// Instrumentation: branching tracked when it happens, zero on
    /// pure-Horn input (the "fast but branches==0 says nothing" guard
    /// for the H2b wall measurement).
    #[test]
    fn stats_track_branching_and_are_zero_on_horn() {
        // Horn: no branches.
        let horn = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X)],
        }];
        let mut e = HyperEngine::new(&horn, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.stats().branches_taken, 0);
        assert_eq!(e.stats().max_branch_depth, 0);

        // Disjunction with a clashing first branch: ≥2 disjuncts
        // asserted, ≥1 restore, depth ≥1.
        let disj = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X), Atom::Class(cls(2), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&disj, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.stats().branches_taken, 2);
        assert_eq!(e.stats().restores, 1);
        assert_eq!(e.stats().max_branch_depth, 1);
    }

    /// `decide` reduces to the Horn fixpoint when the clause set is
    /// all-Horn: same Sat result and root labels as `run`.
    #[test]
    fn decide_matches_run_on_horn_input() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Class(cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(1), X)],
                head: vec![Atom::Class(cls(2), X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.root_labels(), &[cls(0), cls(1), cls(2)]);
    }

    /// `DepSet` algebra — the off-by-one surface for unsound pruning.
    #[test]
    fn depset_operations() {
        assert!(!DepSet::EMPTY.contains(0));
        // singleton / contains / insert
        let s = DepSet::singleton(3);
        assert!(s.contains(3) && !s.contains(2) && !s.contains(4));
        assert_ne!(s, DepSet::EMPTY);
        let s = s.insert(0).insert(5);
        assert!(s.contains(0) && s.contains(3) && s.contains(5) && !s.contains(1));
        // union
        let u = DepSet::singleton(1).union(DepSet::singleton(8));
        assert!(u.contains(1) && u.contains(8) && !u.contains(2));
        // remove clears exactly one level (the exhausted-decision rule)
        let r = u.remove(8);
        assert!(r.contains(1) && !r.contains(8));
        assert_eq!(DepSet::singleton(1).remove(1), DepSet::EMPTY);
        // remove of an absent level is a no-op
        assert!(DepSet::singleton(1).remove(2).contains(1));
        // overflow is conservative: contains everything, remove is inert
        assert!(DepSet::ALL.contains(0) && DepSet::ALL.contains(127) && DepSet::ALL.contains(200));
        assert!(DepSet::ALL.remove(5).contains(5));
        assert_ne!(DepSet::ALL, DepSet::EMPTY);
        // level >= 128 degrades to overflow (conservative)
        assert!(DepSet::singleton(200).contains(0)); // overflow ⇒ contains all
    }

    /// Backjumping canary: `n` independent root disjunctions
    /// `R ⊑ ⊓ᵢ(Aᵢ ⊔ Bᵢ)`, where only the **first and last** pair clash
    /// (all four combinations of `{A₁,B₁} × {Aₙ,Bₙ}` are `⊥`), so `R` is
    /// unsat. The `n-2` middle disjunctions are irrelevant to the clash.
    /// Chronological backtracking re-explores those `2^(n-2)` irrelevant
    /// combinations; dependency-directed backjumping recognises the
    /// clash depends only on decisions 1 and `n` and closes `R` in a
    /// linear number of branches. The branch-count bound is what the
    /// backjumping phase must satisfy — it fails (blows up) today.
    #[test]
    fn backjumping_collapses_irrelevant_middle_decisions() {
        const N: u32 = 8;
        let root = cls(0);
        let a = |i: u32| cls(2 * i - 1); // Aᵢ
        let b = |i: u32| cls(2 * i); // Bᵢ
        let mut clauses = Vec::new();
        for i in 1..=N {
            clauses.push(DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Class(a(i), X), Atom::Class(b(i), X)],
            });
        }
        // First (1) and last (N) pair clash in all four combinations.
        for &first in &[a(1), b(1)] {
            for &last in &[a(N), b(N)] {
                clauses.push(DlClause {
                    body: vec![Atom::Class(first, X), Atom::Class(last, X)],
                    head: vec![],
                });
            }
        }
        let mut e = HyperEngine::new(&clauses, root);
        assert_eq!(e.decide(256), HyperResult::Unsat);
        let branches = e.stats().branches_taken;
        assert!(
            branches <= 4 * u64::from(N),
            "backjumping should close R in O(N) branches, got {branches} (2^(N-2) = blowup)"
        );
    }

    #[test]
    fn satisfiability_labels_returns_horn_consequences_at_seed_node() {
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_core::ir::ClassId;

        let q = ClassId::new(100);
        let a = ClassId::new(101);
        let b = ClassId::new(102);

        let clauses = vec![
            // q ⊑ a (q's seed label triggers a)
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(a, X)],
            },
            // a ⊑ b (then b)
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(b, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, q);
        let result = engine.decide(8);
        assert_eq!(result, HyperResult::Sat, "Horn fixpoint should be Sat");

        let labels = engine
            .satisfiability_labels(q)
            .expect("Sat result must expose seed-node labels");
        assert!(
            labels.contains(&a),
            "labels must contain A (q ⊑ a): {labels:?}"
        );
        assert!(
            labels.contains(&b),
            "labels must contain B (Horn-derived): {labels:?}"
        );
        assert!(
            labels.contains(&q),
            "labels include the seed class itself: {labels:?}"
        );
    }

    #[test]
    fn satisfiability_labels_resolves_through_merge() {
        // Regression test for a correctness bug: `merge()` copies labels
        // from the merged-away node into the representative but leaves
        // stale labels behind on the source. The prior linear-scan
        // implementation returned the FIRST node containing `seed`,
        // typically `nodes[0]` (stale). The fix reads
        // `nodes[resolve(HNode(0))].labels` so the canonical
        // post-merge union is returned.
        //
        // Limitation: this test does not force a true merge — forcing
        // a merge requires a `≤n R.C` clause setup (a few dozen lines
        // of clause-building). What it DOES pin is the contract:
        // `satisfiability_labels` must walk the union-find from
        // node 0, not scan-and-pick. A regression that reverts to
        // a linear scan would still pass; a regression that reads
        // `nodes[0].labels` directly (ignoring `resolve`) would also
        // pass when no merge has occurred. The structural fix is
        // verified by code review + the corpus delta on GALEN/SIO.
        use owl_dl_core::clause::{Atom, DlClause, X};
        use owl_dl_core::ir::ClassId;

        let q = ClassId::new(200);
        let a = ClassId::new(201);
        let b = ClassId::new(202);

        let clauses = vec![
            // q ⊑ a
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(a, X)],
            },
            // q ⊑ b
            DlClause {
                body: vec![Atom::Class(q, X)],
                head: vec![Atom::Class(b, X)],
            },
        ];
        let mut engine = HyperEngine::new(&clauses, q);
        let result = engine.decide(8);
        assert_eq!(result, HyperResult::Sat);

        let labels = engine
            .satisfiability_labels(q)
            .expect("Sat result must expose seed-node labels");
        assert!(labels.contains(&a), "labels must contain A: {labels:?}");
        assert!(labels.contains(&b), "labels must contain B: {labels:?}");
        assert!(labels.contains(&q));
    }

    // ── seeded_individual_labels (pseudo-model realize shortcut, Task 1) ──

    /// **Derived-label canary (Step 2).** Seed `{a} ⊑ D`, `D ⊑ E` over a
    /// single-individual `new_seeded` engine. After `Sat`,
    /// `seeded_individual_labels(a_idx)` must contain BOTH `D` (asserted-via-
    /// nominal) and `E` (Horn-derived, NOT asserted) — guards the
    /// under-reporting landmine (a naive read that stops at asserted labels
    /// would miss `E`).
    #[test]
    fn seeded_individual_labels_includes_derived_class() {
        let (d, e) = (cls(0), cls(1));
        let nom_a = cls(10); // nominal_base = 10, individual a = index 0
        let clauses = vec![
            // {a} ⊑ D
            DlClause {
                body: vec![Atom::Class(nom_a, X)],
                head: vec![Atom::Class(d, X)],
            },
            // D ⊑ E
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![Atom::Class(e, X)],
            },
        ];
        let seed = AboxSeed {
            num_individuals: 1,
            nominal_base: 10,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        let mut engine = HyperEngine::new_seeded(&clauses, &seed).with_nominals(10, 1);
        let result = engine.decide(64);
        assert_eq!(result, HyperResult::Sat);

        let labels = engine
            .seeded_individual_labels(0)
            .expect("Sat result must expose individual 0's labels");
        assert!(
            labels.contains(&d),
            "labels must contain D (asserted): {labels:?}"
        );
        assert!(
            labels.contains(&e),
            "labels must contain E (Horn-derived, not asserted): {labels:?}"
        );
    }

    /// **Merge canary (Step 4 — mandatory, the landmine).** Seed
    /// `SameIndividual(a, b)` + `ClassAssertion(D, a)` + `D ⊑ E` over a
    /// 2-individual `new_seeded` engine. `new_seeded`'s `same_pairs` loop
    /// merges `b`'s node into `a`'s survivor via `HyperEngine::merge` at
    /// CONSTRUCTION time (before `decide` runs), so `b`'s own node keeps its
    /// stale pre-merge labels (just its own nominal) forever — the Horn
    /// fixpoint only ever derives `D`/`E` on the survivor `a`. A naive
    /// `nodes[b_idx].labels` read would therefore miss both `D` and `E`.
    /// `seeded_individual_labels(b_idx)` MUST resolve through the union-find
    /// to `a`'s node and return both.
    #[test]
    fn seeded_individual_labels_resolves_through_same_individual_merge() {
        let (d, e) = (cls(0), cls(1));
        let (nom_a, nom_b) = (cls(10), cls(11)); // nominal_base = 10
        let clauses = vec![
            // ClassAssertion(D, a): {a} ⊑ D
            DlClause {
                body: vec![Atom::Class(nom_a, X)],
                head: vec![Atom::Class(d, X)],
            },
            // D ⊑ E
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![Atom::Class(e, X)],
            },
        ];
        let seed = AboxSeed {
            num_individuals: 2,
            nominal_base: 10,
            property_assertions: vec![],
            same_pairs: vec![(0, 1)], // SameIndividual(a, b): a survives, b merged away
        };
        let mut engine = HyperEngine::new_seeded(&clauses, &seed).with_nominals(10, 2);
        let result = engine.decide(64);
        assert_eq!(result, HyperResult::Sat);

        let labels_a = engine
            .seeded_individual_labels(0)
            .expect("Sat result must expose individual 0's (survivor's) labels");
        assert!(labels_a.contains(&d) && labels_a.contains(&e));

        let labels_b = engine
            .seeded_individual_labels(1)
            .expect("Sat result must expose individual 1's (merged-away) labels");
        assert!(
            labels_b.contains(&nom_b),
            "b's own nominal must still be present: {labels_b:?}"
        );
        assert!(
            labels_b.contains(&d),
            "b's node merged into a's survivor — labels must resolve and contain D: {labels_b:?}"
        );
        assert!(
            labels_b.contains(&e),
            "b's node merged into a's survivor — labels must resolve and contain E: {labels_b:?}"
        );
    }

    /// **Negative canary.** A class `F` the individual is provably NOT in
    /// (no clause derives it) must be absent from its labels — guards
    /// against an over-eager implementation that returns some superset
    /// (e.g. all classes in the clause set) instead of the node's actual
    /// completed label set.
    #[test]
    fn seeded_individual_labels_excludes_unrelated_class() {
        let (d, e, f) = (cls(0), cls(1), cls(2));
        let nom_a = cls(10);
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(nom_a, X)],
                head: vec![Atom::Class(d, X)],
            },
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![Atom::Class(e, X)],
            },
            // F is never triggered by anything reachable from {a}.
        ];
        let seed = AboxSeed {
            num_individuals: 1,
            nominal_base: 10,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        let mut engine = HyperEngine::new_seeded(&clauses, &seed).with_nominals(10, 1);
        let result = engine.decide(64);
        assert_eq!(result, HyperResult::Sat);

        let labels = engine
            .seeded_individual_labels(0)
            .expect("Sat result must expose individual 0's labels");
        assert!(labels.contains(&d) && labels.contains(&e));
        assert!(
            !labels.contains(&f),
            "F is not derivable from {{a}} and must be absent: {labels:?}"
        );
    }

    /// Defensive bounds check: an out-of-range individual index returns
    /// `None` rather than panicking.
    #[test]
    fn seeded_individual_labels_out_of_range_is_none() {
        let d = cls(0);
        let nom_a = cls(10);
        let clauses = vec![DlClause {
            body: vec![Atom::Class(nom_a, X)],
            head: vec![Atom::Class(d, X)],
        }];
        let seed = AboxSeed {
            num_individuals: 1,
            nominal_base: 10,
            property_assertions: vec![],
            same_pairs: vec![],
        };
        let mut engine = HyperEngine::new_seeded(&clauses, &seed).with_nominals(10, 1);
        assert_eq!(engine.decide(64), HyperResult::Sat);
        assert!(engine.seeded_individual_labels(5).is_none());
    }

    /// Phase 1b T3 sentinel test: `add_label_via_backprop` on a
    /// snapshot-origin node sets `snapshot_backprop_aborted`; the
    /// same call on a non-snapshot node does not. Verifies the
    /// infrastructure that Phase 3 will hook at the real
    /// inverse-role / merge back-prop sites.
    #[test]
    fn sentinel_fires_on_simulated_backprop_into_snapshot_node() {
        // Build a snapshot of a single-class Horn ontology.
        let clauses: Vec<DlClause> = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X)],
        }];
        let mut eng = HyperEngine::new(&clauses, cls(0));
        assert_eq!(eng.decide(64), HyperResult::Sat);
        let snap = eng.satisfiability_snapshot(cls(0)).expect("snapshot built");

        // Reconstructed engine: root (HNode(0)) is snapshot-origin.
        let mut eng2 = HyperEngine::from_snapshot(&clauses, &snap);
        assert!(
            !eng2.snapshot_backprop_aborted(),
            "fresh from_snapshot must not have the sentinel set"
        );

        // Simulate back-prop into the snapshot root: must fire.
        eng2.add_label_via_backprop(HNode(0), cls(2), DepSet::EMPTY);
        assert!(
            eng2.snapshot_backprop_aborted(),
            "back-prop into snapshot-origin node must fire the sentinel"
        );
    }

    #[test]
    fn sentinel_does_not_fire_on_non_snapshot_node() {
        // Engine built via `new`, not `from_snapshot` — no snapshot-origin.
        let clauses: Vec<DlClause> = vec![];
        let mut eng = HyperEngine::new(&clauses, cls(0));
        eng.add_label_via_backprop(HNode(0), cls(1), DepSet::EMPTY);
        assert!(
            !eng.snapshot_backprop_aborted(),
            "back-prop into a non-snapshot node must NOT fire the sentinel"
        );
    }

    // ============================================================
    // HF3: role-chain edge derivation
    // ============================================================

    fn nrole(i: u32) -> Role {
        Role::Named(RoleId::new(i))
    }

    /// Common chain scenario as DL-clauses. Root carries `A=cls(0)`.
    /// `A → ∃R1.B`, `B → ∃R2.C` build a path root —R1→ n1 —R2→ n2 with
    /// `n1:B`, `n2:C`. `{R3(X,z), C(z)} → ⊥` is the downstream clash that
    /// only fires once `R3(root, n2)` is derived. `with_chain` toggles the
    /// chain clause `R1∘R2 ⊑ R3`.
    fn chain_scenario(with_chain: bool, chain: DlClause) -> Vec<DlClause> {
        let (a, b, c) = (cls(0), cls(1), cls(2));
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        let mut clauses = vec![
            // A(X) → ∃R1.B
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            // B(X) → ∃R2.C
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Exists(r2, c, X)],
            },
            // R3(X,z) ∧ C(z) → ⊥
            DlClause {
                body: vec![Atom::Role(r3, X, 1), Atom::Class(c, 1)],
                head: vec![],
            },
        ];
        if with_chain {
            clauses.push(chain);
        }
        clauses
    }

    #[test]
    fn hf3_two_leg_chain_derives_edge_and_clashes() {
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        // R1∘R2 ⊑ R3
        let chain = DlClause {
            body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
            head: vec![Atom::Role(r3, X, 2)],
        };
        // Without the chain clause: no R3 edge ⇒ no clash ⇒ Sat.
        let no_chain = chain_scenario(false, chain.clone());
        let mut e0 = HyperEngine::new(&no_chain, cls(0));
        assert_eq!(
            e0.run(4096),
            HyperResult::Sat,
            "baseline (no chain) must be Sat"
        );
        // With the chain clause: R3(root,n2) derived ⇒ clash ⇒ Unsat.
        let with_chain = chain_scenario(true, chain);
        let mut e1 = HyperEngine::new(&with_chain, cls(0));
        assert_eq!(
            e1.run(4096),
            HyperResult::Unsat,
            "chain-derived R3 edge must enable the clash"
        );
    }

    #[test]
    fn hf3_transitivity_derives_edge_and_clashes() {
        // Path root —R—> n1 —R—> n2, transitivity R∘R⊑R derives R(root,n2),
        // {R(X,z), C(z)} → ⊥ clashes.
        let (a, b, c) = (cls(0), cls(1), cls(2));
        let r = nrole(10);
        let trans = DlClause {
            body: vec![Atom::Role(r, X, 1), Atom::Role(r, 1, 2)],
            head: vec![Atom::Role(r, X, 2)],
        };
        let base = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Exists(r, c, X)],
            },
            // Clash gated on A (root only): {A(X), R(X,z), C(z)} → ⊥.
            // Without transitivity root reaches only n1:B via R, so no
            // clash; the n1—R→n2 edge is at n1 (not A) so it can't fire.
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r, X, 1), Atom::Class(c, 1)],
                head: vec![],
            },
        ];
        // Without transitivity: root has only R(root,n1), n1:B (not C) ⇒ Sat.
        let mut e0 = HyperEngine::new(&base, cls(0));
        assert_eq!(e0.run(4096), HyperResult::Sat, "baseline must be Sat");
        let mut with = base.clone();
        with.push(trans);
        let mut e1 = HyperEngine::new(&with, cls(0));
        assert_eq!(
            e1.run(4096),
            HyperResult::Unsat,
            "transitivity must derive R(root,n2) and clash"
        );
    }

    #[test]
    fn hf3_second_leg_back_trigger_index_populated() {
        // T3 structural pin: a 2-leg chain body `R1(X,y) ∧ R2(y,z)` must
        // register R2 (the non-first leg) in `role_back_trigger`, so that
        // when an R2 edge is added mid-fixpoint the clause fires at the
        // R2-source's predecessors (the X-root). R1 (first leg, u=X) must
        // NOT be in `role_back_trigger`.
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        let clauses = vec![DlClause {
            body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
            head: vec![Atom::Role(r3, X, 2)],
        }];
        let ix = build_clause_indexes(&clauses, None);
        let k1 = role_id_index(r1);
        let k2 = role_id_index(r2);
        assert!(
            ix.role_back_trigger
                .get(k2)
                .is_some_and(|v| v.iter().any(|r| r.ci == 0)),
            "R2 (non-first leg) must be in role_back_trigger"
        );
        assert!(
            ix.role_back_trigger
                .get(k1)
                .is_none_or(|v| v.iter().all(|r| r.ci != 0)),
            "R1 (first leg, u=X) must NOT be in role_back_trigger"
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn hf3_second_leg_added_last_still_clashes() {
        // T3 end-to-end: force the second leg's edge to be added LAST.
        // root:A; A→∃R1.B (root—R1→n1). A separate trigger D→∃R2.C is
        // fired on n1 only after n1 gets B AND a D label that arrives
        // late. We simulate "late" by making the R2 edge depend on a
        // 2-hop label chain so it is added after the R1 edge + chain
        // clause have already been considered. The back-trigger must
        // re-fire the chain at n1's predecessor (root) when R2 appears.
        let (a, b, c, d) = (cls(0), cls(1), cls(2), cls(3));
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            // B → D (label chain to delay R2)
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Class(d, X)],
            },
            // D → ∃R2.C  (adds the second-leg edge, after B→D)
            DlClause {
                body: vec![Atom::Class(d, X)],
                head: vec![Atom::Exists(r2, c, X)],
            },
            // R1∘R2 ⊑ R3
            DlClause {
                body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
                head: vec![Atom::Role(r3, X, 2)],
            },
            // {A(X), R3(X,z), C(z)} → ⊥
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r3, X, 1), Atom::Class(c, 1)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0));
        assert_eq!(
            e.run(4096),
            HyperResult::Unsat,
            "late second-leg edge must still trigger the chain via back-trigger"
        );
    }

    /// T4 — SOUNDNESS centerpiece for the chain-derived-edge backjump
    /// deps. A chain-derived edge feeds a clash that is INDEPENDENT of a
    /// disjunction decision. The edge-dep fold (into both endpoints'
    /// `birth_deps`) must let backjumping behave correctly:
    ///   - the verdict must be `Unsat` (the chain clash holds in every
    ///     branch), AND
    ///   - it must NOT depend on whether the irrelevant disjunction is
    ///     present — i.e. adding a decision the clash doesn't touch must
    ///     not flip the verdict (a wrong dep would either backjump PAST
    ///     the real clash → false `Sat`, or fail to → still `Unsat` but
    ///     for the wrong reason). We assert the verdict is `Unsat` both
    ///     with and without the disjunction.
    ///
    /// This is the analog of `precise_card_deps_preserves_unsat_verdict`
    /// for role-chain edge derivation (the `nn_merge_edge_copy_residual_c`
    /// failure class the brief warns about).
    #[test]
    fn hf3_chain_edge_clash_backjump_preserves_verdict() {
        let (a, b, c, d1, d2) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        // Decision-INDEPENDENT chain clash: A→∃R1.B, B→∃R2.C,
        // R1∘R2⊑R3, {A(X),R3(X,z),C(z)}→⊥.
        let core = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Exists(r2, c, X)],
            },
            DlClause {
                body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
                head: vec![Atom::Role(r3, X, 2)],
            },
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r3, X, 1), Atom::Class(c, 1)],
                head: vec![],
            },
        ];
        // Without the disjunction.
        let mut e_no = HyperEngine::new(&core, a);
        assert_eq!(
            e_no.decide(64),
            HyperResult::Unsat,
            "chain clash alone must be Unsat"
        );
        // With an irrelevant disjunction decision A → D1 ∨ D2.
        let mut with = core.clone();
        with.push(DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
        });
        let mut e_yes = HyperEngine::new(&with, a);
        assert_eq!(
            e_yes.decide(64),
            HyperResult::Unsat,
            "adding a decision the chain clash is independent of must not flip the verdict"
        );
    }

    /// T4b — the FP-direction guard: a chain clash that fires only under
    /// ONE disjunct. The OTHER disjunct is satisfiable, so the ontology is
    /// SAT. If the chain-derived edge under-reported its deps (omitting
    /// the branch decision that built its R1 leg), backjumping could
    /// wrongly discard the satisfiable sibling and report a false `Unsat`.
    /// Asserts `Sat` — the edge-dep fold must keep the decision in scope.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn hf3_chain_edge_under_one_disjunct_stays_sat() {
        let (a, p, q, b, c) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let (r1, r2, r3) = (nrole(10), nrole(11), nrole(12));
        let clauses = vec![
            // A → P ∨ Q   (the decision)
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(p, X), Atom::Class(q, X)],
            },
            // Only the P branch builds the chain that clashes:
            // P → ∃R1.B, B → ∃R2.C, R1∘R2⊑R3, {R3(X,z),C(z)}→⊥.
            DlClause {
                body: vec![Atom::Class(p, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Exists(r2, c, X)],
            },
            DlClause {
                body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
                head: vec![Atom::Role(r3, X, 2)],
            },
            DlClause {
                body: vec![Atom::Class(p, X), Atom::Role(r3, X, 1), Atom::Class(c, 1)],
                head: vec![],
            },
        ];
        // Q branch is clash-free ⇒ overall Sat. A false Unsat here would
        // mean the chain-derived edge's deps wrongly excluded the P
        // decision, letting backjumping prune the Q sibling.
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(
            e.decide(64),
            HyperResult::Sat,
            "Q branch is satisfiable — chain clash under P must not force a false Unsat"
        );
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn hf3_three_leg_via_two_two_leg_clauses() {
        // Mimics decomposition output: R1∘R2⊑AUX, AUX∘R3⊑S, then the
        // path root—R1→n1—R2→n2—R3→n3 with n3:D, and {S(X,z),D(z)}→⊥.
        let (a, b, c, d) = (cls(0), cls(1), cls(2), cls(3));
        let (r1, r2, r3, aux, s) = (nrole(10), nrole(11), nrole(12), nrole(13), nrole(14));
        let base = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head: vec![Atom::Exists(r2, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(c, X)],
                head: vec![Atom::Exists(r3, d, X)],
            },
            DlClause {
                body: vec![Atom::Role(s, X, 1), Atom::Class(d, 1)],
                head: vec![],
            },
        ];
        let two_leg = vec![
            // R1∘R2 ⊑ AUX
            DlClause {
                body: vec![Atom::Role(r1, X, 1), Atom::Role(r2, 1, 2)],
                head: vec![Atom::Role(aux, X, 2)],
            },
            // AUX∘R3 ⊑ S
            DlClause {
                body: vec![Atom::Role(aux, X, 1), Atom::Role(r3, 1, 2)],
                head: vec![Atom::Role(s, X, 2)],
            },
        ];
        let mut e0 = HyperEngine::new(&base, cls(0));
        assert_eq!(e0.run(4096), HyperResult::Sat, "baseline must be Sat");
        let mut with = base.clone();
        with.extend(two_leg);
        let mut e1 = HyperEngine::new(&with, cls(0));
        assert_eq!(
            e1.run(4096),
            HyperResult::Unsat,
            "3-leg (2×2-leg) chain must derive S(root,n3) and clash"
        );
    }

    #[test]
    fn hf3_inverse_leg_chain_derives_edge() {
        // Chain with an INVERSE first leg in the body: R1⁻ ∘ R2 ⊑ R3.
        // Body: R1⁻(X,y) ∧ R2(y,z) → R3(X,z). The R1⁻(X,y) leg is
        // satisfied by an R1-edge INTO X from y (a predecessor walk).
        //
        // Graph: build n0 —R1→ root (so root has an R1-predecessor n0),
        // and root —R2→ n2 with n2:C. Then R1⁻(root,y) binds y=n0... no,
        // we need the path X=root, R1⁻(root,y) ⇒ y is an R1-predecessor
        // of root, then R2(y,z). So put R2 on the PREDECESSOR.
        //
        // Concretely: root has class A. A → ∃R2.dummy gives root an R2
        // edge — not what we want. Instead seed the structure directly:
        //   n_pred —R1→ root, n_pred —R2→ n_c (n_c:C).
        //   Chain R1⁻∘R2⊑R3 at X=root: R1⁻(root,n_pred) [via the R1 edge
        //   into root], R2(n_pred,n_c) ⇒ derive R3(root,n_c).
        //   Clash {A(X),R3(X,z),C(z)}→⊥ at root.
        // We build the graph via ∃ heads rooted appropriately:
        //   A(X) → ∃R1.M  gives root —R1→ m1.  Then m1's R1⁻ leg sees
        // root as its... this is getting tangled. Simplest: assert the
        // INVERSE-LEG match works by constructing the predecessor edge
        // through a forward ∃ on a helper and an explicit role body.
        //
        // Use: root:A. A→∃R1.B (root—R1→n1, n1:B). B→∃R2.C (n1—R2→n2,
        // n2:C). Chain on the INVERSE of R1 as a leg rooted at n1:
        //   R1⁻(X,y) ∧ ... at X=n1: R1⁻(n1,y) binds y=root (n1's R1-pred).
        // To make a useful clash, chain R1⁻∘(R1) ⊑ R3 deriving R3(n1,n1)?
        // Cleaner: chain  R1⁻ ∘ R2  is not co-rooted. Keep it simple and
        // faithful: R2 ∘ R1⁻ ⊑ R3 rooted at n1:
        //   R2(n1,n2) ∧ R1⁻(n2,?) — n2 has no R1 pred. Not it either.
        //
        // Faithful minimal inverse-leg chain (matches family idiom
        // hasFather⁻ = isFatherOf): X has R1-successor y (forward leg),
        // y has R2-successor z (forward leg) — but we want one leg to be
        // matched by an INVERSE edge. Build root—R1→n1, then a chain
        // R1 ∘ R1⁻ ⊑ R3: at X=root, R1(root,n1) ∧ R1⁻(n1,z) ⇒ z is an
        // R1-predecessor of n1, i.e. z=root ⇒ derive R3(root,root). A
        // self-loop R3 then clashes via {A(X),R3(X,X)}-style... but our
        // clash body needs two vars. Use {A(X),R3(X,z),A(z)}→⊥ with
        // z=root (root:A) ⇒ clash. Baseline (no chain) Sat.
        let a = cls(0);
        let b = cls(1);
        let (r1, r3) = (nrole(10), nrole(12));
        let r1_inv = Role::Inverse(RoleId::new(10));
        let chain = DlClause {
            // R1(X,y) ∧ R1⁻(y,z) → R3(X,z)   [inverse leg in the body]
            body: vec![Atom::Role(r1, X, 1), Atom::Role(r1_inv, 1, 2)],
            head: vec![Atom::Role(r3, X, 2)],
        };
        let mut clauses = vec![
            // A(X) → ∃R1.B
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            // {A(X), R3(X,z), A(z)} → ⊥  (z must be an A-node reached by R3)
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r3, X, 1), Atom::Class(a, 1)],
                head: vec![],
            },
        ];
        let mut e0 = HyperEngine::new(&clauses, cls(0));
        assert_eq!(
            e0.run(4096),
            HyperResult::Sat,
            "baseline (no inverse-leg chain) must be Sat"
        );
        clauses.push(chain);
        let mut e1 = HyperEngine::new(&clauses, cls(0));
        assert_eq!(
            e1.run(4096),
            HyperResult::Unsat,
            "inverse-leg chain R1∘R1⁻⊑R3 must derive R3(root,root) and clash"
        );
    }

    /// **Dep-fold isolating discriminator** (independent-review regression
    /// guard). Unlike T4b (`hf3_chain_edge_under_one_disjunct_stays_sat`),
    /// where the clash binds an ∃-successor that independently carries the
    /// deciding disjunct in its `birth_deps`, here the chain-derived edge is
    /// an inverse self-loop `R3(root,root)` and the clash binds the ROOT —
    /// whose natural `birth_deps` is EMPTY. So the ONLY way the deciding `P`
    /// disjunct reaches the clash's dep-set is the `derive_role_edge`
    /// birth_deps fold. With the fold ON the clash carries `P`, backjumping
    /// keeps the clash-free `Q` sibling, and the graph is `Sat`. With the
    /// fold OFF the clash deps are EMPTY, backjumping wrongly prunes `Q`, and
    /// the graph false-`Unsat`s (the residual-C / corpus-invisible class).
    /// This test goes RED iff the fold is dropped — verified by mutation.
    #[test]
    #[allow(clippy::many_single_char_names, clippy::doc_markdown)]
    fn hf3_chain_edge_dep_fold_isolating_discriminator() {
        let (a, p, q, b) = (cls(0), cls(1), cls(2), cls(3));
        let (r1, r3) = (nrole(10), nrole(12));
        let r1_inv = Role::Inverse(RoleId::new(10));
        let clauses = vec![
            // A → P ∨ Q  (the decision; A is the pre-branch root label).
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(p, X), Atom::Class(q, X)],
            },
            // Only the P branch builds the R1-successor that feeds the chain.
            DlClause {
                body: vec![Atom::Class(p, X)],
                head: vec![Atom::Exists(r1, b, X)],
            },
            // R1(X,y) ∧ R1⁻(y,z) → R3(X,z): self-loop R3(root,root) under P.
            DlClause {
                body: vec![Atom::Role(r1, X, 1), Atom::Role(r1_inv, 1, 2)],
                head: vec![Atom::Role(r3, X, 2)],
            },
            // {A(X), R3(X,z), A(z)} → ⊥ : binds z=root; deps must carry P.
            DlClause {
                body: vec![Atom::Class(a, X), Atom::Role(r3, X, 1), Atom::Class(a, 1)],
                head: vec![],
            },
        ];
        let mut e = HyperEngine::new(&clauses, a);
        assert_eq!(
            e.decide(64),
            HyperResult::Sat,
            "Q is clash-free; the chain-edge clash under P must carry the P \
             decision via the derive_role_edge birth_deps fold so backjumping \
             cannot prune Q. A false Unsat here = the dep-fold regressed."
        );
    }

    #[test]
    fn mrv_ordering_picks_fewest_live_disjunct_clause() {
        // Root node labelled A. Two open disjunctive clauses:
        //   clause0: A -> d1 ⊔ d2 ⊔ d3   (3 live disjuncts)
        //   clause1: A -> e1 ⊔ e2        (2 live disjuncts)
        // MRV-OFF: find_open_disjunction returns clause0 (first). MRV-ON: returns clause1 (2<3).
        let (a, d1, d2, d3, e1, e2) = (cls(0), cls(1), cls(2), cls(3), cls(4), cls(5));
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X), Atom::Class(d3, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(e1, X), Atom::Class(e2, X)],
            },
        ];
        // OFF: first-open = clause index 0
        let mut off = HyperEngine::new(&clauses, a);
        off.horn_fixpoint(FIXPOINT_ITERS);
        assert_eq!(
            off.find_open_disjunction_for_test().map(|(ci, _, _)| ci),
            Some(0)
        );
        // ON: MRV = clause index 1 (fewer live disjuncts)
        let mut on = HyperEngine::new(&clauses, a).with_mrv_ordering();
        on.horn_fixpoint(FIXPOINT_ITERS);
        assert_eq!(
            on.find_open_disjunction_for_test().map(|(ci, _, _)| ci),
            Some(1)
        );
    }

    /// #355: the open disjunction MRV picks, with the refuted rank forced on or off.
    fn mrv_pick(clauses: &[DlClause], root: ClassId, refuted: bool) -> Option<usize> {
        let mut e = HyperEngine::new(clauses, root).with_mrv_ordering();
        e.mrv_refuted = refuted;
        e.horn_fixpoint(FIXPOINT_ITERS);
        e.find_open_disjunction_for_test().map(|(ci, _, _)| ci)
    }

    /// `A ∧ x → ⊥` for each `x`: binary ⊥-clauses `pair_disjoint` reads.
    fn disjoint_with(a: ClassId, xs: &[ClassId]) -> Vec<DlClause> {
        xs.iter()
            .map(|&x| DlClause {
                body: vec![Atom::Class(a, X), Atom::Class(x, X)],
                head: vec![],
            })
            .collect()
    }

    /// #355: two 2-way disjunctions tie on live count; the second has both disjuncts
    /// disjoint with the root's `A`. The old rank keeps first-found (clause 0); the
    /// refuted rank takes the all-refuted one (clause 1).
    #[test]
    fn mrv_refuted_prefers_a_disjunction_whose_classes_all_clash() {
        let (a, d1, d2, e1, e2) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(e1, X), Atom::Class(e2, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[e1, e2]));
        assert_eq!(mrv_pick(&clauses, a, false), Some(0));
        assert_eq!(mrv_pick(&clauses, a, true), Some(1));
    }

    /// #355: `≥2 r` is refuted by the node's `≤1 r`, `≤0 r.B` by an existing
    /// `r`-successor in `B`. These are the two cardinality disjuncts of the
    /// `ore_ont_10019` probe. The other disjunct `e1` stays viable, so clause 2 wins
    /// only through the cardinality arm; without it, it ties the generator at `(2, 2)`.
    #[test]
    fn mrv_refuted_reads_cardinality_disjuncts() {
        let (a, b, d1, d2, e1) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let r = Role::Named(RoleId::new(0));
        let generator = DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
        };
        // `≥2 r` against `≤1 r`.
        let at_least = vec![
            generator.clone(),
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(r, None, 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(r, None, 2, X), Atom::Class(e1, X)],
            },
        ];
        assert_eq!(mrv_pick(&at_least, a, false), Some(0));
        assert_eq!(mrv_pick(&at_least, a, true), Some(2));
        // `≤0 r.B` against an existing `r`-successor in `B`.
        let at_most_zero = vec![
            generator,
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(r, Some(b), 0, X), Atom::Class(e1, X)],
            },
        ];
        assert_eq!(mrv_pick(&at_most_zero, a, false), Some(0));
        assert_eq!(mrv_pick(&at_most_zero, a, true), Some(2));
    }

    /// #371: the open disjunction MRV picks with the refuted rank on and the
    /// generating-only demotion forced on or off.
    fn mrv_pick_local(clauses: &[DlClause], root: ClassId, gen_local: bool) -> Option<usize> {
        let mut e = HyperEngine::new(clauses, root).with_mrv_ordering();
        e.mrv_refuted = true;
        e.mrv_gen_local = gen_local;
        e.horn_fixpoint(FIXPOINT_ITERS);
        e.find_open_disjunction_for_test().map(|(ci, _, _)| ci)
    }

    /// #371: the refutation scan stops early on a candidate that cannot win. Clause 1
    /// has MORE live disjuncts than clause 0 but fewer viable ones, so it must still be
    /// scored in full and win. A bail that compared live counts alone, or counted a
    /// refuted disjunct as viable, would keep clause 0.
    #[test]
    fn mrv_early_bail_still_finds_a_wider_but_more_refuted_disjunction() {
        let (a, d1, d2, e1, e2, e3) = (cls(0), cls(1), cls(2), cls(3), cls(4), cls(5));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(e1, X), Atom::Class(e2, X), Atom::Class(e3, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[e1, e2]));
        assert_eq!(mrv_pick(&clauses, a, true), Some(1));
        // A third candidate that ties clause 1, with its viable disjunct first: after
        // that disjunct the bound `(1, 3)` already equals the best, so the scan stops
        // there, and the tie keeps clause 1 (first found wins).
        let (f1, f2, f3) = (cls(6), cls(7), cls(8));
        clauses.push(DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Class(f3, X), Atom::Class(f1, X), Atom::Class(f2, X)],
        });
        clauses.extend(disjoint_with(a, &[f1, f2]));
        let mut e = HyperEngine::new(&clauses, a).with_mrv_ordering();
        e.mrv_refuted = true;
        e.horn_fixpoint(FIXPOINT_ITERS);
        let pick = e.find_open_disjunction_for_test().map(|(ci, _, _)| ci);
        assert_eq!(pick, Some(1));
        assert!(e.stats.mrv_bail_skips >= 1, "the early stop never ran");
    }

    /// #371: the class refutation also reads the per-pair delta's disjoint pairs
    /// (classify's `Q ⊓ Sup → ⊥` lives there, not in the shared base).
    #[test]
    fn mrv_refuted_reads_delta_disjoint_pairs() {
        let (a, d1, d2, e1, e2) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let base = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(e1, X), Atom::Class(e2, X)],
            },
        ];
        // `A ⊓ E1 → ⊥`, `A ⊓ E2 → ⊥` only in the extras: clause 1 is fully refuted.
        let extras = disjoint_with(a, &[e1, e2]);
        let delta = build_clause_index_delta(base.len(), &extras, None);
        let mut e = HyperEngine::new_with_prebuilt_extras(
            &base,
            &extras,
            a,
            std::sync::Arc::new(build_clause_indexes(&base, None)),
            std::sync::Arc::new(build_disjoint_pairs(&base)),
            delta,
        )
        .with_mrv_ordering();
        e.mrv_refuted = true;
        e.horn_fixpoint(FIXPOINT_ITERS);
        assert_eq!(
            e.find_open_disjunction_for_test().map(|(ci, _, _)| ci),
            Some(1)
        );
    }

    /// #371 fixture: root `A` has a `(2, 2)` class disjunction (clause 1) and an
    /// `r`-successor `B` (clause 0), where clause 2 is `B → <head>` with `e1` disjoint
    /// from `B`, so `e1` is refuted there.
    fn gen_local_fixture(head: Vec<Atom>, extra_refuted: &[ClassId]) -> Vec<DlClause> {
        let (a, b, d1, d2, e1) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let r = Role::Named(RoleId::new(0));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(r, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(b, X)],
                head,
            },
        ];
        let mut refuted = vec![e1];
        refuted.extend_from_slice(extra_refuted);
        clauses.extend(disjoint_with(b, &refuted));
        clauses
    }

    /// #371: `e1 ∨ ∃s.F` at the successor keeps only a generating disjunct. With the
    /// demotion it no longer jumps the root's open `(2, 2)` disjunction.
    #[test]
    fn mrv_gen_local_demotes_a_generating_only_disjunction_at_a_later_node() {
        let (e1, f) = (cls(4), cls(5));
        let s = Role::Named(RoleId::new(1));
        let clauses = gen_local_fixture(vec![Atom::Class(e1, X), Atom::Exists(s, f, X)], &[]);
        assert_eq!(mrv_pick_local(&clauses, cls(0), false), Some(2));
        assert_eq!(mrv_pick_local(&clauses, cls(0), true), Some(1));
    }

    /// #371 controls: the #355 shapes keep their promotion at a later node. A surviving
    /// class disjunct (the `ore_ont_10019` shape) and a fully refuted disjunction both
    /// still win over the root's `(2, 2)`.
    #[test]
    fn mrv_gen_local_keeps_class_survivors_and_fully_refuted_disjunctions() {
        let (e1, e2, g) = (cls(4), cls(5), cls(6));
        let class_survivor = gen_local_fixture(vec![Atom::Class(e1, X), Atom::Class(g, X)], &[]);
        assert_eq!(mrv_pick_local(&class_survivor, cls(0), true), Some(2));
        let all_refuted = gen_local_fixture(vec![Atom::Class(e1, X), Atom::Class(e2, X)], &[e2]);
        assert_eq!(mrv_pick_local(&all_refuted, cls(0), true), Some(2));
    }

    /// #371: the demotion applies only against an open disjunction at an EARLIER node.
    /// At the same node a generating-only disjunction keeps its viable-first rank.
    #[test]
    fn mrv_gen_local_keeps_the_rank_against_the_same_node() {
        let (a, d1, d2, e1, f) = (cls(0), cls(1), cls(2), cls(3), cls(4));
        let s = Role::Named(RoleId::new(0));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(d1, X), Atom::Class(d2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(e1, X), Atom::Exists(s, f, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[e1]));
        assert_eq!(mrv_pick_local(&clauses, a, true), Some(1));
    }

    /// #371: the rule compares against the BEST candidate's node, not the first node
    /// with an open disjunction. Root has `(2, 2)`; the successor has a class survivor
    /// `(1, 3)` that beats it, then a generating-only `(1, 2)`. The best has moved to
    /// the successor, so the generating-only one competes on the viable-first rank
    /// there and wins. This depends on the survivor being scanned first (lower clause
    /// id): with the two clauses swapped, the generating-only one is demoted against
    /// the root's best and the survivor is picked.
    #[test]
    fn mrv_gen_local_compares_against_the_best_candidates_node() {
        let (e1, g, h, f) = (cls(4), cls(5), cls(6), cls(7));
        let s = Role::Named(RoleId::new(1));
        let mut clauses = gen_local_fixture(
            vec![Atom::Class(e1, X), Atom::Class(g, X), Atom::Class(h, X)],
            &[cls(6)],
        );
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(1), X)],
            head: vec![Atom::Class(e1, X), Atom::Exists(s, f, X)],
        });
        assert_eq!(
            mrv_pick_local(&clauses, cls(0), true),
            Some(clauses.len() - 1)
        );
    }

    /// #371: the partner lists agree with the pair set, both directions.
    #[test]
    fn disjoint_pairs_partners_match_the_pairs() {
        let mut p = DisjointPairs::default();
        assert!(p.insert((1, 4)));
        assert!(p.insert((2, 4)));
        assert!(!p.insert((1, 4)));
        assert_eq!(p.len(), 2);
        assert!(p.contains(&(1, 4)) && !p.contains(&(1, 2)));
        let sorted = |p: &DisjointPairs, c: u32| {
            let mut v = p.partners(c).to_vec();
            v.sort_unstable();
            v
        };
        assert_eq!(sorted(&p, 4), [1, 2]);
        assert_eq!(sorted(&p, 1), [4]);
        assert!(p.partners(3).is_empty() && p.partners(99).is_empty());
        // A pair added after the lists were read is seen on the next read.
        assert!(p.insert((3, 4)));
        assert_eq!(sorted(&p, 4), [1, 2, 3]);
        assert_eq!(sorted(&p, 3), [4]);
    }

    /// Scaffold test: `mrv_ordering` defaults to `false`; `with_mrv_ordering` flips it.
    #[test]
    fn mrv_ordering_builder_and_default() {
        let a = cls(0);
        let clauses = vec![DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![],
        }];
        assert!(!HyperEngine::new(&clauses, a).mrv_ordering_for_test());
        assert!(
            HyperEngine::new(&clauses, a)
                .with_mrv_ordering()
                .mrv_ordering_for_test()
        );
    }

    /// #239 review, shared body: a Horn clause `A(X) → ≤2 r.⊤(X)`, a root
    /// with three pairwise-`≠` `r`-successors, and `A(root)` placed WITHOUT a
    /// worklist event (the simulated #137 missing trigger). The only
    /// consequence of the missed fact is a `≤2` constraint, which lands in
    /// `node.at_most` and changes no label/edge/node/merge — invisible to
    /// `graph_fingerprint`. The correct verdict is `Unsat` (3 must-distinct
    /// successors under `≤2`).
    fn leaf_net_at_most_only_recovery(at_leaf: bool) -> HyperResult {
        let r = Role::Named(RoleId::new(0));
        let a = cls(1);
        let clauses = vec![DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::AtMost(r, None, 2, X)],
        }];
        let mut eng = HyperEngine::new(&clauses, cls(0)).with_incremental_fixpoint();
        eng.reseed_verify = true;
        eng.reseed_at_leaf = at_leaf;
        let root = HNode(0);
        let mut succs = Vec::new();
        for _ in 0..3 {
            let s = eng.new_node();
            eng.nodes[root.index()].edges.push((r, s));
            eng.nodes[s.index()].preds.push((r, root));
            succs.push(s);
        }
        for i in 0..3 {
            for j in (i + 1)..3 {
                eng.add_neq(succs[i], succs[j]);
            }
        }
        // The missed fact: lands on the graph, no event.
        eng.nodes[root.index()].add(a, DepSet::EMPTY);
        eng.worklist.clear();
        // Mid-search schedule state exactly as `decide_with_deadline` leaves it.
        eng.reseed_interval = RESEED_INITIAL_INTERVAL;
        eng.reseed_skip_left = RESEED_INITIAL_INTERVAL;
        eng.init_depth = 8;
        eng.solve(8)
    }

    #[test]
    fn leaf_net_per_frame_net_refutes_at_most_only_recovery() {
        assert_eq!(leaf_net_at_most_only_recovery(false), HyperResult::Unsat);
    }

    #[test]
    fn leaf_net_leaf_net_refutes_at_most_only_recovery() {
        assert_eq!(leaf_net_at_most_only_recovery(true), HyperResult::Unsat);
    }

    /// The clause scan behind `compute_visible_nominals` is shared through the
    /// base index (#383), so it must cover only the clauses that index was built
    /// over: one engine's extras must not leak into another's, and a base slice
    /// that carries the pre-applied probe clause must still be scanned in full.
    #[test]
    fn shared_nominal_scan_covers_each_engines_own_clauses() {
        let head = |b: u32, n: u32| DlClause {
            body: vec![Atom::Class(cls(b), X)],
            head: vec![Atom::Class(cls(n), X)],
        };
        // Nominals are classes 10, 11, 12.
        let base = vec![head(1, 10), head(2, 3)];
        let mut ix = build_clause_indexes(&base, None);
        // As `HyperCache::build` does: the probe clause is indexed past the base.
        index_extra_clause(&mut ix, base.len(), &head(4, 4), None);
        let ix = std::sync::Arc::new(ix);
        let disj = std::sync::Arc::new(build_disjoint_pairs(&base));
        let with_extras = |extras: &[DlClause]| {
            let delta = build_clause_index_delta(base.len(), extras, None);
            HyperEngine::new_with_prebuilt_extras(
                &base,
                extras,
                cls(0),
                std::sync::Arc::clone(&ix),
                std::sync::Arc::clone(&disj),
                delta,
            )
            .compute_visible_nominals(10, 3)
        };
        assert_eq!(with_extras(&[head(5, 11)]), vec![true, true, false]);
        assert_eq!(with_extras(&[head(5, 12)]), vec![true, false, true]);
        assert_eq!(with_extras(&[]), vec![true, false, false]);
        // A base slice one longer than the indexed clauses (the probe clause).
        let mut long = base.clone();
        long.push(head(4, 12));
        let e = HyperEngine::new_with_prebuilt(&long, cls(0), std::sync::Arc::clone(&ix), disj);
        assert_eq!(e.compute_visible_nominals(10, 3), vec![true, false, true]);
        // A different nominal range on the same index is scanned afresh.
        assert_eq!(e.compute_visible_nominals(11, 2), vec![false, true]);
    }

    // ---- #509: a chosen disjunct's inline `≤1` clash is honoured ----
    //
    // `A ⊑ ≥2 r` gives the root two `≠` successors. A `≤1 r` disjunct (the NNF of
    // `¬(≥2 role)`) then runs its merge inline in `apply_head_atom`, the merge is
    // refused by the `≠`, and the trigger returns `Clash` while queueing nothing.
    // Before #509 both call sites in `solve_inner` dropped that `Clash`.
    //
    // The engines are configured as the default wedge runs (incremental drain,
    // `inverse_func_merge`) but with the #137 re-seed net OFF, so the tests see
    // the drain alone: the net would re-find the clash late and hide a revert.
    // The non-incremental path re-seeds every pass and never had the bug.

    /// `A ⊑ ≥2 r(.q)` plus the disjunction `A → [≤1 r(.q), y]`.
    fn le1_disjunct_clauses(
        role_ge: Role,
        role_le: Role,
        q: Option<ClassId>,
        a: ClassId,
        y: ClassId,
    ) -> Vec<DlClause> {
        vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtLeast(role_ge, q, 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role_le, q, 1, X), Atom::Class(y, X)],
            },
        ]
    }

    /// The incremental wedge, with the #137 net on or off (see the block comment).
    fn le1_engine(clauses: &[DlClause], root: ClassId, net: bool) -> HyperEngine<'_> {
        let mut eng = HyperEngine::new(clauses, root)
            .with_incremental_fixpoint()
            .with_reseed_verify(net);
        eng.inverse_func_merge = true;
        eng
    }

    /// #509, branch site: both disjuncts are dead (`y` is disjoint with `A`, and
    /// `≤1 r` clashes with the two `≠` successors), so `A` is unsatisfiable.
    /// Reverted, the `≤1` branch ends in a wrong `Sat` (release) or trips the
    /// `find_open_at_most` assertion (debug).
    #[test]
    fn le1_disjunct_with_two_distinct_successors_is_refuted() {
        let role = Role::Named(RoleId::new(0));
        let (a, y) = (cls(0), cls(1));
        let mut clauses = le1_disjunct_clauses(role, role, None, a, y);
        clauses.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&clauses, a, false);
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        assert_eq!(eng.stats().head_clash_refutations, 1);
    }

    /// #509, the same with a qualified `≤1 r.C` against `≥2 r.C` (case-00801's
    /// shape: the qualifier must be on both successors for them to count).
    #[test]
    fn le1_qualified_disjunct_with_two_distinct_successors_is_refuted() {
        let role = Role::Named(RoleId::new(0));
        let (a, y, c) = (cls(0), cls(1), cls(2));
        let mut clauses = le1_disjunct_clauses(role, role, Some(c), a, y);
        clauses.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&clauses, a, false);
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        assert_eq!(eng.stats().head_clash_refutations, 1);
    }

    /// #509, a sub-role: `≥2 s` with `s ⊑ r` fills `≤1 r`.
    #[test]
    fn le1_disjunct_over_a_sub_role_is_refuted() {
        let (r_id, s_id) = (RoleId::new(0), RoleId::new(1));
        let mut b = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(2);
        b.add_sub_role(s_id, r_id);
        let (a, y) = (cls(0), cls(1));
        let mut clauses = le1_disjunct_clauses(Role::Named(s_id), Role::Named(r_id), None, a, y);
        clauses.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&clauses, a, false).with_sub_roles(b.build());
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        assert_eq!(eng.stats().head_clash_refutations, 1);
    }

    /// #509, three successors: an `∃r.B` successor beside the two `≠` ones. The
    /// merge loop folds one pair before it reaches the refused one, so `restore`
    /// has a partial merge to undo. Unsat as above, and in the sibling variant
    /// the root keeps three distinct successors after the refuted branch.
    #[test]
    fn le1_disjunct_partial_merge_then_clash_is_refuted_and_restored() {
        let role = Role::Named(RoleId::new(0));
        let (a, y, b) = (cls(0), cls(1), cls(2));
        let mut clauses = le1_disjunct_clauses(role, role, None, a, y);
        clauses.push(DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Exists(role, b, X)],
        });
        let mut dead = clauses.clone();
        dead.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&dead, a, false);
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        assert_eq!(eng.stats().head_clash_refutations, 1);

        let mut eng = le1_engine(&clauses, a, false);
        assert_eq!(eng.decide(64), HyperResult::Sat);
        assert_eq!(eng.stats().head_clash_refutations, 1);
        let root = HNode(0);
        assert!(eng.nodes[0].has(y), "the surviving sibling `y` was taken");
        assert_eq!(
            eng.distinct_role_succ(root, role, None).len(),
            3,
            "the refuted branch's partial merge was restored"
        );
    }

    /// #509, branch site: the refuted `≤1` must not end the decision. The
    /// sibling `y` is live here, so the answer is `Sat` with `y` on the root and
    /// no `≤1` kept. Reverted, the `≤1` branch is the one that "succeeds".
    #[test]
    fn le1_disjunct_refuted_then_the_sibling_is_tried() {
        let role = Role::Named(RoleId::new(0));
        let (a, y) = (cls(0), cls(1));
        let clauses = le1_disjunct_clauses(role, role, None, a, y);
        let mut eng = le1_engine(&clauses, a, false);
        assert_eq!(eng.decide(64), HyperResult::Sat);
        let st = eng.stats();
        assert_eq!(st.head_clash_refutations, 1);
        assert_eq!(st.disj_branches, 2, "the ≤1 branch, then y");
        assert!(st.restores >= 1);
        assert!(eng.nodes[0].has(y));
        assert!(
            !eng.nodes[0].at_most.contains(&(role, None, 1)),
            "the refuted branch's ≤1 was restored away"
        );
    }

    /// #509, unit-force site (Fix#2 Layer A, default OFF): `y` is told-disjoint
    /// with the root's `A`, so Layer A drops it and unit-forces the `≤1`, which
    /// clashes on application. No decision is made.
    #[test]
    fn le1_unit_forced_disjunct_clash_is_refuted() {
        let role = Role::Named(RoleId::new(0));
        let (a, y) = (cls(0), cls(1));
        let mut clauses = le1_disjunct_clauses(role, role, None, a, y);
        clauses.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&clauses, a, false).with_semantic_branching();
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        let st = eng.stats();
        assert_eq!(st.semantic_unit_forces, 1);
        assert_eq!(st.head_clash_refutations, 1);
        assert_eq!(st.branches_taken, 0);
    }

    /// #509 with the #137 net ON (the default): the clash is refuted on
    /// application, before the net, which then has nothing to find.
    #[test]
    fn le1_disjunct_clash_is_refuted_before_the_net() {
        let role = Role::Named(RoleId::new(0));
        let (a, y) = (cls(0), cls(1));
        let mut clauses = le1_disjunct_clauses(role, role, None, a, y);
        clauses.extend(disjoint_with(a, &[y]));
        let mut eng = le1_engine(&clauses, a, true);
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        let st = eng.stats();
        assert_eq!(st.head_clash_refutations, 1);
        assert_eq!(st.reseed_clash_only, 0);
        assert_eq!(st.reseed_recovered, 0);
    }

    /// #509 NEGATIVE CONTROL: the `≤1` merge is ALLOWED. Two `∃r` successors
    /// with no `≠` between them, and `y` dead, so the `≤1` branch is the one
    /// taken. It must stay open: `Sat`, the successors merged, the `≤1` kept,
    /// and no head-clash refutation.
    #[test]
    fn le1_disjunct_with_mergeable_successors_stays_open() {
        let role = Role::Named(RoleId::new(0));
        let (a, y, b, c) = (cls(0), cls(1), cls(2), cls(3));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, None, 1, X), Atom::Class(y, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[y]));
        for net in [false, true] {
            let mut eng = le1_engine(&clauses, a, net);
            assert_eq!(eng.decide(64), HyperResult::Sat, "net={net}");
            assert_eq!(eng.stats().head_clash_refutations, 0, "net={net}");
            assert_eq!(
                eng.distinct_role_succ(HNode(0), role, None).len(),
                1,
                "net={net}"
            );
            assert!(eng.nodes[0].at_most.contains(&(role, None, 1)), "net={net}");
        }
    }

    /// #509 control: a merge that is allowed but clashes on LABELS (`b` and `c`
    /// disjoint) goes through the ordinary event path, not the new one. Still
    /// Unsat, with no head-clash refutation.
    #[test]
    fn le1_disjunct_label_clash_takes_the_event_path() {
        let role = Role::Named(RoleId::new(0));
        let (a, y, b, c) = (cls(0), cls(1), cls(2), cls(3));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, b, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Exists(role, c, X)],
            },
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::AtMost(role, None, 1, X), Atom::Class(y, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[y]));
        clauses.extend(disjoint_with(b, &[c]));
        let mut eng = le1_engine(&clauses, a, false);
        assert_eq!(eng.decide(64), HyperResult::Unsat);
        assert_eq!(eng.stats().head_clash_refutations, 0);
    }

    /// #509, deps under an OUTER decision. The root decides `A → [p, q]`. Under
    /// `p` it gets `≥2 r` and the disjunction `[≤1 r, y]` with `y` dead, so the
    /// inner frame is refuted (the `≤1` by its head clash). That refutation
    /// rests on `p`, so the outer loop must not backjump past it: `q` is
    /// satisfiable and the answer is `Sat`. An understated clash dep (one that
    /// omits `p`'s level) would backjump, and the root would read `Unsat`, a
    /// false positive. Today the refusal's `ALL` covers it. If it were narrowed,
    /// the `∪ decision_deps` (the inner clause's body, `p`, carries the outer
    /// level) is what keeps this test green.
    #[test]
    fn le1_disjunct_clash_under_an_outer_decision_does_not_backjump_past_it() {
        let role = Role::Named(RoleId::new(0));
        let (a, y, p, q) = (cls(0), cls(1), cls(2), cls(3));
        let mut clauses = vec![
            DlClause {
                body: vec![Atom::Class(a, X)],
                head: vec![Atom::Class(p, X), Atom::Class(q, X)],
            },
            DlClause {
                body: vec![Atom::Class(p, X)],
                head: vec![Atom::AtLeast(role, None, 2, X)],
            },
            DlClause {
                body: vec![Atom::Class(p, X)],
                head: vec![Atom::AtMost(role, None, 1, X), Atom::Class(y, X)],
            },
        ];
        clauses.extend(disjoint_with(a, &[y]));
        for net in [false, true] {
            let mut eng = le1_engine(&clauses, a, net);
            assert_eq!(eng.decide(64), HyperResult::Sat, "net={net}");
            assert!(
                eng.nodes[0].has(q),
                "net={net}: the outer sibling q was tried"
            );
            assert!(eng.stats().head_clash_refutations >= 1, "net={net}");
        }
    }

    /// #569, deterministic: a `≤n` partition search entered with the deadline
    /// already passed stops within one probe stride, with `Stalled`. Nine
    /// mergeable `r`-successors under `≤8 r` have 21,146 partitions into ≤ 8
    /// blocks; without the probe every one is merged, searched (`Stalled` at
    /// entry) and restored.
    #[test]
    fn partition_search_stops_at_an_expired_deadline() {
        const K: u32 = 9;
        let role = Role::Named(RoleId::new(0));
        let root = cls(0);
        let mut clauses: Vec<DlClause> = (1..=K)
            .map(|i| DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cls(i), X)],
            })
            .collect();
        clauses.push(DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::AtMost(role, None, K - 1, X)],
        });
        let mut eng = HyperEngine::new(&clauses, root);
        assert_eq!(
            eng.horn_fixpoint(10_000),
            HyperResult::Sat,
            "the Horn part saturates"
        );
        let (node, succs, n) = eng.find_open_at_most().expect("the `≤8 r` is violated");
        assert_eq!(succs.len(), K as usize);
        eng.deadline = Some(Instant::now());
        let r = eng.solve_at_most(node, &succs, n as usize, 64);
        assert_eq!(r, HyperResult::Stalled);
        let st = eng.stats();
        assert_eq!(st.partition_deadline_cuts, 1, "the probe must fire, once");
        assert!(
            st.merge_branches <= PARTITION_DEADLINE_STRIDE,
            "the enumeration ran on past the deadline: {} leaves",
            st.merge_branches
        );
    }

    /// #569: once the partition probe has seen the deadline passed it stays
    /// true for the rest of the decide. One enumeration already unwinds on its
    /// own (`Some(Stalled)` short-circuits every frame); the latch is for an
    /// OUTER `≤n` enumeration whose leaf ran the inner one, which would
    /// otherwise run up to a stride more calls before its own probe reads the
    /// clock.
    #[test]
    fn partition_deadline_probe_latches() {
        let root = cls(0);
        let clauses = vec![DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::Class(cls(1), X)],
        }];
        let mut eng = HyperEngine::new(&clauses, root);
        assert!(!eng.partition_deadline_passed(), "no deadline, no cut");
        eng.deadline = Some(Instant::now());
        let fired = (0..PARTITION_DEADLINE_STRIDE)
            .filter(|_| eng.partition_deadline_passed())
            .count();
        assert_eq!(fired, 1, "the clock is read once per stride");
        // Later calls between two clock reads, and even a moved deadline,
        // still see the cut.
        eng.deadline = Some(Instant::now() + std::time::Duration::from_secs(60));
        assert!(eng.partition_deadline_passed(), "the cut must latch");
        assert_eq!(eng.stats().partition_deadline_cuts, 1);
        // A new decide starts unlatched.
        let _ = eng.decide_with_deadline(4, None);
        assert!(!eng.partition_deadline_passed());
    }

    /// #580: the #569 graph with `≤n` in place of `≤100`: `X ⊑ ∃t.X`, `X ⊑ ∃s.{a}`,
    /// `{a} ⊑ ≤n s⁻`. The `t`-chain grows until `a` has `n + 1` witnesses; every
    /// partition leaf merges some of them and regrows the chain, which opens a
    /// nested `≤n` enumeration one depth level down, until the depth bound stalls
    /// the innermost leaf.
    fn nominal_witness_chain_clauses(n: u32) -> Vec<DlClause> {
        let (role_t, role_s) = (Role::Named(RoleId::new(0)), Role::Named(RoleId::new(1)));
        let (class_x, nom) = (cls(0), cls(10));
        vec![
            DlClause {
                body: vec![Atom::Class(class_x, X)],
                head: vec![Atom::Exists(role_t, class_x, X)],
            },
            DlClause {
                body: vec![Atom::Class(class_x, X)],
                head: vec![Atom::Exists(role_s, nom, X)],
            },
            DlClause {
                body: vec![Atom::Class(nom, X)],
                head: vec![Atom::AtMost(role_s.flip(), None, n, X)],
            },
        ]
    }

    /// #570 at the default order (`nominal_gen_first`), deadline-free, on the
    /// fixtures that pin the #620/#580 bounds under the old order: firing the
    /// nominal-target generator first removes the churn and the stall outright. The
    /// reversed r-cycle, even with `GEN_LAST` deferring the nominal generator, ends
    /// `Sat` in a few passes with no stop of either kind, bound on or off; the
    /// witness chain ends `Sat` with no stall stop although `a` collects its
    /// witnesses. On worker threads under a timeout, so a regression to the old
    /// churn fails here instead of hanging.
    #[test]
    fn nominal_first_removes_the_churn_and_the_stall() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut out = Vec::new();
            for bound in [true, false] {
                let _last = GenLast::set(&[1]);
                let clauses = reversed_r_cycle_clauses();
                let mut eng = reversed_r_cycle_engine(&clauses);
                eng.nominal_gen_first = true;
                eng.refire_bound = bound;
                let r = eng.decide(64);
                out.push((r, eng.stats.clone(), eng.nodes.len()));
            }
            let clauses = nominal_witness_chain_clauses(10);
            let mut eng = witness_chain_engine(&clauses, true);
            eng.nominal_gen_first = true;
            let r = eng.decide(64);
            out.push((r, eng.stats.clone(), eng.nodes.len()));
            let _ = tx.send(out);
        });
        let out = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the default order ends on its own");
        for (r, st, _) in &out[..2] {
            assert_eq!(*r, HyperResult::Sat, "{st:?}");
            assert_eq!(
                (st.merge_churn_stops, st.refire_cap_stops),
                (0, 0),
                "{st:?}"
            );
            assert!(st.fixpoint_passes <= 5, "no re-fire loop: {st:?}");
        }
        let (r, st, nodes) = &out[2];
        assert_eq!(*r, HyperResult::Sat, "{st:?}");
        assert_eq!(
            (st.partition_stall_stops, st.partition_deadline_cuts),
            (0, 0),
            "{st:?}"
        );
        assert!(*nodes <= 3 * 11, "the chain stays bounded: {nodes} nodes");
    }

    /// The witness chain with its nominal reaching the successor through a range
    /// clause (`X ⊑ ∃s.W`, `s(x, y) → {a}(y)`), which #570's syntactic check on the
    /// generator does not see: under the default order the ≤3 partition search
    /// still stalls, and the #580 stop ends it. With the stop off it runs on (the
    /// sabotage), so the stop stays pinned under `nominal_gen_first`.
    #[test]
    fn the_stall_stop_bounds_a_range_borne_nominal_under_the_default() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut clauses = nominal_witness_chain_clauses(3);
            let (role_s, class_w, nom) = (Role::Named(RoleId::new(1)), cls(5), cls(10));
            clauses[1] = DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(role_s, class_w, X)],
            };
            clauses.push(DlClause {
                body: vec![Atom::Role(role_s, X, 1)],
                head: vec![Atom::Class(nom, 1)],
            });
            let mut eng = witness_chain_engine(&clauses, true);
            eng.nominal_gen_first = true;
            let r = eng.decide(64);
            let _ = tx.send((r, eng.stats.clone()));
        });
        let (r, st) = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the stall stop ends the decide");
        assert_eq!(r, HyperResult::Stalled, "{st:?}");
        assert!(st.partition_stall_stops > 0, "{st:?}");
        assert_eq!(st.partition_deadline_cuts, 0, "{st:?}");
    }

    /// #754: A repeats down r. Its s-successor delivers C, which in
    /// turn delivers D to the r-parent. Expanding r first at every step
    /// leaves the frontier one delivery behind its potential blockers.
    /// No nominals, no deadline, and a fixed event budget.
    #[test]
    fn scoped_blocking_drains_sibling_delivery_before_repeating() {
        let repeat = Role::Named(RoleId::new(0));
        let side = Role::Named(RoleId::new(1));
        let [seed, witness, delivered, returned] = [0, 1, 2, 3].map(cls);
        let clauses = [
            DlClause {
                body: vec![Atom::Class(seed, X)],
                head: vec![Atom::Exists(repeat, seed, X)],
            },
            DlClause {
                body: vec![Atom::Class(seed, X)],
                head: vec![Atom::Exists(side, witness, X)],
            },
            DlClause {
                body: vec![Atom::Class(witness, X), Atom::Role(side.flip(), X, 1)],
                head: vec![Atom::Class(delivered, 1)],
            },
            DlClause {
                body: vec![Atom::Class(delivered, X), Atom::Role(repeat.flip(), X, 1)],
                head: vec![Atom::Class(returned, 1)],
            },
        ];
        for caches in [false, true] {
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.inverse_func_merge = true;
            engine.block_memo_on = caches;
            engine.block_witness_on = caches;
            engine.equal_parent_labels = false;
            assert!(!engine.defers_generation(0));
            engine.equal_parent_labels = true;
            assert!(engine.defers_generation(0));
            assert_eq!(engine.run(512), HyperResult::Sat);
            assert!(engine.pending_gen.is_empty());
            assert!(engine.nodes[0].has(returned));
            assert!(engine.node_count() <= 10, "{} nodes", engine.node_count());
        }
    }

    fn return_priority(guards: BlockGuards, nominals: bool, repeating: bool) -> GenPriority {
        let r = Role::Named(RoleId::new(0));
        let clauses = [
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(r, cls(1), X)],
            },
            DlClause {
                body: vec![Atom::Role(r, X, 1), Atom::Class(cls(2), 1)],
                head: vec![Atom::AtMost(r.flip(), Some(cls(3)), 2, X)],
            },
        ];
        let mut e = HyperEngine::new(&clauses, cls(0)).with_double_blocking();
        e.set_block_guards(guards);
        if nominals {
            e = e.with_nominals(20, 1);
        }
        e.equal_parent_labels = true;
        let n = e.new_node();
        e.set_parent(n, HNode(0));
        e.nodes[n.index()].parent_role = Some(r);
        if repeating {
            e.add_label(n, cls(1), DepSet::EMPTY);
        }
        e.gen_priority(0, n)
    }

    #[test]
    fn nested_readers_require_a_class_premise_on_the_opposite_arm() {
        let r = Role::Named(RoleId::new(0));
        // Put the continuation first to exercise order-independent indexing.
        let mut rule = DlClause {
            body: vec![
                Atom::Role(r, 1, 3),
                Atom::Role(r, X, 2),
                Atom::Role(r, X, 1),
            ],
            head: vec![Atom::Class(cls(1), 2)],
        };
        let trigger = |rule: &DlClause, arm| {
            build_clause_match_plan(rule)
                .expect("connected two-arm rule")
                .joint_trigger(arm, false, &rule.head)
        };
        assert!(!trigger(&rule, 1));
        rule.body.push(Atom::Class(cls(2), 3));
        assert!(trigger(&rule, 1));
        rule.head[0] = Atom::Class(cls(1), 3);
        assert!(!trigger(&rule, 1));
        assert!(!trigger(&rule, 2));
        rule.body.push(Atom::Class(cls(2), 2));
        assert!(trigger(&rule, 2));
        rule.head.clear();
        assert!(trigger(&rule, 1));
        assert!(trigger(&rule, 2));
    }

    #[test]
    fn return_priority_requires_the_parent_guard() {
        assert_eq!(
            return_priority(BlockGuards::WithoutPath, false, false),
            GenPriority::First
        );
        assert_eq!(
            return_priority(BlockGuards::WithoutParent, false, false),
            GenPriority::Ordinary
        );
    }

    #[test]
    fn return_priority_is_disabled_with_nominals() {
        assert_eq!(
            return_priority(BlockGuards::All, false, false),
            GenPriority::First
        );
        assert_eq!(
            return_priority(BlockGuards::All, true, false),
            GenPriority::Ordinary
        );
    }

    #[test]
    fn return_priority_preserves_repetition_deferral() {
        assert_eq!(
            return_priority(BlockGuards::All, false, true),
            GenPriority::Repeating
        );
    }

    /// Repeating steps must survive queue cloning and deduplication.
    /// The nominal-first rule (#570) still takes precedence.
    #[test]
    fn deferred_repetitions_stay_queued_until_drained() {
        let mut pending = PendingGen::default();
        let node = HNode(1);
        assert!(pending.push(0, node, GenPriority::Repeating));
        assert!(pending.push(1, node, GenPriority::Ordinary));
        assert!(pending.push(2, node, GenPriority::First));
        assert!(!pending.push(0, node, GenPriority::Ordinary));
        let mut restored = pending.clone();
        pending.clear();
        assert!(pending.is_empty());
        assert_eq!(
            restored.iter().copied().collect::<Vec<_>>(),
            [(2, node), (1, node), (0, node)]
        );
        for ci in [2, 1, 0] {
            assert!(!restored.is_empty());
            assert_eq!(restored.pop_front(), Some((ci, node)));
        }
        assert!(restored.is_empty());
        assert!(restored.push(0, node, GenPriority::Repeating));
    }

    /// #570 coverage of the parked pushes (Fable review of #630). A generator that
    /// parks keeps a priority inside `parked`, and every way out of `parked`
    /// recomputes it: the not-allowed drain and the unpark branch of
    /// `next_deferred_gen`, and the leaf fallback in `solve_inner` (the same
    /// recompute, reachable only from a search leaf). Here `parked` holds an ordinary
    /// generator ahead of the nominal one, stored without priority; the nominal one
    /// must still come out first. The priority stored inside `parked` (the park push
    /// and the re-test's `still.push`) only orders the re-tests, since every exit
    /// recomputes it, so no test can observe those two sites.
    #[test]
    fn a_parked_nominal_generator_comes_out_first() {
        let clauses = reversed_r_cycle_clauses();
        // Clause 0 is `B ⊑ ∃r.A` (ordinary), clause 1 `B ⊑ ∃s⁻.{a}` (nominal).
        let load = |eng: &mut HyperEngine<'_>| {
            eng.parked.push(0, HNode(0), GenPriority::Ordinary);
            eng.parked.push(1, HNode(0), GenPriority::Ordinary);
        };
        // Parking not allowed: the drain moves both to `pending_gen`.
        let mut eng = reversed_r_cycle_engine(&clauses);
        eng.nominal_gen_first = true;
        load(&mut eng);
        assert_eq!(eng.next_deferred_gen().map(|(ci, _)| ci), Some(1), "drain");
        // Parking allowed, nothing awaiting a disjunction: the unpark branch.
        let mut eng = reversed_r_cycle_engine(&clauses).with_reseed_verify(true);
        eng.nominal_gen_first = true;
        eng.nominal_disj_wait = true;
        eng.in_search = true;
        assert!(
            eng.parking_allowed(),
            "precondition: the unpark branch runs"
        );
        load(&mut eng);
        assert_eq!(eng.next_deferred_gen().map(|(ci, _)| ci), Some(1), "unpark");
    }

    /// #570 coverage of the local closure extension: the nominal target reaches the
    /// generator only through a per-pair extra clause (`B ⊑ ∃s⁻.W` in the base, `W ⊑
    /// {a}` as the extra), so `gen_first` must extend the shared closure over the
    /// extras.
    #[test]
    fn a_nominal_implied_by_an_extra_clause_counts_as_nominal() {
        let mut base = reversed_r_cycle_clauses();
        // Nominals are classes 4..7, so `W` (class 8) is an ordinary name.
        let (role_s, class_w, nom_a) = (Role::Named(RoleId::new(1)), cls(8), cls(4));
        base[1] = DlClause {
            body: vec![Atom::Class(cls(1), X)],
            head: vec![Atom::Exists(role_s.flip(), class_w, X)],
        };
        let extra = vec![DlClause {
            body: vec![Atom::Class(class_w, X)],
            head: vec![Atom::Class(nom_a, X)],
        }];
        let indexes = std::sync::Arc::new(build_clause_indexes(&base, None));
        let pairs = std::sync::Arc::new(build_disjoint_pairs(&base));
        let delta = build_clause_index_delta(base.len(), &extra, None);
        let mut eng =
            HyperEngine::new_with_prebuilt_extras(&base, &extra, cls(7), indexes, pairs, delta)
                .with_nominals(4, 3);
        eng.nominal_gen_first = true;
        assert!(eng.gen_first(1), "`∃s⁻.W` with `W ⊑ {{a}}` as an extra");
        assert!(!eng.gen_first(0), "`∃r.A` stays ordinary");
    }

    fn witness_chain_engine(clauses: &[DlClause], stall_stop: bool) -> HyperEngine<'_> {
        let mut eng = HyperEngine::new(clauses, cls(0))
            .with_incremental_fixpoint()
            .with_double_blocking()
            .with_nominals(10, 1);
        eng.partition_stall_stop = stall_stop;
        // #570 fires the nominal-target generator (`X → ∃s.{a}`) first, which changes
        // how the witness chain grows; the #580 stall stop is pinned on the order it
        // was written for, so the fixture runs without #570.
        eng.nominal_gen_first = false;
        // Nor #754's guard: with it the chain blocks and ends `Sat`, with no stall to stop.
        eng.equal_parent_labels = false;
        eng
    }

    /// #580: with no deadline, the first `Stalled` leaf ends its enumeration and
    /// every enclosing one, so the search runs about one leaf per depth level
    /// instead of every partition at every level. `Stalled`, never `Sat` or `Unsat`
    /// (the KB is consistent). On a worker thread under a timeout, so a missing
    /// stop fails here instead of hanging the suite.
    #[test]
    fn deadline_free_partition_search_ends_at_a_stalled_child() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let clauses = nominal_witness_chain_clauses(10);
            let mut eng = witness_chain_engine(&clauses, true);
            let r = eng.decide(32);
            let _ = tx.send((r, eng.stats()));
        });
        let (r, st) = rx
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("the deadline-free partition search ran on (#580)");
        assert_eq!(r, HyperResult::Stalled, "{st:?}");
        assert!(st.partition_stall_stops > 0, "{st:?}");
        assert_eq!(st.partition_deadline_cuts, 0);
        assert!(
            st.merge_branches <= 64,
            "about one leaf per level: {} leaves",
            st.merge_branches
        );
    }

    /// #580, by leaf count, no clock: `≤3` at depth 3 is finite without the stop
    /// (every leaf at the bottom stalls and each level runs all its partitions:
    /// 2,954 leaves), so the stop's saving is exact (one leaf per level); and a
    /// decide WITH a deadline, the stop on, runs the very same leaves as the stop
    /// off: the deadline path is unchanged.
    #[test]
    fn the_stall_stop_cuts_the_enumeration_only_without_a_deadline() {
        let clauses = nominal_witness_chain_clauses(3);
        let leaves = |stall_stop: bool, deadline: Option<Instant>| {
            let mut eng = witness_chain_engine(&clauses, stall_stop);
            let r = eng.decide_with_deadline(3, deadline);
            let st = eng.stats();
            assert_eq!(r, HyperResult::Stalled, "{st:?}");
            assert_eq!(st.partition_deadline_cuts, 0, "{st:?}");
            (st.merge_branches, st.partition_stall_stops)
        };
        let far = Some(Instant::now() + std::time::Duration::from_secs(600));
        let (off, off_stops) = leaves(false, None);
        let (on, on_stops) = leaves(true, None);
        let (budgeted, budgeted_stops) = leaves(true, far);
        assert_eq!(off_stops, 0);
        assert!(on_stops > 0, "the stop fired");
        assert_eq!(on, 3, "one leaf per depth level");
        assert!(
            off > 100 * on,
            "the stop must cut the enumeration: {on} leaves vs {off} without it"
        );
        assert_eq!(budgeted_stops, 0, "the stop is for deadline-free decides");
        assert_eq!(
            budgeted, off,
            "with a deadline the enumeration is as before"
        );
    }

    /// #580: a stall stop keeps nothing, like #569's deadline cut: the stalled
    /// leaf is restored before the enumeration returns. Four mergeable successors
    /// under `≤3` and an open disjunction, searched one level deep, so the first
    /// leaf has no depth left to branch and stalls at once.
    #[test]
    fn a_stall_stop_keeps_no_state() {
        let role = Role::Named(RoleId::new(0));
        let root = cls(0);
        let mut clauses: Vec<DlClause> = (1..=4)
            .map(|i| DlClause {
                body: vec![Atom::Class(root, X)],
                head: vec![Atom::Exists(role, cls(i), X)],
            })
            .collect();
        clauses.push(DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::AtMost(role, None, 3, X)],
        });
        // An open disjunction, so a leaf with no depth left must branch: `Stalled`.
        clauses.push(DlClause {
            body: vec![Atom::Class(root, X)],
            head: vec![Atom::Class(cls(5), X), Atom::Class(cls(6), X)],
        });
        let mut eng = HyperEngine::new(&clauses, root);
        eng.partition_stall_stop = true;
        assert_eq!(eng.horn_fixpoint(10_000), HyperResult::Sat);
        let (node, succs, n) = eng.find_open_at_most().expect("the `≤3 r` is violated");
        let before = eng.graph_fingerprint();
        let r = eng.solve_at_most(node, &succs, n as usize, 1);
        assert_eq!(r, HyperResult::Stalled);
        let st = eng.stats();
        assert_eq!(
            (st.partition_stall_stops, st.merge_branches),
            (1, 1),
            "{st:?}"
        );
        assert_eq!(
            eng.graph_fingerprint(),
            before,
            "the stalled leaf was restored"
        );
    }

    /// #569 end to end: `decide_with_deadline` returns `Stalled` once a deadline
    /// expires INSIDE nested `≤n` partition searches that `decide` itself opened
    /// ([`partition_search_stops_at_an_expired_deadline`] enters one
    /// `solve_at_most` directly, already expired). The graph is
    /// [`nominal_witness_chain_clauses`] without #570 and #754: either one now
    /// ends it `Sat` with a single leaf. `a`'s 13 witnesses under `≤12` have
    /// about 27.6 million partitions per level, so without the deadline probe the
    /// search does not return within the slack. The budget only has to outlast
    /// building the chain (milliseconds), and the slack only has to be shorter
    /// than that enumeration, so both are generous and load does not matter.
    #[test]
    fn nominal_witness_chain_respects_the_deadline() {
        let budget = std::time::Duration::from_secs(2);
        let slack = std::time::Duration::from_secs(30);
        // The search runs on its own thread so an overrun fails the test at
        // `budget + slack` instead of hanging it.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let clauses = nominal_witness_chain_clauses(12);
            let mut eng = witness_chain_engine(&clauses, true);
            let r = eng.decide_with_deadline(64, Some(Instant::now() + budget));
            let _ = tx.send((r, eng.stats()));
        });
        let (r, st) = rx
            .recv_timeout(budget + slack)
            .expect("decide_with_deadline ran past its deadline (#569)");
        assert_eq!(r, HyperResult::Stalled, "{st:?}");
        assert_eq!(
            st.partition_deadline_cuts, 1,
            "the deadline did not cut the partition search: {st:?}"
        );
        assert!(st.max_branch_depth > 1, "nested enumerations: {st:?}");
    }
}

/// #613 part B: the blocking caches (B1 lazy check, B2 witness, B3 memo) are
/// verdict-identical. Every cached answer is also re-scanned under a debug
/// `debug_assert_eq!` inside `is_blocked`; these tests drive many engines through it
/// and compare each run with the caches on against the same run with them off: the
/// verdict, and the counters a decision reads (`nn_guard_refusals`,
/// `merge_churn_stops`) or that show the same search (`branches_taken`,
/// `blocks_fired`, the node count).
#[cfg(test)]
mod block_cache_parity_tests {
    use super::*;
    use owl_dl_core::clause::{Atom, DlClause, X};
    use owl_dl_core::ir::{ClassId, Role, RoleId};

    /// A small deterministic generator (LCG) of EL-with-disjunction clause sets over
    /// `k` classes and 2 roles: `∃`, `⊔`, back-propagation `r(x,y) ∧ B(y) → C(x)`,
    /// `∀`-propagation `A(x) ∧ r(x,y) → B(y)` and binary clashes.
    #[allow(clippy::many_single_char_names)]
    fn random_clauses(seed: u64, k: u32) -> Vec<DlClause> {
        let mut s = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let mut next = |m: u32| {
            s = s
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            u32::try_from((s >> 33) % u64::from(m)).expect("fits")
        };
        let c = ClassId::new;
        let mut out = Vec::new();
        for _ in 0..(3 * k) {
            let r = Role::Named(RoleId::new(next(2)));
            let (a, b, d) = (c(next(k)), c(next(k)), c(next(k)));
            let clause = match next(8) {
                0 | 1 => DlClause {
                    body: vec![Atom::Class(a, X)],
                    head: vec![Atom::Exists(r, b, X)],
                },
                2 => DlClause {
                    body: vec![Atom::Class(a, X)],
                    head: vec![Atom::Class(b, X), Atom::Class(d, X)],
                },
                3 => DlClause {
                    body: vec![Atom::Role(r, X, 1), Atom::Class(b, 1)],
                    head: vec![Atom::Class(a, X)],
                },
                4 => DlClause {
                    body: vec![Atom::Class(a, X), Atom::Role(r, X, 1)],
                    head: vec![Atom::Class(b, 1)],
                },
                // Counting, so successors merge with the caches live.
                5 => DlClause {
                    body: vec![Atom::Class(a, X)],
                    head: vec![Atom::AtMost(r, Some(b), 1, X)],
                },
                6 => DlClause {
                    body: vec![Atom::Class(a, X)],
                    head: vec![Atom::AtLeast(r, Some(b), 2, X)],
                },
                _ => DlClause {
                    body: vec![Atom::Class(a, X), Atom::Class(b, X)],
                    head: vec![],
                },
            };
            if clause
                .body
                .iter()
                .any(|at| matches!(at, Atom::Class(x, _) if *x == a))
                && clause
                    .head
                    .iter()
                    .any(|at| matches!(at, Atom::Class(x, _) if *x == a))
            {
                continue;
            }
            out.push(clause);
        }
        out
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Run {
        result: HyperResult,
        nodes: usize,
        branches: u64,
        merges: u64,
        blocks_fired: u64,
        block_eligible: u64,
        is_blocked_calls: u64,
        nn_guard_refusals: u64,
        merge_churn_stops: u64,
    }

    impl Run {
        /// The fields B1 may change: it asks `is_blocked` about fewer nodes, so it
        /// counts fewer calls, eligible calls and blocks.
        fn without_call_counts(self) -> Self {
            Self {
                blocks_fired: 0,
                block_eligible: 0,
                is_blocked_calls: 0,
                ..self
            }
        }
    }

    /// `lazy`: B1; `caches`: B2 and B3.
    fn run(
        clauses: &[DlClause],
        root: ClassId,
        double: bool,
        mrv: bool,
        (lazy, caches): (bool, bool),
        guard: bool,
    ) -> (Run, SearchStats) {
        let mut e = HyperEngine::new(clauses, root).with_incremental_fixpoint();
        e.equal_parent_labels = guard;
        if double {
            e = e.with_double_blocking();
        }
        if mrv {
            e = e.with_mrv_ordering();
        }
        e.block_lazy_check = lazy;
        e.block_witness_on = caches;
        e.block_memo_on = caches;
        // #613 B4: the label index rides with the caches here, and is on for every
        // scan (`label_index_min` 0), so its shadow check runs on each one.
        e.block_label_index_on = caches;
        e.label_index_min = 0;
        let result = e.decide(64);
        let st = e.stats();
        (
            Run {
                result,
                nodes: e.node_count(),
                branches: st.branches_taken,
                merges: e.merges_done,
                blocks_fired: st.blocks_fired,
                block_eligible: st.block_eligible,
                is_blocked_calls: st.is_blocked_calls,
                nn_guard_refusals: st.nn_guard_refusals,
                merge_churn_stops: st.merge_churn_stops,
            },
            st,
        )
    }

    /// Caches on vs off over 120 generated clause sets × every root class, in both
    /// blocking modes and both scan orders. Also proves the instruments fire: the
    /// witness and the memo each answer at least once over the whole sweep.
    ///
    /// Two comparisons: with B2 and B3 alone, everything including `blocks_fired`
    /// (they count what the scan would); with B1 too, everything but `blocks_fired`
    /// (B1 asks fewer nodes, so fewer blocks are counted).
    #[test]
    fn the_caches_change_no_run() {
        let (mut witness_hits, mut memo_hits, mut runs) = (0u64, 0u64, 0u64);
        let mut merged_with_hits = 0u64;
        for seed in 0..120u64 {
            let k = 6 + u32::try_from(seed % 5).expect("fits");
            let clauses = random_clauses(seed, k);
            for root in 0..k {
                for (double, mrv) in [(true, true), (true, false), (false, true), (false, false)] {
                    let root = ClassId::new(root);
                    let (off, _) = run(&clauses, root, double, mrv, (false, false), false);
                    let (on, st) = run(&clauses, root, double, mrv, (true, true), false);
                    let (caches_only, _) = run(&clauses, root, double, mrv, (false, true), false);
                    let what = format!("seed {seed} root {root:?} double {double} mrv {mrv}");
                    assert_eq!(caches_only, off, "B2+B3: {what}: {clauses:?}");
                    assert_eq!(
                        on.without_call_counts(),
                        off.without_call_counts(),
                        "B1+B2+B3: {what}: {clauses:?}"
                    );
                    witness_hits += st.block_witness_hits;
                    memo_hits += st.block_memo_hits;
                    if on.merges > 0 && st.block_witness_hits + st.block_memo_hits > 0 {
                        merged_with_hits += 1;
                    }
                    runs += 1;
                }
            }
        }
        assert!(
            witness_hits > 0 && memo_hits > 0,
            "instruments did not fire over {runs} runs: witness {witness_hits}, memo {memo_hits}"
        );
        assert!(
            merged_with_hits > 0,
            "no run merged nodes while a cache answered ({runs} runs)"
        );
    }

    /// The same sweep with #754's parent-label guard on, the default. The guard's work limit
    /// (#808) counts failed scans and a cache hit is not a scan, so the caches can let a run
    /// finish that stalls without them. They must never change a decided answer or cost one.
    #[test]
    fn under_the_parent_guard_the_caches_only_avoid_stalls() {
        let (mut decided, mut rescued) = (0u64, 0u64);
        for seed in 0..120u64 {
            let k = 6 + u32::try_from(seed % 5).expect("fits");
            let clauses = random_clauses(seed, k);
            for root in 0..k {
                for mrv in [true, false] {
                    let root = ClassId::new(root);
                    let (off, _) = run(&clauses, root, true, mrv, (false, false), true);
                    let (on, _) = run(&clauses, root, true, mrv, (true, true), true);
                    if off.result == HyperResult::Stalled {
                        rescued += u64::from(on.result != HyperResult::Stalled);
                    } else {
                        assert_eq!(on.result, off.result, "seed {seed} root {root:?} mrv {mrv}");
                        decided += 1;
                    }
                }
            }
        }
        assert!(
            decided > 0 && rescued > 0,
            "{decided} decided, {rescued} rescued"
        );
    }

    /// #808: one wide scan must not exhaust the refusal budget. Even
    /// after exhausting the scan allowance, a graph within the clause count
    /// must still drain its pending Horn consequences.
    #[test]
    fn parent_guard_keeps_finite_wide_scans_below_the_growth_gate() {
        let [seed, extra, common] = [0, 1, 2].map(ClassId::new);
        let edge = Role::Named(RoleId::new(0));
        let clauses: Vec<_> = (3..=133)
            .map(|id| DlClause {
                body: vec![Atom::Class(seed, X)],
                head: vec![Atom::Class(ClassId::new(id), X)],
            })
            .collect();
        // At the gate even a spent allowance is safe. Beyond it,
        // a fixed 128-scan budget would cut the second case too soon.
        for (grow, scans, expected) in [
            (false, clauses.len(), HyperResult::Sat),
            (true, 128, HyperResult::Sat),
            (true, clauses.len(), HyperResult::Stalled),
        ] {
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            engine.block_memo_on = false;
            engine.block_witness_on = false;
            let older = engine.new_node();
            engine.add_label(older, seed, DepSet::EMPTY);
            engine.add_label(older, extra, DepSet::EMPTY);
            let mut child_of = |parent| {
                let child = engine.new_node();
                engine.set_parent(child, parent);
                engine.nodes[child.index()].parent_role = Some(edge);
                if let Some(ix) = engine.block_index.as_mut() {
                    ix.entry(edge).or_default().push(child);
                }
                engine.add_label(child, common, DepSet::EMPTY);
                child
            };
            for _ in 0..128 {
                child_of(older);
            }
            let child = child_of(HNode(0));
            assert_eq!(engine.nodes.len(), engine.num_clauses());
            if grow {
                engine.new_node();
            }
            for scan in 1..=scans {
                assert!(!engine.is_blocked(child));
                assert_eq!(engine.refused_parent_scans, scan);
            }
            engine.seed_worklist_from_graph();
            assert_eq!(engine.horn_fixpoint(FIXPOINT_ITERS), expected);
            if expected == HyperResult::Sat {
                assert!(engine.nodes[0].has(ClassId::new(133)));
            } else {
                assert!(!engine.branch_scan_cut(), "pure Horn cut");
                engine.stats.branches_taken = 1;
                engine.seed_worklist_from_graph();
                assert_eq!(engine.horn_fixpoint(FIXPOINT_ITERS), HyperResult::Stalled);
                assert!(engine.branch_scan_cut());
                let mut retry = engine.with_branch_scan_retry();
                assert_eq!(retry.parent_scan_limit(), scans, "no deadline");
                retry.deadline =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(30));
                assert_eq!(retry.parent_scan_limit(), scans * 2);
                assert!(!retry.is_blocked(child), "retry must still refuse");
                retry.refused_parent_scans = scans * 8;
                retry.seed_worklist_from_graph();
                assert_eq!(retry.horn_fixpoint(FIXPOINT_ITERS), HyperResult::Stalled);
            }
        }
    }

    /// The core of `836v2_slow`: C has three C successors, two of them guarded
    /// by a depth-4 denial, and a choice whose branches both add W to the
    /// parent. The unrelated classes keep the clause count above the node
    /// count, where the #808 limit does not apply.
    fn guarded_cycle_with_unrelated_clauses() -> Vec<DlClause> {
        let [cycle, end, left, right, above] = [0, 1, 2, 3, 4].map(ClassId::new);
        let role = Role::Named(RoleId::new(0));
        let rule = |body, head| DlClause { body, head };
        let mut clauses = vec![
            rule(
                vec![Atom::Class(cycle, X)],
                vec![Atom::Class(left, X), Atom::Class(right, X)],
            ),
            rule(
                vec![Atom::Role(role, X, 1), Atom::Class(left, 1)],
                vec![Atom::Class(above, X)],
            ),
            rule(
                vec![Atom::Role(role, X, 1), Atom::Class(right, 1)],
                vec![Atom::Class(above, X)],
            ),
        ];
        for i in 0..3 {
            // `filler` stands for C and `guard`.
            let [filler, guard] = [5 + i, 8 + i].map(ClassId::new);
            clauses.push(rule(
                vec![Atom::Class(cycle, X)],
                vec![Atom::Exists(role, filler, X)],
            ));
            for part in [cycle, guard] {
                clauses.push(rule(
                    vec![Atom::Class(filler, X)],
                    vec![Atom::Class(part, X)],
                ));
            }
            if i < 2 {
                let mut body = vec![Atom::Class(guard, X), Atom::Class(end, 4)];
                body.extend((0..4).map(|v| Atom::Role(role, v, v + 1)));
                clauses.push(rule(body, vec![]));
            }
        }
        clauses.extend((0..2000).map(|i| {
            rule(
                vec![Atom::Class(ClassId::new(11 + i), X)],
                vec![Atom::Class(ClassId::new(12 + i), X)],
            )
        }));
        clauses
    }

    /// #836: path refusals must stall the attempt while the #808 limit is still
    /// off, and the retry must then answer. Counts refusals, not time. The step
    /// budget only makes the test end if the limit is lost.
    #[test]
    fn path_refusals_are_limited_below_the_clause_count() {
        let clauses = guarded_cycle_with_unrelated_clauses();
        let build = || {
            let mut engine = HyperEngine::new(&clauses, ClassId::new(0))
                .with_double_blocking()
                .with_incremental_fixpoint();
            engine.equal_parent_labels = true;
            engine.step_budget = Some(100_000);
            engine
        };
        let mut engine = build();
        assert_eq!(engine.decide(64), HyperResult::Stalled);
        assert!(
            engine.nodes.len() < engine.num_clauses(),
            "#808 does not apply"
        );
        let refusals = engine.path_refusals();
        // One event can scan on for a while after reaching the limit.
        assert!(
            (PATH_REFUSAL_LIMIT..2 * PATH_REFUSAL_LIMIT).contains(&refusals),
            "{refusals} path refusals"
        );
        let (verdict, engine) = HyperEngine::probe_with_fallback(build, 64, None, None);
        assert_eq!(verdict, HyperResult::Sat);
        assert!(
            engine.path_refused.is_none(),
            "answered without the path guard"
        );
    }

    /// #836: no retry starts after the caller's overall limit, and one that
    /// starts before it gets that limit even where its own slice ends later.
    #[test]
    fn no_retry_runs_past_the_hard_deadline() {
        let clauses = guarded_cycle_with_unrelated_clauses();
        let built = std::cell::Cell::new(0);
        let build = || {
            built.set(built.get() + 1);
            let mut engine = HyperEngine::new(&clauses, ClassId::new(0))
                .with_double_blocking()
                .with_incremental_fixpoint();
            engine.equal_parent_labels = true;
            engine.step_budget = Some(100_000);
            engine
        };
        let now = Instant::now();
        let hour = std::time::Duration::from_secs(3600);
        let (verdict, _) = HyperEngine::probe_with_fallback(build, 64, None, Some(now));
        assert_eq!((verdict, built.replace(0)), (HyperResult::Stalled, 1));
        let hard = Some(now + hour);
        for slice in [None, Some(now + 2 * hour)] {
            let (verdict, engine) = HyperEngine::probe_with_fallback(build, 64, slice, hard);
            assert_eq!((verdict, built.replace(0)), (HyperResult::Sat, 2));
            assert_eq!(engine.deadline, hard);
        }
        // The slice still ends a retry where it comes first.
        let (_, engine) = HyperEngine::probe_with_fallback(build, 64, hard, Some(now + 9 * hour));
        assert!(engine.deadline >= hard && engine.deadline < Some(now + 2 * hour));
    }

    /// #836: the step-bounded D' runs read no clock, except for a passed
    /// overall limit.
    #[test]
    fn step_bounded_runs_stop_at_the_hard_deadline() {
        let c = [0, 1].map(ClassId::new);
        let clauses = [DlClause {
            body: vec![Atom::Class(c[0], X)],
            head: vec![Atom::Class(c[1], X)],
        }];
        let now = Some(Instant::now());
        let mut engine = HyperEngine::new(&clauses, c[0]).with_incremental_fixpoint();
        assert_eq!(engine.saturate_base(1_000, None), HyperResult::Sat);
        assert_eq!(engine.probe_root(&c, 8, 1_000, None).0, HyperResult::Sat);
        assert_eq!(engine.probe_root(&c, 8, 1_000, now).0, HyperResult::Stalled);
        let mut engine = HyperEngine::new(&clauses, c[0]).with_incremental_fixpoint();
        assert_eq!(engine.saturate_base(1_000, now), HyperResult::Stalled);
    }

    /// Each decide starts with the full allowance, also on an engine that is
    /// reused, as the D' base is for every probe.
    #[test]
    fn each_attempt_gets_its_own_path_refusal_allowance() {
        let [a, b] = [0, 1].map(ClassId::new);
        let clauses = [DlClause {
            body: vec![Atom::Class(a, X)],
            head: vec![Atom::Class(b, X)],
        }];
        let spend = |engine: &HyperEngine<'_>| {
            let count = engine.path_refused.as_ref().expect("path guard");
            count.set(PATH_REFUSAL_LIMIT);
        };
        let mut engine = HyperEngine::new(&clauses, a);
        spend(&engine);
        assert_eq!(engine.decide(64), HyperResult::Sat);
        spend(&engine);
        assert_eq!(engine.saturate_base(1000, None), HyperResult::Sat);
        spend(&engine);
        assert_eq!(engine.probe_root(&[a], 64, 1000, None).0, HyperResult::Sat);
        // The allowance is really what the three calls above restored.
        spend(&engine);
        engine.seed_worklist_from_graph();
        assert_eq!(engine.horn_fixpoint(FIXPOINT_ITERS), HyperResult::Stalled);
    }

    #[test]
    fn guarded_paths_recheck_cached_witness_after_ancestor_writes() {
        let [seed, common, guard_one, guard_two] = [0, 1, 2, 3].map(ClassId::new);
        let r = Role::Named(RoleId::new(0));
        let s = Role::Inverse(RoleId::new(1));
        let clauses = [DlClause {
            body: vec![
                Atom::Class(guard_one, X),
                Atom::Class(guard_two, X),
                Atom::Role(r, X, 1),
                Atom::Role(s, 1, 2),
                Atom::Class(common, 2),
            ],
            head: vec![],
        }];
        // A positive rule cannot clash directly. Indexing it duplicates
        // recursive subtrees even on satisfiable inputs.
        let mut positive = clauses.clone();
        positive[0].head.push(Atom::Class(seed, X));
        assert!(
            build_clause_indexes(&positive, None)
                .guarded_paths
                .by_prefix
                .is_empty()
        );
        for split in 0..=1 {
            let (base, extra) = clauses.split_at(split);
            let mut engine = HyperEngine::new_with_prebuilt_extras(
                base,
                extra,
                seed,
                std::sync::Arc::new(build_clause_indexes(base, None)),
                std::sync::Arc::new(build_disjoint_pairs(base)),
                build_clause_index_delta(base.len(), extra, None),
            )
            .with_double_blocking();
            engine.block_witness_on = true;
            // Scan through the label index in one of the two runs.
            engine.block_label_index_on = split == 1;
            engine.label_index_min = 1;
            let other = engine.new_node();
            let mut path = |mut parent| {
                for edge in [r, s] {
                    let child = engine.new_node();
                    engine.set_parent(child, parent);
                    engine.nodes[child.index()].parent_role = Some(edge);
                    if let Some(ix) = engine.block_index.as_mut() {
                        ix.entry(edge).or_default().push(child);
                    }
                    engine.add_label(child, common, DepSet::EMPTY);
                    parent = child;
                }
                parent
            };
            let blocker = path(HNode(0));
            let child = path(other);
            assert!(engine.is_blocked(child));
            assert_eq!(engine.block_witness[child.index()], blocker.0);
            engine.add_label(other, guard_one, DepSet::EMPTY);
            assert!(engine.is_blocked(child), "partial guard");
            engine.add_label(other, guard_two, DepSet::EMPTY);
            assert!(!engine.is_blocked(child), "cached witness lacks the guard");
            assert_eq!(engine.refused_parent_scans, 1, "charge one failed scan");
            // One refusal for the cached witness, one in the scan. Neither
            // debug check may count: not the one behind a cached answer, nor
            // the full scan behind the label index.
            assert_eq!(engine.path_refusals(), 2);
            assert!(!engine.is_blocked(child), "answered by the memo");
            assert_eq!(engine.path_refusals(), 2);
            // Compare the same graph with the retry policy. A fresh engine
            // would not inherit the guarded scan's negative memo.
            engine.block_memo = None;
            let hit = engine.path_refused.take().expect("guarded probe");
            assert!(hit.get() > 0, "refusal must enable the shared retry");
            assert!(engine.is_blocked(child), "pre-#837 blocking");
            engine.path_refused = Some(hit);
            for label in [guard_one, guard_two] {
                engine.add_label(HNode(0), label, DepSet::EMPTY);
            }
            assert!(engine.is_blocked(child), "same obligation on both paths");
            let parent = engine.nodes[blocker.index()]
                .parent
                .expect("blocker parent");
            engine.nodes[parent.index()].parent_role = Some(s);
            assert!(
                !engine.is_blocked(child),
                "wrong first role above cached blocker"
            );
        }
    }

    /// Children along a chain of generating `roles` under `root`, each labelled
    /// `common`. Returns the last one.
    fn chain(engine: &mut HyperEngine<'_>, root: HNode, roles: &[Role], common: ClassId) -> HNode {
        roles.iter().fold(root, |parent, &role| {
            let child = engine.new_node();
            engine.set_parent(child, parent);
            engine.nodes[child.index()].parent_role = Some(role);
            if let Some(ix) = engine.block_index.as_mut() {
                ix.entry(role).or_default().push(child);
            }
            engine.add_label(child, common, DepSet::EMPTY);
            child
        })
    }

    /// `guard ⊓ also ⊓ ∃r.∃r.….end ⊑ ⊥` with `depth` roles.
    fn guarded_denial(guards: &[ClassId], role: Role, depth: u32, end: ClassId) -> DlClause {
        let mut body: Vec<_> = guards.iter().map(|&g| Atom::Class(g, X)).collect();
        body.extend((0..depth).map(|v| Atom::Role(role, v, v + 1)));
        body.push(Atom::Class(end, depth));
        DlClause { body, head: vec![] }
    }

    /// #836: the path check must not visit denials whose guard is on no
    /// ancestor, nor any at all for two children of one node. Counts lookups and
    /// visited clauses, not time.
    #[test]
    fn inactive_guards_cost_no_path_work() {
        let [seed, common, end, shared] = [0, 1, 2, 3].map(ClassId::new);
        let role = Role::Named(RoleId::new(0));
        let own = |i: u32| ClassId::new(10 + i);
        let clauses: Vec<_> = (0..3000)
            .map(|i| guarded_denial(&[shared, own(i)], role, 2 + i % 4, end))
            .collect();
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        let work = |engine: &mut HyperEngine<'_>, n: HNode| {
            engine.block_memo = None;
            GUARD_WORK.set(0);
            (engine.is_blocked(n), GUARD_WORK.get())
        };
        // The common guard is active everywhere, the 3,000 others nowhere.
        let other = engine.new_node();
        for root in [HNode(0), other] {
            engine.add_label(root, shared, DepSet::EMPTY);
        }
        let above = [role; 5];
        let blocker = chain(&mut engine, HNode(0), &above, common);
        let child = chain(&mut engine, other, &above, common);
        let (blocked, cost) = work(&mut engine, child);
        assert!(blocked);
        assert!((1..100).contains(&cost), "{cost} steps");
        // One more active guard costs its own clauses only, and still refuses.
        engine.add_label(other, own(3), DepSet::EMPTY);
        let (blocked, cost) = work(&mut engine, child);
        assert!(
            !blocked,
            "the depth-5 denial is pending above the child only"
        );
        assert!((1..300).contains(&cost), "{cost} steps");
        // Two children of one node have the same ancestors.
        let parent = engine.nodes[blocker.index()].parent.expect("parent");
        let sibling = chain(&mut engine, parent, &[role], common);
        GUARD_WORK.set(0);
        assert!(engine.preserves_guarded_paths(sibling, parent, parent));
        assert_eq!(GUARD_WORK.get(), 0);
    }

    /// #836: a cached witness that the labels already rule out must not use up
    /// the path refusal allowance.
    #[test]
    fn a_ruled_out_witness_is_not_a_path_refusal() {
        let [seed, common, guard, end, extra] = [0, 1, 2, 3, 4].map(ClassId::new);
        let role = Role::Named(RoleId::new(0));
        let clauses = [guarded_denial(&[guard], role, 2, end)];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        engine.block_witness_on = true;
        let other = engine.new_node();
        let blocker = chain(&mut engine, HNode(0), &[role; 2], common);
        let child = chain(&mut engine, other, &[role; 2], common);
        assert!(engine.is_blocked(child));
        assert_eq!(engine.block_witness[child.index()], blocker.0);
        engine.add_label(other, guard, DepSet::EMPTY);
        engine.add_label(child, extra, DepSet::EMPTY);
        assert!(!engine.is_blocked(child));
        assert_eq!(engine.path_refusals(), 0);
    }

    /// #836: the debug scan behind a cached answer must not record a joint
    /// refusal, or a debug build alone would retry with weaker guards.
    #[test]
    fn a_cached_answer_records_no_joint_refusal() {
        let [seed, common, guard, qualifier] = [0, 1, 2, 3].map(ClassId::new);
        let edge = Role::Named(RoleId::new(0));
        let back = Role::Named(RoleId::new(1));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(back, X, 1),
                Atom::Class(guard, 1),
                Atom::Role(edge, X, 2),
                Atom::Class(qualifier, 2),
            ],
            head: vec![],
        }];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        engine.block_witness_on = true;
        let [peer, source] = [(); 2].map(|()| engine.new_node());
        for root in [peer, source] {
            engine.add_label(root, guard, DepSet::EMPTY);
        }
        let roles = [back.flip(), edge];
        // The first candidate lacks the guarded arm, the second has it.
        chain(&mut engine, HNode(0), &roles, common);
        let blocker = chain(&mut engine, peer, &roles, common);
        let child = chain(&mut engine, source, &roles, common);
        assert!(engine.is_blocked(child));
        assert_eq!(engine.block_witness[child.index()], blocker.0);
        let joint = |engine: &HyperEngine<'_>| {
            let hit = engine.joint_refused.as_ref().expect("joint guard");
            hit.replace(false)
        };
        assert!(joint(&engine), "the scan met the refused candidate");
        assert!(engine.is_blocked(child));
        assert!(engine.stats.block_witness_hits > 0);
        assert!(!joint(&engine), "the cached answer did not");
    }

    /// #839: the order of the attempts. Each of the path and parent checks gets
    /// an attempt without the other, except one that would repeat a stalled run.
    #[test]
    fn a_stall_drops_the_guards_in_order() {
        use BlockGuards::{All, JointOnly, Neither, WithoutParent, WithoutParentLast};
        use BlockGuards::{WithoutPath, WithoutPathLast};
        let next = |guards, path: usize, parent: usize, joint: bool| {
            let mut engine = HyperEngine::new(&[], ClassId::new(0));
            engine.set_block_guards(guards);
            for (hit, n) in [
                (&engine.path_refused, path),
                (&engine.parent_refused, parent),
            ] {
                if let Some(hit) = hit {
                    hit.set(n);
                }
            }
            if let Some(hit) = &engine.joint_refused {
                hit.set(joint);
            }
            engine.weaker_guards()
        };
        for joint in [false, true] {
            assert_eq!(next(All, 1, 1, joint), Some(WithoutParent));
            assert_eq!(next(All, 1, 4, joint), Some(WithoutParent));
            assert_eq!(next(All, 4, 1, joint), Some(WithoutPath));
            assert_eq!(next(All, 0, 1, joint), Some(WithoutParentLast));
            assert_eq!(next(All, 1, 0, joint), Some(WithoutPathLast));
            assert_eq!(next(WithoutParent, 1, 1, joint), Some(WithoutPathLast));
            assert_eq!(next(WithoutPath, 1, 1, joint), Some(WithoutParentLast));
            assert_eq!(next(WithoutPathLast, 1, 1, joint), Some(JointOnly));
            assert_eq!(next(WithoutParentLast, 1, 1, joint), Some(JointOnly));
            assert_eq!(next(JointOnly, 1, 1, joint), joint.then_some(Neither));
            assert_eq!(next(Neither, 1, 1, joint), None);
        }
        // Set only what the stage keeps.
        for (guards, path, parent) in [
            (All, true, true),
            (WithoutParent, true, false),
            (WithoutParentLast, true, false),
            (WithoutPath, false, true),
            (WithoutPathLast, false, true),
            (JointOnly, false, false),
        ] {
            let mut engine = HyperEngine::new(&[], ClassId::new(0));
            engine.set_block_guards(guards);
            assert_eq!(engine.path_refused.is_some(), path, "{guards:?}");
            assert_eq!(engine.parent_refused.is_some(), parent, "{guards:?}");
            assert!(engine.joint_refused.is_some(), "{guards:?}");
            assert_eq!(next(guards, 0, 0, true), Some(Neither));
            assert_eq!(next(guards, 0, 0, false), None, "nothing to drop");
            assert!(guards < next(guards, 1, 1, true).expect("weaker"));
        }
    }

    #[test]
    fn class_delivery_in_a_later_head_is_indexed_both_ways() {
        let r = Role::Named(RoleId::new(0));
        let rules = [DlClause {
            body: vec![Atom::Role(r, X, 1), Atom::Class(ClassId::new(1), X)],
            head: vec![
                Atom::Class(ClassId::new(2), X),
                Atom::Class(ClassId::new(3), 1),
            ],
        }];
        let base = build_clause_indexes(&rules, None);
        let delta = build_clause_index_delta(0, &rules, None);
        for ix in [&base.parent_obligations, &delta.parent_obligations] {
            assert!(ix.delivery_edges.contains(&r.flip()));
            assert!(!ix.delivery_edges.contains(&r));
        }
    }

    // Script only the decisions. The real loop chooses the guards, decides
    // whether to replay, and propagates the cut. No wall clock is involved.
    fn timed_out_attempt(
        shallow: bool,
        parent: bool,
        woke: bool,
        retry: HyperResult,
    ) -> (HyperResult, bool, usize) {
        let mut calls = 0;
        let (answer, kept) = HyperEngine::probe_attempts(
            || HyperEngine::new(&[], ClassId::new(0)),
            None,
            None,
            shallow,
            |engine, _| {
                calls += 1;
                if calls > 1 {
                    return retry;
                }
                let refused = if parent {
                    &engine.parent_refused
                } else {
                    &engine.path_refused
                };
                refused.as_ref().expect("initial guard").set(1);
                engine.stats.deadline_cut = true;
                engine.stats.refire_done = u64::from(woke);
                HyperResult::Stalled
            },
        );
        (answer, kept.refire_cut(), calls)
    }

    #[test]
    fn shallow_parent_timeout_returns_before_fallback_or_replay() {
        use HyperResult::{Sat, Stalled};
        for woke in [false, true] {
            assert_eq!(
                timed_out_attempt(true, true, woke, Sat),
                (Stalled, false, 1)
            );
        }
    }

    #[test]
    fn final_parent_timeout_survives_a_successful_replay() {
        use HyperResult::Sat;
        assert_eq!(timed_out_attempt(false, true, false, Sat), (Sat, true, 2));
        assert_eq!(timed_out_attempt(false, true, true, Sat), (Sat, true, 3));
    }

    #[test]
    fn path_timeout_alone_is_not_a_parent_cut() {
        use HyperResult::Sat;
        for shallow in [false, true] {
            assert_eq!(
                timed_out_attempt(shallow, false, false, Sat),
                (Sat, false, 2)
            );
        }
    }

    #[test]
    fn unsat_retry_discharges_the_parent_timeout() {
        use HyperResult::Unsat;
        assert_eq!(
            timed_out_attempt(false, true, true, Unsat),
            (Unsat, false, 2)
        );
    }

    #[test]
    fn refire_all_wakes_do_not_trigger_parent_replay() {
        let mut engine = HyperEngine::new(&[], ClassId::new(0));
        engine.stats.refire_done = 1;
        engine.refire_all = true;
        assert!(!engine.woke_parent_skip());
        engine.refire_all = false;
        assert!(engine.woke_parent_skip());
    }

    #[test]
    fn dprime_replay_restores_parent_rechecks() {
        let mut engine = HyperEngine::new(&[], ClassId::new(0));
        for steps in [0, 100] {
            let _ = engine.replay_root(&[ClassId::new(1)], 64, steps, None);
            assert!(!engine.skip_parent_rechecks);
        }
    }

    #[test]
    fn expired_deadline_keeps_fallback_sat_with_a_cut() {
        let engine = HyperEngine::new(&[], ClassId::new(0));
        let now = Instant::now();
        let (answer, kept) = engine.replay_after_wake(HyperResult::Sat, now, Some(now), || {
            panic!("a replay must not start past the hard deadline")
        });
        assert_eq!(answer, HyperResult::Sat);
        assert!(kept.refire_cut());
    }

    #[test]
    fn stalled_replay_keeps_fallback_sat_with_a_cut() {
        let engine = HyperEngine::new(&[], ClassId::new(0));
        let (answer, kept) =
            engine.replay_after_wake(HyperResult::Sat, Instant::now(), None, || {
                let mut replay = HyperEngine::new(&[], ClassId::new(1));
                replay.step_budget = Some(0);
                let result = replay.decide(64);
                assert_eq!(result, HyperResult::Stalled);
                (result, replay)
            });
        assert_eq!(answer, HyperResult::Sat);
        assert!(kept.refire_cut());
    }

    // 877_label without the contradiction. At 110 steps the skipped
    // generator wakes but cannot finish. Suppressing that wake yields Sat.
    #[test]
    fn sat_replay_after_a_stalled_fallback_reports_a_cut() {
        use horned_owl::io::ofn::reader::read;
        use horned_owl::model::RcStr;
        use horned_owl::ontology::set::SetOntology;

        let mut input = std::io::Cursor::new(include_str!(
            "../../owl-dl-cli/tests/fixtures/wedge_block_validation/877_label_ctl.ofn"
        ));
        let (ontology, _): (SetOntology<RcStr>, _) =
            read(&mut input, horned_owl::io::ParserConfiguration::default()).expect("parse");
        let internal = owl_dl_core::convert::convert_ontology(&ontology).expect("convert");
        let c = internal.vocabulary.class_id("http://ex/#C").expect("C");
        let clauses = owl_dl_core::clause::clausify(&internal);
        let build = || {
            let mut engine = HyperEngine::new(&clauses, c)
                .with_double_blocking()
                .with_incremental_fixpoint();
            engine.step_budget = Some(110);
            engine
        };
        let mut first = build();
        assert_eq!(first.decide(64), HyperResult::Stalled);
        assert!(first.woke_parent_skip());
        assert!(!first.refire_cut());
        assert_eq!(first.weaker_guards(), None);
        let (answer, engine) = HyperEngine::probe_with_fallback(build, 64, None, None);
        assert_eq!(answer, HyperResult::Sat);
        assert!(engine.refire_cut());
    }

    #[test]
    fn recheck_allowance_is_per_attempt() {
        let mut e = HyperEngine::new(&[], ClassId::new(0));
        for shared in [false, true] {
            e.refire_checks = REFIRE_CHECK_LIMIT;
            e.refire_cut = true;
            if shared {
                e.reset_for_decide(1, None);
            } else {
                assert_eq!(e.decide(1), HyperResult::Sat);
            }
            assert_eq!(e.refire_checks, 0);
            assert!(!e.refire_cut());
        }
    }

    #[test]
    fn rechecks_stop_at_their_own_limit() {
        let mut e = HyperEngine::new(&[], ClassId::new(0));
        e.refire_all = true;
        e.note_blocked_gen(HNode(0));
        e.refire_all = false;
        e.nn_guard = false;
        e.refire_checks = REFIRE_CHECK_LIMIT;
        assert_eq!(e.solve(0), HyperResult::Stalled);
        assert!(e.refire_cut());
        assert_eq!(e.refused_parent_scans, 0);
        assert_eq!(e.stats.refire_cap_stops, 1);
    }

    #[test]
    fn parent_constraints_recheck_cached_blocks_in_both_indexes() {
        let [seed, common, trigger, premise, filler] = [0, 1, 2, 3, 4].map(ClassId::new);
        let edge = Role::Inverse(RoleId::new(0));
        let broader = Role::Named(RoleId::new(1));
        let back = Role::Named(RoleId::new(2));
        let witness = Role::Named(RoleId::new(3));
        let counted = Role::Named(RoleId::new(4));
        for head in [
            Atom::AtMost(counted, None, 1, 1),
            Atom::Exists(witness, filler, 1),
            Atom::AtLeast(witness, Some(filler), 1, 1),
        ] {
            // The clause starts at the child. Its head is on the other
            // endpoint, reached by walking the generating edge backwards.
            let clauses = [DlClause {
                body: vec![
                    Atom::Role(broader.flip(), X, 1),
                    Atom::Class(trigger, X),
                    Atom::Class(premise, 1),
                ],
                head: vec![head],
            }];
            for split in 0..=1 {
                let (base, extra) = clauses.split_at(split);
                let mut roles = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(5);
                roles.add_signed_sub_role(edge, broader);
                roles.add_signed_sub_role(back, counted);
                roles.add_signed_sub_role(witness, counted);
                let hierarchy = roles.build();
                let mut engine = HyperEngine::new_with_prebuilt_extras(
                    base,
                    extra,
                    seed,
                    std::sync::Arc::new(build_clause_indexes(base, Some(&hierarchy))),
                    std::sync::Arc::new(build_disjoint_pairs(base)),
                    build_clause_index_delta(base.len(), extra, Some(&hierarchy)),
                )
                .with_sub_roles_keep_index(hierarchy)
                .with_double_blocking();
                engine.equal_parent_labels = true;
                engine.block_witness_on = true;
                let older = engine.new_node();
                let parent = engine.new_node();
                engine.set_parent(parent, HNode(0));
                engine.nodes[parent.index()].parent_role = Some(back.flip());
                let mut child_of = |p| {
                    let child = engine.new_node();
                    engine.set_parent(child, p);
                    engine.nodes[child.index()].parent_role = Some(edge);
                    if let Some(ix) = engine.block_index.as_mut() {
                        ix.entry(edge).or_default().push(child);
                    }
                    engine.add_label(child, common, DepSet::EMPTY);
                    child
                };
                let blocker = child_of(older);
                let child = child_of(parent);
                engine.add_label(blocker, trigger, DepSet::EMPTY);
                let maximum = matches!(head, Atom::AtMost(..));
                let owner = if maximum { older } else { parent };
                engine.nodes[owner.index()].at_most.push((counted, None, 1));
                assert!(engine.is_blocked(child), "missing parent premise");
                assert_eq!(engine.block_witness[child.index()], blocker.0);
                for node in [older, parent] {
                    engine.add_label(node, premise, DepSet::EMPTY);
                }
                // Each negative control must still block on this graph,
                // without spending a scan or expanding another generation.
                let accepts = |e: &mut HyperEngine<'_>| {
                    assert!(e.is_blocked(child), "{head:?}");
                    assert_eq!(e.refused_parent_scans, 0);
                    assert!(!e.saw_backwards_obligation);
                    assert_eq!(e.nodes.len(), 5);
                };
                engine.nodes[owner.index()].at_most.clear();
                accepts(&mut engine);
                if !maximum {
                    for bound in [
                        (counted, None, 2),
                        (counted, Some(filler), 1),
                        (back, None, 1),
                    ] {
                        engine.nodes[parent.index()].at_most.push(bound);
                        accepts(&mut engine);
                        engine.nodes[parent.index()].at_most.clear();
                    }
                }
                engine.nodes[owner.index()].at_most.push((counted, None, 1));
                if !maximum {
                    // A peer facing the same functional competition already
                    // has to satisfy the very same obligation.
                    engine.set_parent(older, HNode(0));
                    engine.nodes[older.index()].parent_role = Some(back.flip());
                    engine.nodes[older.index()].at_most.push((counted, None, 1));
                    accepts(&mut engine);
                    engine.nodes[older.index()].at_most.clear();
                }
                let mut supplied = engine.nodes[child.index()].clone();
                supplied.add(trigger, DepSet::EMPTY);
                assert!(
                    !engine.missing_parent_constraint(&supplied, &engine.nodes[blocker.index()])
                );
                let mut sibling = engine.nodes[blocker.index()].clone();
                sibling.parent = Some(parent);
                assert_eq!(engine.nodes[child.index()].distinct_parents(&sibling), None);
                assert!(!engine.missing_parent_constraint(&engine.nodes[child.index()], &sibling));
                assert!(
                    !engine.is_blocked(child),
                    "stale cached witness for {head:?}"
                );
                assert!(engine.saw_backwards_obligation);
                assert_eq!(engine.refused_parent_scans, 1, "one charge per failed scan");
                assert_eq!(engine.weaker_guards(), Some(BlockGuards::WithoutParentLast));
                // Compare the same graph with the retry policy. A fresh engine
                // would not inherit the guarded scan's negative memo.
                engine.block_memo = None;
                let hit = engine.parent_refused.take().expect("guarded probe");
                assert!(engine.is_blocked(child), "retry without parent obligations");
                engine.parent_refused = Some(hit);
                if maximum {
                    engine.nodes[parent.index()]
                        .at_most
                        .push((counted, None, 1));
                } else {
                    engine.add_label(HNode(0), filler, DepSet::EMPTY);
                }
                assert!(engine.is_blocked(child), "obligation met for {head:?}");
            }
        }
    }

    /// Two children, by default labelled alike, of parents on separate branches,
    /// and one rule that starts at a child: `trigger ⊓ ∃edge.(premise ⊓ second)`
    /// implies `head` at the parent.
    struct Obligation {
        head: Atom,
        /// The generating edge of both children.
        edge: Role,
        /// The parent's premises there; the other parent has both.
        home: Vec<ClassId>,
        /// Whether the children have the trigger already.
        triggered: bool,
        home_max: Vec<(Role, Option<ClassId>, u32)>,
        peer_max: Vec<(Role, Option<ClassId>, u32)>,
        /// Whether that parent has a predecessor, and what it is labelled.
        home_above: Option<Vec<ClassId>>,
        peer_above: Option<Vec<ClassId>>,
    }

    const OB_COMMON: ClassId = ClassId::new(1);
    const OB_TRIGGER: ClassId = ClassId::new(2);
    const OB_PREMISE: ClassId = ClassId::new(3);
    const OB_SECOND: ClassId = ClassId::new(4);
    const OB_FILLER: ClassId = ClassId::new(5);
    const OB_EDGE: Role = Role::Named(RoleId::new(0));
    const OB_UP: Role = Role::Named(RoleId::new(1));
    const OB_WITNESS: Role = Role::Named(RoleId::new(2));
    /// Covers the way up and the witness.
    const OB_COUNTED: Role = Role::Named(RoleId::new(3));
    const OB_OTHER: Role = Role::Named(RoleId::new(4));

    impl Obligation {
        fn new(head: Atom) -> Self {
            Self {
                head,
                edge: OB_EDGE,
                home: vec![OB_PREMISE, OB_SECOND],
                triggered: false,
                home_max: vec![],
                peer_max: vec![],
                home_above: Some(vec![]),
                peer_above: Some(vec![]),
            }
        }

        /// The maximum `<= 1 counted`, which only the other parent has.
        fn maximum() -> Self {
            let mut case = Self::new(Atom::AtMost(OB_COUNTED, None, 1, 1));
            case.peer_max.push((OB_COUNTED, None, 1));
            case
        }

        /// A witness that the parent's own `<= 1 counted` forces upwards.
        fn witness() -> Self {
            let mut case = Self::new(Atom::Exists(OB_WITNESS, OB_FILLER, 1));
            case.home_max.push((OB_COUNTED, None, 1));
            case
        }

        /// Whether the check refuses the block, and what it looked at. `more`
        /// rules come before the one above.
        fn check(&self, more: &[DlClause]) -> (bool, usize) {
            let mut clauses = more.to_vec();
            clauses.push(DlClause {
                body: vec![
                    Atom::Role(OB_EDGE.flip(), X, 1),
                    Atom::Class(OB_TRIGGER, X),
                    Atom::Class(OB_PREMISE, 1),
                    Atom::Class(OB_SECOND, 1),
                ],
                head: vec![self.head],
            });
            let mut roles = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(5);
            roles.add_signed_sub_role(OB_UP.flip(), OB_COUNTED);
            roles.add_signed_sub_role(OB_WITNESS, OB_COUNTED);
            let mut engine = HyperEngine::new(&clauses, ClassId::new(0))
                .with_sub_roles(roles.build())
                .with_double_blocking();
            engine.equal_parent_labels = true;
            let mut side = |above: &Option<Vec<ClassId>>, own: &[ClassId], max: &[_]| {
                let parent = engine.new_node();
                if let Some(labels) = above {
                    let source = engine.new_node();
                    engine.set_parent(parent, source);
                    engine.nodes[parent.index()].parent_role = Some(OB_UP);
                    for &c in labels {
                        engine.add_label(source, c, DepSet::EMPTY);
                    }
                }
                for &c in own {
                    engine.add_label(parent, c, DepSet::EMPTY);
                }
                engine.nodes[parent.index()].at_most.extend(max);
                let child = engine.new_node();
                engine.set_parent(child, parent);
                engine.nodes[child.index()].parent_role = Some(self.edge);
                engine.add_label(child, OB_COMMON, DepSet::EMPTY);
                if self.triggered {
                    engine.add_label(child, OB_TRIGGER, DepSet::EMPTY);
                }
                child
            };
            let both = [OB_PREMISE, OB_SECOND];
            let m = side(&self.peer_above, &both, &self.peer_max);
            let n = side(&self.home_above, &self.home, &self.home_max);
            GUARD_WORK.set(0);
            let owes = engine.owes_its_parent(n, m);
            assert_eq!(engine.parent_refusals(), usize::from(owes), "one each");
            (owes, GUARD_WORK.get())
        }

        fn refuses(&self) -> bool {
            self.check(&[]).0
        }
    }

    /// #839: which maxima refuse a block. Each case changes one thing.
    #[test]
    fn a_pending_maximum_refuses_only_where_it_can_matter() {
        let base = Obligation::maximum;
        assert!(base().refuses());
        let harmless = |what: &str, edit: fn(&mut Obligation)| {
            let mut case = base();
            edit(&mut case);
            assert!(!case.refuses(), "{what}");
        };
        harmless("no maximum at the other parent", |c| c.peer_max.clear());
        harmless("another maximum there", |c| {
            c.peer_max = vec![(OB_COUNTED, None, 2)];
        });
        harmless("the parent has it already", |c| {
            c.home_max = vec![(OB_COUNTED, None, 1)];
        });
        harmless("a premise is missing", |c| c.home = vec![OB_PREMISE]);
        harmless("the other one is missing", |c| c.home = vec![OB_SECOND]);
        harmless("the child has the trigger", |c| c.triggered = true);
        harmless("an unrelated edge", |c| c.edge = OB_OTHER);
        harmless("the edge the other way", |c| c.edge = OB_EDGE.flip());
        // Another maximum of its own does not help.
        let mut case = base();
        case.home_max = vec![(OB_COUNTED, None, 2)];
        assert!(case.refuses());
    }

    /// #839: which witnesses do. Each case changes one thing.
    #[test]
    fn a_pending_witness_refuses_only_where_it_is_forced_up() {
        let base = Obligation::witness;
        assert!(base().refuses());
        let mut case = base();
        case.head = Atom::AtLeast(OB_WITNESS, Some(OB_FILLER), 2, 1);
        assert!(case.refuses(), "a minimum is one or more witnesses");
        let harmless = |what: &str, edit: fn(&mut Obligation)| {
            let mut case = base();
            edit(&mut case);
            assert!(!case.refuses(), "{what}");
        };
        harmless("no maximum", |c| c.home_max.clear());
        harmless("room for two", |c| c.home_max = vec![(OB_COUNTED, None, 2)]);
        harmless("a qualified maximum", |c| {
            c.home_max = vec![(OB_COUNTED, Some(OB_FILLER), 1)];
        });
        harmless("the way up is not counted", |c| {
            c.home_max = vec![(OB_WITNESS, None, 1)];
        });
        harmless("the witness is not counted", |c| {
            c.head = Atom::Exists(OB_OTHER, OB_FILLER, 1);
        });
        harmless("no predecessor", |c| c.home_above = None);
        harmless("the predecessor has the class", |c| {
            c.home_above = Some(vec![OB_FILLER]);
        });
        harmless("a premise is missing", |c| c.home = vec![OB_PREMISE]);
        harmless("the child has the trigger", |c| c.triggered = true);
        harmless("an unrelated edge", |c| c.edge = OB_OTHER);
        harmless("the other parent is as constrained", |c| {
            c.peer_max.clone_from(&c.home_max);
        });
        // Not when its own predecessor has the class, which hides the merge.
        let mut case = base();
        case.peer_max.clone_from(&case.home_max);
        case.peer_above = Some(vec![OB_FILLER]);
        assert!(case.refuses());
        case.home_above = Some(vec![OB_FILLER]);
        assert!(!case.refuses(), "both predecessors have it");
    }

    /// #839: rules that cannot apply cost nothing, however many there are, and
    /// two children of one node need no check. Counts steps, not time.
    #[test]
    fn irrelevant_parent_obligations_cost_no_work() {
        let own = |i: u32| ClassId::new(100 + i);
        let rules = |head: fn(u32) -> Atom, premises: fn(u32) -> Vec<ClassId>| -> Vec<_> {
            (0..3000)
                .map(|i| {
                    let mut body =
                        vec![Atom::Role(OB_EDGE.flip(), X, 1), Atom::Class(OB_TRIGGER, X)];
                    body.extend(premises(i).into_iter().map(|c| Atom::Class(c, 1)));
                    DlClause {
                        body,
                        head: vec![head(i)],
                    }
                })
                .collect()
        };
        let maximum: fn(u32) -> Atom = |_| Atom::AtMost(OB_COUNTED, None, 1, 1);
        let witness: fn(u32) -> Atom = |_| Atom::Exists(OB_WITNESS, OB_FILLER, 1);
        // Relevant demands under 3,000 guards that hold nowhere, although each
        // rule also has a premise that does.
        let inactive = |i| vec![OB_PREMISE, ClassId::new(100 + i)];
        for (case, head) in [
            (Obligation::maximum(), maximum),
            (Obligation::witness(), witness),
        ] {
            let (refused, cost) = case.check(&rules(head, inactive));
            assert!(refused);
            assert!((1..20).contains(&cost), "{cost} steps");
        }
        // Applicable rules whose demand is not relevant are not looked at.
        let active = |_| vec![OB_PREMISE];
        let other_bound = rules(|i| Atom::AtMost(OB_COUNTED, None, 2 + i, 1), active);
        let (refused, cost) = Obligation::maximum().check(&other_bound);
        assert!(refused && cost < 20, "{cost} steps");
        let mut idle = Obligation::maximum();
        idle.peer_max.clear();
        // A maximum of its own that does not count the way up.
        idle.home_max.push((OB_WITNESS, None, 1));
        for head in [maximum, witness] {
            assert_eq!(idle.check(&rules(head, active)), (false, 0));
        }
        let mut same = Obligation::witness();
        same.peer_max.clone_from(&same.home_max);
        let fillers = rules(
            |i| Atom::Exists(OB_WITNESS, ClassId::new(100 + i), 1),
            active,
        );
        assert_eq!(same.check(&fillers), (false, 1), "one role");
        same.peer_above = Some(vec![own(7)]);
        let (refused, cost) = same.check(&fillers);
        assert!(refused && cost < 20, "{cost} steps");
        let mut engine = HyperEngine::new(&fillers, ClassId::new(0)).with_double_blocking();
        engine.equal_parent_labels = true;
        let child = chain(&mut engine, HNode(0), &[OB_EDGE; 2], OB_PREMISE);
        let parent = engine.nodes[child.index()].parent.expect("parent");
        let sibling = chain(&mut engine, parent, &[OB_EDGE], OB_PREMISE);
        GUARD_WORK.set(0);
        assert!(!engine.owes_its_parent(sibling, child));
        assert_eq!(GUARD_WORK.get(), 0);
    }

    /// C1, C2, C3 in a ring over `r`, each putting B two steps up, and B putting
    /// a maximum on its parent (`839_slow.ofn`). B arrives late, so the check
    /// refuses each new child until one is far enough down, and without a limit
    /// for ever. The unrelated classes keep the #808 limit off.
    fn obligation_ring_with_unrelated_clauses() -> Vec<DlClause> {
        let r = Role::Named(RoleId::new(0));
        let z = Role::Named(RoleId::new(1));
        let late = ClassId::new(3);
        let mut clauses = vec![DlClause {
            body: vec![Atom::Role(r, X, 1), Atom::Class(late, 1)],
            head: vec![Atom::AtMost(z, None, 1, X)],
        }];
        for i in 0..3 {
            let here = ClassId::new(i);
            clauses.push(DlClause {
                body: vec![Atom::Class(here, X)],
                head: vec![Atom::Exists(r, ClassId::new((i + 1) % 3), X)],
            });
            clauses.push(DlClause {
                body: vec![
                    Atom::Role(r, X, 1),
                    Atom::Role(r, 1, 2),
                    Atom::Class(here, 2),
                ],
                head: vec![Atom::Class(late, X)],
            });
        }
        clauses.extend((0..40_000).map(|i| DlClause {
            body: vec![Atom::Class(ClassId::new(4 + i), X)],
            head: vec![Atom::Class(ClassId::new(5 + i), X)],
        }));
        clauses
    }

    /// #839: parent refusals must stall the attempt while the #808 limit is
    /// still off, and the retry must then answer. The step budget only makes the
    /// test end if the limit is lost.
    #[test]
    fn parent_refusals_are_limited_below_the_clause_count() {
        let clauses = obligation_ring_with_unrelated_clauses();
        let build = || {
            let mut engine = HyperEngine::new(&clauses, ClassId::new(0))
                .with_double_blocking()
                .with_incremental_fixpoint();
            engine.equal_parent_labels = true;
            engine.step_budget = Some(3_000);
            engine
        };
        let mut engine = build();
        assert_eq!(engine.decide(64), HyperResult::Stalled);
        assert!(engine.nodes.len() < engine.num_clauses(), "#808 is off");
        let refusals = engine.parent_refusals();
        assert!(
            (PARENT_REFUSAL_LIMIT..2 * PARENT_REFUSAL_LIMIT).contains(&refusals),
            "{refusals} parent refusals"
        );
        assert_eq!(engine.path_refusals(), 0);
        assert_eq!(engine.weaker_guards(), Some(BlockGuards::WithoutParentLast));
        let (verdict, engine) = HyperEngine::probe_with_fallback(build, 64, None, None);
        assert_eq!(verdict, HyperResult::Sat);
        assert!(engine.parent_refused.is_none(), "answered without it");
        assert!(engine.path_refused.is_some(), "but with the path check");
    }

    /// #839: a refused pair counts again only if the blocked node has gained
    /// nothing. A finite expansion under many candidates must not reach the limit
    /// by rescanning them after each step.
    #[test]
    fn a_parent_refusal_after_progress_is_not_counted_again() {
        let role = Role::Named(RoleId::new(0));
        let counted = Role::Named(RoleId::new(1));
        let (common, end) = (ClassId::new(1), ClassId::new(2));
        let clauses = [DlClause {
            body: vec![Atom::Role(role, X, 1), Atom::Class(end, 1)],
            head: vec![Atom::AtMost(counted, None, 1, X)],
        }];
        let mut engine = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
        engine.equal_parent_labels = true;
        for _ in 0..10 {
            let older = chain(&mut engine, HNode(0), &[role; 2], common);
            for class in 10..20 {
                engine.add_label(older, ClassId::new(class), DepSet::EMPTY);
            }
            let above = engine.nodes[older.index()].parent.expect("parent");
            engine.nodes[above.index()].at_most.push((counted, None, 1));
        }
        let start = engine.new_node();
        let child = chain(&mut engine, start, &[role; 2], common);
        for class in 10..20 {
            assert!(!engine.is_blocked(child));
            assert_eq!(engine.parent_refusals(), 10, "progress before {class}");
            engine.add_label(child, ClassId::new(class), DepSet::EMPTY);
        }
        for counted in [10, 20] {
            assert!(!engine.is_blocked(child));
            assert_eq!(engine.parent_refusals(), counted, "no progress");
            engine.block_memo = None;
        }
        engine.reset_guard_refusals();
        engine.add_label(child, ClassId::new(20), DepSet::EMPTY);
        for older in 0..engine.nodes.len() {
            if engine.nodes[older].labels.len() > 10 && older != child.index() {
                let older = HNode(u32::try_from(older).expect("small"));
                engine.add_label(older, ClassId::new(20), DepSet::EMPTY);
            }
        }
        assert!(!engine.is_blocked(child));
        assert_eq!(engine.parent_refusals(), 10, "a new attempt starts afresh");
    }

    /// #839: the history of refused pairs follows the graph through a restore, and
    /// the count does not. A node cut back to fewer classes makes progress again
    /// when it grows, and one that reuses the number of a removed node starts afresh.
    #[test]
    fn a_restore_takes_back_the_history_of_parent_refusals() {
        let role = Role::Named(RoleId::new(0));
        let counted = Role::Named(RoleId::new(1));
        let (common, end) = (ClassId::new(1), ClassId::new(2));
        let clauses = [DlClause {
            body: vec![Atom::Role(role, X, 1), Atom::Class(end, 1)],
            head: vec![Atom::AtMost(counted, None, 1, X)],
        }];
        let grow = |engine: &mut HyperEngine<'_>, n: HNode, classes: std::ops::Range<u32>| {
            for class in classes {
                engine.add_label(n, ClassId::new(class), DepSet::EMPTY);
            }
        };
        let older = |engine: &mut HyperEngine<'_>| {
            let older = chain(engine, HNode(0), &[role; 2], common);
            grow(engine, older, 10..20);
            let above = engine.nodes[older.index()].parent.expect("parent");
            engine.nodes[above.index()].at_most.push((counted, None, 1));
            older
        };
        // The refusals counted by one more scan of `n`.
        let scan = |engine: &mut HyperEngine<'_>, n: HNode| {
            engine.block_memo = None;
            let before = engine.parent_refusals();
            assert!(!engine.is_blocked(n));
            engine.parent_refusals() - before
        };
        // Whether the pair was refused before the branch too.
        for before in [false, true] {
            let mut engine = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
            engine.equal_parent_labels = true;
            older(&mut engine);
            let start = engine.new_node();
            let child = chain(&mut engine, start, &[role; 2], common);
            if before {
                assert_eq!(scan(&mut engine, child), 1);
            }
            let outer = engine.save();
            let inner = engine.save();
            grow(&mut engine, child, 10..14);
            assert_eq!(scan(&mut engine, child), usize::from(!before));
            // A node of the branch. Its classes differ from the child's, which would
            // otherwise block it.
            let removed = chain(&mut engine, start, &[role; 2], common);
            grow(&mut engine, removed, 14..18);
            assert_eq!(scan(&mut engine, removed), 1);
            // A blocker of the branch, older than a child of the branch.
            older(&mut engine);
            let last = chain(&mut engine, start, &[role; 2], common);
            grow(&mut engine, last, 18..19);
            assert_eq!(scan(&mut engine, last), 2);
            let count = engine.parent_refusals();
            for saved in [inner, outer] {
                engine.restore(saved);
                assert_eq!(engine.parent_refusals(), count, "the count stays");
                let history = &engine.parent_refused_at.get_mut().classes;
                let len = engine.nodes.len();
                assert_eq!(history.len(), 1, "{history:?}");
                for ((n, m), classes) in history {
                    assert!(n.index() < len && m.index() < len);
                    assert!(*classes <= engine.nodes[n.index()].labels.len());
                }
            }
            grow(&mut engine, child, 10..11);
            assert_eq!(scan(&mut engine, child), 0, "progress in another branch");
            assert_eq!(scan(&mut engine, child), 1, "none since");
            // The same number, more classes than the removed node had.
            let again = chain(&mut engine, start, &[role; 2], common);
            assert_eq!(again, removed);
            grow(&mut engine, again, 10..18);
            assert_eq!(scan(&mut engine, again), 1, "a new node");
        }
        // A mark from before a new attempt must not keep its entries.
        let mut engine = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
        engine.equal_parent_labels = true;
        older(&mut engine);
        let start = engine.new_node();
        let child = chain(&mut engine, start, &[role; 2], common);
        assert_eq!(scan(&mut engine, child), 1);
        let saved = engine.save();
        engine.reset_guard_refusals();
        let removed = chain(&mut engine, start, &[role; 2], common);
        grow(&mut engine, removed, 14..15);
        assert_eq!(scan(&mut engine, removed), 1);
        engine.restore(saved);
        assert!(engine.parent_refused_at.get_mut().classes.is_empty());
        // A scan only meets older blockers, so a removed one never blocks a node that
        // stays; the history does not rely on it.
        let mut history = RefusalHistory::default();
        let mark = history.mark();
        history.note((HNode(1), HNode(2)), 3);
        history.undo_to(mark, |n| (n.index() < 2).then_some(3));
        assert!(history.classes.is_empty() && history.log.is_empty());
    }

    /// #839: the next stage follows from the refusals of the base and of the probe
    /// on it together, not from the weaker of two choices.
    #[test]
    fn refusals_of_base_and_probe_choose_one_stage() {
        use BlockGuards::{All, JointOnly, Neither, WithoutParentLast, WithoutPath};
        let refusals = |path, parent, joint| GuardRefusals {
            path,
            parent,
            joint,
        };
        for (base, probe, next) in [
            // One refused in each: both may hold a proof.
            (refusals(0, 10, false), refusals(100, 0, false), WithoutPath),
            // Different preferences: the more frequent of the sums goes.
            (refusals(1, 10, false), refusals(100, 1, false), WithoutPath),
            (
                refusals(0, 10, true),
                refusals(0, 0, false),
                WithoutParentLast,
            ),
            (refusals(0, 0, true), refusals(0, 0, false), Neither),
        ] {
            assert_eq!(All.weaker(probe.on(base)), Some(next));
            assert_eq!(All.weaker(base.on(probe)), Some(next));
        }
        let both = refusals(1, 1, true);
        assert_eq!(WithoutParentLast.weaker(both), Some(JointOnly));
    }

    /// #839: 200,000 rules that demand a witness on a role of their own each. A
    /// linear search for the role takes minutes here.
    #[test]
    fn many_witness_roles_are_indexed_once_each() {
        let edge = Role::Named(RoleId::new(0));
        let mut index = ParentObligations::default();
        let rule = |i: u32| DlClause {
            body: vec![Atom::Role(edge, 1, X), Atom::Class(ClassId::new(i), X)],
            head: vec![Atom::Exists(
                Role::Named(RoleId::new(i)),
                ClassId::new(i),
                1,
            )],
        };
        let n = 200_000;
        for i in (0..n).chain(0..3) {
            index.insert(edge, i as usize, &rule(i));
        }
        let by_role = &index.witnesses[&edge];
        assert_eq!(by_role.rules.len(), n as usize);
        for (role, rules) in &by_role.rules[..5] {
            let twice = role.role_id().index() < 3;
            assert_eq!(rules.all.free.len(), if twice { 2 } else { 1 });
        }
    }

    /// #839: a cached witness that the labels or the path check already rule out
    /// is no parent refusal, and neither debug scan records one.
    #[test]
    fn parent_refusals_count_checks_that_decide() {
        let [seed, common, guard, end, extra] = [0, 1, 2, 3, 4].map(ClassId::new);
        let role = Role::Named(RoleId::new(0));
        let counted = Role::Named(RoleId::new(1));
        let clauses = [
            guarded_denial(&[guard], role, 2, end),
            DlClause {
                body: vec![Atom::Role(role, X, 1), Atom::Class(end, 1)],
                head: vec![Atom::AtMost(counted, None, 1, X)],
            },
        ];
        // What to add, then: expected parent refusals.
        for (label, path, expect) in [(false, false, 2), (true, false, 0), (false, true, 0)] {
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            engine.block_witness_on = true;
            let other = engine.new_node();
            let blocker = chain(&mut engine, HNode(0), &[role; 2], common);
            let child = chain(&mut engine, other, &[role; 2], common);
            assert!(engine.is_blocked(child));
            assert_eq!(engine.block_witness[child.index()], blocker.0);
            let above = engine.nodes[blocker.index()].parent.expect("parent");
            engine.nodes[above.index()].at_most.push((counted, None, 1));
            if label {
                engine.add_label(child, extra, DepSet::EMPTY);
            }
            if path {
                engine.add_label(other, guard, DepSet::EMPTY);
            }
            engine.block_memo = None;
            assert!(!engine.is_blocked(child));
            assert_eq!(engine.parent_refusals(), expect, "{label} {path}");
            assert_eq!(engine.refused_parent_scans, usize::from(!label));
        }
    }

    #[test]
    fn joint_reader_excludes_the_arm_that_only_constrains_itself() {
        let source = Role::Named(RoleId::new(0));
        let target = Role::Named(RoleId::new(1));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(source, X, 1),
                Atom::Class(ClassId::new(1), 1),
                Atom::Role(target, X, 2),
                Atom::Class(ClassId::new(2), 2),
            ],
            head: vec![Atom::Class(ClassId::new(3), 2)],
        }];
        let base = build_clause_indexes(&clauses, None);
        let delta = build_clause_index_delta(0, &clauses, None);
        for readers in [&base.joint_readers, &delta.joint_readers] {
            assert_eq!(
                readers[&source].as_slice(),
                &[JointReader {
                    ci: 0,
                    centre: X,
                    arm: 1
                }]
            );
            assert!(!readers.contains_key(&target));
        }
    }

    // R⁻(x,p), G(p), U(p,y), A(y) → Z(x). Only the second parent
    // has an incoming R⁻. Vary one local test at a time.
    fn return_is_blocked(centre_matches: bool, child_matches: bool) -> bool {
        let [seed, common, guard, premise, conclusion] = [0, 1, 2, 3, 4].map(ClassId::new);
        let [back, trigger, unrelated] = [0, 1, 2].map(|i| Role::Named(RoleId::new(i)));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(back.flip(), X, 1),
                Atom::Class(guard, 1),
                Atom::Role(trigger, 1, 2),
                Atom::Class(premise, 2),
            ],
            head: vec![Atom::Class(conclusion, X)],
        }];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        let mut path = |incoming, labelled| {
            let parent = chain(&mut engine, HNode(0), &[incoming], common);
            if centre_matches {
                engine.add_label(parent, guard, DepSet::EMPTY);
            }
            let child = chain(&mut engine, parent, &[trigger], common);
            if labelled {
                engine.add_label(child, premise, DepSet::EMPTY);
            }
            child
        };
        path(unrelated, true);
        let child = path(back.flip(), child_matches);
        engine.is_blocked(child)
    }

    #[test]
    fn joint_return_requires_the_centre_class() {
        assert!(return_is_blocked(false, false));
        assert!(!return_is_blocked(true, false));
    }

    #[test]
    fn joint_return_allows_a_child_already_satisfying_the_leaf_test() {
        assert!(return_is_blocked(true, true));
        assert!(!return_is_blocked(true, false));
    }

    /// The child holds the arm's classes: A(y), U⁻(y,p), R(p,z) → Z(z).
    /// The cut edge U⁻ leaves the arm but is no continuation. An edge from
    /// the root into the arm is one. A choice stays open at a blocked root.
    #[test]
    fn a_labelled_child_can_owe_a_continuation_or_a_choice() {
        let [seed, common, premise, conclusion, other] = [0, 1, 2, 3, 4].map(ClassId::new);
        let [back, trigger, below, unrelated] = [0, 1, 2, 3].map(|i| Role::Named(RoleId::new(i)));
        for (continued, choice, blocked) in [
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            // With a continuation the root is one edge below the arm.
            let arm = Var::from(continued);
            let (centre, target) = (arm + 1, arm + 2);
            let mut body = vec![
                Atom::Class(premise, arm),
                Atom::Role(trigger.flip(), arm, centre),
                Atom::Role(back, centre, target),
            ];
            if continued {
                body.push(Atom::Role(below.flip(), X, arm));
            }
            let mut head = vec![Atom::Class(conclusion, target)];
            if choice {
                head.push(Atom::Class(other, target));
            }
            let clauses = [DlClause { body, head }];
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            for (incoming, expected) in [(unrelated, None), (back.flip(), Some(blocked))] {
                let child = chain(&mut engine, HNode(0), &[incoming, trigger], common);
                engine.add_label(child, premise, DepSet::EMPTY);
                if let Some(blocked) = expected {
                    assert_eq!(engine.is_blocked(child), blocked, "{continued} {choice}");
                }
            }
        }
    }

    #[test]
    fn witness_rooted_return_indexes_the_reversed_signed_trigger() {
        let [trigger, sub, back] = [0, 1, 2].map(|i| Role::Named(RoleId::new(i)));
        let mut roles = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(3);
        roles.add_signed_sub_role(sub.flip(), trigger);
        let hierarchy = roles.build();
        let clauses = [DlClause {
            body: vec![
                Atom::Class(ClassId::new(1), X),
                Atom::Role(trigger.flip(), X, 1),
                Atom::Role(back, 1, 2),
            ],
            head: vec![Atom::Class(ClassId::new(2), 2)],
        }];
        let base = build_clause_indexes(&clauses, Some(&hierarchy));
        let delta = build_clause_index_delta(0, &clauses, Some(&hierarchy));
        for readers in [&base.joint_readers, &delta.joint_readers] {
            assert_eq!(
                readers[&sub.flip()].as_slice(),
                &[JointReader {
                    ci: 0,
                    centre: 1,
                    arm: X
                }]
            );
            assert!(!readers.contains_key(&sub));
        }
    }

    #[test]
    fn joint_return_compares_the_targets_even_when_both_edges_match() {
        let [seed, common, premise, conclusion, extra] = [0, 1, 2, 3, 4].map(ClassId::new);
        let [back, trigger] = [0, 1].map(|i| Role::Named(RoleId::new(i)));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(trigger, X, 1),
                Atom::Class(premise, 1),
                Atom::Role(back, X, 2),
            ],
            head: vec![Atom::Class(conclusion, 2)],
        }];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        let source = engine.new_node();
        let path = [back.flip(), trigger];
        chain(&mut engine, HNode(0), &path, common);
        let child = chain(&mut engine, source, &path, common);
        assert!(engine.is_blocked(child));
        let saved = engine.save();
        engine.add_label(source, extra, DepSet::EMPTY);
        assert!(!engine.is_blocked(child));
        engine.add_label(source, conclusion, DepSet::EMPTY);
        assert!(engine.is_blocked(child));
        engine.restore(saved);
        assert!(engine.is_blocked(child));
    }

    #[test]
    fn nested_return_from_target_checks_the_actual_predecessor() {
        let [seed, common, premise, conclusion] = [0, 1, 2, 3].map(ClassId::new);
        let [back, trigger, onward, unrelated] = [0, 1, 2, 3].map(|i| Role::Named(RoleId::new(i)));
        let clauses = [DlClause {
            body: vec![
                Atom::Class(seed, X),
                Atom::Role(back.flip(), X, 1),
                Atom::Class(common, 1),
                Atom::Role(trigger, 1, 2),
                Atom::Role(onward, 2, 3),
                Atom::Class(premise, 3),
            ],
            head: vec![Atom::Class(conclusion, X)],
        }];
        for (incoming, blocked) in [(back, true), (back.flip(), false)] {
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            chain(&mut engine, HNode(0), &[unrelated, trigger], common);
            let source = engine.new_node();
            let child = chain(&mut engine, source, &[incoming, trigger], common);
            assert!(engine.is_blocked(child), "X lacks the premise");
            let saved = engine.save();
            engine.add_label(source, seed, DepSet::EMPTY);
            assert_eq!(engine.is_blocked(child), blocked, "{incoming:?}");
            engine.restore(saved);
            assert!(engine.is_blocked(child), "restore removes the premise");
        }
    }

    #[test]
    fn nested_return_indexes_effects_outside_the_trigger_subtree() {
        let [u, w, r, h] = [0, 1, 2, 3].map(|i| Role::Named(RoleId::new(i)));
        let label = ClassId::new(1);
        for head in [
            vec![Atom::Class(label, X)],
            vec![Atom::Class(label, 2), Atom::Class(label, 4)],
            vec![Atom::AtMost(r, None, 2, 4)],
            vec![],
        ] {
            let clauses = [DlClause {
                body: vec![
                    Atom::Role(w, 1, 2),
                    Atom::Class(label, 2),
                    Atom::Role(u, X, 1),
                    Atom::Role(r, X, 3),
                    Atom::Role(h, 3, 4),
                ],
                head,
            }];
            let base = build_clause_indexes(&clauses, None);
            let delta = build_clause_index_delta(0, &clauses, None);
            for readers in [&base.joint_readers, &delta.joint_readers] {
                assert!(readers.contains_key(&u), "{clauses:?}");
                assert!(!readers.contains_key(&r));
            }
        }
    }

    #[test]
    fn nested_joint_reader_only_reads_back_from_x() {
        let [seed, common, premise, conclusion] = [0, 1, 2, 3].map(ClassId::new);
        let [trigger, back, onward, unrelated] = [0, 1, 2, 3].map(|i| Role::Named(RoleId::new(i)));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(trigger, X, 1),
                Atom::Class(premise, 1),
                Atom::Role(back, X, 2),
                Atom::Role(onward, 2, 3),
            ],
            head: vec![Atom::Class(conclusion, 3)],
        }];
        // Only back(X, 2) can read the incoming edge at X. A match for
        // onward(2, 3) there says nothing about the path starting at X.
        for (incoming, blocked) in [(onward.flip(), true), (back.flip(), false)] {
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            chain(&mut engine, HNode(0), &[unrelated, trigger], common);
            let child = chain(&mut engine, HNode(0), &[incoming, trigger], common);
            assert_eq!(engine.is_blocked(child), blocked, "{incoming:?}");
        }
    }

    #[test]
    fn joint_reader_rechecks_cached_pairs_on_signed_subroles() {
        let [seed, common, guard, qualifier] = [0, 1, 2, 3].map(ClassId::new);
        let edge = Role::Inverse(RoleId::new(0));
        let broader = Role::Named(RoleId::new(1));
        let back = Role::Named(RoleId::new(2));
        let clauses = [DlClause {
            body: vec![
                Atom::Role(back, X, 1),
                Atom::Class(guard, 1),
                Atom::Role(broader, X, 2),
                Atom::Class(qualifier, 2),
            ],
            head: vec![],
        }];
        for split in 0..=1 {
            let (base, extra) = clauses.split_at(split);
            let mut roles = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(3);
            roles.add_signed_sub_role(edge, broader);
            let hierarchy = roles.build();
            let mut engine = HyperEngine::new_with_prebuilt_extras(
                base,
                extra,
                seed,
                std::sync::Arc::new(build_clause_indexes(base, Some(&hierarchy))),
                std::sync::Arc::new(build_disjoint_pairs(base)),
                build_clause_index_delta(base.len(), extra, Some(&hierarchy)),
            )
            .with_sub_roles_keep_index(hierarchy)
            .with_double_blocking();
            engine.equal_parent_labels = true;
            engine.block_witness_on = true;
            let source = engine.new_node();
            let mut path = |root| {
                let mut parent = root;
                for role in [back.flip(), edge] {
                    let child = engine.new_node();
                    engine.set_parent(child, parent);
                    engine.nodes[child.index()].parent_role = Some(role);
                    if let Some(ix) = engine.block_index.as_mut() {
                        ix.entry(role).or_default().push(child);
                    }
                    engine.add_label(child, common, DepSet::EMPTY);
                    parent = child;
                }
                parent
            };
            let blocker = path(HNode(0));
            let child = path(source);
            assert!(engine.is_blocked(child));
            assert_eq!(engine.block_witness[child.index()], blocker.0);
            engine.add_label(source, guard, DepSet::EMPTY);
            assert!(!engine.is_blocked(child), "only one incoming arm matches");
            engine.add_label(HNode(0), guard, DepSet::EMPTY);
            assert!(engine.is_blocked(child), "matching contexts");
            let parent = engine.nodes[child.index()].parent.expect("generated child");
            engine.nodes[parent.index()]
                .at_most
                .push((broader.flip(), Some(qualifier), 1));
            assert!(engine.is_blocked(child), "wrong polarity");
            engine.nodes[parent.index()]
                .at_most
                .push((broader, Some(qualifier), 1));
            assert!(
                !engine.is_blocked(child),
                "new maximum invalidates the witness"
            );
        }
    }

    /// #754: isolate parent equality from generation order. A surplus
    /// label only matters if its return rule reads the generating role.
    #[test]
    fn scoped_parent_guard_distinguishes_unrelated_roles_and_equal_children() {
        let edge = Role::Named(RoleId::new(0));
        let unrelated = Role::Named(RoleId::new(1));
        let [seed, common, trigger, delivered] = [0, 1, 2, 3].map(ClassId::new);
        let clauses = [DlClause {
            body: vec![Atom::Role(unrelated, X, 1), Atom::Class(trigger, 1)],
            head: vec![Atom::Class(delivered, X)],
        }];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        engine.equal_parent_labels = true;
        let older = engine.new_node();
        engine.add_label(older, seed, DepSet::EMPTY);
        engine.add_label(older, delivered, DepSet::EMPTY);
        let mut child_of = |parent| {
            let node = engine.new_node();
            engine.set_parent(node, parent);
            engine.nodes[node.index()].parent_role = Some(edge);
            if let Some(ix) = engine.block_index.as_mut() {
                ix.entry(edge).or_default().push(node);
            }
            engine.add_label(node, common, DepSet::EMPTY);
            node
        };
        let blocker = child_of(older);
        let child = child_of(HNode(0));
        engine.add_label(blocker, trigger, DepSet::EMPTY);
        assert!(engine.is_blocked(child), "unrelated role cannot deliver");
        engine.add_label(child, trigger, DepSet::EMPTY);
        assert!(
            !engine.is_blocked(child),
            "equal children require equal parents"
        );
        engine.add_label(HNode(0), delivered, DepSet::EMPTY);
        assert!(engine.is_blocked(child), "both pairs now match");
    }

    /// Exercise the blocking decision itself. A wrong rejection can
    /// leave the final ontology answer unchanged and still cost a search.
    #[test]
    fn scoped_returns_respect_alternatives_and_inverse_limits_across_indexes() {
        let [seed, trigger, dst, alt] = [0, 1, 2, 3].map(ClassId::new);
        let edge = Role::Named(RoleId::new(0));
        let rejects_on = |role, base: &[DlClause], extra: &[DlClause], parent: &[ClassId]| {
            let e = HyperEngine::new_with_prebuilt_extras(
                base,
                extra,
                seed,
                std::sync::Arc::new(build_clause_indexes(base, None)),
                std::sync::Arc::new(build_disjoint_pairs(base)),
                build_clause_index_delta(base.len(), extra, None),
            );
            let mut roles = owl_dl_core::role_hierarchy::RoleHierarchyBuilder::with_roles(4);
            roles.add_sub_role(RoleId::new(0), RoleId::new(2));
            roles.add_sub_role(RoleId::new(1), RoleId::new(2));
            let mut e = e.with_sub_roles_keep_index(roles.build());
            e.equal_parent_labels = true;
            let child = e.new_node();
            let blocker = e.new_node();
            e.nodes[child.index()].parent_role = Some(role);
            e.add_label(blocker, trigger, DepSet::EMPTY);
            let mut obligation = false;
            let mut refused = false;
            let allowed = e.parent_labels_match(
                child,
                blocker,
                parent,
                &[seed, dst, alt],
                &mut obligation,
                &mut refused,
            );
            assert!(
                !refused,
                "a surplus label must not count as an equal-child refusal"
            );
            assert_eq!(obligation, !allowed);
            obligation
        };
        let rejects = |base: &[DlClause], extra: &[DlClause], parent: &[ClassId]| {
            rejects_on(edge, base, extra, parent)
        };
        let choice = [DlClause {
            body: vec![Atom::Role(edge, X, 1), Atom::Class(trigger, 1)],
            head: vec![Atom::Class(dst, X), Atom::Class(alt, X)],
        }];
        assert!(rejects(&[], &choice, &[seed]));
        assert!(rejects(&choice, &[], &[seed]));
        assert!(!rejects(&[], &choice, &[seed, alt]));
        assert!(!rejects(&choice, &[], &[seed, dst]));

        // The surplus trigger is the second class atom, after the parent premise.
        let mut second = choice;
        second[0].body.insert(0, Atom::Class(seed, X));
        assert!(rejects(&second, &[], &[seed]));
        assert!(rejects(&[], &second, &[seed]));

        let unary = |head| {
            [DlClause {
                body: vec![Atom::Class(trigger, X)],
                head: vec![head],
            }]
        };
        let witness = unary(Atom::Exists(edge.flip(), dst, X));
        let bound = unary(Atom::AtMost(edge.flip(), None, 1, X));
        let sibling = unary(Atom::Exists(Role::Inverse(RoleId::new(1)), dst, X));
        let shared = unary(Atom::AtMost(Role::Inverse(RoleId::new(2)), None, 1, X));
        assert!(rejects(&sibling, &shared, &[seed]));
        // The witness still counts toward role 2's bound, but the reverse
        // of a generating edge on role 3 does not.
        let outside = Role::Named(RoleId::new(3));
        assert!(!rejects_on(outside, &sibling, &shared, &[seed]));
        assert!(!rejects(&sibling, &bound, &[seed]));
        let unrelated = unary(Atom::Exists(Role::Inverse(RoleId::new(3)), dst, X));
        assert!(!rejects(&unrelated, &shared, &[seed]));
        assert!(rejects(&witness, &bound, &[seed]));
        assert!(rejects(&bound, &witness, &[seed]));
        assert!(!rejects(&witness, &bound, &[seed, dst]));
        assert!(!rejects(
            &unary(Atom::Exists(edge, dst, X)),
            &bound,
            &[seed]
        ));
        for limit in [
            Atom::AtMost(edge, None, 1, X),
            Atom::AtMost(edge.flip(), Some(alt), 1, X),
            Atom::AtMost(edge.flip(), None, 2, X),
        ] {
            assert!(!rejects(&witness, &unary(limit), &[seed]));
        }
    }

    /// #661 / #754: the copy gets the blocker's child labels but keeps
    /// its own parent. A surplus on the older parent cannot meet a premise.
    #[test]
    fn conjunctive_return_checks_both_endpoints_and_the_signed_role() {
        let role = Role::Named(RoleId::new(0));
        let [seed, trigger, other, guard, dst] = [0, 1, 2, 3, 4].map(ClassId::new);
        let clauses = [DlClause {
            body: vec![
                Atom::Class(guard, X),
                Atom::Class(other, 1),
                Atom::Role(role, X, 1),
                Atom::Class(trigger, 1),
            ],
            head: vec![Atom::Class(dst, X)],
        }];
        let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
        let blocker = engine.new_node();
        let check = |e: &HyperEngine<'_>, edge, parent: &[ClassId]| {
            e.may_deliver_parent_label(
                0,
                edge,
                trigger,
                &e.nodes[blocker.index()],
                parent,
                &[guard, dst],
            )
        };
        engine.add_label(blocker, trigger, DepSet::EMPTY);
        assert!(!check(&engine, role, &[guard]));
        engine.add_label(blocker, other, DepSet::EMPTY);
        assert!(!check(&engine, role, &[]));
        assert!(!check(&engine, role.flip(), &[guard]));
        assert!(check(&engine, role, &[guard]));
        assert!(!check(&engine, role, &[guard, dst]));
    }

    /// #754: growing the child consumes a backwards trigger, then consumes
    /// the last surplus label. Both the negative memo and the positive
    /// witness must agree with the scan across these transitions.
    #[test]
    fn scoped_parent_guard_rechecks_after_child_growth() {
        let role = Role::Named(RoleId::new(0));
        let [seed, common, trigger, spare, delivered] = [0, 1, 2, 3, 4].map(ClassId::new);
        for body in [
            vec![Atom::Role(role, X, 1), Atom::Class(trigger, 1)],
            vec![Atom::Class(trigger, X), Atom::Role(role.flip(), X, 1)],
        ] {
            let target = if matches!(body[0], Atom::Role(..)) {
                X
            } else {
                1
            };
            let clauses = [DlClause {
                body,
                head: vec![Atom::Class(delivered, target)],
            }];
            let mut engine = HyperEngine::new(&clauses, seed).with_double_blocking();
            engine.equal_parent_labels = true;
            let older_parent = engine.new_node();
            engine.add_label(older_parent, seed, DepSet::EMPTY);
            engine.add_label(older_parent, delivered, DepSet::EMPTY);
            let mut make_child = |parent| {
                let child = engine.new_node();
                engine.set_parent(child, parent);
                engine.nodes[child.index()].parent_role = Some(role);
                if let Some(ix) = engine.block_index.as_mut() {
                    ix.entry(role).or_default().push(child);
                }
                engine.add_label(child, common, DepSet::EMPTY);
                child
            };
            let blocker = make_child(older_parent);
            let child = make_child(HNode(0));
            engine.add_label(blocker, trigger, DepSet::EMPTY);
            engine.add_label(blocker, spare, DepSet::EMPTY);
            assert!(!engine.is_blocked(child));
            assert!(!engine.is_blocked(child));
            assert_eq!(engine.stats.block_memo_hits, 1);
            engine.add_label(child, trigger, DepSet::EMPTY);
            assert!(
                engine.is_blocked(child),
                "only an unrelated surplus remains"
            );
            assert!(engine.is_blocked(child));
            assert_eq!(engine.stats.block_witness_hits, 1);
            assert!(engine.still_blocked_for_ranking(child, &mut Vec::new()));
            engine.add_label(child, spare, DepSet::EMPTY);
            assert!(!engine.still_blocked_for_ranking(child, &mut Vec::new()));
            assert!(
                !engine.is_blocked(child),
                "equal children require equal parents"
            );
            assert_eq!(engine.has_non_equality_block(None), Some(false));
            assert_eq!(engine.needs_consistency_recheck(None), Some(true));
            assert!(
                !engine.is_blocked(child),
                "the recheck must not permit generation to block"
            );
            engine.add_label(HNode(0), delivered, DepSet::EMPTY);
            assert!(engine.is_blocked(child), "equal parents allow the block");
            // With both pairs now equal, only the history can trigger a check.
            assert_eq!(engine.scan_non_equality::<true>(None), Some(false));
            assert_eq!(engine.needs_consistency_recheck(None), Some(true));
            assert_eq!(engine.decide(8), HyperResult::Sat);
            assert_eq!(engine.needs_consistency_recheck(None), Some(false));
        }
    }

    /// B3 across a restore: "not blocked" in a branch does not survive going back
    /// to a state where the node has fewer labels (fewer labels block more easily).
    /// `n` (labels `{B}`) is blocked by its older sibling `m` (`{B}`, same parent and
    /// role); the branch adds `C` to `n`, which unblocks it and memoises "not
    /// blocked"; the restore must answer "blocked" again.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn a_restore_drops_the_not_blocked_memo() {
        let clauses: Vec<DlClause> = Vec::new();
        let r = Role::Named(RoleId::new(0));
        let (b, c) = (ClassId::new(1), ClassId::new(2));
        let mut e = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
        assert!(
            e.block_witness_on && e.block_memo_on,
            "precondition: the caches are on"
        );
        let root = HNode(0);
        let child = |e: &mut HyperEngine<'_>| {
            let n = e.new_node();
            e.set_parent(n, root);
            e.nodes[n.index()].parent_role = Some(r);
            if let Some(ix) = e.block_index.as_mut() {
                ix.entry(r).or_default().push(n);
            }
            e.add_label(n, b, DepSet::EMPTY);
            n
        };
        let _m = child(&mut e);
        let n = child(&mut e);
        assert!(
            e.is_blocked(n),
            "precondition: `n` is blocked by its sibling"
        );
        let saved = e.save();
        e.add_label(n, c, DepSet::EMPTY);
        assert!(!e.is_blocked(n), "with `C`, `n` is not blocked");
        assert!(!e.is_blocked(n), "and the memo answers that");
        assert!(
            e.stats.block_memo_hits > 0,
            "precondition: the memo answered"
        );
        e.restore(saved);
        assert!(
            e.is_blocked(n),
            "after the restore `n` has `{{B}}` again and is blocked"
        );
    }

    /// #663 review: on a fixture where the nn guard refuses blockers and the
    /// merge-churn guard fires (#564's r-cycle, as the classify wedge builds it), the
    /// caches change nothing a decision reads. B2 and B3 stay out (nominals), so with
    /// them alone every counter matches. B1 is not gated: it can ask fewer nodes, so
    /// the refusal TOTAL may drop, but the churn windows (`horn_fixpoint`, which never
    /// calls the disjunction scan) see the same counts: same verdict, same churn
    /// stops, same nodes and merges.
    #[test]
    fn the_churn_guard_sees_the_same_counts() {
        let clauses = super::tests::r_cycle_clauses_for_parity();
        let mk = |(lazy, caches): (bool, bool)| {
            let mut e = HyperEngine::new(&clauses, ClassId::new(0))
                .with_incremental_fixpoint()
                .with_double_blocking()
                .with_nominals(10, 1);
            e.nominal_gen_first = false;
            e.merge_churn_guard = true;
            e.block_lazy_check = lazy;
            e.block_witness_on = caches;
            e.block_memo_on = caches;
            let far = std::time::Instant::now() + std::time::Duration::from_secs(60);
            let r = e.decide_with_deadline(64, Some(far));
            let st = e.stats();
            (
                Run {
                    result: r,
                    nodes: e.node_count(),
                    branches: st.branches_taken,
                    merges: e.merges_done,
                    blocks_fired: st.blocks_fired,
                    block_eligible: st.block_eligible,
                    is_blocked_calls: st.is_blocked_calls,
                    nn_guard_refusals: st.nn_guard_refusals,
                    merge_churn_stops: st.merge_churn_stops,
                },
                st,
            )
        };
        let (off, st) = mk((false, false));
        assert!(
            st.nn_guard_refusals > 0 && st.merge_churn_stops > 0,
            "precondition: the guards fire ({} refusals, {} churn stops)",
            st.nn_guard_refusals,
            st.merge_churn_stops
        );
        let (caches_only, st) = mk((false, true));
        assert_eq!(caches_only, off, "B2+B3");
        assert_eq!(st.block_witness_hits + st.block_memo_hits, 0, "gated out");
        let (on, _) = mk((true, true));
        assert_eq!(
            Run {
                nn_guard_refusals: 0,
                ..on.without_call_counts()
            },
            Run {
                nn_guard_refusals: 0,
                ..off.without_call_counts()
            },
            "B1+B2+B3"
        );
    }

    /// #613 B4: the label index alone, on vs off, over the same generated clause
    /// sets: every counter the run reports is identical, `blocks_fired` included,
    /// because the index returns the very blocker the bucket scan returns (the debug
    /// shadow in `blocked_scan` asserts that on every scan). Proves the index was
    /// built and used.
    #[test]
    fn the_label_index_changes_no_run() {
        let mut built = 0u64;
        for seed in 0..120u64 {
            let k = 6 + u32::try_from(seed % 5).expect("fits");
            let clauses = random_clauses(seed, k);
            for root in 0..k {
                for (double, mrv) in [(true, true), (true, false), (false, true), (false, false)] {
                    let mk = |index: bool| {
                        let mut e = HyperEngine::new(&clauses, ClassId::new(root))
                            .with_incremental_fixpoint();
                        if double {
                            e = e.with_double_blocking();
                        }
                        if mrv {
                            e = e.with_mrv_ordering();
                        }
                        e.block_witness_on = false;
                        e.block_memo_on = false;
                        e.block_label_index_on = index;
                        e.label_index_min = 0;
                        let result = e.decide(64);
                        let st = e.stats();
                        let run = Run {
                            result,
                            nodes: e.node_count(),
                            branches: st.branches_taken,
                            merges: e.merges_done,
                            blocks_fired: st.blocks_fired,
                            block_eligible: st.block_eligible,
                            is_blocked_calls: st.is_blocked_calls,
                            nn_guard_refusals: st.nn_guard_refusals,
                            merge_churn_stops: st.merge_churn_stops,
                        };
                        (run, e.label_index.is_some())
                    };
                    let ((off, _), (on, used)) = (mk(false), mk(true));
                    assert_eq!(on, off, "seed {seed} root {root} double {double} mrv {mrv}");
                    built += u64::from(used);
                }
            }
        }
        assert!(built > 0, "the label index was never built");
    }

    /// #613 B4 (Fable review of #665): the shipped switch point, `label_index_min`
    /// 32, so the index is built late, mid-search, after saves were taken without
    /// it. Long `∃r` chains with a disjunction and back-propagation at every link
    /// grow an `r`-bucket past 32 inside the search. Index on vs off: identical runs
    /// (the debug shadow also checks every indexed scan), and the index was built.
    #[test]
    fn the_late_built_index_changes_no_run() {
        let c = ClassId::new;
        let r = Role::Named(RoleId::new(0));
        let mut built = 0u64;
        for len in [36u32, 48, 64] {
            for twist in 0..4u32 {
                let mut clauses = Vec::new();
                for i in 0..len {
                    clauses.push(DlClause {
                        body: vec![Atom::Class(c(i), X)],
                        head: vec![Atom::Exists(r, c(i + 1), X)],
                    });
                    if i % (2 + twist) == 0 {
                        clauses.push(DlClause {
                            body: vec![Atom::Class(c(i), X)],
                            head: vec![Atom::Class(c(200), X), Atom::Class(c(201), X)],
                        });
                    }
                }
                // Back-propagation and a clash that the search must branch around.
                clauses.push(DlClause {
                    body: vec![Atom::Role(r, X, 1), Atom::Class(c(200), 1)],
                    head: vec![Atom::Class(c(202), X)],
                });
                clauses.push(DlClause {
                    body: vec![Atom::Class(c(202), X), Atom::Class(c(201), X)],
                    head: vec![],
                });
                for double in [true, false] {
                    let mk = |index: bool| {
                        let mut e = HyperEngine::new(&clauses, c(0)).with_incremental_fixpoint();
                        if double {
                            e = e.with_double_blocking();
                        }
                        e.block_label_index_on = index;
                        e.label_index_min = LABEL_INDEX_MIN;
                        let result = e.decide(256);
                        let st = e.stats();
                        let run = Run {
                            result,
                            nodes: e.node_count(),
                            branches: st.branches_taken,
                            merges: e.merges_done,
                            blocks_fired: st.blocks_fired,
                            block_eligible: st.block_eligible,
                            is_blocked_calls: st.is_blocked_calls,
                            nn_guard_refusals: st.nn_guard_refusals,
                            merge_churn_stops: st.merge_churn_stops,
                        };
                        (run, e.label_index.is_some())
                    };
                    let ((off, _), (on, used)) = (mk(false), mk(true));
                    assert_eq!(on, off, "len {len} twist {twist} double {double}");
                    built += u64::from(used);
                }
            }
        }
        assert!(
            built > 0,
            "the index was never built at the shipped threshold"
        );
    }

    /// #613 B4 across restores: a branch's label-index entries come back out, and a
    /// later label goes back in. Siblings `m` and `n` (labels `{B}`, same parent and
    /// role); the index is built, a branch adds `C` to `m` and is restored; then `C`
    /// on `n` leaves `n` unblocked (`m` lacks `C` again), and `C` on `m` blocks it.
    /// The shadow in `blocked_scan` checks every answer against the full scan.
    #[test]
    #[allow(clippy::many_single_char_names)]
    fn the_label_index_follows_restores() {
        let clauses: Vec<DlClause> = Vec::new();
        let r = Role::Named(RoleId::new(0));
        let (b, c) = (ClassId::new(1), ClassId::new(2));
        let mut e = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
        e.block_witness_on = false;
        e.block_memo_on = false;
        e.label_index_min = 0;
        let root = HNode(0);
        let child = |e: &mut HyperEngine<'_>| {
            let n = e.new_node();
            e.set_parent(n, root);
            e.nodes[n.index()].parent_role = Some(r);
            if let Some(ix) = e.block_index.as_mut() {
                ix.entry(r).or_default().push(n);
            }
            e.add_label(n, b, DepSet::EMPTY);
            n
        };
        let m = child(&mut e);
        let n = child(&mut e);
        assert!(e.is_blocked(n), "`n` is blocked by `m`");
        assert!(e.label_index.is_some(), "precondition: the index was built");
        let saved = e.save();
        e.add_label(m, c, DepSet::EMPTY);
        e.restore(saved);
        e.add_label(n, c, DepSet::EMPTY);
        assert!(!e.is_blocked(n), "`m` lost `C` with the restore");
        e.add_label(m, c, DepSet::EMPTY);
        assert!(e.is_blocked(n), "`C` back on `m` blocks `n`");
        // A save taken before the index existed: the restore drops it.
        let mut e2 = HyperEngine::new(&clauses, ClassId::new(0)).with_double_blocking();
        e2.label_index_min = 0;
        let saved = e2.save();
        let _m2 = child(&mut e2);
        let n2 = child(&mut e2);
        assert!(e2.is_blocked(n2));
        assert!(e2.label_index.is_some());
        e2.restore(saved);
        assert!(
            e2.label_index.is_none(),
            "an index built after the save is dropped"
        );
    }

    /// The caches stay out where the scan is not label-pure: with a nominal guard
    /// or a `≤` on a nominal in play they never answer, so the merge-churn guard's
    /// refusal counts are the scan's. #570's reversed r-cycle (nominals, merges, the
    /// churn guard) with and without them.
    #[test]
    fn the_caches_stay_out_of_nominal_runs() {
        let clauses = super::tests::reversed_r_cycle_clauses_for_parity();
        let mk = |on: bool| {
            let mut e = super::tests::reversed_r_cycle_engine_for_parity(&clauses);
            e.block_lazy_check = on;
            e.block_witness_on = on;
            e.block_memo_on = on;
            let r = e.decide(64);
            (r, e.stats())
        };
        let ((r_off, off), (r_on, on)) = (mk(false), mk(true));
        assert_eq!(r_on, r_off);
        assert_eq!(on.nn_guard_refusals, off.nn_guard_refusals);
        assert_eq!(on.merge_churn_stops, off.merge_churn_stops);
        assert_eq!(on.branches_taken, off.branches_taken);
        assert_eq!(on.block_witness_hits + on.block_memo_hits, 0, "{on:?}");
    }
}
