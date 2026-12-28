//! `RUSTDL_SAT_INVERSE=1`: what a class says about its successors through an inverse role
//! reaches the saturation closure. Off by default, and it never changes what is claimed
//! about completeness.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

/// `A`'s successor is in `D`, so in `E`, so `A` is in `F`; `B`'s successor is not.
/// `X` is empty in the same way. `∃r⁻` has no name.
const SRC: &str = "Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/o>
Declaration(ObjectProperty(:r)) Declaration(Class(:A)) Declaration(Class(:B))
Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:T))
Declaration(Class(:X)) Declaration(Class(:Z))
SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :T))
SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) :D)
SubClassOf(ObjectIntersectionOf(:T :D) :E) SubClassOf(ObjectSomeValuesFrom(:r :E) :F)
SubClassOf(:X :A) SubClassOf(:X ObjectAllValuesFrom(:r :Z)) DisjointClasses(:Z :E)
)
";

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        Self::of(tag, SRC)
    }

    fn of(tag: &str, src: &str) -> Self {
        let name = format!("rustdl-sat-inverse-{}-{tag}.ofn", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, src).unwrap();
        Self(path)
    }

    /// Exit success, stdout and stderr.
    fn run(&self, env: &[(&str, &str)], command: &[&str], classes: &[&str]) -> (String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
        cmd.env_remove("RUSTDL_SAT_INVERSE")
            .env_remove("RUSTDL_SAT_INVERSE_MAX")
            .envs(env.iter().copied())
            .args(command)
            .arg(&self.0)
            .args(classes.iter().map(|c| format!("http://ex/#{c}")));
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

const ON: (&str, &str) = ("RUSTDL_SAT_INVERSE", "1");
const FAST: &[&str] = &["classify", "--saturation-only", "--json"];

fn holds(json: &str, sub: &str, sup: &str) -> bool {
    let v: serde_json::Value = serde_json::from_str(json).unwrap();
    let pair = serde_json::json!([format!("http://ex/#{sub}"), format!("http://ex/#{sup}")]);
    v["direct_subsumptions"].as_array().unwrap().contains(&pair)
}

fn field(json: &str, name: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(json).unwrap()[name].clone()
}

#[test]
fn the_closure_follows_an_inverse_only_with_the_flag() {
    let f = Fixture::new("closure");
    let (off, _) = f.run(&[], FAST, &[]);
    let (on, note) = f.run(&[ON], FAST, &[]);
    assert!(!holds(&off, "A", "F") && holds(&on, "A", "F"), "{on}");
    assert!(!holds(&on, "B", "F") && !holds(&on, "T", "D"), "{on}");
    let empty = serde_json::json!(["http://ex/#X"]);
    assert_eq!(field(&on, "unsatisfiable"), empty);
    assert_eq!(field(&off, "unsatisfiable"), serde_json::json!([]));
    assert_eq!(field(&on, "completeness_guaranteed"), false);
    assert!(!note.contains("RUSTDL_SAT_INVERSE stopped"), "{note}");
}

#[test]
fn a_bound_is_told() {
    let f = Fixture::new("bound");
    let (cut, note) = f.run(&[ON, ("RUSTDL_SAT_INVERSE_MAX", "1")], FAST, &[]);
    assert!(note.contains("RUSTDL_SAT_INVERSE stopped"), "{note}");
    assert!(!holds(&cut, "B", "F") && !holds(&cut, "T", "D"), "{cut}");
}

#[test]
fn the_full_answers_are_the_same() {
    let f = Fixture::new("full");
    // A pair cut by its budget would depend on the load.
    let classify = &["classify", "--json", "--pair-timeout-ms", "0"][..];
    for command in [classify, &["consistent"]] {
        let (off, _) = f.run(&[], command, &[]);
        let (on, _) = f.run(&[ON], command, &[]);
        if command[0] == "classify" {
            for name in [
                "direct_subsumptions",
                "unsatisfiable",
                "completeness_guaranteed",
            ] {
                assert_eq!(field(&off, name), field(&on, name), "{name}");
            }
        } else {
            assert_eq!(off, on);
        }
    }
    for (sub, sup) in [("A", "F"), ("B", "F"), ("T", "D"), ("X", "T")] {
        let off = f.run(&[], &["subclass"], &[sub, sup]).0;
        assert_eq!(off, f.run(&[ON], &["subclass"], &[sub, sup]).0);
    }
}

/// Proofs are recorded without the contexts, so `prove` cannot cite a rule that no checker
/// knows.
#[test]
fn prove_is_unchanged() {
    let f = Fixture::new("prove");
    let off = f.run(&[], &["prove"], &["A", "F"]);
    assert_eq!(off, f.run(&[ON], &["prove"], &["A", "F"]));
}

/// A rule for nominals reads `∃S⁻.E` as it is written, so naming the inverse must not hide it.
#[test]
fn what_the_closure_has_without_the_flag_stays() {
    let src = "Prefix(:=<http://ex/#>)
Ontology(<http://ex/o>
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S))
Declaration(Class(:E)) Declaration(Class(:W)) Declaration(Class(:X)) Declaration(Class(:Y))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:c))
SubClassOf(:X ObjectSomeValuesFrom(:R ObjectOneOf(:a)))
ClassAssertion(:Y :c) SubClassOf(:Y ObjectSomeValuesFrom(:S ObjectOneOf(:a)))
ClassAssertion(:E :c)
EquivalentClasses(:W ObjectSomeValuesFrom(:R ObjectSomeValuesFrom(ObjectInverseOf(:S) :E)))
)
";
    let f = Fixture::of("nominal", src);
    for env in [&[][..], &[ON]] {
        let (json, _) = f.run(env, FAST, &[]);
        assert!(holds(&json, "X", "W") && !holds(&json, "Y", "W"), "{json}");
    }
}
