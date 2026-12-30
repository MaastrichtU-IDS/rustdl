//! Repair suggestions: minimal sets of axioms whose removal makes an unwanted
//! entailment `η` no longer hold. Repairs are the minimal hitting sets over all
//! justifications of `η` (Reiter diagnoses). Every reported repair is VERIFIED by
//! removing it and confirming `η` no longer holds — sound even when the
//! justification set is incomplete. A verification that gives up confirms
//! nothing, so its candidate is not reported (#396). Read-only; never mutates the
//! ontology.

use std::collections::BTreeSet;

use horned_owl::model::{Component, DataProperty, Datatype, ForIRI, Literal};
use horned_owl::ontology::set::SetOntology;
use horned_owl::visitor::immutable::{Visit, Walk};

use crate::ReasonError;
use crate::justify::{Entailment, PreparedJustifier, Verdict, entails_reporting, ontology_from};

/// Cap on justifications discovered for repair (independent of the user-facing
/// `max` on repairs). Generous so the hitting sets are computed over as complete a
/// justification set as the fragment allows; on EL/Horn this finds them all.
const REPAIR_JUSTIFICATION_CAP: usize = 100;

/// A single repair: the axioms to remove to break the entailment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repair<A: ForIRI> {
    /// Axioms to remove (sorted, minimal).
    pub remove: Vec<Component<A>>,
    /// Whether what is left, asked for the entailment, has no data range that may need
    /// reasoning by cases (`data_case_split_risk`), which rustdl does not do. If `false`, the
    /// entailment may still hold by such reasoning.
    pub certain: bool,
}

/// The result of a repair query.
// `struct_excessive_bools`: each bool is an independent signal of the public
// result (#429 added the trust flag); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct Repairs<A: ForIRI> {
    /// Whether `η` was entailed at all (`false` → nothing to repair, unless
    /// `incomplete` is also set: then the top-level check gave up, and whether
    /// `η` is entailed is unknown).
    pub entailed: bool,
    /// Verified minimal repairs, smallest first, capped by the user `max`.
    pub repairs: Vec<Repair<A>>,
    /// Whether the repair set is complete (all minimal repairs found) — true iff
    /// the underlying justification set is complete (EL/Horn), no probe gave
    /// up while finding it (#396), and no data range may need reasoning by cases
    /// (`data_case_split_risk`), by which `η` may have more justifications: neither in the
    /// ontology nor after a repair ([`Repair::certain`]).
    pub complete: bool,
    /// Candidate hitting sets discarded because they failed verification (an
    /// unfound justification survived). >0 signals the reported set may be partial.
    pub dropped_unverified: usize,
    /// Candidate hitting sets discarded because their verification GAVE UP
    /// (#396): removing them may or may not break `η`, so they are not reported.
    /// Separate from `dropped_unverified`, which counts a definite failure.
    pub unverified_gave_up: usize,
    /// `true` iff any probe gave up (#396): the top-level check (`entailed` is then
    /// `false`), a justification probe, or a repair verification.
    pub incomplete: bool,
    /// #429: an oracle call answered "not entailed" on a consistency-wedge `Sat`
    /// that no main-tableau run verified: the top-level check (`entailed: false`
    /// then rests on it), a justification probe (a justification, so a repair, may
    /// be non-minimal), or a verification (that repair breaks `η` only if the
    /// wedge is right). A trust decision, not a give-up: separate from `incomplete`, which is
    /// set too where the check for reasoning by cases over data values gave up (#918).
    pub relies_on_trusted_consistency: bool,
    /// #462: an oracle call's deadline-free probe ended in `NoVerdict` (an internal
    /// limit, likely a reasoner bug, #449): the top-level check, a justification probe
    /// or a verification. `incomplete` is set too.
    pub no_verdict: bool,
    /// #510: an oracle call's instance check was cut by the tableau's decision-depth
    /// limit ([`crate::justify::JustifyOutcome::depth_capped`]): the top-level check, a
    /// justification probe or a verification. A larger budget does not recover it.
    /// `incomplete` is set too; as in justify, it is set only where `incomplete` already
    /// is, never a cause of it.
    pub depth_capped: bool,
    /// #917: a data property query stayed open
    /// ([`crate::justify::JustifyOutcome::data_values_undecided`]): the top-level check, a
    /// justification probe or a verification. `incomplete` is set too.
    pub data_values_undecided: bool,
    /// As [`crate::justify::JustifyOutcome::probe_dropped`], for the top-level check, a
    /// justification probe or a verification.
    pub probe_dropped: std::collections::BTreeMap<String, u64>,
}

/// Compute verified minimal repairs for `q` in `onto`.
///
/// Repairing several entailments of the SAME ontology? Prepare once and call
/// [`find_repairs_prepared`] instead — this entry point derives the per-ontology
/// state (axiom split + fragment) on every call.
pub fn find_repairs<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
    max: usize,
) -> Result<Repairs<A>, ReasonError> {
    find_repairs_prepared(&PreparedJustifier::prepare(onto), q, max)
}

/// [`find_repairs`] over prepared per-ontology state, reused across queries.
///
/// Also cheaper for a single query than [`find_repairs`] used to be: the
/// logical-axiom split happened TWICE per call (once inside
/// `find_all_justifications`, once here for repair verification) and is now
/// computed once, by [`PreparedJustifier::prepare`].
///
/// # Errors
/// Propagates [`ReasonError`].
pub fn find_repairs_prepared<A: ForIRI>(
    prepared: &PreparedJustifier<A>,
    q: &Entailment,
    max: usize,
) -> Result<Repairs<A>, ReasonError> {
    // #699: repair verification rebuilds the copied axioms; sized, or refused.
    prepared.on_stack(|| {
        // All justifications (generous internal cap, independent of the repair `max`).
        let outcome = prepared.find_all_reporting(q, REPAIR_JUSTIFICATION_CAP)?;
        let justifications = outcome.justifications;
        let mut trusted = outcome.relies_on_trusted_consistency;
        let mut no_verdict = outcome.no_verdict;
        let mut depth_capped = outcome.depth_capped;
        let mut data_values_undecided = outcome.data_values_undecided;
        let mut probe_dropped = outcome.probe_dropped;
        if justifications.is_empty() {
            return Ok(Repairs {
                entailed: false,
                repairs: Vec::new(),
                // Not known to be complete when the top-level check gave up.
                complete: !outcome.incomplete,
                dropped_unverified: 0,
                unverified_gave_up: 0,
                incomplete: outcome.incomplete,
                relies_on_trusted_consistency: trusted,
                no_verdict,
                depth_capped,
                data_values_undecided,
                probe_dropped,
            });
        }
        // A give-up in the search can hide a justification (a pruned branch), and so
        // a repair: the set is then not known to be complete.
        let mut complete = !outcome.incomplete
            && !prepared.data_case_split_risk
            && justifications.iter().all(|j| j.minimal_guaranteed);
        let mut incomplete = outcome.incomplete;

        // Hitting sets over the justification axiom-sets.
        let j_sets: Vec<BTreeSet<Component<A>>> = justifications
            .iter()
            .map(|j| j.axioms.iter().cloned().collect())
            .collect();
        let mut candidates = minimal_hitting_sets(&j_sets);
        // Smallest repairs first, deterministic.
        candidates.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));

        // Verify each candidate by removing it and re-checking the entailment.
        // #520: the same per-query background the search used (declarations included).
        let fixed = prepared.background_for(q)?;
        let (fixed, logical) = (&*fixed, prepared.logical());
        // Each check runs on a subset of the prepared ontology, so it can inherit
        // the parent's single-query consistency verdict (#401).
        let _consistency = crate::justify::inherited_query_consistency(fixed, logical, q);
        // #369: as in `justify`'s searches.
        let _no_lazy = crate::skip_lazy_query_consistency();
        let mut repairs = Vec::new();
        let mut dropped_unverified = 0usize;
        let mut unverified_gave_up = 0usize;
        let data = mentions_data(logical);
        for h in candidates {
            if repairs.len() >= max {
                // Whether the others are certain is not known.
                complete &= !data;
                break;
            }
            if crate::case_split_limit::stuck() {
                unverified_gave_up += 1;
                incomplete = true;
                continue;
            }
            let kept: Vec<Component<A>> =
                logical.iter().filter(|a| !h.contains(a)).cloned().collect();
            let reduced = ontology_from(fixed, &kept);
            // #918: where no check so far found an inconsistency by reasoning by cases, one
            // that gives up leaves the trusted answer, as in `consistent`: the repair is
            // reported, with `incomplete`. Where one did, it is not verified.
            let check = || {
                if crate::case_split_limit::refuted() {
                    entails_reporting(&reduced, q)
                } else {
                    crate::justify::with_trusted_cases(|| entails_reporting(&reduced, q))
                }
            };
            let ((verdict, verdict_trusted), verdict_cuts) =
                crate::justify::with_oracle_cuts(|| crate::justify::with_oracle_trust(check));
            incomplete |= verdict_cuts.cases;
            trusted |= verdict_trusted;
            no_verdict |= verdict_cuts.no_verdict;
            depth_capped |= verdict_cuts.depth_capped;
            data_values_undecided |= verdict_cuts.data_values || verdict_cuts.cases;
            crate::justify::merge_drops(&mut probe_dropped, &verdict_cuts.probe_dropped);
            match verdict? {
                Verdict::Entailed => {
                    // An unfound justification survives — not a real repair.
                    dropped_unverified += 1;
                    continue;
                }
                Verdict::Unknown => {
                    // The check gave up: nothing shows that removing `h` breaks the
                    // entailment, so it is not a verified repair.
                    unverified_gave_up += 1;
                    incomplete = true;
                    continue;
                }
                Verdict::NotEntailed => {}
            }
            crate::case_split_limit::progress();
            // What is left can have the risk where the whole ontology has not. Without data
            // there is none, and no conversion.
            let certain = !verdict_cuts.case_risk
                && (!data
                    || owl_dl_core::convert::convert_ontology(&reduced)
                        .is_ok_and(|left| !owl_dl_core::convert::data_case_split_risk(&left)));
            complete &= certain;
            repairs.push(Repair {
                remove: h.into_iter().collect(),
                certain,
            });
        }

        Ok(Repairs {
            entailed: true,
            repairs,
            complete,
            dropped_unverified,
            unverified_gave_up,
            incomplete,
            relies_on_trusted_consistency: trusted,
            no_verdict,
            // #510 review: reported only where `incomplete` is set anyway, as in justify.
            depth_capped: depth_capped && incomplete,
            data_values_undecided: data_values_undecided && incomplete,
            probe_dropped: if incomplete {
                probe_dropped
            } else {
                std::collections::BTreeMap::new()
            },
        })
    })
}

/// Whether some axiom speaks of data. A rule may.
fn mentions_data<A: ForIRI>(axioms: &[Component<A>]) -> bool {
    struct Seen(bool);
    impl<A: ForIRI> Visit<A> for Seen {
        fn visit_data_property(&mut self, _: &DataProperty<A>) {
            self.0 = true;
        }
        fn visit_datatype(&mut self, _: &Datatype<A>) {
            self.0 = true;
        }
        fn visit_literal(&mut self, _: &Literal<A>) {
            self.0 = true;
        }
    }
    axioms.iter().any(|axiom| {
        let mut walk = Walk::new(Seen(false));
        walk.component(axiom);
        matches!(axiom, Component::Rule(_)) || walk.into_visit().0
    })
}

/// Enumerate the minimal hitting sets (minimal transversals) over `justifications`:
/// the ⊆-minimal sets that intersect every justification. These are the minimal
/// repairs. Cheap for the small justification sets seen in practice; the
/// dominated-branch prune below bounds the search.
fn minimal_hitting_sets<A: ForIRI>(
    justifications: &[BTreeSet<Component<A>>],
) -> Vec<BTreeSet<Component<A>>> {
    let mut results: Vec<BTreeSet<Component<A>>> = Vec::new();
    if justifications.is_empty() {
        return results;
    }
    let mut seen: std::collections::HashSet<BTreeSet<Component<A>>> =
        std::collections::HashSet::new();
    let mut worklist: Vec<BTreeSet<Component<A>>> = vec![BTreeSet::new()];

    while let Some(h) = worklist.pop() {
        if !seen.insert(h.clone()) {
            continue;
        }
        // Prune: if some known minimal repair is already ⊆ h, h can't be minimal.
        if results.iter().any(|r| r.is_subset(&h)) {
            continue;
        }
        // First justification not hit by h.
        match justifications.iter().find(|j| j.is_disjoint(&h)) {
            None => {
                // h hits all → it is a minimal hitting set (prune above guaranteed
                // no subset already present). Drop any existing superset of h.
                results.retain(|r| !h.is_subset(r));
                results.push(h);
            }
            Some(ju) => {
                for a in ju {
                    let mut next = h.clone();
                    next.insert(a.clone());
                    worklist.push(next);
                }
            }
        }
    }
    results
}

#[cfg(test)]
#[allow(clippy::cloned_ref_to_slice_refs)] // verbatim Task-2 test bodies; single-elem sets
mod mhs_tests {
    use super::*;
    use horned_owl::model::ClassExpression as CE;
    use horned_owl::model::{Build, SubClassOf};

    type Rc = std::rc::Rc<str>;

    // Build a distinct dummy axiom per label so sets compare by content.
    fn ax(b: &Build<Rc>, name: &str) -> Component<Rc> {
        Component::SubClassOf(SubClassOf {
            sub: CE::Class(b.class(format!("urn:{name}sub").as_str())),
            sup: CE::Class(b.class(format!("urn:{name}sup").as_str())),
        })
    }
    fn set(items: &[Component<Rc>]) -> BTreeSet<Component<Rc>> {
        items.iter().cloned().collect()
    }

    // One justification {a, b}: minimal hitting sets are {a} and {b}.
    #[test]
    fn single_justification_each_axiom_is_a_repair() {
        let b = Build::new_rc();
        let (a, c) = (ax(&b, "a"), ax(&b, "b"));
        let js = vec![set(&[a.clone(), c.clone()])];
        let mhs = minimal_hitting_sets(&js);
        let got: BTreeSet<BTreeSet<Component<Rc>>> = mhs.into_iter().collect();
        let want: BTreeSet<BTreeSet<Component<Rc>>> = [set(&[a]), set(&[c])].into_iter().collect();
        assert_eq!(got, want);
    }

    // Two disjoint justifications {a},{b}: the only hitting set is {a,b}.
    #[test]
    fn disjoint_justifications_need_both() {
        let b = Build::new_rc();
        let (a, c) = (ax(&b, "a"), ax(&b, "b"));
        let js = vec![set(&[a.clone()]), set(&[c.clone()])];
        let mhs = minimal_hitting_sets(&js);
        assert_eq!(mhs, vec![set(&[a, c])]);
    }

    // Overlapping {a,b},{a,c}: shared {a} and {b,c} are both minimal transversals;
    // neither is a subset of the other.
    #[test]
    fn overlapping_justifications_share_repair() {
        let b = Build::new_rc();
        let (a, c, d) = (ax(&b, "a"), ax(&b, "b"), ax(&b, "c"));
        let js = vec![set(&[a.clone(), c.clone()]), set(&[a.clone(), d.clone()])];
        let mhs: BTreeSet<BTreeSet<Component<Rc>>> =
            minimal_hitting_sets(&js).into_iter().collect();
        assert!(
            mhs.contains(&set(&[a.clone()])),
            "shared axiom {{a}} must be a repair"
        );
        assert!(
            mhs.contains(&set(&[c, d])),
            "{{b,c}} is also a minimal transversal"
        );
        for x in &mhs {
            for y in &mhs {
                if x != y {
                    assert!(!x.is_subset(y), "no repair may be a superset of another");
                }
            }
        }
    }

    // No justifications → no hitting sets.
    #[test]
    fn empty_justifications_no_repairs() {
        let js: Vec<BTreeSet<Component<Rc>>> = Vec::new();
        assert!(minimal_hitting_sets(&js).is_empty());
    }
}
