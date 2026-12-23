//! #674: a library caller sees, per call, the main-tableau `Sat`s that rested on a pair
//! block in a context whose role chains the #671 encoding did not cover (#712). Before this,
//! only the process-global `unencoded_chain_block_sats()` carried it, so a wrong "satisfiable"
//! reached a library or Python caller with every flag clean.
//!
//! `sc_lp3` is `lp3` plus 400 transitive sub-roles of `t2`. Its automaton exceeds the state cap,
//! so it falls back (a library call holds no per-query scope, so there is no #719 retry either).
//! `HermiT`: P, Q and X unsat. the prefix guard now finds the clash. Removing the disjointness
//! gives a satisfiable control with a counted block. The control `lp3`
//! encodes and answers P unsat, with nothing counted.
//!
//! One test, run in order: the counter is process-global, so a concurrent test in this
//! binary could add to the control's delta.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::{Build, ClassExpression, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    class_expression_satisfiable, is_class_satisfiable_with_stats, is_instance_of_reporting,
    is_subclass_of_with_stats, prove_entailment_rcstr_reporting,
};
use std::io::Cursor;

const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
const P: &str = "http://ex/#P";

const LP3: &str = "Prefix(:=<http://ex/#>)
Ontology(<http://ex/lp3>
Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:X)) Declaration(Class(:Z))
Declaration(Class(:D))
Declaration(ObjectProperty(:a)) Declaration(ObjectProperty(:b)) Declaration(ObjectProperty(:r))
Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:t2))
SubObjectPropertyOf(ObjectPropertyChain(:a :r) :t)
SubObjectPropertyOf(ObjectPropertyChain(:t :r) :t2)
SubClassOf(:Q ObjectSomeValuesFrom(:b :P))
SubClassOf(:P ObjectSomeValuesFrom(:r :X))
SubClassOf(:X ObjectSomeValuesFrom(:r :Z))
SubClassOf(:X ObjectSomeValuesFrom(:a :P))
SubClassOf(:X ObjectAllValuesFrom(:t2 :D))
DisjointClasses(:Z :D)
)
";

fn onto(src: &str) -> SetOntology<RcStr> {
    read_ofn(
        &mut Cursor::new(src.to_owned()),
        ParserConfiguration::default(),
    )
    .unwrap()
    .0
}

fn sc_lp3() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../owl-dl-cli/tests/fixtures/tableau_parent_eq/sc_lp3.ofn"
    ))
    .unwrap()
    // A Windows checkout may give the fixture CRLF line endings (git `autocrlf`); the
    // `ClassAssertion` insertion below matches on `\n)\n`.
    .replace("\r\n", "\n")
}

fn class(iri: &str) -> ClassExpression<RcStr> {
    ClassExpression::Class(Build::<RcStr>::new().class(iri))
}

#[test]
fn a_sat_on_an_unencoded_chain_block_is_counted_per_call() {
    // The control first: encoded, right, nothing counted.
    let lp3 = onto(LP3);
    let (sat, stats) = is_class_satisfiable_with_stats(&lp3, P).unwrap();
    assert!(!sat, "lp3: P is unsat (HermiT)");
    assert_eq!(stats.unencoded_chain_block_sats, 0, "{stats:?}");
    let v = class_expression_satisfiable(&lp3, &class(P)).unwrap();
    assert!(!v.holds());
    assert_eq!(v.unencoded_chain_block_sats(), 0);

    let original = onto(&sc_lp3());
    let (sat, stats) = is_class_satisfiable_with_stats(&original, P).unwrap();
    assert!(!sat, "the chain prefix forces D on a Z successor");
    assert_eq!(stats.unencoded_chain_block_sats, 0);
    // Keep the recursive model and remove only the clash. Surviving
    // unencoded blocks must still raise the count on each surface.
    let control = sc_lp3().replace("DisjointClasses(:Z :D)", "");
    let sc = onto(&control);
    let (sat, stats) = is_class_satisfiable_with_stats(&sc, P).unwrap();
    assert!(sat);
    assert!(stats.unencoded_chain_block_sats >= 1, "{stats:?}");
    let (subsumed, stats) = is_subclass_of_with_stats(&sc, P, NOTHING).unwrap();
    assert!(!subsumed);
    assert!(stats.unencoded_chain_block_sats >= 1, "{stats:?}");
    let v = class_expression_satisfiable(&sc, &class(P)).unwrap();
    assert!(v.holds());
    assert!(v.unencoded_chain_block_sats() >= 1);

    // Q(i) is consistent in the control and does not entail Z(i).
    let abox = control.replacen(
        "\n)\n",
        "\nDeclaration(NamedIndividual(:i)) ClassAssertion(:Q :i)\n)\n",
        1,
    );
    let (holds, flags) =
        is_instance_of_reporting(&onto(&abox), "http://ex/#Z", "http://ex/#i").unwrap();
    assert!(!holds);
    assert!(flags.unencoded_chain_block_sats >= 1, "{flags:?}");
    let (_, flags) = prove_entailment_rcstr_reporting(&sc, P, NOTHING).unwrap();
    assert!(flags.unencoded_chain_block_sats >= 1, "{flags:?}");

    // The lp3 control again, after the global counter has risen: the count is per call.
    let (sat, stats) = is_class_satisfiable_with_stats(&lp3, P).unwrap();
    assert!(!sat);
    assert_eq!(stats.unencoded_chain_block_sats, 0, "{stats:?}");
    let v = class_expression_satisfiable(&lp3, &class(P)).unwrap();
    assert_eq!(v.unencoded_chain_block_sats(), 0);
    let (_, flags) = prove_entailment_rcstr_reporting(&lp3, P, NOTHING).unwrap();
    assert_eq!(flags.unencoded_chain_block_sats, 0, "{flags:?}");
}
