//! #671 PR 3 on the CLI: with `RUSTDL_NONSIMPLE_ENCODE=1` every wedge build clausifies the
//! automaton encoding, without chain or transitivity clauses, when the encoding applies.
//!
//! - **The wedge reads the state runs.** `RUSTDL_TRACE` prints the per-pair (H4) wedge's own
//!   verdict, so these canaries see the wedge, not the tableau behind it.
//! - **`alias1`** (plan §1, B1): an `ABox` with more individuals in `DifferentIndividuals` than
//!   the encoding has states. Every build reads class and nominal ids from one `Encoded`; one
//!   that took the nominal base from the input's class count would turn the distinctness
//!   clauses into `X_i ⊓ X_j → ⊥` and report the ontology inconsistent (sabotage 8).
//! - **No false positive on the design fixtures.** `HermiT`'s verdicts on the original files are
//!   pinned below. Default `classify` keeps the wedge's own blocking gap (#661, the plan's B2):
//!   its misses are pinned, so a change in either direction is seen. `min2neg_sem`'s is found
//!   since the block check is on by default (0.9.0) and stays pinned with
//!   `RUSTDL_WEDGE_DISTRUST_INVALID=0`.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

const HEAD: &str = "Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/o>
";
const EX: &str = "http://ex/#";

/// Writes one fixture to a per-test file (tests run in parallel, so each tag is used by one
/// test only: a shared tag let one test delete the other's file mid-run).
struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str, body: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-nonsimple-wedge-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(&path, format!("{HEAD}{body}\n)\n")).unwrap();
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// One `rustdl` call with every inherited `RUSTDL_*` removed and `env` set.
fn run(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars() {
        if key.starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    // The encoding is on by default since #671 PR 5, and the regime lift since #674. An arm
    // that does not set `ENCODE` or `REGIME` here means that flag off, as before, and an arm
    // that sets `=1` overrides this.
    cmd.env("RUSTDL_NONSIMPLE_ENCODE", "0");
    // On by default since the version after 0.9.0; they answer before the engine under test.
    cmd.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    cmd.env("RUSTDL_NONSIMPLE_REGIME", "0");
    cmd.envs(env.iter().copied()).args(args).output().unwrap()
}

const ON: (&str, &str) = ("RUSTDL_NONSIMPLE_ENCODE", "1");
const TRACE: (&str, &str) = ("RUSTDL_TRACE", "1");

/// wB's `fw2`: a forward `∀t.C` over a transitive `t`, no inverse. `G` is unsat.
const FW2: &str = "SubObjectPropertyOf(:r :t) TransitiveObjectProperty(:t)
SubClassOf(:G ObjectAllValuesFrom(:t :C))
SubClassOf(:G ObjectSomeValuesFrom(:u :P))
SubClassOf(:G ObjectSomeValuesFrom(:r :P0))
SubClassOf(:P0 ObjectSomeValuesFrom(:r :P))
SubClassOf(:P :C)
SubClassOf(:P ObjectSomeValuesFrom(:r :X))
SubClassOf(:X :C)
SubClassOf(:X ObjectSomeValuesFrom(:r :D))
SubClassOf(:D ObjectComplementOf(:C))";

/// wB's `ch2` (`r∘r ⊑ t`) and `ch2_trans` (`r ⊑ t`, `t` transitive): an inverse `∀` over the
/// chain. `HermiT`: `G2 P Q X` unsat.
fn ch2(rbox: &str) -> String {
    format!(
        "{rbox}
Declaration(Class(:Mark))
SubClassOf(:Q ObjectSomeValuesFrom(:r :P))
SubClassOf(:P ObjectSomeValuesFrom(:r :X))
SubClassOf(:X ObjectSomeValuesFrom(:r :W))
SubClassOf(:X ObjectSomeValuesFrom(:r :G2))
SubClassOf(:W ObjectAllValuesFrom(ObjectInverseOf(:r) ObjectAllValuesFrom(ObjectInverseOf(:t) :Bad)))
SubClassOf(:G2 ObjectSomeValuesFrom(:r :P))
DisjointClasses(:G2 :Bad)"
    )
}
const CH2_RBOX: &str = "SubObjectPropertyOf(ObjectPropertyChain(:r :r) :t)";
const CH2_TRANS_RBOX: &str = "SubObjectPropertyOf(:r :t) TransitiveObjectProperty(:t)";

/// Fable's `symtrans` and `lrec3` (#677).
const SYMTRANS: &str = "SymmetricObjectProperty(:t) TransitiveObjectProperty(:t)
InverseObjectProperties(:p :q) TransitiveObjectProperty(:p) TransitiveObjectProperty(:q)
SubClassOf(:A ObjectSomeValuesFrom(:t :B))
SubClassOf(:A ObjectAllValuesFrom(:t :C))
SubClassOf(:A ObjectComplementOf(:C))
SubClassOf(:A2 ObjectSomeValuesFrom(:p ObjectSomeValuesFrom(:p ObjectAllValuesFrom(:q \
ObjectAllValuesFrom(:q :C)))))
SubClassOf(:A2 ObjectComplementOf(:C))";
const LREC3: &str = "SubObjectPropertyOf(ObjectPropertyChain(:R :s1 :s2) :R)
SubClassOf(:A ObjectAllValuesFrom(:R :C))
SubClassOf(:A ObjectSomeValuesFrom(:R :B))
SubClassOf(:B ObjectSomeValuesFrom(:s1 :D))
SubClassOf(:D ObjectSomeValuesFrom(:s2 :E0))
SubClassOf(:E0 ObjectComplementOf(:C))";

/// Two `ABox` shapes over a transitive role: a negative assertion (`npa1`) and a `∀` between
/// individuals (`abox1`). Both inconsistent.
const NPA1: &str = "TransitiveObjectProperty(:t)
ObjectPropertyAssertion(:t :a :b) ObjectPropertyAssertion(:t :b :c)
NegativeObjectPropertyAssertion(:t :a :c)";
const ABOX1: &str = "TransitiveObjectProperty(:t)
ObjectPropertyAssertion(:t :a :b) ObjectPropertyAssertion(:t :b :c)
ClassAssertion(ObjectAllValuesFrom(:t :C) :a) ClassAssertion(ObjectComplementOf(:C) :c)";

/// `alias1`: ten distinct individuals against six state classes and a probe family.
const ALIAS1: &str = "Declaration(Class(:B)) Declaration(Class(:C))
TransitiveObjectProperty(:t)
SubClassOf(:A ObjectAllValuesFrom(:t :B))
SubClassOf(:A ObjectAllValuesFrom(:t :C))
ClassAssertion(:A :a0)
ObjectPropertyAssertion(:t :a0 :a1)
DifferentIndividuals(:a0 :a1 :a2 :a3 :a4 :a5 :a6 :a7 :a8 :a9)";

/// The per-pair wedge's verdict on `sub ⊑ sup` (`Subsumed`, `NotSubsumed`, ...), and whether
/// the encoding applied, from the trace.
fn wedge_verdict(file: &str, sub: &str, sup: &str, env: &[(&str, &str)]) -> (String, bool) {
    let mut all = vec![TRACE];
    all.extend_from_slice(env);
    let out = run(
        &[
            "subclass",
            file,
            &format!("{EX}{sub}"),
            &format!("{EX}{sup}"),
        ],
        &all,
    );
    let err = String::from_utf8_lossy(&out.stderr);
    let verdict = err
        .lines()
        .find_map(|l| l.strip_prefix("query wedge (#457): "))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or("none")
        .to_string();
    (verdict, err.contains("nonsimple encoding Applied"))
}

/// The per-pair wedge proves these from the state runs alone (no chain clauses). `ch2`'s
/// `X ⊑ Mark` is the discriminating one: the wedge over the chain clauses does not find it.
#[test]
fn the_wedge_reads_the_state_runs() {
    let fw2 = Fixture::new("reads-fw2", FW2);
    assert_eq!(
        wedge_verdict(fw2.path(), "G", "D", &[ON]),
        ("Subsumed".into(), true)
    );
    let ch2 = Fixture::new("reads-ch2", &ch2(CH2_RBOX));
    assert_eq!(
        wedge_verdict(ch2.path(), "X", "Mark", &[ON]),
        ("Subsumed".into(), true)
    );
    assert_eq!(
        wedge_verdict(ch2.path(), "X", "Mark", &[]),
        ("NotSubsumed".into(), false),
        "control: the flag off reads the chain clauses"
    );
}

/// F2 end to end: past the output cap the wedge reads the input as it is, chains included.
#[test]
fn past_the_output_cap_the_wedge_reads_the_input() {
    let ch2 = Fixture::new("ch2cap", &ch2(CH2_RBOX));
    let cap = ("RUSTDL_NONSIMPLE_MAX_AXIOMS", "1");
    let (verdict, applied) = wedge_verdict(ch2.path(), "X", "Mark", &[ON, cap]);
    assert_eq!((verdict.as_str(), applied), ("NotSubsumed", false));
    let out = run(
        &[
            "subclass",
            ch2.path(),
            &format!("{EX}X"),
            &format!("{EX}Mark"),
        ],
        &[ON, cap, TRACE],
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("Fallback(OutputCap)"),
        "the trace names the fallback"
    );
}

/// `classify --json` at a budget that does not cut (debug builds under parallel tests): unsat
/// classes and consistency.
fn classify(file: &str, env: &[(&str, &str)]) -> (bool, Vec<String>) {
    let out = run(
        &["classify", "--json", "--pair-timeout-ms", "10000", file],
        env,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut unsat: Vec<String> = j["unsatisfiable"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().trim_start_matches(EX).to_string())
        .collect();
    unsat.sort();
    (j["consistent"].as_bool().unwrap(), unsat)
}

/// With the flag on, default `classify` against `HermiT` on the original files: never an unsat
/// class `HermiT` does not have, and the same consistency. The `ch2` family missed `P` and `Q`
/// through the wedge's subset blocking (B2, #661) until the parent-label guard went on by
/// default (#754); it now matches `HermiT`.
#[test]
fn classify_with_the_encoding_has_no_false_positive() {
    // (name, body, HermiT's unsat classes, the flag-on result: residual misses removed).
    let ch2b = ch2(CH2_RBOX);
    let ch2t = ch2(CH2_TRANS_RBOX);
    let cases: [(&str, &str, &[&str], &[&str]); 5] = [
        ("fw2", FW2, &["G"], &["G"]),
        ("ch2", &ch2b, &["G2", "P", "Q", "X"], &["G2", "P", "Q", "X"]),
        (
            "ch2_trans",
            &ch2t,
            &["G2", "P", "Q", "X"],
            &["G2", "P", "Q", "X"],
        ),
        ("symtrans", SYMTRANS, &["A", "A2"], &["A", "A2"]),
        ("lrec3", LREC3, &["A"], &["A"]),
    ];
    for (name, body, hermit, on) in cases {
        let fx = Fixture::new(&format!("classify-{name}"), body);
        let (consistent, unsat) = classify(fx.path(), &[ON]);
        assert!(consistent, "{name}");
        assert!(
            unsat.iter().all(|u| hermit.contains(&u.as_str())),
            "{name}: false unsat {unsat:?} (HermiT {hermit:?})"
        );
        assert_eq!(unsat, on, "{name}: the declared result changed");
    }
    for (name, body) in [("npa1", NPA1), ("abox1", ABOX1)] {
        let fx = Fixture::new(&format!("classify-{name}"), body);
        assert!(!classify(fx.path(), &[ON]).0, "{name} is inconsistent");
    }
}

/// Fable's `min2neg_sem` (#679 review): `Transitive(t)`, `A ⊑ ≥2 s.∀t.⊥`,
/// `(≥2 s.∀t.B) ⊑ D`, so `A ⊑ D` (`HermiT`). With the flag on, the negative `≥2` qualifier gets
/// an exact name, the classify wedge's label for `A` lacks `D`, and the pair is pruned on that
/// trusted `Sat`: a miss of the wedge's subset blocking (#661). The block check finds that model
/// invalid, so by default the pair is searched and found; with the check off it is still missed.
/// The per-pair `subclass` proves it in every arm.
const MIN2NEG_SEM: &str = "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))
Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:s))
TransitiveObjectProperty(:t)
SubClassOf(:A ObjectMinCardinality(2 :s ObjectAllValuesFrom(:t owl:Nothing)))
SubClassOf(ObjectMinCardinality(2 :s ObjectAllValuesFrom(:t :B)) :D)";

#[test]
fn min2neg_sem_is_found_with_the_block_check_and_missed_without_it() {
    let fx = Fixture::new("min2neg-sem", MIN2NEG_SEM);
    let (a, d) = (format!("{EX}A"), format!("{EX}D"));
    let a_d = serde_json::json!([a, d]);
    let check_off = ("RUSTDL_WEDGE_DISTRUST_INVALID", "0");
    for (env, found) in [
        (&[][..], true),
        (&[check_off][..], true),
        (&[ON][..], true),
        (&[ON, check_off][..], false),
    ] {
        // A budget that does not cut: at the default 5 ms a debug build under parallel tests
        // times out the flag-off pair (`incomplete`), and the row is not there to see.
        let args = [
            "classify",
            "--json",
            "--pair-timeout-ms",
            "10000",
            fx.path(),
        ];
        let out = run(&args, env);
        assert!(out.status.success(), "{env:?}");
        let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let rows = j["direct_subsumptions"].as_array().unwrap();
        assert_eq!(rows.contains(&a_d), found, "{env:?}: {rows:?}");
        assert_eq!(j["incomplete"], false, "{env:?}");
        let out = run(&["subclass", fx.path(), &a, &d], env);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "yes",
            "{env:?}"
        );
    }
}

/// B1: `alias1` is consistent through `classify`, `consistent` and `realize`, with the flag on
/// and off. Sabotage 8 (the consistency wedge's nominal base taken from the input's class
/// count) makes `classify` and `consistent` report it inconsistent.
#[test]
fn alias1_stays_consistent() {
    let fx = Fixture::new("alias1", ALIAS1);
    for env in [&[ON][..], &[]] {
        assert_eq!(classify(fx.path(), env), (true, Vec::new()), "{env:?}");
        let out = run(&["consistent", fx.path()], env);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "consistent",
            "{env:?}"
        );
        let out = run(&["realize", fx.path()], env);
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{env:?}: {text}");
        assert!(!text.contains("inconsistent"), "{env:?}: {text}");
        assert!(text.contains("http://ex/#a0"), "{env:?}: {text}");
    }
    // The encoding really applied (the canary is vacuous otherwise).
    let out = run(&["consistent", fx.path()], &[ON, TRACE]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("nonsimple encoding Applied"));
}
