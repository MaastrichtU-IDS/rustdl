//! #664: pair-blocking requires equal parent labels (`RUSTDL_TABLEAU_PARENT_EQ_BLOCK`,
//! default on), through the shipped binary (the flags are read from the environment).
//! `par1`: `Q` is unsat (`HermiT`, Konclude); subset pair-blocking read it satisfiable on
//! `sat`, wedge on or off. `inv1` (inverse `∀` back-propagation, no number restriction;
//! `HermiT`: `Q` unsat) pins the ancestor-only branch, where `par1`'s blocker (not an
//! ancestor) never blocks.

#![allow(clippy::unwrap_used)]

use std::process::Command;

fn sat_q(fixture: &str, env: &[(&str, &str)]) -> String {
    let path = format!(
        "{}/tests/fixtures/tableau_parent_eq/{fixture}.ofn",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .envs(env.iter().copied())
        .args(["sat", &path, "http://ex/#Q"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Deadline-free queries such as `sat` run the anywhere branch by default.
#[test]
fn equal_parents_refute_q_with_the_wedge_on_and_off() {
    assert_eq!(sat_q("par1", &[]), "unsat");
    assert_eq!(sat_q("par1", &[("RUSTDL_HYPERTABLEAU", "0")]), "unsat");
}

/// The ancestor-only branch (`RUSTDL_ANYWHERE_BLOCKING=0`, which classify's
/// deadline-bound pair probes use) takes the same parent condition.
#[test]
fn equal_parents_hold_under_ancestor_blocking() {
    for env in [
        &[("RUSTDL_ANYWHERE_BLOCKING", "0")][..],
        &[
            ("RUSTDL_ANYWHERE_BLOCKING", "0"),
            ("RUSTDL_HYPERTABLEAU", "0"),
        ][..],
    ] {
        assert_eq!(sat_q("inv1", env), "unsat", "{env:?}");
    }
}

/// The kill switch reverts to subset pair-blocking: `Q` reads satisfiable again (a miss,
/// not an FP). Pinned on purpose as the switch's only observable.
#[test]
fn the_kill_switch_reverts() {
    assert_eq!(
        sat_q("par1", &[("RUSTDL_TABLEAU_PARENT_EQ_BLOCK", "0")]),
        "sat"
    );
}

/// Termination: equal parents with indirect blocking still stop an infinite `∃` chain.
/// `nocap`: `⊤ ⊑ ∃r.C`, `C ⊑ D ⊔ E` (no inverse role). `ladder1` / `ladder2`: the
/// child's disjunct pushes a different label up its inverse edge (`∀r⁻.G` or `∀r⁻.H`;
/// `∃r⁻.G` or `∃r⁻.H` under `InverseFunctional(r)`), so the newest node never equals
/// its blocker. Without indirect blocking each ran into the node cap (hours in a debug
/// build). Bounded here at 60 s so a regression fails instead of spinning.
#[test]
fn infinite_chains_still_terminate() {
    for fixture in ["nocap", "ladder1", "ladder2"] {
        let path = format!(
            "{}/tests/fixtures/tableau_parent_eq/{fixture}.ofn",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
        for (k, _) in std::env::vars() {
            if k.starts_with("RUSTDL_") {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd
            .args(["consistent", &path])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let start = std::time::Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if start.elapsed() > std::time::Duration::from_secs(60) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{fixture}: `consistent` did not finish in 60 s");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        let mut out = String::new();
        std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut out).unwrap();
        assert!(status.success(), "{fixture}: {status}");
        assert_eq!(out.trim(), "consistent", "{fixture}");
    }
}

/// Cost: indirect blocking must not walk every ancestor on a chain where nothing is
/// blocked. `A0 ⊑ ∃r.A1 … ⊑ ∃r.A1000`, `A1000 ⊑ E`, `E ⊑ ∀r⁻.E`: one label climbs the
/// whole chain and no node is ever blocked. An unconditional walk made a 2,000-deep
/// chain take 43.6 s against main's 0.31 s (release). Wedge off, so the tableau does the
/// work; bounded at 60 s.
#[test]
fn a_deep_unblocked_chain_stays_cheap() {
    use std::fmt::Write as _;
    let depth = 1000;
    let mut body = String::from("Prefix(:=<http://ex/#>)\nOntology(<http://ex/deep>\n");
    let _ = writeln!(
        body,
        "Declaration(ObjectProperty(:r)) Declaration(Class(:E))"
    );
    for i in 0..=depth {
        let _ = writeln!(body, "Declaration(Class(:A{i}))");
    }
    for i in 0..depth {
        let _ = writeln!(
            body,
            "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :A{}))",
            i + 1
        );
    }
    let _ = writeln!(
        body,
        "SubClassOf(:A{depth} :E) SubClassOf(:E ObjectAllValuesFrom(ObjectInverseOf(:r) :E))\n)"
    );
    let path = std::env::temp_dir().join(format!("rustdl-664-deep-{}.ofn", std::process::id()));
    std::fs::write(&path, body).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd
        .env("RUSTDL_HYPERTABLEAU", "0")
        .args(["sat", path.to_str().unwrap(), "http://ex/#A0"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > std::time::Duration::from_secs(60) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&path);
            panic!("a 1,000-deep unblocked chain did not finish in 60 s");
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let _ = std::fs::remove_file(&path);
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take().unwrap(), &mut out).unwrap();
    assert!(status.success(), "{status}");
    assert_eq!(out.trim(), "sat");
}
