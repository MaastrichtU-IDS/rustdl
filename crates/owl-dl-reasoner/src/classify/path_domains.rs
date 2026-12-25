//! #775: retain cheap domain consequences when the classify wedge cannot
//! afford signed role matching. Use only asserted requirements and positive
//! class inclusions. No edges are taken from a candidate completion graph.

use super::{Classification, ReportedClasses};
use owl_dl_core::{
    Axiom, ConceptExpr, ConceptId, InternalOntology, Role, RoleHierarchy, SubRolePath,
};
use std::collections::HashMap;
use std::time::Instant;

// A ⊑ ∃r.B, indexed by the signed role as written. The first step
// alone proves a domain even when the filler has no report position.
type Requirements = HashMap<Role, Vec<(usize, Option<usize>)>>;

fn requirements(
    ontology: &InternalOntology,
    position: impl Fn(ConceptId) -> Option<usize>,
) -> Requirements {
    let mut edges = Requirements::new();
    let mut add = |source, rhs| {
        let terms = match ontology.concepts.get(rhs) {
            ConceptExpr::And(xs) => xs.as_ref(),
            _ => std::slice::from_ref(&rhs),
        };
        for &term in terms {
            if let ConceptExpr::Some(r, filler) = ontology.concepts.get(term) {
                edges
                    .entry(*r)
                    .or_default()
                    .push((source, position(*filler)));
            }
        }
    };
    for ax in &ontology.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => {
                if let Some(i) = position(*sub) {
                    add(i, *sup);
                }
            }
            Axiom::EquivalentClasses(xs) => {
                // Closure propagates the result to the other named peers.
                if let Some(i) = xs.iter().find_map(|&x| position(x)) {
                    for &x in xs {
                        add(i, x);
                    }
                }
            }
            _ => {}
        }
    }
    edges
}

/// Restrict each proof to one edge or one binary chain. The same chain
/// read backwards swaps its legs and inverts both. Never give the head's
/// domain to a first leg unless the second leg is required at its filler.
pub(super) fn infer(
    result: &mut Classification,
    ontology: &InternalOntology,
    reported: &ReportedClasses,
    hierarchy: &RoleHierarchy,
    deadline: Option<Instant>,
) {
    let position = |x| match ontology.concepts.get(x) {
        ConceptExpr::Atomic(id) => reported.report_pos(*id),
        _ => None,
    };
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return;
    }
    let edges = requirements(ontology, position);
    if edges.is_empty() {
        return;
    }
    let _ = join(result, ontology, hierarchy, &edges, position, deadline);
}

// None means the work allowance or the caller's deadline ran out.
// Each completed proof stands on its own, so no rollback is necessary.
fn join(
    result: &mut Classification,
    ontology: &InternalOntology,
    hierarchy: &RoleHierarchy,
    edges: &Requirements,
    position: impl Fn(ConceptId) -> Option<usize>,
    deadline: Option<Instant>,
) -> Option<()> {
    let mut domains = HashMap::<Role, Vec<usize>>::new();
    // Bound the optional joins on wide hierarchies. Exhaustion leaves
    // the existing hierarchy warning intact and never licenses an edge.
    let mut remaining = ontology.axioms.len().saturating_mul(32);
    let mut step = || {
        remaining = remaining.checked_sub(1)?;
        if remaining.is_multiple_of(1024) && deadline.is_some_and(|end| Instant::now() >= end) {
            return None;
        }
        Some(())
    };
    for ax in &ontology.axioms {
        let (r, target) = match ax {
            Axiom::ObjectPropertyDomain { role, domain } => (*role, *domain),
            Axiom::ObjectPropertyRange { role, range } => (role.flip(), *range),
            _ => continue,
        };
        let Some(domain) = position(target) else {
            continue;
        };
        if result.unsatisfiable_idxs.contains(&domain) {
            continue;
        }
        for sub in hierarchy.signed_sub_roles(r) {
            step()?;
            domains.entry(sub).or_default().push(domain);
            for &(source, _) in edges.get(&sub).into_iter().flatten() {
                step()?;
                if !result.unsatisfiable_idxs.contains(&source) {
                    result.entailed.insert(source, domain);
                }
            }
        }
    }
    for ax in &ontology.axioms {
        let Axiom::SubObjectPropertyOf {
            sub: SubRolePath::Chain(path),
            sup,
        } = ax
        else {
            continue;
        };
        let &[r, s] = path.as_slice() else { continue };
        for (first, second, head) in [(r, s, *sup), (s.flip(), r.flip(), sup.flip())] {
            let Some(targets) = domains.get(&head) else {
                continue;
            };
            for left in hierarchy.signed_sub_roles(first) {
                step()?;
                for &(source, filler) in edges.get(&left).into_iter().flatten() {
                    step()?;
                    let Some(filler) = filler else { continue };
                    if result.unsatisfiable_idxs.contains(&source)
                        || result.unsatisfiable_idxs.contains(&filler)
                    {
                        continue;
                    }
                    'witness: for right in hierarchy.signed_sub_roles(second) {
                        step()?;
                        for &(required, _) in edges.get(&right).into_iter().flatten() {
                            step()?;
                            if filler == required || result.entails(filler, required) {
                                for &domain in targets {
                                    step()?;
                                    result.entailed.insert(source, domain);
                                }
                                break 'witness;
                            }
                        }
                    }
                }
            }
        }
    }
    Some(())
}
