//! #896: check a wedge `Sat` against its unravelling, for the exits `block_validate` calls
//! unvalidatable (`RUSTDL_WEDGE_DISTRUST_INVALID=2`, and #892 `RUSTDL_WEDGE_DEEP_BODIES`, both
//! default OFF). The second one also collects what fails, and [`complete`] adds it.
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
//! answer wrong. Read-only. No verdict for: single blocking, a clause with no match plan, or an
//! exhausted step budget, and for `=2` a pool with nominals or an edge outside the tree.
//!
//! With `RUSTDL_WEDGE_DEEP_BODIES` edges outside the tree are followed ([`Far`]). One end of
//! such an edge is a single element, and the other can be one of many: the copies of one node.
//! How many there are, and which of them a clause has met before, is not known. Every doubt
//! counts against the graph: two of many are never the same element, a maximum fails as soon
//! as it counts one, and a role between them is taken to hold in a body and not in a head.

use super::block_validate::{Budget, ValidateIndex};
use super::{Atom, ClassId, ClauseMatchPlan, HNode, HyperEngine, Role, Var, X, role_matches};
use smallvec::{SmallVec, smallvec};
use std::collections::{HashMap, HashSet};

mod complete;
#[cfg(test)]
mod tests;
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

/// What fails in an unravelling, and what could mend it ([`HyperEngine::unravelling_faults`]).
#[derive(Debug, Default)]
pub(super) struct Faults {
    /// A node and a class it lacks: with it the head of a clause holds.
    pub(super) labels: Vec<(HNode, ClassId)>,
    /// Unblocked nodes without a successor that a clause asks for, and that as an `∃` or `≥`
    /// on `X`.
    pub(super) open: Vec<(HNode, Atom)>,
    /// The blocked nodes read as a copy in a body that matched.
    pub(super) blocked: Vec<HNode>,
    /// Some failure needs more than that: a clash, a maximum or an equality.
    pub(super) needs_more: bool,
}

impl Faults {
    pub(super) fn is_empty(&self) -> bool {
        self.labels.is_empty() && self.open.is_empty() && !self.needs_more
    }

    fn tidy(&mut self) {
        self.open.sort_unstable_by_key(|(n, _)| *n);
        self.open.dedup();
        self.blocked.sort_unstable();
        self.blocked.dedup();
        self.labels.sort_unstable();
        self.labels.dedup();
    }
}

enum Mend {
    Label(HNode, ClassId),
    Open(HNode, Atom),
}

/// The centre's child-of-the-graph names, itself first, then its ancestors.
type Context = SmallVec<[HNode; 6]>;

/// An occurrence near the centre: `up` steps towards the root, then `down` children.
/// Normal form: `down` never re-enters the branch `up` came from.
#[derive(Clone, PartialEq, Eq)]
struct Pos {
    /// What it is relative to: the centre's context (`None`), or an element reached over a
    /// [`Far`] edge, with as much of its context as was read.
    from: Option<Context>,
    up: usize,
    down: SmallVec<[HNode; 4]>,
}

/// Nodes next to one, each with the roles that lead there.
type Neighbours = Vec<(HNode, SmallVec<[Role; 2]>)>;

/// What a graph needs besides that is not a forest. An edge to or from an individual need not
/// be a tree edge, nor one that a merge left. One end of such an edge is taken as a single
/// element, like a root, however often the walk comes by: that, too, is an interpretation, and
/// the one that is checked.
struct Far {
    /// The single elements: the roots, the nodes with a nominal, and one end of every other
    /// edge outside the tree.
    single: Vec<bool>,
    /// The blocked nodes and those below one. An edge to one is in the model only if it leads
    /// from the parent to a copy.
    gone: Vec<bool>,
    /// Each node's edges outside the tree, seen from it. One end is always `single`.
    edges: HashMap<HNode, Neighbours>,
    /// The nodes that stand for one element of the unravelling, by their own name: a single
    /// one, and what hangs below one with no blocker in between.
    once: Vec<bool>,
    /// For a node read, the names it goes by: its own, and those of the nodes it blocks.
    names: HashMap<HNode, Vec<HNode>>,
}

/// A node's tree edges, seen from it.
struct Links {
    own: SmallVec<[Role; 2]>,
    kids: Neighbours,
}

/// The edges of a node, seen from it.
type Steps = std::rc::Rc<[(Role, HNode)]>;

/// Why the walk stopped.
enum Stop {
    Budget,
    NotTree,
}

struct Walk<'e, 'c> {
    e: &'e HyperEngine<'c>,
    /// The node each node is read as (itself when unblocked).
    read_as: Vec<HNode>,
    /// The nodes that are read as each node, without itself.
    copies: Vec<Vec<HNode>>,
    links: Vec<Option<Links>>,
    /// For each node, the length its contexts are cut at: what the clauses that can match
    /// there read, and what its children's contexts take from it.
    needs: Vec<usize>,
    /// For each node, the clauses that can be broken with their centre there.
    todo: Vec<Vec<usize>>,
    budget: Budget,
    /// Go on after a failure and collect what there is; otherwise stop at the first.
    faults: Option<Faults>,
    /// Set in a graph that is not a forest.
    far: Option<Far>,
    /// For each node, what it is next to when all copies of a node are taken as that node.
    folded: Vec<Option<Steps>>,
    /// For the nodes with a copy, whether a clause's body matches at it there
    /// ([`Walk::matches_folded`]).
    matches: HashMap<(HNode, usize), bool>,
}

impl HyperEngine<'_> {
    /// Check this `Sat` graph's unravelling (see the module doc).
    pub(super) fn check_unravelling(&self, ix: &ValidateIndex, limit: u64) -> Unravelled {
        if self.nominals.is_some_and(|(_, c)| c > 0) {
            return Unravelled::Unknown { truncated: false };
        }
        self.walk_unravelling(ix, limit, None).0
    }

    /// Every failure in this graph's unravelling. `Err`: the walk has no answer (with whether
    /// its budget ran out). No failure, and every clause was matched: the graph is a model.
    pub(super) fn unravelling_faults(
        &self,
        ix: &ValidateIndex,
        limit: u64,
    ) -> Result<Faults, bool> {
        match self.walk_unravelling(ix, limit, Some(Faults::default())) {
            (Unravelled::Unknown { truncated }, _) => Err(truncated),
            (_, faults) => Ok(faults.unwrap_or_default()),
        }
    }

    fn walk_unravelling(
        &self,
        ix: &ValidateIndex,
        limit: u64,
        faults: Option<Faults>,
    ) -> (Unravelled, Option<Faults>) {
        let unknown = |truncated| (Unravelled::Unknown { truncated }, None);
        if !self.double_blocking {
            return unknown(false);
        }
        let mut budget = Budget::new(limit);
        let Some(read_as) = self.blocker_ends(&mut budget) else {
            return unknown(budget.hit);
        };
        let far = match &faults {
            Some(_) => self.far_edges(&read_as),
            None => Ok(None),
        };
        let far = match far {
            Ok(far) => far,
            Err(copied) if copied.is_empty() => return unknown(false),
            // Two elements for one individual.
            Err(blocked) => {
                let faults = Faults {
                    blocked,
                    needs_more: true,
                    ..Faults::default()
                };
                return (Unravelled::Fails, Some(faults));
            }
        };
        let mut copies = vec![Vec::new(); self.nodes.len()];
        for (i, m) in read_as.iter().enumerate().filter(|(i, m)| m.index() != *i) {
            copies[m.index()].push(HNode(u32::try_from(i).expect("fits u32")));
        }
        let mut walk = Walk {
            e: self,
            copies,
            read_as,
            links: (0..self.nodes.len()).map(|_| None).collect(),
            needs: vec![0; self.nodes.len()],
            todo: vec![Vec::new(); self.nodes.len()],
            budget,
            faults,
            far,
            folded: vec![None; self.nodes.len()],
            matches: HashMap::new(),
        };
        let holds = walk.run(ix);
        if let Some(faults) = &mut walk.faults {
            faults.tidy();
        }
        let failed = walk.faults.as_ref().is_some_and(|f| !f.is_empty());
        let found = match holds {
            Ok(false) => Unravelled::Fails,
            Ok(true) if failed => Unravelled::Fails,
            Ok(true) if !ix.has_unplanned() => Unravelled::Holds,
            Ok(true) | Err(Stop::NotTree) => Unravelled::Unknown { truncated: false },
            Err(Stop::Budget) => Unravelled::Unknown { truncated: true },
        };
        (found, walk.faults)
    }

    fn is_live(&self, n: HNode) -> bool {
        self.resolve_ro(n) == n && !self.nodes[n.index()].pruned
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

    /// `n`'s edges, seen from it, in both directions.
    fn edges_of(&self, n: HNode) -> impl Iterator<Item = (Role, HNode)> + '_ {
        let d = &self.nodes[n.index()];
        let back = d.preds.iter().map(|&(r, s)| (r.flip(), s));
        let all = d.edges.iter().copied().chain(back);
        all.map(|(r, to)| (r, self.resolve_ro(to)))
    }

    /// Whether `n` has no parent in the tree.
    fn is_root(&self, n: HNode) -> bool {
        (self.tree_parent(n)).is_none_or(|p| p == n || !self.is_live(p))
    }

    /// [`Far`], without its contexts. `None`: the graph is a forest without an individual.
    /// `Err`: the blocked nodes whose copy would be an individual once more, or none if this walk
    /// cannot read the graph.
    fn far_edges(&self, read_as: &[HNode]) -> Result<Option<Far>, Vec<HNode>> {
        let nodes = || (0..self.nodes.len()).map(|i| HNode(u32::try_from(i).expect("fits u32")));
        let live = || nodes().filter(|&n| self.is_live(n));
        let mut blocks = vec![false; self.nodes.len()];
        for n in nodes().filter(|n| read_as[n.index()] != *n) {
            blocks[read_as[n.index()].index()] = true;
        }
        let mut single = vec![false; self.nodes.len()];
        let mut nominals = Vec::new();
        for n in live().filter(|&n| self.node_carries_nominal(n)) {
            single[n.index()] = true;
            let labels = self.nodes[n.index()].labels.iter().copied();
            nominals.extend(labels.filter(|&c| self.is_nominal(c)));
        }
        nominals.sort_unstable();
        if nominals.windows(2).any(|w| w[0] == w[1]) {
            return Err(Vec::new());
        }
        let copied: Vec<HNode> = nodes()
            .filter(|n| read_as[n.index()] != *n && single[read_as[n.index()].index()])
            .collect();
        if !copied.is_empty() {
            return Err(copied);
        }
        let round = self.parent_cycles(read_as);
        let edges_of = |n: HNode| self.edges_of(n).filter(move |&(_, to)| to != n);
        let in_tree = |n: HNode, to: HNode| {
            self.tree_parent(to) == Some(n) || self.tree_parent(n) == Some(to)
        };
        let forest = nominals.is_empty() && round.is_empty();
        if forest && live().all(|n| edges_of(n).all(|(_, to)| in_tree(n, to))) {
            return Ok(None);
        }
        for n in round {
            single[n.index()] = true;
        }
        // A merge or a role chain can leave an edge between two other nodes. One of them is
        // taken as a single element too, rather one that no copy has above or below it.
        let under_a_blocker = |n: HNode| {
            let up = std::iter::successors(Some(n), |&n| self.tree_parent(n));
            up.take(self.nodes.len()).any(|n| blocks[n.index()])
        };
        // A blocked node is read as its blocker, so its own edges are not in the model, and what
        // hangs below it is not either.
        let gone: Vec<bool> = nodes()
            .map(|n| {
                let up = std::iter::successors(Some(n), |&n| self.tree_parent(n));
                up.take(self.nodes.len())
                    .take_while(|n| !single[n.index()])
                    .any(|n| read_as[n.index()] != n)
            })
            .collect();
        for n in live().filter(|n| !gone[n.index()]) {
            for (_, to) in edges_of(n) {
                if single[n.index()] || single[to.index()] || in_tree(n, to) {
                    continue;
                }
                if !gone[to.index()] {
                    let one = [to, n].into_iter().min_by_key(|&n| (under_a_blocker(n), n));
                    let one = one.expect("two");
                    single[one.index()] = true;
                }
            }
        }
        for n in live().filter(|&n| self.is_root(n)) {
            single[n.index()] = true;
        }
        let once = nodes()
            .map(|n| {
                let mut up = std::iter::successors(Some(n), |&n| {
                    (self.tree_parent(n)).filter(|_| !single[n.index()])
                });
                up.by_ref()
                    .skip(1)
                    .take(self.nodes.len())
                    .all(|n| !blocks[n.index()])
            })
            .collect();
        if nodes().any(|n| single[n.index()] && read_as[n.index()] != n) {
            return Err(Vec::new());
        }
        let mut edges: HashMap<HNode, Neighbours> = HashMap::new();
        let mut add = |from: HNode, role: Role, to: HNode| {
            let list = edges.entry(from).or_default();
            match list.iter_mut().find(|(n, _)| *n == to) {
                Some((_, roles)) if roles.contains(&role) => {}
                Some((_, roles)) => roles.push(role),
                None => list.push((to, smallvec![role])),
            }
        };
        // An edge to a child is a tree edge, unless the child is a single element.
        let below =
            |kid: HNode, above: HNode| !single[kid.index()] && self.tree_parent(kid) == Some(above);
        for n in live() {
            for (role, to) in edges_of(n) {
                if (single[n.index()] || single[to.index()]) && !below(to, n) && !below(n, to) {
                    add(n, role, to);
                    add(to, role.flip(), n);
                }
            }
        }
        Ok(Some(Far {
            single,
            gone,
            edges,
            once,
            names: HashMap::new(),
        }))
    }

    /// One node of each cycle of parents, if there is one that is not blocked. A merge can leave
    /// a cycle: two nodes, each the parent of the other.
    fn parent_cycles(&self, read_as: &[HNode]) -> Vec<HNode> {
        let mut seen = vec![0; self.nodes.len()];
        let mut found = Vec::new();
        for start in 0..self.nodes.len() {
            let mut n = HNode(u32::try_from(start).expect("fits u32"));
            while seen[n.index()] == 0 && self.is_live(n) {
                seen[n.index()] = start + 1;
                match self.tree_parent(n) {
                    Some(p) if p != n => n = p,
                    _ => break,
                }
                if seen[n.index()] == start + 1 {
                    let round = std::iter::successors(Some(n), |&n| self.tree_parent(n));
                    let mut round = round.take(self.nodes.len());
                    found.extend(round.find(|n| read_as[n.index()] == *n));
                }
            }
        }
        found
    }

    /// `t`'s edges, sorted into self loops and tree children. `None` when one leads
    /// anywhere else than to `t`, its parent or a child, and is not in `far`.
    fn tree_links(&self, t: HNode, far: Option<&Far>) -> Option<Links> {
        let single = |n: HNode| far.is_some_and(|f| f.single[n.index()]);
        let gone = |n: HNode| far.is_some_and(|f| f.gone[n.index()]);
        let parent = (self.tree_parent(t)).filter(|&p| p != t && !single(t));
        let mut links = Links {
            own: SmallVec::new(),
            kids: Vec::new(),
        };
        for (r, to) in self.edges_of(t) {
            if to == t {
                links.own.push(r);
            } else if self.nodes[to.index()].pruned {
                return None;
            } else if self.tree_parent(to) == Some(t) && !single(to) {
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
            } else if parent != Some(to) && !single(t) && !single(to) && !gone(to) {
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
                let single = self.far.as_ref().is_some_and(|f| f.single[n.index()]);
                e.is_live(n) && self.read_as[n.index()] == n && (single || e.is_root(n))
            })
            .collect();
        self.plan_nodes(ix, &roots)?;
        if let Some(far) = &mut self.far {
            for (i, _) in self.needs.iter().enumerate().filter(|&(_, &need)| need > 0) {
                let n = HNode(u32::try_from(i).expect("fits u32"));
                far.names.entry(self.read_as[i]).or_default().push(n);
            }
        }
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
        let roots: HashSet<HNode> = roots.iter().copied().collect();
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
        let far = self.far.as_ref().and_then(|f| f.edges.get(&t));
        roles.extend(
            far.into_iter()
                .flatten()
                .flat_map(|(_, r)| r.iter().copied()),
        );
        roles.sort_unstable();
        roles.dedup();
        let mut todo = Vec::new();
        let data = &e.nodes[t.index()];
        for part in ix.parts() {
            part.unanchored(&roles, e.sub_roles.as_ref(), &mut todo);
            todo.extend(part.anchored(&data.labels));
        }
        todo.sort_unstable();
        todo.dedup();
        todo.retain(|&ci| {
            let holds = |a: &Atom| matches!(*a, Atom::Class(c, X) if data.has(c));
            e.match_plan(ci)
                .is_some_and(|plan| plan.x_classes.iter().all(|&c| data.has(c)))
                && !e.spares_value(ci, t)
                && !e.clause(ci).head.iter().any(holds)
        });
        let mut keep = Vec::with_capacity(todo.len());
        let mut binding = Vec::new();
        for ci in todo {
            let known = (!self.copies[t.index()].is_empty())
                .then(|| self.matches.get(&(t, ci)).copied())
                .flatten();
            let found = match known {
                Some(found) => found,
                None => e.match_plan(ci).map_or(Ok(true), |plan| {
                    binding.clear();
                    binding.push((X, t));
                    self.matches_folded(plan, 0, &mut binding)
                })?,
            };
            if !self.copies[t.index()].is_empty() {
                self.matches.insert((t, ci), found);
            }
            if found {
                keep.push(ci);
            }
        }
        Ok(keep)
    }

    /// Whether the body matches from its `i`-th tree atom on when every copy is taken as the
    /// node it is read as. The unravelling maps onto that graph, so a body without a match here
    /// has none there. Without this each clause would be tried in all contexts of its length.
    fn matches_folded(
        &mut self,
        plan: &ClauseMatchPlan,
        i: usize,
        binding: &mut Vec<(Var, HNode)>,
    ) -> Result<bool, Stop> {
        let Some(&at) = plan.order.get(i) else {
            return Ok(true);
        };
        let e = self.e;
        let (role, from, to) = plan.role_atoms[at];
        let Some(&(_, from)) = binding.iter().find(|(v, _)| *v == from) else {
            return Ok(true);
        };
        for &(r, next) in self.next_to(from).iter() {
            self.step()?;
            let fits = role_matches(r, role, e.sub_roles.as_ref())
                && (plan.other_classes.iter())
                    .all(|&(c, v)| v != to || e.nodes[next.index()].has(c));
            if !fits {
                continue;
            }
            binding.push((to, next));
            let found = self.matches_folded(plan, i + 1, binding)?;
            binding.pop();
            if found {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn next_to(&mut self, t: HNode) -> Steps {
        if let Some(known) = &self.folded[t.index()] {
            return known.clone();
        }
        let e = self.e;
        let mut all: Vec<(Role, HNode)> = (e.edges_of(t))
            .map(|(r, to)| (r, self.read_as[to.index()]))
            .collect();
        for &m in &self.copies[t.index()] {
            let above = e.tree_parent(m);
            all.extend(e.edges_of(m).filter(|&(_, to)| Some(to) == above));
        }
        all.sort_unstable();
        all.dedup();
        let all: std::rc::Rc<[_]> = all.into();
        self.folded[t.index()] = Some(all.clone());
        all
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
            let Some(faults) = &mut self.faults else {
                return Ok(false);
            };
            faults.needs_more = true;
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
            let centre = self.named(
                ctx,
                Pos {
                    from: None,
                    up: 0,
                    down: SmallVec::new(),
                },
            );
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
                // Of an element that is one of many it is not known which one it is.
                let many = [u, v]
                    .iter()
                    .any(|&w| position(binding, w).is_some_and(|p| self.is_one_of_many(p)));
                if !many && !self.role_holds(ctx, binding, r, u, v)? {
                    return Ok(false);
                }
            }
            for a in head {
                if self.head_holds(ctx, binding, a)? {
                    return Ok(false);
                }
            }
            return Ok(!self.collect(ctx, head, binding)?);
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

    /// Note how the head of a clause that fails at `binding` could be made to hold. `false`:
    /// this walk does not collect.
    fn collect(
        &mut self,
        ctx: &Context,
        head: &[Atom],
        binding: &[(Var, Pos)],
    ) -> Result<bool, Stop> {
        let Some(mut faults) = self.faults.take() else {
            return Ok(false);
        };
        for (_, p) in binding {
            let names = Self::context(ctx, p)[..=p.up].iter().chain(&p.down);
            let copies = names.filter(|n| self.read_as[n.index()] != **n);
            faults.blocked.extend(copies);
        }
        let mut mend = None;
        for a in head {
            mend = self.mend(ctx, binding, a)?;
            if mend.is_some() {
                break;
            }
        }
        match mend {
            Some(Mend::Label(t, c)) => faults.labels.push((t, c)),
            Some(Mend::Open(t, a)) => faults.open.push((t, a)),
            None => faults.needs_more = true,
        }
        self.faults = Some(faults);
        Ok(true)
    }

    /// What would make head atom `a` hold.
    fn mend(
        &mut self,
        ctx: &Context,
        binding: &[(Var, Pos)],
        a: &Atom,
    ) -> Result<Option<Mend>, Stop> {
        Ok(match *a {
            Atom::Class(c, v) => position(binding, v)
                .map(|p| self.node(ctx, p))
                .filter(|&t| self.e.has_room_for(t, c))
                .map(|t| Mend::Label(t, c)),
            Atom::Exists(role, c, v) => {
                let Some(at) = position(binding, v) else {
                    return Ok(None);
                };
                let t = self.node(ctx, at);
                if !self.e.has_neighbour_ro(t, role, c) {
                    return Ok(Some(Mend::Open(t, Atom::Exists(role, c, X))));
                }
                // The blocker has its witness in its own parent. The copy has another parent,
                // the last of the neighbours.
                let near = self.neighbours(ctx, at, role)?;
                (near.iter().rev())
                    .map(|q| self.node(ctx, q))
                    .find(|&q| self.e.has_room_for(q, c))
                    .map(|q| Mend::Label(q, c))
            }
            Atom::AtLeast(role, c, k, v) => position(binding, v)
                .map(|p| Mend::Open(self.node(ctx, p), Atom::AtLeast(role, c, k, X))),
            _ => None,
        })
    }

    fn head_holds(
        &mut self,
        ctx: &Context,
        binding: &[(Var, Pos)],
        a: &Atom,
    ) -> Result<bool, Stop> {
        let (role, class, at) = match *a {
            Atom::Class(c, v) => return Ok(self.class_holds(ctx, binding, c, v)),
            // Two of many can be different elements though they look the same here.
            Atom::Equal(u, v) => {
                let u = position(binding, u).filter(|p| !self.is_one_of_many(p));
                return Ok(u.is_some() && u == position(binding, v));
            }
            Atom::Role(r, u, v) => {
                let many = (position(binding, v)).is_some_and(|p| self.is_one_of_many(p));
                return Ok(!many && self.role_holds(ctx, binding, r, u, v)?);
            }
            Atom::Exists(r, c, v) => (r, Some(c), v),
            Atom::AtLeast(r, c, _, v) | Atom::AtMost(r, c, _, v) => (r, c, v),
        };
        let Some(at) = position(binding, at) else {
            return Ok(false);
        };
        let near = self.sure_neighbours(ctx, at, role)?;
        let found = || {
            near.iter()
                .filter(|p| class.is_none_or(|c| self.has(ctx, p, c)))
        };
        if matches!(a, Atom::AtMost(..))
            && (self.parent_varies(at) || found().any(|p| self.is_one_of_many(p)))
        {
            return Ok(false);
        }
        let found = found().count();
        Ok(match *a {
            Atom::AtMost(_, _, k, _) => found <= k as usize,
            Atom::AtLeast(_, _, k, _) => found >= k as usize,
            _ => found > 0,
        })
    }

    fn class_holds(&self, ctx: &Context, binding: &[(Var, Pos)], c: ClassId, v: Var) -> bool {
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
        Ok(self.sure_neighbours(ctx, u, r)?.contains(v))
    }

    fn step(&mut self) -> Result<(), Stop> {
        if self.budget.step() {
            Ok(())
        } else {
            Err(Stop::Budget)
        }
    }

    /// The name of an occurrence: the node whose own edge leads to it.
    fn name(ctx: &Context, p: &Pos) -> HNode {
        *p.down.last().unwrap_or(&Self::context(ctx, p)[p.up])
    }

    /// The node an occurrence is read as.
    fn node(&self, ctx: &Context, p: &Pos) -> HNode {
        self.read_as[Self::name(ctx, p).index()]
    }

    /// The context that `p` is relative to, `ctx` being the centre's.
    fn context<'a>(ctx: &'a Context, p: &'a Pos) -> &'a Context {
        p.from.as_ref().unwrap_or(ctx)
    }

    /// Whether `p` stands for an unknown number of elements: it was reached over a far edge.
    fn is_one_of_many(&self, p: &Pos) -> bool {
        let Some(from) = &p.from else {
            return false;
        };
        let far = self.far.as_ref().expect("only there");
        !far.once[from[p.up].index()]
    }

    /// The one way to write an element whose whole path is known: the steps down from a single
    /// element. Several ways can lead to it.
    fn named(&self, ctx: &Context, p: Pos) -> Pos {
        let Some(far) = &self.far else {
            return p;
        };
        debug_assert!(p.down.is_empty(), "named before the steps down");
        let path = &Self::context(ctx, &p)[p.up..];
        let Some(known) = path.iter().position(|n| far.once[n.index()]) else {
            return p;
        };
        let mut down: SmallVec<[HNode; 4]> = path[..known].into();
        let mut n = path[known];
        while !far.single[n.index()] {
            down.push(n);
            n = self.e.tree_parent(n).expect("below a single element");
        }
        down.reverse();
        Pos {
            from: Some(smallvec![n]),
            up: 0,
            down,
        }
    }

    /// The element `up` of a [`Pos`] with no step down, if its context shows one.
    fn parent(&self, ctx: &Context, p: &Pos) -> Option<Pos> {
        (p.up + 1 < Self::context(ctx, p).len()).then(|| {
            let above = Pos {
                from: p.from.clone(),
                up: p.up + 1,
                down: SmallVec::new(),
            };
            self.named(ctx, above)
        })
    }

    /// Whether `p` is one of many and its context ends with it: which element is its parent
    /// depends on which one it is.
    fn parent_varies(&self, p: &Pos) -> bool {
        let ends = |from: &Context| p.up + 1 == from.len();
        p.down.is_empty() && p.from.as_ref().is_some_and(ends) && self.is_one_of_many(p)
    }

    /// The parents that `p`, one of many, can have.
    fn possible_parents(&self, p: &Pos) -> Vec<Pos> {
        let far = self.far.as_ref().expect("only there");
        let from = p.from.as_ref().expect("only there");
        let above = self.e.tree_parent(from[p.up]);
        let names = above.and_then(|a| far.names.get(&a)).into_iter().flatten();
        names
            .map(|&n| {
                let mut from = from.clone();
                from.push(n);
                let above = Pos {
                    up: from.len() - 1,
                    from: Some(from),
                    down: SmallVec::new(),
                };
                self.named(&SmallVec::new(), above)
            })
            .collect()
    }

    fn has(&self, ctx: &Context, p: &Pos, c: ClassId) -> bool {
        self.e.nodes[self.node(ctx, p).index()].has(c)
    }

    fn links(&mut self, t: HNode) -> Result<&Links, Stop> {
        if self.links[t.index()].is_none() {
            let links = self.e.tree_links(t, self.far.as_ref());
            self.links[t.index()] = Some(links.ok_or(Stop::NotTree)?);
        }
        Ok(self.links[t.index()].as_ref().expect("just built"))
    }

    /// The distinct occurrences `role` leads to from `p`. Where the parent of `p` varies, all
    /// it can be.
    fn neighbours(&mut self, ctx: &Context, p: &Pos, role: Role) -> Result<Vec<Pos>, Stop> {
        let mut out = self.sure_neighbours(ctx, p, role)?;
        if self.parent_varies(p) {
            for up in self.possible_parents(p) {
                self.step()?;
                self.add_parent(ctx, p, up, role, &mut out)?;
            }
        }
        Ok(out)
    }

    /// [`Self::neighbours`] without a parent that varies: what every such element has.
    fn sure_neighbours(&mut self, ctx: &Context, p: &Pos, role: Role) -> Result<Vec<Pos>, Stop> {
        let hier = self.e.sub_roles.as_ref();
        let t = self.node(ctx, p);
        // The parent, read from its side: an entered copy hangs on the blocked node's edge.
        let up = if p.down.is_empty() {
            self.parent(ctx, p)
        } else {
            let mut up = p.clone();
            up.down.pop();
            Some(up)
        };
        debug_assert!(
            up.is_some() || p.from.is_some() || ctx.len() < self.needs[ctx[0].index()],
            "a clause read past the context it asked for"
        );
        let mut out = Vec::new();
        let came_by = (p.down.is_empty() && p.up > 0).then(|| Self::context(ctx, p)[p.up - 1]);
        let links = self.links(t)?;
        if links.own.iter().any(|&r| role_matches(r, role, hier)) {
            out.push(p.clone());
        }
        for (kid, roles) in &links.kids {
            if roles.iter().any(|&r| role_matches(r, role, hier)) {
                let mut next = p.clone();
                if came_by == Some(*kid) {
                    next.up -= 1;
                } else {
                    next.down.push(*kid);
                }
                out.push(next);
            }
        }
        if let Some(far) = &self.far
            && let Some(edges) = far.edges.get(&t)
        {
            for (to, roles) in edges {
                if roles.iter().any(|&r| role_matches(r, role, hier)) {
                    // None if `to` is blocked or below a blocked node: not in the model.
                    for &n in far.names.get(to).into_iter().flatten() {
                        let there = Pos {
                            from: Some(smallvec![n]),
                            up: 0,
                            down: SmallVec::new(),
                        };
                        out.push(self.named(ctx, there));
                    }
                }
            }
        }
        if let Some(up) = up {
            self.add_parent(ctx, p, up, role, &mut out)?;
        }
        Ok(out)
    }

    /// Add `up`, the parent of `p`, to `out` if `role` leads there.
    fn add_parent(
        &mut self,
        ctx: &Context,
        p: &Pos,
        up: Pos,
        role: Role,
        out: &mut Vec<Pos>,
    ) -> Result<(), Stop> {
        let hier = self.e.sub_roles.as_ref();
        let name = Self::name(ctx, p);
        let above = self.node(ctx, &up);
        let leads = self.links(above)?.kids.iter().any(|(k, roles)| {
            *k == name && roles.iter().any(|&r| role_matches(r.flip(), role, hier))
        });
        // A copy can hang on an individual that its blocker has a far edge to.
        if leads && !out.contains(&up) {
            out.push(up);
        }
        Ok(())
    }
}

fn position(binding: &[(Var, Pos)], v: Var) -> Option<&Pos> {
    binding.iter().find(|(b, _)| *b == v).map(|(_, p)| p)
}
