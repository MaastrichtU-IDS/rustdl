//! #661 stage 0: a detect-only blocking validator at the wedge's leaf `Sat` exit
//! (`RUSTDL_661_DETECT=1`; off by default and then free). It evaluates the
//! two-centre unravelling condition of Glimm, Horrocks and Motik (IJCAR 2010,
//! Def. 2; HermiT `BlockingValidator`) for every directly blocked node and counts
//! the blocks that condition would refuse. It changes no answer and no state.
//!
//! - **Parent as centre**: the blocked node's parent `np` with all its
//!   neighbours, every blocked child read with its (final) blocker's labels and
//!   `≤` list at once. A violated clause instance or `≤` count that binds a
//!   mirrored child marks the mirrored children it binds.
//! - **Blocked node as centre**: the node with its blocker's labels and `≤`
//!   list, its real parent `np` (with the real edge roles) and the blocker's other
//!   neighbours. Any violated instance or `≤` count marks the node.
//! - Edge-role sets on `np–n` and `mp–m` must be equal.
//! - `AtMost` heads are satisfied only if the node carries the constraint.
//! - Merged-away and pruned nodes are never read; the blocker chain is chased.
//! - Non-star clauses (a role atom between two non-centre variables: depth-2
//!   bodies, transitivity and chains) are not evaluated and are counted.

use super::{Atom, ClassId, DlClause, HNode, HyperEngine, Role, X, role_matches};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// Counter slots (cumulative over the process).
pub(super) static D661: [AtomicU64; 17] = [const { AtomicU64::new(0) }; 17];
const EXITS: usize = 0;
const BLOCKED: usize = 1;
const EQUALITY: usize = 2;
const CHECKED: usize = 3;
const INV_EDGE: usize = 4;
const INV_PARENT: usize = 5;
const INV_BLOCKED: usize = 6;
const INV_ANY: usize = 7;
const EXITS_INV: usize = 8;
const NANOS: usize = 9;
const NONSTAR_SKIPS: usize = 10;
const GHOST_SKIPS: usize = 11;
const BUDGET_HITS: usize = 12;
const CHASED: usize = 13;
const NONSTAR_CLAUSES: usize = 14;
const DECIDES_INV: usize = 15;
const REROOTED: usize = 16;

/// Work cap (bindings tried) per centre evaluation; a hit is counted, not flagged.
const BUDGET: u64 = 200_000;

/// Diagnostic only (`RUSTDL_661_NOBLOCK=1`): no node is ever blocked.
pub(super) fn noblock661() -> bool {
    static F: OnceLock<bool> = OnceLock::new();
    *F.get_or_init(|| std::env::var_os("RUSTDL_661_NOBLOCK").is_some_and(|v| v != "0"))
}

pub(super) fn detect661_on() -> bool {
    static F: OnceLock<bool> = OnceLock::new();
    *F.get_or_init(|| std::env::var_os("RUSTDL_661_DETECT").is_some_and(|v| v != "0"))
}

/// One node of a mirrored neighbourhood.
struct VNode<'a> {
    labels: &'a [ClassId],
    at_most: &'a [(Role, Option<ClassId>, u32)],
    /// Roles from the centre to this neighbour (centre's perspective).
    roles: Vec<Role>,
    mirrored: bool,
    real: HNode,
}

fn has(labels: &[ClassId], c: ClassId) -> bool {
    labels.binary_search(&c).is_ok()
}

fn carries(at_most: &[(Role, Option<ClassId>, u32)], r: Role, q: Option<ClassId>, n: u32) -> bool {
    at_most
        .iter()
        .any(|&(r2, q2, n2)| r2 == r && q2 == q && n2 <= n)
}

pub(super) fn report661() {
    if !detect661_on() {
        return;
    }
    let v: Vec<u64> = D661.iter().map(|a| a.load(Relaxed)).collect();
    eprintln!(
        "DETECT661 exits={} blocked={} equality={} checked={} inv_edge={} inv_parent={} \
         inv_blocked={} inv_any={} exits_inv={} decides_inv={} ms={} nonstar_skips={} \
         nonstar_clauses={} rerooted={} ghost_skips={} budget_hits={} chased={}",
        v[EXITS],
        v[BLOCKED],
        v[EQUALITY],
        v[CHECKED],
        v[INV_EDGE],
        v[INV_PARENT],
        v[INV_BLOCKED],
        v[INV_ANY],
        v[EXITS_INV],
        v[DECIDES_INV],
        v[NANOS] / 1_000_000,
        v[NONSTAR_SKIPS],
        v[NONSTAR_CLAUSES].saturating_sub(1),
        v[REROOTED],
        v[GHOST_SKIPS],
        v[BUDGET_HITS],
        v[CHASED],
    );
}

impl HyperEngine<'_> {
    /// Whether `n` is a live node: its own representative and not pruned.
    fn live661(&self, n: HNode) -> bool {
        n.index() < self.nodes.len() && self.resolve(n) == n && !self.nodes[n.index()].pruned
    }

    /// The live neighbours of `c` with the roles from `c` to each (resolved,
    /// sorted, deduplicated), excluding `c` itself.
    fn nbrs661(&self, c: HNode) -> Vec<(HNode, Vec<Role>)> {
        let mut out: Vec<(HNode, Vec<Role>)> = Vec::new();
        let push = |t: HNode, r: Role, out: &mut Vec<(HNode, Vec<Role>)>| {
            if let Some(e) = out.iter_mut().find(|(n, _)| *n == t) {
                if !e.1.contains(&r) {
                    e.1.push(r);
                }
            } else {
                out.push((t, vec![r]));
            }
        };
        for &(r, t) in &self.nodes[c.index()].edges {
            let t = self.resolve(t);
            if t != c && self.live661(t) {
                push(t, r, &mut out);
            }
        }
        for &(_, p) in &self.nodes[c.index()].preds {
            let p = self.resolve(p);
            if p == c || !self.live661(p) {
                continue;
            }
            for &(r, t) in &self.nodes[p.index()].edges {
                if self.resolve(t) == c {
                    push(p, r.flip(), &mut out);
                }
            }
        }
        for (_, rs) in &mut out {
            rs.sort_unstable_by_key(|r| (r.role_id().index(), r.is_inverse()));
        }
        out
    }

    /// Roles from `p` to `ch` (both resolved), sorted.
    fn roles661(&self, p: HNode, ch: HNode) -> Vec<Role> {
        self.nbrs661(p)
            .into_iter()
            .find(|(t, _)| *t == ch)
            .map(|(_, r)| r)
            .unwrap_or_default()
    }

    /// The direct blocker of live node `n`, chased to a blocker that is not itself
    /// blocked. `None` if `n` is not blocked or the chain reads a dead node.
    fn final_blocker661(&mut self, n: HNode) -> Option<Result<HNode, ()>> {
        let ord = self.nodes.hdr(n.index()).order;
        let mut m = self.blocked_scan(n, ord)?;
        let mut hops = 0;
        loop {
            if !self.live661(m) {
                return Some(Err(()));
            }
            if self.nodes[m.index()].parent.is_none() || hops >= 32 {
                break;
            }
            let ord = self.nodes.hdr(m.index()).order;
            match self.blocked_scan(m, ord) {
                Some(m2) => {
                    m = m2;
                    hops += 1;
                }
                None => break,
            }
        }
        if hops > 0 {
            D661[CHASED].fetch_add(1, Relaxed);
        }
        Some(Ok(m))
    }

    /// The detector itself, called at a leaf `Sat`. Restores the stats it touches.
    pub(super) fn detect661(&mut self) {
        if !detect661_on() {
            return;
        }
        let t0 = std::time::Instant::now();
        let saved = self.stats.clone();
        self.nodes.sync();
        D661[EXITS].fetch_add(1, Relaxed);
        if D661[NONSTAR_CLAUSES].load(Relaxed) == 0 {
            let ns = (0..self.num_clauses())
                .filter(|&ci| !star661(self.clause(ci)))
                .count();
            if std::env::var_os("RUSTDL_661_DETECT_TRACE").is_some() {
                for ci in (0..self.num_clauses()).filter(|&ci| !star661(self.clause(ci))) {
                    eprintln!("DETECT661 nonstar {ci}: {:?}", self.clause(ci));
                }
            }
            D661[NONSTAR_CLAUSES].store(ns as u64 + 1, Relaxed);
        }
        // Blocked live nodes with a live parent: (n, np, m final blocker).
        let mut blocked: Vec<(HNode, HNode, HNode)> = Vec::new();
        for i in 0..self.nodes.len() {
            let n = HNode(u32::try_from(i).expect("fits"));
            if !self.live661(n) {
                continue;
            }
            let Some(np) = self.nodes[i].parent else {
                continue;
            };
            let np = self.resolve(np);
            if !self.live661(np) {
                continue;
            }
            match self.final_blocker661(n) {
                None => {}
                Some(Err(())) => {
                    D661[GHOST_SKIPS].fetch_add(1, Relaxed);
                }
                Some(Ok(m)) => {
                    if std::env::var_os("RUSTDL_661_DETECT_TRACE").is_some() {
                        let mp = self.nodes[m.index()].parent;
                        eprintln!(
                            "DETECT661 block n={n:?} L={:?} np={np:?} L={:?} | m={m:?} L={:?} mp={mp:?} L={:?}",
                            self.nodes[n.index()].labels,
                            self.nodes[np.index()].labels,
                            self.nodes[m.index()].labels,
                            mp.map(|p| self.nodes[self.resolve(p).index()].labels.clone())
                        );
                    }
                    blocked.push((n, np, m));
                }
            }
        }
        D661[BLOCKED].fetch_add(blocked.len() as u64, Relaxed);
        let mut invalid: Vec<HNode> = Vec::new();
        // Equality short-circuit and edge-role check; collect the parents to check.
        let mut parents: Vec<HNode> = Vec::new();
        let mut to_check: Vec<(HNode, HNode, HNode)> = Vec::new();
        for &(n, np, m) in &blocked {
            let Some(mp) = self.nodes[m.index()].parent.map(|p| self.resolve(p)) else {
                // A root blocker: no pair condition to read; check the node centre.
                to_check.push((n, np, m));
                continue;
            };
            let r_n = self.roles661(np, n);
            let r_m = self.roles661(mp, m);
            if r_n != r_m {
                D661[INV_EDGE].fetch_add(1, Relaxed);
                invalid.push(n);
                continue;
            }
            let eq = self.nodes[n.index()].labels == self.nodes[m.index()].labels
                && self.nodes[np.index()].labels == self.nodes[mp.index()].labels
                && self.nodes[n.index()].at_most == self.nodes[m.index()].at_most
                && self.nodes[np.index()].at_most == self.nodes[mp.index()].at_most;
            if eq {
                D661[EQUALITY].fetch_add(1, Relaxed);
                continue;
            }
            D661[CHECKED].fetch_add(1, Relaxed);
            to_check.push((n, np, m));
            if !parents.contains(&np) {
                parents.push(np);
            }
        }
        let blocker_of: std::collections::HashMap<HNode, HNode> =
            blocked.iter().map(|&(n, _, m)| (n, m)).collect();
        // Parent as centre, every blocked child mirrored at once.
        for &np in &parents {
            let nb = self.nbrs661(np);
            let view: Vec<VNode<'_>> = nb
                .into_iter()
                .map(|(t, roles)| {
                    let src = blocker_of.get(&t).copied();
                    let s = src.unwrap_or(t);
                    VNode {
                        labels: &self.nodes[s.index()].labels,
                        at_most: &self.nodes[s.index()].at_most,
                        roles,
                        mirrored: src.is_some(),
                        real: t,
                    }
                })
                .collect();
            if !view.iter().any(|v| v.mirrored) {
                continue;
            }
            let centre = VNode {
                labels: &self.nodes[np.index()].labels,
                at_most: &self.nodes[np.index()].at_most,
                roles: Vec::new(),
                mirrored: false,
                real: np,
            };
            let hits = self.eval661(&centre, &view, true);
            for i in hits {
                let n = view[i].real;
                if view[i].mirrored && !invalid.contains(&n) {
                    D661[INV_PARENT].fetch_add(1, Relaxed);
                    invalid.push(n);
                }
            }
        }
        // Blocked node as centre: the blocker's labels under the node's own parent.
        for &(n, np, m) in &to_check {
            let mp = self.nodes[m.index()].parent.map(|p| self.resolve(p));
            let mut view: Vec<VNode<'_>> = vec![VNode {
                labels: &self.nodes[np.index()].labels,
                at_most: &self.nodes[np.index()].at_most,
                roles: self.roles661(n, np),
                mirrored: false,
                real: np,
            }];
            for (t, roles) in self.nbrs661(m) {
                if Some(t) == mp || t == n {
                    continue;
                }
                view.push(VNode {
                    labels: &self.nodes[t.index()].labels,
                    at_most: &self.nodes[t.index()].at_most,
                    roles,
                    mirrored: false,
                    real: t,
                });
            }
            let centre = VNode {
                labels: &self.nodes[m.index()].labels,
                at_most: &self.nodes[m.index()].at_most,
                roles: Vec::new(),
                mirrored: true,
                real: n,
            };
            if !self.eval661(&centre, &view, false).is_empty() && !invalid.contains(&n) {
                D661[INV_BLOCKED].fetch_add(1, Relaxed);
                invalid.push(n);
            }
        }
        D661[INV_ANY].fetch_add(invalid.len() as u64, Relaxed);
        if !invalid.is_empty() {
            D661[EXITS_INV].fetch_add(1, Relaxed);
            self.inv661_this_decide = true;
            if std::env::var_os("RUSTDL_661_DETECT_TRACE").is_some() {
                eprintln!("DETECT661 invalid {invalid:?}");
            }
        }
        self.stats = saved;
        D661[NANOS].fetch_add(u64::try_from(t0.elapsed().as_nanos()).unwrap_or(0), Relaxed);
    }

    /// Violations in the view: the neighbour indices bound by violated clause
    /// instances and `≤` counts (a violation binding no neighbour returns
    /// `usize::MAX`). With `parent_centre`, only instances binding a mirrored
    /// neighbour count, and only clauses with a successor variable are read.
    fn eval661(&self, c: &VNode<'_>, view: &[VNode<'_>], parent_centre: bool) -> Vec<usize> {
        let hier = self.sub_roles.as_ref();
        let mut hits: Vec<usize> = Vec::new();
        // `≤` counted in the view.
        for &(r, q, k) in c.at_most {
            let bound: Vec<usize> = (0..view.len())
                .filter(|&i| {
                    view[i].roles.iter().any(|&e| role_matches(e, r, hier))
                        && q.is_none_or(|q| has(view[i].labels, q))
                })
                .collect();
            if bound.len() > k as usize
                && (!parent_centre || bound.iter().any(|&i| view[i].mirrored))
            {
                hits.extend(bound);
            }
        }
        let mut budget = BUDGET;
        for ci in 0..self.num_clauses() {
            let rerooted;
            let mut cl = self.clause(ci);
            if !star661(cl) {
                // A path through a hub variable (depth-2 bodies, `∀r.∀s.C`) is a star
                // around the hub: evaluate it with the hub as the centre.
                let Some(h) = hub661(cl) else {
                    D661[NONSTAR_SKIPS].fetch_add(1, Relaxed);
                    continue;
                };
                rerooted = reroot661(cl, h);
                cl = &rerooted;
                D661[REROOTED].fetch_add(1, Relaxed);
            }
            if !cl
                .body
                .iter()
                .all(|a| !matches!(*a, Atom::Class(k, v) if v == X && !has(c.labels, k)))
            {
                continue;
            }
            let yvars = yvars661(cl);
            if parent_centre && yvars.is_empty() {
                continue;
            }
            if !parent_centre && yvars.is_empty() && !generating661(cl) {
                // The blocker's labels are closed under X-only Horn and disjunctive
                // clauses; only a generating head can read the swapped parent.
                continue;
            }
            let mut bind: Vec<usize> = vec![usize::MAX; yvars.len()];
            self.enum661(
                cl,
                c,
                view,
                &yvars,
                0,
                &mut bind,
                &mut budget,
                parent_centre,
                &mut hits,
            );
            if budget == 0 {
                D661[BUDGET_HITS].fetch_add(1, Relaxed);
                break;
            }
        }
        hits.sort_unstable();
        hits.dedup();
        hits
    }

    #[allow(clippy::too_many_arguments)]
    fn enum661(
        &self,
        cl: &DlClause,
        c: &VNode<'_>,
        view: &[VNode<'_>],
        yvars: &[u32],
        k: usize,
        bind: &mut Vec<usize>,
        budget: &mut u64,
        parent_centre: bool,
        hits: &mut Vec<usize>,
    ) {
        if *budget == 0 {
            return;
        }
        let hier = self.sub_roles.as_ref();
        if k == yvars.len() {
            *budget -= 1;
            let at = |v: u32| -> Option<usize> {
                if v == X {
                    None
                } else {
                    yvars.iter().position(|&y| y == v).map(|p| bind[p])
                }
            };
            // Body equalities.
            for a in &cl.body {
                if let Atom::Equal(u, v) = *a
                    && at(u) != at(v)
                {
                    return;
                }
            }
            if parent_centre && !bind.iter().any(|&i| view[i].mirrored) {
                return;
            }
            let lab = |v: u32| at(v).map_or(c.labels, |i| view[i].labels);
            let sat = cl.head.iter().any(|a| match *a {
                Atom::Class(k2, v) => has(lab(v), k2),
                Atom::Role(r, u, v) => match (at(u), at(v)) {
                    (None, Some(i)) => view[i].roles.iter().any(|&e| role_matches(e, r, hier)),
                    (Some(i), None) => view[i]
                        .roles
                        .iter()
                        .any(|&e| role_matches(e.flip(), r, hier)),
                    _ => true,
                },
                Atom::Exists(r, k2, v) => {
                    v != X
                        || view.iter().any(|w| {
                            w.roles.iter().any(|&e| role_matches(e, r, hier)) && has(w.labels, k2)
                        })
                }
                Atom::AtLeast(r, q, n, v) => {
                    v != X
                        || view
                            .iter()
                            .filter(|w| {
                                w.roles.iter().any(|&e| role_matches(e, r, hier))
                                    && q.is_none_or(|q| has(w.labels, q))
                            })
                            .count()
                            >= n as usize
                }
                Atom::AtMost(r, q, n, v) => {
                    carries(at(v).map_or(c.at_most, |i| view[i].at_most), r, q, n)
                }
                Atom::Equal(u, v) => at(u) == at(v),
            });
            if !sat {
                if bind.is_empty() {
                    hits.push(usize::MAX);
                } else {
                    hits.extend(bind.iter().copied());
                }
            }
            return;
        }
        let y = yvars[k];
        'cand: for i in 0..view.len() {
            for a in &cl.body {
                let ok = match *a {
                    Atom::Class(k2, v) if v == y => has(view[i].labels, k2),
                    Atom::Role(r, u, v) if u == X && v == y => {
                        view[i].roles.iter().any(|&e| role_matches(e, r, hier))
                    }
                    Atom::Role(r, u, v) if v == X && u == y => view[i]
                        .roles
                        .iter()
                        .any(|&e| role_matches(e.flip(), r, hier)),
                    _ => true,
                };
                if !ok {
                    continue 'cand;
                }
            }
            bind[k] = i;
            self.enum661(cl, c, view, yvars, k + 1, bind, budget, parent_centre, hits);
            if *budget == 0 {
                return;
            }
        }
        bind[k] = usize::MAX;
    }
}

/// The successor variables of a clause body.
fn yvars661(cl: &DlClause) -> Vec<u32> {
    let mut v: Vec<u32> = Vec::new();
    for a in &cl.body {
        let ws: [u32; 2] = match *a {
            Atom::Class(_, w) => [w, X],
            Atom::Role(_, u, w) | Atom::Equal(u, w) => [u, w],
            _ => [X, X],
        };
        for w in ws {
            if w != X && !v.contains(&w) {
                v.push(w);
            }
        }
    }
    v
}

/// Whether every body role atom touches the centre variable.
fn star661(cl: &DlClause) -> bool {
    cl.body
        .iter()
        .all(|a| !matches!(*a, Atom::Role(_, u, v) if u != X && v != X))
}

/// Whether the clause has a generating (`∃` / `≥`) head atom on the centre.
fn generating661(cl: &DlClause) -> bool {
    cl.head
        .iter()
        .any(|a| matches!(*a, Atom::Exists(_, _, v) | Atom::AtLeast(_, _, _, v) if v == X))
}

/// A variable that every body role atom touches, if any.
fn hub661(cl: &DlClause) -> Option<u32> {
    let roles: Vec<(u32, u32)> = cl
        .body
        .iter()
        .filter_map(|a| match *a {
            Atom::Role(_, u, v) => Some((u, v)),
            _ => None,
        })
        .collect();
    let (u0, v0) = *roles.first()?;
    [u0, v0]
        .into_iter()
        .find(|&h| roles.iter().all(|&(u, v)| u == h || v == h))
}

/// The clause with variables `X` and `h` swapped.
fn reroot661(cl: &DlClause, h: u32) -> DlClause {
    let sw = |v: u32| {
        if v == X {
            h
        } else if v == h {
            X
        } else {
            v
        }
    };
    let map = |a: &Atom| match *a {
        Atom::Class(c, v) => Atom::Class(c, sw(v)),
        Atom::Role(r, u, v) => Atom::Role(r, sw(u), sw(v)),
        Atom::Exists(r, c, v) => Atom::Exists(r, c, sw(v)),
        Atom::AtMost(r, q, n, v) => Atom::AtMost(r, q, n, sw(v)),
        Atom::AtLeast(r, q, n, v) => Atom::AtLeast(r, q, n, sw(v)),
        Atom::Equal(u, v) => Atom::Equal(sw(u), sw(v)),
    };
    DlClause {
        body: cl.body.iter().map(map).collect(),
        head: cl.head.iter().map(map).collect(),
    }
}
