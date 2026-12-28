//! #896: check a wedge `Sat` against its unravelling, for the exits `block_validate` calls
//! unvalidatable (`RUSTDL_WEDGE_DISTRUST_INVALID=2`, default OFF).
//!
//! `block_validate` compares a blocked node with its blocker through stars: a centre and
//! its direct neighbours. A body that reaches further (#892's `deep3` and `role2`) leaves
//! it without an answer. Here every clause is matched on the unravelled tree itself, to
//! the depth its body needs.
//!
//! An occurrence in the unravelling is a path of tree children from a root. A blocked child
//! `n` is entered by its own edge (its parent's roles to `n`) and then read as the end of
//! its blocker chain: that node's labels and children. What a clause centred at an
//! occurrence can see upwards depends only on the last `need - 1` steps above it, so
//! occurrences agreeing on those are checked once. That makes the walk finite. Positions
//! around the centre are kept as "steps up, then children down", so two copies made from
//! one blocker stay two elements, as counting and `≈` require.
//!
//! A clause whose body matches and whose head atoms all fail there is a violation of the
//! interpretation the `Sat` stands for: the graph is not a model. It does not make the
//! answer wrong. Read-only. No verdict for: single blocking, a pool with nominals, an edge
//! outside the tree, a clause with no match plan, or an exhausted step budget.

use super::block_validate::{Budget, ValidateIndex};
use super::{Atom, ClauseMatchPlan, HNode, HyperEngine, Role, Var, X, role_matches};
use smallvec::{SmallVec, smallvec};
use std::collections::{HashMap, HashSet};

mod view;

/// Steps (contexts, clause candidates and neighbours tried) for one exit.
pub(super) const UNRAVEL_STEP_BUDGET: u64 = 1_000_000;

/// Blockers followed for one blocked node.
const HOPS: usize = 64;

/// What the walk found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unravelled {
    /// Every clause holds at every occurrence.
    Holds,
    /// Some clause fails at some occurrence.
    Fails,
    /// Not decided; `truncated` when the step budget ran out.
    Unknown { truncated: bool },
}

/// The centre's child-of-the-graph names, itself first, then its ancestors.
type Context = SmallVec<[HNode; 6]>;

/// An occurrence near the centre: `up` steps towards the root, then `down` children.
/// Normal form: `down` never re-enters the branch `up` came from.
#[derive(Clone, PartialEq, Eq)]
struct Pos {
    up: usize,
    down: SmallVec<[HNode; 4]>,
}

/// A node's tree edges, seen from it.
struct Links {
    own: SmallVec<[Role; 2]>,
    kids: Vec<(HNode, SmallVec<[Role; 2]>)>,
}

/// Why the walk stopped.
enum Stop {
    Budget,
    NotTree,
}

struct Walk<'e, 'c> {
    e: &'e HyperEngine<'c>,
    /// The node each node is read as (itself when unblocked).
    read_as: Vec<HNode>,
    links: Vec<Option<Links>>,
    /// For each node, the length its contexts are cut at: what the clauses that can match
    /// there read, and what its children's contexts take from it.
    needs: Vec<usize>,
    /// For each node, the clauses that can be broken with their centre there.
    todo: Vec<Vec<usize>>,
    /// The clauses with no class atom at the centre (domains and ranges, mostly) whose
    /// first role atom an edge of this role matches.
    by_edge: HashMap<Role, Vec<usize>>,
    /// Those of them with no role atom to go by.
    everywhere: Vec<usize>,
    budget: Budget,
}

impl HyperEngine<'_> {
    /// Check this `Sat` graph's unravelling (see the module doc).
    pub(super) fn check_unravelling(&self, ix: &ValidateIndex, limit: u64) -> Unravelled {
        if !self.double_blocking || self.nominals.is_some_and(|(_, c)| c > 0) {
            return Unravelled::Unknown { truncated: false };
        }
        let mut budget = Budget::new(limit);
        let Some(read_as) = self.blocker_ends(&mut budget) else {
            return Unravelled::Unknown {
                truncated: budget.hit,
            };
        };
        let mut walk = Walk {
            e: self,
            read_as,
            links: (0..self.nodes.len()).map(|_| None).collect(),
            needs: vec![0; self.nodes.len()],
            todo: vec![Vec::new(); self.nodes.len()],
            by_edge: HashMap::new(),
            everywhere: ix
                .parts()
                .flat_map(ValidateIndex::unanchored)
                .copied()
                .filter(|&ci| self.first_role(ci).is_none())
                .collect(),
            budget,
        };
        match walk.run(ix) {
            Ok(false) => Unravelled::Fails,
            Ok(true) if !ix.has_unplanned() => Unravelled::Holds,
            Ok(true) | Err(Stop::NotTree) => Unravelled::Unknown { truncated: false },
            Err(Stop::Budget) => Unravelled::Unknown { truncated: true },
        }
    }

    fn is_live(&self, n: HNode) -> bool {
        self.resolve_ro(n) == n && !self.nodes[n.index()].pruned
    }

    /// The role of the first atom matched for clause `ci`, seen from the centre.
    fn first_role(&self, ci: usize) -> Option<Role> {
        let plan = self.match_plan(ci)?;
        let (role, from, _) = plan.role_atoms[*plan.order.first()?];
        (from == X).then_some(role)
    }

    fn tree_parent(&self, n: HNode) -> Option<HNode> {
        self.nodes[n.index()].parent.map(|p| self.resolve_ro(p))
    }

    /// For each node the end of its blocker chain, or itself. `None`: the budget ran out,
    /// a chain does not end, or it ends at a pruned node.
    fn blocker_ends(&self, budget: &mut Budget) -> Option<Vec<HNode>> {
        let all = (0..self.nodes.len()).map(|i| HNode(u32::try_from(i).expect("fits u32")));
        let mut first: Vec<HNode> = all.clone().collect();
        for n in all.clone().filter(|&n| self.is_live(n)) {
            if let Some(m) = self.blocker_ro(n, budget).ok()? {
                // A blocker merged into another node since: the survivor has its labels
                // and children. Whichever node is read here, every clause is checked on it.
                first[n.index()] = self.resolve_ro(m);
            }
        }
        let mut ends = first.clone();
        for n in all {
            let mut m = first[n.index()];
            if m == n {
                continue;
            }
            let mut hops = 0;
            while first[m.index()] != m {
                m = first[m.index()];
                hops += 1;
                if hops > HOPS {
                    return None;
                }
            }
            if !self.is_live(m) {
                return None;
            }
            ends[n.index()] = m;
        }
        Some(ends)
    }

    /// `t`'s edges, sorted into self loops and tree children. `None` when one leads
    /// anywhere else than to `t`, its parent or a child.
    fn tree_links(&self, t: HNode) -> Option<Links> {
        let d = &self.nodes[t.index()];
        let parent = self.tree_parent(t).filter(|&p| p != t);
        let mut links = Links {
            own: SmallVec::new(),
            kids: Vec::new(),
        };
        let out = d.edges.iter().copied();
        let back = d.preds.iter().map(|&(r, s)| (r.flip(), s));
        for (r, to) in out.chain(back) {
            let to = self.resolve_ro(to);
            if to == t {
                links.own.push(r);
            } else if self.nodes[to.index()].pruned {
                return None;
            } else if self.tree_parent(to) == Some(t) {
                if parent == Some(to) {
                    return None;
                }
                match links.kids.iter_mut().find(|(k, _)| *k == to) {
                    Some((_, roles)) => {
                        if !roles.contains(&r) {
                            roles.push(r);
                        }
                    }
                    None => links.kids.push((to, smallvec![r])),
                }
            } else if parent != Some(to) {
                return None;
            }
        }
        Some(links)
    }
}

impl Walk<'_, '_> {
    /// Visit every context once. `Ok(false)`: a clause fails.
    fn run(&mut self, ix: &ValidateIndex) -> Result<bool, Stop> {
        let e = self.e;
        let roots: Vec<HNode> = (0..e.nodes.len())
            .map(|i| HNode(u32::try_from(i).expect("fits u32")))
            .filter(|&n| {
                e.is_live(n)
                    && self.read_as[n.index()] == n
                    && e.tree_parent(n).is_none_or(|p| p == n || !e.is_live(p))
            })
            .collect();
        self.plan_nodes(ix, &roots)?;
        let mut stack: Vec<Context> = roots.into_iter().map(|n| smallvec![n]).collect();
        // The context prefixes already checked, by length, so that a clause which reads
        // less than the longest one is not matched again.
        let mut seen: HashSet<(usize, Context)> = HashSet::new();
        let mut fresh = Vec::new();
        while let Some(ctx) = stack.pop() {
            self.step()?;
            let need = self.needs[ctx[0].index()];
            fresh.clear();
            fresh.extend((1..=need).map(|len| {
                // With the root inside, all shorter than `len`: a key of its own.
                seen.insert((len, ctx.iter().take(len).copied().collect()))
            }));
            if !fresh[need - 1] {
                continue;
            }
            if !self.holds_at(ix, &ctx, &fresh)? {
                return Ok(false);
            }
            let t = self.read_as[ctx[0].index()];
            for k in 0..self.links(t)?.kids.len() {
                let kid = self.links(t)?.kids[k].0;
                let mut next: Context = smallvec![kid];
                next.extend(ctx.iter().take(self.needs[kid.index()] - 1).copied());
                stack.push(next);
            }
        }
        Ok(true)
    }

    /// Fill `todo` and `needs` for the nodes under `roots`.
    fn plan_nodes(&mut self, ix: &ValidateIndex, roots: &[HNode]) -> Result<(), Stop> {
        let mut open = roots.to_vec();
        let mut order = Vec::new();
        while let Some(n) = open.pop() {
            if self.needs[n.index()] != 0 {
                continue;
            }
            self.step()?;
            let todo = self.candidates(ix, n, roots.contains(&n))?;
            let need = todo.iter().map(|&ci| ix.need(self.e, ci)).max();
            self.needs[n.index()] = need.unwrap_or(1).max(1);
            self.todo[n.index()] = todo;
            let kids = &self.links(self.read_as[n.index()])?.kids;
            open.extend(kids.iter().map(|&(k, _)| k));
            order.push(n);
        }
        // A child's context takes its tail from here, so this one must be long enough.
        loop {
            let mut changed = false;
            for &n in order.iter().rev() {
                let kids = &self.links(self.read_as[n.index()])?.kids;
                let below: SmallVec<[HNode; 8]> = kids.iter().map(|&(k, _)| k).collect();
                let need = below.iter().map(|k| self.needs[k.index()] - 1).max();
                if need > Some(self.needs[n.index()]) {
                    self.needs[n.index()] = need.unwrap_or(1);
                    changed = true;
                }
            }
            if !changed {
                return Ok(());
            }
        }
    }

    /// The clauses that match at the centre `n` as far as its labels and edges show, less
    /// those with a head class that holds there: no binding can break these.
    fn candidates(&mut self, ix: &ValidateIndex, n: HNode, root: bool) -> Result<Vec<usize>, Stop> {
        let e = self.e;
        let t = self.read_as[n.index()];
        let links = self.links(t)?;
        let mut roles = links.own.clone();
        roles.extend(links.kids.iter().flat_map(|(_, r)| r.iter().copied()));
        if !root && let Some(above) = e.tree_parent(n) {
            let kids = &self.links(above)?.kids;
            let own = kids.iter().filter(|(k, _)| *k == n);
            roles.extend(own.flat_map(|(_, r)| r.iter().map(|r| r.flip())));
        }
        roles.sort_unstable();
        roles.dedup();
        let mut todo = self.everywhere.clone();
        for &r in &roles {
            let hier = e.sub_roles.as_ref();
            todo.extend_from_slice(self.by_edge.entry(r).or_insert_with(|| {
                let all = ix.parts().flat_map(ValidateIndex::unanchored).copied();
                all.filter(|&ci| e.first_role(ci).is_some_and(|w| role_matches(r, w, hier)))
                    .collect()
            }));
        }
        let data = &e.nodes[t.index()];
        for part in ix.parts() {
            todo.extend(part.anchored(&data.labels));
        }
        todo.sort_unstable();
        todo.dedup();
        todo.retain(|&ci| {
            let holds = |a: &Atom| matches!(*a, Atom::Class(c, X) if data.has(c));
            e.match_plan(ci)
                .is_some_and(|plan| plan.x_classes.iter().all(|&c| data.has(c)))
                && !e.clause(ci).head.iter().any(holds)
        });
        Ok(todo)
    }

    /// Every clause of an unseen context length holds with `X` at the centre of `ctx`.
    fn holds_at(
        &mut self,
        ix: &ValidateIndex,
        ctx: &Context,
        fresh: &[bool],
    ) -> Result<bool, Stop> {
        let e = self.e;
        let labels = &e.nodes[self.read_as[ctx[0].index()].index()].labels;
        // Value disjointness has no clause id (as in `check_unblocked_complete`).
        if fresh[0]
            && labels.iter().any(|&c| {
                e.values_for(c.index())
                    .is_some_and(|v| v.first_partner(c, labels).is_some())
            })
        {
            return Ok(false);
        }
        for k in 0..self.todo[ctx[0].index()].len() {
            let ci = self.todo[ctx[0].index()][k];
            if !fresh[ix.need(self.e, ci).max(1) - 1] {
                continue;
            }
            self.step()?;
            let Some(plan) = e.match_plan(ci) else {
                continue;
            };
            let centre = Pos {
                up: 0,
                down: SmallVec::new(),
            };
            let mut binding = vec![(X, centre)];
            if self.violated(ctx, plan, &e.clause(ci).head, 0, &mut binding)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether some extension of `binding` matches the body from its `i`-th tree atom on
    /// and satisfies no head atom.
    fn violated(
        &mut self,
        ctx: &Context,
        plan: &ClauseMatchPlan,
        head: &[Atom],
        i: usize,
        binding: &mut Vec<(Var, Pos)>,
    ) -> Result<bool, Stop> {
        let Some(&at) = plan.order.get(i) else {
            for &(c, v) in &plan.other_classes {
                if !self.class_holds(ctx, binding, c, v) {
                    return Ok(false);
                }
            }
            for &f in &plan.filters {
                let (r, u, v) = plan.role_atoms[f];
                if !self.role_holds(ctx, binding, r, u, v)? {
                    return Ok(false);
                }
            }
            for a in head {
                if self.head_holds(ctx, binding, a)? {
                    return Ok(false);
                }
            }
            return Ok(true);
        };
        let (role, from, to) = plan.role_atoms[at];
        let Some(from) = position(binding, from).cloned() else {
            return Ok(false);
        };
        for next in self.neighbours(ctx, &from, role)? {
            self.step()?;
            // Test the class atoms on the new variable now, not at the leaf.
            if !plan
                .other_classes
                .iter()
                .all(|&(c, v)| v != to || self.has(ctx, &next, c))
            {
                continue;
            }
            binding.push((to, next));
            let bad = self.violated(ctx, plan, head, i + 1, binding)?;
            binding.pop();
            if bad {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn head_holds(
        &mut self,
        ctx: &Context,
        binding: &[(Var, Pos)],
        a: &Atom,
    ) -> Result<bool, Stop> {
        let (role, class, at) = match *a {
            Atom::Class(c, v) => return Ok(self.class_holds(ctx, binding, c, v)),
            Atom::Equal(u, v) => {
                let u = position(binding, u);
                return Ok(u.is_some() && u == position(binding, v));
            }
            Atom::Role(r, u, v) => return self.role_holds(ctx, binding, r, u, v),
            Atom::Exists(r, c, v) => (r, Some(c), v),
            Atom::AtLeast(r, c, _, v) | Atom::AtMost(r, c, _, v) => (r, c, v),
        };
        let Some(at) = position(binding, at) else {
            return Ok(false);
        };
        let found = self
            .neighbours(ctx, at, role)?
            .iter()
            .filter(|p| class.is_none_or(|c| self.has(ctx, p, c)))
            .count();
        Ok(match *a {
            Atom::AtMost(_, _, k, _) => found <= k as usize,
            Atom::AtLeast(_, _, k, _) => found >= k as usize,
            _ => found > 0,
        })
    }

    fn class_holds(
        &self,
        ctx: &Context,
        binding: &[(Var, Pos)],
        c: super::ClassId,
        v: Var,
    ) -> bool {
        position(binding, v).is_some_and(|p| self.has(ctx, p, c))
    }

    fn role_holds(
        &mut self,
        ctx: &Context,
        binding: &[(Var, Pos)],
        r: Role,
        u: Var,
        v: Var,
    ) -> Result<bool, Stop> {
        let (Some(u), Some(v)) = (position(binding, u), position(binding, v)) else {
            return Ok(false);
        };
        Ok(self.neighbours(ctx, u, r)?.contains(v))
    }

    fn step(&mut self) -> Result<(), Stop> {
        if self.budget.step() {
            Ok(())
        } else {
            Err(Stop::Budget)
        }
    }

    /// The node an occurrence is read as.
    fn node(&self, ctx: &Context, p: &Pos) -> HNode {
        let name = p.down.last().unwrap_or(&ctx[p.up]);
        self.read_as[name.index()]
    }

    fn has(&self, ctx: &Context, p: &Pos, c: super::ClassId) -> bool {
        self.e.nodes[self.node(ctx, p).index()].has(c)
    }

    fn links(&mut self, t: HNode) -> Result<&Links, Stop> {
        if self.links[t.index()].is_none() {
            self.links[t.index()] = Some(self.e.tree_links(t).ok_or(Stop::NotTree)?);
        }
        Ok(self.links[t.index()].as_ref().expect("just built"))
    }

    /// The distinct occurrences `role` leads to from `p`.
    fn neighbours(&mut self, ctx: &Context, p: &Pos, role: Role) -> Result<Vec<Pos>, Stop> {
        let hier = self.e.sub_roles.as_ref();
        let t = self.node(ctx, p);
        // The parent, read from its side: an entered copy hangs on the blocked node's edge.
        let up = if p.down.is_empty() {
            (p.up + 1 < ctx.len()).then(|| Pos {
                up: p.up + 1,
                down: SmallVec::new(),
            })
        } else {
            let mut down = p.down.clone();
            down.pop();
            Some(Pos { up: p.up, down })
        };
        debug_assert!(
            up.is_some() || ctx.len() < self.needs[ctx[0].index()],
            "a clause read past the context it asked for"
        );
        let mut out = Vec::new();
        let links = self.links(t)?;
        if links.own.iter().any(|&r| role_matches(r, role, hier)) {
            out.push(p.clone());
        }
        for (kid, roles) in &links.kids {
            if roles.iter().any(|&r| role_matches(r, role, hier)) {
                out.push(if p.down.is_empty() && p.up > 0 && ctx[p.up - 1] == *kid {
                    Pos {
                        up: p.up - 1,
                        down: SmallVec::new(),
                    }
                } else {
                    let mut down = p.down.clone();
                    down.push(*kid);
                    Pos { up: p.up, down }
                });
            }
        }
        if let Some(up) = up {
            let name = *p.down.last().unwrap_or(&ctx[p.up]);
            let above = self.node(ctx, &up);
            if self.links(above)?.kids.iter().any(|(k, roles)| {
                *k == name && roles.iter().any(|&r| role_matches(r.flip(), role, hier))
            }) {
                out.push(up);
            }
        }
        Ok(out)
    }
}

fn position(binding: &[(Var, Pos)], v: Var) -> Option<&Pos> {
    binding.iter().find(|(b, _)| *b == v).map(|(_, p)| p)
}
