//! ALC expansion rules.
//!
//! Each rule is a function from `(&mut TableauContext, NodeId)` to
//! `RuleOutcome`. The driver in [`crate::saturate`] picks a non-blocked
//! node, asks each rule whether it applies, and stops when no rule
//! adds anything (saturation) or a clash appears.
//!
//! ## Phase 2 commit 6 scope
//!
//! Deterministic rules covered:
//!
//! - `⊓` decomposition at a single node ([`apply_and`])
//! - `∀` propagation along role edges ([`apply_forall`])
//! - `⊑` via the four absorbed-TBox families:
//!   [`apply_concept_rules`], [`apply_nominal_rules`],
//!   [`apply_role_rules`], [`apply_residual_gcis`]
//! - `∃` generation with naive subset blocking ([`apply_exists`])
//!
//! The non-deterministic `⊔` rule lives in [`crate::search`] since it
//! requires a backtracking driver rather than a fixed-point sweep.

use crate::TableauContext;
use crate::deps::union;
use crate::graph::{DepSet, NodeId};
use owl_dl_core::{ConceptExpr, ConceptId, Role, RoleId};
use smallvec::SmallVec;

/// What happened when a rule was asked to apply at a node.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RuleOutcome {
    /// The rule added at least one label or edge. Saturation must
    /// continue.
    Applied,
    /// The rule had nothing new to add at this node.
    NoChange,
}

/// ⊓-rule: for every `And([c1, …, cn])` in `L(x)`, add each `ci` to
/// `L(x)`.
///
/// Returns [`RuleOutcome::Applied`] if any operand was newly inserted
/// at `node`.
///
/// Implementation note: we snapshot the relevant `ConceptId`s first to
/// release the borrow on the graph before calling `add_label` (which
/// also borrows `&mut`).
pub fn apply_and(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_and);
    // Snapshot (operand, deps) pairs first to release the graph
    // borrow before any `add_label_with_deps` mutates the node. The
    // conclusion's deps inherit from the triggering `And` label.
    //
    // Skip conjuncts that are already labels — they'd round-trip
    // through `add_label_with_deps` and return `false` after paying
    // the deps clone. The current label set is sorted by
    // construction, so the presence check is one binary search per
    // conjunct.
    let pending: Vec<(ConceptId, DepSet)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        let labels = n.labels();
        let mut out = Vec::new();
        for (pos, &c) in labels.iter().enumerate() {
            if let ConceptExpr::And(args) = pool.get(c) {
                let deps = &n.label_deps[pos];
                for &arg in args {
                    if labels.binary_search(&arg).is_err() {
                        out.push((arg, deps.clone()));
                    }
                }
            }
        }
        out
    };
    let mut applied = false;
    for (c, deps) in pending {
        if ctx.add_label_with_deps(node, c, &deps) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// ∀-rule: for every `All(R, C)` in `L(x)` and every R-edge
/// `x —R→ y`, add `C` to `L(y)`.
///
/// #485: with [`crate::max_zero_forall_enabled`], a `≤0 R.C` label is read as
/// `∀R.¬C` (`¬C` the registered complement of `C`; not for a data range), with the
/// same deps.
///
/// The neighbours are chosen by [`TableauContext::edge_satisfies`] over the
/// out-edges and the in-edges (read through the inverse), so sub-roles and
/// inverses count as they do for [`apply_max`].
///
/// Returns [`RuleOutcome::Applied`] if any successor's label set
/// gained a new concept.
///
/// Implementation note: we snapshot every applicable
/// `(target, concept)` pair before touching `add_label` so the
/// graph-read and graph-write borrows don't overlap.
pub fn apply_forall(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_forall);
    // `(target, body, deps, from ≤0)`. Conclusion deps = deps of the
    // `All`-label ∪ deps of the matching edge (outgoing or incoming).
    let pending: Vec<(NodeId, ConceptId, DepSet, bool)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        let mut out = Vec::new();
        let max_zero = ctx.max_zero_forall();
        for (pos, &c) in n.labels().iter().enumerate() {
            let as_all = match pool.get(c) {
                ConceptExpr::All(role, body) => Some((*role, *body, false)),
                // #485: `≤0 R.C` is `∀R.¬C`. Without this its conclusion came only
                // from the search's choose rule, after every open disjunction.
                ConceptExpr::Max(0, role, body)
                    if max_zero && ctx.dkey_range_of(*body).is_none() =>
                {
                    ctx.complement_of(*body).map(|neg| (*role, neg, true))
                }
                _ => None,
            };
            if let Some((wanted, body, from_max_zero)) = as_all {
                let all_deps = &n.label_deps[pos];
                // Outgoing edges first, in `edges` order — index into
                // `edge_deps` matches.
                for (epos, &(edge_role, neighbour)) in n.edges.iter().enumerate() {
                    if ctx.edge_satisfies(Role::Named(edge_role), wanted) {
                        let combined = union(all_deps, &n.edge_deps[epos]);
                        out.push((neighbour, body, combined, from_max_zero));
                    }
                }
                for (epos, &(edge_role, neighbour)) in n.in_edges.iter().enumerate() {
                    if ctx.edge_satisfies(Role::Inverse(edge_role), wanted) {
                        let combined = union(all_deps, &n.in_edge_deps[epos]);
                        out.push((neighbour, body, combined, from_max_zero));
                    }
                }
            }
        }
        out
    };
    let mut applied = false;
    for (target, body, deps, from_max_zero) in pending {
        if ctx.add_label_with_deps(target, body, &deps) {
            applied = true;
            if from_max_zero {
                crate::bump_counter!(ctx, max_zero_forall);
            }
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// `ConceptRule` family: for every absorbed
/// `ConceptRule { trigger, conclusion }` whose `trigger` (as
/// [`ConceptExpr::Atomic`]) appears in `L(node)`, add `conclusion` to
/// `L(node)`.
///
/// Returns [`RuleOutcome::NoChange`] when the context has no `TBox`.
pub fn apply_concept_rules(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_concept_rules);
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.concept_rules.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Trigger class + the deps of the `Atomic(trigger)` label that
    // licenses each rule firing. Conclusion deps inherit from the
    // triggering atomic label.
    //
    // We also snapshot the current label set so the pending-list
    // construction below can skip conclusions that are already
    // present — those would round-trip through `add_label_with_deps`
    // and return `false` anyway, but a deps clone has already been
    // paid. Filtering early saves the clone on every duplicate; on
    // pizza this rule's clone chain is the top exclusive-time frame.
    let (label_snapshot, triggers) = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        let triggers: Vec<(owl_dl_core::ClassId, DepSet)> = n
            .labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Atomic(cls) => Some((*cls, n.label_deps[pos].clone())),
                _ => None,
            })
            .collect();
        let label_snapshot: SmallVec<[ConceptId; 8]> = n.labels().iter().copied().collect();
        (label_snapshot, triggers)
    };
    if triggers.is_empty() {
        return RuleOutcome::NoChange;
    }
    // (conclusion, deps) pairs. Index lookup is O(triggers + hits).
    // Fall back to the linear scan only when callers built the TBox
    // by hand without calling `finalize()` — e.g., tableau unit tests.
    //
    // `Or(_)` conclusions are **deferred**: skipped here and
    // materialised at saturate stable-state by
    // [`apply_deferred_concept_or_rules`], only when no disjunct is
    // already present. This is the Lever-A extension to per-trigger
    // disjunctions (see `docs/lazy-unfolding-plan.md` §C); it keeps
    // the universal-disjunction branching out of the inner
    // saturation loop, where it otherwise propagates to every
    // successor that inherits the trigger.
    let pool = ctx.pool();
    let pending: Vec<(ConceptId, DepSet)> = if tbox.concept_rules_by_trigger.is_empty() {
        let mut out = Vec::new();
        for (trigger, deps) in &triggers {
            for rule in &tbox.concept_rules {
                if rule.trigger == *trigger
                    && !matches!(pool.get(rule.conclusion), ConceptExpr::Or(_))
                    && label_snapshot.binary_search(&rule.conclusion).is_err()
                {
                    out.push((rule.conclusion, deps.clone()));
                }
            }
        }
        out
    } else {
        let mut out = Vec::new();
        for (trigger, deps) in &triggers {
            if let Some(conclusions) = tbox.concept_rules_by_trigger.get(trigger) {
                for &c in conclusions {
                    if !matches!(pool.get(c), ConceptExpr::Or(_))
                        && label_snapshot.binary_search(&c).is_err()
                    {
                        out.push((c, deps.clone()));
                    }
                }
            }
        }
        out
    };
    let mut applied = false;
    for (c, deps) in pending {
        if ctx.add_label_with_deps(node, c, &deps) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// `NominalRule` family: for every absorbed
/// `NominalRule { individual, conclusion }` whose
/// [`ConceptExpr::Nominal`] form appears in `L(node)`, add
/// `conclusion` to `L(node)`.
///
/// Phase 2 ALC does not yet handle individual-identity merges; this
/// rule is wired but only fires when a nominal literal happens to
/// label some node (e.g., from a `ClassAssertion` lowering not yet
/// implemented here). Kept in the driver so the integration point is
/// stable for Phase 5.
pub fn apply_nominal_rules(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_nominal_rules);
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.nominal_rules.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Nominal trigger + the deps of its `Nominal(_)` label.
    let individuals: Vec<(owl_dl_core::IndividualId, DepSet)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        n.labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Nominal(i) => Some((*i, n.label_deps[pos].clone())),
                _ => None,
            })
            .collect()
    };
    if individuals.is_empty() {
        return RuleOutcome::NoChange;
    }
    let pending: Vec<(ConceptId, DepSet)> = if tbox.nominal_rules_by_individual.is_empty() {
        let mut out = Vec::new();
        for (ind, deps) in &individuals {
            for rule in &tbox.nominal_rules {
                if rule.individual == *ind {
                    out.push((rule.conclusion, deps.clone()));
                }
            }
        }
        out
    } else {
        let mut out = Vec::new();
        for (ind, deps) in &individuals {
            if let Some(conclusions) = tbox.nominal_rules_by_individual.get(ind) {
                for &c in conclusions {
                    out.push((c, deps.clone()));
                }
            }
        }
        out
    };
    let mut applied = false;
    for (c, deps) in pending {
        if ctx.add_label_with_deps(node, c, &deps) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// `RoleRule` family: for every absorbed
/// `RoleRule { role, guard, target_label }` and every edge
/// `node —role→ y`, add `target_label` to `L(y)` if either
/// `guard` is `None` or [`ConceptExpr::Atomic(guard)`] is in
/// `L(node)`.
pub fn apply_role_rules(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_role_rules);
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.role_rules.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Fall back to the linear scan when the partitioned indices have
    // not been finalized — guarded by both partitions being empty
    // *and* `role_rules` being non-empty (i.e. a hand-built TBox that
    // skipped `finalize`).
    let use_index =
        !(tbox.unguarded_role_rules.is_empty() && tbox.guarded_role_rules_by_guard.is_empty());
    // `(target_node, conclusion_label, deps)`. Unguarded rules
    // inherit only the matching edge's deps. Guarded rules also
    // include the deps of the guard atomic on `node`.
    let pending: Vec<(NodeId, ConceptId, DepSet)> = {
        let pool = ctx.pool();
        let n = ctx.graph().node(node);
        // guard class → deps of its Atomic label on `node`
        let guards_present: std::collections::HashMap<owl_dl_core::ClassId, DepSet> = n
            .labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Atomic(cls) => Some((*cls, n.label_deps[pos].clone())),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        // Helper closure: yield matching (edge_role, neighbour, edge_deps)
        // triples for a wanted role.
        let matching_edges = |rule_role: Role| {
            let mut triples: Vec<(Role, NodeId, DepSet)> = Vec::new();
            for (pos, &(role, neighbour)) in n.edges.iter().enumerate() {
                if ctx.edge_satisfies(Role::Named(role), rule_role) {
                    triples.push((Role::Named(role), neighbour, n.edge_deps[pos].clone()));
                }
            }
            for (pos, &(role, neighbour)) in n.in_edges.iter().enumerate() {
                if ctx.edge_satisfies(Role::Inverse(role), rule_role) {
                    triples.push((Role::Inverse(role), neighbour, n.in_edge_deps[pos].clone()));
                }
            }
            triples
        };
        if use_index {
            for rule in &tbox.unguarded_role_rules {
                for (_, neighbour, edge_deps) in matching_edges(rule.role) {
                    out.push((neighbour, rule.target_label, edge_deps));
                }
            }
            for (g, guard_deps) in &guards_present {
                if let Some(rules) = tbox.guarded_role_rules_by_guard.get(g) {
                    for rule in rules {
                        for (_, neighbour, edge_deps) in matching_edges(rule.role) {
                            let combined = union(guard_deps, &edge_deps);
                            out.push((neighbour, rule.target_label, combined));
                        }
                    }
                }
            }
        } else {
            for rule in &tbox.role_rules {
                let guard_deps_opt: Option<&DepSet> = match rule.guard {
                    None => None,
                    Some(g) => guards_present.get(&g),
                };
                if rule.guard.is_some() && guard_deps_opt.is_none() {
                    continue;
                }
                for (_, neighbour, edge_deps) in matching_edges(rule.role) {
                    let combined = match guard_deps_opt {
                        None => edge_deps,
                        Some(gd) => union(gd, &edge_deps),
                    };
                    out.push((neighbour, rule.target_label, combined));
                }
            }
        }
        out
    };
    let mut applied = false;
    for (target, c, deps) in pending {
        if ctx.add_label_with_deps(target, c, &deps) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// `≥n d.K` over a data range `K` (`n ≥ 1`) fires the role rules that read a `d`-edge from
/// its value back to its source.
///
/// [`apply_min`] makes no node for the values of a data range (they are counted, not
/// built), so [`apply_role_rules`] never sees the edge. An absorbed `∃d.⊤ ⊑ T`, which is the
/// rule `⊤ ⊑ ∀d⁻.T`, stayed silent on a node with `≥1 d.K`.
///
/// Sound: in every model of the branch the node's element `x` has a `d`-value `v` in `K`,
/// whatever `n ≥ 1` is and whatever the hierarchy, a `≤` or a disjointness say about the
/// others. If no such `v` can exist (`K` too small, `≤0 d`), the branch has no model, and
/// every consequence is right. `d ⊑ e` makes `x` an `e⁻`-neighbour of `v`, so a rule
/// `G ⊑ ∀e⁻.T` with `v` in `G` gives `x : T`. `v` is known to be in `K`, in the `F` of each
/// `∀e.F` at the node, and in what these are told to be, and in no other class.
///
/// Deps: the rules hold everywhere and `v` exists because of the `≥n` label alone, so the
/// conclusion depends on exactly what that label depends on, and on the `∀` where `F` was
/// used. When a branch that added a label is undone, the trail takes the conclusion with it.
pub fn apply_data_min_role_rules(
    ctx: &mut TableauContext<'_, '_, '_>,
    node: NodeId,
) -> RuleOutcome {
    if ctx.value_role_rules.is_empty() {
        return RuleOutcome::NoChange;
    }
    let pending: Vec<(ConceptId, DepSet)> = {
        let n = ctx.graph().node(node);
        let mut out = Vec::new();
        for (pos, &c) in n.labels().iter().enumerate() {
            let &ConceptExpr::Min(count, role, range) = ctx.pool().get(c) else {
                continue;
            };
            if count == 0 || ctx.dkey_range_of(range).is_none() {
                continue;
            }
            let ranges = ctx.counted_value_ranges(node, pos, role, range);
            for rule in &ctx.value_role_rules {
                if !ctx.edge_satisfies(role.flip(), rule.role) {
                    continue;
                }
                let within = |r: &&(ConceptId, DepSet)| match rule.guard {
                    None => true,
                    Some(guard) => ctx.told_class_of(r.0, guard),
                };
                if let Some((_, deps)) = ranges.iter().find(within) {
                    out.push((rule.target_label, deps.clone()));
                }
            }
        }
        out
    };
    let mut applied = false;
    for (c, deps) in pending {
        applied |= ctx.add_label_with_deps(node, c, &deps);
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// Residual-GCI family: add every *eager* `⊤ ⊑ φ` body that
/// survived absorption to every node's label set. A data value is no `owl:Thing`, so
/// it gets none of them (#915).
///
/// `Or(_)`-shaped residuals are **deferred** — they live in
/// `tbox.deferred_or_residuals` and are materialised lazily by
/// [`apply_deferred_or_residuals`] at saturate stable-state,
/// only on nodes where no disjunct is already present. This
/// avoids asserting a universal disjunction (and the branching it
/// forces) on every node of the completion graph when the model
/// would satisfy it anyway. See `docs/lazy-unfolding-plan.md`.
///
/// Idempotent: subsequent passes are O(|residuals|) lookups with no
/// graph mutation once each node already carries the residuals.
pub fn apply_residual_gcis(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_residual_gcis);
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.residual_gcis.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Per-node memo: once every residual GCI has been materialized
    // on `node`, subsequent calls are deterministic no-ops. Avoids
    // the ~10 M wasted `add_label` binary-search probes per 15 s
    // that pizza counters showed (see
    // `docs/perf-2026-05-24-new-server.md` Phase A.1). Cleared on
    // any `LabelAdded` rollback for this node — conservative but
    // trivially correct.
    if ctx.graph().residuals_saturated(node) {
        return RuleOutcome::NoChange;
    }
    // Eager residuals only; the deferred `Or(_)` set is materialised
    // by `apply_deferred_or_residuals`. Skip membership is a
    // binary_search against the sorted `deferred_or_residuals`.
    // #915: on a data value only those about data ranges.
    let value = ctx.is_value_node(node);
    let pending: Vec<ConceptId> = tbox
        .residual_gcis
        .iter()
        .copied()
        .filter(|&c| !value || tbox.values.tests_range(c, ctx.pool()))
        .filter(|c| {
            tbox.deferred_or_residuals
                .binary_search_by_key(&c.index(), |d| d.index())
                .is_err()
        })
        .collect();
    let mut applied = false;
    for c in pending {
        if ctx.add_label(node, c) {
            applied = true;
        }
    }
    ctx.mark_residuals_saturated(node);
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// Deferred lazy-unfolding rule for `Or(_)`-shaped residual GCIs.
/// For each `⊤ ⊑ Or(d1, ..., dn)` deferred at absorption time,
/// materialise the `Or` label on `node` **only if no disjunct is
/// already present** — otherwise the disjunction is trivially
/// satisfied and asserting it would just force a redundant
/// branching decision.
///
/// Intended to run at saturate stable-state (after the
/// deterministic rules stop firing), so that any disjunct a
/// successor-propagation or concept-rule would add has already
/// landed. Materialising via [`TableauContext::add_label`] keeps
/// rollback symmetric (the trail un-asserts the Or on backtrack).
///
/// Returns [`RuleOutcome::Applied`] if any Or label was newly
/// materialised — the caller must then continue saturation so the
/// search picks the new open disjunction up for branching.
pub fn apply_deferred_or_residuals(
    ctx: &mut TableauContext<'_, '_, '_>,
    node: NodeId,
) -> RuleOutcome {
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.deferred_or_residuals.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Decide which deferred Ors need materialising. An Or is needed
    // iff none of its disjuncts is already a label of the node.
    let to_add: Vec<ConceptId> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        let labels = n.labels();
        // #915: as in `apply_residual_gcis`.
        let value = ctx.is_value_node(node);
        tbox.deferred_or_residuals
            .iter()
            .copied()
            .filter(|&gci| !value || tbox.values.tests_range(gci, pool))
            .filter(|&gci| {
                if labels.binary_search(&gci).is_ok() {
                    // The Or itself is already a label.
                    return false;
                }
                match pool.get(gci) {
                    ConceptExpr::Or(args) => !args.iter().any(|d| labels.binary_search(d).is_ok()),
                    // Non-Or somehow in the deferred set — be safe and
                    // materialise it (shouldn't happen given the
                    // absorption-time filter).
                    _ => true,
                }
            })
            .collect()
    };
    let mut applied = false;
    for c in to_add {
        if ctx.add_label(node, c) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// Deferred lazy-unfolding rule for concept-rule conclusions of
/// shape `Or(_)`. `apply_concept_rules` skips Or-shaped
/// conclusions during the inner saturation loop; this rule
/// materialises them at saturate stable-state, mirroring
/// [`apply_deferred_or_residuals`] but for per-trigger
/// disjunctions (`A ⊑ Or(d1, ..., dn)` rather than `⊤ ⊑
/// Or(...)`).
///
/// For every `Atomic(trigger)` label on `node`, look up the
/// trigger's Or-shaped concept-rule conclusions and materialise
/// each one — with the triggering atomic label's deps, so
/// dependency-directed back-jumping stays correct — unless the
/// node already carries the Or or one of its disjuncts.
///
/// Returns [`RuleOutcome::Applied`] if any Or was newly
/// materialised.
pub fn apply_deferred_concept_or_rules(
    ctx: &mut TableauContext<'_, '_, '_>,
    node: NodeId,
) -> RuleOutcome {
    let Some(tbox) = ctx.tbox() else {
        return RuleOutcome::NoChange;
    };
    if tbox.concept_rules.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Snapshot triggers (atomic labels + deps) and the current
    // label set, releasing the graph borrow before mutation.
    let pending: Vec<(ConceptId, DepSet)> = {
        let label_sig = ctx.graph().blocking(node).label_sig;
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        let labels = n.labels();
        let triggers: Vec<(owl_dl_core::ClassId, DepSet)> = n
            .labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Atomic(cls) => Some((*cls, n.label_deps[pos].clone())),
                _ => None,
            })
            .collect();
        if triggers.is_empty() {
            return RuleOutcome::NoChange;
        }
        // Phase 3d: gate the legacy linear-scan fallback ONCE on the
        // "TBox not finalized" predicate, instead of per-trigger inside
        // the loop. On finalized TBoxes (the common case), an indexed
        // lookup miss means "no concept_rules for this trigger" — skip
        // with `continue` rather than launching an O(R) scan over the
        // entire concept_rules vector. See `docs/phase3d-fix-target.md`.
        let mut out: Vec<(ConceptId, DepSet)> = Vec::new();
        if tbox.concept_rules_by_trigger.is_empty() {
            // Pre-finalize fallback (hand-built TBox without finalize()):
            // retained for compatibility with unit tests that bypass
            // `owl_dl_core::absorb::absorb`.
            for (trigger, deps) in &triggers {
                for rule in &tbox.concept_rules {
                    if rule.trigger == *trigger {
                        let (needs, bloom_hit) =
                            needs_deferred_or(pool, rule.conclusion, labels, label_sig);
                        if bloom_hit {
                            crate::bump_counter!(ctx, needs_deferred_or_bloom_rejects);
                        }
                        if needs {
                            out.push((rule.conclusion, deps.clone()));
                        }
                    }
                }
            }
        } else {
            for (trigger, deps) in &triggers {
                let Some(conclusions) = tbox.concept_rules_by_trigger.get(trigger) else {
                    crate::bump_counter!(ctx, apply_deferred_concept_or_skip_missing_trigger);
                    continue;
                };
                for &c in conclusions {
                    let (needs, bloom_hit) = needs_deferred_or(pool, c, labels, label_sig);
                    if bloom_hit {
                        crate::bump_counter!(ctx, needs_deferred_or_bloom_rejects);
                    }
                    if needs {
                        out.push((c, deps.clone()));
                    }
                }
            }
        }
        out
    };
    let mut applied = false;
    for (c, deps) in pending {
        if ctx.add_label_with_deps(node, c, &deps) {
            applied = true;
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// True iff `c` is an `Or(_)` that this node should materialise:
/// the Or is not already a label, and none of its disjuncts is.
/// Non-Or concepts return `false` (they were added eagerly by
/// `apply_concept_rules`).
///
/// Returns `(needs, bloom_rejected)`. `bloom_rejected` is `true`
/// when the Phase 3 bloom prefilter short-circuited the call (the
/// `args_mask & label_sig == 0` fast path) — the caller bumps the
/// corresponding counter so counters don't require threading `ctx`
/// through here. See `docs/phase3-fix-target.md`.
fn needs_deferred_or(
    pool: &owl_dl_core::ConceptPool,
    c: ConceptId,
    labels: &[ConceptId],
    label_sig: u64,
) -> (bool, bool) {
    match pool.get(c) {
        ConceptExpr::Or(args) => {
            // Phase 3 bloom prefilter — three passes.
            //
            // Invariant: label ∈ labels ⟹ label_sig_bit(label) & label_sig ≠ 0.
            // Contrapositive: bit clear ⟹ concept definitely absent.
            //
            // Pass 1: c itself.
            // If bit(c) is clear in label_sig, c is provably absent —
            // skip the binary_search(&c). If plausibly present, we
            // still need the binary_search to confirm (bloom has FPs).
            let c_bit = crate::graph::label_sig_bit(c);
            let c_maybe_present = (label_sig & c_bit) != 0;
            if c_maybe_present && labels.binary_search(&c).is_ok() {
                // c IS in labels — no need to materialise the Or.
                return (false, false);
            }
            // At this point we know: either c_maybe_present is false
            // (c is definitely absent, condition 1 satisfied) or c is
            // absent despite the plausible bit (binary_search confirmed).
            // Either way, condition 1 is satisfied. Check condition 2.

            // Pass 2: disjuncts — combined mask fast path.
            // OR the bloom bits of every disjunct. If none are set,
            // no disjunct can be present — return true immediately.
            // This is the "big win" for GALEN (skips all per-disjunct
            // binary_searches).
            let mut args_mask: u64 = 0;
            for &d in args {
                args_mask |= crate::graph::label_sig_bit(d);
            }
            if (label_sig & args_mask) == 0 {
                // Bloom reject: no disjunct can be in labels.
                // needs_deferred_or → true, and we short-circuited.
                return (true, true);
            }

            // Pass 3 (mixed case): at least one disjunct's bit is
            // set; we need binary_search to disambiguate.
            // Skip disjuncts whose bit is provably absent (bloom FP
            // guard: only search where the bit suggests presence).
            let any_disjunct_present = args.iter().any(|d| {
                (label_sig & crate::graph::label_sig_bit(*d)) != 0
                    && labels.binary_search(d).is_ok()
            });
            (!any_disjunct_present, false)
        }
        _ => (false, false),
    }
}

/// `∃`-rule: for every `Some(R, C)` in `L(x)`, ensure x has an
/// R-successor whose label set contains `C`. If no existing R-edge
/// from `x` reaches a node already carrying `C`, allocate a fresh
/// successor via [`TableauContext::new_successor`] and seed it with
/// `C`.
///
/// Skipped entirely when `x` is subset-blocked by an ancestor (see
/// [`TableauContext::is_blocked`]): the ancestor already witnesses
/// every existential `x` would generate.
///
/// Returns [`RuleOutcome::Applied`] if any successor was created or
/// re-used by adding a new label.
pub fn apply_exists(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_exists);
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // Nominals-first (#35 v4): defer generation while the node still carries a
    // pending nominal-covering disjunction (materialized OR TBox concept-rule).
    // The search driver resolves it first (search::first_open_disjunction
    // priority), apply_nominal_assignment merges this node into its canonical
    // nominal, and generation then fires once on the bounded canonical node.
    // Deferral only — the node is re-dirtied on add_label/merge, so generation
    // resumes on the survivor (completeness-preserving).
    if crate::nominal_first_enabled() && ctx.has_pending_nominal_disjunction(node) {
        return RuleOutcome::NoChange;
    }
    // #664 v5: in the blocking regime, wait for open disjunctions here and at the
    // parent (generate last). Registered like a blocked skip.
    if ctx.generation_waits(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #460: a node bound to a nominal merges first; its labels, this `∃` among
    // them, then generate on the nominal's node. Registered like the #362
    // deferral, so incremental saturation revisits the node.
    if ctx.awaits_nominal_merge(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #473: a node whose nominal disjunction is still open waits for the search to
    // pick a disjunct (then merges first, as above, or generates).
    if ctx.awaits_nominal_disjunction(node) {
        crate::bump_counter!(ctx, nominal_disjunction_waits);
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #664: a nominal skips a blocked witness (the safe-neighbour condition,
    // `blocked_witness`).
    let safe_witness = ctx.needs_safe_witness(node);
    // `(role, body, deps_of_the_some_label)` triples.
    let pending: Vec<(Role, ConceptId, DepSet)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        n.labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Some(role, body) => Some((*role, *body, n.label_deps[pos].clone())),
                _ => None,
            })
            .collect()
    };
    if pending.is_empty() {
        return RuleOutcome::NoChange;
    }
    // #362: an existential into a nominal goes first, and its fresh node merges
    // with the nominal's canonical node at once, so a `≤` there that this node
    // makes over-full is visible before the node generates anything else.
    let mut pending = pending;
    if ctx.nominal_block_guard() {
        pending
            .sort_by_key(|&(_, body, _)| !matches!(ctx.pool().get(body), ConceptExpr::Nominal(_)));
    }
    let mut applied = false;
    // Recomputed only after a nominal filler fires, the one step here that can
    // change it.
    let mut defer = None;
    for (role, body, exists_deps) in pending {
        let nominal_filler = matches!(ctx.pool().get(body), ConceptExpr::Nominal(_));
        if !nominal_filler
            && *defer.get_or_insert_with(|| ctx.defer_generation_at_overfull_nominal(node))
        {
            // Revisited once the `≤` resolves (incremental saturation).
            ctx.note_blocked_skip(node);
            continue;
        }
        // Witness check honours the role hierarchy and inverse
        // polarity: any neighbour reachable via a sub-role of `role`
        // (same polarity) that already carries `body` discharges the
        // existential.
        // #382: with `⊤` the filler, any `role`-neighbour is a witness.
        let any = ctx.top_filler_body(body);
        let witness = ctx
            .graph()
            .node(node)
            .neighbours()
            .find(|&(seen, neighbour)| {
                ctx.edge_satisfies(seen, role)
                    && (any || ctx.graph().node(neighbour).has_label(body))
                    && !(safe_witness && ctx.blocked_witness(node, neighbour))
            })
            .map(|(_, neighbour)| neighbour);
        if let Some(w) = witness {
            // #664: a witness that can still become blocked brings the nominal back
            // before a `Sat` leaf.
            if safe_witness && ctx.witness_may_become_blocked(node, w) {
                ctx.note_blocked_skip(node);
            }
            continue;
        }
        // Generation: use the exact role (no sub-role substitution —
        // unsound). Polarity dictates direction: a named role grows
        // a successor; an inverse role grows a predecessor. The new
        // edge inherits the deps of the licensing ∃ label; the seed
        // label on the fresh node inherits the same.
        let fresh = match role {
            Role::Named(r) => ctx.new_successor_with_deps(node, r, &exists_deps),
            Role::Inverse(r) => ctx.new_predecessor_with_deps(node, r, &exists_deps),
        };
        if ctx.add_label_with_deps(fresh, body, &exists_deps) {
            applied = true;
            if nominal_filler && ctx.nominal_block_guard() {
                // `fresh` folds into the nominal's canonical node now, so a `≤`
                // there that `node` makes over-full is visible to the deferral
                // below.
                let _ = apply_nominal_assignment(ctx, fresh);
                defer = None;
            }
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// `≥n R.C` rule: for every `Min(n, R, C)` in `L(node)`, ensure
/// `node` has at least `n` pairwise-distinct R-successors carrying
/// `C`.
///
/// Skipped at blocked nodes (the blocking ancestor already witnesses
/// any cardinality assertion via label inclusion).
///
/// Algorithm:
/// 1. Collect existing R-witnesses (via inverse-aware traversal,
///    sub-role-aware match) that already carry `C`.
/// 2. If `n` of them are already pairwise distinct, nothing to do (#304,
///    `RUSTDL_MIN_FRESH_WITNESSES`; see [`has_distinct_witnesses`]).
/// 3. Otherwise, generate `n` fresh witnesses via the exact role (named
///    polarity → `new_successor`; inverse polarity → `new_predecessor`)
///    and mark only those pairwise distinct. Existing witnesses are never
///    marked: their distinctness is not entailed, and a later `≤m R.C`
///    may need to merge them.
///
/// With the flag off, the rule counts existing witnesses, generates the
/// shortfall and marks up to `n` of all of them pairwise distinct.
pub fn apply_min(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_min);
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #664 v5: in the blocking regime, wait for open disjunctions here and at the
    // parent (generate last). Registered like a blocked skip.
    if ctx.generation_waits(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #460: as in `apply_exists`.
    if ctx.awaits_nominal_merge(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // #473: as in `apply_exists`.
    if ctx.awaits_nominal_disjunction(node) {
        crate::bump_counter!(ctx, nominal_disjunction_waits);
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // Nominals-first (#35 v4): defer generation while the node still carries a
    // pending nominal-covering disjunction (materialized OR TBox concept-rule).
    // The search driver resolves it first (search::first_open_disjunction
    // priority), apply_nominal_assignment merges this node into its canonical
    // nominal, and generation then fires once on the bounded canonical node.
    // Deferral only — the node is re-dirtied on add_label/merge, so generation
    // resumes on the survivor (completeness-preserving).
    if crate::nominal_first_enabled() && ctx.has_pending_nominal_disjunction(node) {
        return RuleOutcome::NoChange;
    }
    #[cfg(feature = "counters")]
    {
        // #490 lever B4 (counted only): this check runs before `apply_min` knows
        // whether the node has an object `≥` to apply.
        crate::bump_counter!(ctx, apply_min_overfull_check);
        let has_min = ctx.graph().node(node).labels().iter().any(|&c| {
            matches!(ctx.pool().get(c), ConceptExpr::Min(_, _, b) if ctx.dkey_range_of(*b).is_none())
        });
        if !has_min {
            crate::bump_counter!(ctx, apply_min_overfull_check_no_min);
        }
    }
    if ctx.defer_generation_at_overfull_nominal(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    let mins: Vec<(u32, Role, ConceptId, DepSet)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        n.labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Min(count, role, body) => {
                    Some((*count, *role, *body, n.label_deps[pos].clone()))
                }
                _ => None,
            })
            .collect()
    };
    // Concrete-domain solver (P3): suppress object-cardinality EXPANSION for
    // `DKey` data fillers — the counting is done by `concrete_domain_clash`
    // (`card_sat`), and materialising a large `≥n` over a tiny integer range
    // here would not terminate. Borrows above are released, so `ctx` is free.
    let mins: Vec<_> = mins
        .into_iter()
        .filter(|(_, _, body, _)| ctx.dkey_range_of(*body).is_none())
        .collect();
    if mins.is_empty() {
        return RuleOutcome::NoChange;
    }
    let mut applied = false;
    // #664: as in `apply_exists`, a nominal skips blocked witnesses and is revisited
    // while one it counts can still become blocked.
    let safe_witness = ctx.needs_safe_witness(node);
    let fresh_only = crate::min_fresh_witnesses_enabled();
    for (n, role, body, min_deps) in mins {
        if n == 0 {
            continue;
        }
        // Existing R-witnesses carrying `body` — OR a told *subclass* of `body`
        // (e.g. `C ⊑ D` ⟹ a `C`-neighbour witnesses `≥n R.D`). Without the
        // told-subclass check, a freshly generated `≥m R.C` successor — whose
        // `D` super-label has not yet propagated — is missed here, a redundant
        // `R.D` successor is created, and a later `≤k R.D` (with `C ⊑ D`) then
        // spuriously clashes on the extra pairwise-distinct witness. That is the
        // inverse-role + qualified-cardinality unsoundness; `node_entails_filler`
        // is sound (an atomic told subsumption holds in every model).
        let mut existing: Vec<NodeId> = Vec::new();
        for (seen, neighbour) in ctx.graph().node(node).neighbours() {
            if ctx.edge_satisfies(seen, role)
                && ctx.node_entails_filler(neighbour, body)
                && !existing.contains(&neighbour)
                && !(safe_witness && ctx.blocked_witness(node, neighbour))
            {
                existing.push(neighbour);
            }
        }
        if safe_witness
            && existing
                .iter()
                .any(|&w| ctx.witness_may_become_blocked(node, w))
        {
            ctx.note_blocked_skip(node);
        }
        // #304: an existing witness counts only together with `n - 1` others
        // it is already distinct from. Marking existing witnesses distinct to
        // meet `≥n` asserts what is not entailed, and a later `≤m` that needed
        // to merge them read a satisfiable class as unsat. So either `n`
        // pairwise-distinct witnesses exist, or `n` fresh ones are made, as in
        // the standard `≥`-rule. Counting witnesses not known distinct would
        // also answer correctly (a later merge re-fires this rule), but lets
        // `≥n` and `≤m` trade the same witnesses back and forth.
        if fresh_only {
            if has_distinct_witnesses(ctx, &existing, n as usize) {
                continue;
            }
            let mut fresh_witnesses = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let fresh = match role {
                    Role::Named(r) => ctx.new_successor_with_deps(node, r, &min_deps),
                    Role::Inverse(r) => ctx.new_predecessor_with_deps(node, r, &min_deps),
                };
                ctx.add_label_with_deps(fresh, body, &min_deps);
                fresh_witnesses.push(fresh);
            }
            // The `≥n` label licenses `n` distinct elements, and the fresh
            // witnesses exist only under it (#370).
            for i in 0..fresh_witnesses.len() {
                for j in (i + 1)..fresh_witnesses.len() {
                    ctx.mark_distinct_with_deps(fresh_witnesses[i], fresh_witnesses[j], &min_deps);
                }
            }
            applied = true;
            continue;
        }
        let need = (n as usize).saturating_sub(existing.len());
        let mut all_witnesses = existing;
        for _ in 0..need {
            // Generated witnesses inherit the deps of the `Min` label
            // that triggered their creation, both on the generative
            // edge and on the seed body label.
            let fresh = match role {
                Role::Named(r) => ctx.new_successor_with_deps(node, r, &min_deps),
                Role::Inverse(r) => ctx.new_predecessor_with_deps(node, r, &min_deps),
            };
            ctx.add_label_with_deps(fresh, body, &min_deps);
            all_witnesses.push(fresh);
            applied = true;
        }
        // Pairwise-mark *up to* n witnesses distinct — only the n
        // we commit to as the Min(n) constraint's satisfying set,
        // not every R-witness with body that happens to be at the
        // node. Over-asserting distinctness when existing R-witnesses
        // already exceed n (e.g. a concept-rule chain like
        // `:X508 ⊑ :X532` added :X532 to a node that's now showing
        // up as an extra :X532-witness for `Min(2, :r, :X532)`)
        // poisons downstream `Max(k, :r, :X532)` merges by marking
        // pairs distinct that the search needs to be free to merge.
        // SIO_000450 et al. tripped exactly this. See
        // `docs/perf-2026-05-24-new-server.md` §5.
        let commit_count = (n as usize).min(all_witnesses.len());
        // #370: these marks make EXISTING witnesses distinct, which is not
        // entailed (#304), so no dep set justifies them. Every active decision
        // keeps this path as conservative as without exact deps.
        let mark_deps: DepSet = if ctx.merge_exact_deps() {
            DepSet::from_slice(ctx.active_branches())
        } else {
            DepSet::new()
        };
        for i in 0..commit_count {
            for j in (i + 1)..commit_count {
                if !ctx.are_distinct(all_witnesses[i], all_witnesses[j]) {
                    ctx.mark_distinct_with_deps(all_witnesses[i], all_witnesses[j], &mark_deps);
                    applied = true;
                }
            }
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// Whether `n` of `witnesses` are pairwise distinct (#304). An exact search,
/// newest witnesses first, so the last fresh set is found without first trying
/// older ones.
///
/// Past `MAX_CLIQUE_SEARCH` candidates it only counts them. Answering `false`
/// there would make `apply_min` generate `n` more witnesses on every pass, each
/// pass adding candidates, until the node cap (#306 review: `≥33 r.C` alone
/// never finished). Counting is still sound and complete: every node left
/// unmerged is its own element, and a merge that brings the count under `n`
/// re-fires the rule.
fn has_distinct_witnesses(
    ctx: &TableauContext<'_, '_, '_>,
    witnesses: &[NodeId],
    n: usize,
) -> bool {
    const MAX_CLIQUE_SEARCH: usize = 32;
    fn extend(
        ctx: &TableauContext<'_, '_, '_>,
        witnesses: &[NodeId],
        chosen: &mut Vec<NodeId>,
        from: usize,
        n: usize,
    ) -> bool {
        if chosen.len() == n {
            return true;
        }
        for i in from..witnesses.len() {
            if witnesses.len() - i < n - chosen.len() {
                return false;
            }
            let w = witnesses[i];
            if chosen.iter().all(|&c| ctx.are_distinct(c, w)) {
                chosen.push(w);
                if extend(ctx, witnesses, chosen, i + 1, n) {
                    return true;
                }
                chosen.pop();
            }
        }
        false
    }
    if n <= 1 {
        return witnesses.len() >= n;
    }
    if witnesses.len() < n {
        return false;
    }
    if witnesses.len() > MAX_CLIQUE_SEARCH {
        return true;
    }
    let newest_first: Vec<NodeId> = witnesses.iter().rev().copied().collect();
    extend(ctx, &newest_first, &mut Vec::with_capacity(n), 0, n)
}

/// `≤n R.C` rule: for every `Max(n, R, C)` in `L(node)`, ensure at
/// most `n` distinct R-neighbours of `node` carry `C`.
///
/// Algorithm:
/// 1. Skip blocked nodes.
/// 2. Collect distinct R-neighbours where `C ∈ L(neighbour)`.
/// 3. If `count <= n`, no action.
/// 4. Otherwise find a pair `(a, b)` not yet known distinct and
///    merge `b` into `a` via [`TableauContext::merge_into`].
/// 5. If every pair in the over-count set is pairwise distinct,
///    the constraint cannot be satisfied — flag the node with `Bot`
///    so clash detection fires.
///
/// The choose rule is in [`crate::search`]: this rule assumes the
/// neighbours' `C`/`¬C` labelling is already decided. For `n = 0`, when
/// [`crate::max_zero_forall_enabled`] is on, `C` is not a data range and `¬C` is a
/// registered complement, [`apply_forall`] already puts `¬C` on every neighbour
/// (#485), so the choose rule has nothing left there.
pub fn apply_max(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_max);
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    let maxes: Vec<(u32, Role, ConceptId, DepSet)> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        n.labels()
            .iter()
            .enumerate()
            .filter_map(|(pos, &c)| match pool.get(c) {
                ConceptExpr::Max(count, role, body) => {
                    Some((*count, *role, *body, n.label_deps[pos].clone()))
                }
                _ => None,
            })
            .collect()
    };
    // Concrete-domain solver (P3): suppress object-cardinality reasoning for
    // `DKey` data fillers — `≤n` over a data range is enforced by
    // `concrete_domain_clash` (`card_sat`), not by merging abstract DKey
    // successors. (Symmetric to the `apply_min` suppression.)
    let maxes: Vec<_> = maxes
        .into_iter()
        .filter(|(_, _, body, _)| ctx.dkey_range_of(*body).is_none())
        .collect();
    if maxes.is_empty() {
        return RuleOutcome::NoChange;
    }
    let mut applied = false;
    for (n, role, body, max_deps) in maxes {
        // #486: a merge for an earlier `≤` can take `node` itself away: merged
        // (it was its own witness through a self-loop) or pruned (it sat in the
        // merge source's subtree). Merged, its labels live on at the
        // representative; pruned, its facts are gone. Either way the dead node
        // has nothing left to count.
        if ctx.graph().node(node).is_redirected() {
            break;
        }
        // Distinct R-neighbours carrying body (deduped: edges to
        // the same NodeId count once).
        let c_neighbours = max_witnesses(ctx, node, role, body);
        if c_neighbours.len() <= n as usize {
            continue;
        }
        // #293: with two or more pairs that may merge, which one to merge is a
        // real choice. Leave it to the search, which branches over the pairs
        // and backtracks (`search::first_open_max`); one pair, or none, is
        // forced and stays here.
        if crate::max_choice_point_enabled() && mergeable_pairs(ctx, &c_neighbours).len() >= 2 {
            continue;
        }
        // Find a mergeable pair (not already known distinct).
        // The merge is conditional on: (a) the `≤n R.C` label being
        // on this node (max_deps) and (b) both neighbours existing as
        // R-witnesses carrying C (their edge deps + body-label deps).
        // Pass that union as merge_deps so moved labels carry it.
        let mut merged = false;
        // Issue #76 — SOUNDNESS. The `≤`-rule is don't-know NONDETERMINISTIC
        // over WHICH pair to merge; this loop is inside the deterministic
        // saturation pass and used to commit to the first pair not marked
        // distinct. When that pair was the one inconsistent combination, its
        // clash propagated as `Unsat` and the consistent merges were never
        // tried — a FALSE POSITIVE subsumption.
        //
        // Five-axiom witness (`r10b`): `A ⊑ ∃r.M, ∃r.T, ∃r.PT`,
        // `Disjoint(M, PT)`, `I ≡ ≥3 r`. `A ⊑ I` does NOT hold (T may merge
        // with either), but merging M's witness with PT's clashes at once and
        // rustdl answered `yes`. It was live on `pizza`
        // (`Margherita ⊑ InterestingPizza`, FP vs both Konclude and HermiT).
        // The tell that it was order-dependence rather than semantics: with
        // `Disjoint(M, T)` instead, the first-enumerated pair happens to be
        // compatible and the answer was correct by luck.
        //
        // TRIAL MERGE: take a checkpoint, merge, and keep the pair only if the
        // survivor is clash-free; otherwise roll back and try the next. If NO
        // pair survives, fall through to the `Bot` arm exactly as before —
        // which is sound, because a merge is required to satisfy `≤n` and every
        // candidate is immediately contradictory.
        //
        // PARTIAL, and deliberately so: this removes the FP whenever some pair
        // is immediately consistent, but a pair that clashes only DEEPER is
        // still committed to without a choice point, so a spurious `Unsat`
        // remains constructible. The complete fix is a backtrackable choice
        // point in `search.rs` over merge pairs (the search driver branches
        // over CONCEPTS today, so that needs a new branching primitive).
        // `RUSTDL_MAX_TRIAL_MERGE=0` reverts to the first-pair behaviour.
        let trial = crate::max_trial_merge_enabled();
        // What every merge here rests on besides its own pair: the other
        // witnesses, whose existence pushes the count over `n`, and anything
        // excluding the other pairs. A later clash must carry these, or it
        // back-jumps past the decision that created a witness and reads a
        // satisfiable class as unsat (#299 review). Witness edges and qualifier
        // labels carry precise deps. With exact deps off, distinctness does
        // not (`mark_distinct` records none), yet `apply_min` and
        // `Frame::merge`'s distinct option both mark pairs distinct on a
        // branch decision; so when any witness pair is distinct this falls back
        // to every active decision, as the `⊥` arm below does. With exact deps
        // (#370, the default since #490) the marks' own deps are used (P7).
        // With the choice point on (the default) this merge is forced only
        // when one pair is mergeable: for two witnesses that pair is
        // all of them, and for more the other pairs are distinct and the
        // fallback applies. Taking every active decision unconditionally cost
        // PMD core its back-jumping on ordinary functional merges (#288).
        let mut witness_deps: DepSet = max_deps.clone();
        for &w in &c_neighbours {
            witness_deps = union(
                &witness_deps,
                &compute_max_merge_deps(ctx, node, role, body, w, w, &max_deps),
            );
        }
        let any_distinct = c_neighbours.iter().enumerate().any(|(i, &a)| {
            c_neighbours[i + 1..]
                .iter()
                .any(|&b| ctx.are_distinct(a, b))
        });
        if any_distinct {
            // #370: with the choice point on, the merge is forced by the
            // marks that exclude the other pairs, so their deps are exact.
            let fallback = if ctx.merge_exact_deps() && crate::max_choice_point_enabled() {
                let marks = distinct_marks_deps(ctx, &c_neighbours, c_neighbours.len());
                crate::bump_counter!(ctx, merge_exact_p7);
                #[cfg(feature = "counters")]
                if ctx.active_branches().iter().any(|b| {
                    marks.binary_search(b).is_err() && witness_deps.binary_search(b).is_err()
                }) {
                    crate::bump_counter!(ctx, merge_exact_p7_narrower);
                }
                marks
            } else {
                DepSet::from_slice(ctx.active_branches())
            };
            witness_deps = union(&witness_deps, &fallback);
        }
        let keep_older = crate::max_merge_keep_older_enabled();
        // What each rejected trial merge clashed on, for a precise `⊥` below.
        let mut rejected_deps = DepSet::new();
        'pairs: for i in 0..c_neighbours.len() {
            for j in (i + 1)..c_neighbours.len() {
                let a = c_neighbours[i];
                let b = c_neighbours[j];
                if !ctx.are_distinct(a, b) {
                    // The pair's own deps plus `witness_deps` (above).
                    let merge_deps: DepSet = union(
                        &compute_max_merge_deps(ctx, node, role, body, a, b, &max_deps),
                        &witness_deps,
                    );
                    // #288: keep the older node and merge the newer into it.
                    // Neighbour order lists successors before predecessors,
                    // so `a` is often a fresh successor and `b` the node's
                    // own predecessor; merging `b` into `a` folded an ancestor
                    // into its descendant, re-parenting the ancestor's
                    // children, and a child whose re-parenting would close a
                    // cycle becomes a root, which is never blocked. On PMD
                    // core that chain regenerated without end.
                    let (source, survivor) = if keep_older && b.index() < a.index() {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    // Distinct pairs were skipped above, so the merge cannot be
                    // refused. If it were, this pair would add nothing to
                    // `rejected_deps` and the `⊥` below would be under-dependent.
                    debug_assert!(!ctx.are_distinct(source, survivor));
                    let cp = trial.then(|| ctx.checkpoint());
                    // #362: prune `source`'s blockable subtree first (see
                    // `prune_subtree`). Only with the choice point on: then this
                    // pair is the only mergeable one and the merge is forced.
                    // With it off the trial picks among pairs, and pruning would
                    // hide the clashes that reject a pair (#76).
                    if crate::max_choice_point_enabled() {
                        let _ = ctx.prune_subtree(source, survivor);
                    }
                    if ctx.merge_into_with_deps(source, survivor, merge_deps.as_slice()) {
                        // `source` merged INTO `survivor`. A merge can also
                        // violate a role axiom (asymmetry, disjoint roles)
                        // through the edges it fuses, and that clash lands on
                        // `node` or `survivor`, not only in its labels — so
                        // check them inside the trial too (#200 review). The
                        // `⊥` it may add is on the trail, so `rollback_to`
                        // undoes it.
                        if trial {
                            // #373: a merge can also make a self-loop an
                            // irreflexive (`¬∃r.Self`) role forbids, either
                            // fused from an edge or added here from a merged
                            // `∃q.Self`. The second pass sees the edge the first
                            // added. Same order as the sweep: self-restriction,
                            // then the role axioms, so they see that edge too.
                            for at in [node, survivor] {
                                apply_self_restriction(ctx, at);
                                apply_self_restriction(ctx, at);
                            }
                            apply_role_axioms(ctx, node);
                            apply_role_axioms(ctx, survivor);
                        }
                        if !trial || !(ctx.clash_in(survivor) || ctx.clash_in(node)) {
                            applied = true;
                            merged = true;
                            // #362: a neighbour whose generation waited on this
                            // over-full `≤` is due again, in this pass too. The
                            // wait counts every neighbour without `¬C`, not only
                            // the `C`-witnesses, so dirty them all.
                            let nbrs: Vec<NodeId> = ctx
                                .graph()
                                .node(node)
                                .neighbours()
                                .map(|(_, w)| w)
                                .collect();
                            for &w in &nbrs {
                                ctx.graph_mut().set_dirty(w, true);
                            }
                            ctx.touch(&nbrs);
                            break 'pairs;
                        }
                        crate::bump_counter!(ctx, max_trial_merge_rejects);
                        for at in [survivor, node] {
                            if let Some(d) = ctx.clash_deps_at(at) {
                                rejected_deps = union(&rejected_deps, &d);
                            }
                        }
                    }
                    if let Some(cp) = cp {
                        ctx.rollback_to(cp);
                    }
                }
            }
        }
        if !merged && let Some(bot) = ctx.pool().bot_id() {
            // #288: every candidate merge was rejected or is excluded. The
            // clash rests on the `≤n` label, the witnesses (`witness_deps`:
            // their edges and qualifier labels, plus the marks' deps when a
            // pair is distinct, or every active decision with exact deps off),
            // and what each rejected trial merge clashed on. Taking
            // every active decision instead stopped back-jumping here, and on
            // PMD core the search retried every earlier decision in turn.
            // `RUSTDL_MAX_PRECISE_BOT=0` keeps the old conservative set.
            let deps = if crate::max_precise_bot_enabled() && trial {
                union(&union(&max_deps, &witness_deps), &rejected_deps)
            } else {
                let mut deps = max_deps.clone();
                for &b in ctx.active_branches() {
                    if let Err(pos) = deps.binary_search(&b) {
                        deps.insert(pos, b);
                    }
                }
                deps
            };
            if ctx.add_label_with_deps(node, bot, &deps) {
                applied = true;
            }
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// The distinct `role`-neighbours of `node` that carry `body`: the witnesses a
/// `≤n role.body` label at `node` counts.
pub(crate) fn max_witnesses(
    ctx: &TableauContext<'_, '_, '_>,
    node: NodeId,
    role: Role,
    body: ConceptId,
) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = Vec::new();
    // #382: with `⊤` the filler, every `role`-neighbour counts.
    let any = ctx.top_filler_body(body);
    for (seen, w) in ctx.graph().node(node).neighbours() {
        // The role first: it reads only `seen`, so an entry over another role
        // costs no node load (as before #486).
        if !ctx.edge_satisfies(seen, role) {
            continue;
        }
        // #486: a stale entry to a merged node counts its representative, once;
        // one to a pruned node counts nothing (see `live_neighbour`).
        let Some(w) = ctx.live_neighbour(w) else {
            continue;
        };
        if (any || ctx.graph().node(w).has_label(body)) && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The union of the deps of every distinctness mark among `witnesses[..upto]`
/// (#370). Empty unless `RUSTDL_MERGE_EXACT_DEPS` is on.
pub(crate) fn distinct_marks_deps(
    ctx: &TableauContext<'_, '_, '_>,
    witnesses: &[NodeId],
    upto: usize,
) -> DepSet {
    let mut out = DepSet::new();
    let ws = &witnesses[..upto.min(witnesses.len())];
    for (i, &a) in ws.iter().enumerate() {
        for &b in &ws[i + 1..] {
            if ctx.are_distinct(a, b) {
                out = union(&out, &ctx.distinct_deps(a, b));
            }
        }
    }
    out
}

/// The witness pairs `(a, b)`, in enumeration order, not known to be distinct.
pub(crate) fn mergeable_pairs(
    ctx: &TableauContext<'_, '_, '_>,
    witnesses: &[NodeId],
) -> Vec<(NodeId, NodeId)> {
    let mut out = Vec::new();
    for i in 0..witnesses.len() {
        for j in (i + 1)..witnesses.len() {
            if !ctx.are_distinct(witnesses[i], witnesses[j]) {
                out.push((witnesses[i], witnesses[j]));
            }
        }
    }
    out
}

/// Compute the precise [`DepSet`] of branch decisions that licensed
/// merging neighbours `a` and `b` of `node` under a `≤n R.C`
/// constraint. The merge depends on: the cardinality label
/// (`max_deps`), the two R-edges that put `a`/`b` in the witness set,
/// and the body labels on each side. Each of those was added with a
/// `DepSet`; the union is the precise reason the search now needs to
/// collapse the two witnesses, and it must flow into every label /
/// edge moved by [`TableauContext::merge_into_with_deps`] so a
/// post-merge clash carries the branch ids back to back-jumping.
pub(crate) fn compute_max_merge_deps(
    ctx: &TableauContext<'_, '_, '_>,
    node: NodeId,
    role: Role,
    body: ConceptId,
    a: NodeId,
    b: NodeId,
    max_deps: &DepSet,
) -> DepSet {
    let mut deps = max_deps.clone();
    // Edge deps for both witnesses + body-label deps on both sides.
    let n = ctx.graph().node(node);
    let pool_role = role;
    for w in [a, b] {
        // First matching edge in either direction satisfying `role`.
        let mut edge_found = false;
        for (pos, &(er, t)) in n.edges.iter().enumerate() {
            if t == w && ctx.edge_satisfies(Role::Named(er), pool_role) {
                deps = union(&deps, &n.edge_deps[pos]);
                edge_found = true;
                break;
            }
        }
        for (pos, &(er, src)) in n.in_edges.iter().enumerate() {
            if src == w && ctx.edge_satisfies(Role::Inverse(er), pool_role) {
                deps = union(&deps, &n.in_edge_deps[pos]);
                edge_found = true;
                break;
            }
        }
        // #486: a witness reached only through a stale entry (`max_witnesses`
        // resolved it) has no live edge here. Its edge's deps, and those of the
        // merge that redirected it, are not recorded anywhere this can read, so
        // the merge or `⊥` rests on every active decision (as #498's
        // `nominal_label_deps` does). Too few deps would let a clash back-jump
        // past a decision it needs: a false `unsat`.
        if !edge_found {
            deps = union(&deps, &DepSet::from_slice(ctx.active_branches()));
        }
        // Body label deps on the witness.
        let wn = ctx.graph().node(w);
        if let Ok(p) = wn.labels.binary_search(&body) {
            deps = union(&deps, &wn.label_deps[p]);
        }
    }
    deps
}

/// Nominal-assignment rule: when `node` is labelled `Nominal(a)`,
/// either claim `node` as the canonical witness of individual `a`
/// (if no prior claim exists) or merge `node` with the existing
/// canonical node.
///
/// OWL 2 has no Unique Name Assumption: two `Nominal({a})` and
/// `Nominal({b})` labels on the same node don't clash on their
/// own; they jointly force `SameIndividual(a, b)` to hold in the
/// model. The merge semantics drop out naturally — both
/// individuals end up pointing at the same canonical node.
///
/// Distinctness comes from `DifferentIndividuals` axioms (and from branch
/// decisions), which `mark_distinct` the corresponding nodes; a forced
/// merge between distinct nodes then returns `false`, and the clash is
/// recorded as `⊥`.
///
/// #498: the merge-condition deps are those of the two `Nominal(i)` labels
/// **where they are when the merge happens**. An accepted merge earlier in
/// the loop moves this node's remaining labels and adds its own deps to
/// them, so a snapshot taken before the loop understates the next merge's
/// deps. And a refused merge leaves the node where it is: moving the loop to
/// the other individual's node made the next nominal merge that node, under
/// deps that lacked the decision putting the first nominal here. Either way a
/// clash could back-jump past a decision whose other option has a model (a
/// false `unsat` / subsumption on the per-query path; with #362's guard on,
/// since #378).
pub fn apply_nominal_assignment(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_nominal_assignment);
    // The saturation loops skip merged-away nodes, but a rule earlier in the
    // same visit (`apply_max` merging witnesses) can merge this one: read the
    // live representative's labels.
    let node = ctx.resolve(node);
    // The individuals named on this node. Their labels' deps are read inside
    // the loop, at merge time (#498).
    let individuals: Vec<owl_dl_core::IndividualId> = {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        n.labels()
            .iter()
            .filter_map(|&c| match pool.get(c) {
                ConceptExpr::Nominal(i) => Some(*i),
                _ => None,
            })
            .collect()
    };
    if individuals.is_empty() {
        return RuleOutcome::NoChange;
    }
    let mut applied = false;
    let mut resolved_node = node;
    for ind in individuals {
        match ctx.graph().nominal_node(ind) {
            None => {
                ctx.assign_nominal(ind, resolved_node);
                applied = true;
            }
            Some(other) => {
                let other_res = ctx.resolve(other);
                if other_res != resolved_node {
                    // The merge-condition deps: both `Nominal(ind)` labels'
                    // deps, read where the labels are now (#498). A label that
                    // is not there leaves the merge's cause unknown, so it
                    // takes every active decision.
                    let here_nom_deps = nominal_label_deps(ctx, resolved_node, ind);
                    let other_nom_deps = nominal_label_deps(ctx, other_res, ind);
                    let merge_deps: DepSet = union(&here_nom_deps, &other_nom_deps);
                    // Merge the two, threading the merge-condition deps so
                    // moved labels/edges carry them. #362: with the nominal
                    // guard on, the node that just gained the nominal folds INTO
                    // the existing canonical node, so an individual's node keeps
                    // its identity rather than hopping to each fresh `{a}` node.
                    let (source, keep) = if ctx.nominal_block_guard() {
                        (resolved_node, other_res)
                    } else {
                        (other_res, resolved_node)
                    };
                    // #474: prune `source`'s blockable subtree first (the SHOIQ
                    // o-rule's prune), so successors it built before the nominal
                    // reached it are not moved onto the nominal, where each would
                    // build the next. Never for a distinct pair: that merge is
                    // refused below, and the branch closes on `⊥`.
                    if ctx.nominal_merge_prune()
                        && !ctx.are_distinct(source, keep)
                        && ctx.prune_subtree(source, keep)
                    {
                        crate::bump_counter!(ctx, nominal_merge_prunes);
                    }
                    let merged = ctx.merge_into_with_deps(source, keep, merge_deps.as_slice());
                    if merged {
                        crate::bump_counter!(ctx, nominal_merges);
                    }
                    // A refused merge (the pair is marked distinct) is a clash,
                    // recorded as `⊥`. Without `⊥` in the pool it would be lost.
                    debug_assert!(
                        merged || ctx.pool().bot_id().is_some(),
                        "refused nominal merge with no ⊥ interned: the clash is lost"
                    );
                    if !merged && let Some(bot) = ctx.pool().bot_id() {
                        // The refused merge is the clash "this node is `ind`, the
                        // other node is `ind`, and the two are distinct". With
                        // exact deps (#370) it rests on exactly those three: both
                        // `Nominal(ind)` labels (`merge_deps`, read where they
                        // are now, every active decision if one is missing;
                        // #498) and the distinctness mark, whose deps a merge
                        // carries along. Every active decision instead made each
                        // such clash depend on the whole stack, so the search
                        // could not back-jump (wine's per-query hang, #490).
                        // Without exact deps the marks carry none, so that
                        // conservative set stays.
                        let deps: DepSet = if ctx.merge_exact_deps() {
                            union(&merge_deps, &ctx.distinct_deps(source, keep))
                        } else {
                            DepSet::from_slice(ctx.active_branches())
                        };
                        ctx.add_label_with_deps(keep, bot, &deps);
                    }
                    // After a merge, follow it and update the nominal map so
                    // later lookups skip the resolve chain. After a refused
                    // merge, nothing moved: the node stays where it is, and
                    // `ind` keeps its own node (#498).
                    if merged {
                        resolved_node = ctx.resolve(keep);
                        ctx.assign_nominal(ind, resolved_node);
                    }
                    applied = true;
                }
            }
        }
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// The deps of the `Nominal(ind)` label on `node`, or every active decision
/// when `node` does not carry it (#498): a merge whose cause is not on the
/// graph must not read as unconditional.
fn nominal_label_deps(
    ctx: &TableauContext<'_, '_, '_>,
    node: NodeId,
    ind: owl_dl_core::IndividualId,
) -> DepSet {
    let n = ctx.graph().node(node);
    let pool = ctx.pool();
    n.labels()
        .iter()
        .enumerate()
        .find_map(|(p, &c)| match pool.get(c) {
            ConceptExpr::Nominal(i) if *i == ind => Some(n.label_deps[p].clone()),
            _ => None,
        })
        .unwrap_or_else(|| DepSet::from_slice(ctx.active_branches()))
}

/// Length-2 role-chain rule with per-position polarity.
///
/// For every registered chain axiom `r₁ ∘ r₂ ⊑ sup` (each role may
/// be named or inverse), walk the polarity-correct edge at each
/// position. With `r` ranging over named edges:
/// - `Named(r)` reads an outgoing edge `x —r→ y` and contributes
///   the source `x` / target `y` as the chain's left / right
///   endpoint.
/// - `Inverse(r)` reads an incoming edge `y —r→ x` and contributes
///   the target `y` / source `x` as the chain's left / right
///   endpoint.
///
/// The combined effect is: a length-2 walk `node → mid → tail`
/// (where the arrows respect each position's polarity) implies an
/// edge of `sup`'s polarity between `node` and `tail`.
///
/// Each position ALSO accepts the opposite-direction edge of a role
/// declared its inverse (issue #128): `InverseObjectProperties(r, s)`
/// makes `r` and `s⁻` one relation, so an `s`-labelled edge pointing
/// the other way satisfies a `Named(r)` position. That is the only
/// way a chain leg can traverse a SYMMETRIC role, since
/// `SymmetricObjectProperty(r)` is lowered to
/// `InverseObjectProperties(r, r)`. See [`chain_leg_targets`].
///
/// Skipped at blocked nodes — the blocking ancestor already
/// witnesses any chain-derived edge by label inclusion.
#[allow(clippy::too_many_lines)]
pub fn apply_role_chains(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_role_chains);
    if ctx.check_deadline() {
        return RuleOutcome::NoChange;
    }
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    if ctx.chains().is_empty() {
        return RuleOutcome::NoChange;
    }
    let chains: Vec<(Role, Role, Role)> = ctx.chains().to_vec();
    // Pending chain-derived edges (originally keyed by `(sup, tail_res)`). The
    // earlier Vec + linear `iter_mut().find()` was O(P) per tail and
    // the outer (mid, tail) iteration is O(K²), making the
    // structure O(K² · P) per call. HashMap brings the find to O(1)
    // and the call to O(K² + P). Showed up at ~17 % of CPU on the
    // pizza `:NamedPizza` flamegraph (post-reorder).
    // Keyed by `(head, sup, tail)`: the middle pass below derives edges whose
    // head is a predecessor of `node`, not `node` itself.
    let mut pending: std::collections::HashMap<(NodeId, Role, NodeId), DepSet> =
        std::collections::HashMap::new();
    let middle = ctx.chain_middle_enabled();
    for (r1, r2, sup) in chains {
        // #213 MIDDLE pass: `node` as the chain's middle, pairing each
        // `r1`-predecessor with each `r2`-successor. Without it the rule only
        // looked forward from a chain's HEAD, and an edge that completes a
        // chain further down (`h —r1→ node` already present, then
        // `node —r2→ t` added) dirties only `node` and `t`, never `h`. So
        // `h —sup→ t` was never derived: `Transitive(r)` with
        // `∃r.∃r.¬D ⊓ ∀r.D` came back satisfiable. Every derived edge is
        // licensed by the chain axiom exactly as in the head pass.
        if middle {
            let heads = chain_leg_targets(ctx, node, r1.flip());
            if !heads.is_empty() {
                let tails = chain_leg_targets(ctx, node, r2);
                for (head, head_deps) in &heads {
                    let head_res = ctx.resolve(*head);
                    for (tail, tail_deps) in &tails {
                        if ctx.check_deadline() {
                            return RuleOutcome::NoChange;
                        }
                        let tail_res = ctx.resolve(*tail);
                        if chain_edge_already_present(ctx, head_res, sup, tail_res) {
                            continue;
                        }
                        let combined = union(head_deps, tail_deps);
                        pending
                            .entry((head_res, sup, tail_res))
                            .and_modify(|d| *d = union(d, &combined))
                            .or_insert(combined);
                    }
                }
            }
        }
        // Step 1: find every `mid` reachable from `node` via the
        // first chain position, together with the edge deps.
        let mids = chain_leg_targets(ctx, node, r1);
        for (mid, head_deps) in mids {
            if ctx.check_deadline() {
                return RuleOutcome::NoChange;
            }
            let mid_res = ctx.resolve(mid);
            // Step 2: tail walk through `mid_res` carrying that edge's
            // deps too.
            let tails = chain_leg_targets(ctx, mid_res, r2);
            for (tail, tail_deps) in tails {
                crate::bump_counter!(ctx, apply_role_chains_body_iters);
                if ctx.check_deadline() {
                    return RuleOutcome::NoChange;
                }
                let tail_res = ctx.resolve(tail);
                if chain_edge_already_present(ctx, node, sup, tail_res) {
                    continue;
                }
                let combined = union(&head_deps, &tail_deps);
                pending
                    .entry((node, sup, tail_res))
                    .and_modify(|d| *d = union(d, &combined))
                    .or_insert(combined);
            }
        }
    }
    // #671 PR 4: with the encoding no `∀` reads a chain edge, so one is materialised only
    // between two nominal nodes (`a —r→ y —r→ b` still gives `t(a, b)`); a tree edge would
    // carry a requirement past a blocked node's parent. The nominal edge is a convenience,
    // not complete: `a —t→ y1 —t→ y2 —t→ b` never yields `t(a, b)`, since both intermediate
    // edges have a tree end. Nothing sound may depend on it; the state runs carry the
    // requirement (Fable's review of #684, F7).
    if ctx.chains_endpoints_only() {
        pending.retain(|&(head, _, tail), _| {
            let keep = ctx.node_is_nominal(head) && ctx.node_is_nominal(tail);
            if !keep {
                crate::bump_counter!(ctx, chain_edges_suppressed_in_tree);
            }
            keep
        });
    }
    if pending.is_empty() {
        return RuleOutcome::NoChange;
    }
    for ((head, sup, tail), deps) in pending {
        // Polarity of `sup` chooses which direction we materialise:
        // Named(r)  ⇒ outgoing r-edge from head to tail.
        // Inverse(r) ⇒ outgoing r-edge from tail to head (which
        //               looks like an incoming r-edge at head).
        match sup {
            Role::Named(r) => ctx.add_edge_with_deps(head, r, tail, &deps),
            Role::Inverse(r) => ctx.add_edge_with_deps(tail, r, head, &deps),
        }
    }
    RuleOutcome::Applied
}

/// Every node one chain-position hop from `at`, with the deps of the edge
/// that got us there.
///
/// The polarity-correct read is the primary one: a `Named(r)` position walks
/// `r`-labelled OUT-edges, a `Inverse(r)` position walks `r`-labelled
/// IN-edges. On top of that, an edge in the OPPOSITE direction counts when its
/// role is a declared inverse of the wanted one — `InverseObjectProperties(r, s)`
/// asserts `r ≡ s⁻`, so `s(mid, at)` *is* `r(at, mid)` and refusing it drops
/// entailments rather than avoiding them.
///
/// Issue #128 is the `s == r` case: `SymmetricObjectProperty(r)` is lowered to
/// `InverseObjectProperties(r, r)`, so a symmetric role's edge is walkable both
/// ways and a chain leg has to be able to take it backwards.
///
/// A third read (#216, under `RUSTDL_TABLEAU_SIGNED_ROLES`): any edge whose
/// signed reading from `at` (out-edge `role`, in-edge `role⁻`) is a signed
/// sub-role of `position`. It covers the compositions the two reads above
/// cannot, such as `q ⊑ ri` with `ri ≡ r⁻` read backwards.
///
/// Both reads compose with the role hierarchy, because **nothing materialises
/// super-role edges**. `apply_role_rules` adds concept *labels* to neighbours and
/// [`TableauContext::add_edge`] records only the exact role, so the graph holds
/// `q`-edges and never the `s`-edges implied by `q ⊑ s`; the rest of the tableau
/// consults the hierarchy lazily through `edge_satisfies` instead. A chain leg
/// that tested raw role ids would therefore miss:
///
/// - forward, `q ⊑ wanted`: `q(at, t)` entails `wanted(at, t)`;
/// - reverse, `q ⊑ s` with `s ≡ wanted⁻`: `q(t, at)` entails `s(t, at)`, which
///   *is* `wanted(at, t)`.
///
/// The reverse composition is load-bearing rather than theoretical: with
/// `q ⊑ co`, `Symmetric(co)` and `co ∘ p ⊑ p`, the entailment
/// `∃q.Y ⊓ ∃p.Pn ⊑ ∃q.(Y ⊓ ∃p.Pn)` needs `q(x,y) ⇒ co(x,y) ⇒ co(y,x)` before the
/// chain can fire at `y`, and no EL closure can rescue it because symmetry is
/// out of fragment. Pinned by `a_subrole_of_a_symmetric_role_fires_the_chain`.
///
/// Every accepted edge is licensed by a `⊑` or a `≡`, so this only ever adds
/// entailed edges. Both predicates short-circuit when the ontology declares no
/// hierarchy / no inverse pairs, so such an ontology pays nothing.
fn chain_leg_targets(
    ctx: &TableauContext<'_, '_, '_>,
    at: NodeId,
    position: Role,
) -> Vec<(NodeId, DepSet)> {
    let n = ctx.graph().node(at);
    let wanted = position.role_id();
    let hier = ctx.hierarchy();
    // Forward: same polarity, so plain sub-role subsumption carries the edge up.
    let forward_ok = |role: RoleId| match hier {
        Some(h) => h.is_sub_role(role, wanted),
        None => role == wanted,
    };
    // Reverse: `role` must reach SOME super-role that is a declared inverse of
    // `wanted`. `are_declared_inverses` is symmetric and false-fast on an empty
    // pair set, so the `super_roles` walk is skipped entirely in that case.
    let reverse_ok = |role: RoleId| {
        if !ctx.has_inverse_pairs() {
            return false;
        }
        match hier {
            Some(h) => h
                .super_roles(role)
                .iter()
                .any(|&s| ctx.are_declared_inverses(wanted, s)),
            None => ctx.are_declared_inverses(wanted, role),
        }
    };
    // `fwd` is the polarity-correct side, `rev` the side an inverse
    // declaration can license.
    // Sliced because `edges` and `in_edges` are `SmallVec`s with different
    // inline capacities, so the two arms need a common type.
    let (out, out_deps): (&[(RoleId, NodeId)], &[DepSet]) = (&n.edges, &n.edge_deps);
    let (inc, inc_deps): (&[(RoleId, NodeId)], &[DepSet]) = (&n.in_edges, &n.in_edge_deps);
    let (fwd, fwd_deps, rev, rev_deps) = if position.is_inverse() {
        (inc, inc_deps, out, out_deps)
    } else {
        (out, out_deps, inc, inc_deps)
    };
    // #216: also accept an edge whose SIGNED reading is a sub-role of the leg,
    // through the signed closure (#177) the hierarchy already carries. Read
    // from `at`, an out-edge `role` is `role` and an in-edge is `role⁻`. The
    // two checks above compose sub-roles and declared inverses only one way
    // each, so `q ⊑ ri`, `ri ≡ r⁻` never let a `q`-in-edge serve as an
    // `r`-leg. Same flag as `edge_satisfies`, whose #211 change this mirrors.
    let signed = |seen: Role| {
        ctx.signed_roles_active() && hier.is_some_and(|h| h.is_signed_sub(seen, position))
    };
    let as_seen = |role: RoleId, incoming: bool| {
        if incoming {
            Role::Inverse(role)
        } else {
            Role::Named(role)
        }
    };
    let fwd_incoming = position.is_inverse();
    let mut targets: Vec<(NodeId, DepSet)> = fwd
        .iter()
        .enumerate()
        .filter(|(_, (role, _))| forward_ok(*role) || signed(as_seen(*role, fwd_incoming)))
        .map(|(pos, (_, t))| (*t, fwd_deps[pos].clone()))
        .collect();
    targets.extend(
        rev.iter()
            .enumerate()
            .filter(|(_, (role, _))| reverse_ok(*role) || signed(as_seen(*role, !fwd_incoming)))
            .map(|(pos, (_, t))| (*t, rev_deps[pos].clone())),
    );
    targets
}

/// True iff the implied chain edge `node —sup→ tail` (where polarity
/// of `sup` determines direction) is already present.
fn chain_edge_already_present(
    ctx: &TableauContext<'_, '_, '_>,
    node: NodeId,
    sup: Role,
    tail: NodeId,
) -> bool {
    let r = sup.role_id();
    match sup {
        Role::Named(_) => ctx
            .graph()
            .node(node)
            .edges()
            .iter()
            .any(|&(role, t)| role == r && ctx.resolve(t) == tail),
        Role::Inverse(_) => ctx
            .graph()
            .node(tail)
            .edges()
            .iter()
            .any(|&(role, t)| role == r && ctx.resolve(t) == node),
    }
}

/// #437: whether a self-loop stored as `r(x, x)` satisfies `wanted`. A loop is also
/// `r⁻(x, x)`, so it is read in both polarities: `Self(r⁻)` is satisfied by a stored
/// `r`-loop, and a declared inverse or a sub-role of either polarity counts through
/// [`TableauContext::edge_satisfies`]. Both views are entailed, so a match is never
/// spurious.
fn self_loop_satisfies(ctx: &TableauContext<'_, '_, '_>, r: RoleId, wanted: Role) -> bool {
    ctx.edge_satisfies(Role::Named(r), wanted) || ctx.edge_satisfies(Role::Inverse(r), wanted)
}

/// Self-restriction rule for SROIQ's `ObjectHasSelf` concept.
///
/// Two halves at one node:
/// - **Positive:** for every `SelfRestriction(r)` in `L(node)`, ensure
///   a self-edge `node —r→ node` (or any sub-role / inverse-equivalent
///   self-edge already witnessing it).
/// - **Negative:** for every `Not(SelfRestriction(r))` in `L(node)`,
///   if any existing self-edge `node —s→ node` satisfies `r`, the
///   model would have to both contain and forbid `r(node, node)` —
///   add `⊥` to flag the clash. (The `Bot` label is what
///   [`TableauContext::clash_in`] looks for; adding it surfaces the
///   clash on the next sweep iteration.)
///
/// A self-loop is always STORED as a forward `r(x, x)`, whatever the polarity of the
/// `Self` that asked for it, and must therefore be READ in both polarities
/// ([`self_loop_satisfies`]). #437: both halves used to read it only as `Named(r)`, and
/// `edge_satisfies(Named(r), Inverse(r))` is false without a declared inverse. So
/// `Self(r⁻)` never saw the loop it had just added and added another every sweep
/// (`add_edge` does not deduplicate): saturation never stabilised and ran out of
/// iterations, and `consistent`/`sat` failed with `NoVerdict` on a 5-axiom `TBox`. The
/// negative half missed the clash between `Self(r)` and `¬Self(r⁻)` the same way.
///
/// Skipped at blocked nodes: the blocking ancestor witnesses any
/// self-restriction by label inclusion plus the (well-known)
/// self-loop-respecting pair-blocking discipline.
pub fn apply_self_restriction(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_self_restriction);
    // A merged-away node's state lives on its representative (`apply_max`'s
    // trial can pass one).
    if ctx.graph().node(node).is_redirected() {
        return RuleOutcome::NoChange;
    }
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    // Snapshot the relevant label data; release the immutable borrow
    // before mutating.
    let mut positives: Vec<(Role, DepSet)> = Vec::new();
    let mut negatives: Vec<(Role, DepSet)> = Vec::new();
    {
        let n = ctx.graph().node(node);
        let pool = ctx.pool();
        for (pos, &c) in n.labels().iter().enumerate() {
            let deps = &n.label_deps[pos];
            match pool.get(c) {
                ConceptExpr::SelfRestriction(role) => positives.push((*role, deps.clone())),
                ConceptExpr::Not(inner) => {
                    if let ConceptExpr::SelfRestriction(role) = pool.get(*inner) {
                        negatives.push((*role, deps.clone()));
                    }
                }
                _ => {}
            }
        }
    }
    if positives.is_empty() && negatives.is_empty() {
        return RuleOutcome::NoChange;
    }
    // Helper: does any outgoing self-edge of `node` satisfy `wanted`? Each
    // self-edge is kept with its deps: a clash on it rests on the edge as much
    // as on the `¬Self` label.
    let self_edges: Vec<(RoleId, DepSet)> = {
        let n = ctx.graph().node(node);
        n.edges()
            .iter()
            .zip(n.edge_deps.iter())
            .filter(|&(&(_, t), _)| t == node)
            .map(|(&(r, _), d)| (r, d.clone()))
            .collect()
    };
    let satisfies_any =
        |wanted: Role, edges: &[(RoleId, DepSet)], ctx: &TableauContext<'_, '_, '_>| -> bool {
            edges
                .iter()
                .any(|(r, _)| self_loop_satisfies(ctx, *r, wanted))
        };
    let mut applied = false;
    // Negatives first — a fresh positive added below could shadow an
    // existing self-edge into clash, but the standard pattern is to
    // check before mutating. We flag `⊥` when an existing self-edge
    // already satisfies the negated role.
    let bot_id = ctx.pool().bot_id();
    for (wanted, neg_deps) in &negatives {
        // #373: the clash rests on the self-edge too. A `≤n` merge choice can
        // create that edge, and its deps carry the choice; with only the
        // `¬Self` label's (empty, deterministic) deps the search back-jumped
        // past the choice and called a satisfiable class unsat.
        let Some((_, edge_deps)) = self_edges
            .iter()
            .find(|(r, _)| self_loop_satisfies(ctx, *r, *wanted))
        else {
            continue;
        };
        if let Some(bot) = bot_id
            && ctx.add_label_with_deps(node, bot, &union(neg_deps, edge_deps))
        {
            applied = true;
        }
    }
    for (wanted, pos_deps) in positives {
        if satisfies_any(wanted, &self_edges, ctx) {
            continue;
        }
        // Self-edge polarity is irrelevant for the model (the same
        // pair is its own inverse), so always materialize as a named
        // forward edge on the underlying role id. The negative-self
        // check above will catch any clash introduced this sweep on
        // the next pass.
        ctx.add_edge_with_deps(node, wanted.role_id(), node, &pos_deps);
        applied = true;
    }
    if applied {
        RuleOutcome::Applied
    } else {
        RuleOutcome::NoChange
    }
}

/// Cross-edge role-axiom clash checks for SROIQ's role characteristics
/// that don't reduce to concept axioms:
/// - `AsymmetricObjectProperty(r)`: at every node `x`, if both
///   `x —r→ y` and `y —r→ x` exist for some `y`, then `r(x,y)` and
///   `r(y,x)` together violate asymmetry — flag `⊥`.
/// - `DisjointObjectProperties(r, s)` on SIGNED roles (#534): at every node `x`, if
///   a view of `r` and a view of `s` reach the same `y`, flag `⊥`. For forward roles
///   that is `x —r→ y` with `x —s→ y`; `Disjoint(r, s⁻)` is `x —r→ y` with `y —s→ x`.
///
/// Edges are matched through [`TableauContext::edge_satisfies`], so an edge on a
/// sub-role or a declared inverse counts, and a self-loop counts in both
/// directions (#198). Before, the check compared raw forward `RoleId`s and
/// skipped self-loops, missing e.g. `Reflexive(r)` + `Asymmetric(r)`.
///
/// Skipped at blocked nodes — the blocking ancestor witnesses any
/// edge configuration by structural inclusion.
pub fn apply_role_axioms(ctx: &mut TableauContext<'_, '_, '_>, node: NodeId) -> RuleOutcome {
    crate::bump_counter!(ctx, apply_role_axioms);
    if ctx.is_blocked(node) {
        ctx.note_blocked_skip(node);
        return RuleOutcome::NoChange;
    }
    if ctx.asymmetric_roles().is_empty() && ctx.disjoint_role_pairs().is_empty() {
        return RuleOutcome::NoChange;
    }
    let Some(bot) = ctx.pool().bot_id() else {
        return RuleOutcome::NoChange;
    };
    if ctx.graph().node(node).has_label(bot) {
        return RuleOutcome::NoChange;
    }
    // Role-tagged views from `node`: a forward `r`-edge to `y` reads `Named(r)`, an
    // incoming `r`-edge from `y` reads `Inverse(r)`. A self-loop is stored as both,
    // so it is seen in both polarities. Matching goes through `edge_satisfies`, the
    // same test the `∀`/`∃` rules use, so a sub-role or declared-inverse edge counts
    // (#198). Each view is entailed, so a match is a genuine violation.
    let views: Vec<(Role, NodeId)> = ctx.graph().node(node).neighbours().collect();
    let pair_at = |ctx: &TableauContext<'_, '_, '_>, a: Role, b: Role| {
        views.iter().any(|&(va, y)| {
            ctx.edge_satisfies(va, a)
                && views
                    .iter()
                    .any(|&(vb, z)| z == y && ctx.edge_satisfies(vb, b))
        })
    };
    // Asymmetric `r`: `r(node, y)` and `r(y, node)`, i.e. views `r` and `r⁻` to one
    // `y`. `y == node` is a self-loop, which asymmetry also forbids.
    let mut violated = ctx
        .asymmetric_roles()
        .iter()
        .any(|&r| pair_at(ctx, Role::Named(r), Role::Inverse(r)));
    // Disjoint `(r, s)` on SIGNED roles (#534): a view of `r` and a view of `s` to one
    // `y`. `Disjoint(r, s⁻)` is `r(node, y)` with `s(y, node)`. The same constraint read
    // from `y`'s end is the flipped pair, so test both: otherwise detection depended on
    // which endpoint was swept (and not blocked).
    if !violated {
        violated = ctx
            .disjoint_role_pairs()
            .iter()
            .any(|&(r, s)| pair_at(ctx, r, s) || pair_at(ctx, r.flip(), s.flip()));
    }
    if violated {
        // Conservative deps: the violation depends on whichever
        // branch decisions placed the two clashing edges. Computing
        // it precisely would require threading per-edge deps through
        // the `outgoing` snapshot above; `active_branches()` is a
        // sound over-approximation that keeps the soundness
        // invariant.
        let deps: DepSet = DepSet::from_slice(ctx.active_branches());
        if ctx.add_label_with_deps(node, bot, &deps) {
            return RuleOutcome::Applied;
        }
    }
    RuleOutcome::NoChange
}

// ──────────────────────────────────────────────────────────────────────────
// Phase 3 canaries
// ──────────────────────────────────────────────────────────────────────────
//
// Canary 1 (`phase3_or_heavy_synthetic_verdicts`) must PASS pre-fix:
// the current code is verdict-correct; the bloom prefilter (T4) changes
// speed, not outcomes.
//
// Canary 2 (`phase3_bloom_prefilter_rejects_on_or_heavy_synthetic`) is
// gated behind `#[cfg(feature = "counters")]`.  It references a counter
// field (`needs_deferred_or_bloom_rejects`) that does not yet exist on
// `RuleCounters`.  It therefore FAILS TO COMPILE under
// `--features counters` until T4 adds the field — that is the intended
// gap.  Without the feature flag, `cargo test -p owl-dl-tableau` never
// sees the canary and the build stays clean.

#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod phase3_canaries {
    use crate::TableauContext;
    use owl_dl_core::{AbsorbedTBox, ClassId, ConceptPool, ConceptRule};

    // ── Synthetic Or-heavy ontology fixture ─────────────────────────────
    //
    // TBox rules (post-absorption):
    //   A ⊑ Or(B, C)     — class A → conclusion Or(B, C)
    //   D ⊑ Or(B, E)     — class D → conclusion Or(B, E)
    //   F ⊑ B             — class F → conclusion B  (F is concretely B)
    //   G ⊑ E             — class G → conclusion E  (G is concretely E)
    //
    // ClassId assignments:
    //   0 = A  1 = B  2 = C  3 = D  4 = E  5 = F  6 = G
    struct OrHeavySynth {
        pool: ConceptPool,
        tbox: AbsorbedTBox,
        // Concept ids for the "witness" satisfiability queries.
        a: owl_dl_core::ConceptId,
        d: owl_dl_core::ConceptId,
        f: owl_dl_core::ConceptId,
        g: owl_dl_core::ConceptId,
        b: owl_dl_core::ConceptId,
        e: owl_dl_core::ConceptId,
    }

    fn build_or_heavy_synth() -> OrHeavySynth {
        let mut pool = ConceptPool::new();

        let a_cls = ClassId::new(0);
        let b_cls = ClassId::new(1);
        let c_cls = ClassId::new(2);
        let d_cls = ClassId::new(3);
        let e_cls = ClassId::new(4);
        let f_cls = ClassId::new(5);
        let g_cls = ClassId::new(6);

        let a = pool.atomic(a_cls);
        let b = pool.atomic(b_cls);
        let c = pool.atomic(c_cls);
        let d = pool.atomic(d_cls);
        let e = pool.atomic(e_cls);
        let f = pool.atomic(f_cls);
        let g = pool.atomic(g_cls);

        // Disjunctive conclusions — these are the Or labels the
        // deferred-OR rule must decide whether to materialise.
        let or_b_or_c = pool.or([b, c]);
        let or_b_or_e = pool.or([b, e]);

        let mut tbox = AbsorbedTBox {
            concept_rules: vec![
                // A ⊑ Or(B, C)
                ConceptRule {
                    trigger: a_cls,
                    conclusion: or_b_or_c,
                },
                // D ⊑ Or(B, E)
                ConceptRule {
                    trigger: d_cls,
                    conclusion: or_b_or_e,
                },
                // F ⊑ B
                ConceptRule {
                    trigger: f_cls,
                    conclusion: b,
                },
                // G ⊑ E
                ConceptRule {
                    trigger: g_cls,
                    conclusion: e,
                },
            ],
            ..AbsorbedTBox::default()
        };
        // Populate concept_rules_by_trigger so apply_deferred_concept_or_rules
        // takes the fast indexed path, not the linear fallback.
        tbox.finalize();

        OrHeavySynth {
            pool,
            tbox,
            a,
            d,
            f,
            g,
            b,
            e,
        }
    }

    // ── Canary 1: verdict preservation ──────────────────────────────────
    //
    // Every class in the Or-heavy synthetic is satisfiable (no
    // disjunct contradicts; no disjoint axioms; no ¬ anywhere).
    // This must PASS with the current code and must CONTINUE to pass
    // after T4 adds the bloom prefilter — the fix is speed-only.
    #[test]
    fn phase3_or_heavy_synthetic_verdicts() {
        let OrHeavySynth {
            pool,
            tbox,
            a,
            d,
            f,
            g,
            b,
            e,
            ..
        } = build_or_heavy_synth();

        // A is satisfiable: A triggers Or(B,C); the search picks B (or C).
        let sat_a = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(a);
        assert_eq!(sat_a, Some(true), "A should be satisfiable");

        // D is satisfiable: D triggers Or(B,E); the search picks B (or E).
        let sat_d = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(d);
        assert_eq!(sat_d, Some(true), "D should be satisfiable");

        // F is satisfiable: F ⊑ B, no contradiction.
        let sat_f = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(f);
        assert_eq!(sat_f, Some(true), "F should be satisfiable");

        // G is satisfiable: G ⊑ E, no contradiction.
        let sat_g = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(g);
        assert_eq!(sat_g, Some(true), "G should be satisfiable");

        // B and E are individually satisfiable (atomic, no rules fire on them).
        let sat_b = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(b);
        assert_eq!(sat_b, Some(true), "B should be satisfiable");

        let sat_e = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(e);
        assert_eq!(sat_e, Some(true), "E should be satisfiable");
    }

    // ── Canary 2: bloom prefilter is consulted (structural) ─────────────
    //
    // This canary references `ctx.counters.needs_deferred_or_bloom_rejects`
    // — a field that does NOT yet exist on `RuleCounters`.
    //
    // Pre-T4: fails to compile under `--features counters` with
    //   "no field `needs_deferred_or_bloom_rejects` on type `RuleCounters`"
    // That compile failure IS the gap this canary tracks.
    //
    // Post-T4 (once the field + bloom-reject logic are wired in): the
    // test compiles, runs, and asserts that at least one
    // `needs_deferred_or` call was short-circuited by the bloom during
    // the four satisfiability queries above.
    //
    // Without `--features counters` this block is never compiled, so
    // `cargo test -p owl-dl-tableau` (default) stays clean.
    #[cfg(feature = "counters")]
    #[test]
    fn phase3_bloom_prefilter_rejects_on_or_heavy_synthetic() {
        let OrHeavySynth {
            mut pool,
            tbox,
            a,
            d,
            f,
            g,
            ..
        } = build_or_heavy_synth();

        // Pre-compute the compound concept before lending pool to any
        // context — pool.and() requires &mut, which conflicts with
        // the immutable borrow held by TableauContext.
        let a_and_d = pool.and([a, d]);

        // Run all four satisfiability queries so the deferred-OR rule
        // fires repeatedly — enough opportunities for the bloom to
        // reject at least once.
        let _ = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(a);
        let _ = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(d);
        let _ = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(f);
        let _ = TableauContext::with_tbox(&pool, &tbox).is_satisfiable(g);

        // Each TableauContext is independent, so we need to count
        // rejects inside a single context.  Re-run with a context we
        // hold on to.
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        // Compound query: A ⊓ D fires both Or rules on the same node.
        let _ = ctx.is_satisfiable(a_and_d);

        // ── The structural assertion ─────────────────────────────────
        // After T4 wires in the bloom, at least one call to
        // `needs_deferred_or` on the above node should have been
        // short-circuited.  If the counter stays 0 the prefilter is
        // silently dead code.
        let rejected = ctx.counters.needs_deferred_or_bloom_rejects.get();
        assert!(
            rejected > 0,
            "bloom prefilter never rejected; needs_deferred_or isn't consulting \
             label_sig.  rejected = {rejected}"
        );
    }

    // ── Phase 3d canary: indexed branch skips missing triggers ──────────
    //
    // Verifies the Phase 3d restructuring of
    // `apply_deferred_concept_or_rules` — namely, that on a FINALIZED
    // TBox (the common case), when a node carries an atomic label whose
    // class has no entry in `concept_rules_by_trigger`, the indexed
    // branch now `continue`s instead of falling through to a per-trigger
    // linear scan over `&tbox.concept_rules`.
    //
    // The OrHeavySynth fixture has concept_rules only for triggers A, D,
    // F, G. Classes B, C, E are NOT triggers. Satisfying `B` (or `E`)
    // puts an atomic label whose class has no entry in
    // `concept_rules_by_trigger`, exercising the missing-trigger skip in
    // the indexed branch and bumping the counter.
    //
    // Without `--features counters` this block is never compiled.
    #[cfg(feature = "counters")]
    #[test]
    fn phase3d_indexed_branch_skips_missing_triggers() {
        let OrHeavySynth {
            pool, tbox, b, e, ..
        } = build_or_heavy_synth();

        // Sanity: finalize() must have populated the index, otherwise
        // the canary would exercise the linear-scan fallback, not the
        // indexed branch.
        assert!(
            !tbox.concept_rules_by_trigger.is_empty(),
            "fixture invariant: tbox.finalize() should have populated \
             concept_rules_by_trigger; got empty index"
        );

        // Run satisfiability queries on classes that are NOT triggers
        // (B and E are leaves; no concept_rule has them as `trigger`).
        // Each node carries `Atomic(B)` (resp. E), which produces a
        // trigger lookup that misses the index — and bumps the counter
        // via the `continue` path.
        let mut ctx = TableauContext::with_tbox(&pool, &tbox);
        let _ = ctx.is_satisfiable(b);
        let _ = ctx.is_satisfiable(e);

        let skips = ctx
            .counters
            .apply_deferred_concept_or_skip_missing_trigger
            .get();
        assert!(
            skips > 0,
            "indexed branch never skipped a missing trigger; Phase 3d \
             restructuring is not wired in. skips = {skips}"
        );
    }
}

/// #486: the `≤`-witness scans count the live individual a neighbour entry
/// stands for. The stale entries here are planted by hand: no production path
/// is known to leave one on a live node since #284, so these pin the guard.
#[cfg(test)]
#[allow(clippy::many_single_char_names)]
mod stale_witness_486 {
    use super::*;
    use owl_dl_core::{ClassId, ConceptPool};

    const R: RoleId = RoleId::new(0);

    fn plant_in(ctx: &mut TableauContext<'_, '_, '_>, v: NodeId, y: NodeId) {
        let n = ctx.graph_mut().node_mut(v);
        n.in_edges.push((R, y));
        n.in_edge_deps.push(DepSet::new());
    }

    fn plant_out(ctx: &mut TableauContext<'_, '_, '_>, v: NodeId, y: NodeId) {
        let n = ctx.graph_mut().node_mut(v);
        n.edges.push((R, y));
        n.edge_deps.push(DepSet::new());
    }

    /// `y —r→ v`, `y` merged into `y_eff`, and a stale `(r, y)` planted on `v`
    /// beside the live `(r, y_eff)` (the #38 shape). With `stale_older`, `y` has
    /// the lower index, so keep-older picked the dead node as the survivor.
    fn stale_twin(
        ctx: &mut TableauContext<'_, '_, '_>,
        c: ConceptId,
        stale_older: bool,
    ) -> (NodeId, NodeId, NodeId) {
        let v = ctx.new_node();
        let (y, y_eff) = if stale_older {
            let y = ctx.new_node();
            (y, ctx.new_node())
        } else {
            let y_eff = ctx.new_node();
            (ctx.new_node(), y_eff)
        };
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        ctx.add_edge(y, R, v);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        plant_in(ctx, v, y);
        (v, y, y_eff)
    }

    /// The live twin counts once, the `≤1` is met, and nothing merges: the
    /// raw count was 2, and keep-older then folded the live `y_eff` into the
    /// dead `y`, leaving `y` and `y_eff` redirected to each other.
    #[test]
    fn a_stale_in_edge_beside_its_live_twin_counts_once() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let at_most_one = pool.max(1, Role::Inverse(R), c);
        for stale_older in [true, false] {
            let mut ctx = TableauContext::new(&pool);
            let (v, y, y_eff) = stale_twin(&mut ctx, c, stale_older);
            assert_eq!(
                max_witnesses(&ctx, v, Role::Inverse(R), c),
                vec![y_eff],
                "stale_older {stale_older}"
            );
            ctx.add_label(v, at_most_one);
            assert_eq!(apply_max(&mut ctx, v), RuleOutcome::NoChange);
            assert_eq!(ctx.graph().node(y).merged_into(), Some(y_eff));
            assert_eq!(
                ctx.graph().node(y_eff).merged_into(),
                None,
                "no redirect cycle"
            );
        }
    }

    /// A stale out-edge (`Named` role) on `v`, after `v —r→ y` was re-anchored to
    /// `y_eff` by the merge.
    #[test]
    fn a_stale_out_edge_beside_its_live_twin_counts_once() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let at_most_one = pool.max(1, Role::Named(R), c);
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let y = ctx.new_node();
        let y_eff = ctx.new_node();
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        ctx.add_edge(v, R, y);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        plant_out(&mut ctx, v, y);
        assert_eq!(max_witnesses(&ctx, v, Role::Named(R), c), vec![y_eff]);
        ctx.add_label(v, at_most_one);
        assert_eq!(apply_max(&mut ctx, v), RuleOutcome::NoChange);
        assert_eq!(ctx.graph().node(y_eff).merged_into(), None);
    }

    /// A stale entry to `y` after `y` → `y1` → `y2` resolves to the end of the chain.
    #[test]
    fn a_stale_entry_resolves_through_a_merge_chain() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let (y, y1, y2) = (ctx.new_node(), ctx.new_node(), ctx.new_node());
        for n in [y, y1, y2] {
            ctx.add_label(n, c);
        }
        ctx.add_edge(y, R, v);
        assert!(ctx.merge_into_with_deps(y, y1, &[]));
        assert!(ctx.merge_into_with_deps(y1, y2, &[]));
        plant_in(&mut ctx, v, y);
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), c), vec![y2]);
    }

    /// With `⊤` as the filler there is no label test (#382), so the resolve alone
    /// keeps the count at one.
    #[test]
    fn a_stale_entry_counts_once_with_a_top_filler() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let top = pool.top();
        let mut ctx = TableauContext::new(&pool);
        ctx.set_counting_flags(true, true);
        let (v, _, y_eff) = stale_twin(&mut ctx, c, true);
        assert!(ctx.top_filler_body(top));
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), top), vec![y_eff]);
    }

    /// A pruned node's facts went with its subtree: an entry to it counts nothing,
    /// with a named filler or with `⊤`.
    #[test]
    fn a_stale_entry_to_a_pruned_node_is_dropped() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let top = pool.top();
        let mut ctx = TableauContext::new(&pool);
        ctx.set_counting_flags(true, true);
        let v = ctx.new_node();
        let p = ctx.new_node();
        ctx.add_label(p, c);
        ctx.add_edge(p, R, v);
        ctx.graph_mut().node_mut(p).pruned = true;
        assert!(max_witnesses(&ctx, v, Role::Inverse(R), c).is_empty());
        assert!(max_witnesses(&ctx, v, Role::Inverse(R), top).is_empty());
        // A merged node whose representative was pruned: the entry resolves to
        // the pruned node, so it too counts nothing.
        let (y, y_eff) = (ctx.new_node(), ctx.new_node());
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        ctx.graph_mut().node_mut(y_eff).pruned = true;
        plant_in(&mut ctx, v, y);
        assert!(max_witnesses(&ctx, v, Role::Inverse(R), c).is_empty());
        assert!(max_witnesses(&ctx, v, Role::Inverse(R), top).is_empty());
    }

    /// The live twin's entry is gone and only the stale one is left: the
    /// individual is still counted, once (resolve, not skip). The body label is
    /// on `y_eff` because it was planted on both nodes before the merge.
    #[test]
    fn a_stale_entry_without_its_twin_still_counts_the_individual() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let (y, y_eff) = (ctx.new_node(), ctx.new_node());
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        ctx.add_edge(y, R, v);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        let n = ctx.graph_mut().node_mut(v);
        let pos = n
            .in_edges
            .iter()
            .position(|&e| e == (R, y_eff))
            .expect("the planted live in-edge");
        n.in_edges[pos] = (R, y);
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), c), vec![y_eff]);
    }

    /// Fable 1 on #486: a witness reached only through a stale entry has no live
    /// edge to read deps from, so its merge rests on every active decision. A
    /// decision `d0` that no edge or label carries must reach the merge deps and
    /// the labels the merge moves; with fewer deps a clash on them back-jumps
    /// past `d0`.
    #[test]
    fn a_witness_reached_through_a_stale_entry_rests_on_every_active_decision() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let marker = pool.atomic(ClassId::new(1));
        let at_most_one = pool.max(1, Role::Inverse(R), c);
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let (y, y_eff, z) = (ctx.new_node(), ctx.new_node(), ctx.new_node());
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        ctx.add_label(z, c);
        ctx.add_label(z, marker);
        ctx.add_edge(y, R, v);
        ctx.add_edge(z, R, v);
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        // Leave only the stale entry for `y_eff`'s individual.
        let n = ctx.graph_mut().node_mut(v);
        let pos = n
            .in_edges
            .iter()
            .position(|&e| e == (R, y_eff))
            .expect("the planted live in-edge");
        n.in_edges[pos] = (R, y);
        let d0 = ctx.push_branch();
        let none = DepSet::new();
        let live = compute_max_merge_deps(&ctx, v, Role::Inverse(R), c, z, z, &none);
        assert!(
            !live.contains(&d0),
            "a live witness keeps its precise deps: {live:?}"
        );
        let stale = compute_max_merge_deps(&ctx, v, Role::Inverse(R), c, y_eff, z, &none);
        assert!(stale.contains(&d0), "the stale-reached witness: {stale:?}");
        ctx.add_label(v, at_most_one);
        assert_eq!(apply_max(&mut ctx, v), RuleOutcome::Applied);
        let survivor = ctx.resolve(z);
        assert_eq!(survivor, ctx.resolve(y_eff), "the two witnesses merged");
        let moved = ctx
            .label_deps_of(survivor, marker)
            .expect("marker on the survivor");
        assert!(
            moved.contains(&d0),
            "the moved label rests on d0: {moved:?}"
        );
    }

    /// A stale entry whose individual is `v` itself (`y` merged into `v`) counts
    /// `v` once, beside the real self-loop the merge made.
    #[test]
    fn a_stale_self_loop_entry_counts_the_node_once() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let at_most_one = pool.max(1, Role::Inverse(R), c);
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let y = ctx.new_node();
        ctx.add_label(y, c);
        ctx.add_edge(y, R, v);
        assert!(ctx.merge_into_with_deps(y, v, &[]));
        plant_in(&mut ctx, v, y);
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), c), vec![v]);
        ctx.add_label(v, at_most_one);
        assert_eq!(apply_max(&mut ctx, v), RuleOutcome::NoChange);
    }

    /// A stale entry planted after a merge counts as the live node; once the
    /// entry is gone and the merge is rolled back, its source is live again and
    /// is its own witness. The planted entry is not on the trail, so it is
    /// removed by hand before the rollback.
    #[test]
    fn a_rolled_back_merge_restores_the_original_witness() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let (y, y_eff) = (ctx.new_node(), ctx.new_node());
        ctx.add_label(y, c);
        ctx.add_label(y_eff, c);
        ctx.add_edge(y, R, v);
        let cp = ctx.checkpoint();
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        plant_in(&mut ctx, v, y);
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), c), vec![y_eff]);
        let n = ctx.graph_mut().node_mut(v);
        assert_eq!(n.in_edges.pop(), Some((R, y)));
        n.in_edge_deps.pop();
        ctx.rollback_to(cp);
        assert!(!ctx.graph().node(y).is_redirected());
        assert_eq!(max_witnesses(&ctx, v, Role::Inverse(R), c), vec![y]);
    }

    /// Negative control: two distinct witnesses still over-fill a `≤1`, which
    /// closes on `⊥`. A fix that dropped live witnesses would lose this clash.
    #[test]
    fn two_distinct_live_witnesses_still_clash_under_at_most_one() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let bot = pool.bot();
        let at_most_one = pool.max(1, Role::Named(R), c);
        let mut ctx = TableauContext::new(&pool);
        let v = ctx.new_node();
        let (a, b) = (ctx.new_node(), ctx.new_node());
        ctx.add_label(a, c);
        ctx.add_label(b, c);
        ctx.add_edge(v, R, a);
        ctx.add_edge(v, R, b);
        ctx.mark_distinct(a, b);
        assert_eq!(max_witnesses(&ctx, v, Role::Named(R), c), vec![a, b]);
        ctx.add_label(v, at_most_one);
        assert_eq!(apply_max(&mut ctx, v), RuleOutcome::Applied);
        assert!(ctx.graph().node(v).has_label(bot));
    }

    /// B: a merge of a redirected node is a bug (it made the #486 redirect
    /// cycle); debug builds stop on it.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "#486: merge of a redirected node")]
    fn merging_a_redirected_node_is_caught_in_debug_builds() {
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        let (y, y_eff, z) = (ctx.new_node(), ctx.new_node(), ctx.new_node());
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        ctx.merge_into_with_deps(y, z, &[]);
    }

    /// B, the other side: merging a live node into a redirected one is the
    /// exact move that made the #486 cycle (keep-older picked the dead node).
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "#486: merge of a redirected node")]
    fn merging_into_a_redirected_node_is_caught_in_debug_builds() {
        let pool = ConceptPool::new();
        let mut ctx = TableauContext::new(&pool);
        let (y, y_eff, z) = (ctx.new_node(), ctx.new_node(), ctx.new_node());
        assert!(ctx.merge_into_with_deps(y, y_eff, &[]));
        ctx.merge_into_with_deps(z, y, &[]);
    }

    /// A3: the first `≤` merges `v` itself away (`v` is its own `r`-witness
    /// through a self-loop, and keep-older keeps the older `z`). Two in-entries
    /// with no forward edge, planted by hand, stay on the dead `v` (merge step 3
    /// skips them), so a second `≤` read on the dead node would count them and
    /// put `⊥` on it. `apply_max` stops instead.
    #[test]
    fn apply_max_stops_once_its_node_is_merged_away() {
        let mut pool = ConceptPool::new();
        let c = pool.atomic(ClassId::new(0));
        let d = pool.atomic(ClassId::new(1));
        let bot = pool.bot();
        let at_most_one_c = pool.max(1, Role::Named(R), c);
        let at_most_one_inv_d = pool.max(1, Role::Inverse(R), d);
        let mut ctx = TableauContext::new(&pool);
        let z = ctx.new_node();
        let v = ctx.new_node();
        let (q1, q2) = (ctx.new_node(), ctx.new_node());
        ctx.add_label(z, c);
        ctx.add_label(v, c);
        ctx.add_edge(v, R, v);
        ctx.add_edge(v, R, z);
        ctx.add_label(q1, d);
        ctx.add_label(q2, d);
        ctx.mark_distinct(q1, q2);
        plant_in(&mut ctx, v, q1);
        plant_in(&mut ctx, v, q2);
        ctx.add_label(v, at_most_one_c);
        ctx.add_label(v, at_most_one_inv_d);
        assert_eq!(max_witnesses(&ctx, v, Role::Named(R), c), vec![v, z]);
        assert_eq!(apply_max(&mut ctx, v), RuleOutcome::Applied);
        assert_eq!(ctx.graph().node(v).merged_into(), Some(z));
        assert!(
            !ctx.graph().node(v).has_label(bot),
            "a `≤` read the dead node"
        );
        assert!(!ctx.graph().node(z).has_label(bot));
    }
}
