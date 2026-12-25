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
) -> bool {
    let position = |x| match ontology.concepts.get(x) {
        ConceptExpr::Atomic(id) => reported.report_pos(*id),
        _ => None,
    };
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return false;
    }
    let edges = requirements(ontology, position);
    if edges.is_empty() {
        return false;
    }
    let mut budget = Budget {
        remaining: ontology.axioms.len().saturating_mul(32),
        deadline,
    };
    let _ = join(result, ontology, hierarchy, &edges, position, &mut budget);
    true
}

// Once the matrix is closed, a subclass may now inherit two distinct
// members of one disjoint set. Index memberships rather than expanding
// a large DisjointClasses axiom to a quadratic list of pairs.
pub(super) fn propagate_empty(
    result: &mut Classification,
    ontology: &InternalOntology,
    reported: &ReportedClasses,
) {
    let n = result.classes.len();
    let mut groups = HashMap::<usize, Vec<usize>>::new();
    let mut last_seen = Vec::new();
    for ax in &ontology.axioms {
        let (Axiom::DisjointClasses(xs) | Axiom::DisjointUnion { members: xs, .. }) = ax else {
            continue;
        };
        let group = last_seen.len();
        last_seen.push(None);
        for &x in xs {
            if let ConceptExpr::Atomic(id) = ontology.concepts.get(x)
                && let Some(i) = reported.report_pos(*id)
            {
                let memberships = groups.entry(i).or_default();
                if memberships.last() != Some(&group) {
                    memberships.push(group);
                }
            }
        }
    }
    if !groups.is_empty() {
        for i in 0..n {
            if result
                .entailed
                .row_ascending(i)
                .into_iter()
                .flat_map(|j| groups.get(&j).into_iter().flatten())
                .any(|&group| last_seen[group].replace(i) == Some(i))
            {
                result.unsatisfiable_idxs.insert(i);
            }
        }
    }
    // Includes newly reached empty domains and required empty fillers.
    // Elide empty rows only after propagating through their subclasses.
    if !result.unsatisfiable_idxs.is_empty() {
        super::close_unsatisfiable(
            &mut result.entailed,
            &mut result.unsatisfiable_idxs,
            n,
            super::required_by(ontology, reported),
        );
        if requires_empty_class(result, ontology, reported) {
            // As in classify_inconsistent, elide every row. Keep the driver's
            // diagnostics, including the hierarchy cut that led us here.
            result.stats.inconsistent = true;
            result.unsatisfiable_idxs.extend(0..n);
            result.entailed = super::EntailmentMatrix::new(n);
        }
    }
}

/// The domain is nonempty, as is every asserted type. Neither owl:Thing
/// nor an individual has a row in the named-class propagation above.
fn requires_empty_class(
    result: &Classification,
    ontology: &InternalOntology,
    reported: &ReportedClasses,
) -> bool {
    let pool = &ontology.concepts;
    let top = |id| matches!(pool.get(id), ConceptExpr::Top);
    let mut pending = Vec::new();
    for ax in &ontology.axioms {
        match ax {
            Axiom::ClassAssertion { class, .. } => pending.push(*class),
            Axiom::SubClassOf { sub, sup } if top(*sub) => pending.push(*sup),
            Axiom::EquivalentClasses(xs) if xs.iter().copied().any(top) => {
                pending.extend_from_slice(xs);
            }
            _ => continue,
        }
        // Only follow mandatory witnesses. A universal restriction can
        // hold without a successor, and a union can use another disjunct.
        while let Some(id) = pending.pop() {
            match pool.get(id) {
                ConceptExpr::Atomic(c)
                    if reported
                        .report_pos(*c)
                        .is_some_and(|i| result.unsatisfiable_idxs.contains(&i)) =>
                {
                    return true;
                }
                ConceptExpr::And(xs) => pending.extend_from_slice(xs),
                ConceptExpr::Some(_, filler) | ConceptExpr::Min(1.., _, filler) => {
                    pending.push(*filler);
                }
                _ => {}
            }
        }
    }
    false
}

struct Budget {
    remaining: usize,
    deadline: Option<Instant>,
}

impl Budget {
    fn step(&mut self) -> Option<()> {
        self.remaining = self.remaining.checked_sub(1)?;
        if self.remaining.is_multiple_of(1024)
            && self.deadline.is_some_and(|end| Instant::now() >= end)
        {
            return None;
        }
        Some(())
    }
}

// None means the work allowance or the caller's deadline ran out.
// Each completed proof stands on its own, so no rollback is necessary.
fn join(
    result: &mut Classification,
    ontology: &InternalOntology,
    hierarchy: &RoleHierarchy,
    edges: &Requirements,
    position: impl Fn(ConceptId) -> Option<usize>,
    budget: &mut Budget,
) -> Option<()> {
    let mut domains = HashMap::<Role, Vec<usize>>::new();
    // Bound the optional joins on wide hierarchies. Exhaustion leaves
    // the existing hierarchy warning intact and never licenses an edge.
    for ax in &ontology.axioms {
        let (r, target) = match ax {
            Axiom::ObjectPropertyDomain { role, domain } => (*role, *domain),
            Axiom::ObjectPropertyRange { role, range } => (role.flip(), *range),
            _ => continue,
        };
        let Some(domain) = position(target) else {
            continue;
        };
        for sub in hierarchy.signed_sub_roles(r) {
            budget.step()?;
            domains.entry(sub).or_default().push(domain);
            for &(source, _) in edges.get(&sub).into_iter().flatten() {
                budget.step()?;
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
                budget.step()?;
                for &(source, filler) in edges.get(&left).into_iter().flatten() {
                    budget.step()?;
                    let Some(filler) = filler else { continue };
                    if result.unsatisfiable_idxs.contains(&source)
                        || result.unsatisfiable_idxs.contains(&filler)
                    {
                        continue;
                    }
                    'witness: for right in hierarchy.signed_sub_roles(second) {
                        budget.step()?;
                        for &(required, _) in edges.get(&right).into_iter().flatten() {
                            budget.step()?;
                            if filler == required || result.entails(filler, required) {
                                for &domain in targets {
                                    budget.step()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::{ParserConfiguration, ofn::reader::read};
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;

    #[test]
    fn allowance_retains_only_completed_proofs() {
        let text = "Prefix(:=<http://e/>) Ontology(
            SubClassOf(:A ObjectSomeValuesFrom(:r :C))
            SubClassOf(:B ObjectSomeValuesFrom(:r :C))
            ObjectPropertyDomain(:r :D))";
        let (o, _): (SetOntology<RcStr>, _) = read(
            &mut std::io::Cursor::new(text),
            ParserConfiguration::default(),
        )
        .expect("parse");
        let internal = super::super::convert_ontology(&o).expect("convert");
        let mut h = crate::classify(&o).expect("classify");
        let reported = ReportedClasses::collect(&internal);
        let prepared =
            super::super::PreparedOntology::from_internal(internal.clone()).expect("prepare");
        let position = |x| match internal.concepts.get(x) {
            ConceptExpr::Atomic(id) => reported.report_pos(*id),
            _ => None,
        };
        let edges = requirements(&internal, position);
        let domain = h.index["http://e/D"];
        let sources = [h.index["http://e/A"], h.index["http://e/B"]];
        for i in sources {
            h.entailed.remove(i, domain);
        }
        // One role and one of its two requirements fit.
        let mut budget = Budget {
            remaining: 2,
            deadline: None,
        };
        assert!(
            join(
                &mut h,
                &internal,
                &prepared.hierarchy,
                &edges,
                position,
                &mut budget
            )
            .is_none()
        );
        assert_eq!(
            sources
                .into_iter()
                .filter(|&i| h.entails(i, domain))
                .count(),
            1
        );
        assert!(!infer(
            &mut h,
            &internal,
            &reported,
            &prepared.hierarchy,
            Some(Instant::now())
        ));
        assert_eq!(
            sources
                .into_iter()
                .filter(|&i| h.entails(i, domain))
                .count(),
            1
        );
    }
}
