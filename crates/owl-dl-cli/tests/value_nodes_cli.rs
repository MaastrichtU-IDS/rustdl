//! #915: a data value is not an individual, so no axiom about `owl:Thing` applies to it.
//! rustdl put `⊤ ⊑ {a}` on the values of a data property too, merged them all into `a`, and
//! called satisfiable classes unsatisfiable and consistent ontologies inconsistent. Every
//! expected answer follows from the Direct Semantics and is `HermiT`'s.

#![allow(clippy::unwrap_used)]

use std::process::Command;

fn run(name: &str, body: &str, args: &[&str], env: &[(&str, &str)]) -> (String, String) {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join(format!("value_nodes_{}_{name}.ofn", std::process::id()));
    let text = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/o>\n\
         Declaration(Class(:U)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(NamedIndividual(:a))\n{body}\n)\n"
    );
    std::fs::write(&path, text).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    let (cmd, rest) = args.split_first().unwrap();
    let c = c.arg(cmd).arg(&path).args(rest);
    let out = c.envs(env.iter().copied()).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_owned();
    (text(&out.stdout), text(&out.stderr))
}

const DEFAULT: &[(&str, &str)] = &[];
/// Ways to classify. All but the last three are defaults or documented options; those reach
/// an engine that the defaults do not: the main tableau for a wedge `Sat`, the wedge with
/// anywhere blocking, the replay of a stored graph.
const CLASSIFY: &[Env] = &[
    DEFAULT,
    &[("RUSTDL_WEDGE_DISTRUST_INVALID", "0")],
    &[("RUSTDL_WEDGE_DISTRUST_INVALID", "2")],
    &[("RUSTDL_CLASSIFY_TBOX_INDIVIDUALS", "1")],
    &[("RUSTDL_SHARED_MODEL", "0"), ("RUSTDL_SAT_INVERSE", "0")],
    &[
        ("RUSTDL_HYPERTABLEAU_TRUST_SAT", "0"),
        ("RUSTDL_WEDGE_CONSISTENCY", "0"),
    ],
    &[("RUSTDL_HYPER_DOUBLE_BLOCK", "0")],
    &[
        ("RUSTDL_SNAPSHOT_CAPTURE", "1"),
        ("RUSTDL_WEDGE_DISTRUST_INVALID", "0"),
    ],
];
const MAIN_TABLEAU: &[(&str, &str)] = &[("RUSTDL_WEDGE_CONSISTENCY", "0")];

fn json(name: &str, body: &str, cmd: &str, env: &[(&str, &str)]) -> serde_json::Value {
    // No limit: a debug build on a busy machine is slow.
    let no_limit = ["--pair-timeout-ms", "0", "--global-timeout-ms", "0"];
    let args = [&[cmd, "--json"], &no_limit[..]].concat();
    let (out, err) = run(name, body, &args, env);
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{name} {cmd}: {e}: {err}"))
}

type Env = &'static [(&'static str, &'static str)];

/// Whether each entry point calls `U` satisfiable, by the name of the entry point.
fn satisfiable(name: &str, body: &str) -> Vec<(String, bool)> {
    satisfiable_in(name, body, CLASSIFY)
}

fn satisfiable_in(name: &str, body: &str, classify: &[Env]) -> Vec<(String, bool)> {
    let u = "http://t/U";
    let mut got = vec![
        (
            "sat".to_owned(),
            run(name, body, &["sat", u], DEFAULT).0 == "sat",
        ),
        (
            "subclass".to_owned(),
            run(name, body, &["subclass", u, "http://t/B"], DEFAULT)
                .0
                .starts_with("no"),
        ),
    ];
    for env in classify {
        let v = json(name, body, "classify", env);
        let empty = v["unsatisfiable"].as_array().unwrap();
        let sat = v["consistent"] == true && !empty.contains(&serde_json::json!(u));
        got.push((format!("classify {env:?}"), sat));
    }
    got
}

/// Whether each entry point calls the ontology consistent.
fn consistent(name: &str, body: &str) -> Vec<(String, bool)> {
    consistent_in(name, body, CLASSIFY)
}

fn consistent_in(name: &str, body: &str, classify: &[Env]) -> Vec<(String, bool)> {
    let mut got = Vec::new();
    for env in [DEFAULT, MAIN_TABLEAU] {
        let (out, _) = run(name, body, &["consistent"], env);
        got.push((format!("consistent {env:?}"), out.starts_with("consistent")));
        // It reports an inconsistent ontology as an error.
        let (out, err) = run(name, body, &["realize", "--json"], env);
        let bad = err.contains("ontology is inconsistent;");
        assert_eq!(out.is_empty(), bad, "{name}: {err}");
        got.push((format!("realize {env:?}"), !bad));
    }
    for env in classify {
        let v = json(name, body, "classify", env);
        got.push((format!("classify {env:?}"), v["consistent"] == true));
    }
    got
}

fn check(name: &str, got: &[(String, bool)], want: bool) {
    let wrong: Vec<_> = got.iter().filter(|(_, g)| *g != want).collect();
    assert!(wrong.is_empty(), "{name}: expected {want}, got {wrong:?}");
}

const D: &str = "Declaration(DataProperty(:d)) Declaration(DataProperty(:e))
    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))";
const ONE_THING: &str = "SubClassOf(owl:Thing ObjectOneOf(:a))";

/// Ways to say that there are at most as many individuals as the second entry.
fn small_domains() -> Vec<(&'static str, usize, &'static str)> {
    vec![
        ("nominal", 1, ONE_THING),
        ("union", 2, "SubClassOf(owl:Thing ObjectOneOf(:a :b))"),
        (
            "complement",
            1,
            "SubClassOf(ObjectComplementOf(:C) ObjectOneOf(:a)) SubClassOf(:C ObjectOneOf(:a))",
        ),
        (
            "named_thing",
            1,
            "EquivalentClasses(:W owl:Thing) SubClassOf(:W ObjectOneOf(:a))",
        ),
        (
            "universal_role",
            1,
            "SubClassOf(owl:Thing ObjectAllValuesFrom(owl:topObjectProperty ObjectOneOf(:a)))",
        ),
        (
            "maximum",
            1,
            "SubClassOf(owl:Thing ObjectHasValue(:r :a))
             SubClassOf(owl:Thing ObjectMaxCardinality(1 ObjectInverseOf(:r)))",
        ),
        (
            "inverse_functional",
            1,
            "SubClassOf(owl:Thing ObjectHasValue(:r :a)) InverseFunctionalObjectProperty(:r)",
        ),
        (
            "reflexive",
            1,
            "ReflexiveObjectProperty(:r) ObjectPropertyRange(:r ObjectOneOf(:a))",
        ),
        (
            "domain",
            1,
            "ReflexiveObjectProperty(:r) ObjectPropertyDomain(:r ObjectOneOf(:a))",
        ),
    ]
}

/// Class expressions that give an element more than `n` values, `n <= 2`. Which engine meets
/// them, and whether it makes a node for each value, depends on how they are written.
fn many_values(n: usize) -> Vec<(&'static str, Vec<String>)> {
    let several = |values: [&str; 3], form: fn(&str) -> String| {
        let values = &values[..=n];
        values.iter().map(|v| form(v)).collect()
    };
    let integers = [
        "\"0\"^^xsd:integer",
        "\"1\"^^xsd:integer",
        "\"2\"^^xsd:integer",
    ];
    let datatypes = ["\"0\"^^xsd:integer", "\"true\"^^xsd:boolean", "\"x\""];
    let one_of = |v: &str| format!("DataSomeValuesFrom(:d DataOneOf({v}))");
    let has_value = |v: &str| format!("DataHasValue(:d {v})");
    vec![
        ("one_of", several(integers, one_of)),
        ("has_value", several(integers, has_value)),
        ("datatypes", several(datatypes, has_value)),
        ("count", vec![format!("DataMinCardinality({} :d)", n + 1)]),
        (
            "count_in",
            vec![format!("DataMinCardinality({} :d xsd:integer)", n + 1)],
        ),
    ]
}

/// The ways to classify with a small domain: every one with the first, to save time.
fn ways(domain: &str) -> &'static [Env] {
    if domain == "nominal" {
        CLASSIFY
    } else {
        &CLASSIFY[..1]
    }
}

#[test]
fn a_class_may_have_more_values_than_there_are_individuals() {
    for (domain_name, n, domain) in small_domains() {
        for (form, values) in many_values(n) {
            let axioms = values.iter().map(|v| format!("SubClassOf(:U {v})\n"));
            let body = format!("{D}\n{domain}\n{}", axioms.collect::<String>());
            let name = format!("u_{domain_name}_{form}");
            check(
                &name,
                &satisfiable_in(&name, &body, ways(domain_name)),
                true,
            );
        }
    }
}

#[test]
fn an_individual_may_have_more_values_than_there_are_individuals() {
    for (domain_name, n, domain) in small_domains() {
        for (form, values) in many_values(n) {
            let axioms = values.iter().map(|v| format!("ClassAssertion({v} :a)\n"));
            let body = format!("{D}\n{domain}\n{}", axioms.collect::<String>());
            let name = format!("a_{domain_name}_{form}");
            check(&name, &consistent_in(&name, &body, ways(domain_name)), true);
        }
    }
}

/// A value satisfies no class, so nothing about classes can go wrong at one.
#[test]
fn no_axiom_on_every_individual_reaches_a_value() {
    for (name, axioms) in [
        // The value would be in `B` and, through the range, in `¬B`.
        (
            "object_range",
            "SubClassOf(owl:Thing ObjectSomeValuesFrom(ObjectInverseOf(:r) ObjectOneOf(:a)))
             SubClassOf(owl:Thing ObjectMaxCardinality(1 ObjectInverseOf(:r)))
             SubClassOf(ObjectOneOf(:a) ObjectMaxCardinality(1 :r))",
        ),
        // A rule reads the value of a data property but names no individual with it.
        (
            "swrl",
            "SubClassOf(owl:Thing ObjectOneOf(:a))
             DLSafeRule(Body(DataPropertyAtom(:d Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#v>)))
                        Head(ClassAtom(:C Variable(<urn:swrl:var#x>))))",
        ),
    ] {
        let has: String = [0, 1]
            .map(|v| format!("DataSomeValuesFrom(:d DataOneOf(\"{v}\"^^xsd:integer))"))
            .map(|c| format!("SubClassOf(:U {c}) ClassAssertion({c} :a)\n"))
            .concat();
        let body = format!("{D}\n{axioms}\n{has}");
        check(name, &consistent(&format!("c_{name}"), &body), true);
        check(name, &satisfiable(&format!("s_{name}"), &body), true);
    }
}

/// OWL 2 DL forbids a name for both kinds of property. The filler then tells them apart.
#[test]
fn a_property_of_both_kinds_still_has_values() {
    let body = format!(
        "{D}\nDeclaration(DataProperty(:p)) Declaration(ObjectProperty(:p))\n{ONE_THING}
         SubClassOf(:U DataSomeValuesFrom(:p DataOneOf(\"0\"^^xsd:integer)))
         SubClassOf(:U DataSomeValuesFrom(:p DataOneOf(\"1\"^^xsd:integer)))"
    );
    check("punned", &satisfiable("punned", &body), true);
}

/// What does speak of values still acts on them, with a small domain and without one.
#[test]
fn a_clash_between_values_is_still_found() {
    let zero_one = "SubClassOf(:U DataHasValue(:d \"0\"^^xsd:integer))
                    SubClassOf(:U DataHasValue(:d \"1\"^^xsd:integer))";
    let one_to = |hi: u32| {
        format!(
            "DatatypeRestriction(xsd:integer xsd:minInclusive \"1\"^^xsd:integer \
             xsd:maxInclusive \"{hi}\"^^xsd:integer)"
        )
    };
    let zero = "SubClassOf(:U DataHasValue(:d \"0\"^^xsd:integer))";
    for (name, axioms) in [
        (
            "functional",
            format!("FunctionalDataProperty(:d) {zero_one}"),
        ),
        (
            "functional_sub_property",
            "FunctionalDataProperty(:d) SubDataPropertyOf(:e :d)
             SubClassOf(:U DataHasValue(:d \"0\"^^xsd:integer))
             SubClassOf(:U DataHasValue(:e \"1\"^^xsd:integer))"
                .to_owned(),
        ),
        (
            "maximum",
            format!("SubClassOf(:U DataMaxCardinality(1 :d)) {zero_one}"),
        ),
        (
            "range",
            format!("DataPropertyRange(:d {}) {zero}", one_to(3)),
        ),
        (
            "global_filter",
            format!(
                "SubClassOf(owl:Thing DataAllValuesFrom(:d {})) {zero}",
                one_to(3)
            ),
        ),
        (
            "filter",
            format!("SubClassOf(:U DataAllValuesFrom(:d {})) {zero}", one_to(3)),
        ),
        (
            "empty_range",
            format!("SubClassOf(:U DataSomeValuesFrom(:d {}))", one_to(0)),
        ),
        (
            "too_many",
            format!("SubClassOf(:U DataMinCardinality(4 :d {}))", one_to(3)),
        ),
        (
            "disjoint",
            format!(
                "DisjointDataProperties(:d :e) {zero}
                 SubClassOf(:U DataHasValue(:e \"0\"^^xsd:integer))"
            ),
        ),
        (
            "value_and_not",
            format!(
                "{zero} SubClassOf(:U ObjectComplementOf(DataHasValue(:d \"0\"^^xsd:integer)))"
            ),
        ),
        (
            "domain",
            format!("DataPropertyDomain(:d :B) DisjointClasses(:U :B) {zero}"),
        ),
    ] {
        for (small, domain) in [("one", ONE_THING), ("any", "")] {
            let body = format!("{D}\n{domain}\n{axioms}");
            let name = format!("{name}_{small}");
            check(&name, &satisfiable(&name, &body), false);
        }
    }
}

/// An axiom about `owl:Thing` still holds for every individual, also one next to a value or
/// one that has it.
#[test]
fn a_clash_between_individuals_is_still_found() {
    let zero = "SubClassOf(:U DataHasValue(:d \"0\"^^xsd:integer))";
    for (name, axioms) in [
        (
            "merge",
            format!(
                "{ONE_THING} DisjointClasses(:U :C) SubClassOf(:U ObjectSomeValuesFrom(:r :C))"
            ),
        ),
        (
            "every_successor",
            "SubClassOf(owl:Thing ObjectUnionOf(:B :C)) SubClassOf(:B owl:Nothing)
             SubClassOf(:U ObjectAllValuesFrom(:r ObjectComplementOf(:C)))
             SubClassOf(:U ObjectSomeValuesFrom(:r owl:Thing))"
                .to_owned(),
        ),
        (
            "the_source",
            "SubClassOf(owl:Thing DataMaxCardinality(1 :d))
             SubClassOf(:U DataHasValue(:d \"1\"^^xsd:integer))"
                .to_owned(),
        ),
    ] {
        let body = format!("{D}\n{axioms}\n{zero}");
        check(name, &satisfiable(&format!("i_{name}"), &body), false);
    }
    for (name, axioms) in [
        ("functional", "FunctionalDataProperty(:d)"),
        ("two_individuals", "DifferentIndividuals(:a :b)"),
    ] {
        let has: String = [0, 1]
            .map(|v| format!("DataPropertyAssertion(:d :a \"{v}\"^^xsd:integer)\n"))
            .concat();
        let body = format!("{D}\n{ONE_THING}\n{axioms}\n{has}");
        check(name, &consistent(&format!("j_{name}"), &body), false);
    }
}
