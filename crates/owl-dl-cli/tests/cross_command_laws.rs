//! #363 package 2: rustdl's own commands must agree on equivalent questions.
//!
//! The default tests use only committed fixtures. The larger local gate runs
//! the quick mode of `scripts/cross-command-laws.py` against this crate's `rustdl` binary. The
//! script first runs its `--self-test` (each law fires on fabricated operands,
//! and an unknown operand never counts as a violation), then the quick corpus
//! (pizza, ro, sulo, bibtex and the small fixtures in `tests/fixtures/laws/`),
//! and fails on a hard-law violation or a ratchet count above
//! `tests/fixtures/laws/baseline.json`. The gate does not pass `--hermit`; with
//! it, the script also fails on a false positive that the oracle confirms.
//!
//! Coverage, stated: the self-test checks the harness logic, not the engine.
//! Engine-level evidence: the env sabotages (`--sabotage`: R1 #76, R2, R3) and
//! the source mutants in `scripts/mutants/`, whose table (in
//! `docs/assurance/query-surface-ledger.md`) lists what each law catches and the
//! two shared-path faults no law can see.
//!
//! Run: `cargo test --release -p owl-dl-cli --test cross_command_laws -- --ignored`.
//! Needs `python3` and the gitignored fixtures (`scripts/fetch-real-ontologies.sh`);
//! about 5 minutes on 3 cores. `RUSTDL_LAWS_CORES=92,93,94` pins the workers.

use std::path::PathBuf;
use std::process::Command;

fn script() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts/cross-command-laws.py")
}

#[test]
#[ignore = "local gate: ~5 min on 3 cores, needs python3 and the gitignored fixtures"]
fn cross_command_laws_quick() {
    let st = Command::new("python3")
        .arg(script())
        .arg("--self-test")
        .status()
        .expect("python3");
    assert!(st.success(), "harness self-test failed");

    let out = std::env::temp_dir().join(format!("rustdl-laws-{}", std::process::id()));
    let baseline =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/laws/baseline.json");
    let mut cmd = Command::new("python3");
    cmd.arg(script())
        .args(["--bin", env!("CARGO_BIN_EXE_rustdl"), "--quick", "--out"])
        .arg(&out)
        .arg("--baseline")
        .arg(&baseline);
    if let Ok(cores) = std::env::var("RUSTDL_LAWS_CORES") {
        cmd.args(["--cores", &cores]);
    }
    let st = cmd.status().expect("python3");
    assert!(
        st.success(),
        "cross-command law violation or ratchet regression; see {}",
        out.join("report.json").display()
    );
}

// Exercise the shipped CLI. Pin the small models too, so two routes agreeing
// on a wrong answer (or both giving up) cannot silently pass.
fn answer(file: &str, command: &str, args: &[&str]) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/laws")
        .join(file);
    let output = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(command)
        .arg(path)
        .args(args)
        .env("RAYON_NUM_THREADS", "1")
        .output()
        .expect("run rustdl");
    assert!(
        output.status.success(),
        "{command} {file} {args:?}: {output:?}"
    );
    String::from_utf8(output.stdout)
        .expect("CLI UTF-8")
        .trim()
        .to_owned()
}

fn classifications(file: &str, expected: bool) -> serde_json::Value {
    let read = |command, args: &[&str]| -> serde_json::Value {
        serde_json::from_str(&answer(file, command, args)).expect("CLI JSON")
    };
    let class = read("classify", &["--json", "--pair-timeout-ms", "0"]);
    let kb = read("consistent", &["--json"]);
    assert_eq!(kb["incomplete"], false, "{file}: {kb}");
    assert_eq!(class["incomplete"], false, "{file}: {class}");
    assert_eq!(class["consistency_undetermined"], false, "{file}: {class}");
    assert_eq!(class["consistent"], kb["consistent"], "{file}");
    assert_eq!(kb["consistent"], expected, "{file}");
    class
}

#[test]
fn empty_classes_are_not_an_inconsistent_ontology() {
    let file = "all_unsat.ofn";
    let class = classifications(file, true);
    assert_eq!(class["completeness_guaranteed"], true);
    let names = ["http://ex.org/au#A", "http://ex.org/au#B"];
    assert_eq!(class["unsatisfiable"], serde_json::json!(names));
    for name in names {
        assert_eq!(answer(file, "sat", &[name]), "unsat", "{name}");
    }
    classifications("inconsistent_small.ofn", false);
}

#[test]
fn guaranteed_hierarchy_agrees_with_individual_queries() {
    let file = "ci_hierarchy.ofn";
    let class = classifications(file, true);
    assert_eq!(class["completeness_guaranteed"], true);
    let [a, b, c, d, other, empty] = [
        "urn:law:A",
        "urn:law:B",
        "urn:law:C",
        "urn:law:D",
        "urn:law:E",
        "urn:law:X",
    ];
    assert_eq!(class["unsatisfiable"], serde_json::json!([empty]));
    assert_eq!(class["equivalent_groups"], serde_json::json!([[a, b]]));
    assert_eq!(
        class["direct_subsumptions"],
        serde_json::json!([[a, c], [b, c], [c, d]])
    );
    for name in [a, b, c, d, other, empty] {
        let expected = if name == empty { "unsat" } else { "sat" };
        assert_eq!(answer(file, "sat", &[name]), expected, "{name}");
    }
    // Both equivalence directions, direct and transitive edges, and
    // negative controls (reverse hierarchy and disjoint classes).
    for (sub, sup, expected) in [
        (a, b, "yes"),
        (b, a, "yes"),
        (a, c, "yes"),
        (b, c, "yes"),
        (c, d, "yes"),
        (a, d, "yes"),
        (b, d, "yes"),
        (d, a, "no"),
        (a, other, "no"),
    ] {
        assert_eq!(
            answer(file, "subclass", &[sub, sup]),
            expected,
            "{sub} <= {sup}"
        );
    }
}
