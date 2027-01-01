//! `RUSTDL_SAT_UNION=1`: the members of a union are ruled out by cases in the saturation
//! closure. Off by default, and it never changes what is claimed about completeness.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

/// `A` is in `C`: a `B` has an `r`-successor that an `A` cannot have. `U` is only in the union.
/// `V` is the same as `A` one step further: only a case for its successor finds `F`.
/// `X` tells its successor through the inverse of `r`, and `G` needs no union.
const SRC: &str = "Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/o>
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q))
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:U))
Declaration(Class(:E)) Declaration(Class(:K)) Declaration(Class(:F)) Declaration(Class(:V))
Declaration(Class(:T)) Declaration(Class(:X)) Declaration(Class(:G)) Declaration(Class(:H))
SubClassOf(:U ObjectUnionOf(:B :C)) SubClassOf(:A :U)
SubClassOf(:B ObjectSomeValuesFrom(:r :E)) SubClassOf(:A ObjectAllValuesFrom(:r :K))
DisjointClasses(:E :K)
SubClassOf(:T :U) SubClassOf(:V ObjectSomeValuesFrom(:q :T))
SubClassOf(:V ObjectAllValuesFrom(:q :H)) SubClassOf(:H ObjectAllValuesFrom(:r :K))
SubClassOf(ObjectSomeValuesFrom(:q :C) :F)
InverseObjectProperties(:r :s) SubClassOf(:X ObjectSomeValuesFrom(:r :T))
SubClassOf(ObjectSomeValuesFrom(:s :X) :H) SubClassOf(ObjectSomeValuesFrom(:r :H) :G)
)
";

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str, src: &str) -> Self {
        let name = format!("rustdl-sat-union-{}-{tag}.ofn", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, src).unwrap();
        Self(path)
    }

    /// Stdout and stderr.
    fn run(&self, env: &[(&str, &str)], command: &[&str]) -> (String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
        for name in ["", "_MAX"] {
            cmd.env_remove(format!("RUSTDL_SAT_INVERSE{name}"));
        }
        cmd.env_remove("RUSTDL_SAT_UNION")
            .env_remove("RUSTDL_SAT_UNION_EVERYWHERE")
            .envs(env.iter().copied())
            .args(command)
            .arg(&self.0);
        let out = cmd.output().unwrap();
        let text = |b| String::from_utf8(b).unwrap();
        (text(out.stdout), text(out.stderr))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const ON: (&str, &str) = ("RUSTDL_SAT_UNION", "1");
const INVERSE: (&str, &str) = ("RUSTDL_SAT_INVERSE", "1");
const NO_INVERSE: (&str, &str) = ("RUSTDL_SAT_INVERSE", "0");
const CLASSES: (&str, &str) = ("RUSTDL_SAT_UNION_EVERYWHERE", "0");
const FAST: &[&str] = &["classify", "--saturation-only", "--json"];

fn holds(json: &str, sub: &str, sup: &str) -> bool {
    let pair = serde_json::json!([format!("http://ex/#{sub}"), format!("http://ex/#{sup}")]);
    let direct = field(json, "direct_subsumptions");
    direct.as_array().unwrap().contains(&pair)
}

fn field(json: &str, name: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(json).unwrap()[name].clone()
}

#[test]
fn the_closure_splits_unions_only_with_the_flag() {
    let f = Fixture::new("closure", SRC);
    let (off, _) = f.run(&[NO_INVERSE], FAST);
    let (inverse, _) = f.run(&[INVERSE], FAST);
    assert_eq!(inverse, f.run(&[], FAST).0, "the default");
    assert!(!holds(&off, "A", "C") && !holds(&off, "V", "F") && !holds(&off, "X", "G"));
    assert!(!holds(&inverse, "A", "C") && holds(&inverse, "X", "G"));
    for out in [&off, &inverse] {
        assert!(!out.contains("saturation_union_cuts"));
    }
    let (on, note) = f.run(&[ON], FAST);
    assert!(holds(&on, "A", "C") && holds(&on, "V", "F"), "{on}");
    assert!(
        holds(&on, "X", "G"),
        "the flag has the inverse roles with it"
    );
    assert!(!holds(&on, "U", "C") && !holds(&on, "T", "C"), "{on}");
    assert_eq!(field(&on, "unsatisfiable"), serde_json::json!([]));
    assert_eq!(field(&on, "completeness_guaranteed"), false);
    assert!(!note.contains("RUSTDL_SAT_UNION"), "{note}");
    let none = serde_json::json!({"bound": 0, "deadline": 0, "classes_only": 0});
    assert_eq!(field(&on, "saturation_union_cuts"), none);
    // Its names do not show.
    assert!(!on.contains("urn:rustdl"), "{on}");
    for inverse in [INVERSE, NO_INVERSE] {
        assert_eq!(on, f.run(&[ON, inverse], FAST).0);
    }
}

/// The names for unions are no answer: not in any command, or in any form of the output.
#[test]
fn internal_names_do_not_show() {
    let f = Fixture::new("names", SRC);
    for command in [
        &["classify"][..],
        &["classify", "--saturation-only"],
        &["classify", "--json"],
        &["realize", "--json"],
        &["disjoint", "--json"],
        &["property-hierarchy", "--json"],
    ] {
        let (out, note) = f.run(&[ON], command);
        assert!(!out.is_empty(), "{command:?}: {note}");
        assert!(!out.contains("urn:rustdl"), "{command:?}: {out}");
    }
}

/// Unions over nominals, data ranges and the classes that rules are lowered to.
#[test]
fn internal_names_of_rules_and_data_do_not_show() {
    let src = "Prefix(:=<http://ex/#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex/o>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:Z))
Declaration(Class(:P)) Declaration(Class(:Q)) Declaration(DataProperty(:d))
Declaration(ObjectProperty(:r)) Declaration(NamedIndividual(:i)) Declaration(NamedIndividual(:j))
ClassAssertion(:A :i) ObjectPropertyAssertion(:r :i :j)
SubClassOf(:C ObjectOneOf(:i :j)) SubClassOf(:Z ObjectUnionOf(ObjectOneOf(:i) :B))
SubClassOf(:P DataSomeValuesFrom(:d DataUnionOf(DataOneOf(\"1\"^^xsd:integer) \
DatatypeRestriction(xsd:integer xsd:minInclusive \"5\"^^xsd:integer))))
SubClassOf(:Q ObjectUnionOf(DataHasValue(:d \"2\"^^xsd:integer) :B))
DLSafeRule(Body(ClassAtom(:A Variable(:x)) ObjectPropertyAtom(:r Variable(:x) Variable(:y))) \
Head(ClassAtom(:B Variable(:y))))
)";
    let f = Fixture::new("rule-names", src);
    for env in [&[NO_INVERSE][..], &[INVERSE], &[ON]] {
        for command in [
            FAST,
            &["classify", "--saturation-only"],
            &["classify", "--json"],
            &["realize", "--json"],
        ] {
            let (out, note) = f.run(env, command);
            assert!(!out.is_empty(), "{command:?}: {note}");
            assert!(!out.contains("urn:rustdl"), "{env:?} {command:?}: {out}");
        }
    }
}

#[test]
fn a_large_input_is_split_for_classes_only_and_that_is_told() {
    let f = Fixture::new("classes", SRC);
    let (on, note) = f.run(&[ON, CLASSES], FAST);
    assert!(holds(&on, "A", "C") && holds(&on, "X", "G"), "{on}");
    assert!(!holds(&on, "V", "F"), "the known gap");
    let one = serde_json::json!({"bound": 0, "deadline": 0, "classes_only": 1});
    assert_eq!(field(&on, "saturation_union_cuts"), one);
    assert_eq!(field(&on, "incomplete"), false);
    assert!(
        note.contains("RUSTDL_SAT_UNION split unions only"),
        "{note}"
    );
}

/// The same when nothing looks at the successor again after the first case.
#[test]
fn a_union_left_open_in_a_successor_is_told() {
    let src = "Prefix(:=<http://ex/#>)
Ontology(<http://ex/o> Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:q))
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:K)) Declaration(Class(:T))
SubClassOf(:T ObjectUnionOf(:B :C)) SubClassOf(:A ObjectSomeValuesFrom(:r :T))
SubClassOf(:A ObjectAllValuesFrom(:r :K)) SubClassOf(ObjectSomeValuesFrom(:r :C) :F)
SubClassOf(:B ObjectSomeValuesFrom(:q :E)) SubClassOf(:K ObjectAllValuesFrom(:q :D))
DisjointClasses(:D :E)
)";
    let f = Fixture::new("successor", src);
    let (on, _) = f.run(&[ON], FAST);
    assert!(holds(&on, "A", "F"), "{on}");
    let (on, _) = f.run(&[ON, CLASSES], FAST);
    assert!(!holds(&on, "A", "F"), "{on}");
    assert_eq!(field(&on, "saturation_union_cuts")["classes_only"], 1);
}

/// At every bound the closure has all that the inverse roles alone give at the same one, and
/// nothing that the whole answer lacks.
#[test]
fn a_bound_is_told_and_keeps_the_rest() {
    let f = Fixture::new("bound", SRC);
    let (whole, _) = f.run(&[ON], FAST);
    let (mut without, mut kept) = (false, false);
    let mut some = false;
    for max in 1..60 {
        let max = ("RUSTDL_SAT_INVERSE_MAX", &*max.to_string());
        let (inverse, _) = f.run(&[INVERSE, max], FAST);
        let (cut, note) = f.run(&[ON, max], FAST);
        for (sub, sup) in [("A", "C"), ("V", "F"), ("X", "G"), ("U", "C"), ("T", "H")] {
            let has = holds(&cut, sub, sup);
            assert!(has || !holds(&inverse, sub, sup), "{max:?} {sub} {sup}");
            assert!(!has || holds(&whole, sub, sup), "{max:?} {sub} {sup}");
        }
        let cuts = field(&cut, "saturation_union_cuts");
        if cuts["bound"] == 0 {
            assert_eq!(
                field(&cut, "direct_subsumptions"),
                field(&whole, "direct_subsumptions")
            );
            assert!(without && kept && some, "{max:?}");
            return;
        }
        assert_eq!(cuts["bound"], 1);
        assert!(note.contains("RUSTDL_SAT_UNION stopped"), "{note}");
        assert_eq!(field(&cut, "incomplete"), false, "more time would not help");
        without |= !holds(&cut, "X", "G");
        // Cut among the cases.
        kept |= holds(&cut, "X", "G");
        // What was decided by then stays.
        some |= ["A", "V"]
            .iter()
            .zip(["C", "F"])
            .any(|(a, b)| holds(&cut, a, b));
        let inverse_cuts = |json| field(json, "saturation_inverse_cuts");
        assert_eq!(inverse_cuts(&cut), inverse_cuts(&inverse), "{max:?}");
    }
    panic!("always cut");
}

#[test]
fn a_deadline_is_told_and_keeps_the_rest() {
    // Large enough to take more than a millisecond before the contexts start.
    let mut src = String::from(SRC.trim_end().strip_suffix(')').unwrap());
    for i in 0..3000 {
        writeln!(src, "SubClassOf(:C{i} :C{})", i / 2 + 10_000).unwrap();
        writeln!(src, "SubClassOf(:C{} :A)", i / 2 + 10_000).unwrap();
    }
    let f = Fixture::new("deadline", &(src + ")"));
    let within = |ms| [FAST, &["--global-timeout-ms", ms]].concat();
    let (off, _) = f.run(&[], &within("1"));
    let (on, note) = f.run(&[ON], &within("1"));
    assert_eq!(field(&on, "incomplete"), true, "{note}");
    assert!(note.contains("RUSTDL_SAT_UNION ran out of time"), "{note}");
    assert_eq!(field(&on, "saturation_union_cuts")["deadline"], 1);
    assert_eq!(
        field(&on, "direct_subsumptions"),
        field(&off, "direct_subsumptions")
    );
    let (on, note) = f.run(&[ON], &within("600000"));
    assert_eq!(field(&on, "incomplete"), false, "{note}");
    assert!(holds(&on, "A", "C"));
}

/// No inverse role, and no role at all.
#[test]
fn an_ontology_without_roles_is_split_too() {
    let src = "Prefix(:=<http://ex/#>)
Ontology(<http://ex/o> Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B ObjectUnionOf(:D :E))
SubClassOf(ObjectIntersectionOf(:A :D) :F) SubClassOf(ObjectIntersectionOf(:A :E) :F)
DisjointClasses(:F :A)
)";
    let f = Fixture::new("no-roles", src);
    let (on, _) = f.run(&[ON], FAST);
    // `B` with `A` has a union in the case, of which both are out.
    assert!(holds(&on, "A", "C") && !holds(&on, "B", "C"), "{on}");
}

#[test]
fn the_full_answers_are_the_same() {
    let f = Fixture::new("full", SRC);
    // A pair cut by its budget would depend on the load.
    let classify = &["classify", "--json", "--pair-timeout-ms", "0"][..];
    let (off, _) = f.run(&[], classify);
    for env in [&[ON][..], &[ON, CLASSES]] {
        let (on, _) = f.run(env, classify);
        for name in ["consistent", "direct_subsumptions", "unsatisfiable"] {
            assert_eq!(field(&off, name), field(&on, name), "{name}");
        }
    }
}
