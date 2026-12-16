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
    let (code, _, stderr) = run(&["property-hierarchy", "--json", path], &[]);
    assert_eq!(code, 1, "{stderr}");
    assert!(stderr.contains("ontology is inconsistent"), "{stderr}");
    let (_, stdout, stderr) = run(&["consistent", "--json", path], &[]);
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
