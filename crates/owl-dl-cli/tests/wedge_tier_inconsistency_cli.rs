//! #97 (21d815da): classify's inconsistency pre-check consults the wedge consistency
//! route, which finds clashes the saturator and `abox_saturation` do not reach. On the
//! family ddmin core (`docs/family-mech4-ddmin-core.ofn`, inconsistent for Konclude and
//! `HermiT`) that route alone decides it: with `RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY=0`
//! classify reports `consistent: true`, the residual the reasoner-side test
//! (`ddmin_core_wedge_tier_inconsistency_found_by_classify`) documented while it was
//! `#[ignore]`d. The variable is set on the child process only, never in a test binary.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

/// `classify --json` on the ddmin core with no inherited `RUSTDL_*` setting, plus `env`.
/// Unbounded pair, global and inconsistency pre-check budgets
/// (`RUSTDL_CLASSIFY_INCONSISTENCY_MS=0` is unbounded for that budget), so a slow debug
/// build cannot cut a probe.
fn classify_core(env: &[(&str, &str)]) -> serde_json::Value {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "docs",
        "family-mech4-ddmin-core.ofn",
    ]
    .iter()
    .collect();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .env("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "0")
        .envs(env.iter().copied())
        .args([
            "classify",
            "--json",
            "--pair-timeout-ms",
            "0",
            "--global-timeout-ms",
            "0",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn the_wedge_route_finds_the_ddmin_core_clash() {
    let v = classify_core(&[]);
    assert_eq!(
        v["consistent"], false,
        "default: the wedge consistency route decides it (#97)"
    );
    assert_eq!(v["consistency_undetermined"], false);
}

#[test]
fn without_the_wedge_route_classify_misses_it() {
    let v = classify_core(&[("RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY", "0")]);
    assert_eq!(
        v["consistent"], true,
        "with the route off, no other pre-check reaches this clash: the pre-#97 residual"
    );
}
