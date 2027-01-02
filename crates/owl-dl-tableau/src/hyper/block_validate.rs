//! #661 stage 2: a diagnostic check of the wedge's pair blocks at a top-level `Sat`
//! (`RUSTDL_WEDGE_BLOCK_VALIDATE`, default OFF). It decides nothing (only its cost can move
//! a deadline cut, see `wedge_block_validate_enabled`): it reads the final
//! graph and counts the exit as validated, invalid or unvalidatable.
//!
//! The wedge blocks `n` (parent `np`) on `m` (parent `mp`) when `L(n) ⊆ L(m)` and
//! `L(np) ⊆ L(mp)`. Unravelling replaces `n` by a copy of `m`, so the graph is a model only
//! if every clause still holds around the copy. For clause sets in which every body is a
//! star (the centre `X` and its direct neighbours, no role atom between two non-`X`
//! variables) the local conditions below decide that for a tree-shaped block, after
//! Motik, Shearer and Horrocks' validated blocking (`HermiT`'s `BlockingValidator`):
//!
//! - **(A) the parent as centre.** Every blocked child of `np` is read with its blocker's
//!   labels *at once* (`joint_le`, `joint_cl`), and every clause that can read a surplus
//!   class (a body class on a neighbour, a qualified `≤` head) is re-matched at `np`. A
//!   binding through a copy whose head atoms all fail, or a `≤` of `np` exceeded by the
//!   copies, is a violation: **invalid**.
//! - **(B) the blocker as centre.** `mp` is read with `np`'s labels, and every clause whose
//!   head could be met by `mp`'s surplus is re-matched at `m`, every binding (an `∃`/`≥` at
//!   `m` can rest on `mp` without the binding naming it). A binding whose head atoms all
//!   fail is **invalid**.
//! - **`≤` on the parent** (`im1`). An entry in `mp`'s `at_most` list that `np` lacks may
//!   have been pushed there by `m`; the copy would push it onto `np`. If `np` exceeds it
//!   with the copies read in, the exit is **unvalidatable** (the entry's origin is not
//!   recorded, so it cannot be called a violation).
//!
//! - **Completeness** (`late1`, after #751). Every clause holds at every node of the
//!   unravelling: the roots (live unblocked nodes with no live parent: none, a pruned one, or
//!   one merged into the node itself), every unblocked child of such a node, and for a
//!   blocked child the end of its blocker chain, wherever that sits (`vA2_min`: a blocker
//!   under another blocked node). Blocked children are read with their blockers' labels.
//!   The wedge does not expand a node that was blocked when its `∃` fired and is no longer
//!   blocked at the end (#754), so a graph can hold no block at all and still not be a model. A binding whose
//!   head atoms all fail is **invalid**, unless a head atom reads a copy's own neighbourhood
//!   (an `∃`/`≥`/`≤` on a copy-bound variable, a role or `≈` atom touching one): that makes
//!   the exit **unvalidatable**. A node's children include those of the nodes merged into it
//!   (a merge leaves them on the absorbed node). A blocker chain past the hop limit makes the
//!   exit unvalidatable and skips this half. This runs at every exit, blocks or not; a clause
//!   with no match plan makes every exit **unvalidatable**, and its matching counts against
//!   the step budget.
//!
//! Head atoms are evaluated per atom against the model, not the wedge's bookkeeping: a `≤`
//! by its count, an `∃`/`≥` over successors and predecessors, `≈` by the union-find.
//!
//! **Unvalidatable** (never valid), for the whole exit when it holds any block, equality
//! blocks included (the last two only if (A), (B) or completeness do not find it invalid):
//! - a clause body that is not a star, or a clause with no match plan (`gp4a`, `d2`, `tr`:
//!   a body that reaches past the parent sees a pair that differs higher up);
//! - single blocking (`double_blocking` off);
//! - a pool with nominal classes (a nominal node is shared, so the graph is not a tree, and what
//!   copies add to it is not read; see "Beside a nominal" in
//!   `docs/assurance/blocking-obligations.md`);
//! - an `∃`/`≥`/`≤` head on a variable other than `X` (`x1`, `x2`): a clause centred on the
//!   parent that constrains the child's own neighbourhood, which neither rule reads.
//!
//! And per block: different parent-edge role sets (`eb2`), a merged-away or pruned blocker, a
//! pruned parent or one merged into its own child (another merged parent is read as the
//! node it was merged into), a node or blocker with an edge outside its parent and children,
//! a blocker chain that does not end, and the step budget running out (counted as truncated
//! too).
//!
//! Everything here takes `&self` and writes nothing, not even the union-find's path halving
//! (`resolve_ro`; only `nn_counted`, asked in a pool with nominals, does that), the matcher's
//! step counters or the search statistics: the engine is equal
//! before and after (`a_validation_leaves_the_engine_unchanged`).

use super::{
    Atom, Binding, ClassId, ClauseMatchPlan, HNode, HyperEngine, Role, Var, X, resolve_var,
    role_matches, subset_sorted,
};
use hashbrown::HashMap;
use owl_dl_core::RoleHierarchy;
use smallvec::SmallVec;
use std::sync::Arc;

/// Steps (candidate blockers compared plus candidate bindings enumerated) one exit's check
/// may take before it gives up and counts the exit as unvalidatable and truncated.
/// Deterministic, so the counts do not depend on the host.
pub(super) const VALIDATE_STEP_BUDGET: u64 = 4_000_000;

/// The blockers a blocker chain may hold before the check gives up on it (the first one
/// and 64 more): past it the unravelling is unknown (#753 re-review, N6).
const BLOCKER_HOP_LIMIT: usize = 65;

/// The verdict on one top-level `Sat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockExitVerdict {
    /// Every block passed the local check and every unblocked node is complete.
    Validated,
    /// Some block's unravelling violates a clause, or a clause fails at an unblocked node:
    /// the graph is not a model.
    Invalid,
    /// Some block or clause cannot be checked here (see the module doc).
    Unvalidatable {
        /// The step budget ran out.
        truncated: bool,
    },
}

/// The clause-set facts the check needs, built once per clause count.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // independent per-clause-set facts, not a state
pub(super) struct ValidateIndex {
    /// Shared prefix, if this index holds only the remaining clause ids.
    /// The four boolean summaries always describe the combined clause set.
    prefix: Option<Arc<Self>>,
    /// The clause count it was built for (clauses can be appended at replay).
    pub(super) nclauses: usize,
    /// Some clause body has a role atom between two non-`X` variables or an equality, or
    /// some clause has no match plan: no exit holding a block is validatable.
    pub(super) not_star: bool,
    /// Some head puts an `∃`/`≥`/`≤` on a variable other than `X`: a clause centred on a
    /// blocked node's parent that constrains the child's own neighbourhood (`P ⊑ ∀R.∃R⁻.K`,
    /// `x1`/`x2`). Rule A reads the child only through its labels and rule B re-matches only
    /// clauses centred at the blocker, so neither sees it (#751 review): an exit holding any
    /// block, equality blocks included, is unvalidatable unless (A) or (B) finds it invalid.
    pub(super) neighbour_head: bool,
    /// Clauses with a body class atom `c(v)`, `v ≠ X`, by `c`.
    body_nx: HashMap<ClassId, Vec<usize>>,
    /// Clauses with a qualified `≤` head over `c`, by `c`.
    head_amq: HashMap<ClassId, Vec<usize>>,
    /// Clauses with a head that a parent's class `c` could satisfy (`c(v)` with `v ≠ X`,
    /// an `∃`/`≥` over `c`), by `c`.
    head_par: HashMap<ClassId, Vec<usize>>,
    /// Some clause can read a neighbour's class or count neighbours. Without one (and with
    /// `!not_star`) no subset block can be invalid: Fable's static per-ontology bit.
    pub(super) back_readable: bool,
    /// The completeness check's candidates: clauses with a match plan, by the first class
    /// atom on `X` of the plan (`late1`).
    by_anchor: HashMap<ClassId, Vec<usize>>,
    /// Clauses with a match plan and no class atom on `X` (domains and ranges, mostly), by
    /// the role of the first atom matched: an ontology can have one per role, and only the
    /// roles of a node's own edges matter there.
    by_first_role: HashMap<Role, Vec<usize>>,
    /// Those with no role atom to go by: matched at every node.
    everywhere: Vec<usize>,
    /// Clauses with no match plan: the completeness check cannot read them.
    unplanned: bool,
    /// #896: per clause from `first` on, how many occurrences on the path from its centre
    /// towards the root (the centre included) it can read ([`Self::need_of`]). Only the
    /// unravelling check asks, so it is built then.
    needs: std::sync::OnceLock<Vec<u8>>,
    first: usize,
}

/// A per-exit step budget.
pub(super) struct Budget {
    steps: u64,
    limit: u64,
    pub(super) hit: bool,
}

impl Budget {
    pub(super) fn new(limit: u64) -> Self {
        Budget {
            steps: 0,
            limit,
            hit: false,
        }
    }

    /// One step; `false` once the budget is spent.
    pub(super) fn step(&mut self) -> bool {
        self.steps += 1;
        if self.steps > self.limit {
            self.hit = true;
        }
        !self.hit
    }
}

/// Nodes read with other labels during one check (a handful, so a linear list).
type Overlay<'a> = SmallVec<[(HNode, &'a [ClassId]); 4]>;

/// What a check notes on the way.
#[derive(Default)]
pub(super) struct Findings {
    /// Go on after a violation and collect the two lists; otherwise stop at the first.
    collect: bool,
    /// A failure left unread because it reads a copy's neighbourhood.
    unread: bool,
    /// Blocked nodes whose block has a part in a failure (or cannot be checked), with the
    /// blocked nodes of their blocker chains.
    pub(super) blocked: Vec<HNode>,
    /// Unblocked nodes at which a clause fails.
    pub(super) open: Vec<HNode>,
    /// The nodes of the unravelling, those every clause was matched at.
    reached: Vec<HNode>,
}

/// One pair block, after chasing the blocker chain.
struct Block {
    n: HNode,
    np: HNode,
    m: HNode,
    mp: HNode,
}

impl ValidateIndex {
    /// Like the nominal scan, share only the clauses used to build `ClauseIndexes`.
    /// Both the tail of the dense slice and sparse extras are probe-specific.
    pub(super) fn for_engine(engine: &HyperEngine<'_>) -> Arc<Self> {
        let end = engine.num_clauses();
        let built = engine.indexes.built_len;
        if built == 0 || built > engine.clauses.len() {
            return Arc::new(Self::build(engine));
        }
        let base = engine
            .indexes
            .validation
            .get_or_init(|| Arc::new(Self::range(engine, 0..built)));
        if built == end {
            return Arc::clone(base);
        }
        let mut tail = Self::range(engine, built..end);
        tail.not_star |= base.not_star;
        tail.neighbour_head |= base.neighbour_head;
        tail.back_readable |= base.back_readable;
        tail.unplanned |= base.unplanned;
        tail.prefix = Some(Arc::clone(base));
        Arc::new(tail)
    }

    pub(super) fn has_unplanned(&self) -> bool {
        self.unplanned
    }

    /// Planned clauses with a class atom on `X` whose anchor is in `labels`.
    pub(super) fn anchored(&self, labels: &[ClassId]) -> impl Iterator<Item = &usize> {
        labels
            .iter()
            .filter_map(|c| self.by_anchor.get(c))
            .flatten()
    }

    /// Add the planned clauses with no class atom on `X` that can match at a node whose
    /// edges, seen from it, have the roles `edges`: every other one has no neighbour for
    /// its first role atom there. A clause can be added twice.
    pub(super) fn unanchored(
        &self,
        edges: &[Role],
        hier: Option<&RoleHierarchy>,
        out: &mut Vec<usize>,
    ) {
        out.extend_from_slice(&self.everywhere);
        if self.by_first_role.is_empty() {
            return;
        }
        let mut add = |r: Role| {
            if let Some(ids) = self.by_first_role.get(&r) {
                out.extend_from_slice(ids);
            }
        };
        for &edge in edges {
            // As `role_matches`.
            match hier {
                Some(h) => h.signed_super_roles(edge).for_each(&mut add),
                None => add(edge),
            }
        }
    }

    /// See [`Self::needs`].
    pub(super) fn need(&self, engine: &HyperEngine<'_>, ci: usize) -> usize {
        match &self.prefix {
            Some(p) if ci < self.first => p.need(engine, ci),
            _ => {
                let needs = self.needs.get_or_init(|| {
                    (self.first..self.nclauses)
                        .map(|ci| {
                            engine
                                .match_plan(ci)
                                .map_or(0, |plan| Self::need_of(plan, &engine.clause(ci).head))
                        })
                        .collect()
                });
                usize::from(needs[ci - self.first])
            }
        }
    }

    /// The centre, one more per step of the body's longest branch, and one for a head that
    /// or a filter that reads the neighbourhood of a variable.
    fn need_of(plan: &ClauseMatchPlan, head: &[Atom]) -> u8 {
        let mut depth: SmallVec<[(Var, u8); 8]> = smallvec::smallvec![(X, 0)];
        let of = |depth: &[(Var, u8)], v: Var| {
            depth.iter().find(|(u, _)| *u == v).map_or(0, |&(_, d)| d)
        };
        for &i in &plan.order {
            let (_, u, v) = plan.role_atoms[i];
            let d = of(&depth, u).saturating_add(1);
            depth.push((v, d));
        }
        let body = depth.iter().map(|&(_, d)| d).max().unwrap_or(0);
        let reads = head.iter().map(|a| match *a {
            Atom::Exists(_, _, v) | Atom::AtLeast(_, _, _, v) | Atom::AtMost(_, _, _, v) => {
                of(&depth, v).saturating_add(1)
            }
            Atom::Role(_, u, _) => of(&depth, u).saturating_add(1),
            Atom::Class(..) | Atom::Equal(..) => 0,
        });
        // A filter atom is looked up among its first variable's neighbours, too.
        let filters = plan
            .filters
            .iter()
            .map(|&f| of(&depth, plan.role_atoms[f].1).saturating_add(1));
        body.max(reads.chain(filters).max().unwrap_or(0))
            .saturating_add(1)
    }

    pub(super) fn parts(&self) -> impl Iterator<Item = &Self> {
        self.prefix
            .as_deref()
            .into_iter()
            .chain(std::iter::once(self))
    }

    pub(super) fn build(engine: &HyperEngine<'_>) -> Self {
        Self::range(engine, 0..engine.num_clauses())
    }

    fn range(engine: &HyperEngine<'_>, ids: std::ops::Range<usize>) -> Self {
        let nclauses = ids.end;
        let mut ix = ValidateIndex {
            prefix: None,
            nclauses,
            not_star: false,
            neighbour_head: false,
            body_nx: HashMap::new(),
            head_amq: HashMap::new(),
            head_par: HashMap::new(),
            back_readable: false,
            by_anchor: HashMap::new(),
            by_first_role: HashMap::new(),
            everywhere: Vec::new(),
            unplanned: false,
            needs: std::sync::OnceLock::new(),
            first: ids.start,
        };
        for ci in ids {
            let cl = engine.clause(ci);
            match engine.match_plan(ci) {
                None => {
                    ix.not_star = true;
                    ix.unplanned = true;
                }
                Some(plan) => match plan.x_classes.first() {
                    Some(&c) => ix.by_anchor.entry(c).or_default().push(ci),
                    None => match plan.order.first().map(|&i| plan.role_atoms[i]) {
                        Some((role, X, _)) => ix.by_first_role.entry(role).or_default().push(ci),
                        _ => ix.everywhere.push(ci),
                    },
                },
            }
            for a in &cl.body {
                match *a {
                    Atom::Class(c, v) if v != X => {
                        ix.body_nx.entry(c).or_default().push(ci);
                        ix.back_readable = true;
                    }
                    Atom::Role(_, u, v) if u != X && v != X => ix.not_star = true,
                    Atom::Equal(..) => ix.not_star = true,
                    _ => {}
                }
            }
            for a in &cl.head {
                if let Atom::Exists(_, _, v) | Atom::AtLeast(_, _, _, v) | Atom::AtMost(_, _, _, v) =
                    *a
                    && v != X
                {
                    ix.neighbour_head = true;
                }
                match *a {
                    Atom::AtMost(_, q, _, _) => {
                        ix.back_readable = true;
                        if let Some(q) = q {
                            ix.head_amq.entry(q).or_default().push(ci);
                        }
                    }
                    Atom::Class(c, v) if v != X => {
                        ix.head_par.entry(c).or_default().push(ci);
                        ix.back_readable = true;
                    }
                    Atom::Exists(_, c, _) | Atom::AtLeast(_, Some(c), _, _) => {
                        ix.head_par.entry(c).or_default().push(ci);
                    }
                    Atom::AtLeast(_, None, _, _) | Atom::Equal(..) | Atom::Role(..) => {
                        ix.back_readable = true;
                    }
                    Atom::Class(..) => {}
                }
                if matches!(a, Atom::Exists(r, _, _) | Atom::AtLeast(r, _, _, _) if r.is_inverse())
                {
                    ix.back_readable = true;
                }
            }
        }
        for v in ix
            .body_nx
            .values_mut()
            .chain(ix.head_amq.values_mut())
            .chain(ix.head_par.values_mut())
        {
            v.sort_unstable();
            v.dedup();
        }
        ix
    }
}

impl HyperEngine<'_> {
    /// [`Self::resolve`] without path halving: walks the union-find and writes nothing.
    pub(super) fn resolve_ro(&self, n: HNode) -> HNode {
        let mut r = n;
        loop {
            let p = self.representative[r.index()].get();
            if p == r {
                return r;
            }
            r = p;
        }
    }

    /// The node a matcher read lands on: resolved when the engine reads through merges.
    fn read_ro(&self, n: HNode) -> HNode {
        if self.inverse_func_merge {
            self.resolve_ro(n)
        } else {
            n
        }
    }

    fn has_ov(&self, ov: &Overlay<'_>, n: HNode, c: ClassId) -> bool {
        match ov.iter().find(|(o, _)| *o == n) {
            Some((_, l)) => l.contains(&c),
            None => self.nodes[n.index()].has(c),
        }
    }

    /// `role(src, tgt)` through edges and flipped predecessors (as `role_atom_holds`).
    fn role_holds_ro(&self, role: Role, src: HNode, tgt: HNode) -> bool {
        let hier = self.sub_roles.as_ref();
        let s = &self.nodes[src.index()];
        s.edges
            .iter()
            .any(|(er, t)| role_matches(*er, role, hier) && self.read_ro(*t) == tgt)
            || s.preds
                .iter()
                .any(|(er, p)| role_matches(er.flip(), role, hier) && self.read_ro(*p) == tgt)
    }

    /// The distinct `role`-neighbours of `node` in the model (successors and, for the
    /// flipped role, predecessors), resolved, filtered by `qual` under the overlay.
    fn neighbours_ov(
        &self,
        ov: &Overlay<'_>,
        node: HNode,
        role: Role,
        qual: Option<ClassId>,
    ) -> Vec<HNode> {
        let hier = self.sub_roles.as_ref();
        let d = &self.nodes[node.index()];
        let mut seen: Vec<HNode> = Vec::new();
        let fwd = d
            .edges
            .iter()
            .filter(|(er, _)| role_matches(*er, role, hier))
            .map(|&(_, t)| t);
        let bwd = d
            .preds
            .iter()
            .filter(|(er, _)| role_matches(er.flip(), role, hier))
            .map(|&(_, p)| p);
        for t in fwd.chain(bwd) {
            let t = self.resolve_ro(t);
            if qual.is_some_and(|q| !self.has_ov(ov, t, q)) {
                continue;
            }
            if !seen.contains(&t) {
                seen.push(t);
            }
        }
        seen
    }

    /// Whether the graph itself has a `role`-neighbour with `c` at `node`.
    pub(super) fn has_neighbour_ro(&self, node: HNode, role: Role, c: ClassId) -> bool {
        !self
            .neighbours_ov(&SmallVec::new(), node, role, Some(c))
            .is_empty()
    }

    /// Whether head atom `a` of a clause holds at `x` under `binding`, in the model.
    #[allow(clippy::many_single_char_names)]
    fn head_holds_ov(&self, ov: &Overlay<'_>, a: &Atom, x: HNode, b: &Binding) -> bool {
        let node = |v: Var| resolve_var(v, x, b).map(|t| self.resolve_ro(t));
        match *a {
            Atom::Class(c, v) => node(v).is_some_and(|t| self.has_ov(ov, t, c)),
            Atom::Exists(r, c, v) => {
                node(v).is_some_and(|s| !self.neighbours_ov(ov, s, r, Some(c)).is_empty())
            }
            Atom::AtMost(r, q, k, v) => {
                node(v).is_some_and(|s| self.neighbours_ov(ov, s, r, q).len() <= k as usize)
            }
            Atom::AtLeast(r, q, k, v) => {
                node(v).is_some_and(|s| self.neighbours_ov(ov, s, r, q).len() >= k as usize)
            }
            Atom::Equal(u, v) => matches!((node(u), node(v)), (Some(p), Some(q)) if p == q),
            Atom::Role(r, u, v) => {
                matches!((node(u), node(v)), (Some(p), Some(q)) if self.role_holds_ro(r, p, q))
            }
        }
    }

    /// Every binding of clause `ci`'s body at `node` under the overlay, or `None` if the
    /// clause has no plan or the budget ran out (both unvalidatable, never "no match").
    fn match_ov(
        &self,
        ov: &Overlay<'_>,
        ci: usize,
        node: HNode,
        budget: &mut Budget,
    ) -> Option<Vec<Binding>> {
        let plan = self.match_plan(ci)?;
        if self.spares_value(ci, node) || !plan.x_classes.iter().all(|&c| self.has_ov(ov, node, c))
        {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        let mut binding: Binding = SmallVec::new();
        self.enumerate_ov(ov, plan, node, 0, &mut binding, &mut out, budget);
        (!budget.hit).then_some(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn enumerate_ov(
        &self,
        ov: &Overlay<'_>,
        plan: &ClauseMatchPlan,
        node: HNode,
        i: usize,
        binding: &mut Binding,
        out: &mut Vec<Binding>,
        budget: &mut Budget,
    ) {
        if budget.hit {
            return;
        }
        if i == plan.order.len() {
            let ok = plan.other_classes.iter().all(|&(c, v)| {
                resolve_var(v, node, binding).is_some_and(|t| self.has_ov(ov, t, c))
            }) && plan.filters.iter().all(|&fi| {
                let (role, u, v) = plan.role_atoms[fi];
                match (resolve_var(u, node, binding), resolve_var(v, node, binding)) {
                    (Some(su), Some(tv)) => self.role_holds_ro(role, su, tv),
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
        let hier = self.sub_roles.as_ref();
        let d = &self.nodes[src.index()];
        let targets: SmallVec<[HNode; 8]> = d
            .edges
            .iter()
            .filter(|(er, _)| role_matches(*er, role, hier))
            .map(|&(_, t)| self.read_ro(t))
            .chain(
                d.preds
                    .iter()
                    .filter(|(er, _)| role_matches(er.flip(), role, hier))
                    .map(|&(_, p)| self.read_ro(p)),
            )
            .collect();
        for t in targets {
            if !budget.step() {
                return;
            }
            binding.push((tgt_var, t));
            self.enumerate_ov(ov, plan, node, i + 1, binding, out, budget);
            binding.pop();
        }
    }

    /// The roles on the edge between `p` and its child `c` (as `parent_edge_roles`),
    /// through merges, without writing the union-find.
    fn parent_edge_roles_ro(&self, p: HNode, c: HNode) -> Vec<Role> {
        let (rp, rc) = (self.resolve_ro(p), self.resolve_ro(c));
        let mut roles: Vec<Role> = self.nodes[p.index()]
            .edges
            .iter()
            .filter(|&&(_, t)| self.resolve_ro(t) == rc)
            .map(|&(r, _)| r)
            .chain(
                self.nodes[c.index()]
                    .edges
                    .iter()
                    .filter(|&&(_, t)| self.resolve_ro(t) == rp)
                    .map(|&(r, _)| r.flip()),
            )
            .collect();
        roles.sort_unstable_by_key(|r| (r.role_id().index(), r.is_inverse()));
        roles.dedup();
        roles
    }

    /// The blocker the engine would use for `n` now: the cached witness where the scan is
    /// label-pure, else the first candidate of the pair scan (the same predicate as
    /// `blocked_scan_with`, but for `owes_its_parent`). `Err(())` when the budget runs out.
    pub(super) fn blocker_ro(&self, n: HNode, budget: &mut Budget) -> Result<Option<HNode>, ()> {
        let ln = &self.nodes[n.index()];
        let (Some(np), Some(nr)) = (ln.parent, ln.parent_role) else {
            return Ok(None);
        };
        // A parent merged away since: its survivor's labels are the model's (#753 review, N1).
        let original_parent = np;
        let np = self.resolve_ro(np);
        // The node itself, not `Nodes::hdr`: a header is synced only before the engine's
        // own scans, and this runs under `&self` after the last write (#751 review).
        let order = ln.order;
        // A pool with nominals has more refusals (`blocked_scan_with`), and a node the engine
        // expanded must not be read as a copy.
        let nominals = self.nominals.is_some_and(|(_, c)| c > 0);
        if nominals && self.nominal_parent_guard && self.node_carries_nominal(np) {
            return Ok(None);
        }
        // Asked last: `nn_counted_possible` walks all nodes unless the search has asked it.
        let refused = |m: HNode, mp: HNode| {
            nominals
                && ((self.nominal_parent_guard
                    && (self.resolve_ro(m) != m || self.node_carries_nominal(self.resolve_ro(mp))))
                    || (self.nominal_guard && self.node_has_visible_nominal(m))
                    || (self.nn_guard && self.nn_counted_possible() && self.nn_counted(m)))
        };
        let fits = |m: HNode| -> bool {
            if m.index() >= self.nodes.len() {
                return false;
            }
            let lm = &self.nodes[m.index()];
            lm.order < order
                && !self
                    .probe_floor
                    .is_some_and(|f| n.index() >= f && m.index() < f)
                && !(self.nominal_parent_guard && lm.pruned)
                && lm.parent_role == Some(nr)
                && lm.parent.is_some_and(|mp| {
                    !self.folded_sibling(n, m, original_parent, mp)
                        && subset_sorted(&ln.labels, &lm.labels)
                        && self.parent_labels_match(
                            n,
                            m,
                            &self.nodes[np.index()].labels,
                            &self.nodes[self.resolve_ro(mp).index()].labels,
                            &mut false,
                            &mut false,
                        )
                        && self.may_block_unequally(n, m)
                        && !refused(m, mp)
                })
        };
        if self.block_witness_on
            && let Some(&w) = self.block_witness.get(n.index())
            && w != u32::MAX
            && fits(HNode(w))
        {
            return Ok(Some(HNode(w)));
        }
        // The label index (#613 B4), when the engine built one: any blocker carries every
        // label of `n`, so it is on the list of `n`'s rarest label, in ascending order, as
        // in `blocked_scan_with`'s indexed scan (which debug builds check against the full
        // scan). Read-only; without it, the parent-role bucket.
        if let Some(list) = self.rarest_label_list(n) {
            for &i in list.iter().take_while(|&&i| i < order) {
                if !budget.step() {
                    return Err(());
                }
                if (i as usize) < self.nodes.len() && fits(HNode(i)) {
                    return Ok(Some(HNode(i)));
                }
            }
            return Ok(None);
        }
        let Some(bucket) = self.block_index.as_ref().and_then(|ix| ix.get(&nr)) else {
            return Ok(None);
        };
        for &m in bucket {
            if !budget.step() {
                return Err(());
            }
            if fits(m) {
                return Ok(Some(m));
            }
        }
        Ok(None)
    }

    /// Whether the graph of a pool with nominals holds `t`, but not the unravelling: `t` is
    /// blocked (its copies have other labels), or hangs below a blocked node. Such a node can
    /// still be a neighbour of an individual, which no tree edge leads to.
    fn is_absent(&self, t: HNode, blocked_by: &[u32]) -> bool {
        let mut at = t;
        for _ in 0..self.nodes.len() {
            if self.node_carries_nominal(at) {
                return false;
            }
            if blocked_by[at.index()] != u32::MAX {
                return true;
            }
            let Some(p) = self.nodes[at.index()].parent else {
                return false;
            };
            at = self.resolve_ro(p);
        }
        true
    }

    /// #896: whether `n` and `m` agree on everything the block check compares: their labels,
    /// their parents' labels and maxima, and the roles between child and parent. Such a
    /// block passes both of its rules.
    pub(super) fn blocks_equally(&self, n: HNode, m: HNode) -> bool {
        let (ln, lm) = (&self.nodes[n.index()], &self.nodes[m.index()]);
        let (Some(np), Some(mp)) = (ln.parent, lm.parent) else {
            return false;
        };
        let (np, mp) = (self.resolve_ro(np), self.resolve_ro(mp));
        if ln.labels != lm.labels || self.cannot_judge(n, np, m, mp) {
            return false;
        }
        let (lnp, lmp) = (&self.nodes[np.index()], &self.nodes[mp.index()]);
        (np == mp
            || (lnp.labels == lmp.labels
                && lnp.at_most.iter().all(|a| lmp.at_most.contains(a))
                && lmp.at_most.iter().all(|a| lnp.at_most.contains(a))))
            && self.parent_edge_roles_ro(np, n) == self.parent_edge_roles_ro(mp, m)
    }

    /// Whether the pair check has no answer for `n` blocked by `m`, whatever the labels: a
    /// blocker merged away, a pruned node, or a parent merged into its own child. Another
    /// parent merged away is no obstacle: the parents are the survivors, which took over its
    /// labels, maxima and edges.
    fn cannot_judge(&self, n: HNode, np: HNode, m: HNode, mp: HNode) -> bool {
        let pruned = |x: HNode| self.nodes[x.index()].pruned;
        self.resolve_ro(m) != m || pruned(m) || pruned(np) || pruned(mp) || np == n || mp == m
    }

    /// Whether `x`'s edges all lead to `parent` or to one of `x`'s own children.
    fn tree_edges_only(&self, x: HNode, parent: HNode) -> bool {
        let d = &self.nodes[x.index()];
        let rp = self.resolve_ro(parent);
        // A merge leaves the absorbed nodes' children on them.
        let holders = || std::iter::once(x).chain(d.absorbed.iter().copied());
        let kid = |t: HNode| {
            let mut kids = holders().flat_map(|a| self.nodes[a.index()].kids.iter());
            kids.any(|&k| self.resolve_ro(k) == t)
        };
        d.edges
            .iter()
            .chain(d.preds.iter())
            .map(|&(_, t)| self.resolve_ro(t))
            .all(|t| t == rp || kid(t))
    }

    /// Check every pair block of the final graph (see the module doc). Read-only.
    pub(super) fn validate_blocks(&self, ix: &ValidateIndex) -> BlockExitVerdict {
        self.validate_blocks_with(ix, VALIDATE_STEP_BUDGET)
    }

    /// [`Self::validate_blocks`] with a step budget of `limit`.
    fn validate_blocks_with(&self, ix: &ValidateIndex, limit: u64) -> BlockExitVerdict {
        self.validate_blocks_hops(ix, limit, BLOCKER_HOP_LIMIT, &mut Findings::default())
    }

    /// #896: the nodes of the model this graph stands for, `None` if it is not shown to be
    /// one.
    pub(super) fn nodes_of_the_model(&self, ix: &ValidateIndex) -> Option<Vec<HNode>> {
        let mut found = Findings::default();
        let verdict =
            self.validate_blocks_hops(ix, VALIDATE_STEP_BUDGET, BLOCKER_HOP_LIMIT, &mut found);
        (verdict == BlockExitVerdict::Validated).then_some(found.reached)
    }

    /// #896: every node to blame when the graph is not shown to be a model.
    pub(super) fn block_faults(&self, ix: &ValidateIndex) -> Findings {
        let mut found = Findings {
            collect: true,
            ..Findings::default()
        };
        if self.judges_deep(ix) {
            if let Ok(faults) = self.unravelling_faults(ix, super::unravel::UNRAVEL_STEP_BUDGET) {
                found.blocked = faults.blocked;
                found.open = faults.open.iter().map(|&(n, _)| n).collect();
                found.open.dedup();
            }
            return found;
        }
        self.validate_blocks_hops(ix, VALIDATE_STEP_BUDGET, BLOCKER_HOP_LIMIT, &mut found);
        // A blocker that is itself blocked passes on what its own blocker has.
        let mut budget = Budget::new(VALIDATE_STEP_BUDGET);
        let mut next = 0;
        while next < found.blocked.len() {
            if let Ok(Some(m)) = self.blocker_ro(found.blocked[next], &mut budget)
                && matches!(self.blocker_ro(m, &mut budget), Ok(Some(_)))
                && !found.blocked.contains(&m)
            {
                found.blocked.push(m);
            }
            next += 1;
        }
        found.blocked.sort_unstable();
        found.blocked.dedup();
        found
    }

    /// [`Self::validate_blocks_with`] with a blocker chain cut after `hop_limit` blockers
    /// (a test lowers it to reach the cut).
    fn validate_blocks_hops(
        &self,
        ix: &ValidateIndex,
        limit: u64,
        hop_limit: usize,
        found: &mut Findings,
    ) -> BlockExitVerdict {
        let mut budget = Budget::new(limit);
        // Near a nominal the rules below do not judge all that a copy adds: they can show a
        // violation, not that there is none.
        let nominals = self.nominals.is_some_and(|(_, c)| c > 0);
        let mut unvalidatable = false;
        let mut any_block = false;
        let mut blocks: Vec<Block> = Vec::new();
        // Each blocked node and the node it is read as (the end of its blocker chain).
        let mut blocked_pairs: Vec<(usize, u32)> = Vec::new();
        // A blocker chain longer than the hop limit: its end is unknown, so the unravelling
        // is too, and the completeness half is not run (#753 review, N6).
        let mut chain_cut = false;
        for i in 0..self.nodes.len() {
            let n = HNode(u32::try_from(i).expect("node count fits u32"));
            if self.resolve_ro(n) != n || self.nodes[i].pruned {
                continue;
            }
            let Some(np) = self.nodes[i].parent else {
                continue;
            };
            if !self.double_blocking {
                // Single blocking compares node labels alone; any node may be blocked.
                return BlockExitVerdict::Unvalidatable { truncated: false };
            }
            let Ok(first) = self.blocker_ro(n, &mut budget) else {
                return BlockExitVerdict::Unvalidatable { truncated: true };
            };
            let Some(mut m) = first else {
                continue;
            };
            any_block = true;
            if ix.not_star {
                return BlockExitVerdict::Unvalidatable { truncated: false };
            }
            unvalidatable |= nominals;
            // Chase a blocker that is itself blocked: the unravelling uses the last one.
            // `chain` holds the blockers met, the first included; past `hop_limit` of them
            // the chain is cut.
            let mut chain: SmallVec<[HNode; 4]> = SmallVec::new();
            chain.push(m);
            while chain.len() <= hop_limit {
                let Ok(next) = self.blocker_ro(m, &mut budget) else {
                    return BlockExitVerdict::Unvalidatable { truncated: true };
                };
                let Some(next) = next else { break };
                chain.push(next);
                m = next;
            }
            if chain.len() > hop_limit {
                unvalidatable = true;
                chain_cut = true;
                continue;
            }
            blocked_pairs.push((i, m.0));
            let Some(mp) = self.nodes[m.index()].parent else {
                unvalidatable = true;
                continue;
            };
            let (np, mp) = (self.resolve_ro(np), self.resolve_ro(mp));
            if self.cannot_judge(n, np, m, mp) {
                unvalidatable = true;
                found.blocked.push(n);
                continue;
            }
            blocks.push(Block { n, np, m, mp });
        }
        let mut invalid = false;
        // Group the blocks by parent: (A) reads all of a parent's copies at once.
        let mut by_parent: HashMap<HNode, Vec<usize>> = HashMap::new();
        for (k, b) in blocks.iter().enumerate() {
            by_parent.entry(b.np).or_default().push(k);
        }
        let mut parents: Vec<HNode> = by_parent.keys().copied().collect();
        parents.sort_unstable();
        for np in parents {
            let ks = &by_parent[&np];
            let mut ov: Overlay<'_> = SmallVec::new();
            // Copies that (A) does not read, for lack of a tree edge or the same edge roles.
            let mut left_out: Overlay<'_> = SmallVec::new();
            let mut surplus: Vec<ClassId> = Vec::new();
            let mut am_extra: Vec<(Role, Option<ClassId>, u32)> = Vec::new();
            for &k in ks {
                let Block { n, m, mp, .. } = blocks[k];
                let (ln, lm) = (&self.nodes[n.index()].labels, &self.nodes[m.index()].labels);
                let (lnp, lmp) = (
                    &self.nodes[np.index()].labels,
                    &self.nodes[mp.index()].labels,
                );
                let am_np = &self.nodes[np.index()].at_most;
                let am_mp = &self.nodes[mp.index()].at_most;
                let edges_eq = self.parent_edge_roles_ro(np, n) == self.parent_edge_roles_ro(mp, m);
                let equality = ln == lm && (np == mp || (lnp == lmp && am_np == am_mp)) && edges_eq;
                if equality {
                    continue;
                }
                if !edges_eq || !self.tree_edges_only(n, np) || !self.tree_edges_only(m, mp) {
                    unvalidatable = true;
                    found.blocked.push(n);
                    left_out.push((n, lm.as_slice()));
                    continue;
                }
                surplus.extend(lm.iter().filter(|c| !ln.contains(c)));
                if ln != lm {
                    ov.push((n, lm.as_slice()));
                }
                if np != mp {
                    am_extra.extend(am_mp.iter().filter(|a| !am_np.contains(a)));
                }
            }
            surplus.sort_unstable();
            surplus.dedup();
            // Every copy, to see whether one that is left out may meet a head.
            let mut every = ov.clone();
            every.append(&mut left_out);
            // (A) at `np`, every copy read at once.
            let before = std::mem::take(&mut invalid);
            if !surplus.is_empty() {
                let mut cand: Vec<usize> = surplus
                    .iter()
                    .flat_map(|c| {
                        ix.parts().flat_map(move |part| {
                            part.body_nx
                                .get(c)
                                .into_iter()
                                .flatten()
                                .chain(part.head_amq.get(c).into_iter().flatten())
                        })
                    })
                    .copied()
                    .collect();
                cand.sort_unstable();
                cand.dedup();
                for ci in cand {
                    let Some(bs) = self.match_ov(&ov, ci, np, &mut budget) else {
                        return self.exit_after_cut(invalid || before, budget.hit);
                    };
                    let head = &self.clause(ci).head;
                    let counting = head.iter().any(|a| matches!(a, Atom::AtMost(..)));
                    let through = |b: &Binding| {
                        b.iter()
                            .any(|&(_, u)| ov.iter().any(|(o, _)| *o == self.resolve_ro(u)))
                    };
                    if bs.iter().any(|b| {
                        (counting || through(b))
                            && !head.iter().any(|a| {
                                self.head_holds_ov(&ov, a, np, b)
                                    || (every.len() > ov.len()
                                        && self.head_holds_ov(&every, a, np, b))
                            })
                    }) {
                        invalid = true;
                        break;
                    }
                }
                if !invalid {
                    invalid = self.nodes[np.index()].at_most.iter().any(|&(r, q, k)| {
                        q.is_some_and(|q| surplus.contains(&q))
                            && self.neighbours_ov(&ov, np, r, q).len() > k as usize
                    });
                }
            }
            // `≤` on the parent that the copies may push onto `np` (`im1`).
            let pushed = !invalid
                && am_extra
                    .iter()
                    .any(|&(r, q, k)| self.neighbours_ov(&ov, np, r, q).len() > k as usize);
            unvalidatable |= pushed;
            if invalid || pushed {
                found.blocked.extend(ks.iter().map(|&k| blocks[k].n));
            }
            invalid |= before;
            // (B) at each blocker, its parent read with `np`'s labels.
            for &k in ks {
                if invalid && !found.collect {
                    break;
                }
                let Block { m, mp, .. } = blocks[k];
                if np == mp {
                    continue;
                }
                let lnp = &self.nodes[np.index()].labels;
                let extra: Vec<ClassId> = self.nodes[mp.index()]
                    .labels
                    .iter()
                    .filter(|c| !lnp.contains(c))
                    .copied()
                    .collect();
                if extra.is_empty() {
                    continue;
                }
                let ovb: Overlay<'_> = smallvec::smallvec![(mp, lnp.as_slice())];
                let mut cand: Vec<usize> = extra
                    .iter()
                    .flat_map(|c| {
                        ix.parts()
                            .flat_map(move |part| part.head_par.get(c).into_iter().flatten())
                    })
                    .copied()
                    .collect();
                cand.sort_unstable();
                cand.dedup();
                for ci in cand {
                    let Some(bs) = self.match_ov(&ovb, ci, m, &mut budget) else {
                        return self.exit_after_cut(invalid, budget.hit);
                    };
                    let head = &self.clause(ci).head;
                    if bs
                        .iter()
                        .any(|b| !head.iter().any(|a| self.head_holds_ov(&ovb, a, m, b)))
                    {
                        invalid = true;
                        found.blocked.push(blocks[k].n);
                        break;
                    }
                }
            }
            if invalid && !found.collect {
                break;
            }
        }
        if (!invalid || found.collect) && !chain_cut {
            // The node each blocked node is read as, or `u32::MAX`.
            let mut blocked_by: Vec<u32> = vec![u32::MAX; self.nodes.len()];
            for &(i, m) in &blocked_pairs {
                blocked_by[i] = m;
            }
            match self.check_unblocked_complete(ix, &blocked_by, &mut budget, found) {
                Ok(true) => unvalidatable |= found.unread,
                Ok(false) => invalid = true,
                Err(()) => return self.exit_after_cut(invalid, budget.hit),
            }
        }
        if invalid {
            BlockExitVerdict::Invalid
        } else if unvalidatable || (ix.neighbour_head && any_block) {
            BlockExitVerdict::Unvalidatable { truncated: false }
        } else {
            BlockExitVerdict::Validated
        }
    }

    /// #661 (`late1`): every clause holds at every node of the unravelling (see the module
    /// doc), its blocked children read with their blockers' labels (the unravelling's
    /// copies). The wedge skips generating at a node that is blocked when it
    /// is visited and does not come back when the node's labels later grow past its
    /// blocker, so an unblocked node can end without its successors, in a graph that may
    /// hold no block at all. `Ok(false)`: a binding whose head atoms all fail (not a
    /// model). `Err`: a clause without a plan or the budget ran out (unvalidatable).
    fn check_unblocked_complete(
        &self,
        ix: &ValidateIndex,
        blocked_by: &[u32],
        budget: &mut Budget,
        found: &mut Findings,
    ) -> Result<bool, ()> {
        if ix.unplanned {
            return Err(());
        }
        let any_block = blocked_by.iter().any(|&m| m != u32::MAX);
        let nominals = self.nominals.is_some_and(|(_, c)| c > 0);
        let mut complete = true;
        let n_nodes = self.nodes.len();
        let live = |i: usize| {
            let n = HNode(u32::try_from(i).expect("node count fits u32"));
            self.resolve_ro(n) == n && !self.nodes[i].pruned
        };
        // The unravelling's nodes (#753 review, F1): the roots, every unblocked child of a
        // kept node, and for a blocked child the end of its blocker chain, wherever that
        // sits. A blocker can sit under another blocked node (`vA2_min`), so "not under a
        // blocked node" is not the reachable set.
        // A root is a live, unblocked node with no live parent: no parent, a parent that was
        // pruned (a nominal-carrying child is spared by `prune_from`), or a parent merged
        // into this very node (#753 re-review, F3).
        let mut seen = vec![false; n_nodes];
        let mut stack: Vec<usize> = (0..n_nodes)
            .filter(|&i| {
                live(i)
                    && blocked_by[i] == u32::MAX
                    && self.nodes[i].parent.is_none_or(|p| {
                        let p = self.resolve_ro(p).index();
                        p == i || !live(p)
                    })
            })
            .collect();
        for &i in &stack {
            seen[i] = true;
        }
        let mut cand: Vec<usize> = Vec::new();
        'node: while let Some(i) = stack.pop() {
            let n = HNode(u32::try_from(i).expect("node count fits u32"));
            found.reached.push(n);
            let d = &self.nodes[i];
            let mut ov: Overlay<'_> = SmallVec::new();
            // A merge leaves the absorbed nodes' children on them (`prune_from` walks both
            // lists too): they are the survivor's children in the model (#753 review, N1).
            let kids = d.kids.iter().chain(
                d.absorbed
                    .iter()
                    .flat_map(|&a| self.nodes[a.index()].kids.iter()),
            );
            for &k in kids {
                let k = self.resolve_ro(k);
                let ki = k.index();
                let next = if blocked_by[ki] == u32::MAX {
                    ki
                } else {
                    let m = blocked_by[ki] as usize;
                    ov.push((k, self.nodes[m].labels.as_slice()));
                    m
                };
                if next < n_nodes && !seen[next] && live(next) {
                    seen[next] = true;
                    stack.push(next);
                }
            }
            // Value disjointness has no clause id; read it as the clauses it stands for.
            if d.labels.iter().any(|&c| {
                self.values_for(c.index())
                    .is_some_and(|v| v.first_partner(c, &d.labels).is_some())
            }) {
                return Ok(false);
            }
            cand.clear();
            // The roles matching reads here (`enumerate_ov`).
            let mut roles: SmallVec<[Role; 8]> = d.edges.iter().map(|&(r, _)| r).collect();
            roles.extend(d.preds.iter().map(|&(r, _)| r.flip()));
            roles.sort_unstable();
            roles.dedup();
            for part in ix.parts() {
                part.unanchored(&roles, self.sub_roles.as_ref(), &mut cand);
                cand.extend(part.anchored(&d.labels));
            }
            // The step budget observes this order. It must not depend on how the clauses
            // are split over the parts.
            cand.sort_unstable();
            cand.dedup();
            for &ci in &cand {
                if !budget.step() {
                    return Err(());
                }
                // A head class that holds at the centre satisfies every binding.
                let holds = |a: &Atom| matches!(*a, Atom::Class(c, X) if d.has(c));
                if self.clause(ci).head.iter().any(holds) {
                    continue;
                }
                let Some(bs) = self.match_ov(&ov, ci, n, budget) else {
                    return Err(());
                };
                let head = &self.clause(ci).head;
                for b in &bs {
                    if head.iter().any(|a| self.head_holds_ov(&ov, a, n, b)) {
                        continue;
                    }
                    // A head atom that reads a copy's own neighbourhood (an `∃`/`≥`/`≤` on a
                    // copy-bound variable, a role or `≈` atom touching one) cannot be read
                    // off the blocked child: the copy's neighbours are its blocker's. Such a
                    // failure makes the exit unvalidatable (#753 review, F2 and N3); any
                    // other failure, class atoms on a copy included (read with the
                    // blocker's labels), is a violation.
                    let copy = |v: Var| {
                        resolve_var(v, n, b).is_some_and(|t| {
                            let t = self.resolve_ro(t);
                            ov.iter().any(|(o, _)| *o == t)
                        })
                    };
                    let unreadable = head.iter().any(|a| match *a {
                        Atom::Exists(_, _, v)
                        | Atom::AtLeast(_, _, _, v)
                        | Atom::AtMost(_, _, _, v) => copy(v),
                        Atom::Role(_, u, v) | Atom::Equal(u, v) => copy(u) || copy(v),
                        Atom::Class(..) => false,
                    }) || (nominals
                        && any_block
                        && b.iter().any(|&(_, t)| {
                            let t = self.resolve_ro(t);
                            !ov.iter().any(|(o, _)| *o == t) && self.is_absent(t, blocked_by)
                        }));
                    if found.collect {
                        // Any copy here can have a part in it, or `n` was never expanded.
                        found.blocked.extend(ov.iter().map(|&(k, _)| k));
                        if !unreadable {
                            found.open.push(n);
                            complete = false;
                        }
                        continue 'node;
                    }
                    if !unreadable {
                        return Ok(false);
                    }
                    found.unread = true;
                }
            }
        }
        // Safety net (#753 approval): a live, unblocked node the walk never reached, with no
        // blocked or pruned ancestor, is a hole in the walk (a parent cycle with no root
        // would be one). It cannot be called checked, so the exit is unvalidatable.
        for i in 0..n_nodes {
            if seen[i] || !live(i) || blocked_by[i] != u32::MAX {
                continue;
            }
            let mut a = i;
            let mut covered = false;
            for _ in 0..n_nodes {
                if !budget.step() {
                    return Err(());
                }
                let Some(p) = self.nodes[a].parent else { break };
                a = self.resolve_ro(p).index();
                if blocked_by[a] != u32::MAX || self.nodes[a].pruned {
                    covered = true;
                    break;
                }
            }
            if !covered {
                found.unread = true;
                break;
            }
        }
        Ok(complete)
    }

    /// The verdict when a match gave up: a clause without a plan or the budget.
    #[allow(clippy::unused_self)]
    fn exit_after_cut(&self, invalid: bool, truncated: bool) -> BlockExitVerdict {
        if invalid {
            BlockExitVerdict::Invalid
        } else {
            BlockExitVerdict::Unvalidatable { truncated }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        Atom, BlockExitVerdict, DlClause, HNode, HyperEngine, HyperResult, Refuse, X,
    };
    use super::{BLOCKER_HOP_LIMIT, Budget, Findings, VALIDATE_STEP_BUDGET, ValidateIndex};
    use owl_dl_core::clause::Var;
    use owl_dl_core::ir::{ClassId, Role, RoleId};

    fn cls(i: u32) -> ClassId {
        ClassId::new(i)
    }
    fn role(i: u32) -> Role {
        Role::Named(RoleId::new(i))
    }
    const Y: Var = 1;

    /// `pair2` (#661) in clause form, without its `∃S.X ⊑ ⊥` (a bare engine decides
    /// that one `Unsat`). Q=0 P=1 A=2 B=3 D1=4 D2=5 X=6 F=7; R=0 S=1 T=2.
    /// `Q ⊑ P ⊓ ∃S.P`, `P ⊑ ∃R.A`, `A ⊑ ∃T.(D1 ⊔ D2)`, `∃T.D1 ⊑ B`, `∃T.D2 ⊑ B`,
    /// `∃R.B ⊑ X`. The engine expands the S-side first: its `A` node takes `D1` below it
    /// and gets `B`. The root's R-child `{A}` then has a T-child `{F}`, blocked by the
    /// S-side's `{F, D1}` with parents `{A} ⊆ {A, B}`. Its copy carries `D1`, so
    /// `∃T.D1 ⊑ B` needs `B` at the root's R-child, which the graph lacks: not a model
    /// (the answer, `Q` satisfiable, happens to be right).
    #[allow(clippy::many_single_char_names)]
    fn pair2(reads_t: bool) -> Vec<DlClause> {
        let c = |body: Vec<Atom>, head: Vec<Atom>| DlClause { body, head };
        let (r, s, t) = (role(0), role(1), role(2));
        let v = vec![
            c(vec![Atom::Class(cls(0), X)], vec![Atom::Class(cls(1), X)]),
            c(
                vec![Atom::Class(cls(0), X)],
                vec![Atom::Exists(s, cls(1), X)],
            ),
            c(
                vec![Atom::Class(cls(1), X)],
                vec![Atom::Exists(r, cls(2), X)],
            ),
            c(
                vec![Atom::Class(cls(2), X)],
                vec![Atom::Exists(t, cls(7), X)],
            ),
            c(
                vec![Atom::Class(cls(7), X)],
                vec![Atom::Class(cls(4), X), Atom::Class(cls(5), X)],
            ),
            c(
                vec![Atom::Role(t, X, Y), Atom::Class(cls(4), Y)],
                vec![Atom::Class(cls(3), X)],
            ),
            c(
                vec![Atom::Role(t, X, Y), Atom::Class(cls(5), Y)],
                vec![Atom::Class(cls(3), X)],
            ),
            c(
                vec![Atom::Role(r, X, Y), Atom::Class(cls(3), Y)],
                vec![Atom::Class(cls(6), X)],
            ),
        ];
        if reads_t {
            v
        } else {
            // Nothing reads a T-child's class: the surplus `D1` is unread.
            v.into_iter()
                .filter(|cl| {
                    !cl.body
                        .iter()
                        .any(|a| matches!(a, Atom::Role(r, ..) if *r == t))
                })
                .collect()
        }
    }

    fn engine(clauses: &[DlClause]) -> HyperEngine<'_> {
        let mut e = HyperEngine::new(clauses, cls(0)).with_double_blocking();
        // The check is tested on the subset blocks #754's guard (default on) refuses.
        e.equal_parent_labels = false;
        e
    }

    #[test]
    fn shared_prefix_matches_full_validation_at_each_cut() {
        use super::super::{build_clause_index_delta, build_clause_indexes, build_disjoint_pairs};
        use std::sync::Arc;

        // Both probes start with the same five clauses. Only one suffix
        // reads the surplus label on the blocked child.
        let clauses = pair2(true);
        let base = &clauses[..5];
        let indexes = Arc::new(build_clause_indexes(base, None));
        let pairs = Arc::new(build_disjoint_pairs(base));
        assert!(indexes.validation.get().is_none());
        for reads in [false, true, false] {
            let all = pair2(reads);
            let extra = &all[base.len()..];
            let mut e = HyperEngine::new_with_prebuilt_extras(
                base,
                extra,
                cls(0),
                Arc::clone(&indexes),
                Arc::clone(&pairs),
                build_clause_index_delta(base.len(), extra, None),
            )
            .with_double_blocking();
            e.equal_parent_labels = false;
            e.enable_block_validation();
            assert_eq!(e.decide(64), HyperResult::Sat);
            let expected = if reads {
                BlockExitVerdict::Invalid
            } else {
                BlockExitVerdict::Validated
            };
            assert_eq!(e.last_block_verdict(), Some(expected));
            let shared = e.block_validate_index.as_ref().expect("recorded index");
            assert!(Arc::ptr_eq(
                shared.prefix.as_ref().expect("prefix"),
                indexes.validation.get().expect("shared index")
            ));
            let flat = ValidateIndex::build(&e);
            for limit in 0..=128 {
                assert_eq!(
                    e.validate_blocks_with(shared, limit),
                    e.validate_blocks_with(&flat, limit),
                    "reads={reads} limit={limit}"
                );
            }
        }
    }

    #[test]
    fn dense_probe_heads_are_never_shared() {
        use super::super::{build_clause_indexes, build_disjoint_pairs, index_extra_clause};
        use std::sync::Arc;

        let base = &pair2(false)[..1];
        let mut indexes = build_clause_indexes(base, None);
        let probe = |head| DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![head],
        };
        index_extra_clause(
            &mut indexes,
            base.len(),
            &probe(Atom::Class(cls(1), X)),
            None,
        );
        let indexes = Arc::new(indexes);
        for reads in [true, false] {
            let mut clauses = base.to_vec();
            clauses.push(probe(if reads {
                Atom::AtMost(role(0), Some(cls(2)), 1, X)
            } else {
                Atom::Class(cls(1), X)
            }));
            let e = HyperEngine::new_with_prebuilt(
                &clauses,
                cls(0),
                Arc::clone(&indexes),
                Arc::new(build_disjoint_pairs(&clauses)),
            );
            let ix = ValidateIndex::for_engine(&e);
            assert_eq!(ix.back_readable, reads);
            assert_eq!(ix.head_amq.contains_key(&cls(2)), reads);
        }
    }

    /// Everything the check could touch, raw: labels, edges, predecessors, `≤` lists,
    /// parents, the union-find cells (path halving would show here), the witness cache,
    /// the matcher's counters and the search statistics.
    fn fingerprint(e: &HyperEngine<'_>) -> String {
        let nodes: Vec<_> = e
            .nodes
            .iter()
            .map(|n| {
                (
                    n.labels.clone(),
                    n.edges.clone(),
                    n.preds.clone(),
                    n.at_most.clone(),
                    n.parent,
                    n.pruned,
                )
            })
            .collect();
        let reps: Vec<_> = e.representative.iter().map(std::cell::Cell::get).collect();
        format!(
            "{nodes:?}|{reps:?}|{:?}|{}|{}|{:?}|{:?}",
            e.block_witness,
            e.match_steps.get(),
            e.match_deadline_hit.get(),
            e.stats,
            e.last_block_verdict
        )
    }

    /// The block's copy carries a class a clause reads at its parent: invalid.
    #[test]
    fn a_subset_block_read_at_the_parent_is_invalid() {
        let clauses = pair2(true);
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Invalid);
    }

    /// Decide `clauses` as a caller that drops an invalid `Sat` does, with and without the
    /// second search.
    fn probe(clauses: &[DlClause], repair: bool) -> (HyperResult, HyperEngine<'_>) {
        let build = || {
            let mut e = engine(clauses);
            e.enable_block_validation();
            if repair {
                e.enable_invalid_repair(true);
            }
            e
        };
        HyperEngine::probe_with_fallback(build, 64, None, None)
    }

    /// #896: the second search is charged to the caller's limit, and not begun past it.
    #[test]
    fn a_repair_is_charged_and_ends_with_the_limit() {
        use crate::check_time::CheckTime;
        use std::{sync::Arc, time::Duration};
        let clauses = pair2(true);
        let probe = |time: &Arc<CheckTime>| {
            let build = || {
                let mut e = engine(&clauses);
                e.enable_block_validation();
                e.enable_invalid_repair(true);
                e.limit_repair_time(Arc::clone(time));
                e
            };
            let (r, e) = HyperEngine::probe_with_fallback(build, 64, None, None);
            assert_eq!(r, HyperResult::Sat);
            e.last_block_verdict()
        };
        let hour = Duration::from_secs(3600);
        let time = Arc::new(CheckTime::new(hour));
        assert_eq!(probe(&time), Some(BlockExitVerdict::Validated));
        assert!(time.left() < hour);
        let none = Arc::new(CheckTime::new(Duration::ZERO));
        assert_eq!(probe(&none), Some(BlockExitVerdict::Invalid));
    }

    /// #896: refusing the one block at fault gives a model, and the rest of the graph
    /// keeps its blocks.
    #[test]
    fn an_invalid_model_is_repaired() {
        let clauses = pair2(true);
        let (r, e) = probe(&clauses, false);
        assert_eq!(r, HyperResult::Sat);
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Invalid));
        let (r, e) = probe(&clauses, true);
        assert_eq!(r, HyperResult::Sat);
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Validated));
        assert!(e.repair_work > 0);
        let refused = e.equal_only.as_ref().expect("the second search");
        assert!(refused.iter().filter(|&&r| r != Refuse::None).count() < e.nodes.len());
    }

    /// The same frame with the lost consequence made a clash at the root, whichever of
    /// `D1`, `D2` is chosen: the second search proves the class empty.
    #[test]
    fn a_repair_can_prove_the_class_empty() {
        let mut clauses = pair2(true);
        // `Q ⊓ X ⊑ ⊥`.
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(0), X), Atom::Class(cls(6), X)],
            head: vec![],
        });
        let (r, e) = probe(&clauses, false);
        assert_eq!(r, HyperResult::Sat, "the wrong answer");
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Invalid));
        assert_eq!(probe(&clauses, true).0, HyperResult::Unsat);
    }

    /// Negative: what the second search cannot validate does not replace the first answer.
    /// The `∃` on a neighbour makes every graph with a block unvalidatable, and the endless
    /// `T`-chain always has one.
    #[test]
    fn an_unvalidated_second_answer_is_not_taken() {
        let mut clauses = pair2(true);
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(2), X), Atom::Role(role(2), X, Y)],
            head: vec![Atom::Exists(role(2), cls(7), Y)],
        });
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(7), X)],
            head: vec![Atom::Exists(role(2), cls(7), X)],
        });
        let (r, e) = probe(&clauses, false);
        assert_eq!(r, HyperResult::Sat);
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Invalid));
        let (r, e) = probe(&clauses, true);
        assert_eq!(r, HyperResult::Sat);
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Invalid));
        assert!(e.equal_only.is_none(), "the first engine");
    }

    /// Where the clauses leave something out, only an `Unsat` of the second search counts:
    /// its model stays the caller's to decide, and lends no class its labels.
    #[test]
    fn a_repaired_model_of_partial_clauses_is_not_taken() {
        let known = std::sync::Arc::new(super::super::VerifiedNodes::new(cls(0)));
        let ask = |clauses: &[DlClause], sat: bool| {
            let build = || {
                let mut e = engine(clauses);
                e.enable_block_validation();
                e.enable_invalid_repair(sat);
                e.share_verified_nodes(std::sync::Arc::clone(&known), cls(6));
                e
            };
            let (r, e) = HyperEngine::probe_with_fallback(build, 64, None, None);
            (r, e.last_block_verdict(), e.borrowed_labels.is_some())
        };
        let mut clauses = pair2(true);
        let invalid = (HyperResult::Sat, Some(BlockExitVerdict::Invalid), false);
        assert_eq!(ask(&clauses, false), invalid);
        assert!(known.get(cls(6)).is_none(), "left nothing");
        assert_eq!(
            ask(&clauses, true),
            (HyperResult::Sat, Some(BlockExitVerdict::Validated), false)
        );
        assert!(known.get(cls(6)).is_some());
        assert_eq!(ask(&clauses, false), invalid, "nor takes what is there");
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(0), X), Atom::Class(cls(6), X)],
            head: vec![],
        });
        assert_eq!(ask(&clauses, false).0, HyperResult::Unsat);
    }

    /// The second search stops after a multiple of the first one's clause matches.
    #[test]
    fn the_second_search_is_bounded_by_the_first() {
        use super::super::{LEAST_REPAIR_MATCHES, MOST_REPAIR_MATCHES};
        let clauses = copies(3);
        let (_, first) = probe(&clauses, false);
        assert_eq!(first.most_matches, u64::MAX);
        let (_, second) = probe(&clauses, true);
        assert!(second.equal_only.is_some());
        let base = first.stats().match_attempts.max(LEAST_REPAIR_MATCHES);
        assert_eq!(second.most_matches, base * MOST_REPAIR_MATCHES);
        // A limit of the caller's holds for the second one too.
        let build = || {
            let mut e = engine(&clauses);
            e.enable_block_validation();
            e.enable_invalid_repair(false);
            e.stop_after_matches(base);
            e
        };
        let (_, limited) = HyperEngine::probe_with_fallback(build, 64, None, None);
        assert_eq!(limited.most_matches, base);

        let needed = first.stats().match_attempts;
        for (most, answer) in [
            (needed, HyperResult::Sat),
            (needed / 2, HyperResult::Stalled),
        ] {
            let mut e = engine(&clauses);
            e.most_matches = most;
            assert_eq!(e.decide(64), answer);
        }
    }

    /// `n` independent copies of the frame of [`pair2`], each with its own names, all
    /// started from the root.
    fn copies(n: u32) -> Vec<DlClause> {
        let mut out = Vec::new();
        for i in 0..n {
            let start = cls(1000 + i * 100);
            out.push(DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(role(100 + i * 10), start, X)],
            });
            let shift = |a: &Atom| match *a {
                Atom::Class(c, v) => Atom::Class(cls(1000 + i * 100 + c.index()), v),
                Atom::Role(r, u, v) => Atom::Role(shift_role(r, i), u, v),
                Atom::Exists(r, c, v) => {
                    Atom::Exists(shift_role(r, i), cls(1000 + i * 100 + c.index()), v)
                }
                other => other,
            };
            for c in pair2(true) {
                out.push(DlClause {
                    body: c.body.iter().map(shift).collect(),
                    head: c.head.iter().map(shift).collect(),
                });
            }
        }
        out
    }

    fn shift_role(r: Role, i: u32) -> Role {
        let moved = role(100 + i * 10 + 1 + r.role_id().index());
        if r.is_inverse() { moved.flip() } else { moved }
    }

    /// A cut on the way to the first answer stays reported when the second replaces it, and
    /// such a model leaves nothing for other classes.
    #[test]
    fn a_repair_keeps_the_mark_of_a_cut() {
        let clauses = pair2(true);
        for cut in [false, true] {
            let known = std::sync::Arc::new(super::super::VerifiedNodes::new(cls(0)));
            let build = || {
                let mut e = engine(&clauses);
                e.enable_block_validation();
                e.enable_invalid_repair(true);
                e.share_verified_nodes(std::sync::Arc::clone(&known), cls(500));
                e
            };
            let decide = |e: &mut HyperEngine<'_>, end| {
                let r = e.decide_with_deadline(64, end);
                e.refire_cut |= cut && e.equal_only.is_none();
                r
            };
            let (r, e) = HyperEngine::probe_attempts(build, None, None, false, decide);
            assert_eq!(r, HyperResult::Sat);
            assert!(e.equal_only.is_some(), "the second search");
            assert_eq!(e.refire_cut(), cut);
            assert_eq!(known.get(cls(1)).is_none(), cut);
        }
    }

    /// The repair is for a few blocks: with many at fault the first answer stands.
    #[test]
    fn a_repair_of_many_blocks_is_not_tried() {
        for (n, repaired) in [(1, true), (2, true), (20, false)] {
            let clauses = copies(n);
            let (r, e) = probe(&clauses, true);
            assert_eq!(r, HyperResult::Sat);
            let expected = if repaired {
                BlockExitVerdict::Validated
            } else {
                BlockExitVerdict::Invalid
            };
            assert_eq!(e.last_block_verdict(), Some(expected), "{n}");
            assert_eq!(e.equal_only.is_some(), repaired, "{n}");
        }
    }

    /// A class with a node in an earlier repaired model needs no repair of its own, and its
    /// labels are that node's. A class that is in none gets one.
    #[test]
    fn a_class_seen_in_a_repaired_model_borrows_its_node() {
        let known = std::sync::Arc::new(super::super::VerifiedNodes::new(cls(0)));
        let clauses = pair2(true);
        let ask = |class| {
            let build = || {
                let mut e = engine(&clauses);
                e.enable_block_validation();
                e.enable_invalid_repair(true);
                e.share_verified_nodes(std::sync::Arc::clone(&known), class);
                e
            };
            HyperEngine::probe_with_fallback(build, 64, None, None).1
        };
        let first = ask(cls(500));
        assert!(first.equal_only.is_some() && first.borrowed_labels.is_none());
        assert_eq!(
            first.last_block_verdict(),
            Some(BlockExitVerdict::Validated)
        );
        let seen = *first.nodes[0]
            .labels
            .iter()
            .chain(&first.nodes[1].labels)
            .find(|&&c| c != cls(0))
            .expect("a class");
        let second = ask(seen);
        assert!(second.equal_only.is_none(), "searched again");
        assert_eq!(
            second.last_block_verdict(),
            Some(BlockExitVerdict::Validated)
        );
        let labels = second.satisfiability_labels(cls(0)).expect("a model");
        assert!(labels.contains(&seen) && !labels.contains(&cls(0)));
        assert!(
            first.nodes.iter().any(|n| {
                labels.iter().all(|c| n.labels.contains(c))
                    && n.labels.iter().all(|c| *c == cls(0) || labels.contains(c))
            }),
            "not a node of the model"
        );
        assert!(ask(cls(501)).borrowed_labels.is_none());
    }

    /// Negative: nothing is left behind by a graph that is not a model, wherever it fails.
    #[test]
    fn an_invalid_model_shares_no_node() {
        // One with a wrong block, and one with a clause that fails at the second node read.
        let open = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(role(0), cls(1), X)],
            },
            DlClause {
                body: vec![],
                head: vec![Atom::Class(cls(2), X)],
            },
        ];
        for (clauses, breaks) in [(pair2(true), false), (open, true)] {
            let known = std::sync::Arc::new(super::super::VerifiedNodes::new(cls(0)));
            let mut e = engine(&clauses);
            e.share_verified_nodes(std::sync::Arc::clone(&known), cls(0));
            assert_eq!(e.decide(64), HyperResult::Sat);
            if breaks {
                assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
                e.nodes[1].labels.retain(|c| *c != cls(2));
            }
            assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Invalid);
            e.leave_verified_nodes();
            for c in 0..20 {
                assert!(known.get(cls(c)).is_none(), "{breaks} {c}");
            }
        }
    }

    /// The query class is no class of the ontology, and the smallest node is kept.
    #[test]
    fn shared_nodes_leave_out_the_query_and_prefer_few_labels() {
        let known = super::super::VerifiedNodes::new(cls(0));
        known.add(&[cls(0), cls(1), cls(2)]);
        assert!(known.get(cls(0)).is_none());
        assert_eq!(known.get(cls(1)).as_deref(), Some(&[cls(1), cls(2)][..]));
        known.add(&[cls(1)]);
        known.add(&[cls(1), cls(3)]);
        assert_eq!(known.get(cls(1)).as_deref(), Some(&[cls(1)][..]));
        assert_eq!(known.get(cls(2)).as_deref(), Some(&[cls(1), cls(2)][..]));
    }

    /// Clauses with no class at the centre are looked up by the roles of a node's edges:
    /// up the hierarchy, and from both ends of an edge.
    #[test]
    fn a_broken_domain_or_range_is_found_through_the_hierarchy() {
        use owl_dl_core::RoleHierarchyBuilder;
        let (sub, sup) = (role(0), role(1));
        for (centre, seen_as) in [(0, sup), (1, sup.flip())] {
            // `Q ⊑ ∃R.A`, `R ⊑ S`, and the domain or the range of `S` is `D`.
            let clauses = vec![
                DlClause {
                    body: vec![Atom::Class(cls(0), X)],
                    head: vec![Atom::Exists(sub, cls(1), X)],
                },
                DlClause {
                    body: vec![Atom::Role(seen_as, X, Y)],
                    head: vec![Atom::Class(cls(2), X)],
                },
            ];
            let mut roles = RoleHierarchyBuilder::with_roles(2);
            roles.add_sub_role(sub.role_id(), sup.role_id());
            let mut e = HyperEngine::new(&clauses, cls(0))
                .with_sub_roles(roles.build())
                .with_double_blocking();
            assert_eq!(e.decide(64), HyperResult::Sat);
            assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
            let labels = &mut e.nodes[centre].labels;
            assert!(labels.contains(&cls(2)), "{centre}");
            labels.retain(|c| *c != cls(2));
            assert_eq!(
                e.validate_blocks_now(),
                BlockExitVerdict::Invalid,
                "{centre}"
            );
        }
    }

    /// A clause with neither a class nor a role at the centre is checked at every node.
    #[test]
    fn a_broken_empty_body_is_found() {
        let clauses = vec![DlClause {
            body: vec![],
            head: vec![Atom::Class(cls(2), X)],
        }];
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
        e.nodes[0].labels.retain(|c| *c != cls(2));
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Invalid);
    }

    /// F2: the check writes nothing, so the engine is equal before and after it.
    #[test]
    fn a_validation_leaves_the_engine_unchanged() {
        let clauses = pair2(true);
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let before = fingerprint(&e);
        let _ = e.validate_blocks_now();
        assert_eq!(fingerprint(&e), before);
    }

    /// A body that reaches past a node's neighbours makes every exit holding a block
    /// unvalidatable, equality blocks included (`gp4a`).
    #[test]
    fn a_deep_body_makes_any_block_unvalidatable() {
        let mut clauses = pair2(false);
        let z: Var = 2;
        // `∃R.∃T.D2 ⊑ D` (D = 8): a role atom between two non-`X` variables.
        clauses.push(DlClause {
            body: vec![
                Atom::Role(role(0), X, Y),
                Atom::Role(role(2), Y, z),
                Atom::Class(cls(5), z),
            ],
            head: vec![Atom::Class(cls(8), X)],
        });
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(
            e.validate_blocks_now(),
            BlockExitVerdict::Unvalidatable { truncated: false }
        );
    }

    /// The same shape with nothing reading a T-child's class: the copy's surplus is
    /// unread, and the exit is validated.
    #[test]
    fn a_block_no_clause_can_read_is_validated() {
        let clauses = pair2(false);
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
    }

    /// The first pair block of the final graph, as the check finds it: `(n, np, m, mp)`.
    fn first_block(e: &HyperEngine<'_>) -> (HNode, HNode, HNode, HNode) {
        let mut budget = Budget {
            steps: 0,
            limit: u64::MAX,
            hit: false,
        };
        for i in 0..e.nodes.len() {
            let n = HNode(u32::try_from(i).expect("node index fits u32"));
            if e.resolve_ro(n) != n || e.nodes[i].pruned {
                continue;
            }
            if let Ok(Some(m)) = e.blocker_ro(n, &mut budget) {
                let np = e.nodes[i].parent.expect("a blocked node has a parent");
                let mp = e.nodes[m.index()].parent.expect("a blocker has a parent");
                return (n, np, m, mp);
            }
        }
        panic!("no pair block in the graph");
    }

    /// `pair2` with nothing reading a T-child's class, decided: one non-equality block that
    /// the check validates (`a_block_no_clause_can_read_is_validated`). The hand-built
    /// tests below change one thing about that block.
    fn validated_engine(clauses: &[DlClause]) -> HyperEngine<'_> {
        let mut e = engine(clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
        e
    }

    const UNVALIDATABLE: BlockExitVerdict = BlockExitVerdict::Unvalidatable { truncated: false };

    /// EDGE: the blocked node hangs from its parent by more roles than the blocker does, so
    /// the copy's edge is not the blocker's.
    #[test]
    fn a_block_whose_edge_roles_differ_is_unvalidatable() {
        let clauses = pair2(false);
        let mut e = validated_engine(&clauses);
        let (n, np, ..) = first_block(&e);
        e.nodes[np.index()].edges.push((role(1), n));
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }

    /// TREE: the blocked node has an edge to a node that is neither its parent nor its
    /// child, so the graph around it is not a tree.
    #[test]
    fn a_block_with_an_edge_outside_the_tree_is_unvalidatable() {
        let clauses = pair2(false);
        let mut e = validated_engine(&clauses);
        let (n, np, ..) = first_block(&e);
        assert_ne!(np, HNode(0));
        e.nodes[n.index()].edges.push((role(1), HNode(0)));
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }

    /// DEAD: the blocker's parent was pruned, so its labels are not the graph's.
    #[test]
    fn a_block_with_a_pruned_blocker_parent_is_unvalidatable() {
        let clauses = pair2(false);
        let mut e = validated_engine(&clauses);
        let (.., mp) = first_block(&e);
        e.nodes[mp.index()].pruned = true;
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }

    /// A blocked node whose parent was merged into another node is judged with the survivor.
    #[test]
    fn a_block_under_a_merged_parent_is_judged_with_the_survivor() {
        let c = |body: Vec<Atom>, head: Vec<Atom>| DlClause { body, head };
        let mut clauses = pair2(true);
        // A second S-child of the root in `P`, and `≤1 S` only once a first one has got
        // `X` from its own child: both have children when they are merged.
        clauses.push(c(
            vec![Atom::Class(cls(0), X)],
            vec![Atom::Exists(role(1), cls(8), X)],
        ));
        clauses.push(c(
            vec![Atom::Class(cls(8), X)],
            vec![Atom::Class(cls(1), X)],
        ));
        clauses.push(c(
            vec![Atom::Role(role(1), X, Y), Atom::Class(cls(6), Y)],
            vec![Atom::AtMost(role(1), None, 1, X)],
        ));
        let mut e = engine(&clauses);
        e.equal_parent_labels = true;
        assert_eq!(e.decide(64), HyperResult::Sat);
        let mut budget = Budget::new(VALIDATE_STEP_BUDGET);
        let survivor = (0..e.nodes.len())
            .map(|i| HNode(u32::try_from(i).expect("node index fits u32")))
            .filter(|&n| e.resolve_ro(n) == n && !e.nodes[n.index()].pruned)
            .filter(|&n| matches!(e.blocker_ro(n, &mut budget), Ok(Some(_))))
            .filter_map(|n| e.nodes[n.index()].parent)
            .find(|&p| e.resolve_ro(p) != p)
            .map(|p| e.resolve_ro(p))
            .expect("precondition: a block under a merged parent");
        // The children it took over are its own: the graph is still a tree there.
        assert!(e.tree_edges_only(survivor, HNode(0)));
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
        let labels = &mut e.nodes[survivor.index()].labels;
        assert!(labels.contains(&cls(6)));
        labels.retain(|c| *c != cls(6));
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Invalid);
    }

    /// A budget hit counts as unvalidatable and truncated, never as a verdict: with no
    /// budget, the blocker scan gives up at its first step.
    #[test]
    fn a_check_out_of_budget_is_truncated_not_valid() {
        let clauses = pair2(true);
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let ix = ValidateIndex::build(&e);
        assert_eq!(
            e.validate_blocks_with(&ix, 0),
            BlockExitVerdict::Unvalidatable { truncated: true }
        );
    }

    /// Beside a nominal `pair2`'s violation is still found. Without it (`reads_t` false) the exit
    /// stays unjudged. A deep body keeps it unjudged either way.
    #[test]
    fn a_violation_is_found_beside_a_nominal() {
        let deep = DlClause {
            body: vec![Atom::Role(role(3), X, Y), Atom::Role(role(3), Y, 2)],
            head: vec![Atom::Class(cls(8), X)],
        };
        for (reads_t, want) in [(true, BlockExitVerdict::Invalid), (false, UNVALIDATABLE)] {
            for (deep, want) in [(None, want), (Some(deep.clone()), UNVALIDATABLE)] {
                let mut clauses = pair2(reads_t);
                clauses.extend(deep);
                let mut e = engine(&clauses).with_nominals(20, 1);
                assert_eq!(e.decide(64), HyperResult::Sat);
                assert_eq!(e.validate_blocks_now(), want);
            }
        }
    }

    /// A clause the matcher has no plan for (a head-only atom in its body) never fires, so
    /// the graph may violate it: any block is unvalidatable.
    #[test]
    fn a_clause_with_no_match_plan_makes_any_block_unvalidatable() {
        let mut clauses = pair2(false);
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(7), X), Atom::AtLeast(role(2), None, 1, X)],
            head: vec![Atom::Class(cls(8), X)],
        });
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(e.match_plan(clauses.len() - 1).is_none());
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }

    /// `P ⊑ ∀R.∃R⁻.K` read at the parent (`x1`, #751 review): an `∃` head on the child
    /// variable makes the exit unvalidatable even where (A) and (B) find nothing.
    #[test]
    fn an_exists_head_on_a_neighbour_makes_any_block_unvalidatable() {
        let mut clauses = pair2(false);
        // `R(X, Y) ∧ P(X) → ∃R⁻.K(Y)` (K = 8).
        clauses.push(DlClause {
            body: vec![Atom::Role(role(0), X, Y), Atom::Class(cls(1), X)],
            head: vec![Atom::Exists(role(0).flip(), cls(8), Y)],
        });
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }

    /// F2 on a graph with merges: `≤1 R` folds four R-successors into one. The engine leaves
    /// each merged-away node pointing at the survivor, so one is routed through another
    /// (`a → c → b`, a union-find state `resolve` would compress by path halving). Reading
    /// through it must not compress it.
    #[test]
    fn a_validation_leaves_merged_nodes_unchanged() {
        let c = |body: Vec<Atom>, head: Vec<Atom>| DlClause { body, head };
        let q = || vec![Atom::Class(cls(0), X)];
        let mut clauses: Vec<DlClause> = (1..=4)
            .map(|k| c(q(), vec![Atom::Exists(role(0), cls(k), X)]))
            .collect();
        clauses.push(c(q(), vec![Atom::AtMost(role(0), None, 1, X)]));
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let rep = |i: usize| e.representative[i].get();
        let merged: Vec<usize> = (0..e.representative.len())
            .filter(|&i| rep(i).index() != i)
            .collect();
        let (a, c2) = merged
            .iter()
            .flat_map(|&a| merged.iter().map(move |&c| (a, c)))
            .find(|&(a, c)| a != c && rep(a) == rep(c))
            .expect("precondition: two nodes merged into one survivor");
        e.representative[a].set(HNode(u32::try_from(c2).expect("node index fits u32")));
        let before = fingerprint(&e);
        let _ = e.validate_blocks_now();
        assert_eq!(fingerprint(&e), before);
    }

    /// The label-index path of the blocker lookup (#613 B4; release builds take it from
    /// `LABEL_INDEX_MIN` candidates, debug builds always) finds the same blocker for every
    /// node as the parent-role bucket scan.
    #[test]
    fn the_label_index_finds_the_bucket_scans_blocker() {
        let clauses = pair2(false);
        let mut e = engine(&clauses);
        e.label_index_min = 0;
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert!(
            e.label_index.is_some(),
            "precondition: the label index was built"
        );
        // The witness cache answers first; without it, the lookup takes the index path.
        e.block_witness_on = false;
        let lookup = |e: &HyperEngine<'_>| -> Vec<Option<HNode>> {
            let mut budget = Budget {
                steps: 0,
                limit: u64::MAX,
                hit: false,
            };
            (0..e.nodes.len())
                .map(|i| {
                    e.blocker_ro(
                        HNode(u32::try_from(i).expect("node index fits u32")),
                        &mut budget,
                    )
                    .expect("an unlimited budget")
                })
                .collect()
        };
        let indexed = lookup(&e);
        assert!(indexed.iter().any(Option::is_some), "precondition: a block");
        let saved = e.label_index.take();
        let scanned = lookup(&e);
        e.label_index = saved;
        assert_eq!(indexed, scanned);
    }

    /// The check reads a node as a copy only where the search refused to expand it: also with
    /// nominals, beside which the search refuses more blockers. Random graphs.
    #[test]
    fn the_check_finds_the_blockers_of_the_search() {
        let mut state = 7u32;
        let mut pick = |n: u32| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) % n
        };
        let mut blocked = 0;
        for round in 0..6_000 {
            let nominals = round % 2;
            // Classes 0 to 4, and the nominal 5.
            let mut clauses = vec![DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::Exists(role(0), cls(1), X)],
            }];
            if round % 100 == 3 {
                // A chain of nodes that all have the individual as neighbour, which counts them.
                let c = |c: u32, head: Atom| DlClause {
                    body: vec![Atom::Class(cls(c), X)],
                    head: vec![head],
                };
                clauses.push(c(1, Atom::Exists(role(0), cls(1), X)));
                clauses.push(c(1, Atom::Exists(role(1), cls(5), X)));
                clauses.push(c(5, Atom::AtMost(role(1).flip(), None, 1 + pick(3), X)));
            }
            for _ in 0..5 + pick(8) {
                let (c, d) = (cls(pick(5)), cls(pick(5 + nominals)));
                let any = |r: Role, flip: u32| if flip == 0 { r.flip() } else { r };
                let r = any(role(pick(2)), pick(3));
                let on_x = vec![Atom::Class(c, X)];
                let (body, head) = match pick(7) {
                    0..=2 => (on_x, Atom::Exists(r, d, X)),
                    3 => (vec![Atom::Role(r, X, Y), on_x[0]], Atom::Class(d, Y)),
                    4 => (on_x, Atom::Class(d, X)),
                    5 => (on_x, Atom::AtMost(r, None, 1 + pick(2), X)),
                    _ => (
                        vec![Atom::Role(r, X, Y), Atom::Class(c, Y)],
                        Atom::Class(d, X),
                    ),
                };
                let head = vec![head];
                clauses.push(DlClause { body, head });
            }
            let mut e = HyperEngine::new(&clauses, cls(0))
                .with_double_blocking()
                .with_nominals(5, nominals);
            e.inverse_func_merge = round % 200 >= 100;
            e.most_matches = 2_000;
            if e.decide(64) != HyperResult::Sat {
                continue;
            }
            // The one refusal the check leaves out, and the parent's labels, which it reads
            // from the survivor of a merge.
            e.parent_refused = None;
            let ids =
                (0..e.nodes.len()).map(|i| HNode(u32::try_from(i).expect("node index fits u32")));
            let ids: Vec<HNode> = ids.collect();
            let whole = |p: HNode| e.resolve_ro(p) == p;
            if !ids
                .iter()
                .all(|n| e.nodes[n.index()].parent.is_none_or(whole))
            {
                continue;
            }
            e.nodes.sync();
            for n in ids {
                if e.resolve_ro(n) != n || e.nodes[n.index()].pruned {
                    continue;
                }
                let order = e.nodes[n.index()].order;
                let search = e.blocked_scan_with::<false>(n, order, false, &mut false, &mut false);
                let check = e
                    .blocker_ro(n, &mut Budget::new(u64::MAX))
                    .expect("no limit");
                assert_eq!(
                    check.is_some(),
                    search.is_some(),
                    "{round} {n:?} {clauses:?}"
                );
                blocked += usize::from(check.is_some());
            }
        }
        assert!(blocked > 1_000, "{blocked}");
    }

    /// A failure next to an individual counts only if the unravelling has all its nodes. `N` is
    /// a neighbour of the nominal from outside its tree.
    #[test]
    fn a_neighbour_the_unravelling_lacks_breaks_nothing() {
        let mut e = engine(&[]).with_nominals(20, 1);
        let ids: Vec<HNode> = (0..4).map(|_| e.new_node()).collect();
        for w in ids.windows(2) {
            e.set_parent(w[1], w[0]);
        }
        let mut by = vec![u32::MAX; e.nodes.len()];
        assert!(ids.iter().all(|&n| !e.is_absent(n, &by)));
        // Blocked, and below a blocked node.
        by[ids[1].index()] = 0;
        let absent: Vec<bool> = ids.iter().map(|&n| e.is_absent(n, &by)).collect();
        assert_eq!(absent, [false, true, true, true]);
        // An individual is always there, and so is what hangs below it.
        e.nodes[ids[2].index()].labels.push(cls(20));
        let absent: Vec<bool> = ids.iter().map(|&n| e.is_absent(n, &by)).collect();
        assert_eq!(absent, [false, true, false, false]);
    }

    /// The same in the whole check: `N ⊓ ∃U ⊑ D` fails at the individual through its edge to the
    /// root, not through one to a blocked node.
    #[test]
    fn a_blocked_neighbour_of_an_individual_breaks_nothing() {
        let u = role(3);
        let mut clauses = pair2(false);
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(20), X), Atom::Role(u, X, Y)],
            head: vec![Atom::Class(cls(9), X)],
        });
        for (blocked, want) in [(true, UNVALIDATABLE), (false, BlockExitVerdict::Invalid)] {
            let mut e = engine(&clauses).with_nominals(20, 1);
            assert_eq!(e.decide(64), HyperResult::Sat);
            let ids =
                (0..e.nodes.len()).map(|i| HNode(u32::try_from(i).expect("node index fits u32")));
            let is_blocked = |&n: &HNode| {
                let found = e.blocker_ro(n, &mut Budget::new(u64::MAX));
                found.expect("no limit").is_some() == blocked
            };
            let to = ids.into_iter().find(is_blocked).expect("such a node");
            let individual = e.new_node();
            e.nodes[individual.index()].labels.push(cls(20));
            e.nodes[individual.index()].edges.push((u, to));
            e.nodes[to.index()].preds.push((u, individual));
            assert_eq!(e.validate_blocks_now(), want);
        }
    }

    /// The matcher's cut (#751 review F3): on `pair2`, every budget below the one that
    /// lets the check finish (and find the block invalid) is a cut, wherever it lands. The
    /// limits past the blocker scan land in rule A's match, the one path where a cut read
    /// as "nothing violated" would turn into `Validated`.
    #[test]
    fn a_cut_in_the_match_is_truncated_not_valid() {
        let clauses = pair2(true);
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let ix = ValidateIndex::build(&e);
        let full = (0..100_000)
            .find(|&l| e.validate_blocks_with(&ix, l) == BlockExitVerdict::Invalid)
            .expect("the check finishes within 100,000 steps");
        // The blocker scans alone, without the rules: their cost is below `full`.
        let mut scan = Budget {
            steps: 0,
            limit: u64::MAX,
            hit: false,
        };
        for i in 0..e.nodes.len() {
            let _ = e.blocker_ro(
                HNode(u32::try_from(i).expect("node index fits u32")),
                &mut scan,
            );
        }
        assert!(
            scan.steps < full,
            "precondition: rule A's match costs steps ({} vs {full})",
            scan.steps
        );
        for l in 0..full {
            assert_eq!(
                e.validate_blocks_with(&ix, l),
                BlockExitVerdict::Unvalidatable { truncated: true },
                "limit {l} of {full}"
            );
        }
    }

    /// The neighbour-head rule's other arms (#751 review F4): a `≤` or a `≥` head on the
    /// child variable of a clause centred on the parent.
    #[test]
    fn a_counting_head_on_a_neighbour_makes_any_block_unvalidatable() {
        for head in [
            Atom::AtMost(role(2), None, 5, Y),
            Atom::AtLeast(role(2), Some(cls(8)), 1, Y),
        ] {
            let mut clauses = pair2(false);
            // `R(X, Y) ∧ P(X) → head(Y)`.
            clauses.push(DlClause {
                body: vec![Atom::Role(role(0), X, Y), Atom::Class(cls(1), X)],
                head: vec![head],
            });
            let mut e = engine(&clauses);
            assert_eq!(e.decide(64), HyperResult::Sat, "{head:?}");
            assert_eq!(e.validate_blocks_now(), UNVALIDATABLE, "{head:?}");
        }
    }

    /// `A ⊑ ≥2 R.B` on the root, nothing else: the graph the engine builds is complete.
    fn at_least_root() -> Vec<DlClause> {
        vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::AtLeast(role(0), Some(cls(1)), 2, X)],
        }]
    }

    /// #753's completeness half: a `≥` head whose successors are gone, in a graph with no
    /// block at all (the #754 shape: a node left unexpanded), is invalid.
    #[test]
    fn an_unexpanded_at_least_head_is_invalid_without_any_block() {
        let clauses = at_least_root();
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
        // Unexpand the root: drop its successors, as if its generation had been skipped.
        let root = HNode(0);
        let kids = std::mem::take(&mut e.nodes[root.index()].kids);
        e.nodes[root.index()].edges.clear();
        for k in kids {
            e.nodes[k.index()].preds.clear();
            e.nodes[k.index()].parent = None;
            e.nodes[k.index()].pruned = true;
        }
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Invalid);
    }

    /// The completeness half counts against the step budget: on a one-node graph the block
    /// scan takes no step, so a zero budget can only run out in the new loop.
    #[test]
    fn the_completeness_check_runs_out_of_budget_as_truncated() {
        let clauses = vec![DlClause {
            body: vec![Atom::Class(cls(0), X)],
            head: vec![Atom::Class(cls(1), X)],
        }];
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.nodes.len(), 1, "a one-node graph");
        let ix = ValidateIndex::build(&e);
        assert_eq!(
            e.validate_blocks_with(&ix, 0),
            BlockExitVerdict::Unvalidatable { truncated: true }
        );
        assert_eq!(
            e.validate_blocks_with(&ix, 100),
            BlockExitVerdict::Validated
        );
    }

    /// A copy that rule (A) leaves out (its node has an edge outside the tree) can still meet
    /// the head of a clause that another copy fires. That is no violation. Without the class
    /// that meets it, it is one.
    #[test]
    fn a_head_met_by_a_copy_that_is_left_out_is_no_violation() {
        let some = |a: u32, r: u32, b: u32| DlClause {
            body: vec![Atom::Class(cls(a), X)],
            head: vec![Atom::Exists(role(r), cls(b), X)],
        };
        let clauses = vec![
            some(0, 1, 2),
            some(0, 2, 2),
            some(2, 0, 1),
            some(2, 0, 4),
            DlClause {
                body: vec![Atom::Role(role(0), X, Y), Atom::Class(cls(5), Y)],
                head: vec![Atom::Exists(role(0), cls(6), X)],
            },
        ];
        for (outside, met, want) in [
            (false, true, UNVALIDATABLE),
            (true, true, UNVALIDATABLE),
            (false, false, BlockExitVerdict::Invalid),
            (true, false, BlockExitVerdict::Invalid),
        ] {
            let mut e = engine(&clauses).with_nominals(20, 1);
            assert_eq!(e.decide(64), HyperResult::Sat);
            let blocker = |i: usize| {
                let n = HNode(u32::try_from(i).expect("node index fits u32"));
                let m = e.blocker_ro(n, &mut Budget::new(u64::MAX));
                m.expect("no limit").map(|m| (n, m))
            };
            let blocked: Vec<(HNode, HNode)> = (0..e.nodes.len()).filter_map(blocker).collect();
            assert_eq!(blocked.len(), 2, "{blocked:?}");
            let individual = e.new_node();
            e.nodes[individual.index()].labels.push(cls(20));
            for (n, m) in blocked {
                let meets = e.nodes[m.index()].labels.contains(&cls(4));
                if !meets {
                    e.nodes[m.index()].labels.push(cls(5));
                    continue;
                }
                if met {
                    e.nodes[m.index()].labels.push(cls(6));
                }
                for x in [n, m].into_iter().filter(|_| outside) {
                    e.nodes[x.index()].edges.push((role(3), individual));
                    e.nodes[individual.index()].preds.push((role(3), x));
                }
            }
            assert_eq!(e.validate_blocks_now(), want, "{outside} {met}");
        }
    }

    /// #753 review N2: a class head that fails only because a copy (read with its blocker's
    /// labels) satisfies the body is a violation, not a copy's neighbourhood. The root
    /// `A` has an `r`-child `k` (`B`) and an `s`-child `g` (`E`); `k` is read as a copy of
    /// `g` with `B`, `C` added, so `R(X, Y) ∧ C(Y) → D(X)` fires at the root and fails. The
    /// same in a pool with nominals: `k` is blocked, but the unravelling has its copy.
    #[test]
    fn a_class_head_failing_through_a_copy_is_invalid() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::AtLeast(role(0), Some(cls(1)), 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::AtLeast(role(1), Some(cls(4)), 1, X)],
            },
            DlClause {
                body: vec![Atom::Role(role(0), X, Y), Atom::Class(cls(2), Y)],
                head: vec![Atom::Class(cls(3), X)],
            },
        ];
        for nominals in [0, 1] {
            let mut e = engine(&clauses).with_nominals(20, nominals);
            assert_eq!(e.decide(64), HyperResult::Sat);
            let root = HNode(0);
            let kids = e.nodes[root.index()].kids.clone();
            assert_eq!(kids.len(), 2, "{kids:?}");
            let has =
                |e: &HyperEngine<'_>, n: HNode, c: u32| e.nodes[n.index()].labels.contains(&cls(c));
            let k = *kids.iter().find(|&&n| has(&e, n, 1)).expect("the r-child");
            let g = *kids.iter().find(|&&n| has(&e, n, 4)).expect("the s-child");
            let ix = ValidateIndex::build(&e);
            let mut blocked_by = vec![u32::MAX; e.nodes.len()];
            let run = |e: &HyperEngine<'_>, blocked_by: &[u32]| {
                let mut budget = Budget {
                    steps: 0,
                    limit: 10_000,
                    hit: false,
                };
                let mut found = Findings::default();
                let r = e.check_unblocked_complete(&ix, blocked_by, &mut budget, &mut found);
                (r, found.unread)
            };
            assert_eq!(
                run(&e, &blocked_by),
                (Ok(true), false),
                "the real graph is a model"
            );
            let labels = &mut e.nodes[g.index()].labels;
            labels.extend([cls(1), cls(2)]);
            labels.sort_unstable();
            labels.dedup();
            blocked_by[k.index()] = g.0;
            assert_eq!(run(&e, &blocked_by), (Ok(false), false));
        }
    }

    /// #753 re-review N3: a failing `∃` on a copy-bound variable reads the copy's own
    /// neighbourhood, which the copy does not have: the failure is left unread, and the
    /// exit is unvalidatable, not validated. The graph of
    /// `a_class_head_failing_through_a_copy_is_invalid`, with `R(X, Y) ∧ C(Y) → ∃S.E(Y)`.
    #[test]
    fn a_neighbourhood_head_failing_through_a_copy_is_unread() {
        let clauses = vec![
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::AtLeast(role(0), Some(cls(1)), 1, X)],
            },
            DlClause {
                body: vec![Atom::Class(cls(0), X)],
                head: vec![Atom::AtLeast(role(1), Some(cls(4)), 1, X)],
            },
            DlClause {
                body: vec![Atom::Role(role(0), X, Y), Atom::Class(cls(2), Y)],
                head: vec![Atom::AtLeast(role(1), Some(cls(4)), 1, Y)],
            },
        ];
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        let root = HNode(0);
        let kids = e.nodes[root.index()].kids.clone();
        let has =
            |e: &HyperEngine<'_>, n: HNode, c: u32| e.nodes[n.index()].labels.contains(&cls(c));
        let k = *kids.iter().find(|&&n| has(&e, n, 1)).expect("the r-child");
        let g = *kids.iter().find(|&&n| has(&e, n, 4)).expect("the s-child");
        let ix = ValidateIndex::build(&e);
        let mut blocked_by = vec![u32::MAX; e.nodes.len()];
        let labels = &mut e.nodes[g.index()].labels;
        labels.extend([cls(1), cls(2)]);
        labels.sort_unstable();
        labels.dedup();
        blocked_by[k.index()] = g.0;
        let mut budget = Budget {
            steps: 0,
            limit: 10_000,
            hit: false,
        };
        let mut found = Findings::default();
        let r = e.check_unblocked_complete(&ix, &blocked_by, &mut budget, &mut found);
        assert_eq!((r, found.unread), (Ok(true), true));
    }

    /// #753 re-review N6: a blocker chain past the hop limit is not read, and the
    /// completeness half is skipped, so the exit is unvalidatable, not invalid. The
    /// validated `pair2` graph, with a label no clause fired on the root (`F ⊑ G`, `F`
    /// added by hand): with the chain read, the root fails it and the exit is invalid; with
    /// a hop limit of 0 every block is past the limit.
    #[test]
    fn a_blocker_chain_past_the_hop_limit_is_unvalidatable() {
        let mut clauses = pair2(false);
        clauses.push(DlClause {
            body: vec![Atom::Class(cls(9), X)],
            head: vec![Atom::Class(cls(10), X)],
        });
        let mut e = validated_engine(&clauses);
        let _ = first_block(&e);
        let labels = &mut e.nodes[0].labels;
        labels.push(cls(9));
        labels.sort_unstable();
        let ix = ValidateIndex::build(&e);
        assert_eq!(
            e.validate_blocks_hops(
                &ix,
                VALIDATE_STEP_BUDGET,
                BLOCKER_HOP_LIMIT,
                &mut Findings::default()
            ),
            BlockExitVerdict::Invalid
        );
        assert_eq!(
            e.validate_blocks_hops(&ix, VALIDATE_STEP_BUDGET, 0, &mut Findings::default()),
            UNVALIDATABLE
        );
    }

    /// #753 approval: the hop-limit boundary. The `pair2` block's chain holds one blocker:
    /// a limit of 1 reads it, a limit of 0 cuts it.
    #[test]
    fn a_one_blocker_chain_passes_at_limit_one_and_is_cut_at_zero() {
        let clauses = pair2(false);
        let e = validated_engine(&clauses);
        let ix = ValidateIndex::build(&e);
        assert_eq!(
            e.validate_blocks_hops(&ix, VALIDATE_STEP_BUDGET, 1, &mut Findings::default()),
            BlockExitVerdict::Validated
        );
        assert_eq!(
            e.validate_blocks_hops(&ix, VALIDATE_STEP_BUDGET, 0, &mut Findings::default()),
            UNVALIDATABLE
        );
    }

    /// #753 approval, the walk's safety net: a parent cycle with no root (hand-built: the
    /// root's parent set to its own child) leaves live nodes the walk never reaches, with no
    /// blocked or pruned ancestor. The exit is unvalidatable, not vacuously validated.
    #[test]
    fn a_node_the_walk_cannot_reach_makes_the_exit_unvalidatable() {
        let clauses = at_least_root();
        let mut e = engine(&clauses);
        assert_eq!(e.decide(64), HyperResult::Sat);
        assert_eq!(e.validate_blocks_now(), BlockExitVerdict::Validated);
        let root = HNode(0);
        let k = e.nodes[root.index()].kids[0];
        e.nodes[root.index()].parent = Some(k);
        assert_eq!(e.validate_blocks_now(), UNVALIDATABLE);
    }
}
