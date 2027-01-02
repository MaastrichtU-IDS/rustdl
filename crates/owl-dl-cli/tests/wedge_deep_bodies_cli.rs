//! #892 `RUSTDL_WEDGE_DEEP_BODIES`, off by default: a wedge model is checked, too, where an axiom
//! reads two or more steps. Every expected answer is `HermiT`'s.

#![allow(clippy::unwrap_used)]

mod early;

use std::process::Command;

fn run(cmd: &str, name: &str, body: &str, env: &[(&str, &str)]) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("deep_{}_{name}.ofn", std::process::id()));
    std::fs::write(
        &path,
        format!("Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<http://t/x>\n{body}\n)\n"),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    c.args([cmd, "--json"]);
    if cmd == "classify" {
        // No limit: a debug build on a busy machine is slow.
        c.args(["--pair-timeout-ms", "0", "--global-timeout-ms", "0"]);
    }
    // Nor one for the consistency check.
    c.env("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "0");
    c.arg(&path).envs(env.iter().copied());
    let out = early::output(&mut c);
    std::fs::remove_file(&path).unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{name}: {e}: {}", String::from_utf8_lossy(&out.stderr)))
}

const ON: &[(&str, &str)] = &[("RUSTDL_WEDGE_DEEP_BODIES", "1")];
const OFF: &[(&str, &str)] = &[];

fn has(v: &serde_json::Value, sub: &str, sup: &str) -> bool {
    let pair = serde_json::json!([format!("http://t/{sub}"), format!("http://t/{sup}")]);
    v["direct_subsumptions"].as_array().unwrap().contains(&pair)
}

fn count(v: &serde_json::Value, key: &str) -> u64 {
    let counts = &v["wedge_block_validation"];
    counts[key].as_u64().unwrap_or_else(|| panic!("{key}: {v}"))
}

/// Judged in full, and not cut.
fn is_sure(name: &str, v: &serde_json::Value) {
    assert_eq!(v["incomplete"], false, "{name}: {v}");
    assert_eq!(count(v, "deep_unjudged"), 0, "{name}: {v}");
    assert_eq!(count(v, "unvalidatable"), 0, "{name}: {v}");
}

const DEEP3: &str = include_str!("fixtures/wedge_distrust_invalid/deep3.txt");
const ROLE2: &str = include_str!("fixtures/wedge_distrust_invalid/role2.txt");
/// What [`DEEP3`] reads.
const BODY: &str =
    "ObjectSomeValuesFrom(:U ObjectSomeValuesFrom(:W0 ObjectSomeValuesFrom(:W1 :DB0)))";

fn replaced(body: &str, from: &str, to: &str) -> String {
    let changed = body.replace(from, to);
    assert_ne!(changed, body, "{from}");
    changed
}

/// Name, an ontology in which `C` is empty, and a change after which it is not.
fn cases() -> Vec<(&'static str, String, [&'static str; 2])> {
    let beside = "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectOneOf(:i)))
        SubClassOf(:DB0 ObjectSomeValuesFrom(:q ObjectOneOf(:i)))";
    let subrole = "ObjectSomeValuesFrom(:UU ObjectSomeValuesFrom(:W0
        ObjectSomeValuesFrom(:WW :DB0)))";
    let inverse = "ObjectSomeValuesFrom(:U ObjectSomeValuesFrom(ObjectInverseOf(:I)
        ObjectSomeValuesFrom(:W1 :DB0)))";
    let to_no_class = [
        "ObjectSomeValuesFrom(:W1 :DB0)))",
        "ObjectSomeValuesFrom(:W1 :NO)))",
    ];
    vec![
        ("deep3", DEEP3.to_owned(), to_no_class),
        (
            "role2",
            ROLE2.to_owned(),
            ["(:W0 owl:Thing)", "(:W1 owl:Thing)"],
        ),
        ("nominal", format!("{DEEP3} {beside}"), to_no_class),
        (
            "subrole",
            replaced(DEEP3, BODY, subrole)
                + "SubObjectPropertyOf(:U :UU) SubObjectPropertyOf(:W1 :WW)",
            ["Of(:W1 :WW)", "Of(:WW :W1)"],
        ),
        (
            "inverse",
            replaced(DEEP3, BODY, inverse) + "InverseObjectProperties(:I :W0)",
            ["InverseObjectProperties(", "SubObjectPropertyOf("],
        ),
        (
            "minimum",
            replaced(
                DEEP3,
                "(:DA0 ObjectSomeValuesFrom(:W1 :DB0))",
                "(:DA0 ObjectMinCardinality(2 :W1 :DB0))",
            ),
            to_no_class,
        ),
        (
            "maximum",
            replaced(
                DEEP3,
                "ObjectAllValuesFrom(:R :Z)",
                "ObjectMaxCardinality(0 :R :C)",
            ),
            ["ObjectMaxCardinality(0", "ObjectMaxCardinality(1"],
        ),
    ]
}

/// The changed ontologies come first: there the model is right, and a repair that invents
/// something would show.
#[test]
fn an_empty_class_behind_a_deep_body_is_found_and_none_is_invented() {
    early::off();
    for (name, body, [from, to]) in cases() {
        let v = run("classify", name, &replaced(&body, from, to), ON);
        assert_eq!(v["unsatisfiable"], serde_json::json!([]), "{name}: {v}");
        assert_eq!(count(&v, "invalid"), 0, "{name}: {v}");
        is_sure(name, &v);

        let v = run("classify", name, &body, ON);
        assert_eq!(
            v["unsatisfiable"],
            serde_json::json!(["http://t/C"]),
            "{name}: {v}"
        );
        assert!(count(&v, "invalid") > 0, "{name}: {v}");
        is_sure(name, &v);

        // By default it is missed. The model is counted, and nothing else says so.
        let v = run("classify", name, &body, OFF);
        assert_eq!(v["unsatisfiable"], serde_json::json!([]), "{name}: {v}");
        assert!(count(&v, "unvalidatable") > 0, "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        for key in ["completed", "deep_unjudged"] {
            assert!(v["wedge_block_validation"][key].is_null(), "{name}: {v}");
        }
    }
}

/// An individual in the empty class.
#[test]
fn an_inconsistency_behind_a_deep_body_is_found() {
    early::off();
    let body = format!("{ROLE2} ClassAssertion(:C :i)");
    let control = replaced(&body, "(:W0 owl:Thing)", "(:W1 owl:Thing)");
    for (body, consistent) in [(&control, true), (&body, false)] {
        for cmd in ["consistent", "classify"] {
            let v = run(cmd, "individual", body, ON);
            assert_eq!(v["consistent"], consistent, "{cmd}: {v}");
            is_sure(cmd, &v);
        }
    }
    let v = run("consistent", "individual_off", &body, OFF);
    assert_eq!(v["consistent"], true, "{v}");
}

/// `C10` has an endless chain of `r1⁻`-successors, `C8 ⊑ ≤1 r0` and `r1 ⊑ r0`, and `C7` asks for
/// a `C0` two `r0`-steps away, so `C10 ⊑ C0`.
const FRAME: &str = "SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :C10))
    SubClassOf(:C10 ObjectAllValuesFrom(:r0 :C8)) SubClassOf(:C8 :C7)
    SubClassOf(:C7 ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r0 :C0)))
    SubObjectPropertyOf(:r1 :r0) SubClassOf(:C8 ObjectMaxCardinality(1 :r0))";

/// One deep body about other names, which left every model of the ontology unchecked.
#[test]
fn an_unrelated_deep_body_hides_nothing() {
    early::off();
    let deep = "SubClassOf(:A ObjectSomeValuesFrom(:r :A))
        SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)) :D)";
    let body = format!("{FRAME} {deep}");
    for (from, to) in [
        ("MaxCardinality(1", "MaxCardinality(2"),
        ("SubObjectPropertyOf(:r1 :r0)", ""),
    ] {
        let v = run("classify", "frame_control", &replaced(&body, from, to), ON);
        assert!(!has(&v, "C10", "C0"), "{v}");
        is_sure("frame_control", &v);
    }
    let v = run("classify", "frame", &body, ON);
    assert!(has(&v, "C10", "C0"), "{v}");
    is_sure("frame", &v);
    let v = run("classify", "frame_off", &body, OFF);
    assert!(!has(&v, "C10", "C0"), "{v}");
}

/// The chain hides `E`, which the check adds to the graph. `A ⊑ E` and `A ⊑ F` hold, `A ⊑ G` does
/// not: the disjunction of the last step is a choice, whichever the added label meets.
#[test]
fn a_model_completed_with_labels_gives_the_right_answers() {
    early::off();
    let step = |end: &str| {
        let mut body = end.to_owned();
        for _ in 0..4 {
            body = format!("ObjectSomeValuesFrom(:r {body})");
        }
        body
    };
    let body = format!(
        "SubClassOf(:A ObjectSomeValuesFrom(:r :A)) SubClassOf(:A ObjectSomeValuesFrom(:s :B))
         SubClassOf({} :E) SubClassOf(:E :F) SubClassOf(:E ObjectUnionOf(:G :H))
         SubClassOf({} :I)",
        step("ObjectSomeValuesFrom(:s :B)"),
        step("ObjectSomeValuesFrom(:s :G)")
    );
    let v = run("classify", "completed", &body, ON);
    assert!(count(&v, "completed") > 0, "{v}");
    assert!(has(&v, "A", "E") && has(&v, "E", "F"), "{v}");
    assert_eq!(v["direct_subsumptions"].as_array().unwrap().len(), 2, "{v}");
    assert_eq!(v["unsatisfiable"], serde_json::json!([]), "{v}");
    is_sure("completed", &v);
}

/// `realize` prunes with the consistency check's model.
#[test]
fn realize_keeps_its_types() {
    early::off();
    for (name, body) in [("frame", FRAME.to_owned()), ("deep3", DEEP3.to_owned())] {
        let class = if name == "frame" { "C10" } else { "P" };
        let body = format!(
            "{body} ClassAssertion(:{class} :i)
             SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)) :D)"
        );
        let [on, off] = [ON, OFF].map(|env| run("realize", &format!("realize_{name}"), &body, env));
        let types = on.to_string();
        assert!(types.contains(&format!("http://t/{class}")), "{name}: {on}");
        assert_eq!(
            types.contains("http://t/C0"),
            name == "frame",
            "{name}: {on}"
        );
        assert_eq!(on["incomplete"], off["incomplete"], "{name}: {on}");
    }
}
