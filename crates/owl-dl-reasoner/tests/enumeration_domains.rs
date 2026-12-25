//! #775: a common domain for a finite set of possible values.
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::fmt::Write as _;

fn check(last: &str, expected: bool) {
    let mut s = String::from(
        "Prefix(:=<http://e/>) Ontology(
        Declaration(Class(:A)) Declaration(Class(:C))
        Declaration(ObjectProperty(:r))
        SubClassOf(:A ObjectOneOf(:a :b :c))
        ObjectPropertyDomain(:r :C)
        ObjectPropertyAssertion(:r :a :c)
        ObjectPropertyAssertion(:r :b :c)",
    );
    s.push_str(last);
    // Small ABoxes already have an independent route to the answer.
    for i in 0..300 {
        write!(s, " ClassAssertion(:X :x{i})").expect("write");
    }
    s.push(')');
    let (o, _): (SetOntology<RcStr>, _) =
        read(&mut std::io::Cursor::new(s), ParserConfiguration::default()).expect("parse");
    let h = owl_dl_reasoner::classify(&o).expect("classify");
    assert!(!h.stats().inconsistent);
    assert_eq!(
        h.is_subclass("http://e/A", "http://e/C"),
        expected,
        "{last}"
    );
}

#[test]
fn requires_domain_evidence_for_each_member() {
    check("ObjectPropertyAssertion(:r :c :c)", true);
    check("", false);
    check("ObjectPropertyAssertion(:r :z :c)", false);
    check("NegativeObjectPropertyAssertion(:r :c :c)", false);
    check("ObjectPropertyAssertion(:s :c :c)", false);
}
