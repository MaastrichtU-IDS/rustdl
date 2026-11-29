//! #650: a numeric `DataOneOf` key is disjoint from every key of another numeric datatype
//! (float, double and the `owl:real` family have disjoint value spaces), like the range keys
//! since #86. Each probe asserts `HermiT`'s answer exactly: the clashes now found, and no
//! false unsat in the negatives (`n*`: an integer enumeration against a decimal of the same
//! value, a float and a double on unrelated properties, and so on). The same table runs with
//! `RUSTDL_DKEY_ONEOF_SEED=0` and `RUSTDL_BOUNDED_DKEY_DISJOINT=0` in their own binaries.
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

fn case(name: &str) {
    check(cases::CASES.iter().find(|c| c.0 == name).unwrap());
}

/// Every family pair (string, language-tagged, `rdf:PlainLiteral`, boolean, dateTime,
/// anyURI, integer, float, double, decimal), as a value and as an enumeration, against a
/// one-value enumeration range of every other family: unsatisfiable unless the value spaces
/// overlap.
#[test]
fn every_family_pair_matches_hermit() {
    let cases = cases::family_cases();
    assert_eq!(cases.len(), 220);
    for (name, src, unsat) in &cases {
        check_src(name, src, false, unsat);
    }
}

/// Every case in the table has its own test below.
#[test]
fn every_case_has_a_test() {
    let named = [
        "p1", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "pab", "n1", "n2", "n3", "n4", "n5", "n6",
        "nab", "f1", "f2", "f3", "f4", "f5", "f_g1", "f_g2", "f_g3", "f_g4a", "f_g4b", "f_g4c",
        "f_g5", "f_g5b", "f_g6", "f_g8a", "f_g8b", "f_g12", "f_g13", "f_g14", "f_g15", "f_g16",
        "f_g17", "f_g18", "f_g19", "f_g20", "f_x4", "f_x5", "f_x5c", "f_x6", "f_x6c", "f_x7",
        "f_x7c", "f_r1", "f_n1", "f_n2", "f_n3", "f_n4", "f_n5", "f_n6", "f_n7", "f_n8", "f_n9",
        "f_n10", "f_n11", "f_n12", "f_n13", "f_n14", "f_n15", "f_n16", "f_n17",
    ];
    assert_eq!(named.len(), cases::CASES.len());
}

#[test]
fn p1() {
    case("p1");
}

#[test]
fn p2() {
    case("p2");
}

#[test]
fn p3() {
    case("p3");
}

#[test]
fn p4() {
    case("p4");
}

#[test]
fn p5() {
    case("p5");
}

#[test]
fn p6() {
    case("p6");
}

#[test]
fn p7() {
    case("p7");
}

#[test]
fn p8() {
    case("p8");
}

#[test]
fn pab() {
    case("pab");
}

#[test]
fn n1() {
    case("n1");
}

#[test]
fn n2() {
    case("n2");
}

#[test]
fn n3() {
    case("n3");
}

#[test]
fn n4() {
    case("n4");
}

#[test]
fn n5() {
    case("n5");
}

#[test]
fn n6() {
    case("n6");
}

#[test]
fn nab() {
    case("nab");
}

#[test]
fn f1() {
    case("f1");
}

#[test]
fn f2() {
    case("f2");
}

#[test]
fn f3() {
    case("f3");
}

#[test]
fn f4() {
    case("f4");
}

#[test]
fn f5() {
    case("f5");
}

#[test]
fn f_g1() {
    case("f_g1");
}

#[test]
fn f_g2() {
    case("f_g2");
}

#[test]
fn f_g3() {
    case("f_g3");
}

#[test]
fn f_g4a() {
    case("f_g4a");
}

#[test]
fn f_g4b() {
    case("f_g4b");
}

#[test]
fn f_g4c() {
    case("f_g4c");
}

#[test]
fn f_g5() {
    case("f_g5");
}

#[test]
fn f_g5b() {
    case("f_g5b");
}

#[test]
fn f_g6() {
    case("f_g6");
}

#[test]
fn f_g8a() {
    case("f_g8a");
}

#[test]
fn f_g8b() {
    case("f_g8b");
}

#[test]
fn f_g12() {
    case("f_g12");
}

#[test]
fn f_g13() {
    case("f_g13");
}

#[test]
fn f_g14() {
    case("f_g14");
}

#[test]
fn f_g15() {
    case("f_g15");
}

#[test]
fn f_g16() {
    case("f_g16");
}

#[test]
fn f_g17() {
    case("f_g17");
}

#[test]
fn f_g18() {
    case("f_g18");
}

#[test]
fn f_g19() {
    case("f_g19");
}

#[test]
fn f_g20() {
    case("f_g20");
}

#[test]
fn f_x4() {
    case("f_x4");
}

#[test]
fn f_x5() {
    case("f_x5");
}

#[test]
fn f_x5c() {
    case("f_x5c");
}

#[test]
fn f_x6() {
    case("f_x6");
}

#[test]
fn f_x6c() {
    case("f_x6c");
}

#[test]
fn f_x7() {
    case("f_x7");
}

#[test]
fn f_x7c() {
    case("f_x7c");
}

#[test]
fn f_r1() {
    case("f_r1");
}

#[test]
fn f_n1() {
    case("f_n1");
}

#[test]
fn f_n2() {
    case("f_n2");
}

#[test]
fn f_n3() {
    case("f_n3");
}

#[test]
fn f_n4() {
    case("f_n4");
}

#[test]
fn f_n5() {
    case("f_n5");
}

#[test]
fn f_n6() {
    case("f_n6");
}

#[test]
fn f_n7() {
    case("f_n7");
}

#[test]
fn f_n8() {
    case("f_n8");
}

#[test]
fn f_n9() {
    case("f_n9");
}

#[test]
fn f_n10() {
    case("f_n10");
}

#[test]
fn f_n11() {
    case("f_n11");
}

#[test]
fn f_n12() {
    case("f_n12");
}

#[test]
fn f_n13() {
    case("f_n13");
}

#[test]
fn f_n14() {
    case("f_n14");
}

#[test]
fn f_n15() {
    case("f_n15");
}

#[test]
fn f_n16() {
    case("f_n16");
}

#[test]
fn f_n17() {
    case("f_n17");
}
