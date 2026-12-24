//! #664 v5: the blocking regime and the parent-edge relevance sets.
//!
//! Pair-blocking compares a blocked node `y` and its blocker `x`, and their parents `yp`
//! and `xp`. The unravelled copy of `x` placed under `yp` meets its parent only through
//! the restrictions and role rules in `L(x)` that read the parent edge. So the parents must
//! agree on the concepts those restrictions test: the filler of every `∃`/`∀`/`≥`/`≤`
//! (and its complement, for the `≤` count) and the target of every role rule whose role
//! the parent edge, seen from the child, satisfies. That set is `Rel(E)` for the edge's
//! role set `E`.
//!
//! The condition is valid only when nothing carries a requirement past the parent. The
//! tableau materialises role chains (and `TransitiveRole`, lowered to `r∘r ⊑ r`) as edges,
//! which do exactly that (#671, `late1`). So the new condition, with indirect blocking, runs
//! only in the **regime**: no role chain and some inverse reading. Elsewhere the historical
//! subset condition runs, plus edge-set equality when inverses are read.
//!
//! **#671 PR 4: the chain regime.** When the prepared `TBox` is the automaton encoding
//! ([`NonSimpleRoles`]), every `∀` over a non-simple role is a run of state classes, one edge
//! at a time, so nothing reads a materialised chain edge and requirements travel only through
//! labels. The context then materialises a chain edge only between two nominal nodes, and
//! with the gate lift (`RUSTDL_NONSIMPLE_REGIME`) the regime is `inverse_reading && (!chains
//! || encoded)`. That nominal-to-nominal edge is a convenience, not a complete rule: it is
//! derived only from two edges that both join nominals, so a path with two or more
//! anonymous middles never yields it, and nothing sound depends on it (Fable's review of
//! #684, F7). A `∀` or `≤` over a non-simple role that the encoding did not rewrite is an
//! unencoded reader, and its context runs as before (full materialisation, the historical
//! gate). Two tests find one: a concept interned after the profile, and the caller's
//! [`TableauContext::mark_unencoded_reader`] (a query concept the input already interned
//! keeps its old id, so the position scan alone misses it; F2).
//!
//! [`BlockingProfile`] is the part that depends on the prepared ontology only. The
//! reasoner builds it once per prepared ontology and hands it to every context; a context
//! without one builds its own on first use. A context then scans only the concepts interned
//! after the profile's `base_len` (a query's test concept), see `ContextRegime`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use owl_dl_core::{ConceptExpr, ConceptId, Role, RoleId};

use crate::TableauContext;

/// Concepts read through restrictions and role rules, by restriction role.
pub(crate) type ByRole = HashMap<Role, Vec<ConceptId>>;

/// The per-prepared-ontology half of the blocking regime. See the module docs.
#[derive(Debug)]
pub struct BlockingProfile {
    /// Pool concepts `0..base_len` were scanned.
    base_len: usize,
    /// A role chain (or a lowered `TransitiveRole`) is declared.
    chains: bool,
    irregular_chains: bool,
    /// Some restriction or role rule can read a parent edge backwards.
    inverse_reading: bool,
    /// Concepts read by a restriction or role rule on each role.
    by_role: ByRole,
    /// Roles that can consume a materialised chain edge.
    readers: Vec<Role>,
    /// Every role id the edge views range over.
    num_roles: u32,
    /// `Rel` for one edge view (the child's view of its parent), over `by_role`.
    rel_cache: Mutex<HashMap<Role, Arc<Vec<ConceptId>>>>,
}

impl BlockingProfile {
    /// Build from a configured context (hierarchy, inverse pairs and chains declared),
    /// scanning pool concepts `0..base_len`.
    #[must_use]
    pub fn build(ctx: &TableauContext<'_, '_, '_>, base_len: usize) -> Self {
        let (by_role, generates_inverse, readers) = scan(ctx, 0, base_len);
        let mut num_roles = ctx.hierarchy_num_roles();
        for r in by_role.keys() {
            num_roles = num_roles.max(r.role_id().index() + 1);
        }
        let inverse_reading = generates_inverse || reads_inverse(ctx, &by_role, num_roles);
        Self {
            base_len,
            chains: !ctx.chains().is_empty(),
            irregular_chains: false,
            inverse_reading,
            by_role,
            readers,
            num_roles,
            rel_cache: Mutex::new(HashMap::new()),
        }
    }

    /// An irregular role can supply its own tail. Disable materialised
    /// ancestor checks there and compare only bounded generating paths.
    pub fn disable_nested_prefixes(&mut self) {
        self.irregular_chains = true;
    }

    /// Pool concepts below this index are covered.
    #[must_use]
    pub fn base_len(&self) -> usize {
        self.base_len
    }

    /// Whether the new condition applies (before a context's own concepts are added), for an
    /// unencoded ontology. This is the historical gate: no role chains. A context whose
    /// ontology carries the #671 encoding (`TableauContext::set_nonsimple`) may lift the
    /// chain clause under `RUSTDL_NONSIMPLE_REGIME`; that decision is made per context in
    /// `ContextRegime::new`, which also falls back to this gate on a late unencoded reader.
    #[must_use]
    pub fn regime(&self) -> bool {
        !self.chains && self.inverse_reading
    }

    /// Report-only summary for the reach counter: `(chains, inverse_reading)`.
    #[must_use]
    pub fn summary(&self) -> (bool, bool) {
        (self.chains, self.inverse_reading)
    }

    pub(crate) fn chains(&self) -> bool {
        self.chains
    }

    pub(crate) fn num_roles(&self) -> u32 {
        self.num_roles
    }

    /// `Rel` over the profile's own concepts for the edge view `view`.
    pub(crate) fn rel(&self, ctx: &TableauContext<'_, '_, '_>, view: Role) -> Arc<Vec<ConceptId>> {
        if let Some(v) = self
            .rel_cache
            .lock()
            .expect("rel cache poisoned")
            .get(&view)
        {
            return v.clone();
        }
        let v = Arc::new(rel_over(ctx, &self.by_role, view));
        self.rel_cache
            .lock()
            .expect("rel cache poisoned")
            .insert(view, v.clone());
        v
    }
}

/// #671 PR 4: the non-simple roles of an encoded `TBox`, and whether the gate lift is on.
#[derive(Debug, Clone)]
pub struct NonSimpleRoles {
    /// By role id: non-simple (some chain or transitivity reaches it).
    non_simple: Vec<bool>,
    /// `RUSTDL_NONSIMPLE_REGIME`: the regime admits an encoded context with chains.
    lift_gate: bool,
}

impl NonSimpleRoles {
    /// `non_simple` by role id; `lift_gate` from `RUSTDL_NONSIMPLE_REGIME`.
    #[must_use]
    pub fn new(non_simple: Vec<bool>, lift_gate: bool) -> Self {
        Self {
            non_simple,
            lift_gate,
        }
    }

    /// Whether `r` (either direction) is non-simple.
    #[must_use]
    pub fn is_non_simple(&self, r: Role) -> bool {
        self.non_simple
            .get(r.role_id().index() as usize)
            .copied()
            .unwrap_or(false)
    }

    /// Whether the gate lift is on.
    #[must_use]
    pub fn lift_gate(&self) -> bool {
        self.lift_gate
    }
}

/// #671 PR 4: how a context reads non-simple roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContextEncoding {
    /// No encoding was set (`TableauContext::set_nonsimple` not called): the historical path.
    Off,
    /// The context reads the encoding: chain edges between nominal nodes only.
    Encoded,
    /// The encoding was set, but the context reads a non-simple role through a `∀` or `≤`
    /// the encoding did not rewrite (interned after the profile, or marked by the caller),
    /// so it runs unencoded.
    LateUnencoded,
}

/// The per-context half: the profile plus the concepts interned after it.
#[derive(Debug)]
pub(crate) struct ContextRegime {
    pub(crate) profile: Arc<BlockingProfile>,
    extra: ByRole,
    /// The new condition applies (indirect blocking, `Rel(E)` parents, generate last).
    pub(crate) regime: bool,
    /// Edge-role sets must be equal (any regime with inverse reading).
    pub(crate) edge_eq: bool,
    /// #671 PR 4: whether the context reads the encoding.
    pub(crate) encoding: ContextEncoding,
    /// #712: by role id, the role chains' `sup` roles, which the chain rule materialises
    /// on tree edges. Set only where the parent-edge comparison runs (`edge_eq`) with
    /// chains in an unencoded context and the context's builder allowed the filter;
    /// `TableauContext::edges_block` compares these roles one-sidedly there.
    pub(crate) chain_sup: Option<Vec<bool>>,
    /// #712: role chains (or transitive roles) the context does not read through the
    /// #671 encoding: a fallback, `RUSTDL_NONSIMPLE_ENCODE=0`, or a late unencoded reader.
    /// Pair blocking is not proven to give a model there (`late1`, `cap_lp3`), so every
    /// block in such a context is noted (`TableauContext::note_block`).
    pub(crate) unencoded_chains: bool,
    /// #674: signed first legs of proper chains when encoding falls back.
    pub(crate) chain_prefixes: Vec<Role>,
    /// Regular chains whose signed head can be read from the prefix source.
    pub(crate) prefix_heads: Vec<(Role, Role)>,
    /// First legs whose remaining leg can itself be supplied by a proper chain.
    pub(crate) parent_prefixes: Vec<Role>,
    /// First legs followed by at least three edges after expansion.
    pub(crate) grandparent_prefixes: Vec<Role>,
    /// Irregular chains only. Two generating roles supplying a nested
    /// prefix, and whether its tail also reaches past the grandparent.
    pub(crate) tree_prefixes: Vec<(Role, Role, bool)>,
    rel: std::cell::RefCell<HashMap<Role, Arc<Vec<ConceptId>>>>,
}

impl ContextRegime {
    pub(crate) fn new(ctx: &TableauContext<'_, '_, '_>, profile: Arc<BlockingProfile>) -> Self {
        let len = ctx.pool().len();
        let (extra, generates_inverse, mut readers) = scan(ctx, profile.base_len.min(len), len);
        let inverse_reading = profile.inverse_reading
            || generates_inverse
            || reads_inverse(ctx, &extra, profile.num_roles().max(max_role(&extra)));
        let on = ctx.parent_eq_blocking_flag();
        let ns = ctx.nonsimple();
        let late_unencoded = ns.is_some_and(|ns| {
            ctx.unencoded_reader_marked() || late_reader(ctx, ns, profile.base_len.min(len), len)
        });
        if late_unencoded {
            crate::bump_counter!(ctx, late_unencoded_forall);
        }
        let encoded = ns.is_some() && !late_unencoded;
        let lifted = encoded && ns.is_some_and(NonSimpleRoles::lift_gate);
        let edge_eq = on && inverse_reading;
        // #712: the one-sided `sup` comparison of `edges_block`, in unencoded contexts with
        // chains only. `!encoded` is defensive; no test pins it: an encoded context puts
        // no chain edge on a tree edge, so the comparison finds no `sup` role to weigh
        // there (a sabotage that drops the condition changes no test outcome). Off unless
        // the context's builder allowed it (`chain_edge_filter`, off on out-of-profile
        // input).
        let unencoded_chains = !encoded && !ctx.chains().is_empty();
        let mut chain_prefixes = Vec::new();
        let mut prefix_heads = Vec::new();
        let mut parent_prefixes = Vec::new();
        let mut tree_prefixes = Vec::new();
        let mut grandparent_prefixes = Vec::new();
        // Preserve the explicit opt-outs and the separate late-reader path.
        // For r s ⊑ t, an incoming r can start the chain, and an incoming
        // inverse s can start its mirror. A pure transitivity axiom adds
        // no distinct second role and is outside this guard's scope.
        if unencoded_chains
            && ns.is_none()
            && owl_dl_core::nonsimple::encode_enabled()
            && owl_dl_core::nonsimple::state_cap_retry_enabled()
        {
            // Work backwards from readers in both the prepared pool and the
            // query. A derived edge can itself supply either leg of another
            // chain. Keep both orientations, including signed super-roles.
            // Remove each reached chain once so recursive chains terminate.
            readers.extend_from_slice(&profile.readers);
            let mut pending: Vec<_> = ctx
                .chains()
                .iter()
                .copied()
                .filter(|&(first, last, sup)| first != sup || last != sup)
                .collect();
            let mut reached = Vec::new();
            // Only the first frontier contains actual readers. Later ones
            // describe chain legs, which impose no source label by themselves.
            let mut direct = true;
            while !pending.is_empty() && !readers.is_empty() {
                let mut next = Vec::new();
                pending.retain(|&(first, last, sup)| {
                    if readers
                        .iter()
                        .any(|&r| ctx.edge_satisfies(sup, r) || ctx.edge_satisfies(sup.flip(), r))
                    {
                        chain_prefixes.extend([first, last.flip()]);
                        reached.push((first, last, sup));
                        if direct && !profile.irregular_chains {
                            for (prefix, head) in [(first, sup), (last.flip(), sup.flip())] {
                                if readers.iter().any(|&r| ctx.edge_satisfies(head, r)) {
                                    prefix_heads.push((prefix, head));
                                }
                            }
                        }
                        next.extend([first, last]);
                        false
                    } else {
                        true
                    }
                });
                direct = false;
                readers = next;
            }
            // For a ∘ (b ∘ c), a can end at the parent. With a
            // three-edge tail it can end at the grandparent (c08_rnest).
            // Two passes terminate even with recursion. They do not prove completeness.
            let supplied = |role, producers: &[Role]| {
                producers
                    .iter()
                    .any(|&t| ctx.edge_satisfies(t, role) || ctx.edge_satisfies(t.flip(), role))
            };
            let pairs: Vec<_> = reached.iter().map(|&(_, _, t)| t).collect();
            let triples: Vec<_> = reached
                .iter()
                .filter_map(|&(a, b, t)| (supplied(a, &pairs) || supplied(b, &pairs)).then_some(t))
                .collect();
            for &(a, b, _) in &reached {
                for (prefix, tail) in [(a, b), (b.flip(), a.flip())] {
                    if supplied(tail, &pairs) {
                        parent_prefixes.push(prefix);
                        if supplied(tail, &triples) {
                            grandparent_prefixes.push(prefix);
                        }
                    }
                }
            }
            if profile.irregular_chains {
                // #674: a ∘ b ⊑ p can supply the first leg of p ∘ tail.
                // Keep only these two-step witnesses, never the materialised
                // p edge that a newly expanded child could keep refreshing.
                for (a, b, head) in reached {
                    for (left, right, t) in [(a, b, head), (b.flip(), a.flip(), head.flip())] {
                        let supplies = |&p: &Role| ctx.edge_satisfies(t, p);
                        if parent_prefixes.iter().any(supplies) {
                            tree_prefixes.push((
                                left,
                                right,
                                grandparent_prefixes.iter().any(supplies),
                            ));
                        }
                    }
                }
                tree_prefixes.sort_unstable();
                tree_prefixes.dedup();
                parent_prefixes.clear();
                grandparent_prefixes.clear();
            }
            grandparent_prefixes.sort_unstable();
            grandparent_prefixes.dedup();
            chain_prefixes.sort_unstable();
            chain_prefixes.dedup();
            parent_prefixes.sort_unstable();
            parent_prefixes.dedup();
        }
        let chain_sup =
            (edge_eq && !encoded && ctx.chain_edge_filter() && !ctx.chains().is_empty()).then(
                || {
                    let mut sup = Vec::new();
                    for &(_, _, s) in ctx.chains() {
                        let i = s.role_id().index() as usize;
                        if sup.len() <= i {
                            sup.resize(i + 1, false);
                        }
                        sup[i] = true;
                    }
                    sup
                },
            );
        Self {
            regime: on && (!profile.chains() || lifted) && inverse_reading,
            edge_eq,
            chain_sup,
            unencoded_chains,
            chain_prefixes,
            prefix_heads,
            parent_prefixes,
            tree_prefixes,
            grandparent_prefixes,
            encoding: if encoded {
                ContextEncoding::Encoded
            } else if late_unencoded {
                ContextEncoding::LateUnencoded
            } else {
                ContextEncoding::Off
            },
            profile,
            extra,
            rel: std::cell::RefCell::new(HashMap::new()),
        }
    }

    /// `Rel` for the edge view `view` (the child's view of its parent), sorted.
    pub(crate) fn rel(&self, ctx: &TableauContext<'_, '_, '_>, view: Role) -> Arc<Vec<ConceptId>> {
        if let Some(v) = self.rel.borrow().get(&view) {
            return v.clone();
        }
        let base = self.profile.rel(ctx, view);
        let v = if self.extra.is_empty() {
            base
        } else {
            let mut all: Vec<ConceptId> = base.as_ref().clone();
            all.extend(rel_over(ctx, &self.extra, view));
            all.sort_unstable();
            all.dedup();
            Arc::new(all)
        };
        self.rel.borrow_mut().insert(view, v.clone());
        v
    }
}

/// Some pool concept in `from..to` reads a non-simple role through a `∀` or `≤`: a reader
/// the encoding did not rewrite.
fn late_reader(
    ctx: &TableauContext<'_, '_, '_>,
    ns: &NonSimpleRoles,
    from: usize,
    to: usize,
) -> bool {
    let pool = ctx.pool();
    (from..to).any(|i| {
        let id = ConceptId::new(u32::try_from(i).expect("pool size fits in u32"));
        match pool.get(id) {
            ConceptExpr::All(r, _) | ConceptExpr::Max(_, r, _) => ns.is_non_simple(*r),
            _ => false,
        }
    })
}

fn max_role(by_role: &ByRole) -> u32 {
    by_role
        .keys()
        .map(|r| r.role_id().index() + 1)
        .max()
        .unwrap_or(0)
}

/// Collect `role → concepts read` for pool concepts `from..to`, and whether some
/// generating restriction (`∃`/`≥`) runs on an inverse role (it creates predecessors,
/// whose parent edge is read through the named role).
fn scan(ctx: &TableauContext<'_, '_, '_>, from: usize, to: usize) -> (ByRole, bool, Vec<Role>) {
    let mut readers = Vec::new();
    let mut by_role: ByRole = HashMap::new();
    let mut generates_inverse = false;
    let pool = ctx.pool();
    for i in from..to {
        let id = ConceptId::new(u32::try_from(i).expect("pool size fits in u32"));
        let (r, c, generating) = match pool.get(id) {
            ConceptExpr::Some(r, c) | ConceptExpr::Min(_, r, c) => (*r, *c, true),
            ConceptExpr::All(r, c) | ConceptExpr::Max(_, r, c) => (*r, *c, false),
            _ => continue,
        };
        if !generating && !ctx.chains().is_empty() {
            readers.push(r);
        }
        generates_inverse |= generating && r.is_inverse();
        let v = by_role.entry(r).or_default();
        v.push(c);
        if let Some(n) = ctx.complement_of(c) {
            v.push(n);
        }
    }
    // Role rules belong to the prepared TBox, so only the base scan adds them.
    if from == 0
        && let Some(t) = ctx.tbox()
    {
        for rule in &t.role_rules {
            readers.push(rule.role);
            by_role
                .entry(rule.role)
                .or_default()
                .push(rule.target_label);
        }
    }
    readers.sort_unstable();
    readers.dedup();
    (by_role, generates_inverse, readers)
}

/// Some restriction role in `by_role` is satisfied by an inverse edge view.
fn reads_inverse(ctx: &TableauContext<'_, '_, '_>, by_role: &ByRole, num_roles: u32) -> bool {
    by_role
        .keys()
        .any(|&s| (0..num_roles).any(|r| ctx.edge_satisfies(Role::Inverse(RoleId::new(r)), s)))
}

fn rel_over(ctx: &TableauContext<'_, '_, '_>, by_role: &ByRole, view: Role) -> Vec<ConceptId> {
    let mut v: Vec<ConceptId> = Vec::new();
    for (&s, cs) in by_role {
        if ctx.edge_satisfies(view, s) {
            v.extend_from_slice(cs);
        }
    }
    v.sort_unstable();
    v.dedup();
    v
}
