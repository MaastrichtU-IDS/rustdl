//! #775: when the worker pool does not fit the address space, its last fallback rungs are
//! one worker with a stack halved down to 2 MiB. This guards that the deepest search the
//! reasoner runs on a worker still fits in 2 MiB: the main tableau's decision depth is
//! capped at `MAX_SEARCH_DEPTH` (256), and `X ⊑ (A₀ ⊔ B₀) ⊓ … ⊓ (Aₙ₋₁ ⊔ Bₙ₋₁)` drives
//! `X`'s unsat probe (run on a pool worker) to `n` decision levels: past the cap at
//! `n = 276`, just under it at `n = 255`. A stack overflow would abort the process
//! (exit 134) instead of answering.
//!
//! A guard, not a discriminating test: it passes on the pre-#775 binary too, and a debug
//! build also completes `n = 276` on 1 MiB worker stacks (the smallest
//! `RUSTDL_RAYON_STACK_MB` allows), so no stack size reachable here makes it fail.
//! Linux only, like the other #775 tests.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::process::Output;

fn unions(n: usize) -> String {
    let mut src =
        String::from("Prefix(:=<http://example.org/d#>)\nOntology(<http://example.org/d>\n");
    src.push_str("SubClassOf(:X ObjectIntersectionOf(");
    for k in 0..n {
        write!(src, " ObjectUnionOf(:A{k} :B{k})").unwrap();
    }
    src.push_str("))\n)\n");
    src
}

fn classify_on_2_mib_workers(n: usize) -> (Output, serde_json::Value) {
    let file =
        std::env::temp_dir().join(format!("rustdl-775-stack-{}-{n}.ofn", std::process::id()));
    std::fs::write(&file, unions(n)).unwrap();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    // On by default since the version after 0.9.0; they answer before the engine under test.
    cmd.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    let o = cmd
        .env("RUSTDL_RAYON_STACK_MB", "2")
        .env("RAYON_NUM_THREADS", "2")
        .args(["classify", "--json", "--pair-timeout-ms", "60000"])
        .arg(&file)
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&file);
    assert!(
        o.status.success(),
        "n = {n}: exit {:?}\n{}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
    let json = serde_json::from_slice(&o.stdout).unwrap();
    (o, json)
}

#[test]
fn a_probe_cut_at_the_depth_limit_fits_a_2_mib_worker_stack() {
    let (_, json) = classify_on_2_mib_workers(276);
    assert!(
        json["depth_capped_pairs"].as_u64().unwrap() >= 1,
        "the fixture must reach the depth limit: {json}"
    );
}

#[test]
fn a_probe_decided_just_under_the_depth_limit_fits_a_2_mib_worker_stack() {
    let (_, json) = classify_on_2_mib_workers(255);
    // No `incomplete` check: on a slow runner a deadline could cut a pair, which says
    // nothing about the stack. Exit 0 (no overflow) and no depth cut are the point.
    assert_eq!(json["depth_capped_pairs"], 0, "{json}");
}
