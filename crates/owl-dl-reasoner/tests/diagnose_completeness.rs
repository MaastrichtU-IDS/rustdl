//! #752: `Diagnosis` carries classify's completeness signals. Pins each path that builds
//! one: the coherent early return (`par1t`), the partition (`cap_lp3`, the EL control) and
//! `inconsistent_diagnosis()`. Answers are as today: `par1t`'s `Q` and `cap_lp3`'s `P`, `Q`
//! are `HermiT`-unsat known misses (#661, #674), now signalled.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{Diagnosis, diagnose};

fn diag_src(src: &str) -> Diagnosis {
    let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut std::io::Cursor::new(src),
        ParserConfiguration::default(),
    )
    .expect("parse ofn");
    diagnose(&onto).expect("diagnose")
}

fn diag_file(rel: &str) -> Diagnosis {
    let path = format!("{}/../{rel}", env!("CARGO_MANIFEST_DIR"));
    diag_src(&std::fs::read_to_string(&path).unwrap())
}

#[test]
fn a_list_resting_on_trusted_sats_is_not_guaranteed() {
    let d = diag_file("owl-dl-cli/tests/fixtures/nonsimple_tableau/par1t.ofn");
    assert!(d.consistent);
    // HermiT's answer, found since the parent-label guard is on by default (#754).
    assert_eq!(d.all_unsat, ["http://ex/#Q"], "{d:?}");
    assert!(!d.completeness_guaranteed, "{d:?}");
    assert!(d.trusted_sat_refutations > 0, "{d:?}");
    assert!(d.unsat_list_may_be_incomplete());
}

#[test]
fn a_partition_from_trusted_sats_is_not_guaranteed() {
    let d = diag_file("owl-dl-cli/tests/fixtures/tableau_parent_eq/cap_lp3.ofn");
    assert!(d.consistent);
    assert_eq!(
        d.all_unsat,
        ["http://ex/#P", "http://ex/#X"],
        "HermiT also has Q, a known miss (#674): {d:?}"
    );
    assert!(!d.completeness_guaranteed, "{d:?}");
    assert!(d.trusted_sat_refutations > 0, "{d:?}");
    assert!(d.unsat_list_may_be_incomplete());
}

#[test]
fn a_pure_el_partition_is_guaranteed() {
    let d = diag_file("owl-dl-verify/tests/fixtures/unsatconj.ofn");
    assert!(d.consistent);
    assert_eq!(d.roots, ["http://ex.org/X"]);
    assert!(d.completeness_guaranteed, "{d:?}");
    assert_eq!(d.trusted_sat_refutations, 0, "{d:?}");
    assert_eq!(d.unencoded_chain_block_sats, 0, "{d:?}");
    assert!(!d.unsat_list_may_be_incomplete());
}

/// `completeness_guaranteed` is `true` on an inconsistent ontology (the verdict is a proof;
/// `classify --json` reads `false` there), and nothing warns.
#[test]
fn an_inconsistent_ontology_is_guaranteed_and_never_warns() {
    let d = diag_src(
        "Prefix(:=<http://ex/#>)\nOntology(<http://ex/inc752>\n  Declaration(Class(:A)) \
         Declaration(Class(:B)) Declaration(NamedIndividual(:i))\n  DisjointClasses(:A :B)\n  \
         ClassAssertion(:A :i) ClassAssertion(:B :i)\n)\n",
    );
    assert!(!d.consistent, "{d:?}");
    assert!(d.completeness_guaranteed, "{d:?}");
    assert_eq!(d.trusted_sat_refutations, 0, "{d:?}");
    assert_eq!(d.unencoded_chain_block_sats, 0, "{d:?}");
    assert!(!d.unsat_list_may_be_incomplete());
}
