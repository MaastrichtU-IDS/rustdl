//! Root/derived unsatisfiability diagnosis: partition the classified
//! unsatisfiable classes into *root* causes and *derived* collateral, using a
//! stingy structural dependency graph (edges only for unsat-forcing positions).
//! Read-only over classification — adds no entailments, so FP=0 is untouched.

use std::collections::{BTreeMap, BTreeSet};

use horned_owl::model::{ClassExpression, Component, ForIRI};
use horned_owl::ontology::set::SetOntology;

use crate::ReasonError;

/// A derived unsatisfiable class and the root cause(s) it depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedClass {
    /// IRI of the derived (collateral) unsatisfiable class.
    pub iri: String,
    /// IRIs of the root class(es) it transitively depends on.
    pub roots: Vec<String>,
}

/// The result of diagnosing an ontology.
// `struct_excessive_bools`: each bool is an independent signal of the public
// result (#429 added the trust flag); they are not states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnosis {
    /// Whether the ontology is consistent. When `false`, `roots`/`derived` are
    /// empty and the caller should justify the inconsistency directly.
    pub consistent: bool,
    /// Root unsatisfiable classes (IRIs), sorted. Empty if consistent and coherent.
    pub roots: Vec<String>,
    /// Derived unsatisfiable classes, each with its root(s), sorted by IRI.
    pub derived: Vec<DerivedClass>,
    /// Every unsatisfiable class (roots ∪ derived), sorted — the conservation set.
    pub all_unsat: Vec<String>,
    /// For each root IRI, the derived classes that depend on it, sorted.
    pub root_derives: BTreeMap<String, Vec<String>>,
    /// `true` iff a reasoner check under the diagnosis gave up (#396): either
    /// `consistency_gave_up` or `unsat_probes_cut > 0`.
    pub incomplete: bool,
    /// The consistency check deciding an all-classes-unsatisfiable ontology gave
    /// up: `consistent: true` is then the sound direction of no verdict, not a
    /// witnessed one, and the partition may describe an inconsistent ontology.
    pub consistency_gave_up: bool,
    /// Classes and class pairs whose probe was cut (the `RUSTDL_MAX_NODES` cap, or see
    /// `invalid_models_undecided`) and so were reported satisfiable without a verdict: classify's
    /// `timed_out_pairs`. Roots and derived classes may be missing.
    pub unsat_probes_cut: usize,
    /// #896: how many of `unsat_probes_cut` are classes or class pairs whose wedge model is
    /// wrong and that the main tableau did not decide within the limits on such retries.
    pub invalid_models_undecided: usize,
    /// #429: `consistent: true` rests on a consistency-wedge `Sat` that no
    /// main-tableau run verified, from the classification underneath or from the
    /// all-classes-unsatisfiable gate's consistency check. When that gate ran and
    /// its check neither trusted the wedge nor gave up, consistency is verified and
    /// this is `false` whatever the classification trusted. A trust decision, not a
    /// give-up: separate from `incomplete`. Never set when `consistent` is `false`.
    pub relies_on_trusted_consistency: bool,
    /// #462: a deadline-free probe under the diagnosis ended in `NoVerdict` (an
    /// internal limit, likely a reasoner bug, #449): an unsat probe of the
    /// classification (also counted in `unsat_probes_cut`) or the consistency check
    /// (also `consistency_gave_up`). `incomplete` is set too.
    pub no_verdict: bool,
    /// #613: verdicts of the classification (or of the all-classes-unsatisfiable
    /// gate's consistency check) that rest on the clause set without #600's
    /// complex-disjointness fallback, because the run with it was cut or skipped: an
    /// unsatisfiable class or an inconsistency only those axioms cause can be
    /// missing. Separate from `incomplete`. See
    /// `ClassificationStats::complex_disjoint_unverified`.
    pub complex_disjoint_unverified: usize,
    /// #752: the unsatisfiable-class list is provably complete. `true` only when the
    /// classification underneath is (`Classification::completeness_guaranteed`: the
    /// pure-EL fragment, nothing cut, dropped or trusted) and nothing under the diagnosis
    /// weakened it: no consistency give-up, no trusted consistency, no complex-disjointness
    /// verdict left unverified and no `Sat` counted in `unencoded_chain_block_sats`. `false`
    /// means an unsatisfiable class may be missing from `roots`/`derived` (never a false
    /// one): the classification trusts the wedge's `Sat`, which is not validated as a model
    /// (#661, #674). **Except on an inconsistent ontology**, where it is `true` (`consistent:
    /// false` is a proof, and there is no list to be incomplete) while `classify --json` reads
    /// `completeness_guaranteed: false`. Separate from `incomplete`, which means only "a check
    /// gave up".
    pub completeness_guaranteed: bool,
    /// #752: the classification's `trusted_sat_refutations` (classes and pairs decided on a
    /// wedge `Sat` without the main tableau; `ClassificationStats::trusted_sat_refutations`).
    /// An exposure count, not a miss count: `completeness_guaranteed` is the signal. 0 on an
    /// inconsistent ontology.
    pub trusted_sat_refutations: usize,
    /// #752 / #712: main-tableau `Sat`s during this diagnosis that rested on a pair block
    /// in a context whose role chains the #671 encoding does not cover (the increase of the
    /// process-wide `unencoded_chain_block_sats()` over the call, so a query running
    /// concurrently on another thread can add to it). Non-zero voids
    /// `completeness_guaranteed`.
    pub unencoded_chain_block_sats: u64,
}

impl Diagnosis {
    /// #752: the ontology is consistent and the unsatisfiable-class list is not
    /// guaranteed complete (`!completeness_guaranteed`), so an unsatisfiable class may be
    /// missing from it. What `rustdl diagnose` and `report` warn on.
    #[must_use]
    pub fn unsat_list_may_be_incomplete(&self) -> bool {
        self.consistent && !self.completeness_guaranteed
    }
}

/// An empty `Diagnosis` for an ontology found inconsistent (caller justifies the
/// inconsistency directly).
fn inconsistent_diagnosis() -> Diagnosis {
    Diagnosis {
        consistent: false,
        roots: Vec::new(),
        derived: Vec::new(),
        all_unsat: Vec::new(),
        root_derives: BTreeMap::new(),
        incomplete: false,
        consistency_gave_up: false,
        unsat_probes_cut: 0,
        invalid_models_undecided: 0,
        relies_on_trusted_consistency: false,
        no_verdict: false,
        complex_disjoint_unverified: 0,
        completeness_guaranteed: true,
        trusted_sat_refutations: 0,
        unencoded_chain_block_sats: 0,
    }
}

/// Diagnose `onto`: consistency, then the root/derived unsatisfiability partition.
///
/// Read-only over classification; never mutates the ontology. On an inconsistent
/// ontology returns `consistent: false` with an empty partition (the caller should
/// justify the inconsistency directly).
///
/// **Consistency verdict tracks `classify`'s view, not the slow main-tableau
/// `is_consistent`.** This is both faster and more faithful: the unsat set and the
/// inconsistency verdict come from the same engine, so `diagnose` always agrees
/// with what `rustdl classify` shows the user. Inconsistency is detected by three
/// cheap, sound signals, in order: (1) the `ABox`-saturation pre-check (catches
/// family-style `ABox` clashes), (2) `classify`'s own `inconsistent` flag (its
/// `abox_check` patterns), and (3) a definitive `is_consistent` tiebreak invoked
/// *only* when every declared class is unsatisfiable — the signature of pure-TBox
/// global inconsistency (`⊤ ⊑ ⊥`), which `classify` reports as "all classes unsat"
/// without flagging. The slow `is_consistent` path therefore never runs on a
/// normal ontology (it is gated behind all-classes-unsat, and is itself fast on
/// the inconsistent inputs that gate triggers on). An ontology that `classify`
/// itself fails to flag inconsistent gets a partition — honest, since `classify`
/// would surface those same classes.
pub fn diagnose<A: ForIRI>(onto: &SetOntology<A>) -> Result<Diagnosis, ReasonError> {
    diagnose_with(onto, |_| ())
}

/// [`diagnose`], and the classification it rests on: one run for a caller that wants both.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_and_diagnose<A: ForIRI>(
    onto: &SetOntology<A>,
) -> Result<(crate::Classification, Diagnosis), ReasonError> {
    let mut classified = None;
    let diagnosis = diagnose_with(onto, |c| classified = Some(c.clone()))?;
    let classified = match classified {
        Some(c) => c,
        // Found inconsistent before classifying.
        None => crate::classify(onto)?,
    };
    Ok((classified, diagnosis))
}

fn diagnose_with<A: ForIRI>(
    onto: &SetOntology<A>,
    classified: impl FnOnce(&crate::Classification),
) -> Result<Diagnosis, ReasonError> {
    let _limit = crate::case_split_limit::search();
    let _one = crate::check_limit::one_check_limit();
    // #699: diagnosis justifies and rebuilds the input's axioms; sized, or refused.
    crate::on_input_stack(owl_dl_core::nesting::nesting_depth(onto), || {
        // #752: the #712 count over this diagnosis (process-wide, read before and after).
        let chain_sats_before = crate::unencoded_chain_block_sats();
        // Single conversion, shared by the pre-check and the classifier.
        let internal = owl_dl_core::convert::convert_ontology(onto)?;

        // (1) Sound ABox-saturation inconsistency pre-check — a consequence-based
        // clash over named individuals is a real inconsistency (catches family-style
        // cases `classify`'s own `abox_check` misses). ABox-free inputs skip it.
        if crate::abox_saturation_enabled()
            && crate::classify::has_abox_axioms(&internal)
            && crate::abox_saturation::saturate_abox_consistency(&internal).clash
        {
            return Ok(inconsistent_diagnosis());
        }

        // Classify via the top-down path (the one that runs `abox_check` and sets the
        // inconsistent flag) on the already-lowered ontology — fast on consistent input.
        let classification = crate::classify::classify_top_down_internal(&internal, None, None)?;
        classified(&classification);

        // (2) `classify`'s own inconsistency verdict (its `abox_check` patterns).
        if classification.stats().inconsistent {
            return Ok(inconsistent_diagnosis());
        }

        let unsat: BTreeSet<String> = classification
            .unsatisfiable_classes()
            .into_iter()
            .map(str::to_string)
            .collect();

        // (3) Pure-TBox global-inconsistency guard. If EVERY declared class is
        // unsatisfiable, the ontology is likely globally inconsistent (`⊤ ⊑ ⊥`), which
        // `classify` does not flag. Get the authoritative verdict from `is_consistent`
        // — sound, and bounded: it is fast on inconsistent inputs (a clash is found
        // quickly), and this gate excludes the consistent ontologies on which
        // `is_consistent` is slow. The rare consistent-but-all-classes-empty ontology
        // correctly falls through to a partition (verdict: consistent).
        let n_declared = classification.classes().len();
        let mut consistency_gave_up = false;
        let mut trusted = classification.stats().relies_on_trusted_consistency;
        let mut no_verdict = classification.stats().no_verdict_pairs > 0;
        let mut cd_unverified = classification.stats().complex_disjoint_unverified;
        if n_declared > 0 && unsat.len() == n_declared {
            // #462: a `NoVerdict` here is a give-up in the sound direction ("consistent").
            let (consistent, stats) = match crate::is_consistent_with_stats(onto) {
                Err(ReasonError::NoVerdict) => {
                    no_verdict = true;
                    (
                        true,
                        crate::QueryStats {
                            incomplete: true,
                            ..crate::QueryStats::default()
                        },
                    )
                }
                r => r?,
            };
            if !consistent {
                return Ok(inconsistent_diagnosis());
            }
            consistency_gave_up = stats.incomplete;
            cd_unverified += stats.complex_disjoint_unverified;
            // #429: this check is the authority here. Unless it gave up, what it rests
            // on replaces what the classification rested on (a verified model clears it).
            if stats.incomplete {
                trusted |= stats.relies_on_trusted_consistency;
            } else {
                trusted = stats.relies_on_trusted_consistency;
            }
        }
        // No deadline here, so a cut pair is a probe that tripped the node cap, or one of a
        // class or pair whose wedge model is wrong, past the limit on those (#896),
        // and was reported satisfiable (#218): an unsatisfiable class may be missing.
        let unsat_probes_cut = classification.stats().timed_out_pairs;
        let invalid_models_undecided =
            (classification.stats().wedge_invalid_undecided).min(unsat_probes_cut);
        // #752: classify's completeness signals, which the unsat list inherits.
        let unencoded_chain_block_sats =
            crate::unencoded_chain_block_sats().saturating_sub(chain_sats_before);
        let completeness_guaranteed = classification.completeness_guaranteed()
            && !consistency_gave_up
            && !trusted
            && cd_unverified == 0
            && unencoded_chain_block_sats == 0;
        let trusted_sat_refutations = classification.stats().trusted_sat_refutations();
        let gave_up = Diagnosis {
            incomplete: consistency_gave_up || unsat_probes_cut > 0,
            consistency_gave_up,
            unsat_probes_cut,
            invalid_models_undecided,
            relies_on_trusted_consistency: trusted,
            no_verdict,
            complex_disjoint_unverified: cd_unverified,
            completeness_guaranteed,
            trusted_sat_refutations,
            unencoded_chain_block_sats,
            ..inconsistent_diagnosis()
        };

        if unsat.is_empty() {
            return Ok(Diagnosis {
                consistent: true,
                roots: Vec::new(),
                derived: Vec::new(),
                all_unsat: Vec::new(),
                root_derives: BTreeMap::new(),
                ..gave_up
            });
        }

        let logical = crate::justify::logical_axioms(onto).1;
        let edges = build_dep_edges(&unsat, &logical);
        Ok(Diagnosis {
            incomplete: gave_up.incomplete,
            consistency_gave_up,
            unsat_probes_cut,
            invalid_models_undecided,
            relies_on_trusted_consistency: trusted,
            no_verdict,
            complex_disjoint_unverified: cd_unverified,
            completeness_guaranteed,
            trusted_sat_refutations,
            unencoded_chain_block_sats,
            ..partition(&unsat, &edges)
        })
    })
}

/// Collect the named classes that occur in *unsat-forcing* positions of `ce`.
///
/// Forcing positions (a `⊥` here forces the whole expression to `⊥`):
/// - a named class at top level (`C ⊑ D`),
/// - every conjunct of an intersection (`C ⊑ D ⊓ …`),
/// - the filler of an existential (`C ⊑ ∃r.D`, since `∃r.⊥ ≡ ⊥`),
/// - recursively, the same inside nested `⊓`/`∃`.
///
/// Every other constructor (`∀`, `⊔`, `¬`, cardinality, `hasValue`, data) is
/// deliberately NOT recursed: its filler being `⊥` does not force the parent
/// `⊥`. Omitting such an edge only ever over-reports roots (safe); including a
/// spurious one would hide a root (the dangerous failure we avoid).
fn unsat_forcing_classes<A: ForIRI>(ce: &ClassExpression<A>, out: &mut BTreeSet<String>) {
    owl_dl_core::nesting::deep(|| {
        use ClassExpression as CE;
        match ce {
            CE::Class(c) => {
                out.insert(c.0.as_ref().to_string());
            }
            CE::ObjectIntersectionOf(cs) => {
                for c in cs {
                    unsat_forcing_classes(c, out);
                }
            }
            CE::ObjectSomeValuesFrom { bce, .. } => {
                unsat_forcing_classes(bce, out);
            }
            // All other constructors are not unsat-forcing — stop.
            _ => {}
        }
    });
}

/// Build the dependency graph over the unsatisfiable set `unsat`.
///
/// `edges[C]` = the set of unsatisfiable classes `D ≠ C` such that `C`'s
/// unsatisfiability is *forced* by `D`'s (an edge `C → D`). Only `SubClassOf`
/// (named-class LHS) and `EquivalentClasses` axioms contribute; only targets in
/// `unsat` are kept; self-edges are dropped.
fn build_dep_edges<A: ForIRI>(
    unsat: &BTreeSet<String>,
    logical: &[Component<A>],
) -> BTreeMap<String, BTreeSet<String>> {
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let mut add = |src: &str, targets: BTreeSet<String>| {
        if !unsat.contains(src) {
            return;
        }
        for t in targets {
            if t != src && unsat.contains(&t) {
                edges.entry(src.to_string()).or_default().insert(t);
            }
        }
    };

    for c in logical {
        match c {
            Component::SubClassOf(a) => {
                if let ClassExpression::Class(sub) = &a.sub {
                    let mut forced = BTreeSet::new();
                    unsat_forcing_classes(&a.sup, &mut forced);
                    add(sub.0.as_ref(), forced);
                }
            }
            Component::EquivalentClasses(a) => {
                // Each named-class member C ⊑ every other member: edges from C to
                // the forcing classes of every other member.
                for (i, member) in a.0.iter().enumerate() {
                    let ClassExpression::Class(c) = member else {
                        continue;
                    };
                    let mut forced = BTreeSet::new();
                    for (j, other) in a.0.iter().enumerate() {
                        if i != j {
                            unsat_forcing_classes(other, &mut forced);
                        }
                    }
                    add(c.0.as_ref(), forced);
                }
            }
            _ => {}
        }
    }

    edges
}

/// Forward-reachable set of `start` (including `start`) over `edges`.
fn reachable(start: &str, edges: &BTreeMap<String, BTreeSet<String>>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![start.to_string()];
    while let Some(n) = stack.pop() {
        if seen.insert(n.clone())
            && let Some(succ) = edges.get(&n)
        {
            for s in succ {
                if !seen.contains(s) {
                    stack.push(s.clone());
                }
            }
        }
    }
    seen
}

/// Partition `unsat` into roots and derived using the dependency `edges`.
///
/// A class `C` is a **root** iff every node reachable from `C` reaches `C` back
/// (i.e. `C`'s reachable set is contained in its strongly-connected component —
/// `C` is a sink-SCC member, depending on nothing strictly more root). Cycle
/// members with no outside dependency are therefore all roots.
fn partition(unsat: &BTreeSet<String>, edges: &BTreeMap<String, BTreeSet<String>>) -> Diagnosis {
    // Precompute forward reachability for every unsat node.
    let reach: BTreeMap<String, BTreeSet<String>> = unsat
        .iter()
        .map(|c| (c.clone(), reachable(c, edges)))
        .collect();

    let is_root = |c: &str| -> bool {
        let rc = &reach[c];
        rc.iter().all(|d| reach[d].contains(c))
    };

    let mut roots: Vec<String> = Vec::new();
    let mut derived: Vec<DerivedClass> = Vec::new();

    for c in unsat {
        if is_root(c) {
            roots.push(c.clone());
        } else {
            // Roots this derived class depends on = reachable roots (excluding self).
            let mut dr: Vec<String> = reach[c]
                .iter()
                .filter(|d| d.as_str() != c.as_str() && is_root(d))
                .cloned()
                .collect();
            dr.sort();
            derived.push(DerivedClass {
                iri: c.clone(),
                roots: dr,
            });
        }
    }

    roots.sort();
    derived.sort_by(|a, b| a.iri.cmp(&b.iri));

    // Invert: for each root, the derived classes that reach it.
    let mut root_derives: BTreeMap<String, Vec<String>> =
        roots.iter().map(|r| (r.clone(), Vec::new())).collect();
    for d in &derived {
        for r in &d.roots {
            root_derives
                .entry(r.clone())
                .or_default()
                .push(d.iri.clone());
        }
    }
    for v in root_derives.values_mut() {
        v.sort();
    }

    let all_unsat: Vec<String> = unsat.iter().cloned().collect();

    Diagnosis {
        consistent: true,
        roots,
        derived,
        all_unsat,
        root_derives,
        incomplete: false,
        consistency_gave_up: false,
        unsat_probes_cut: 0,
        invalid_models_undecided: 0,
        relies_on_trusted_consistency: false,
        no_verdict: false,
        complex_disjoint_unverified: 0,
        completeness_guaranteed: true,
        trusted_sat_refutations: 0,
        unencoded_chain_block_sats: 0,
    }
}

#[cfg(test)]
mod edge_tests {
    use super::*;
    use horned_owl::model::Build;
    use horned_owl::model::MutableOntology;
    use horned_owl::ontology::set::SetOntology;

    type B = Build<std::rc::Rc<str>>;

    fn b() -> B {
        Build::new_rc()
    }

    fn class(b: &B, iri: &str) -> ClassExpression<std::rc::Rc<str>> {
        ClassExpression::Class(b.class(iri))
    }

    // C SubClassOf D  (told subsumption) → edge C->D
    #[test]
    fn told_subsumption_is_edge() {
        let b = b();
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup: class(&b, "urn:D"),
        });
        let unsat: BTreeSet<String> = ["urn:C", "urn:D"].iter().map(ToString::to_string).collect();
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), Some(&set(&["urn:D"])));
    }

    // C SubClassOf exists r.D → edge C->D
    #[test]
    fn existential_filler_is_edge() {
        let b = b();
        let sup = ClassExpression::ObjectSomeValuesFrom {
            ope: b.object_property("urn:r").into(),
            bce: Box::new(class(&b, "urn:D")),
        };
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup,
        });
        let unsat = set(&["urn:C", "urn:D"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), Some(&set(&["urn:D"])));
    }

    // C SubClassOf (D and E) → edges C->D, C->E (both unsat)
    #[test]
    fn conjunct_is_edge() {
        let b = b();
        let sup =
            ClassExpression::ObjectIntersectionOf(vec![class(&b, "urn:D"), class(&b, "urn:E")]);
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup,
        });
        let unsat = set(&["urn:C", "urn:D", "urn:E"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), Some(&set(&["urn:D", "urn:E"])));
    }

    // NEGATIVE: C SubClassOf forall r.D → NO edge (∀ does not force C unsat)
    #[test]
    fn forall_is_not_edge() {
        let b = b();
        let sup = ClassExpression::ObjectAllValuesFrom {
            ope: b.object_property("urn:r").into(),
            bce: Box::new(class(&b, "urn:D")),
        };
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup,
        });
        let unsat = set(&["urn:C", "urn:D"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), None);
    }

    // NEGATIVE: DisjointClasses(C, D) → NO edge
    #[test]
    fn disjoint_is_not_edge() {
        let b = b();
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::DisjointClasses(vec![
            class(&b, "urn:C"),
            class(&b, "urn:D"),
        ]));
        let unsat = set(&["urn:C", "urn:D"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert!(edges.is_empty());
    }

    // NEGATIVE: target D not unsat → NO edge (only edges to unsat classes count)
    #[test]
    fn edge_target_must_be_unsat() {
        let b = b();
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup: class(&b, "urn:D"),
        });
        let unsat = set(&["urn:C"]); // D is satisfiable
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert!(!edges.contains_key("urn:C"));
    }

    // NEGATIVE: self-edge suppressed (C SubClassOf (C and D))
    #[test]
    fn self_edge_suppressed() {
        let b = b();
        let sup =
            ClassExpression::ObjectIntersectionOf(vec![class(&b, "urn:C"), class(&b, "urn:D")]);
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::SubClassOf {
            sub: class(&b, "urn:C"),
            sup,
        });
        let unsat = set(&["urn:C", "urn:D"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), Some(&set(&["urn:D"]))); // C->C dropped
    }

    // EquivalentClasses(C, D) where both unsat → edge C->D and D->C
    #[test]
    fn equivalent_classes_both_directions() {
        let b = b();
        let mut o = SetOntology::new();
        o.insert(horned_owl::model::EquivalentClasses(vec![
            class(&b, "urn:C"),
            class(&b, "urn:D"),
        ]));
        let unsat = set(&["urn:C", "urn:D"]);
        let edges = build_dep_edges(&unsat, &logical(&o));
        assert_eq!(edges.get("urn:C"), Some(&set(&["urn:D"])));
        assert_eq!(edges.get("urn:D"), Some(&set(&["urn:C"])));
    }

    // helpers
    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(ToString::to_string).collect()
    }
    fn logical(o: &SetOntology<std::rc::Rc<str>>) -> Vec<Component<std::rc::Rc<str>>> {
        crate::justify::logical_axioms(o).1
    }
}

#[cfg(test)]
mod partition_tests {
    use super::*;

    fn edges(pairs: &[(&str, &[&str])]) -> BTreeMap<String, BTreeSet<String>> {
        pairs
            .iter()
            .map(|(s, ts)| (s.to_string(), ts.iter().map(ToString::to_string).collect()))
            .collect()
    }
    fn unsat(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(ToString::to_string).collect()
    }

    // Chain C->D->E: E is the only root; C,D derived ⇐ E.
    #[test]
    fn chain_has_single_root() {
        let u = unsat(&["C", "D", "E"]);
        let g = edges(&[("C", &["D"]), ("D", &["E"])]);
        let p = partition(&u, &g);
        assert_eq!(p.roots, vec!["E".to_string()]);
        let derived: BTreeMap<_, _> = p
            .derived
            .iter()
            .map(|d| (d.iri.clone(), d.roots.clone()))
            .collect();
        assert_eq!(derived["C"], vec!["E".to_string()]);
        assert_eq!(derived["D"], vec!["E".to_string()]);
    }

    // Independent roots: A and B both depend on nobody.
    #[test]
    fn independent_roots() {
        let u = unsat(&["A", "B"]);
        let g = edges(&[]);
        let p = partition(&u, &g);
        assert_eq!(p.roots, vec!["A".to_string(), "B".to_string()]);
        assert!(p.derived.is_empty());
    }

    // Cycle C<->D with no outside edge: both are co-roots.
    #[test]
    fn cycle_members_are_co_roots() {
        let u = unsat(&["C", "D"]);
        let g = edges(&[("C", &["D"]), ("D", &["C"])]);
        let p = partition(&u, &g);
        assert_eq!(p.roots, vec!["C".to_string(), "D".to_string()]);
        assert!(p.derived.is_empty());
    }

    // Cycle C<->D that both depend on root E: C,D derived ⇐ E; E root.
    #[test]
    fn cycle_depending_on_root() {
        let u = unsat(&["C", "D", "E"]);
        let g = edges(&[("C", &["D", "E"]), ("D", &["C"])]);
        let p = partition(&u, &g);
        assert_eq!(p.roots, vec!["E".to_string()]);
        let iris: Vec<String> = p.derived.iter().map(|d| d.iri.clone()).collect();
        assert_eq!(iris, vec!["C".to_string(), "D".to_string()]);
    }

    // Conservation: roots ∪ derived == all_unsat, always.
    #[test]
    fn conservation_holds() {
        let u = unsat(&["A", "B", "C", "D"]);
        let g = edges(&[("A", &["B"]), ("C", &["D"])]);
        let p = partition(&u, &g);
        let mut union: BTreeSet<String> = p.roots.iter().cloned().collect();
        union.extend(p.derived.iter().map(|d| d.iri.clone()));
        assert_eq!(union, u);
    }

    // root_derives: root B is depended on by A.
    #[test]
    fn root_derives_populated() {
        let u = unsat(&["A", "B"]);
        let g = edges(&[("A", &["B"])]);
        let p = partition(&u, &g);
        assert_eq!(p.root_derives.get("B"), Some(&vec!["A".to_string()]));
    }
}
