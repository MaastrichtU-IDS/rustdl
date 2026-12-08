//! #686: the wedge's #376 nominal-witness guard follows the SHOIQ NN-rule cascade to
//! a fixpoint. It stopped at 4 steps, so a node 5 or more generated steps up a chain
//! into a nominal under an inverse `≤` could block a copy of itself, and the merges
//! the chain forces never reached the blocked node.
//!
//! The shape (10 axioms, `chain6`): `a` needs two `w`-successors in `R`; each `R`
//! starts a `t`-chain of `K`s into `{o}`; `t` is inverse-functional, so the two
//! chains merge from `o` upwards and the two `R`s merge, against `≥2`. The wedge
//! blocked the second `R` by the first, and `consistent` said consistent
//! (`relies_on_trusted_consistency` only). Chains of up to 5 `K`s were already right.
//!
//! Every verdict is HermiT's (`InconsistentOntologyException` on the inconsistent
//! files). `g237_min` and `g1066_min` are ddmin reductions of two of the 22 fuzz
//! seeds (profile `g`) that #686 lists; `g1256` is a whole fuzz seed.
//!
//! Run: `cargo test -p owl-dl-reasoner --test wedge_nn_cascade_fixpoint`

#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

fn onto(src: &str) -> SetOntology<RcStr> {
    let mut reader = Cursor::new(src.to_string());
    read_ofn(&mut reader, ParserConfiguration::default())
        .expect("parse")
        .0
}

fn consistent(src: &str) -> bool {
    owl_dl_reasoner::is_consistent(&onto(src)).unwrap()
}

/// The consistent controls (`≥1` in place of `≥2`): the false-positive side.
#[test]
fn the_controls_stay_consistent() {
    for (name, src) in [
        (
            "chain6_ctl",
            include_str!("fixtures/issue686/chain6_ctl.ofn"),
        ),
        (
            "chain40_ctl",
            include_str!("fixtures/issue686/chain40_ctl.ofn"),
        ),
    ] {
        assert!(consistent(src), "{name}: HermiT says consistent");
    }
}

/// A chain within #376's old reach: right before and after.
#[test]
fn a_short_chain_was_already_inconsistent() {
    assert!(!consistent(include_str!("fixtures/issue686/chain5.ofn")));
}

/// #686: a chain past 4 steps, and one of 40.
#[test]
fn a_chain_past_the_old_depth_is_inconsistent() {
    for (name, src) in [
        ("chain6", include_str!("fixtures/issue686/chain6.ofn")),
        ("chain40", include_str!("fixtures/issue686/chain40.ofn")),
    ] {
        assert!(!consistent(src), "{name}: HermiT says inconsistent");
    }
}

/// #686: the two ddmin reductions of the fuzz seeds.
#[test]
fn the_reduced_fuzz_seeds_are_inconsistent() {
    for (name, src) in [
        ("g237_min", include_str!("fixtures/issue686/g237_min.ofn")),
        ("g1066_min", include_str!("fixtures/issue686/g1066_min.ofn")),
    ] {
        assert!(!consistent(src), "{name}: HermiT says inconsistent");
    }
}

/// #680 S1 sentinel: on fuzz seed g1256 (HermiT: consistent) the cascade now reaches
/// `M ⊑ ∃w⁻.M`'s chain, so no `M` may block and the wedge generates until its
/// deadline. The answer is sound: `consistent`, with `consistency_undetermined` set by
/// `classify`. The same runaway happens on main with the chains shortened to within 4
/// steps, so it is #680's S1 family, not #686. FLIP when #680 S1 is fixed (the wedge
/// then decides and `consistency_undetermined` is false).
#[test]
fn g1256_stalls_soundly_680_s1_sentinel() {
    let o = onto(include_str!("fixtures/issue686/g1256.ofn"));
    let c = owl_dl_reasoner::classify(&o).expect("classify succeeds");
    assert!(!c.stats().inconsistent, "HermiT says consistent");
    assert!(
        c.stats().consistency_undetermined,
        "#680 S1: the wedge stalls; flip when it decides"
    );
}
