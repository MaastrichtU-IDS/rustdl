//! #650: the `dkey_oneof_cross_datatype` table with `RUSTDL_DKEY_ONEOF_SEED=0`, the enumeration `⊑` seeding off: the enumeration keys are still collected for every disjointness pass (#650, Fable plan review). Its own test
//! binary, because it sets that variable for the process.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

#[path = "support/dkey_oneof_cross_cases.rs"]
mod cases;

/// rustdl's consistency and unsatisfiable classes equal `HermiT`'s, both ways: an extra
/// unsat class or inconsistency is a false positive, a missing one the #650 miss.
fn check(case: &cases::Case) {
    let (name, src, incons, unsat) = *case;
    check_src(name, src, incons, unsat);
}

fn check_src(name: &str, src: &str, incons: bool, unsat: &[&str]) {
    let o: SetOntology<RcStr> = read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0;
    let consistent = owl_dl_reasoner::is_consistent(&o).unwrap();
    assert_eq!(
        consistent, !incons,
        "{name}: consistency (HermiT: inconsistent = {incons})"
    );
    if incons {
        return;
    }
    let c = owl_dl_reasoner::classify(&o).unwrap();
    let mut got: Vec<&str> = c
        .unsatisfiable_classes()
        .into_iter()
        .filter(|u| *u != "http://www.w3.org/2002/07/owl#Nothing")
        .collect();
    got.sort_unstable();
    assert_eq!(got, unsat, "{name}: unsatisfiable classes");
}

#[test]
fn every_case_matches_hermit_with_oneof_seed_off() {
    // SAFETY: the only test in this binary, so nothing reads the variable concurrently.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("RUSTDL_DKEY_ONEOF_SEED", "0");
    }
    for case in cases::CASES {
        check(case);
    }
    for (name, src, unsat) in &cases::family_cases() {
        check_src(name, src, false, unsat);
    }
}
