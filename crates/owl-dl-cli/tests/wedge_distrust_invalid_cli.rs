//! #896 `RUSTDL_WEDGE_DISTRUST_INVALID`, on by default: a wedge `Sat` whose graph is not a
//! model is no evidence. Every expected answer is `HermiT`'s.
//!
//! The frame: `C10` has an endless chain of `r1⁻`-successors of its own kind, each passes
//! `C8 ⊑ ≤1 r0` back over `r1 ⊑ r0`, and `C7` asks for a `C0` some `r0`-steps away, so the
//! chain itself must carry `C0`. The wedge closes the chain by a block whose copy breaks
//! the maximum.

#![allow(clippy::unwrap_used)]

use std::process::Command;

fn run(
    cmd: &str,
    name: &str,
    body: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("distrust_{}_{name}.ofn", std::process::id()));
    std::fs::write(
        &path,
        format!("Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/x>\n{body}\n)\n"),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    // On by default since the version after 0.9.0; they answer before the engine under test.
    c.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    let out = c
        .args([cmd, "--json"])
        .args(args)
        .arg(&path)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{name}: {e}: {}", String::from_utf8_lossy(&out.stderr)))
}

/// No limit: a debug build on a busy machine can need over a second for depth 4.
const UNLIMITED: &[&str] = &["--pair-timeout-ms", "0", "--global-timeout-ms", "0"];
const DEFAULT: &[(&str, &str)] = &[];
const ON: &[(&str, &str)] = &[("RUSTDL_WEDGE_DISTRUST_INVALID", "1")];
/// As before 0.9.0.
const OFF: &[(&str, &str)] = &[("RUSTDL_WEDGE_DISTRUST_INVALID", "0")];
/// Without the wedge's second search: every invalid model goes to the main tableau.
const NO_REPAIR: (&str, &str) = ("RUSTDL_WEDGE_INVALID_REPAIR", "0");
/// With the check on the unravelled model.
const ON2: &[(&str, &str)] = &[("RUSTDL_WEDGE_DISTRUST_INVALID", "2")];

fn classify(name: &str, body: &str, env: &[(&str, &str)]) -> serde_json::Value {
    run("classify", name, body, UNLIMITED, env)
}

fn has(v: &serde_json::Value, sub: &str, sup: &str) -> bool {
    let pair = serde_json::json!([format!("http://t/{sub}"), format!("http://t/{sup}")]);
    v["direct_subsumptions"].as_array().unwrap().contains(&pair)
}

fn unsat(v: &serde_json::Value) -> Vec<&str> {
    let list = v["unsatisfiable"].as_array().unwrap();
    list.iter().map(|c| c.as_str().unwrap()).collect()
}

fn distrusted(v: &serde_json::Value, key: &str) -> u64 {
    v["wedge_block_validation"]["distrusted"][key]
        .as_u64()
        .unwrap()
}

/// How the maximum reaches the chain.
#[derive(Clone, Copy, Debug)]
enum Form {
    /// `r1 ⊑ r0`, `≤1 r0`.
    Subrole,
    /// One role, with its inverse.
    Plain,
    /// `r1 ⊑ r0`, `r0` functional.
    Functional,
}

const FORMS: [Form; 3] = [Form::Subrole, Form::Plain, Form::Functional];

/// The frame with `C0` `depth` `r0`-steps from `C7`.
fn frame(form: Form, depth: usize) -> String {
    let mut goal = ":C0".to_owned();
    for _ in 0..depth {
        goal = format!("ObjectSomeValuesFrom(:r0 {goal})");
    }
    let step = if matches!(form, Form::Plain) {
        "r0"
    } else {
        "r1"
    };
    let hierarchy = if matches!(form, Form::Plain) {
        ""
    } else {
        "SubObjectPropertyOf(:r1 :r0)"
    };
    let max = if matches!(form, Form::Functional) {
        "FunctionalObjectProperty(:r0)"
    } else {
        "SubClassOf(:C8 ObjectMaxCardinality(1 :r0))"
    };
    format!(
        "SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:{step}) :C10))
         SubClassOf(:C10 ObjectAllValuesFrom(:r0 :C8))
         SubClassOf(:C8 :C7) SubClassOf(:C7 {goal}) {hierarchy} {max}"
    )
}

/// The second form of the issue.
const MIN_C2: &str = include_str!("fixtures/wedge_distrust_invalid/min_c2.txt");
/// #892: the violation shows only on the unravelled model.
const DEEP3: &str = include_str!("fixtures/wedge_distrust_invalid/deep3.txt");
const MERGED_BLOCKER: &str = include_str!("fixtures/wedge_distrust_invalid/merged_blocker.txt");
const ROLE2: &str = include_str!("fixtures/wedge_distrust_invalid/role2.txt");

/// `i1` is a `C5`.
const REALIZE_GAIN: &str = include_str!("fixtures/wedge_distrust_invalid/realize_gain.txt");
const CUT_PAIR: &str = include_str!("fixtures/wedge_distrust_invalid/cut_pair.txt");
const SAME_TIER: &str = include_str!("fixtures/wedge_distrust_invalid/same_tier.txt");

#[test]
fn the_lost_subsumption_is_found_at_every_depth() {
    for form in FORMS {
        for depth in 1..=4 {
            let name = format!("{form:?}{depth}");
            let v = classify(&name, &frame(form, depth), DEFAULT);
            assert!(has(&v, "C10", "C0"), "{name}: {v}");
            assert!(unsat(&v).is_empty(), "{name}: {v}");
            assert_eq!(v["incomplete"], false, "{name}: {v}");
            assert_eq!(distrusted(&v, "undecided"), 0, "{name}: {v}");
        }
    }
    let v = classify("min_c2", MIN_C2, DEFAULT);
    assert!(has(&v, "C10", "C2"), "{v}");
}

/// Switched off: the miss and no sign of it. By default both are found, as above, and the
/// default is `=1` exactly.
#[test]
fn on_by_default_and_switched_off_as_before() {
    for (name, body, sup) in [
        ("off_c0", frame(Form::Subrole, 2), "C0"),
        ("off_c2", MIN_C2.to_owned(), "C2"),
    ] {
        let v = classify(name, &body, OFF);
        assert!(!has(&v, "C10", sup), "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        assert!(v.get("wedge_block_validation").is_none(), "{name}: {v}");
        // Whether a repair or the main tableau replaced the model can depend on the load, so the
        // counts are left out.
        let answers = |env| {
            let mut v = classify(name, &body, env);
            let counts = v.as_object_mut().unwrap().remove("wedge_block_validation");
            assert!(counts.is_some_and(|c| c["invalid"] != 0), "{name}: {v}");
            v
        };
        let v = answers(DEFAULT);
        assert!(has(&v, "C10", sup), "{name}: {v}");
        assert_eq!(v, answers(ON), "{name}");
    }
    for (name, body) in [("off_deep3", DEEP3), ("off_role2", ROLE2)] {
        // The check cannot judge these.
        for env in [OFF, DEFAULT] {
            assert!(unsat(&classify(name, body, env)).is_empty(), "{name}");
        }
    }
}

/// The default beside the other settings and limits: the subsumption is still found, nothing is
/// cut, and the check still ran.
#[test]
fn the_default_check_works_beside_the_other_settings() {
    let body = frame(Form::Subrole, 2);
    for (key, value) in [
        ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1"),
        ("RUSTDL_WEDGE_BLOCK_VALIDATE", "0"),
        ("RUSTDL_WEDGE_INVALID_REPAIR", "0"),
        ("RUSTDL_WEDGE_DISTRUST_GAPS", "3"),
        ("RUSTDL_WEDGE_RECHECK_FLAGGED", "1"),
        ("RUSTDL_SHARED_MODEL", "1"),
        ("RUSTDL_SKIP_PROVEN_SEARCHES", "1"),
        ("RUSTDL_SAT_INVERSE", "0"),
        ("RUSTDL_SAT_INVERSE", "1"),
        ("RUSTDL_SAT_UNION", "0"),
        ("RUSTDL_SAT_UNION", "1"),
        ("RUSTDL_HYPERTABLEAU_TRUST_SAT", "0"),
        ("RUSTDL_UNSAT_VIA_LABELS", "0"),
        ("RUSTDL_LABEL_HEURISTIC", "0"),
    ] {
        let name = format!("beside_{key}_{value}");
        let v = classify(&name, &body, &[(key, value)]);
        assert!(has(&v, "C10", "C0"), "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        assert!(v.get("wedge_block_validation").is_some(), "{name}: {v}");
    }
    for limits in [
        ["--pair-timeout-ms", "0", "--global-timeout-ms", "60000"],
        ["--pair-timeout-ms", "60000", "--global-timeout-ms", "0"],
    ] {
        let v = run("classify", "limits", &body, &limits, DEFAULT);
        assert!(has(&v, "C10", "C0"), "{limits:?}: {v}");
        assert_eq!(v["incomplete"], false, "{limits:?}: {v}");
    }
}

/// The other surfaces: here they had the right answers before too (`consistent` already asks the
/// main tableau where a model has a block that is no equality), and they keep them.
#[test]
fn the_other_surfaces_keep_their_answers() {
    let frame = frame(Form::Subrole, 2);
    let empty = format!("{frame} DisjointClasses(:C10 :C0) ClassAssertion(:C10 :a)");
    let member = format!("{frame} ClassAssertion(:C10 :a)");
    for env in [DEFAULT, OFF] {
        for (cmd, args) in [("classify", UNLIMITED), ("consistent", &[])] {
            let v = run(cmd, "surface_empty", &empty, args, env);
            assert_eq!(v["consistent"], false, "{cmd}, {env:?}: {v}");
        }
        let v = run("consistent", "surface_member", &member, &[], env);
        assert_eq!(v["consistent"], true, "{env:?}: {v}");
        // `realize` refuses an inconsistent ontology.
        let refused = output(&["realize"], "surface_realize", &empty, env);
        assert!(refused.contains("ontology is inconsistent"), "{refused}");
    }
    // The individual is a nominal of the graph. Its model is invalid and prunes nothing.
    let types = |env| run("realize", "surface_types", &member, &[], env);
    let (with, without) = (types(DEFAULT), types(OFF));
    assert_eq!(with["individuals"], without["individuals"]);
    assert_eq!(with["incomplete"], false, "{with}");
    assert_eq!(without["witness_prune_active"], true, "{without}");
    assert_eq!(with["witness_prune_active"], false, "{with}");
}

/// `realize` and `consistent` read such models too, with every individual as a nominal: a type
/// is found that was missed, and a wrong model no longer proves consistency when the main
/// tableau is stopped.
#[test]
fn wrong_models_beside_individuals_are_not_used_by_realize_and_consistent() {
    let types = |env| run("realize", "realize_gain", REALIZE_GAIN, &[], env)["individuals"].clone();
    let gained = |v: &serde_json::Value| v.to_string().contains("http://t/C5");
    assert!(gained(&types(DEFAULT)));
    assert!(!gained(&types(OFF)));

    let member = format!(
        "{} ClassAssertion(:C10 :a0) ObjectPropertyAssertion(:q :a0 :a0)
         SubClassOf(:C7 ObjectUnionOf(:U0 :V0))",
        frame(Form::Subrole, 2)
    );
    let cut = ("RUSTDL_WEDGE_BLOCK_VERIFY_MS", "0");
    let off = [cut, OFF[0]];
    for (env, incomplete) in [(DEFAULT, false), (&[cut][..], true), (&off[..], false)] {
        let v = run("consistent", "recheck_cut", &member, &[], env);
        assert_eq!(v["incomplete"], incomplete, "{env:?}: {v}");
        assert_eq!(
            v["relies_on_trusted_consistency"],
            env.len() == 2,
            "{env:?}: {v}"
        );
    }
}

/// The same frame as an empty class.
#[test]
fn the_lost_empty_class_is_found_at_every_depth() {
    for form in FORMS {
        for depth in 1..=4 {
            let name = format!("empty_{form:?}{depth}");
            let body = format!("{} DisjointClasses(:C10 :C0)", frame(form, depth));
            let v = classify(&name, &body, DEFAULT);
            assert_eq!(unsat(&v), ["http://t/C10"], "{name}: {v}");
            assert_eq!(v["incomplete"], false, "{name}: {v}");
        }
    }
}

/// #892. Without the check on the unravelled model these exits are `unvalidatable`: they
/// stay trusted, are counted, and do not make the result `incomplete`.
#[test]
fn a_violation_beyond_one_block_is_found() {
    for (name, body) in [("deep3", DEEP3), ("role2", ROLE2)] {
        let v = classify(name, body, ON);
        assert!(unsat(&v).is_empty(), "{name}: {v}");
        assert_eq!(v["wedge_block_validation"]["unvalidatable"], 1, "{name}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        let v = classify(name, body, ON2);
        assert_eq!(unsat(&v), ["http://t/C"], "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        assert_eq!(v["wedge_block_validation"]["unvalidatable"], 0, "{name}");
    }
}

/// The blocker was merged into another node, which `block_validate` does not judge: the
/// check on the unravelled model reads the survivor.
#[test]
fn a_blocker_merged_away_is_checked() {
    let v = classify("merged_blocker", MERGED_BLOCKER, ON2);
    let group = &v["equivalent_groups"][0];
    assert_eq!(group.as_array().map(Vec::len), Some(3), "{v}");
    assert_eq!(v["wedge_block_validation"]["unvalidatable"], 0, "{v}");
    let v = classify("merged_blocker_off", MERGED_BLOCKER, OFF);
    assert_eq!(v["equivalent_groups"], serde_json::json!([]), "{v}");
}

/// The same graphs with the violated clause made harmless: a model, and not dropped.
#[test]
fn a_model_beyond_one_block_is_kept() {
    for (name, body, from, to) in [
        (
            "deep3_ctl",
            DEEP3,
            "ObjectSomeValuesFrom(:W1 :DB0)))",
            "ObjectSomeValuesFrom(:W1 :NO)))",
        ),
        ("role2_ctl", ROLE2, "(:W0 owl:Thing)", "(:W1 owl:Thing)"),
    ] {
        let changed = body.replace(from, to);
        assert_ne!(changed, body, "{name}");
        let v = classify(name, &changed, ON2);
        assert!(unsat(&v).is_empty(), "{name}: {v}");
        assert_eq!(v["wedge_block_validation"]["invalid"], 0, "{name}: {v}");
        assert_eq!(
            v["wedge_block_validation"]["unvalidatable"], 0,
            "{name}: {v}"
        );
        assert_eq!(v["incomplete"], false, "{name}: {v}");
    }
}

/// No entailment, so none may appear, and nothing is cut.
#[test]
fn the_controls_stay_clean() {
    for form in FORMS {
        for depth in 1..=4 {
            // `C10` may avoid `C0` once the maximum is gone or is two, or, with a
            // hierarchy, once the inclusion is gone.
            let full = frame(form, depth);
            let mut controls = Vec::new();
            match form {
                Form::Functional => {
                    controls.push(full.replace("FunctionalObjectProperty(:r0)", ""));
                }
                _ => controls.push(full.replace("MaxCardinality(1", "MaxCardinality(2")),
            }
            if !matches!(form, Form::Plain) {
                controls.push(full.replace("SubObjectPropertyOf(:r1 :r0)", ""));
            }
            for (i, body) in controls.iter().enumerate() {
                assert_ne!(*body, full);
                let name = format!("ctl_{form:?}{depth}_{i}");
                let v = classify(&name, &format!("{body} DisjointClasses(:C10 :C0)"), DEFAULT);
                assert!(unsat(&v).is_empty(), "{name}: {v}");
                let v = classify(&name, body, DEFAULT);
                assert!(!has(&v, "C10", "C0"), "{name}: {v}");
                assert_eq!(v["incomplete"], false, "{name}: {v}");
            }
        }
    }
}

/// The endless chain replaced by one of `n` steps: the wedge needs no block.
#[test]
fn a_finite_chain_has_a_model_and_nothing_is_dropped() {
    use std::fmt::Write as _;
    for n in 1..=4 {
        let mut chain =
            String::from("SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :E1))");
        for i in 1..=n {
            let _ = write!(chain, " SubClassOf(:E{i} :C8)");
            if i < n {
                let next = i + 1;
                let _ = write!(
                    chain,
                    " SubClassOf(:E{i} ObjectSomeValuesFrom(ObjectInverseOf(:r1) :E{next}))"
                );
            }
        }
        let full = frame(Form::Subrole, n);
        let body = full.replace(
            "SubClassOf(:C10 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :C10))",
            &chain,
        );
        assert_ne!(body, full);
        let name = format!("finite{n}");
        let v = classify(&name, &body, DEFAULT);
        // The last of the chain asks for the `C0`, `n` steps on: that is `C10`.
        assert!(has(&v, "C10", "C0"), "{name}: {v}");
        for i in 1..=n {
            assert!(!has(&v, &format!("E{i}"), "C0"), "{name}: {v}");
        }
        assert_eq!(distrusted(&v, "classes"), 0, "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
    }
}

/// `C0` defined: only the defined-superclass sweep asks this pair, and it reads the
/// labels that replaced the invalid ones.
#[test]
fn the_main_tableaus_labels_replace_the_invalid_ones() {
    let body = format!(
        "{} EquivalentClasses(:C0 ObjectIntersectionOf(:K :M))",
        frame(Form::Subrole, 2)
    );
    let v = classify("defined", &body, DEFAULT);
    assert!(has(&v, "C10", "C0"), "{v}");
}

/// `RUSTDL_SKIP_PROVEN_SEARCHES` (#898): a proven row is no wedge model, so it is never
/// dropped, and the frame beside it is still repaired.
#[test]
fn proven_rows_are_left_alone() {
    let body = format!(
        "{} SubClassOf(:A :B) SubClassOf(:B ObjectSomeValuesFrom(:s :D))
         SubClassOf(ObjectSomeValuesFrom(:s :D) :F)",
        frame(Form::Subrole, 2)
    );
    let alone = classify("rows_off", &body, ON);
    let both = [ON[0], ("RUSTDL_SKIP_PROVEN_SEARCHES", "1")];
    let v = classify("rows_on", &body, &both);
    assert!(has(&v, "C10", "C0") && has(&v, "B", "F"), "{v}");
    assert_eq!(v["direct_subsumptions"], alone["direct_subsumptions"]);
    assert_eq!(distrusted(&v, "classes"), 1, "{v}");
    let exits = |v: &serde_json::Value| v["wedge_block_validation"]["sat_exits"].as_u64();
    assert!(exits(&v) < exits(&alone), "no row was proven: {v}");
}

/// Both the class's label model and the pair's countermodel are invalid here.
#[test]
fn a_pair_refuted_by_an_invalid_model_is_decided_again() {
    let v = classify("pair", &frame(Form::Subrole, 2), &[ON[0], NO_REPAIR]);
    assert_eq!(distrusted(&v, "classes"), 1, "{v}");
    assert_eq!(distrusted(&v, "pairs"), 1, "{v}");
    assert_eq!(repaired(&v), 0, "{v}");
}

fn repaired(v: &serde_json::Value) -> u64 {
    v["wedge_block_validation"]["repaired"].as_u64().unwrap()
}

/// The wedge's second search settles some of these by itself, and says so. The answers are
/// those of the main tableau, for the entailed pair and for the control without it.
#[test]
fn the_second_search_changes_no_answer() {
    let mut settled = 0;
    for form in FORMS {
        for depth in 1..=4 {
            let full = frame(form, depth);
            let loose = full
                .replace("MaxCardinality(1", "MaxCardinality(2")
                .replace("FunctionalObjectProperty(:r0)", "");
            for (kind, body) in [("full", &full), ("loose", &loose)] {
                for (end, extra) in [("", ""), ("_empty", " DisjointClasses(:C10 :C0)")] {
                    let name = format!("second_{kind}_{form:?}{depth}{end}");
                    let body = format!("{body}{extra}");
                    let with = classify(&name, &body, ON);
                    let without = classify(&name, &body, &[ON[0], NO_REPAIR]);
                    for key in [
                        "direct_subsumptions",
                        "unsatisfiable",
                        "equivalent_groups",
                        "incomplete",
                    ] {
                        assert_eq!(with[key], without[key], "{name} {key}: {with}");
                    }
                    settled += repaired(&with);
                }
            }
        }
    }
    assert!(settled > 0, "the second search was never used");
}

/// A frame whose first model of `C6` is invalid, and whose class `C0` occurs in it.
const LOOP: &str = "SubObjectPropertyOf(:s ObjectInverseOf(:t)) SubObjectPropertyOf(:s :t)
    SubClassOf(:C6 ObjectSomeValuesFrom(ObjectInverseOf(:s) :C6))
    SubClassOf(:C6 ObjectAllValuesFrom(:s :C5)) SubClassOf(:C5 :C4)
    SubClassOf(:C4 ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:t ObjectIntersectionOf(:C4 :C0))))
    SubClassOf(:C5 ObjectMaxCardinality(1 :t)) SubClassOf(:C0 ObjectSomeValuesFrom(:r :C4))";

/// [`LOOP`]'s `C0` implies `DEF` by something the wedge's clauses
/// do not state: a repaired model of the clauses is then no answer, and neither are its
/// labels for another class.
#[test]
fn a_repaired_model_does_not_stand_for_what_the_clauses_leave_out() {
    const RANGE: &str = "DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"1\"^^xsd:integer)";
    let wide = |last: &str| {
        let ors =
            "ObjectUnionOf(:Aa :Ab :Ac) ObjectUnionOf(:Ba :Bb :Bc) ObjectUnionOf(:Ca :Cb :Cc)";
        format!(
            "SubClassOf(:C0 ObjectIntersectionOf({ors} {last}))
             SubClassOf(ObjectIntersectionOf({ors} {last}) :DEF)"
        )
    };
    for (name, stated, extra) in [
        (
            "covered",
            true,
            "SubClassOf(:C0 ObjectUnionOf(:Q :DEF)) DisjointClasses(:C0 :Q)".to_owned(),
        ),
        ("wide", false, wide("ObjectUnionOf(:Da :Db :Dc)")),
        (
            "count",
            false,
            format!(
                "SubClassOf(:C0 DataMinCardinality(3 :d))
                 SubClassOf(:C0 ObjectUnionOf(DataAllValuesFrom(:d {RANGE}) :DEF))"
            ),
        ),
        (
            "disjoint",
            false,
            "DisjointDataProperties(:d :e) SubClassOf(:C0 DataHasValue(:d \"1\"^^xsd:integer))
             SubClassOf(:C0 ObjectUnionOf(DataHasValue(:e \"1\"^^xsd:integer) :DEF))"
                .to_owned(),
        ),
    ] {
        let v = classify(name, &format!("{LOOP}\n{extra}"), ON);
        assert!(found_invalid(&v), "{name}: {v}");
        // (An `Unsat` of the second search counts as well.)
        assert!(repaired(&v) > 0 || !stated, "{name}: {v}");
        // (`C6 ⊑ C0`. The deferred clause hides `C0 ⊑ DEF`, and says so.)
        let found = has(&v, "C0", "DEF") || has(&v, "C6", "DEF");
        assert!(found, "{name}: {v}");
    }
}

fn found_invalid(v: &serde_json::Value) -> bool {
    v["wedge_block_validation"]["invalid"].as_u64().unwrap() > 0
}

/// With a nominal the check cannot say that a blocked model is right. So no graph is repaired or
/// lent (only an `Unsat` of the second search counts), and what the result rests on is never
/// swapped for a model whose missing `ABox` facts go unreported.
#[test]
fn a_model_with_a_nominal_is_decided_again_and_stays_blind() {
    let body = format!(
        "{}\nSubClassOf(:C0 ObjectSomeValuesFrom(:r :C7))
         SubClassOf(:C0 ObjectSomeValuesFrom(:p ObjectOneOf(:a)))
         ObjectPropertyAssertion(:p :a :b) ClassAssertion(:K :b)",
        frame(Form::Subrole, 2)
    );
    let v = classify("nominal", &body, DEFAULT);
    assert!(found_invalid(&v), "{v}");
    assert!(has(&v, "C10", "C0"), "{v}");
    let unjudged = &v["wedge_block_validation"]["unvalidatable"];
    assert!(unjudged.as_u64().unwrap() > 0, "{v}");
    assert_eq!(v["wedge_abox_blind"], true, "{v}");
}

/// Without the check it does nothing.
#[test]
fn the_second_search_needs_the_check() {
    let on = [OFF[0], ("RUSTDL_WEDGE_INVALID_REPAIR", "1")];
    let v = classify("repair_alone", &frame(Form::Subrole, 2), &on);
    assert!(!has(&v, "C10", "C0"), "{v}");
    assert!(v.get("wedge_block_validation").is_none(), "{v}");
}

/// The class probe is cut and the pair is one the tier walk never asks (`C0`, `C1` and `C2`
/// are in one tier): the invalid labels must still bring it up, as with the flag off.
#[test]
fn a_dropped_model_still_says_which_pairs_to_ask() {
    let limit = &["--pair-timeout-ms", "1000"];
    let v = run("classify", "same_tier", SAME_TIER, limit, DEFAULT);
    for (sub, sup) in [("C0", "C1"), ("C1", "C2")] {
        assert!(has(&v, sub, sup), "{sub} {sup}: {v}");
    }
}

/// The main tableau needs over 2 s and over 8 s for these (release build): the classes and
/// pairs stay open, and the result says so. With the flag off both read `incomplete: false`.
#[test]
fn a_cut_is_reported_as_incomplete() {
    for (name, body, pairs) in [
        ("cut_class", SAME_TIER, false),
        ("cut_pair", CUT_PAIR, true),
    ] {
        let v = run(
            "classify",
            name,
            body,
            &["--pair-timeout-ms", "200"],
            DEFAULT,
        );
        assert!(distrusted(&v, "undecided") > 0, "{name}: {v}");
        assert_eq!(distrusted(&v, "pairs") > 0, pairs, "{name}: {v}");
        assert_eq!(v["incomplete"], true, "{name}: {v}");
        // `HermiT` has no empty class: a failed check proves none.
        assert!(unsat(&v).is_empty(), "{name}: {v}");
    }
}

/// The review's frame: two `S0` successors in `P` and an `Sq` one below `R⁻`. The
/// violation shows only on the unravelled model, and `C` is empty.
const WIDE: &str = "SubClassOf(:C ObjectMinCardinality(2 :S0 :P))
    SubClassOf(:C ObjectSomeValuesFrom(:Sq :P))
    SubObjectPropertyOf(:Sq ObjectInverseOf(:R))
    DisjointClasses(:C :Z)
    SubClassOf(:P ObjectSomeValuesFrom(:U :A0))
    SubClassOf(:A0 ObjectSomeValuesFrom(:W0 :DA0))
    SubClassOf(ObjectSomeValuesFrom(:U ObjectSomeValuesFrom(:W0 owl:Thing))
        ObjectAllValuesFrom(:R :Z))
    SubClassOf(:C ObjectAllValuesFrom(:t ObjectComplementOf(:P)))
    SymmetricObjectProperty(:U)";

/// With enough subproperties of `U` the engine is not given the role hierarchy. A walk
/// that cannot match by it must not call the graph a model, which would also take away the
/// recheck.
#[test]
fn an_engine_blind_to_the_hierarchy_validates_nothing_by_unravelling() {
    use std::fmt::Write;
    let mut body = WIDE.to_owned();
    for i in 0..145 {
        write!(body, " SubObjectPropertyOf(:u{i} :U)").unwrap();
    }
    // The recheck's default limit of 50 ms can be too short on a busy machine; 0 is none.
    let recheck = [
        ("RUSTDL_WEDGE_RECHECK_FLAGGED", "1"),
        ("RUSTDL_WEDGE_RECHECK_MS", "0"),
    ];
    let one = classify("blind1", &body, &[ON, &recheck[..]].concat());
    let two = classify("blind2", &body, &[ON2, &recheck[..]].concat());
    for v in [&one, &two] {
        assert_eq!(v["wedge_hierarchy_blind"], true, "{v}");
        assert_eq!(unsat(v), ["http://t/C"], "{v}");
    }
    let validated = |v: &serde_json::Value| v["wedge_block_validation"]["validated"].as_u64();
    assert_eq!(validated(&one), validated(&two));
    // Not blind: the walk finds the violation by itself.
    let v = classify("seeing", WIDE, ON2);
    assert_eq!(unsat(&v), ["http://t/C"], "{v}");
}

/// `WIDE` with three more names for each of `A0`, `DA0`, `P` and `Z`. The declarations
/// matter: they fix the order in which the wedge finds its (invalid) model.
const NODE_CAP: &str = include_str!("fixtures/wedge_distrust_invalid/node_cap.txt");

/// A class repair cut by the node cap, with no deadline and the older marker switched off.
#[test]
fn a_class_repair_cut_without_a_deadline_is_reported() {
    let env = [
        ON2[0],
        ("RUSTDL_MAX_NODES", "1"),
        ("RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE", "0"),
    ];
    for args in [UNLIMITED, &["--pair-timeout-ms", "1000"]] {
        let v = run("classify", "node_cap", NODE_CAP, args, &env);
        assert!(unsat(&v).is_empty(), "the cap must cut: {v}");
        assert_eq!(distrusted(&v, "classes"), 1, "{v}");
        assert_eq!(distrusted(&v, "undecided"), 1, "{v}");
        assert_eq!(v["incomplete"], true, "{v}");
    }
}

/// Every wedge `Sat` is dropped here, so nothing rests on one: prunes on the main
/// tableau's models are not trusted wedge refutations.
#[test]
fn prunes_on_the_main_tableaus_models_are_not_trusted_refutations() {
    let body = format!(
        "{MERGED_BLOCKER} SubClassOf(:C0 ObjectMinCardinality(2 ObjectInverseOf(:r0) :Z))
         SubClassOf(:C0 ObjectUnionOf(:Y :Z)) DisjointClasses(:Y :Z)"
    );
    let env = [ON2[0], ("RUSTDL_SKIP_PROVEN_SEARCHES", "1")];
    let v = classify("replaced", &body, &env);
    let exits = &v["wedge_block_validation"];
    assert_eq!(exits["sat_exits"], exits["invalid"], "{v}");
    assert!(distrusted(&v, "classes") > 0, "{v}");
    assert_eq!(v["trusted_sat_refutations"], 0, "{v}");
}

/// Snapshot replay takes both answers from a graph nobody checked. Its false `A ⊑ B` is a
/// known defect of that opt-in; it must not be reached here.
#[test]
fn snapshot_replay_is_not_used() {
    let body = "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:D :B)";
    let snap = [
        ("RUSTDL_SNAPSHOT_CAPTURE", "1"),
        ("RUSTDL_LABEL_HEURISTIC", "0"),
        ("RUSTDL_UNSAT_VIA_LABELS", "0"),
    ];
    for on in [DEFAULT, ON, ON2] {
        let v = classify("snapshot", body, &[&snap[..], on].concat());
        assert!(!has(&v, "A", "B") && has(&v, "D", "B"), "{v}");
    }
}

/// The wedge counts no data values, so its model of `C` has the empty disjunct, and pruning
/// by it never asked for `C ⊑ DEF`. With any setting.
#[test]
fn a_class_that_counts_data_values_is_pruned_on_the_main_tableaus_labels() {
    let body = |n: u32, goal: &str| {
        format!(
            "SubClassOf(:C DataMinCardinality({n} :d)) SubClassOf(:B :C)
             EquivalentClasses(:DEF ObjectIntersectionOf(:G :H))
             SubClassOf(:C ObjectUnionOf(DataAllValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"1\"^^xsd:integer)) {goal}))"
        )
    };
    // `DEF` is a defined class: another part of `classify` asks for those.
    for (goal, sup) in [(":G", "G"), ("ObjectIntersectionOf(:G :H)", "DEF")] {
        for env in [OFF, DEFAULT] {
            let v = classify("datacount3", &body(3, goal), env);
            assert!(has(&v, "C", sup), "{v}");
            assert!(has(&v, "B", "C"), "{v}");
            let v = classify("datacount2", &body(2, goal), env);
            assert!(!has(&v, "C", sup), "{v}");
        }
    }
}

/// The main tableau's labels only add to the wedge's. Without its parent-equality blocking the
/// main tableau's model of `C6` is wrong and lacks `C0`, which the wedge's model has.
#[test]
fn a_superclass_only_the_wedge_saw_is_still_asked_for() {
    let count = "DataMinCardinality(2 :dd DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer xsd:maxInclusive \"5\"^^xsd:integer))";
    let body = format!(
        "SubClassOf(:C0 ObjectSomeValuesFrom(ObjectInverseOf(:s) :C0))
         SubClassOf(:C0 ObjectAllValuesFrom(:s :C5)) SubObjectPropertyOf(:t :r)
         SubClassOf(:C6 ObjectSomeValuesFrom(ObjectInverseOf(:t) :C6))
         SubClassOf(:C6 ObjectAllValuesFrom(:r :C3))
         SubClassOf(:C3 ObjectSomeValuesFrom(:r ObjectIntersectionOf(:C5 ObjectSomeValuesFrom(:r :C0))))
         SubClassOf(:C3 ObjectMaxCardinality(1 :r))
         SubClassOf(:C0 {count}) SubClassOf(:C6 {count})"
    );
    for block in ["0", "1"] {
        let env = [("RUSTDL_TABLEAU_PARENT_EQ_BLOCK", block)];
        let v = classify("wedge_only", &body, &env);
        assert!(has(&v, "C6", "C0"), "{block}: {v}");
    }
}

/// `A` has a model the block check cannot judge: a body reads two steps.
const UNJUDGED: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r :A))
    SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :B)) :D)
    SubClassOf(:A ObjectUnionOf(:B :C))";

fn check_count(v: &serde_json::Value, key: &str) -> u64 {
    v["wedge_block_validation"][key].as_u64().unwrap()
}

/// What the default still misses: one body that reads two steps, even about other names, and the
/// check judges no blocked model of the ontology, so the invalid one is trusted and counted as
/// `unvalidatable` only. `=2` and `RUSTDL_WEDGE_DISTRUST_GAPS=3` find the subsumption.
#[test]
fn one_two_step_body_anywhere_blinds_the_default_check() {
    let body = format!("{UNJUDGED} {}", frame(Form::Subrole, 2));
    let v = classify("blind", &body, DEFAULT);
    assert!(!has(&v, "C10", "C0"), "{v}");
    assert!(check_count(&v, "unvalidatable") > 0, "{v}");
    for env in [ON2, &[("RUSTDL_WEDGE_DISTRUST_GAPS", "3")][..]] {
        let v = classify("blind", &body, env);
        assert!(has(&v, "C10", "C0"), "{env:?}: {v}");
    }
}

/// One nominal, about other names: the check cannot say that a blocked model of the ontology is
/// right, but it still finds the clause that shows this one is wrong.
#[test]
fn a_wrong_model_is_found_beside_a_nominal() {
    let beside = "SubClassOf(:A ObjectSomeValuesFrom(:r :A))
        SubClassOf(:A ObjectSomeValuesFrom(:q ObjectOneOf(:i)))";
    let control = classify("beside_nominal", beside, DEFAULT);
    assert!(check_count(&control, "unvalidatable") > 0, "{control}");
    assert_eq!(check_count(&control, "invalid"), 0, "{control}");
    for form in FORMS {
        let body = format!("{beside} {}", frame(form, 2));
        let v = classify("nominal_off", &body, OFF);
        assert!(!has(&v, "C10", "C0"), "{v}");
        let v = classify("nominal_found", &body, DEFAULT);
        assert!(has(&v, "C10", "C0"), "{v}");
        assert!(check_count(&v, "invalid") > 0, "{v}");
        assert_eq!(v["incomplete"], false, "{v}");
    }
}

/// What `classify` prints on stderr without `--json`.
fn notes(name: &str, body: &str, env: &[(&str, &str)]) -> String {
    output(&["classify", "--pair-timeout-ms", "60000"], name, body, env)
}

/// What a command prints on stderr without `--json`.
fn output(command: &[&str], name: &str, body: &str, env: &[(&str, &str)]) -> String {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("distrust_text_{}_{name}.ofn", std::process::id()));
    std::fs::write(
        &path,
        format!("Prefix(:=<http://t/>)\nOntology(<http://t/x>\n{body}\n)\n"),
    )
    .unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            c.env_remove(k);
        }
    }
    // On by default since the version after 0.9.0; they answer before the engine under test.
    c.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    let out = c
        .args(command)
        .arg(&path)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    String::from_utf8(out.stderr).unwrap()
}

/// A trusted model that the check cannot judge is not in the text output by default
/// (beside an invalid one it is: `mention_unchecked_models` in `main.rs`).
#[test]
fn a_model_that_cannot_be_checked_is_mentioned_where_it_matters() {
    let said = |name: &str, body: &str, env: &[(&str, &str)]| {
        notes(name, body, env).contains("the block check could not judge")
    };
    for env in [DEFAULT, ON, OFF] {
        assert!(!said("quiet", UNJUDGED, env), "{env:?}");
    }
    assert!(said("strict_one", UNJUDGED, &GAPS[1..]));
    let v = classify("unjudged", UNJUDGED, DEFAULT);
    assert!(check_count(&v, "unvalidatable") > 0, "{v}");
    // The list of such classes can be long, so it has to be asked for.
    let list = v["wedge_block_validation"].get("flagged_sat_classes");
    assert!(list.is_none(), "{v}");
    for ask in ["RUSTDL_WEDGE_BLOCK_VALIDATE", "RUSTDL_WEDGE_DISTRUST_GAPS"] {
        let v = classify("unjudged_list", UNJUDGED, &[(ask, "1")]);
        let list = &v["wedge_block_validation"]["flagged_sat_classes"];
        assert_eq!(*list, serde_json::json!(["http://t/A"]), "{ask}: {v}");
    }
}

/// The third level drops such models of classes and pairs, but not that of the consistency
/// check, which is still trusted.
#[test]
fn at_the_third_level_only_the_consistency_model_is_mentioned() {
    let strict = [ON[0], ("RUSTDL_WEDGE_DISTRUST_GAPS", "3")];
    let none = notes("strict", UNJUDGED, &strict);
    assert!(!none.contains("could not judge"), "{none}");
    let body = format!("{UNJUDGED} ClassAssertion(:A :a)");
    let one = notes("strict_abox", &body, &strict);
    assert!(one.contains("could not judge 1 wedge model(s)"), "{one}");
}

/// Past the time for gaps the text output names that limit, not the one per pair, which
/// nothing hit.
#[test]
fn refused_retries_are_not_called_timeouts() {
    let env = [
        ON[0],
        ("RUSTDL_WEDGE_DISTRUST_GAPS", "3"),
        ("RUSTDL_WEDGE_DISTRUST_GAPS_MS", "0"),
    ];
    let text = notes("refused", UNJUDGED, &env);
    assert!(text.contains("were not decided again"), "{text}");
    assert!(!text.contains("per-pair timeout"), "{text}");
    // Removing the timeouts does not remove that limit.
    assert!(!text.contains("--pair-timeout-ms 0"), "{text}");
    assert!(text.contains("RUSTDL_WEDGE_DISTRUST_INVALID=0"), "{text}");
    // `diagnose` and `report` name the same cause.
    for cmd in ["diagnose", "report"] {
        let text = output(&[cmd], cmd, UNJUDGED, &env);
        assert!(text.contains("stay undecided"), "{cmd}: {text}");
        assert!(!text.contains("RUSTDL_MAX_NODES"), "{cmd}: {text}");
    }
}

/// Past that limit a class is used like any class with a wedge model, with the marks its
/// model has: what the check could not judge, and what the `ABox` it did not see may add.
#[test]
fn a_class_past_the_limit_keeps_the_marks_of_its_model() {
    let limited = ["--pair-timeout-ms", "60000"];
    let cut = [
        ON[0],
        ("RUSTDL_WEDGE_DISTRUST_GAPS", "3"),
        ("RUSTDL_WEDGE_DISTRUST_GAPS_MS", "0"),
    ];
    let blind = "InverseObjectProperties(:p :q) SubClassOf(:X ObjectUnionOf(:Y :Z))
        SubClassOf(:A ObjectSomeValuesFrom(:p ObjectOneOf(:a)))
        ObjectPropertyAssertion(:p :a :b) ClassAssertion(:K :b)";
    for (name, body) in [("mark_judge", UNJUDGED), ("mark_blind", blind)] {
        let with = run("classify", name, body, &limited, &cut);
        let list = [ON[0], ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1")];
        let without = run("classify", name, body, &limited, &list);
        let flagged =
            |v: &serde_json::Value| v["wedge_block_validation"]["flagged_sat_classes"].clone();
        let marks = |v: &serde_json::Value| {
            (
                flagged(v),
                v["wedge_abox_blind"].clone(),
                v["trusted_sat_refutations"].clone(),
            )
        };
        assert_eq!(with["incomplete"], true, "{with}");
        assert_eq!(marks(&with), marks(&without), "{name}");
        if name == "mark_blind" {
            assert_eq!(with["wedge_abox_blind"], true, "{with}");
        } else {
            assert_eq!(flagged(&with), serde_json::json!(["http://t/A"]), "{with}");
        }
    }
}

const GAPS: &[(&str, &str)] = &[
    ("RUSTDL_WEDGE_DISTRUST_INVALID", "1"),
    ("RUSTDL_WEDGE_DISTRUST_GAPS", "1"),
];

const ALL_GAPS: &[(&str, &str)] = &[
    ("RUSTDL_WEDGE_DISTRUST_INVALID", "1"),
    ("RUSTDL_WEDGE_DISTRUST_GAPS", "2"),
];

/// `A` starts an endless `s⁻`-chain of its own kind, and the functional `s` leads back over
/// it. The graph has a node for `b`, which only `=2` counts as a gap. Without the check that is
/// what finds `C`: with it, the graph is seen to be invalid beside the nominal, at every level.
#[test]
fn a_model_that_names_an_individual_is_not_trusted_at_the_second_level() {
    let body = "SubObjectPropertyOf(:u ObjectInverseOf(:s))
        SubClassOf(:A ObjectSomeValuesFrom(:u :A)) SubClassOf(:A ObjectAllValuesFrom(:s :B))
        SubClassOf(:B ObjectMaxCardinality(1 :s)) SubClassOf(:B ObjectHasValue(:u :b))
        SubClassOf(:B ObjectSomeValuesFrom(:s ObjectSomeValuesFrom(:s
            ObjectIntersectionOf(:B ObjectSomeValuesFrom(:s :C)))))
        SubClassOf(ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:q :Y)) :D)";
    for env in [ON, GAPS] {
        let v = classify("named", body, env);
        assert!(!has(&v, "A", "C"), "{v}");
    }
    // These retries have 2 s of wall time, which a debug build on a busy machine can use up.
    let v = (0..5)
        .map(|_| classify("named", body, ALL_GAPS))
        .find(|v| v["incomplete"] == false)
        .expect("cut five times");
    assert!(has(&v, "A", "C"), "{v}");
    assert_eq!(v["incomplete"], false, "{v}");
}

/// The third level needs no check on the unravelled model: what the block check cannot
/// judge goes to the main tableau.
#[test]
fn a_model_that_was_not_judged_is_not_trusted_at_the_third_level() {
    let strict = [ON[0], ("RUSTDL_WEDGE_DISTRUST_GAPS", "3")];
    for (name, body) in [("strict3", DEEP3), ("strict2", ROLE2)] {
        let v = classify(name, body, ALL_GAPS);
        assert!(unsat(&v).is_empty(), "{name}: {v}");
        let v = classify(name, body, &strict);
        assert_eq!(unsat(&v), ["http://t/C"], "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
    }
}

/// With no time for them, the models are used as without the flag, and the result says
/// that something was cut.
#[test]
fn gaps_not_asked_about_are_reported() {
    let body = "FunctionalDataProperty(:d) SubClassOf(:X ObjectUnionOf(:Y :Z)) SubClassOf(:A :C)
        SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(ObjectSomeValuesFrom(:r :E) :D)
        SubClassOf(:B ObjectUnionOf(:E DataMinCardinality(2 :d
            DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer))))";
    let limited = ["--pair-timeout-ms", "60000"];
    let ask = |ms| {
        let none = ("RUSTDL_WEDGE_DISTRUST_GAPS_MS", ms);
        run(
            "classify",
            "gap_cut",
            body,
            &limited,
            &[GAPS[0], GAPS[1], none],
        )
    };
    let v = ask("60000");
    assert!(has(&v, "A", "D"), "{v}");
    assert_eq!(v["incomplete"], false, "{v}");
    let cut = ask("0");
    assert_eq!(cut["incomplete"], true, "{cut}");
    let without = run("classify", "gap_cut", body, &limited, ON);
    assert_eq!(cut["direct_subsumptions"], without["direct_subsumptions"]);
    assert_eq!(without["incomplete"], false, "{without}");
    // Here only the probe of the unsatisfiable class itself is refused.
    let ors = ["A", "B", "C", "D"].map(|x| {
        let some = |i| format!("ObjectSomeValuesFrom(:r{x}{i} :F)");
        format!("ObjectUnionOf({} {} {})", some(1), some(2), some(3))
    });
    let all = format!("ObjectIntersectionOf({})", ors.join(" "));
    let body = format!(
        "SubClassOf(:X ObjectUnionOf(:Y :Z)) SubClassOf(:A {all}) SubClassOf({all} owl:Nothing)"
    );
    for (ms, found) in [("60000", true), ("0", false)] {
        let env = [GAPS[0], GAPS[1], ("RUSTDL_WEDGE_DISTRUST_GAPS_MS", ms)];
        let v = run("classify", "gap_cut_class", &body, &limited, &env);
        assert_eq!(unsat(&v).len(), usize::from(found), "{v}");
        assert_eq!(v["incomplete"], !found, "{v}");
    }
}

/// A model that passes the check is still no model of what the clauses leave out: here a
/// definition with too many cases (deferred), and two values of a functional data property.
#[test]
fn a_model_that_touches_a_gap_is_not_trusted() {
    let ors = "ObjectUnionOf(:Aa :Ab :Ac) ObjectUnionOf(:Ba :Bb :Bc)
        ObjectUnionOf(:Ca :Cb :Cc) ObjectUnionOf(:Da :Db :Dc)";
    let wide = format!(
        "SubClassOf(:A ObjectIntersectionOf({ors})) SubClassOf(ObjectIntersectionOf({ors}) :D)
         SubClassOf(:X ObjectUnionOf(:Y :Z))"
    );
    let data = "FunctionalDataProperty(:d) SubClassOf(:X ObjectUnionOf(:Y :Z))
        SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(ObjectSomeValuesFrom(:r :E) :D)
        SubClassOf(:B ObjectUnionOf(:E DataMinCardinality(2 :d
            DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer))))";
    let uncovered = |v: &serde_json::Value| v["wedge_block_validation"]["uncovered"].as_u64();
    for (name, body) in [("gap_wide", wide.as_str()), ("gap_data", data)] {
        assert!(!has(&classify(name, body, ON), "A", "D"), "{name}");
        let v = classify(name, body, GAPS);
        assert!(has(&v, "A", "D"), "{name}: {v}");
        assert_eq!(v["incomplete"], false, "{name}: {v}");
        assert!(uncovered(&v) > Some(0), "{name}: {v}");
        let any = [GAPS[0], ("RUSTDL_WEDGE_DISTRUST_GAPS", "any")];
        let all = classify(name, body, &any);
        assert!(has(&all, "A", "D"), "{name}: {all}");
        assert!(uncovered(&all) > uncovered(&v), "{name}: {all}");
        // It needs the check, which is on by default.
        let v = classify(name, body, &GAPS[1..]);
        assert!(has(&v, "A", "D"), "{name}: {v}");
        let v = classify(name, body, &[OFF[0], GAPS[1]]);
        assert!(!has(&v, "A", "D"), "{name}: {v}");
    }
}
