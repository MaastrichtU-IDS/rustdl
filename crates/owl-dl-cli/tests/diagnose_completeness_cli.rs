//! #752: `diagnose` and `report` say when their list of unsatisfiable classes is not
//! guaranteed complete. Before, both took classify's unsat set, where the wedge's trusted
//! `Sat` answers first (#661, #674), and dropped its completeness signals: `par1t` read
//! "# coherent: no unsatisfiable classes" with an empty stderr and `report` said "No
//! problems found … Sound by construction" (`HermiT`: `Q` unsat), and `cap_lp3` listed `X`
//! only (`HermiT`: `P`, `Q`, `X`). The warnings remain even when those classes are found.
#![allow(clippy::unwrap_used)]

use std::process::Command;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

/// Runs the binary with no inherited `RUSTDL_*` settings.
fn run(args: &[&str]) -> Run {
    run_env(args, &[])
}

/// [`run`] plus `env`.
fn run_env(args: &[&str], env: &[(&str, &str)]) -> Run {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    let out = cmd.envs(env.iter().copied()).args(args).output().unwrap();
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

/// `par1t`: `HermiT` says `Q` is unsat. The parent-label guard (#754, default on) finds it.
/// The answer still rests on trusted `Sat`s, so the warnings stay.
#[test]
fn diagnose_and_report_warn_on_par1t() {
    let path = cli_fixture("nonsimple_tableau/par1t.ofn");
    let r = assert_diagnose_warns(&path);
    assert!(
        r.stdout.contains("# unsatisfiable: 1  (1 root, 0 derived)")
            && r.stdout.contains("ROOT  http://ex/#Q"),
        "{}",
        r.stdout
    );
    assert!(
        !r.stdout.contains("# coherent"),
        "no coherence claim: {}",
        r.stdout
    );
    assert!(
        r.stderr
            .contains("verdict(s) rest on the hypertableau's Sat"),
        "{}",
        r.stderr
    );
    let html = report(&path);
    assert!(html.contains(BANNER), "{html}");
    assert!(html.contains(FOOT), "{html}");
    assert!(!html.contains("No problems found"), "{html}");
}

/// Disconnected transitive roles no longer hide Q. Trusted Sat warnings remain.
#[test]
fn diagnose_and_report_warn_on_cap_lp3() {
    let path = cli_fixture("tableau_parent_eq/cap_lp3.ofn");
    let r = assert_diagnose_warns(&path);
    assert!(
        r.stdout.contains("# unsatisfiable: 3  (2 root, 1 derived)")
            && r.stdout.contains("DERIVED http://ex/#Q"),
        "{}",
        r.stdout
    );
    assert!(r.stdout.contains("ROOT  http://ex/#P"), "{}", r.stdout);
    assert!(r.stdout.contains("ROOT  http://ex/#X"), "{}", r.stdout);
    let html = report(&path);
    assert!(html.contains(BANNER), "{html}");
    assert!(html.contains(FOOT), "{html}");
}

/// #815: the main tableau now finds the full clash without a surviving block.
/// Removing disjointness leaves a recursive model, so #712 still has to warn.
/// The #429 fixture separately checks the trusted consistency warning.
#[test]
fn the_warning_names_each_known_reason() {
    let path = cli_fixture("tableau_parent_eq/cap_lp3.ofn");
    let fixed = run_env(&["diagnose", &path], &[("RUSTDL_HYPERTABLEAU", "0")]);
    assert_eq!(fixed.code, 0, "{}", fixed.stderr);
    for marker in [
        "# unsatisfiable: 3 ",
        "ROOT  http://ex/#P",
        "DERIVED http://ex/#Q",
        "ROOT  http://ex/#X",
        "unencoded-chain block Sats: 0)",
    ] {
        assert!(fixed.stdout.contains(marker), "{}", fixed.stdout);
    }
    assert!(
        !fixed.stderr.contains("rested on a pair block"),
        "{}",
        fixed.stderr
    );

    let control =
        std::env::temp_dir().join(format!("rustdl-815-control-{}.ofn", std::process::id()));
    let source = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&control, source.replace("DisjointClasses(:Z :D)", "")).unwrap();
    // Force fallback on the reader itself, independently of unused roles.
    let env = [
        ("RUSTDL_HYPERTABLEAU", "0"),
        ("RUSTDL_NONSIMPLE_MAX_STATES", "1"),
    ];
    let r = run_env(&["diagnose", control.to_str().unwrap()], &env);
    let _ = std::fs::remove_file(control);
    assert!(
        r.stdout.contains("# no unsatisfiable class found"),
        "{}",
        r.stdout
    );
    assert_eq!(r.code, 0, "{}", r.stderr);
    assert!(
        r.stdout
            .contains("(trusted-Sat refutations: 0, unencoded-chain block Sats: ")
    );
    assert!(
        r.stderr
            .contains("rested on a pair block where the role-chain encoding fell back"),
        "{}",
        r.stderr
    );
    assert!(!r.stderr.contains("0 verdict(s)"), "{}", r.stderr);

    let trusted =
        std::env::temp_dir().join(format!("rustdl-752-trusted-{}.ofn", std::process::id()));
    std::fs::write(
        &trusted,
        "Prefix(:=<http://ex/#>)\nOntology(<http://ex/trusted752>\n  Declaration(Class(:A)) \
         Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D)) \
         Declaration(ObjectProperty(:r))\n  SubClassOf(:A ObjectUnionOf(:C :D)) \
         SubClassOf(:C :B) SubClassOf(:D :B)\n  ClassAssertion(:A :a) \
         ObjectPropertyAssertion(:r :a :b))\n",
    )
    .unwrap();
    let tp = trusted.to_str().unwrap().to_string();
    let r = run(&["diagnose", &tp]);
    let html = report(&tp);
    let _ = std::fs::remove_file(&trusted);
    let reason = "relies_on_trusted_consistency, #429";
    assert!(r.stderr.contains(reason), "{}", r.stderr);
    assert!(html.contains(reason), "{html}");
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
