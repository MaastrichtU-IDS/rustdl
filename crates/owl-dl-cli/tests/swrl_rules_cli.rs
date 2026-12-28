//! SWRL (DL-safe) rules are applied by every command, whatever the input syntax. The
//! negatives come first: what a rule must NOT conclude. Its variables range over the named
//! individuals only, and its body has to hold in every model, not in some.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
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
    let (_, out, _) = run(&["instances", f.0.to_str().unwrap(), &c]);
    assert_eq!(out.lines().any(|l| l.trim() == i), realize, "{body}: {out}");
    let expr = ask("instances-expr", &f, &[&format!(":{class}")]);
    assert_eq!(has(&expr["instances"]), realize, "{body}");
    let (_, out, err) = run(&["instance", f.0.to_str().unwrap(), &c, &i]);
    assert_eq!(out.trim() == "yes", realize, "{body}: {out} {err}");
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
    // Nor is it when the rule itself mentions it.
    let is_n = "ClassAssertion(:D :a) ClassAssertion(:C _:n) DisjointClasses(:A :C) \
                DLSafeRule(Body(SameIndividualAtom(?x _:n)) Head(ClassAtom(:A ?x)))";
    assert!(consistent(is_n));
    assert!(!consistent(&format!(
        "{is_n} ClassAssertion(ObjectOneOf(:a) _:n)"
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
    let rows = v["direct_subsumptions"].as_array().unwrap();
    assert!(rows.contains(&json!(["http://e/A", "http://e/B"])), "{v}");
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
    assert!(!rows.contains(&row("a", "s", "b")), "{v}");
    assert_eq!(v["incomplete"], true, "it does not look for `s(c,a)`: {v}");
    // The data values are read off the assertions: a rule can add one, and that is said.
    assert_eq!(v["structural_gaps"], json!(["data-rules"]), "{v}");
    let v = ask("individuals", &f, &[]);
    assert_eq!(
        v["same_groups"],
        json!([["http://e/b", "http://e/c"]]),
        "{v}"
    );
    // Individuals that nothing connects are joined by a fresh role, which `ask` looks for.
    let apart = "ClassAssertion(:A :a) ClassAssertion(:C :c) \
                 DLSafeRule(Body(ClassAtom(:A ?x) ClassAtom(:C ?y)) Head(ClassAtom(:B ?x)))";
    assert!(is_a(apart, "a", "B"));
    let v = ask("property-values", &onto(apart), &[]);
    assert_eq!(v["object_property_values"], json!([]), "{v}");
}

#[test]
fn a_different_from_head_separates_and_nothing_more() {
    let f = "ObjectPropertyAssertion(:r :a :b) DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) \
             Head(DifferentIndividualsAtom(?x ?y)))";
    assert!(consistent(f));
    assert!(!consistent(&format!("{f} SameIndividual(:a :b)")));
    let v = ask("individuals", &onto(f), &[]);
    assert_eq!(
        v["different_pairs"],
        json!([["http://e/a", "http://e/b"]]),
        "{v}"
    );
}

/// No instance of the rule can fire, but one would if `b` and `c` were equal: they differ.
#[test]
fn an_equality_that_would_fire_a_rule_is_refuted() {
    let abox = "ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:s :c :e)";
    let rule = "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?y ?z)) \
                Head(ClassAtom(owl:Nothing ?x)))";
    let v = ask("individuals", &onto(&format!("{abox} {rule}")), &[]);
    assert_eq!(
        v["different_pairs"],
        json!([["http://e/b", "http://e/c"]]),
        "{v}"
    );
    let v = ask("individuals", &onto(abox), &[]);
    assert_eq!(v["different_pairs"], json!([]), "{v}");
}

/// The classes are classified without the rules, but what the consistency check with them
/// left open is still said.
#[test]
fn classify_reports_what_the_consistency_check_left_open() {
    let classify = |f: &Fixture, env: &[(&str, &str)]| -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
            .envs(env.iter().copied())
            .args(["classify", "--json", f.0.to_str().unwrap()])
            .output()
            .unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let without = onto("Declaration(NamedIndividual(:a))");
    let v = classify(&without, &[]);
    assert_eq!(v["relies_on_trusted_consistency"], false, "{v}");
    let with = onto(
        "Declaration(NamedIndividual(:a)) \
         DLSafeRule(Body() Head(ClassAtom(ObjectUnionOf(:B :C) ?x)))",
    );
    let v = classify(&with, &[]);
    assert_eq!(v["relies_on_trusted_consistency"], true, "{v}");
    // Nine different individuals in eight classes of one: too hard for the time given.
    let mut body = String::from("DifferentIndividuals(");
    for i in 0..9 {
        let _ = write!(body, ":i{i} ");
    }
    body += ") DLSafeRule(Body() Head(ClassAtom(ObjectUnionOf(";
    for i in 0..8 {
        let _ = write!(body, ":H{i} ");
    }
    body += ") ?x)))";
    for i in 0..8 {
        let _ = write!(
            body,
            " DLSafeRule(Body(ClassAtom(:H{i} ?x) ClassAtom(:H{i} ?y)) \
             Head(SameIndividualAtom(?x ?y)))"
        );
    }
    let v = classify(&onto(&body), &[("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "50")]);
    assert_eq!(v["consistency_undetermined"], true, "{v}");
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
    let plain = "SubClassOf(:A :C) ClassAssertion(:A :a) ClassAssertion(:C :b)";
    let rule = "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?y ?z)) \
                Head(ObjectPropertyAtom(:s ?x ?z)))";
    for command in [
        "classify",
        "realize",
        "property-values",
        "property-hierarchy",
    ] {
        assert_eq!(
            ask(command, &onto(&format!("{plain} {rule}")), &[]),
            ask(command, &onto(plain), &[]),
            "{command}"
        );
    }
    // No individual at all: guaranteed complete, as without the rule.
    let v = ask(
        "classify",
        &onto(&format!("SubClassOf(:A :C) {A_TO_B}")),
        &[],
    );
    assert_eq!(v["completeness_guaranteed"], true, "{v}");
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

/// The named class queries are asked without the rules where these cannot matter, but an
/// ontology that the rules make inconsistent is not answered from the counter-model that the
/// other axioms have.
#[test]
fn a_class_query_beside_the_rules_still_sees_their_inconsistency() {
    let body = |disjoint: &str| {
        format!(
            "{disjoint} SubClassOf(:B ObjectSomeValuesFrom(:s ObjectUnionOf(:C :D)))
             ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b)
             DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))"
        )
    };
    let (sub, sup) = ("http://e/C", "http://e/D");
    let good = onto(&body(""));
    let path = good.0.to_str().unwrap();
    let (code, out, _) = run(&["subclass", path, sub, sup]);
    assert_eq!((code, out.trim()), (0, "no"));
    let (code, out, _) = run(&["sat", path, sub]);
    assert_eq!(code, 0);
    assert_eq!(out.trim(), "sat");
    // `¬B` through a role and a union, so that the first, cheap checks do not see it.
    let bad = onto(&body(
        "SubClassOf(:A ObjectUnionOf(:C :D)) SubClassOf(:C ObjectComplementOf(:B))
         SubClassOf(:D ObjectComplementOf(:B))",
    ));
    let path = bad.0.to_str().unwrap();
    let (one, other) = ("<http://e/C>", "<http://e/D>");
    for args in [
        vec!["subclass", path, sub, sup],
        vec!["sat", path, sub],
        vec!["subclass-expr", path, one, other],
        vec!["sat-expr", path, one],
    ] {
        let (code, out, err) = run(&args);
        assert_ne!(code, 0, "{args:?}: {out}");
        assert!(err.contains("inconsistent"), "{args:?}: {out} {err}");
    }
}

/// A rule speaks of named individuals only, so it entails no property axiom: `r(x,y) → s(x,y)`
/// is not `r ⊑ s`. `justify` and `repair` ask with probe individuals, which must be unnamed.
/// One case per kind of property axiom, each with the axiom itself as the control.
#[test]
fn no_rule_justifies_a_property_axiom() {
    let object = |b: &str, h: &str| {
        format!(
            "DLSafeRule(Body(ObjectPropertyAtom(:{b} ?x ?y)) Head(ObjectPropertyAtom(:{h} ?x ?y)))"
        )
    };
    let zero = "\"0\"^^xsd:integer";
    let data = |b: &str, h: &str| {
        format!(
            "DLSafeRule(Body(DataPropertyAtom(:{b} ?x {zero})) Head(DataPropertyAtom(:{h} ?x {zero})))"
        )
    };
    let cases = [
        (
            "subproperty",
            "r",
            "s",
            object("r", "s"),
            "SubObjectPropertyOf(:r :s)",
        ),
        (
            "equiv-property",
            "r",
            "s",
            object("r", "s") + &object("s", "r"),
            "EquivalentObjectProperties(:r :s)",
        ),
        (
            "disjoint-property",
            "r",
            "s",
            "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?x ?y)) \
             Head(ClassAtom(owl:Nothing ?x)))"
                .to_owned(),
            "DisjointObjectProperties(:r :s)",
        ),
        (
            "subdata-property",
            "d",
            "e",
            data("d", "e"),
            "SubDataPropertyOf(:d :e)",
        ),
        (
            "equiv-data-property",
            "d",
            "e",
            data("d", "e") + &data("e", "d"),
            "EquivalentDataProperties(:d :e)",
        ),
        (
            "disjoint-data-property",
            "d",
            "e",
            format!(
                "DLSafeRule(Body(DataPropertyAtom(:d ?x {zero}) DataPropertyAtom(:e ?x {zero})) \
                 Head(ClassAtom(owl:Nothing ?x)))"
            ),
            "DisjointDataProperties(:d :e)",
        ),
    ];
    for (kind, p, q, rules, axiom) in cases {
        let (p, q) = (format!("http://e/{p}"), format!("http://e/{q}"));
        let base = format!("Declaration(DataProperty(:e)) ClassAssertion(:A :a) {rules}");
        for (extra, entailed) in [("", false), (axiom, true)] {
            let f = onto(&format!("{base} {extra}"));
            let path = f.0.to_str().unwrap();
            for command in [&["justify"][..], &["justify", "--laconic"], &["repair"]] {
                let mut args = command.to_vec();
                args.extend([path, kind, &p, &q]);
                let (_, out, err) = run(&args);
                let name = axiom.split('(').next().unwrap();
                let shown = !out.starts_with("not entailed");
                assert_eq!(
                    shown, entailed,
                    "{command:?} {kind} {extra} ({name}): {out} {err}"
                );
                assert!(!out.contains("justify-probe"), "{out}");
            }
        }
    }
}

/// An individual that only the query names is not one of the ontology's: no rule fires on it.
#[test]
fn a_rule_does_not_fire_on_an_individual_of_the_query() {
    let f = onto("ClassAssertion(:A :a) DLSafeRule(Body() Head(ClassAtom(:B ?x)))");
    let path = f.0.to_str().unwrap();
    for (name, holds) in [("new", false), ("a", true)] {
        let one = format!("{{<http://e/{name}>}}");
        let (_, out, _) = run(&["subclass-expr", path, &one, "<http://e/B>"]);
        assert_eq!(
            out.lines().next(),
            Some(if holds { "yes" } else { "no" }),
            "{name}"
        );
        let (_, out, _) = run(&["sat-expr", path, &format!("{one} and not <http://e/B>")]);
        assert_eq!(out.starts_with("unsat"), holds, "{name}: {out}");
        let (_, out, _) = run(&["instances-expr", path, "<http://e/B>"]);
        assert_eq!(out.trim(), "http://e/a");
    }
}

/// `realize --properties` does not list what rules derive, and says so when there are rules.
#[test]
fn the_materialized_properties_say_that_rules_are_not_read() {
    let rule = "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?y ?x)))";
    for (rules, said) in [("", false), (rule, true)] {
        let f = onto(&format!("ObjectPropertyAssertion(:r :a :b) {rules}"));
        let (code, out, err) = run(&["realize", "--properties", f.0.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(out.contains("http://e/r"), "{out}");
        assert_eq!(err.contains("has SWRL rules"), said, "{err}");
    }
}

/// Grounded variables that coincide with each other or with a constant lose no instance.
#[test]
fn instances_with_coinciding_individuals_are_applied() {
    assert!(!consistent(
        "ObjectPropertyAssertion(:r :a :a) ObjectPropertyAssertion(:s :a :a)
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?z ?y)
         ObjectPropertyAtom(:s ?y ?z) ObjectPropertyAtom(:r :a ?x)) Head(ClassAtom(owl:Nothing ?y)))"
    ));
}

/// `L ≡ {k}`: what is above `L` is what every model says of `k`, rules included.
#[test]
fn a_listed_individual_keeps_its_rules_in_the_class_hierarchy() {
    let f = onto(
        "Declaration(Class(:L)) EquivalentClasses(:L ObjectOneOf(:k)) ClassAssertion(:A :k)
         SubClassOf(:D ObjectHasSelf(:s)) ObjectPropertyAssertion(:r :a :b)
         ObjectPropertyAssertion(:r :b :c) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ClassAtom(:C ?y)))",
    );
    let c = ask("classify", &f, &[]);
    let rows = c["direct_subsumptions"].as_array().unwrap();
    let above: Vec<&str> = rows
        .iter()
        .filter(|r| r[0] == "http://e/L")
        .map(|r| r[1].as_str().unwrap())
        .collect();
    assert_eq!(above, ["http://e/A", "http://e/B"], "{c}");
}

/// `Self` and the listed class keep the rules in every query about that class. A model
/// without them that satisfies them shows that they add nothing, and is reported as trusted.
#[test]
fn rules_that_hold_in_a_model_without_them_change_no_answer() {
    let plain = "Declaration(Class(:L)) EquivalentClasses(:L ObjectOneOf(:k :a)) SubClassOf(:L :D)
         ObjectPropertyAssertion(:r :a :b) ClassAssertion(:B :b)
         SubClassOf(:C ObjectHasSelf(:s)) ClassAssertion(ObjectUnionOf(:A :C) :b)";
    let f = onto(&format!(
        "{plain} DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ClassAtom(:A ?y)) Head(ClassAtom(:B ?y)))
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ClassAtom(:C ?y)) Head(ClassAtom(:B ?y)))"
    ));
    let c = ask("classify", &f, &[]);
    assert_eq!(
        c["direct_subsumptions"],
        json!([["http://e/L", "http://e/D"]])
    );
    assert_eq!(c["incomplete"], json!(false));
    assert_eq!(c["consistency_undetermined"], json!(false));
    assert_eq!(c["relies_on_trusted_consistency"], json!(true));
    let trusted = |v: &Value| v["trusted_sat_refutations"].as_u64().unwrap();
    let without = ask("classify", &onto(plain), &[]);
    assert_eq!(trusted(&c), trusted(&without) + 3, "L against A, B and C");
    assert_eq!(c["completeness_guaranteed"], json!(false));
    let v = ask("consistent", &f, &[]);
    assert_eq!(v["consistent"], json!(true));
    assert_eq!(v["relies_on_trusted_consistency"], json!(true));
    let path = f.0.to_str().unwrap();
    for (sup, answer) in [("A", "no"), ("B", "no"), ("D", "yes")] {
        let (_, out, _) = run(&["subclass", path, "http://e/L", &format!("http://e/{sup}")]);
        assert_eq!(out.lines().next(), Some(answer), "{sup}");
    }
}
