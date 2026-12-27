//! SWRL (DL-safe) rules are applied by every command, whatever the input syntax. The
//! negatives come first: what a rule must NOT conclude. Its variables range over the named
//! individuals only, and its body has to hold in every model, not in some.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};

const HEAD: &str = "Prefix(:=<http://e/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://e/o>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(DataProperty(:d))
";

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn file(name: &str, text: &str) -> Fixture {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("rustdl-swrl-{}-{n}-{name}", std::process::id()));
    std::fs::write(&path, text).unwrap();
    Fixture(path)
}

/// `?x` stands for a variable.
fn onto(body: &str) -> Fixture {
    let mut text = body.to_owned();
    for v in ["x", "y", "z", "v"] {
        text = text.replace(&format!("?{v}"), &format!("Variable(<urn:swrl:var#{v}>)"));
    }
    file("rule.ofn", &format!("{HEAD}{text}\n)"))
}

fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

/// `command` on `f` and `rest`, as JSON. No surface may show a name of the lowering.
fn ask(command: &str, f: &Fixture, rest: &[&str]) -> Value {
    let mut args = vec![command, "--json", f.0.to_str().unwrap()];
    args.extend(rest);
    let (_, out, err) = run(&args);
    assert!(!out.contains("urn:rustdl-rule"), "{command}: {out}");
    assert!(!err.contains("urn:rustdl-rule"), "{command}: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{command}: {e}: {out} {err}"))
}

fn consistent(body: &str) -> bool {
    let f = onto(body);
    let v = ask("consistent", &f, &[]);
    assert_eq!(v["dropped"], json!({}), "{body}");
    let c = ask("classify", &f, &[]);
    assert_eq!(c["consistent"], v["consistent"], "{body}");
    v["consistent"] == json!(true)
}

/// Whether `individual : class`, by `realize`, `instances`, `instance` and `instances-expr`.
fn is_a(body: &str, individual: &str, class: &str) -> bool {
    let f = onto(body);
    let (i, c) = (
        format!("http://e/{individual}"),
        format!("http://e/{class}"),
    );
    let has = |v: &Value| v.as_array().unwrap().contains(&json!(i));
    let r = ask("realize", &f, &[]);
    let realize = r["individuals"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["iri"] == json!(i) && x["types"].as_array().unwrap().contains(&json!(c)));
    assert_eq!(
        has(&ask("instances", &f, &[&c])["instances"]),
        realize,
        "{body}"
    );
    let expr = ask("instances-expr", &f, &[&format!(":{class}")]);
    assert_eq!(has(&expr["instances"]), realize, "{body}");
    let (code, out, _) = run(&["instance", f.0.to_str().unwrap(), &i, &c]);
    assert!(code == 0 || code == 1, "{out}");
    assert_eq!(
        !out.starts_with("not") && !out.starts_with("no"),
        realize,
        "{body}: {out}"
    );
    realize
}

const A_TO_B: &str = "DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))";

#[test]
fn a_rule_does_not_fire_on_an_unnamed_successor() {
    let abox = "SubClassOf(:B owl:Nothing) ClassAssertion(ObjectSomeValuesFrom(:r :A) :a)";
    assert!(consistent(&format!("{abox} {A_TO_B}")));
    // Named, it does.
    assert!(!consistent(&format!(
        "SubClassOf(:B owl:Nothing) ObjectPropertyAssertion(:r :a :b) ClassAssertion(:A :b) {A_TO_B}"
    )));
    // An anonymous individual of the ABox is not named either.
    assert!(consistent(&format!(
        "SubClassOf(:B owl:Nothing) ObjectPropertyAssertion(:r :a _:n) ClassAssertion(:A _:n) {A_TO_B}"
    )));
}

#[test]
fn a_rule_is_not_a_class_axiom() {
    let f = onto(&format!("ClassAssertion(:A :a) {A_TO_B}"));
    let v = ask("classify", &f, &[]);
    assert_eq!(v["direct_subsumptions"], json!([]), "{v}");
    assert_eq!(v["dropped"], json!({}), "{v}");
    let p = f.0.to_str().unwrap();
    let (_, out, _) = run(&["subclass", p, "http://e/A", "http://e/B"]);
    assert!(out.trim_start().starts_with("no"), "{out}");
    // Closed by a nominal, the class has named members only, and the rule reaches it.
    let f = onto(&format!(
        "ClassAssertion(:C :a) SubClassOf(:A ObjectOneOf(:a)) {A_TO_B}"
    ));
    let v = ask("classify", &f, &[]);
    assert_eq!(
        v["direct_subsumptions"],
        json!([["http://e/A", "http://e/B"]]),
        "{v}"
    );
}

#[test]
fn a_possible_body_is_no_body() {
    let either = "ClassAssertion(ObjectUnionOf(:A :C) :a)";
    assert!(!is_a(&format!("{either} {A_TO_B}"), "a", "B"));
    // Both cases give it.
    let other = "DLSafeRule(Body(ClassAtom(:C ?x)) Head(ClassAtom(:B ?x)))";
    assert!(is_a(&format!("{either} {A_TO_B} {other}"), "a", "B"));
}

#[test]
fn each_kind_of_atom_is_applied() {
    let edge = "ObjectPropertyAssertion(:r :a :b) ClassAssertion(:A :a) ClassAssertion(:C :c)";
    for (body, head, i, c, expected) in [
        ("ClassAtom(:A ?x)", "ClassAtom(:B ?x)", "a", "B", true),
        ("ClassAtom(:A ?x)", "ClassAtom(:B ?x)", "b", "B", false),
        (
            "ClassAtom(ObjectSomeValuesFrom(:r owl:Thing) ?x)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            true,
        ),
        (
            "ObjectPropertyAtom(:r ?x ?y)",
            "ClassAtom(:B ?y)",
            "b",
            "B",
            true,
        ),
        (
            "ObjectPropertyAtom(:r ?x ?y)",
            "ClassAtom(:B ?y)",
            "a",
            "B",
            false,
        ),
        (
            "ObjectPropertyAtom(ObjectInverseOf(:r) ?x ?y)",
            "ClassAtom(:B ?x)",
            "b",
            "B",
            true,
        ),
        (
            "ObjectPropertyAtom(ObjectInverseOf(:r) ?x ?y)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            false,
        ),
        (
            "ObjectPropertyAtom(:r ?x :b)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            true,
        ),
        (
            "ObjectPropertyAtom(:r ?x :c)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            false,
        ),
        (
            "SameIndividualAtom(?x :b)",
            "ClassAtom(:B ?x)",
            "b",
            "B",
            true,
        ),
        (
            "SameIndividualAtom(?x :b)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            false,
        ),
        // `a` and `b` may be equal, so nothing is entailed different.
        (
            "DifferentIndividualsAtom(:a ?x)",
            "ClassAtom(:B ?x)",
            "b",
            "B",
            false,
        ),
        // Parts that share no variable.
        (
            "ClassAtom(:A ?x) ClassAtom(:C ?y)",
            "ClassAtom(:B ?y)",
            "c",
            "B",
            true,
        ),
        (
            "ClassAtom(:A ?x) ClassAtom(:D ?y)",
            "ClassAtom(:B ?x)",
            "a",
            "B",
            false,
        ),
        // An empty body, and a variable of the head alone.
        ("", "ClassAtom(:B :b)", "b", "B", true),
        ("ClassAtom(:A ?x)", "ClassAtom(:B ?y)", "c", "B", true),
        // Two head atoms.
        (
            "ClassAtom(:A ?x)",
            "ClassAtom(:B ?x) ClassAtom(:D ?x)",
            "a",
            "D",
            true,
        ),
    ] {
        let o = format!("{edge} DLSafeRule(Body({body}) Head({head}))");
        assert_eq!(is_a(&o, i, c), expected, "{body} -> {head}: {i} : {c}");
    }
    let o = format!(
        "{edge} DifferentIndividuals(:a :b) \
         DLSafeRule(Body(DifferentIndividualsAtom(:a ?x)) Head(ClassAtom(:B ?x)))"
    );
    assert!(is_a(&o, "b", "B"));
}

#[test]
fn data_atoms_are_applied() {
    let abox = "DataPropertyAssertion(:d :a \"5\"^^xsd:integer)";
    let from = |n: u32| {
        format!(
            "DLSafeRule(Body(DataPropertyAtom(:d ?x ?v) DataRangeAtom(DatatypeRestriction(\
             xsd:integer xsd:minInclusive \"{n}\"^^xsd:integer) ?v)) Head(ClassAtom(:B ?x)))"
        )
    };
    assert!(!is_a(&format!("{abox} {}", from(6)), "a", "B"));
    assert!(is_a(&format!("{abox} {}", from(5)), "a", "B"));
    let exact = |n: u32| {
        format!(
            "DLSafeRule(Body(DataPropertyAtom(:d ?x \"{n}\"^^xsd:integer)) Head(ClassAtom(:B ?x)))"
        )
    };
    assert!(!is_a(&format!("{abox} {}", exact(6)), "a", "B"));
    assert!(is_a(&format!("{abox} {}", exact(5)), "a", "B"));
    // In the head: a second value of a functional property.
    let head = "FunctionalDataProperty(:d) \
                DLSafeRule(Body(ClassAtom(:A ?x)) Head(DataPropertyAtom(:d ?x \"6\"^^xsd:integer)))";
    assert!(consistent(&format!("{abox} ClassAssertion(:A :b) {head}")));
    assert!(!consistent(&format!("{abox} ClassAssertion(:A :a) {head}")));
}

/// A body atom over a non-simple role: `r(a,c)` holds by transitivity alone.
#[test]
fn a_non_simple_role_is_matched_through_its_chain() {
    let o = "TransitiveObjectProperty(:r) ObjectPropertyAssertion(:r :a :b) \
             ObjectPropertyAssertion(:r :b :c) ClassAssertion(:A :a) ClassAssertion(:C :c) \
             DLSafeRule(Body(ClassAtom(:A ?x) ObjectPropertyAtom(:r ?x ?y) ClassAtom(:C ?y)) \
             Head(ClassAtom(:B ?y)))";
    assert!(is_a(o, "c", "B"));
    assert!(!is_a(
        &o.replace("TransitiveObjectProperty(:r)", ""),
        "c",
        "B"
    ));
}

#[test]
fn role_and_equality_heads_reach_the_property_and_individual_commands() {
    let f = onto(
        "ObjectPropertyAssertion(:r :a :b) \
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?y ?x))) \
         DLSafeRule(Body(ObjectPropertyAtom(:s ?x ?y)) Head(SameIndividualAtom(?x :c)))",
    );
    let v = ask("property-values", &f, &[]);
    let rows = v["object_property_values"].as_array().unwrap();
    let row = |s: &str, p: &str, o: &str| {
        json!([
            format!("http://e/{s}"),
            format!("http://e/{p}"),
            format!("http://e/{o}")
        ])
    };
    assert!(rows.contains(&row("b", "s", "a")), "{v}");
    assert!(rows.contains(&row("c", "s", "a")), "{v}");
    assert!(!rows.contains(&row("a", "s", "b")), "{v}");
    // The data values are read off the assertions: a rule can add one, and that is said.
    assert_eq!(v["structural_gaps"], json!(["data-rules"]), "{v}");
    let v = ask("individuals", &f, &[]);
    assert_eq!(
        v["same_groups"],
        json!([["http://e/b", "http://e/c"]]),
        "{v}"
    );
}

/// The property hierarchies read the property axioms. A rule cannot add an inclusion unless
/// a nominal or the universal role closes the domain, and then the gap says so.
#[test]
fn the_property_hierarchy_reports_rules_only_where_they_can_matter() {
    let rule = "ObjectPropertyAssertion(:r :a :b) \
                DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?x ?y)))";
    for command in ["property-hierarchy", "disjoint"] {
        let v = ask(command, &onto(rule), &[]);
        assert_eq!(v["structural_gaps"], json!([]), "{command}: {v}");
        let v = ask(
            command,
            &onto(&format!("{rule} SubClassOf(owl:Thing ObjectOneOf(:a :b))")),
            &[],
        );
        let gaps = v["structural_gaps"].as_array().unwrap();
        assert!(gaps.contains(&json!("object-rules")), "{command}: {v}");
    }
}

#[test]
fn an_explanation_names_the_rule() {
    let f = onto(&format!(
        "ClassAssertion(:A :a) ClassAssertion(:C :b) {A_TO_B}"
    ));
    let v = ask("justify", &f, &["instance", "http://e/a", "http://e/B"]);
    let text = v.to_string();
    assert_eq!(v["status"], "entailed", "{v}");
    assert!(text.contains("DLSafeRule("), "{v}");
    assert!(!text.contains("http://e/C"), "not needed: {v}");
    // `B(b)` is not entailed.
    let v = ask("justify", &f, &["instance", "http://e/b", "http://e/B"]);
    assert_eq!(v["status"], "not-entailed", "{v}");
    let clash = onto(&format!(
        "ClassAssertion(:A :a) DisjointClasses(:A :B) {A_TO_B}"
    ));
    let v = ask("justify", &clash, &["inconsistent"]);
    assert!(v.to_string().contains("DLSafeRule("), "{v}");
    let (_, out, _) = run(&["diagnose", clash.0.to_str().unwrap()]);
    assert!(
        out.contains("DLSafeRule") && !out.contains("urn:rustdl"),
        "{out}"
    );
    // A subsumption that needs a rule.
    let f = onto(&format!(
        "SubClassOf(:C ObjectOneOf(:a)) ClassAssertion(:A :a) {A_TO_B}"
    ));
    let v = ask("prove", &f, &["http://e/C", "http://e/B"]);
    assert_eq!(v["status"], "entailed", "{v}");
    assert!(v.to_string().contains("DLSafeRule("), "{v}");
    let v = ask("justify", &f, &["subclass", "http://e/C", "http://e/B"]);
    assert!(v.to_string().contains("DLSafeRule("), "{v}");
}

#[test]
fn a_rule_over_budget_is_dropped_and_said() {
    let f = onto(&format!("ClassAssertion(:A :a) {A_TO_B}"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .args(["classify", "--json", f.0.to_str().unwrap()])
        .env("RUSTDL_RULE_GROUNDING_MAX", "0")
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        v["dropped"],
        json!({"Rule: SWRL grounding budget": 1}),
        "{v}"
    );
}

/// A rule that can say nothing costs nothing: pure EL stays pure EL.
#[test]
fn an_inert_rule_keeps_the_guarantee() {
    let f = onto(
        "SubClassOf(:A :C) ClassAssertion(:A :a) ClassAssertion(:C :b) \
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?y ?z)) \
         Head(ObjectPropertyAtom(:s ?x ?z)))",
    );
    let v = ask("classify", &f, &[]);
    assert_eq!(v["completeness_guaranteed"], true, "{v}");
    assert_eq!(v["dropped"], json!({}), "{v}");
}

/// One rule in the four syntaxes rustdl reads, as ROBOT writes them.
#[test]
fn every_syntax_gives_the_same_answer() {
    let mut answers = Vec::new();
    for (name, text) in [
        ("rule.ofn", include_str!("fixtures/swrl/rule.ofn")),
        ("rule.owx", include_str!("fixtures/swrl/rule.owx")),
        ("rule.owl", include_str!("fixtures/swrl/rule.owl")),
        ("rule.omn", include_str!("fixtures/swrl/rule.omn")),
    ] {
        let f = file(name, text);
        let v = ask("realize", &f, &[]);
        assert_eq!(v["dropped"], json!({}), "{name}: {v}");
        let c = ask("classify", &f, &[]);
        assert_eq!(c["dropped"], json!({}), "{name}: {c}");
        answers.push((name, v["individuals"].clone()));
    }
    let b = answers[0].1.to_string();
    assert!(b.contains("http://e/B"), "the rule fires: {b}");
    for (name, a) in &answers[1..] {
        assert_eq!(a, &answers[0].1, "{name}");
    }
}
