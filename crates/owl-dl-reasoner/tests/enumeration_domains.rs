//! #775: a common domain for a finite set of possible values.
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::fmt::Write as _;

fn check(last: &str, expected: bool) {
    let blind = run(
        &format!(
            "SubClassOf(:A ObjectOneOf(:a :b :c))
        ObjectPropertyDomain(:r :C)
        ObjectPropertyAssertion(:r :a :c)
        ObjectPropertyAssertion(:r :b :c) {last}"
        ),
        expected,
    );
    if std::env::var_os("RUSTDL_CLASSIFY_NOMINAL_OPA").is_none() {
        assert!(blind);
    }
}

fn run(body: &str, expected: bool) -> bool {
    let mut s = String::from(
        "Prefix(:=<http://e/>) Ontology(
        Declaration(Class(:A)) Declaration(Class(:C))
        Declaration(ObjectProperty(:r))
        ",
    );
    s.push_str(body);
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
        "{body}"
    );
    h.stats().wedge_abox_blind
}

#[test]
fn requires_domain_evidence_for_each_member() {
    check("ObjectPropertyAssertion(:r :c :c)", true);
    check("", false);
    check("ObjectPropertyAssertion(:r :z :c)", false);
    check("NegativeObjectPropertyAssertion(:r :c :c)", false);
    check("ObjectPropertyAssertion(:s :c :c)", false);
}

#[test]
fn signed_endpoints() {
    let source = "SubClassOf(:A ObjectOneOf(:a :b))
        ObjectPropertyDomain(:r :C)
        ObjectPropertyAssertion(:r :a :z)
        ObjectPropertyAssertion(:r :b :z)";
    run(source, true);
    run(
        &source.replace("Domain(:r", "Domain(ObjectInverseOf(:r)"),
        false,
    );
    run(
        &source.replace(
            "SubClassOf(:A ObjectOneOf(:a :b))",
            "SubClassOf(ObjectOneOf(:a :b) :A)",
        ),
        false,
    );
    let incoming = source
        .replace("Domain", "Range")
        .replace(":a :z", ":z :a")
        .replace(":b :z", ":z :b");
    run(&incoming, true);
    run(&incoming.replace("Range", "Domain"), false);
    run(
        &source
            .replace("Assertion(:r", "Assertion(ObjectInverseOf(:r)")
            .replace("Domain", "Range"),
        true,
    );
    if std::env::var_os("RUSTDL_CLASSIFY_NOMINAL_OPA").is_none() {
        let status = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", "signed_endpoints"])
            .env("RUSTDL_CLASSIFY_NOMINAL_OPA", "1")
            .status()
            .expect("OPA control");
        assert!(status.success());
    }
}
