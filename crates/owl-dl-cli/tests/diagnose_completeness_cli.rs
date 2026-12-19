//! #752: `diagnose` and `report` say when their list of unsatisfiable classes is not
//! guaranteed complete. Before, both took classify's unsat set, where the wedge's trusted
//! `Sat` answers first (#661, #674), and dropped its completeness signals: `par1t` read
//! "# coherent: no unsatisfiable classes" with an empty stderr and `report` said "No
//! problems found … Sound by construction" (`HermiT`: `Q` unsat), and `cap_lp3` listed `X`
//! only (`HermiT`: `P`, `Q`, `X`). Signal plumbing only: the answers are unchanged, and the
//! misses are pinned here as they are today.
#![allow(clippy::unwrap_used)]

use std::process::Command;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Runs the binary with no inherited `RUSTDL_*` settings.
fn run(args: &[&str]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    let out = cmd.args(args).output().unwrap();
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8(out.stdout).unwrap(),
        stderr: String::from_utf8(out.stderr).unwrap(),
    }
}

fn cli_fixture(rel: &str) -> String {
    format!("{}/tests/fixtures/{rel}", env!("CARGO_MANIFEST_DIR"))
}

/// Pure EL, `X ⊑ ∃r.Y`, `Range(r, F)`, `Y ⊓ F ⊑ ⊥`: `X` unsat, and `classify --json`
/// reads `completeness_guaranteed: true` (checked below, so the control cannot drift).
fn el_control() -> String {
    format!(
        "{}/../owl-dl-verify/tests/fixtures/unsatconj.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

const WARNING: &str = "NOT GUARANTEED COMPLETE: diagnose's list of unsatisfiable classes";
const HEADER: &str = "# completeness: NOT guaranteed, unsatisfiable classes may be missing";
const BANNER: &str = "<strong>Not guaranteed complete:</strong>";
const FOOT: &str = "The list of unsatisfiable classes is not guaranteed complete";

fn assert_diagnose_warns(path: &str) -> Run {
    let r = run(&["diagnose", path]);
    assert_eq!(r.code, 0, "{path}: {}", r.stderr);
    assert!(r.stderr.contains(WARNING), "{path}: {}", r.stderr);
    assert!(
        r.stderr.contains("trusted_sat_refutations"),
        "{path}: {}",
        r.stderr
    );
    assert!(
        !r.stdout.contains(WARNING),
        "{path}: the warning is not output"
    );
    // The header line sits right after the consistency line, before any class.
    let lines: Vec<&str> = r.stdout.lines().collect();
    assert_eq!(
        lines[1], "# consistency: consistent",
        "{path}: {}",
        r.stdout
    );
    assert!(lines[2].starts_with(HEADER), "{path}: {}", r.stdout);
    r
}

fn report(path: &str) -> String {
    let r = run(&["report", path]);
    assert_eq!(r.code, 0, "{path}: {}", r.stderr);
    r.stdout
}

/// `par1t` (#661's wedge miss): `HermiT` says `Q` is unsat; diagnose finds nothing.
/// Known miss, #661: the stdout below pins today's answer; flip it when fixed.
#[test]
fn diagnose_and_report_warn_on_par1t() {
    let path = cli_fixture("nonsimple_tableau/par1t.ofn");
    let r = assert_diagnose_warns(&path);
    assert!(
        r.stdout
            .lines()
            .any(|l| l == "# coherent: no unsatisfiable classes"),
        "known miss (#661), now signalled: {}",
        r.stdout
    );
    let html = report(&path);
    assert!(html.contains(BANNER), "{html}");
    assert!(html.contains(FOOT), "{html}");
    assert!(!html.contains("No problems found"), "{html}");
    assert!(html.contains("No unsatisfiable class found"), "{html}");
}

/// `cap_lp3` (#674's state-cap shape): `HermiT` says `P`, `Q`, `X`; diagnose lists `X`.
/// Known miss, #674: the count pins today's answer; flip it when fixed.
#[test]
fn diagnose_and_report_warn_on_cap_lp3() {
    let path = cli_fixture("tableau_parent_eq/cap_lp3.ofn");
    let r = assert_diagnose_warns(&path);
    assert!(
        r.stdout.contains("# unsatisfiable: 1  (1 root, 0 derived)"),
        "known miss (#674), now signalled: {}",
        r.stdout
    );
    assert!(r.stdout.contains("ROOT  http://ex/#X"), "{}", r.stdout);
    let html = report(&path);
    assert!(html.contains(BANNER), "{html}");
    assert!(html.contains(FOOT), "{html}");
}

/// Control: a pure-EL ontology whose classification is guaranteed complete gets no
/// warning, no header line, no banner and no footer caveat; a coherent one keeps "No
/// problems found".
#[test]
fn a_guaranteed_complete_unsat_list_gets_no_warning() {
    let path = el_control();
    let c = run(&["classify", "--json", &path]);
    assert_eq!(c.code, 0, "{}", c.stderr);
    let v: serde_json::Value = serde_json::from_str(&c.stdout).unwrap();
    assert_eq!(
        v["completeness_guaranteed"], true,
        "the control drifted: {v}"
    );

    let r = run(&["diagnose", &path]);
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(r.stderr.is_empty(), "{}", r.stderr);
    assert!(!r.stdout.contains("# completeness:"), "{}", r.stdout);
    assert!(r.stdout.contains("ROOT  http://ex.org/X"), "{}", r.stdout);
    let html = report(&path);
    assert!(!html.contains(BANNER), "{html}");
    assert!(!html.contains(FOOT), "{html}");

    let coherent =
        std::env::temp_dir().join(format!("rustdl-752-coherent-{}.ofn", std::process::id()));
    std::fs::write(
        &coherent,
        "Prefix(:=<http://ex/#>)\nOntology(<http://ex/c752>\n  Declaration(Class(:A)) \
         Declaration(Class(:B)) Declaration(ObjectProperty(:r))\n  \
         SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n)\n",
    )
    .unwrap();
    let coherent_path = coherent.to_str().unwrap().to_string();
    let r = run(&["diagnose", &coherent_path]);
    let html = report(&coherent_path);
    let _ = std::fs::remove_file(&coherent);
    assert!(r.stderr.is_empty(), "{}", r.stderr);
    assert!(
        r.stdout.contains("# coherent: no unsatisfiable classes"),
        "{}",
        r.stdout
    );
    assert!(html.contains("No problems found"), "{html}");
    assert!(!html.contains(BANNER) && !html.contains(FOOT), "{html}");
}
