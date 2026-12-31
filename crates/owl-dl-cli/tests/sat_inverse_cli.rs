//! `RUSTDL_SAT_INVERSE`: what a class says about its successors through an inverse role
//! reaches the saturation closure. On by default, `=0` turns it off, and it never changes what is
//! claimed about completeness.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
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
const OFF: (&str, &str) = ("RUSTDL_SAT_INVERSE", "0");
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
fn the_closure_follows_an_inverse_unless_the_flag_is_off() {
    let f = Fixture::new("closure");
    let (off, _) = f.run(&[OFF], FAST, &[]);
    let (on, note) = f.run(&[ON], FAST, &[]);
    assert_eq!(on, f.run(&[], FAST, &[]).0, "on by default");
    assert!(!holds(&off, "A", "F") && holds(&on, "A", "F"), "{on}");
    assert!(!holds(&on, "B", "F") && !holds(&on, "T", "D"), "{on}");
    let empty = serde_json::json!(["http://ex/#X"]);
    assert_eq!(field(&on, "unsatisfiable"), empty);
    assert_eq!(field(&off, "unsatisfiable"), serde_json::json!([]));
    assert_eq!(field(&on, "completeness_guaranteed"), false);
    assert!(!note.contains("RUSTDL_SAT_INVERSE"), "{note}");
    let none = serde_json::json!({"bound": 0, "deadline": 0});
    assert_eq!(field(&on, "saturation_inverse_cuts"), none);
    assert!(!off.contains("saturation_inverse_cuts"));
}

#[test]
fn a_bound_is_told() {
    let f = Fixture::new("bound");
    let (cut, note) = f.run(&[ON, ("RUSTDL_SAT_INVERSE_MAX", "1")], FAST, &[]);
    assert!(note.contains("RUSTDL_SAT_INVERSE stopped"), "{note}");
    assert!(!holds(&cut, "B", "F") && !holds(&cut, "T", "D"), "{cut}");
    // More time would not help.
    assert_eq!(field(&cut, "incomplete"), false);
    let one = serde_json::json!({"bound": 1, "deadline": 0});
    assert_eq!(field(&cut, "saturation_inverse_cuts"), one);
    // The commands that use the tableau too, some of which saturate more than once.
    let commands = [
        "classify",
        "consistent",
        "realize",
        "property-hierarchy",
        "disjoint",
        "individuals",
    ];
    for command in commands {
        let env = [ON, ("RUSTDL_SAT_INVERSE_MAX", "1")];
        let (json, note) = f.run(&env, &[command, "--json"], &[]);
        let cuts = field(&json, "saturation_inverse_cuts");
        assert!(cuts["bound"].as_u64().unwrap() > 0, "{command}: {json}");
        assert!(
            note.contains("RUSTDL_SAT_INVERSE stopped"),
            "{command}: {note}"
        );
    }
}

/// A command without a verdict exits early, and still tells of the bound, once.
#[test]
fn a_bound_is_told_without_a_verdict() {
    let more = "SubClassOf(owl:Thing ObjectSomeValuesFrom(:r :A))
SubClassOf(owl:Thing ObjectUnionOf(:A :B)) SubClassOf(:X :A)";
    let f = Fixture::of("undecided", &SRC.replace("SubClassOf(:X :A)", more));
    let env = [
        ON,
        ("RUSTDL_SAT_INVERSE_MAX", "1"),
        ("RUSTDL_MAX_NODES", "1"),
    ];
    for (command, classes) in [("consistent", &[][..]), ("sat", &["A"][..])] {
        let (out, note) = f.run(&env, &[command], classes);
        assert_eq!(out.trim(), "unknown", "{command}: {note}");
        let told = note.matches("RUSTDL_SAT_INVERSE stopped").count();
        assert_eq!(told, 1, "{command}: {note}");
    }
}

#[test]
fn a_deadline_is_told_and_keeps_the_rest() {
    // Large enough to take more than a millisecond before the contexts start.
    let mut src = String::from(SRC.trim_end().strip_suffix(')').unwrap());
    for i in 0..3000 {
        writeln!(src, "SubClassOf(:C{i} :C{})", i / 2 + 10_000).unwrap();
        writeln!(src, "SubClassOf(:C{} :A)", i / 2 + 10_000).unwrap();
    }
    let f = Fixture::of("deadline", &(src + ")"));
    let fast = &[
        "classify",
        "--saturation-only",
        "--json",
        "--global-timeout-ms",
    ][..];
    let (off, _) = f.run(&[OFF], &[fast, &["1"]].concat(), &[]);
    let (on, note) = f.run(&[ON], &[fast, &["1"]].concat(), &[]);
    assert_eq!(field(&on, "incomplete"), true, "{note}");
    assert_eq!(field(&off, "incomplete"), false);
    assert!(!holds(&on, "A", "F"), "no time for it");
    // The limit is for the contexts, and the closure without them is there.
    assert_eq!(field(&on, "saturation_inverse_cuts")["deadline"], 1);
    assert_eq!(
        field(&on, "direct_subsumptions"),
        field(&off, "direct_subsumptions")
    );
    let (on, note) = f.run(&[ON], &[fast, &["600000"]].concat(), &[]);
    assert_eq!(field(&on, "incomplete"), false, "{note}");
    assert!(holds(&on, "A", "F"));
}

#[test]
fn the_full_answers_are_the_same() {
    let f = Fixture::new("full");
    // A pair cut by its budget would depend on the load.
    let classify = &["classify", "--json", "--pair-timeout-ms", "0"][..];
    for command in [classify, &["consistent"]] {
        let (off, _) = f.run(&[OFF], command, &[]);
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
        let off = f.run(&[OFF], &["subclass"], &[sub, sup]).0;
        assert_eq!(off, f.run(&[ON], &["subclass"], &[sub, sup]).0);
    }
}

/// Proofs are recorded without the contexts, so `prove` cannot cite a rule that no checker
/// knows.
#[test]
fn prove_is_unchanged() {
    let f = Fixture::new("prove");
    let off = f.run(&[OFF], &["prove"], &["A", "F"]);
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
    for env in [&[OFF][..], &[ON]] {
        let (json, _) = f.run(env, FAST, &[]);
        assert!(holds(&json, "X", "W") && !holds(&json, "Y", "W"), "{json}");
    }
}

/// With rules, `classify` closes two ontologies: with the rules lowered to axioms, for the
/// consistency, and without them, for the classes if the rules cannot change those.
#[test]
fn rules_and_inverse_roles_together() {
    let with = |tag: &str, body: &str, head: &str, more: &str| {
        let ontology = SRC.trim_end().strip_suffix(')').unwrap();
        let x = "Variable(<urn:swrl:var#x>)";
        let src = format!(
            "{ontology}Declaration(Class(:P)) Declaration(Class(:Q)) Declaration(Class(:L))\n\
             Declaration(NamedIndividual(:b)) ClassAssertion(:P :b)\n\
             DLSafeRule(Body(ClassAtom(:{body} {x})) Head(ClassAtom(:{head} {x})))\n{more})\n"
        );
        Fixture::of(tag, &src)
    };
    let full = &["classify", "--json", "--pair-timeout-ms", "0"][..];
    let beside = with("rule-beside", "T", "Z", "");
    // `L` lists an individual, so the rule gives it the superclass `A`.
    let listed = with(
        "rule-listed",
        "P",
        "A",
        "SubClassOf(ObjectOneOf(:b) :Q) SubClassOf(:L ObjectOneOf(:b))\n",
    );
    for f in [&beside, &listed] {
        let (off, _) = f.run(&[OFF], full, &[]);
        let (on, _) = f.run(&[ON], full, &[]);
        for name in ["consistent", "direct_subsumptions", "unsatisfiable"] {
            assert_eq!(field(&off, name), field(&on, name), "{name}");
        }
        assert_eq!(field(&on, "consistent"), true);
        // The closure alone needs the flag for the same answer.
        let (fast_off, _) = f.run(&[OFF], FAST, &[]);
        let (fast, _) = f.run(&[ON], FAST, &[]);
        assert!(!holds(&fast_off, "A", "F") && holds(&fast, "A", "F"));
        assert_eq!(field(&fast, "unsatisfiable"), field(&on, "unsatisfiable"));
    }
    let (fast, _) = listed.run(&[ON], FAST, &[]);
    assert!(holds(&fast, "L", "A"), "{fast}");
    // Both closures follow the inverse: there is one more to cut. For `listed` the rules stay.
    let env = [ON, ("RUSTDL_SAT_INVERSE_MAX", "1")];
    let bound = |f: &Fixture| {
        let (json, _) = f.run(&env, full, &[]);
        field(&json, "saturation_inverse_cuts")["bound"]
            .as_u64()
            .unwrap()
    };
    let plain = bound(&Fixture::new("rule-none"));
    assert!(plain > 0 && bound(&beside) > plain && bound(&listed) > 0);
    // Only an inverse role shows that nothing is in `X`.
    let clash = with("rule-clash", "P", "X", "");
    for env in [&[OFF][..], &[ON]] {
        for command in [full, &["consistent", "--json"]] {
            let (json, _) = clash.run(env, command, &[]);
            assert_eq!(field(&json, "consistent"), false, "{json}");
        }
    }
}
