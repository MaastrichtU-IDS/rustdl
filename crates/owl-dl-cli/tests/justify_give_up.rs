//! #396: `justify`, `repair` and `diagnose` must not read a reasoner give-up
//! as "not entailed".
//!
//! Each of their entailment probes used to fold a live-node-cap trip
//! (`RUSTDL_MAX_NODES`) into "not entailed" with nothing telling the caller. A
//! TOP-LEVEL give-up now prints `unknown` and exits 3 (the #363 A2 convention);
//! a give-up inside the search keeps the (sound) result, sets `incomplete`, and
//! warns on stderr.
//!
//! Each case runs the binary in its own process, so the `OnceLock`-cached
//! `RUSTDL_MAX_NODES` is read fresh every time. The control arm sets the cap to
//! `0` (disabled) and must give today's answer.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

// The #363 A2 fixture: C and D are satisfiable and unrelated, but each generates
// an `:r`-successor, so a tableau probe needs a node beyond the root and trips
// `RUSTDL_MAX_NODES=1`. `∀s.E` takes the ontology out of EL so the tableau runs
// on the full set (the query's ⊥-module drops it, and the module's EL "no" is
// re-checked on the full set).
const TOP_LEVEL: &str = r"Prefix(:=<http://ex/#>)
Ontology(<http://ex/justifygiveup>
  Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E))
  Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
  Declaration(NamedIndividual(:a))
  SubClassOf(:C ObjectSomeValuesFrom(:r :C))
  SubClassOf(:D ObjectSomeValuesFrom(:r :D))
  SubClassOf(:C ObjectAllValuesFrom(:s :E))
  ClassAssertion(:C :a)
)
";

// C ⊑ D has two justifications, {C ⊑ D} and {C ⊑ X, X ⊑ D}, both in the EL
// closure, so the top-level probe answers without the tableau. `C ⊑ ∃r.C` and
// `C ⊑ ∀r.E` are in the query's ⊥-module (r enters through C), so the
// enumeration's branch probes without a justification go to the tableau and trip
// the cap: the search gives up below the top level, and a justification may be
// missing. (`QuickXplain` itself never probes such a subset here, because the
// canonical order puts the two justifications first.)
const BRANCH: &str = r"Prefix(:=<http://ex/#>)
Ontology(<http://ex/justifysubset>
  Declaration(Class(:C)) Declaration(Class(:X)) Declaration(Class(:D)) Declaration(Class(:E))
  Declaration(ObjectProperty(:r))
  SubClassOf(:C :X)
  SubClassOf(:X :D)
  SubClassOf(:C :D)
  SubClassOf(:C ObjectSomeValuesFrom(:r :C))
  SubClassOf(:C ObjectAllValuesFrom(:r :E))
)
";

// C is unsatisfiable (its r-successor is A or B, and both are excluded), D is
// not. With the hyper wedge off, classify's unsat probe on C needs the tableau
// and trips the cap, so C is reported satisfiable without a verdict.
const UNSAT_CUT: &str = r"Prefix(:=<http://ex/dc#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/diagcut>
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
  Declaration(ObjectProperty(:r))
  SubClassOf(:C ObjectSomeValuesFrom(:r ObjectUnionOf(:A :B)))
  SubClassOf(ObjectSomeValuesFrom(:r :A) owl:Nothing)
  SubClassOf(ObjectSomeValuesFrom(:r :B) owl:Nothing)
)
";

// C ⊑ D has two justifications: {C ⊑ D}, in the EL closure, and
// {C ⊑ ∃r.(A ⊔ B), ∃r.A ⊑ D, ∃r.B ⊑ D}, which needs the tableau (with the hyper
// wedge off). At the cap the enumeration finds only {C ⊑ D}, so the one
// candidate repair is "remove C ⊑ D" — which does NOT break the entailment
// (HermiT agrees). Its verification probe gives up, and used to accept it.
const REPAIR: &str = r"Prefix(:=<http://ex/rg#>)
Ontology(<http://ex/repairgiveup>
  Declaration(Class(:C)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))
  Declaration(ObjectProperty(:r))
  SubClassOf(:C :D)
  SubClassOf(:C ObjectSomeValuesFrom(:r ObjectUnionOf(:A :B)))
  SubClassOf(ObjectSomeValuesFrom(:r :A) :D)
  SubClassOf(ObjectSomeValuesFrom(:r :B) :D)
)
";

// ⊤ ⊑ ∃r.(A ⊔ B) with both ∃r.A and ∃r.B unsatisfiable: ⊤ is unsatisfiable, so
// every class is, and the TBox-only ontology is inconsistent. `classify` does
// not flag that, so `diagnose` asks `is_consistent`, whose tableau trips the cap.
// The same shape with the justification written as `EquivalentClasses`, which
// sorts AFTER `SubClassOf`: `QuickXplain`'s first split then probes
// {C ⊑ ∃r.C, C ⊑ ∀r.E} alone, which needs the tableau and trips the cap. The
// result still entails, but its minimality is no longer guaranteed.
const QX: &str = r"Prefix(:=<http://ex/#>)
Ontology(<http://ex/justifyqx>
  Declaration(Class(:C)) Declaration(Class(:X)) Declaration(Class(:D)) Declaration(Class(:E))
  Declaration(ObjectProperty(:r))
  SubClassOf(:C ObjectSomeValuesFrom(:r :C))
  SubClassOf(:C ObjectAllValuesFrom(:r :E))
  EquivalentClasses(:C :X)
  EquivalentClasses(:X :D)
)
";

const ALL_UNSAT: &str = r"Prefix(:=<http://ex/au#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/allunsat>
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
  Declaration(ObjectProperty(:r))
  SubClassOf(owl:Thing ObjectSomeValuesFrom(:r ObjectUnionOf(:A :B)))
  SubClassOf(ObjectSomeValuesFrom(:r :A) owl:Nothing)
  SubClassOf(ObjectSomeValuesFrom(:r :B) owl:Nothing)
)
";

// `SubDataPropertyOf(sub, sup)` is NOT entailed (HermiT agrees): only the value 0
// is forced from `sub` to `sup`, and `sub`'s value 0 is impossible (it forces G,
// whose r-chain ends in P ⊔ Q, both empty). Until #917 the probe tested the value 0,
// with a guard for the case that `sub` cannot have it; main 293dcfd1 read the guard's
// give-up at cap 7 as "consistent" and printed a justification.
const DATA_GUARD: &str = r#"Prefix(:=<http://ex/dg#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex/dataguard>
  Declaration(DataProperty(:sub)) Declaration(DataProperty(:sup))
  Declaration(ObjectProperty(:r))
  Declaration(Class(:G)) Declaration(Class(:H1)) Declaration(Class(:H2))
  Declaration(Class(:H3)) Declaration(Class(:H4)) Declaration(Class(:P)) Declaration(Class(:Q))
  SubClassOf(DataHasValue(:sub "0"^^xsd:integer) DataHasValue(:sup "0"^^xsd:integer))
  SubClassOf(DataHasValue(:sub "0"^^xsd:integer) :G)
  SubClassOf(:G ObjectSomeValuesFrom(:r :H1))
  SubClassOf(:H1 ObjectSomeValuesFrom(:r :H2))
  SubClassOf(:H2 ObjectSomeValuesFrom(:r :H3))
  SubClassOf(:H3 ObjectSomeValuesFrom(:r :H4))
  SubClassOf(:H4 ObjectUnionOf(:P :Q))
  SubClassOf(:P owl:Nothing)
  SubClassOf(:Q owl:Nothing)
)
"#;

/// Writes a fixture to a per-test file (tests run in parallel).
struct Fixture(PathBuf);

impl Fixture {
    fn new(src: &str, tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-justify-give-up-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(&path, src).unwrap();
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

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|e| panic!("{e}: {}", self.stdout))
    }
}

fn run(cap: &str, args: &[&str]) -> Run {
    run_with(cap, &[], args)
}

fn run_with(cap: &str, extra_env: &[(&str, &str)], args: &[&str]) -> Run {
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .args(args)
        .envs(extra_env.iter().copied())
        .env("RUSTDL_MAX_NODES", cap)
        .output()
        .unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

const C: &str = "http://ex/#C";
const D: &str = "http://ex/#D";

#[test]
fn justify_prints_unknown_when_the_top_level_probe_gives_up() {
    let f = Fixture::new(TOP_LEVEL, "top-text");
    let capped = run("1", &["justify", f.path(), "subclass", C, D]);
    assert!(capped.stdout.starts_with("unknown"), "{}", capped.stdout);
    assert_eq!(capped.code, 3, "stderr: {}", capped.stderr);
    assert!(
        capped.stderr.contains("not a non-entailment"),
        "{}",
        capped.stderr
    );
    let control = run("0", &["justify", f.path(), "subclass", C, D]);
    assert_eq!(control.stdout.trim(), "not entailed (no justification)");
    assert_eq!(control.code, 0, "stderr: {}", control.stderr);
}

#[test]
fn justify_json_reports_unknown_when_the_top_level_probe_gives_up() {
    let f = Fixture::new(TOP_LEVEL, "top-json");
    for all in [false, true] {
        let mut args = vec!["justify", f.path(), "--json"];
        if all {
            args.push("--all");
        }
        args.extend(["subclass", C, D]);
        let capped = run("1", &args);
        let j = capped.json();
        assert_eq!(j["status"], "unknown", "all={all}: {j}");
        assert_eq!(j["incomplete"], true, "all={all}: {j}");
        assert_eq!(capped.code, 3, "all={all}");
        let control = run("0", &args);
        let j = control.json();
        assert_eq!(j["status"], "not-entailed", "all={all}: {j}");
        assert_eq!(j["incomplete"], false, "all={all}: {j}");
        assert_eq!(control.code, 0, "all={all}");
    }
}

#[test]
fn justify_all_json_flags_a_branch_probe_give_up() {
    let f = Fixture::new(BRANCH, "branch-json");
    let args = ["justify", f.path(), "--json", "--all", "subclass", C, D];
    let capped = run("1", &args);
    let j = capped.json();
    // The result stays sound: entailed, and every justification shown entails.
    assert_eq!(j["status"], "entailed", "{j}");
    assert!(!j["justifications"].as_array().unwrap().is_empty(), "{j}");
    assert_eq!(j["incomplete"], true, "{j}");
    // A pruned branch can hide a justification, not unminimize a found one:
    // each `QuickXplain` here finished without a give-up.
    assert_eq!(j["enumeration_complete"], false, "{j}");
    assert_eq!(j["minimal"], true, "{j}");
    assert_eq!(capped.code, 0);
    assert!(
        capped.stderr.contains("gave up during the search"),
        "{}",
        capped.stderr
    );

    let control = run("0", &args);
    let j = control.json();
    assert_eq!(j["status"], "entailed", "{j}");
    assert_eq!(j["justifications"].as_array().unwrap().len(), 2, "{j}");
    assert_eq!(j["incomplete"], false, "{j}");
    assert_eq!(j["minimal"], true, "{j}");
    assert_eq!(j["enumeration_complete"], true, "{j}");
    assert!(control.stderr.is_empty(), "{}", control.stderr);
}

#[test]
fn justify_flags_a_quickxplain_give_up_as_not_minimal() {
    let f = Fixture::new(QX, "qx");
    let args = ["justify", f.path(), "--json", "subclass", C, D];
    let capped = run("1", &args);
    let j = capped.json();
    assert_eq!(j["status"], "entailed", "{j}");
    assert_eq!(j["incomplete"], true, "{j}");
    assert_eq!(j["minimal"], false, "{j}");
    assert_eq!(capped.code, 0);
    assert!(
        capped.stderr.contains("gave up during the search"),
        "{}",
        capped.stderr
    );
    let text = run("1", &["justify", f.path(), "subclass", C, D]);
    assert!(
        text.stdout.contains("minimality NOT guaranteed"),
        "{}",
        text.stdout
    );
    let control = run("0", &args);
    let j = control.json();
    assert_eq!(j["incomplete"], false, "{j}");
    assert_eq!(j["minimal"], true, "{j}");
}

#[test]
fn justify_laconic_survives_a_give_up_inside_the_search() {
    // The test binary is a debug build, so laconic's entailment `debug_assert!`
    // runs: a give-up there must not read as a definite "no" and panic.
    let f = Fixture::new(BRANCH, "laconic");
    let args = [
        "justify",
        f.path(),
        "--json",
        "--all",
        "--laconic",
        "subclass",
        C,
        D,
    ];
    let capped = run("1", &args);
    assert_eq!(capped.code, 0, "stderr: {}", capped.stderr);
    let j = capped.json();
    assert_eq!(j["status"], "entailed", "{j}");
    assert_eq!(j["incomplete"], true, "{j}");
    let control = run("0", &args);
    assert_eq!(control.json()["incomplete"], false);
}

#[test]
fn justify_property_kind_prints_unknown_when_its_consistency_probe_gives_up() {
    // `subproperty` reduces to an inconsistency probe. The consistency wedge
    // would decide it without the tableau, so turn it off.
    let f = Fixture::new(TOP_LEVEL, "property");
    let wedge_off = [("RUSTDL_WEDGE_CONSISTENCY", "0")];
    let args = [
        "justify",
        f.path(),
        "subproperty",
        "http://ex/#r",
        "http://ex/#s",
    ];
    let capped = run_with("1", &wedge_off, &args);
    assert!(capped.stdout.starts_with("unknown"), "{}", capped.stdout);
    assert_eq!(capped.code, 3);
    let control = run_with("0", &wedge_off, &args);
    assert_eq!(control.stdout.trim(), "not entailed (no justification)");
    assert_eq!(control.code, 0);
}

#[test]
fn repair_prints_unknown_when_the_top_level_probe_gives_up() {
    // Today this printed "not entailed; nothing to repair".
    let f = Fixture::new(TOP_LEVEL, "repair-top");
    let capped = run("1", &["repair", f.path(), "subclass", C, D]);
    assert!(capped.stdout.starts_with("unknown"), "{}", capped.stdout);
    assert_eq!(capped.code, 3);
    let control = run("0", &["repair", f.path(), "subclass", C, D]);
    assert_eq!(control.stdout.trim(), "not entailed; nothing to repair");
    assert_eq!(control.code, 0);
}

#[test]
fn repair_does_not_claim_completeness_after_a_give_up() {
    let f = Fixture::new(BRANCH, "repair-subset");
    let capped = run("1", &["repair", f.path(), "subclass", C, D]);
    assert_eq!(capped.code, 0, "stderr: {}", capped.stderr);
    assert!(
        capped.stderr.contains("gave up during the search"),
        "{}",
        capped.stderr
    );
    // The verification probes give up here too, so no repair is verified; none
    // may be presented as complete either way.
    assert!(!capped.stdout.contains("— complete"), "{}", capped.stdout);
    assert!(
        capped.stdout.contains("verification gave up"),
        "{}",
        capped.stdout
    );
    let control = run("0", &["repair", f.path(), "subclass", C, D]);
    assert!(control.stdout.contains("— complete"), "{}", control.stdout);
    assert!(control.stderr.is_empty(), "{}", control.stderr);
}

#[test]
fn diagnose_does_not_present_a_given_up_consistency_check_as_a_verdict() {
    let f = Fixture::new(ALL_UNSAT, "diagnose");
    let capped = run("1", &["diagnose", f.path()]);
    assert_eq!(capped.code, 0, "stderr: {}", capped.stderr);
    assert!(
        capped.stdout.contains("consistent (NOT witnessed"),
        "{}",
        capped.stdout
    );
    assert!(
        capped.stderr.contains("consistency check gave up"),
        "{}",
        capped.stderr
    );
    let control = run("0", &["diagnose", f.path()]);
    assert!(
        control.stdout.contains("# consistency: INCONSISTENT"),
        "{}",
        control.stdout
    );
}

#[test]
fn repair_never_reports_a_removal_whose_verification_gave_up() {
    // The hyper wedge would prove the hidden justification without the tableau.
    let f = Fixture::new(REPAIR, "repair-verify");
    let wedge_off = [("RUSTDL_HYPERTABLEAU", "0")];
    let args = [
        "repair",
        f.path(),
        "subclass",
        "http://ex/rg#C",
        "http://ex/rg#D",
    ];
    let capped = run_with("1", &wedge_off, &args);
    assert_eq!(capped.code, 0, "stderr: {}", capped.stderr);
    // On 293dcfd1 this printed "repair 1 (remove 1 axiom(s)): C SubClassOf D".
    assert!(!capped.stdout.contains("repair 1"), "{}", capped.stdout);
    assert!(
        capped.stdout.contains("no verifiable axiom removal found"),
        "{}",
        capped.stdout
    );
    assert!(
        capped
            .stdout
            .contains("1 candidate(s) dropped (verification gave up"),
        "{}",
        capped.stdout
    );
    assert!(
        capped.stderr.contains("gave up during the search"),
        "{}",
        capped.stderr
    );

    // Uncapped, all three repairs are found and verified.
    let control = run_with("0", &wedge_off, &args);
    assert!(
        control.stdout.contains("# 3 minimal repair(s)"),
        "{}",
        control.stdout
    );
    assert!(
        !control.stdout.contains("verification gave up"),
        "{}",
        control.stdout
    );
}

#[test]
fn diagnose_does_not_report_coherence_after_a_cut_unsat_probe() {
    // The hyper wedge would prove C unsatisfiable without the tableau.
    let f = Fixture::new(UNSAT_CUT, "diagnose-cut");
    let wedge_off = [("RUSTDL_HYPERTABLEAU", "0")];
    let capped = run_with("1", &wedge_off, &["diagnose", f.path()]);
    assert_eq!(capped.code, 0, "stderr: {}", capped.stderr);
    // On 293dcfd1 this printed "# coherent: no unsatisfiable classes".
    assert!(
        !capped.stdout.contains("no unsatisfiable classes"),
        "{}",
        capped.stdout
    );
    assert!(
        capped.stdout.contains("check(s) gave up"),
        "{}",
        capped.stdout
    );
    assert!(
        capped.stderr.contains("hit the node cap"),
        "{}",
        capped.stderr
    );
    let control = run_with("0", &wedge_off, &["diagnose", f.path()]);
    assert!(
        control.stdout.contains("# unsatisfiable: 1"),
        "{}",
        control.stdout
    );
    // No give-up. The input is not pure EL, so since #752 the one stderr line is the
    // unsat list's completeness warning (`diagnose_completeness_cli.rs`), not a give-up.
    assert!(
        !control.stderr.contains("hit the node cap"),
        "{}",
        control.stderr
    );
    assert_eq!(
        control.stderr.trim().lines().count(),
        1,
        "only #752's warning: {}",
        control.stderr
    );
    assert!(
        control
            .stderr
            .contains("NOT GUARANTEED COMPLETE: diagnose's list"),
        "{}",
        control.stderr
    );
}

/// A probe cut by the node cap is `unknown`, for a data property query that is entailed and
/// for one that is not (#396; since #917 there is one probe and no guard). The cuts are set
/// by the node cap, not by time.
#[test]
fn a_data_property_guard_give_up_never_reports_an_entailment() {
    // The consistency wedge would decide both probes without the tableau.
    let f = Fixture::new(DATA_GUARD, "data-guard");
    let wedge_off = [("RUSTDL_WEDGE_CONSISTENCY", "0")];
    let args = [
        "justify",
        f.path(),
        "--json",
        "subdata-property",
        "http://ex/dg#sub",
        "http://ex/dg#sup",
    ];
    let control = run_with("0", &wedge_off, &args);
    assert_eq!(control.json()["status"], "not-entailed");
    let cut = run_with("1", &wedge_off, &args);
    assert_eq!(cut.json()["status"], "unknown", "{}", cut.stdout);
    assert_eq!(cut.code, 3);
    for cap in 1..=16 {
        let capped = run_with(&cap.to_string(), &wedge_off, &args);
        assert_ne!(capped.json()["status"], "entailed", "cap {cap}");
    }
    // With G as its domain `sub` has no value at all, so the inclusion holds.
    let empty = DATA_GUARD.replace(
        "  SubClassOf(:G ",
        "  DataPropertyDomain(:sub :G)\n  SubClassOf(:G ",
    );
    let f = Fixture::new(&empty, "data-guard-empty");
    let mut args = args;
    args[1] = f.path();
    let control = run_with("0", &wedge_off, &args);
    assert_eq!(control.json()["status"], "entailed");
    let cut = run_with("1", &wedge_off, &args);
    assert_eq!(cut.json()["status"], "unknown", "{}", cut.stdout);
    for cap in 1..=16 {
        let capped = run_with(&cap.to_string(), &wedge_off, &args);
        assert_ne!(capped.json()["status"], "not-entailed", "cap {cap}");
    }
}

/// Conversion uses a `HasKey` only beside assertions, so the axioms that ask a property query
/// turn it off. The answer is then open, and the output names the key.
#[test]
fn a_key_that_the_query_turns_off_is_reported() {
    let key = "Prefix(:=<http://ex/k#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/k>
  Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
  Declaration(NamedIndividual(:i)) Declaration(NamedIndividual(:j))
  HasKey(owl:Thing () (:p)) DataPropertyAssertion(:p :i \"x\") DataPropertyAssertion(:p :j \"x\")
)
";
    let f = Fixture::new(key, "key-open");
    let query = ["subdata-property", "http://ex/k#p", "http://ex/k#q"];
    let args = [&["justify", f.path(), "--json"][..], &query].concat();
    let open = run_with("0", &[], &args);
    assert_eq!(open.code, 3, "{}", open.stderr);
    assert_eq!(open.json()["status"], "unknown");
    let dropped = open.json()["dropped"].clone();
    assert!(dropped.to_string().contains("HasKey"), "{dropped}");
    assert!(open.stderr.contains("HasKey"), "{}", open.stderr);
    let repair = [&["repair", f.path()][..], &query].concat();
    let open = run_with("0", &[], &repair);
    assert_eq!(open.code, 3, "{}", open.stderr);
    assert!(open.stderr.contains("HasKey"), "{}", open.stderr);

    // The key makes `i` and `j` the same: everything is entailed, and one axiom less is a repair.
    let clash = key.replace("\"x\")\n)", "\"x\")\n  DifferentIndividuals(:i :j)\n)");
    let f = Fixture::new(&clash, "key-clash");
    let args = [&["justify", f.path(), "--json"][..], &query].concat();
    let found = run_with("0", &[], &args);
    assert_eq!(found.json()["status"], "entailed", "{}", found.stdout);
    let repair = [&["repair", f.path()][..], &query].concat();
    let found = run_with("0", &[], &repair);
    assert_eq!(found.code, 0, "{}", found.stderr);
    assert!(
        !found.stdout.contains("nothing to repair"),
        "{}",
        found.stdout
    );
}

/// With `--all`, one check of a part of the ontology drops the key that the input drops anyway.
/// It is one key, not two.
#[test]
fn a_dropped_key_is_counted_once() {
    let key = "Prefix(:=<http://ex/k#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/k>
  Declaration(DataProperty(:p)) Declaration(DataProperty(:q)) Declaration(DataProperty(:t))
  HasKey(owl:Thing () (:p)) DisjointDataProperties(:p :q)
  DataPropertyRange(:t DatatypeRestriction(xsd:integer xsd:minInclusive \"3\"^^xsd:integer))
)
";
    let f = Fixture::new(key, "key-once");
    for all in [&["--all"][..], &[]] {
        let query = ["disjoint-data-property", "http://ex/k#p", "http://ex/k#q"];
        let args = [&["justify", f.path(), "--json"][..], all, &query].concat();
        let found = run_with("0", &[], &args);
        assert_eq!(found.json()["status"], "entailed", "{}", found.stderr);
        let dropped = found.json()["dropped"].clone();
        let counts: Vec<_> = dropped.as_object().unwrap().values().collect();
        assert_eq!(counts, [1], "{dropped}");
    }
}

/// The rules that go over the grounding limit depend on how many individuals there are, so a
/// query's own individuals can turn off another rule than the one dropped from the input, and
/// the number of dropped rules stays the same. The input is inconsistent by the rule it keeps.
#[test]
fn a_query_that_turns_another_rule_off() {
    let onto = "Prefix(:=<http://ex/w#>)
Ontology(<http://ex/w>
  Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
  Declaration(Class(:G)) Declaration(Class(:H))
  Declaration(ObjectProperty(:a)) Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
  Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:u)) Declaration(ObjectProperty(:v))
  Declaration(NamedIndividual(:i0)) Declaration(NamedIndividual(:i1))
  Declaration(NamedIndividual(:i2)) Declaration(NamedIndividual(:i3))
  Declaration(NamedIndividual(:i4)) Declaration(NamedIndividual(:i5))
  ReflexiveObjectProperty(:r) ReflexiveObjectProperty(:s)
  ClassAssertion(:C :i0) ClassAssertion(ObjectComplementOf(:D) :i0)
  DLSafeRule(Body(ObjectPropertyAtom(:r Variable(<urn:swrl#x>) Variable(<urn:swrl#y>))
      ObjectPropertyAtom(:s Variable(<urn:swrl#x>) Variable(<urn:swrl#y>))
      ClassAtom(:C Variable(<urn:swrl#x>)))
    Head(ClassAtom(:D Variable(<urn:swrl#y>)) ClassAtom(:G Variable(<urn:swrl#y>))
      ClassAtom(:H Variable(<urn:swrl#y>))))
  DLSafeRule(Body(ObjectPropertyAtom(:a Variable(<urn:swrl#x>) Variable(<urn:swrl#x>))
      ClassAtom(:E Variable(<urn:swrl#x>)))
    Head(ObjectPropertyAtom(:u Variable(<urn:swrl#x>) Variable(<urn:swrl#x>))
      ObjectPropertyAtom(:v Variable(<urn:swrl#x>) Variable(<urn:swrl#x>))
      ClassAtom(:F Variable(<urn:swrl#x>)) ClassAtom(:G Variable(<urn:swrl#x>))
      ClassAtom(:H Variable(<urn:swrl#x>))))
)
";
    let consistent = onto.replace("ClassAssertion(:C :i0)", "");
    let limit = [("RUSTDL_RULE_GROUNDING_MAX", "60")];
    for (src, name, want) in [
        (consistent.as_str(), "rules-ok", "not-entailed"),
        (onto, "rules-clash", "entailed"),
    ] {
        let f = Fixture::new(src, name);
        for kind in ["subproperty", "disjoint-property"] {
            let query = [kind, "http://ex/w#a", "http://ex/w#t"];
            let args = [&["justify", f.path(), "--json"][..], &query].concat();
            let found = run_with("0", &limit, &args);
            assert_eq!(found.json()["status"], want, "{kind} {}", found.stderr);
            assert!(found.stdout.contains("grounding"), "{}", found.stdout);
        }
    }
}
