//! Counting and union rules of the EL saturation, through `classify --saturation-only`:
//! `≥n R.B` as one operand of a left side, a told at-most against the successors that are
//! known, and what the members of a union have in common.
//!
//! Each rule has its negatives first: what it must not conclude, one per way to count a
//! successor twice or to read a union in part.  `HermiT` agrees with every verdict
//! (2026-12-29), except where a test says that it asserts a miss.
//!
//! Run: `cargo test -p owl-dl-reasoner --test sat_counting_join`

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::Classification;
use std::io::Cursor;

/// `body` as an ontology, with every class and role that the tests use declared.
fn parse(body: &str) -> SetOntology<RcStr> {
    let mut src = String::from(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/x>\n",
    );
    let declare = |kind: &str, names: &[&str]| -> String {
        let one = |n: &&str| format!("Declaration({kind}(:{n}))\n");
        names.iter().map(one).collect()
    };
    src += &declare("Class", &["A", "B", "C", "D", "E", "F", "W", "X", "Y"]);
    src += &declare("ObjectProperty", &["r", "s", "t"]);
    src += &declare("DataProperty", &["p", "q"]);
    src += &declare("NamedIndividual", &["a", "b"]);
    src += body;
    src += "\n)\n";
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

fn closure(body: &str) -> Classification {
    owl_dl_reasoner::classify_saturation_only(&parse(body)).expect("classify")
}

fn below(body: &str, sub: &str, sup: &str) -> bool {
    let c = closure(body);
    assert!(
        !empty_in(&c, sub),
        ":{sub} is empty, so the pair says nothing"
    );
    c.is_subclass(&format!("http://t/{sub}"), &format!("http://t/{sup}"))
}

fn empty_in(c: &Classification, class: &str) -> bool {
    c.unsatisfiable_classes()
        .contains(&format!("http://t/{class}").as_str())
}

fn empty(body: &str, class: &str) -> bool {
    empty_in(&closure(body), class)
}

// ------------------------------------------- `≥n R.B` as one operand of a left side

#[test]
fn a_min_operand_waits_for_the_count_and_for_the_others() {
    const DEF: &str = "SubClassOf(ObjectIntersectionOf(:B ObjectMinCardinality(2 :r :C)) :W)\n";
    // One successor, or a smaller or unrelated count.
    for told in [
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectMinCardinality(1 :r :C)",
        "ObjectMinCardinality(3 :s :C)",
        "ObjectMinCardinality(3 :r :D)",
    ] {
        assert!(!below(
            &format!("{DEF} SubClassOf(:X :B) SubClassOf(:X {told})"),
            "X",
            "W"
        ));
    }
    // Without `B`.
    assert!(!below(
        &format!("{DEF} SubClassOf(:X ObjectMinCardinality(2 :r :C))"),
        "X",
        "W"
    ));
    // Two edges that may be one.
    assert!(!below(
        &format!(
            "{DEF} SubClassOf(:X :B) SubClassOf(:D :C) SubClassOf(:E :C)
             SubClassOf(:X ObjectSomeValuesFrom(:r :D)) SubClassOf(:X ObjectSomeValuesFrom(:r :E))"
        ),
        "X",
        "W"
    ));
}

#[test]
fn a_min_operand_is_read() {
    const DEF: &str = "SubClassOf(ObjectIntersectionOf(:B ObjectMinCardinality(2 :r :C)) :W)\n
                       SubClassOf(:X :B) SubClassOf(:D :C) SubClassOf(:E :C)\n";
    for told in [
        "SubClassOf(:X ObjectMinCardinality(2 :r :C))",
        "SubClassOf(:X ObjectMinCardinality(3 :r :D))",
        "DisjointClasses(:D :E) SubClassOf(:X ObjectSomeValuesFrom(:r :D))
         SubClassOf(:X ObjectSomeValuesFrom(:r :E))",
    ] {
        assert!(below(&format!("{DEF}{told}"), "X", "W"), "{told}");
    }
    // Unqualified, in a definition, with an existential head, and with an empty one.
    let two = "SubClassOf(:X :B) SubClassOf(:X ObjectMinCardinality(2 :r :C))";
    let operands = "ObjectIntersectionOf(:B ObjectMinCardinality(2 :r))";
    assert!(below(
        &format!("{two} EquivalentClasses(:W {operands})"),
        "X",
        "W"
    ));
    assert!(below(
        &format!(
            "{two} SubClassOf({operands} ObjectSomeValuesFrom(:s :F))
             SubClassOf(ObjectSomeValuesFrom(:s :F) :W)"
        ),
        "X",
        "W"
    ));
    assert!(empty(
        &format!("{two} SubClassOf({operands} owl:Nothing)"),
        "X"
    ));
}
