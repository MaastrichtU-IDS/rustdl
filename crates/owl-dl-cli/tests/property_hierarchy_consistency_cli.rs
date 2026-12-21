//! #732: `property-hierarchy` decides the ontology's consistency past the cheap query
//! guard. An inconsistency is an error (exit 1), a give-up keeps the hierarchy with
//! `consistency_undetermined` and a warning naming its own budget, and a trusted wedge
//! `Sat` sets `relies_on_trusted_consistency` with the note `classify` prints.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

const HEAD: &str = "Prefix(:=<http://ex.org/t#>)\n\
                    Ontology(<http://ex.org/t>\n\
                    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))\n\
                    Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
                    SubObjectPropertyOf(:s :r) DisjointClasses(:A :D)\n";

/// Writes a fixture to a per-test file (tests run in parallel).
struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str, body: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-prophier-consistency-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(&path, format!("{HEAD}{body})\n")).unwrap();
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

/// Runs the binary with no inherited `RUSTDL_*` settings, plus `env`.
fn run(args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    cmd.envs(env.iter().copied());
    let out = cmd.args(args).output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn json(stdout: &str) -> serde_json::Value {
    serde_json::from_str(stdout).unwrap()
}

/// Fable's #735 review, F1: `lp3_tbox` is inconsistent (`HermiT` and Konclude). Its
/// decision needs the per-query scope `consistent` holds (#674), and without it the
/// main tableau's model rests on a pair block under unencoded chains (#712).
#[test]
fn lp3_tbox_is_inconsistent() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/prophier/lp3_tbox.ofn"
    );
    // Keep a live-node budget independent of debug build speed.
    let limits = [
        ("RUSTDL_PROPERTY_CONSISTENCY_MS", "0"),
        ("RUSTDL_MAX_NODES", "50000"),
    ];
    let (code, _, stderr) = run(&["property-hierarchy", "--json", path], &limits);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("ontology is inconsistent"), "{stderr}");
    let (_, stdout, stderr) = run(&["consistent", "--json", path], &limits);
    assert_eq!(json(&stdout)["consistent"], false, "control: {stderr}");
}

/// A give-up keeps the hierarchy, sets the field, and warns with its own budget's name.
#[test]
fn a_give_up_warns_with_its_own_budget() {
    let mut body = String::new();
    for k in 0..500 {
        let _ = writeln!(
            body,
            "ObjectPropertyAssertion(:r :x{k} :y{k}) ClassAssertion(ObjectAllValuesFrom(:r :A) :x{k}) \
             ClassAssertion(:B :y{k})"
        );
    }
    let f = Fixture::new("giveup", &body);
    let (code, stdout, stderr) = run(
        &["property-hierarchy", "--json", f.path()],
        &[("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1")],
    );
    assert_eq!(code, 0, "{stderr}");
    let j = json(&stdout);
    assert_eq!(j["consistency_undetermined"], true);
    assert!(
        stderr.contains("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS"),
        "{stderr}"
    );
    assert!(!stderr.contains("exits 3"), "{stderr}");
}

/// A trusted wedge `Sat` sets the field and prints `classify`'s note; with the wedge off
/// the main tableau decides it and neither appears.
#[test]
fn a_trusted_wedge_sat_is_reported() {
    let f = Fixture::new(
        "trusted",
        "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) ObjectPropertyAssertion(:s :i :j)\n",
    );
    let note = "took the ontology as consistent on the consistency wedge's model alone";
    let (code, stdout, stderr) = run(&["property-hierarchy", "--json", f.path()], &[]);
    assert_eq!(code, 0, "{stderr}");
    let j = json(&stdout);
    assert_eq!(j["relies_on_trusted_consistency"], true);
    assert_eq!(j["consistency_undetermined"], false);
    assert!(stderr.contains(note), "{stderr}");
    let (code, stdout, stderr) = run(
        &["property-hierarchy", "--json", f.path()],
        &[("RUSTDL_WEDGE_CONSISTENCY", "0")],
    );
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(json(&stdout)["relies_on_trusted_consistency"], false);
    assert!(!stderr.contains(note), "{stderr}");
}

/// #739: `disjoint`'s property half and `realize --properties` take the same decision:
/// a give-up flags the answer (an empty one too) and names the renamed budget; a
/// trusted wedge `Sat` is in `disjoint --json` and prints the note on both commands.
#[test]
fn disjoint_and_realize_properties_report_the_decision() {
    let mut body = String::new();
    for k in 0..500 {
        let _ = writeln!(
            body,
            "ObjectPropertyAssertion(:r :x{k} :y{k}) ClassAssertion(ObjectAllValuesFrom(:r :A) :x{k}) \
             ClassAssertion(:B :y{k})"
        );
    }
    let f = Fixture::new("giveup739", &body);
    let ms = [("RUSTDL_PROPERTY_CONSISTENCY_MS", "1")];
    let (code, stdout, stderr) = run(&["disjoint", "--json", f.path()], &ms);
    assert_eq!(code, 0, "{stderr}");
    let j = json(&stdout);
    assert_eq!(j["consistency_undetermined"], true, "{stdout}");
    assert_eq!(j["disjoint_object_properties"], serde_json::json!([]));
    assert!(
        stderr.contains("RUSTDL_PROPERTY_CONSISTENCY_MS"),
        "{stderr}"
    );
    let (code, _, stderr) = run(&["realize", "--properties", f.path()], &ms);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("realize --properties: the ontology's consistency could not be decided"),
        "{stderr}"
    );

    let f = Fixture::new(
        "trusted739",
        "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) ObjectPropertyAssertion(:s :i :j)\n",
    );
    let note = "took the ontology as consistent on the consistency wedge's model alone";
    let (code, stdout, stderr) = run(&["disjoint", "--json", f.path()], &[]);
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(json(&stdout)["relies_on_trusted_consistency"], true);
    assert!(
        stderr.contains(&format!("disjoint (properties) {note}")),
        "{stderr}"
    );
    let (code, _, stderr) = run(&["realize", "--properties", f.path()], &[]);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains(&format!("realize --properties {note}")),
        "{stderr}"
    );
    let (_, stdout, _) = run(
        &["disjoint", "--json", f.path()],
        &[("RUSTDL_WEDGE_CONSISTENCY", "0")],
    );
    assert_eq!(json(&stdout)["relies_on_trusted_consistency"], false);
}

/// Fable's #740 review. F1: `justify … property` asks its oracle per candidate, and the
/// oracle's edge set takes no consistency decision (one per call multiplied a 2 s give-up).
/// The control proves the trace fires: `realize --properties` on the same file prints it.
/// F4: the trace names the surface, also under `=report`.
#[test]
fn justify_runs_no_property_decision_and_traces_name_the_surface() {
    let f = Fixture::new(
        "justify739",
        "TransitiveObjectProperty(:r) ObjectPropertyAssertion(:r :a :b) \
         ObjectPropertyAssertion(:r :b :c)\n",
    );
    let trace = [("RUSTDL_TRACE", "1")];
    let decided = ": consistency decided";
    let (code, _, stderr) = run(&["realize", "--properties", f.path()], &trace);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains(&format!("materialize_property_assertions{decided}")),
        "control: the trace fires: {stderr}"
    );
    let (code, stdout, stderr) = run(
        &[
            "justify",
            f.path(),
            "property",
            "http://ex.org/t#a",
            "http://ex.org/t#r",
            "http://ex.org/t#c",
        ],
        &trace,
    );
    assert_eq!(code, 0, "{stdout}\n{stderr}");
    assert!(stdout.contains("justification"), "{stdout}");
    assert!(
        !stderr.contains(decided),
        "a decision inside justify: {stderr}"
    );
    let (code, _, stderr) = run(
        &["disjoint", f.path()],
        &[("RUSTDL_PROPERTY_CONSISTENCY", "report")],
    );
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains(&format!("disjoint_properties{decided}")),
        "report traces the surface: {stderr}"
    );
}

/// F3: under `RUSTDL_PROPERTY_CONSISTENCY=0` the property half is 0.6's light route, and
/// stderr is 0.6's: the generic warning on `disjoint`'s text path, none on
/// `realize --properties`. (The light check's give-up, forced by turning the wedge off.)
#[test]
fn the_flag_off_prints_the_old_warnings() {
    let f = Fixture::new(
        "off739",
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q)) \
         DisjointObjectProperties(:p :q) \
         ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) \
         ObjectPropertyAssertion(:s :i :j)\n",
    );
    let env = [
        ("RUSTDL_PROPERTY_CONSISTENCY", "0"),
        ("RUSTDL_WEDGE_CONSISTENCY", "0"),
    ];
    let (code, _, stderr) = run(&["disjoint", f.path()], &env);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        stderr.contains("disjoint (properties): the KB's consistency could not be determined"),
        "0.6's warning: {stderr}"
    );
    assert!(
        !stderr.contains("RUSTDL_PROPERTY_CONSISTENCY_MS"),
        "{stderr}"
    );
    let (code, _, stderr) = run(&["realize", "--properties", f.path()], &env);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        !stderr.contains("RUSTDL_PROPERTY_CONSISTENCY_MS"),
        "{stderr}"
    );
    assert!(!stderr.contains("could not be"), "{stderr}");
}

/// #739 after #737: the property half's string-language cut is in `disjoint --json`
/// and warned on `disjoint` and `realize --properties` (#737's fixture).
#[test]
fn a_string_check_cut_is_reported_by_disjoint_and_realize_properties() {
    let path = std::env::temp_dir().join(format!(
        "rustdl-prophier-consistency-{}-sci739.ofn",
        std::process::id()
    ));
    std::fs::write(
        &path,
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://e/sci739>\n\
         Declaration(DataProperty(:p)) Declaration(NamedIndividual(:x))\n\
         ClassAssertion(DataMinCardinality(677 :p DatatypeRestriction(xsd:string \
         xsd:pattern \"[a-z]{2}\")) :x)\n)\n",
    )
    .unwrap();
    let f = path.to_str().unwrap();
    let work = [("RUSTDL_STRING_CHECK_WORK", "1")];
    let (code, stdout, stderr) = run(&["disjoint", "--json", f], &work);
    assert_eq!(code, 0, "{stderr}");
    assert!(
        json(&stdout)["string_check_incomplete"].as_u64().unwrap() > 0,
        "{stdout}"
    );
    assert!(stderr.contains("disjoint (properties) cut"), "{stderr}");
    let (code, _, stderr) = run(&["realize", "--properties", f], &work);
    assert_eq!(code, 0, "{stderr}");
    assert!(stderr.contains("realize --properties cut"), "{stderr}");
    let _ = std::fs::remove_file(&path);
}
