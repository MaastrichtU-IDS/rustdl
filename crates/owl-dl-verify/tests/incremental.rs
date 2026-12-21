//! Tests for `VerifiedModel::still_holds_after` (Task 11): checking an
//! ontology EDIT against an already-verified model, instead of re-running
//! the reasoner.

use owl_dl_core::{Axiom, InternalOntology, Role, RoleId, SubRolePath};
use owl_dl_verify::{Bounds, Interpretation, UnresolvedReason, Verdict, verify};

mod common;

const SUBCLASS_FIXTURE: &str = r"Prefix(:=<http://ex.org/>)
Ontology(<http://ex.org/sc>
Declaration(Class(:A)) Declaration(Class(:B))
SubClassOf(:A :B)
)
";

// A and B are deliberately UNRELATED: no axiom connects them, so the model
// built from this fixture has no reason to place B in A's label.
const INDEPENDENT_CLASSES_FIXTURE: &str = r"Prefix(:=<http://ex.org/>)
Ontology(<http://ex.org/indep>
Declaration(Class(:A)) Declaration(Class(:B))
)
";

const ROLE_ONLY_FIXTURE: &str = r"Prefix(:=<http://ex.org/>)
Ontology(<http://ex.org/role>
Declaration(ObjectProperty(:p))
)
";

// p and q are two INDEPENDENT roles; C's only existential is under p, so the
// model carries a p-edge with no matching q-edge — the shape needed to make
// an added `SubObjectPropertyOf(p, q)` a GENUINE (non-vacuous) check.
const TWO_ROLES_FIXTURE: &str = r"Prefix(:=<http://ex.org/>)
Ontology(<http://ex.org/tworoles>
Declaration(Class(:C)) Declaration(Class(:E))
Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))
SubClassOf(:C ObjectSomeValuesFrom(:p :E))
)
";

/// Builds and verifies `internal`, asserting the run is a clean `Verified`
/// (no build reasons, no violations, no unresolved forms) so that whatever
/// `still_holds_after` reports afterward is attributable to the ADDED axiom,
/// not to a pre-existing gap in the base model.
fn verified_model(internal: &InternalOntology) -> (owl_dl_verify::VerifiedModel, usize) {
    let (m, build_reasons) =
        owl_dl_verify::build_model(internal, &Bounds::default()).expect("builds");
    assert!(build_reasons.is_empty(), "{build_reasons:?}");
    let domain_size = m.domain_size();
    let (verdict, model_out) = verify(m, internal, None);
    assert!(
        matches!(verdict, Verdict::Verified { .. }),
        "base ontology must verify cleanly: {verdict:?}"
    );
    (
        model_out.expect("a clean, unmodified build must yield a certificate after verification"),
        domain_size,
    )
}

// #363 / #777. A retained witness can justify reusing an answer while the
// edit itself still has to be replayed on the next fresh classification.
#[test]
fn unchanged_hierarchy_edit_matters_after_a_later_addition() {
    const NAMES: [&str; 3] = ["http://ex.org/A", "http://ex.org/B", "http://ex.org/C"];
    const FIRST: &str = "SubClassOf(ObjectIntersectionOf(:A :B) :C)";
    const SECOND: &str = "SubClassOf(:A :B)";

    fn snapshot(edits: &str) -> InternalOntology {
        common::load(&format!(
            "Prefix(:=<http://ex.org/>)
Ontology(
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
{edits}
)"
        ))
    }

    // Compare every named pair by IRI across independently interned snapshots.
    fn hierarchy(ontology: &InternalOntology) -> [[bool; 3]; 3] {
        let result = owl_dl_reasoner::classify_internal(ontology).expect("classify");
        assert!(result.completeness_guaranteed());
        assert!(result.undecided_pairs().is_empty());
        assert!(result.unsatisfiable_classes().is_empty());
        NAMES.map(|sub| NAMES.map(|sup| result.is_subclass(sub, sup)))
    }

    let mut retained = snapshot("");
    let base = hierarchy(&retained);
    let (model, _) = verified_model(&retained);
    let [a, b, c] = NAMES.map(|iri| {
        let id = retained.vocabulary.class_id(iri).expect("declared");
        retained.concepts.atomic(id)
    });

    // No original element belongs to both A and B.
    let first = Axiom::SubClassOf {
        sub: retained.concepts.and([a, b]),
        sup: c,
    };
    let verdict = model.still_holds_after(&retained.concepts, std::slice::from_ref(&first), None);
    assert!(
        matches!(
            verdict,
            Verdict::Verified {
                axioms_checked: 1,
                ..
            }
        ),
        "{verdict:?}"
    );
    retained.axioms.push(first);
    assert_eq!(base, hierarchy(&snapshot(FIRST)));

    // The old witness fails. Only fresh reasoning determines the new answers.
    let second = Axiom::SubClassOf { sub: a, sup: b };
    let verdict = model.still_holds_after(&retained.concepts, std::slice::from_ref(&second), None);
    assert!(matches!(verdict, Verdict::Violated { .. }), "{verdict:?}");
    retained.axioms.push(second);
    let fresh = hierarchy(&snapshot(&format!("{FIRST}\n{SECOND}")));
    assert_eq!(hierarchy(&retained), fresh);
    assert!(fresh[0][1] && fresh[0][2], "A must now imply both B and C");
    assert!(
        !hierarchy(&snapshot(SECOND))[0][2],
        "dropping the first addition loses A ⊑ C"
    );
}

#[test]
fn delta_that_holds_in_the_model_is_verified() {
    let mut internal = common::load(SUBCLASS_FIXTURE);
    let (vm, domain_size) = verified_model(&internal);

    let a = internal.vocabulary.class_id("http://ex.org/A").expect("A");
    let b = internal.vocabulary.class_id("http://ex.org/B").expect("B");
    let a_expr = internal.concepts.atomic(a);
    let b_expr = internal.concepts.atomic(b);
    // Re-asserting the very axiom the base ontology already carries: it
    // already holds in this model, so the edit must verify.
    let added = vec![Axiom::SubClassOf {
        sub: a_expr,
        sup: b_expr,
    }];

    match vm.still_holds_after(&internal.concepts, &added, None) {
        Verdict::Verified {
            axioms_checked,
            domain_size: reported_domain,
        } => {
            assert_eq!(axioms_checked, 1);
            assert_eq!(reported_domain, domain_size);
        }
        other => panic!("a delta that holds must verify: {other:?}"),
    }
}

#[test]
fn delta_that_genuinely_changes_the_classification_is_violated() {
    // WITHOUT this test, a `still_holds_after` that returns `Verified`
    // unconditionally passes every other test in this file.
    let mut internal = common::load(INDEPENDENT_CLASSES_FIXTURE);
    let (vm, _) = verified_model(&internal);

    let a = internal.vocabulary.class_id("http://ex.org/A").expect("A");
    let b = internal.vocabulary.class_id("http://ex.org/B").expect("B");
    let a_expr = internal.concepts.atomic(a);
    let b_expr = internal.concepts.atomic(b);
    // A and B are unrelated in the base model: this genuinely changes what
    // the classification would say, and must be caught.
    let added = vec![Axiom::SubClassOf {
        sub: a_expr,
        sup: b_expr,
    }];

    match vm.still_holds_after(&internal.concepts, &added, None) {
        Verdict::Violated { violations, .. } => {
            assert_eq!(violations.len(), 1);
            assert_eq!(violations[0].axiom_index, 0);
        }
        other => panic!("a delta that changes the classification must be Violated: {other:?}"),
    }
}

#[test]
fn delta_with_an_unhandled_form_is_unresolved_never_verified() {
    let internal = common::load(ROLE_ONLY_FIXTURE);
    let (vm, _) = verified_model(&internal);

    let p = internal.vocabulary.role_id("http://ex.org/p").expect("p");
    // FunctionalRole has no evaluator at all (eval.rs's doc: 12 variants with
    // no evaluator planned) — must never be silently accepted as holding.
    let added = vec![Axiom::FunctionalRole(Role::named(p))];

    match vm.still_holds_after(&internal.concepts, &added, None) {
        Verdict::Unresolved { reasons, .. } => {
            assert!(
                reasons.contains(&UnresolvedReason::UnhandledAxiom {
                    axiom_index: 0,
                    variant: "FunctionalRole",
                }),
                "{reasons:?}"
            );
        }
        other @ Verdict::Verified { .. } => {
            panic!("an unhandled axiom form must never read as Verified: {other:?}")
        }
        other => panic!("expected Unresolved: {other:?}"),
    }
}

#[test]
fn delta_naming_a_fresh_role_does_not_panic() {
    // RoleHierarchy::{super,sub}_roles panic out of range, and "the edit
    // introduces a role" is the normal case for this API — `hierarchy_sub_
    // roles` (model.rs) is what must guard this, so pin the guard here
    // rather than trusting it stays correct under refactoring.
    let internal = common::load(ROLE_ONLY_FIXTURE);
    let (vm, domain_size) = verified_model(&internal);

    let p = internal.vocabulary.role_id("http://ex.org/p").expect("p");
    let num_roles = u32::try_from(internal.vocabulary.num_roles()).expect("small role count");
    let fresh_role = RoleId::new(num_roles + 41);
    let added = vec![Axiom::SubObjectPropertyOf {
        sub: SubRolePath::Role(Role::named(fresh_role)),
        sup: Role::named(p),
    }];

    // Must not panic. A role with no edges in the (unaugmented) hierarchy
    // reads as an empty extension, so this holds vacuously.
    match vm.still_holds_after(&internal.concepts, &added, None) {
        Verdict::Verified {
            axioms_checked,
            domain_size: reported_domain,
        } => {
            assert_eq!(axioms_checked, 1);
            assert_eq!(reported_domain, domain_size);
        }
        other => panic!("a fresh role with no edges must hold vacuously: {other:?}"),
    }
}

#[test]
fn empty_delta_is_verified() {
    let internal = common::load(SUBCLASS_FIXTURE);
    let (vm, domain_size) = verified_model(&internal);

    match vm.still_holds_after(&internal.concepts, &[], None) {
        Verdict::Verified {
            axioms_checked,
            domain_size: reported_domain,
        } => {
            assert_eq!(axioms_checked, 0);
            assert_eq!(reported_domain, domain_size);
        }
        other => panic!("an empty delta must verify: {other:?}"),
    }
}

#[test]
fn added_subobjectpropertyof_the_old_model_does_not_satisfy_is_violated() {
    // `eval::check_axiom`'s doc argues `SubObjectPropertyOf(Role)` is true by
    // construction when checking a FRESHLY BUILT model against its own
    // ontology — because `build_role_hierarchy` already folded the axiom
    // under test into the very hierarchy the check reads back. That argument
    // does not apply here: `still_holds_after` checks the ADDED axiom
    // against the EXISTING, unchanged hierarchy, which has never heard of
    // `p ⊑ q`. This is the sharpest evidence the incremental path does real
    // (non-vacuous) work, not just replay a foregone conclusion.
    let internal = common::load(TWO_ROLES_FIXTURE);
    let (vm, _) = verified_model(&internal);

    let p = internal.vocabulary.role_id("http://ex.org/p").expect("p");
    let q = internal.vocabulary.role_id("http://ex.org/q").expect("q");
    let added = vec![Axiom::SubObjectPropertyOf {
        sub: SubRolePath::Role(Role::named(p)),
        sup: Role::named(q),
    }];

    match vm.still_holds_after(&internal.concepts, &added, None) {
        Verdict::Violated { violations, .. } => {
            assert_eq!(violations.len(), 1);
        }
        other => panic!(
            "the old model has a p-edge with no matching q-edge, so the \
             added p ⊑ q must be Violated: {other:?}"
        ),
    }
}

#[test]
fn incomplete_build_cannot_certify_reuse() {
    let internal = common::load(
        r"Prefix(:=<http://ex.org/>)
Ontology(
Declaration(Class(:A))
Declaration(ObjectProperty(:p))
SubClassOf(:A ObjectSomeValuesFrom(:p ObjectSomeValuesFrom(:p :A)))
)",
    );
    // One round creates the nested witness and satisfies the axiom, but
    // the builder needs another round to establish convergence.
    let _ = verified_model(&internal);
    let bounds = Bounds {
        max_rounds: 1,
        ..Bounds::default()
    };
    let (model, reasons) = owl_dl_verify::build_model(&internal, &bounds).expect("builds");
    assert!(
        matches!(
            reasons.as_slice(),
            [UnresolvedReason::BoundTripped {
                bound: "max_rounds",
                ..
            }]
        ),
        "{reasons:?}"
    );
    let (verdict, reusable) = verify(model, &internal, None);
    assert!(
        reusable.is_none(),
        "issued a certificate despite {reasons:?}"
    );
    assert!(
        matches!(&verdict, Verdict::Unresolved { reasons: actual, .. } if actual == &reasons),
        "{verdict:?}"
    );
}
