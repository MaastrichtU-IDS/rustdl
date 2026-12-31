//! `HermiT` answers for `n7_qualmax` and `conj_ret` from fixtures/codex-754, recheck-754-765/hermit.tsv.
use serde_json::{Value, json};
use std::process::Command;

fn classify(name: &str, recheck: bool, cap: bool) -> Value {
    run_classify(name, recheck, cap, &[])
}

// Preserve the flagged graph for the hierarchy and budget tests.
fn flagged_conj_ret(recheck: bool, cap: bool) -> Value {
    run_classify(
        "conj_ret",
        recheck,
        cap,
        &[("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0")],
    )
}

fn run_classify(name: &str, recheck: bool, cap: bool, env: &[(&str, &str)]) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars().filter(|(k, _)| k.starts_with("RUSTDL_")) {
        cmd.env_remove(key);
    }
    // The recheck by itself: by default an invalid graph is not used at all (#896).
    cmd.env("RUSTDL_WEDGE_DISTRUST_INVALID", "0");
    // On by default since the version after 0.9.0; they answer before the engine under test.
    cmd.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    cmd.envs(env.iter().copied());
    if recheck {
        // A debug worker can spend more than 50 ms on a single retry.
        // Test the answers independently of load and force cuts by node count.
        cmd.env("RUSTDL_WEDGE_RECHECK_FLAGGED", "1")
            .env("RAYON_NUM_THREADS", "2")
            .env("RUSTDL_WEDGE_RECHECK_MS", "1000");
        if name == "n7_qualmax" {
            cmd.env("RUSTDL_UNSAT_PROBE_MS", "1");
        }
    }
    if cap {
        cmd.env("RUSTDL_QUERY_MAX_NODES", "1");
    }
    let file = format!(
        "{}/tests/fixtures/wedge_recheck/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    );
    let out = cmd
        .args(["classify", "--json", "--pair-timeout-ms", "1000", &file])
        .output()
        .expect("run rustdl");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("classify JSON")
}

#[test]
fn stacked_delivery_754_recovers_four_classes() {
    let result = classify("n7_qualmax", true, false);
    assert_eq!(
        result["unsatisfiable"],
        json!([
            "http://ex/#G2",
            "http://ex/#P",
            "http://ex/#PM",
            "http://ex/#Q",
            "http://ex/#X"
        ])
    );
    assert_eq!(result["wedge_block_validation"]["changed"], 4);
}

#[test]
fn qualified_maximum_detects_conj_ret_without_recheck() {
    let result = classify("conj_ret", false, false);
    assert_eq!(result["incomplete"], false);
    assert_eq!(
        result["unsatisfiable"],
        json!(["http://ex.org/A", "http://ex.org/B", "http://ex.org/E"])
    );
    assert_eq!(result["direct_subsumptions"], json!([]));
}

#[test]
fn folded_sibling_765_rebuilds_hierarchy() {
    let result = flagged_conj_ret(true, false);
    assert_eq!(
        result["unsatisfiable"],
        json!(["http://ex.org/A", "http://ex.org/B", "http://ex.org/E"])
    );
    // A's old direct supers G and K no longer belong in the satisfiable DAG.
    assert_eq!(result["direct_subsumptions"], json!([]));
    assert_eq!(result["wedge_block_validation"]["changed"], 3);
}

#[test]
fn flagged_qualified_max_witnesses_can_be_satisfiable() {
    let result = classify("n7_qualmax", true, false);
    let v = &result["wedge_block_validation"];
    assert_eq!(v["rechecked"], 9);
    assert_eq!(v["undecided"], 0);
    for name in ["K0", "K1", "K2", "T2", "T3"] {
        let iri = json!(format!("http://ex/#{name}"));
        assert!(
            v["flagged_sat_classes"]
                .as_array()
                .expect("flagged classes")
                .contains(&iri)
        );
        assert!(
            !result["unsatisfiable"]
                .as_array()
                .expect("unsatisfiable classes")
                .contains(&iri)
        );
    }
}

#[test]
fn capped_recheck_preserves_answers_and_marks_incomplete() {
    let plain = flagged_conj_ret(false, true);
    assert!(plain.get("wedge_block_validation").is_none());
    assert_eq!(plain["incomplete"], false);
    let cut = flagged_conj_ret(true, true);
    assert_eq!(cut["incomplete"], true);
    for key in ["unsatisfiable", "equivalent_groups", "direct_subsumptions"] {
        assert_eq!(cut[key], plain[key]);
    }
    let v = &cut["wedge_block_validation"];
    assert_eq!(v["rechecked"], 3);
    assert_eq!(v["undecided"], 3);
    assert_eq!(v["changed"], 0);
}

// #827 review, issuecomment-8026011350. The regular layered version
// establishes emptiness even for this irregular role hierarchy.
#[test]
fn n5823414_empty_fillers_recover_c3_and_c5() {
    let result = classify("n5823414", true, false);
    assert_eq!(result["wedge_block_validation"]["changed"], 4);
    assert_eq!(
        result["unsatisfiable"],
        json!([
            "http://ex/#C0",
            "http://ex/#C1",
            "http://ex/#C2",
            "http://ex/#C3",
            "http://ex/#C4",
            "http://ex/#C5"
        ])
    );
    let plain = classify("n5823414", false, false);
    assert!(plain.get("wedge_block_validation").is_none());
    assert_eq!(plain["unsatisfiable"], json!([]));
}

/// With the default check: it finds nothing invalid here, since it cannot judge these graphs,
/// and the recheck beside it finds the same as alone.
#[test]
fn n5823414_needs_the_recheck_beside_the_default_check_too() {
    let on = [("RUSTDL_WEDGE_DISTRUST_INVALID", "1")];
    let plain = run_classify("n5823414", false, false, &on);
    assert_eq!(plain["unsatisfiable"], json!([]));
    assert_eq!(plain["wedge_block_validation"]["unvalidatable"], 6);
    let result = run_classify("n5823414", true, false, &on);
    assert_eq!(result["wedge_block_validation"]["changed"], 4);
    assert_eq!(result["unsatisfiable"].as_array().map(Vec::len), Some(6));
}

#[test]
fn n5823414_satisfiable_filler_cycle_stays_open() {
    let result = classify("n5823414_ctl", true, false);
    assert_eq!(result["wedge_block_validation"]["rechecked"], 6);
    assert_eq!(result["wedge_block_validation"]["changed"], 0);
    assert_eq!(result["wedge_block_validation"]["undecided"], 0);
    assert_eq!(result["unsatisfiable"], json!([]));
}

#[test]
fn n5823414_three_existentials_then_subclass_then_positive_minimum() {
    // D0 -> D1 -> D2 -> C3. D3 is below D0 and D4 requires two D3s.
    // Free (minimum zero) and Optional (universal) need no witness.
    let result = classify("n5823414_chain", true, false);
    assert_eq!(result["wedge_block_validation"]["changed"], 4);
    assert_eq!(
        result["unsatisfiable"],
        json!([
            "http://ex/#C0",
            "http://ex/#C1",
            "http://ex/#C2",
            "http://ex/#C3",
            "http://ex/#C4",
            "http://ex/#C5",
            "http://ex/#D0",
            "http://ex/#D1",
            "http://ex/#D2",
            "http://ex/#D3",
            "http://ex/#D4"
        ])
    );
}
