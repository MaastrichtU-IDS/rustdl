//! Negatives-first soundness canary for tautology-skip (`RUSTDL_TAUTOLOGY_SKIP`).
//! The mechanism skips a binary disjunction `a ⊔ ¬a` (complement pair `b ≡ ¬a`)
//! as vacuously satisfied. It is sound ONLY for genuine complement pairs; the
//! MISSED guard verifies a NON-complement binary disjunction is NOT skipped (else
//! a real obligation is dropped → false Sat → missed subsumption/unsat).
//! Process-isolated env via a dedicated test binary.
//!
//! #666: the skip is OFF by default because it loses answers (see
//! `tautology_skip_enabled`). The `default_classify_*` tests below are its negatives-first
//! canaries: they fail if the default goes back on. The control shows a complement pair
//! the skip does not affect.
#![allow(unsafe_code, clippy::unwrap_used, clippy::default_trait_access)]

use std::sync::Mutex;

static ENV_LOCK: Mutex<()> = Mutex::new(());

fn sat_is_unsat(src: &str, class_iri: &str) -> bool {
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: serialized by ENV_LOCK; dedicated test binary.
    unsafe {
        std::env::set_var("RUSTDL_TAUTOLOGY_SKIP", "1");
        std::env::set_var("RUSTDL_ADAPTIVE_BUDGET", "0");
    }
    let (ont, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut std::io::Cursor::new(src.as_bytes().to_vec()),
        Default::default(),
    )
    .unwrap();
    let out = owl_dl_reasoner::sat_class_probe(
        &ont,
        class_iri,
        64,
        Some(std::time::Duration::from_secs(5)),
    )
    .expect("probe ok")
    .expect("class resolves");
    matches!(out.0, owl_dl_tableau::hyper::HyperResult::Unsat)
}

/// MISSED GUARD (soundness): `X ≡ A ⊔ B` where A,B are NOT a complement pair, and
/// both A and B are unsatisfiable (`Z ⊓ ¬Z`). X must be UNSAT — the `A ⊔ B`
/// disjunction is a REAL obligation that must be explored (both disjuncts clash),
/// NOT skipped. If tautology-skip wrongly skipped it, X would be SAT (missed unsat).
#[test]
fn tautology_skip_does_not_skip_non_complement_disjunction() {
    let src = "Prefix(:=<http://t/>)\n\
Ontology(<http://t/o>\n\
    Declaration(Class(:X)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:Z))\n\
    SubClassOf(:A :Z) SubClassOf(:A ObjectComplementOf(:Z))\n\
    SubClassOf(:B :Z) SubClassOf(:B ObjectComplementOf(:Z))\n\
    EquivalentClasses(:X ObjectUnionOf(:A :B))\n\
)\n";
    assert!(
        sat_is_unsat(src, "http://t/X"),
        "X ≡ A⊔B with A,B both unsat (non-complement) must be UNSAT — \
         tautology-skip must NOT skip a real disjunction (MISSED guard)"
    );
}

/// POSITIVE (verdict-preserving): `NotA ≡ ¬A`, `C ≡ Foo ⊓ (A ⊔ NotA)`. The
/// `A ⊔ ¬A` disjunction IS a complement pair (skipped), but it is a tautology, so
/// C remains satisfiable (Foo is). Confirms skipping a genuine tautology does not
/// break a satisfiable class.
#[test]
fn tautology_skip_preserves_sat_of_tautology_class() {
    let src = "Prefix(:=<http://t/>)\n\
Ontology(<http://t/o>\n\
    Declaration(Class(:C)) Declaration(Class(:A)) Declaration(Class(:NotA)) Declaration(Class(:Foo))\n\
    EquivalentClasses(:NotA ObjectComplementOf(:A))\n\
    EquivalentClasses(:C ObjectIntersectionOf(:Foo ObjectUnionOf(:A :NotA)))\n\
)\n";
    assert!(
        !sat_is_unsat(src, "http://t/C"),
        "C ≡ Foo ⊓ (A ⊔ ¬A): the tautology is skipped but C stays SAT (Foo satisfiable)"
    );
}

/// Classify `src` with `RUSTDL_TAUTOLOGY_SKIP` unset (the default) or set to `skip`.
fn classify_with_skip(src: &str, skip: Option<&str>) -> owl_dl_reasoner::Classification {
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: serialized by ENV_LOCK; dedicated test binary.
    unsafe {
        match skip {
            Some(v) => std::env::set_var("RUSTDL_TAUTOLOGY_SKIP", v),
            None => std::env::remove_var("RUSTDL_TAUTOLOGY_SKIP"),
        }
    }
    let (ont, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut std::io::Cursor::new(src.as_bytes().to_vec()),
        Default::default(),
    )
    .unwrap();
    let c = owl_dl_reasoner::classify(&ont).expect("classify");
    // SAFETY: as above.
    unsafe { std::env::remove_var("RUSTDL_TAUTOLOGY_SKIP") };
    c
}

/// #666 (the reported file, reduced to its signature): `Tangible ≡ ¬Intangible`, both
/// below `Thing`, so every class is below `Thing`. The skip dropped `⊤ → Tangible ∨
/// Intangible`, the only clause saying so, and classify refuted `CP ⊑ Thing` on the
/// wedge's model. Fails with the skip on by default.
#[test]
fn default_classify_keeps_the_complement_covering_666() {
    let src = "Prefix(:=<http://t/>)\n\
Ontology(<http://t/o>\n\
    Declaration(Class(:CP)) Declaration(Class(:Intangible)) Declaration(Class(:Tangible))\n\
    Declaration(Class(:Temporal)) Declaration(Class(:Thing))\n\
    SubClassOf(:Intangible :Thing)\n\
    EquivalentClasses(:Tangible ObjectComplementOf(:Intangible))\n\
    SubClassOf(:Tangible :Temporal)\n\
    SubClassOf(:Temporal :Thing)\n\
)\n";
    let c = classify_with_skip(src, None);
    assert!(
        c.is_subclass("http://t/CP", "http://t/Thing"),
        "#666: CP ⊑ Thing is entailed (every element is Tangible or Intangible)"
    );
}

/// Fable's `t2`: one disjunct (`B`) has no consequence of its own, yet the skip still
/// loses `X ⊑ B`: `X ⊑ ¬Z ⊑ ¬A ≡ B`, and classify reads the model in which `X`'s node
/// carries neither `A` nor `B`. Fails with the skip on by default.
#[test]
fn default_classify_keeps_x_below_the_complement_t2() {
    let src = "Prefix(:=<http://t/>)\n\
Ontology(<http://t/o>\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:X)) Declaration(Class(:Z))\n\
    EquivalentClasses(:B ObjectComplementOf(:A))\n\
    SubClassOf(:A :Z)\n\
    SubClassOf(:X ObjectComplementOf(:Z))\n\
)\n";
    let c = classify_with_skip(src, None);
    assert!(
        c.is_subclass("http://t/X", "http://t/B"),
        "t2: X ⊑ ¬Z ⊑ ¬A ≡ B is entailed"
    );
}

/// Control: a complement pair no answer depends on through exhaustiveness. The skip is
/// harmless here, so classify gives the same, correct hierarchy with it on and off.
#[test]
fn complement_pair_without_a_covering_consequence_is_unaffected() {
    let src = "Prefix(:=<http://t/>)\n\
Ontology(<http://t/o>\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
    EquivalentClasses(:B ObjectComplementOf(:A))\n\
    SubClassOf(:C :A)\n\
    SubClassOf(:D :B)\n\
)\n";
    for skip in [None, Some("1")] {
        let c = classify_with_skip(src, skip);
        assert!(
            c.is_subclass("http://t/C", "http://t/A"),
            "C ⊑ A ({skip:?})"
        );
        assert!(
            c.is_subclass("http://t/D", "http://t/B"),
            "D ⊑ B ({skip:?})"
        );
        assert!(
            !c.is_subclass("http://t/C", "http://t/B"),
            "C ⋢ B ({skip:?})"
        );
        assert!(
            !c.is_subclass("http://t/D", "http://t/A"),
            "D ⋢ A ({skip:?})"
        );
    }
}
