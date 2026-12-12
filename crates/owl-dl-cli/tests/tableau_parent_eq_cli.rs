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
/// chain take 43.6 s against main's 0.31 s (release). In v5 every parent agrees on
/// `Rel(r⁻) = {E, ¬E}`, which defeats the pre-check, and re-walking the chain at every
/// trail generation took 33 s; the verdict memo now survives generations below the
/// touched floor (0.28 s). The `deepside` variant adds `A0 ⊑ ∃s.Z`, `Z ⊑ ∃s.Z`, a side
/// loop that is blocked, so direct blocks are possible. Wedge off, so the tableau does
/// the work; bounded at 60 s.
#[test]
fn a_deep_unblocked_chain_stays_cheap() {
    use std::fmt::Write as _;
    let depth = 1000;
    for side in [false, true] {
        let mut body = String::from("Prefix(:=<http://ex/#>)\nOntology(<http://ex/deep>\n");
        let _ = writeln!(
            body,
            "Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) \
             Declaration(Class(:E)) Declaration(Class(:Z))"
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
        if side {
            let _ = writeln!(
                body,
                "SubClassOf(:A0 ObjectSomeValuesFrom(:s :Z)) SubClassOf(:Z ObjectSomeValuesFrom(:s :Z))"
            );
        }
        let _ = writeln!(
            body,
            "SubClassOf(:A{depth} :E) SubClassOf(:E ObjectAllValuesFrom(ObjectInverseOf(:r) :E))\n)"
        );
        let path =
            std::env::temp_dir().join(format!("rustdl-664-deep-{side}-{}.ofn", std::process::id()));
        std::fs::write(&path, body).unwrap();
        let (code, out, err) = run_bounded(
            &["sat", path.to_str().unwrap(), "http://ex/#A0"],
            &[WEDGE_OFF],
            60,
        );
        let _ = std::fs::remove_file(&path);
        assert_eq!(code, Some(0), "side={side}: {err}");
        assert_eq!(out, "sat", "side={side}");
    }
}

/// One `rustdl` call with every inherited `RUSTDL_*` removed, `env` set, stopped and
/// failed after `secs` of wall time. Output goes to files, so a full pipe cannot stall
/// the child. Returns (exit code, stdout, stderr).
fn run_bounded(args: &[&str], env: &[(&str, &str)], secs: u64) -> (Option<i32>, String, String) {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir();
    let out_path = dir.join(format!("rustdl-664-{}-{k}.out", std::process::id()));
    let err_path = dir.join(format!("rustdl-664-{}-{k}.err", std::process::id()));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars() {
        if key.starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    let mut child = cmd
        .envs(env.iter().copied())
        .args(args)
        .stdout(std::fs::File::create(&out_path).unwrap())
        .stderr(std::fs::File::create(&err_path).unwrap())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        if start.elapsed() > std::time::Duration::from_secs(secs) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&out_path);
            let _ = std::fs::remove_file(&err_path);
            panic!(
                "`rustdl {}` ({env:?}) did not finish in {secs} s",
                args.join(" ")
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let out = std::fs::read_to_string(&out_path).unwrap();
    let err = std::fs::read_to_string(&err_path).unwrap();
    let _ = std::fs::remove_file(&out_path);
    let _ = std::fs::remove_file(&err_path);
    (status.code(), out.trim().to_string(), err)
}

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/tableau_parent_eq/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

const ANCESTOR: (&str, &str) = ("RUSTDL_ANYWHERE_BLOCKING", "0");
const WEDGE_OFF: (&str, &str) = ("RUSTDL_HYPERTABLEAU", "0");

/// #664 v5 (`ml1`, `ml2`, Fable): a merge gives the blocker's parent edge a second role,
/// so the parent edges must carry the same role sets. `ml2t` adds a transitive role,
/// which puts it outside the regime; the edge-set condition holds there too. Every
/// blocking mode, wedge on and off; `HermiT` gives each verdict.
#[test]
fn parent_edges_need_equal_role_sets_in_every_mode() {
    for (name, want) in [
        ("ml1", "unsat"),
        ("ml1_ctl", "sat"),
        ("ml2", "unsat"),
        ("ml2_ctl", "sat"),
        ("ml2t", "unsat"),
        ("ml2t_ctl", "sat"),
    ] {
        for env in [
            &[][..],
            &[ANCESTOR][..],
            &[WEDGE_OFF][..],
            &[ANCESTOR, WEDGE_OFF][..],
        ] {
            let (code, out, err) = run_bounded(&["sat", &fixture(name), "http://ex/#Q"], env, 60);
            assert_eq!(code, Some(0), "{name} {env:?}: {err}");
            assert_eq!(out, want, "{name} {env:?}");
        }
    }
}

/// #664 v5: `late1`, `late2` (role chain and its unrolled form) and `g1` (an inverse read
/// only through a role inclusion), every blocking mode, wedge on and off.
#[test]
fn late_requirements_and_indirect_inverses_in_every_mode() {
    for (name, want) in [
        ("late1", "unsat"),
        ("late1_ctl", "sat"),
        ("late2", "unsat"),
        ("late2_ctl", "sat"),
        ("g1", "unsat"),
        ("g1_ctl", "sat"),
    ] {
        for env in [
            &[][..],
            &[ANCESTOR][..],
            &[WEDGE_OFF][..],
            &[ANCESTOR, WEDGE_OFF][..],
        ] {
            let (code, out, err) = run_bounded(&["sat", &fixture(name), "http://ex/#Q"], env, 60);
            assert_eq!(code, Some(0), "{name} {env:?}: {err}");
            assert_eq!(out, want, "{name} {env:?}");
        }
    }
}

/// #664 (Fable's reviews of #672): in the regime a nominal's `∃`/`≥` does not count a
/// blocked neighbour as its witness (the SHOIQ safe-neighbour rule). `ne2`, `ne3`: a
/// suspended node was the only witness of the nominal's `∃s⁻.F` and never expanded `F`
/// (step A: `sat`; main and `HermiT`: unsat). `nc1`, `nc2`: the same through a directly
/// blocked node (`sat` on main too). `nkm3`, `nkm4`: a suspended node between the
/// blocked node and the witness (step A and the nominal-edge guard: `sat`). `na2`,
/// `na3`, `nmm3`, `nmy3`: the blocked node is the witness's parent (`sat` on main too).
/// `ne2m1`, `nc1m1`, `na2m1`: the same through the nominal's `≥ 1`, a `Min`.
/// With the wedge off, `subclass` and `classify` went through the same blocking;
/// `nc1_w` adds `W ⊑ ∃t.Q ⊔ M`, so `W ⊑ M` (`HermiT`) needs `Q` refuted.
/// `classify` gets a 10 s pair budget: in debug the default cut `ne2`'s pair
/// (`incomplete: true`, `Q` unlisted).
#[test]
fn a_nominal_never_counts_a_blocked_witness_in_every_mode() {
    for (name, want) in [
        ("ne2", "unsat"),
        ("ne2_ctl", "sat"),
        ("ne3", "unsat"),
        ("ne3_ctl", "sat"),
        ("nc1", "unsat"),
        ("nc1_ctl", "sat"),
        ("nc2", "unsat"),
        ("nc2_ctl", "sat"),
        ("nkm3", "unsat"),
        ("nkm3_ctl", "sat"),
        ("nkm4", "unsat"),
        ("nkm4_ctl", "sat"),
        ("na2", "unsat"),
        ("na2_ctl", "sat"),
        ("na3", "unsat"),
        ("na3_ctl", "sat"),
        ("nmm3", "unsat"),
        ("nmm3_ctl", "sat"),
        ("nmy3", "unsat"),
        ("nmy3_ctl", "sat"),
        ("ne2m1", "unsat"),
        ("ne2m1_ctl", "sat"),
        ("nc1m1", "unsat"),
        ("nc1m1_ctl", "sat"),
        ("na2m1", "unsat"),
        ("na2m1_ctl", "sat"),
    ] {
        for env in [
            &[][..],
            &[ANCESTOR][..],
            &[WEDGE_OFF][..],
            &[ANCESTOR, WEDGE_OFF][..],
        ] {
            let (code, out, err) = run_bounded(&["sat", &fixture(name), "http://ex/#Q"], env, 60);
            assert_eq!(code, Some(0), "{name} {env:?}: {err}");
            assert_eq!(out, want, "{name} {env:?}");
        }
        let unsat = want == "unsat";
        let (code, out, err) = run_bounded(
            &["subclass", &fixture(name), "http://ex/#Q", "http://ex/#E"],
            &[WEDGE_OFF],
            60,
        );
        assert_eq!(code, Some(0), "{name} subclass: {err}");
        assert_eq!(
            out == "yes",
            unsat,
            "{name}: subclass Q E, wedge off: {out}"
        );
        let (code, out, err) = run_bounded(
            &[
                "classify",
                "--json",
                "--pair-timeout-ms",
                "10000",
                &fixture(name),
            ],
            &[WEDGE_OFF],
            120,
        );
        assert_eq!(code, Some(0), "{name} classify: {err}");
        let v: serde_json::Value = serde_json::from_str(&out).expect("classify --json");
        let q_unsat = v["unsatisfiable"]
            .as_array()
            .expect("unsatisfiable")
            .iter()
            .any(|c| c == "http://ex/#Q");
        assert_eq!(q_unsat, unsat, "{name}: classify, wedge off: {out}");
    }
    let (code, out, err) = run_bounded(
        &[
            "classify",
            "--json",
            "--pair-timeout-ms",
            "10000",
            &fixture("nc1_w"),
        ],
        &[WEDGE_OFF],
        120,
    );
    assert_eq!(code, Some(0), "nc1_w classify: {err}");
    let v: serde_json::Value = serde_json::from_str(&out).expect("classify --json");
    let w_m = v["direct_subsumptions"]
        .as_array()
        .expect("direct_subsumptions")
        .iter()
        .any(|r| r[0] == "http://ex/#W" && r[1] == "http://ex/#M");
    assert!(w_m, "nc1_w: W ⊑ M with the wedge off: {out}");
}

/// #664 (Fable's re-review of #672): every node of a cycle holds an edge to a nominal
/// and can only be blocked once a later label has reached its parent. The nominal-edge
/// guard of the previous round never blocked such a node (`NoVerdict` where main
/// answers in 0.03 s, and wedge-off `classify` lost its rows); the safe-neighbour rule
/// blocks it and lets the nominal build its own witness. `HermiT`: `C` satisfiable in
/// both, `C ⊑ P2` in both.
#[test]
fn a_nominal_edge_on_every_cycle_node_still_terminates() {
    for name in ["term1", "term2"] {
        for env in [
            &[][..],
            &[ANCESTOR][..],
            &[WEDGE_OFF][..],
            &[ANCESTOR, WEDGE_OFF][..],
        ] {
            let (code, out, err) = run_bounded(&["sat", &fixture(name), "http://ex/#C"], env, 60);
            assert_eq!(code, Some(0), "{name} {env:?}: {err}");
            assert_eq!(out, "sat", "{name} {env:?}");
        }
        let (code, out, err) = run_bounded(
            &[
                "classify",
                "--json",
                "--pair-timeout-ms",
                "10000",
                &fixture(name),
            ],
            &[WEDGE_OFF],
            120,
        );
        assert_eq!(code, Some(0), "{name} classify: {err}");
        let v: serde_json::Value = serde_json::from_str(&out).expect("classify --json");
        assert_eq!(v["incomplete"], false, "{name}: classify, wedge off: {out}");
        let c_p2 = v["direct_subsumptions"]
            .as_array()
            .expect("direct_subsumptions")
            .iter()
            .any(|r| r[0] == "http://ex/#C" && r[1] == "http://ex/#P2");
        assert!(c_p2, "{name}: C ⊑ P2 with the wedge off: {out}");
    }
}

/// #664 v5: the regime gate, through its report-only line. In: some inverse reading and
/// no role chain (`par1`, `ml1`, `late2`, and `g1`, whose inverse is read only through a
/// role inclusion). Out, unless the #671 lift applies: a role chain (`late1`) or a transitive role (`ml2t`, lowered to
/// a chain), and no inverse reading at all (`nocap`). The line is printed once the
/// ontology is prepared, whatever the query.
///
/// #671 PR 5: the encoding is on by default. With it off the line ends at `regime=…`. With
/// it on, a chain fixture's encoding applies and the line adds `encoded=… lift=…`. Since #674
/// `RUSTDL_NONSIMPLE_REGIME` is on by default too, so the gate is lifted and a chain fixture is
/// in the regime (`regime=true encoded=true lift=true`; with `RUSTDL_NONSIMPLE_REGIME=0` it reads
/// `encoded=true lift=false`, as before #674); the others have no non-simple role and read as
/// before.
#[test]
fn the_regime_gate_reads_inverses_semantically_and_admits_chains_only_under_the_lift() {
    for (name, regime, encoded) in [
        ("par1", true, false),
        ("ml1", true, false),
        ("late2", true, false),
        ("g1", true, false),
        ("late1", false, true),
        ("ml2t", false, true),
        ("nocap", false, false),
    ] {
        let off = format!("regime={regime}");
        let (unlifted, on) = if encoded {
            (
                format!("regime={regime} encoded=true lift=false"),
                "regime=true encoded=true lift=true".to_string(),
            )
        } else {
            (off.clone(), off.clone())
        };
        for (env, want) in [
            (
                &[
                    ("RUSTDL_BLOCKING_REGIME_REPORT", "1"),
                    ("RUSTDL_NONSIMPLE_ENCODE", "0"),
                ][..],
                &off,
            ),
            (
                &[
                    ("RUSTDL_BLOCKING_REGIME_REPORT", "1"),
                    ("RUSTDL_NONSIMPLE_REGIME", "0"),
                ][..],
                &unlifted,
            ),
            (&[("RUSTDL_BLOCKING_REGIME_REPORT", "1")][..], &on),
        ] {
            let (_, _, err) = run_bounded(&["consistent", &fixture(name)], env, 60);
            let line = err
                .lines()
                .find(|l| l.starts_with("blocking-regime:"))
                .unwrap_or_else(|| panic!("{name} {env:?}: no blocking-regime line in {err}"));
            assert!(line.ends_with(want.as_str()), "{name} {env:?}: {line}");
        }
    }
}

/// #664 v5, cost (Fable's fuzz inputs): small inverse-heavy `TBox`es where any
/// equality-type parent condition grows the completion. `to_inf_63`: main 0.1 s, v4 no
/// answer after 409 CPU-s; `Rel(E)` parents alone 23 s; with generate-last 3.1 s
/// (release). `to_shiq_115`: main 0.05 s, v4 13.5 s. Debug build: `to_inf_63` takes
/// 46 s with generate-last and over 300 s without it, so 180 s separates them.
#[test]
fn small_inverse_tboxes_stay_cheap() {
    for (name, class) in [("to_inf_63", "C0"), ("to_shiq_115", "C0")] {
        let (code, out, err) = run_bounded(
            &["sat", &fixture(name), &format!("http://ex/#{class}")],
            &[],
            180,
        );
        assert_eq!(code, Some(0), "{name}: {err}");
        assert_eq!(out, "sat", "{name}");
    }
}

/// #664 v5: an inconsistent ontology keeps its definite answer on `sat`. Under v4 the
/// bounded consistency pre-check (ancestor blocking) exploded on these and `sat` fell
/// back to `unsat` with "consistency could not be determined"; in the regime every
/// query now blocks anywhere (`RUSTDL_REGIME_ANYWHERE_BLOCKING`).
#[test]
fn inconsistent_ontologies_stay_definite_on_sat() {
    for name in ["inf12", "to_inf_18"] {
        let (code, _, err) = run_bounded(&["sat", &fixture(name), "http://ex/#C0"], &[], 60);
        assert_eq!(code, Some(1), "{name}: {err}");
        assert!(err.contains("ontology is inconsistent"), "{name}: {err}");
    }
}

/// `sat-expr --json` on `fixture`'s `class`, bounded by `secs`; the parsed JSON and stderr.
fn sat_expr_json(
    fixture_name: &str,
    class: &str,
    env: &[(&str, &str)],
    secs: u64,
) -> (serde_json::Value, String) {
    let path = fixture(fixture_name);
    let iri = format!("<{class}>");
    let (code, out, err) = run_bounded(&["sat-expr", "--json", &path, &iri], env, secs);
    assert_eq!(code, Some(0), "{fixture_name} {env:?}: {err}");
    (serde_json::from_str(&out).unwrap(), err)
}

/// #712: with role chains and no #671 encoding (`ro`'s state-cap fallback, here
/// `RUSTDL_NONSIMPLE_ENCODE=0`) the chain rule puts the chains' `sup` roles on expanded
/// nodes' parent edges, so equal parent-edge role sets never blocked a fresh node and
/// `uc1` ran to its deadline (main: `ro`'s `sat-expr` timed out). The comparison is now
/// one-sided on those roles there: the blocker's edge may carry more. The `Sat` rests on
/// such a block, so it is counted and noted. At the defaults the encoding applies and
/// nothing is counted.
#[test]
fn an_unencoded_chain_context_blocks_and_is_flagged() {
    let off = [("RUSTDL_NONSIMPLE_ENCODE", "0")];
    let (v, err) = sat_expr_json("uc1", "http://t/A", &off, 60);
    assert_eq!(v["satisfiable"], true, "{v}");
    assert!(
        v["unencoded_chain_block_sats"].as_u64().unwrap() >= 1,
        "{v}"
    );
    assert!(
        err.contains("role-chain roles the blocked node's edge lacks"),
        "{err}"
    );
    let (v, err) = sat_expr_json("uc1", "http://t/A", &[], 60);
    assert_eq!(v["satisfiable"], true, "{v}");
    assert_eq!(v["unencoded_chain_block_sats"], 0, "{v}");
    assert!(
        !err.contains("role-chain roles the blocked node's edge lacks"),
        "{err}"
    );
}

/// #712: `consistent` on `uc1` plus `A(a)`, decided by the main tableau (the consistency
/// wedge off): the model rests on a block that holds only through the one-sided chain-`sup`
/// comparison, so `consistent: true` comes flagged `relies_on_trusted_consistency`.
#[test]
fn a_consistent_resting_on_an_unencoded_chain_block_is_flagged() {
    let path = fixture("uc1a");
    let env = [
        ("RUSTDL_NONSIMPLE_ENCODE", "0"),
        ("RUSTDL_WEDGE_CONSISTENCY", "0"),
    ];
    let (code, out, err) = run_bounded(&["consistent", "--json", &path], &env, 60);
    assert_eq!(code, Some(0), "{err}");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["consistent"], true, "{v}");
    assert!(
        v["unencoded_chain_block_sats"].as_u64().unwrap() >= 1,
        "{v}"
    );
    assert_eq!(v["relies_on_trusted_consistency"], true, "{v}");
}

/// #712: the one-sided chain-`sup` comparison keeps the simple roles equal. `ml2t`'s
/// merge gives the blocker's edge a second, simple role, so with the encoding off
/// (`ml2t` is then outside the regime) `Q` stays unsat (`HermiT`), as at the defaults.
/// Dropping `edge_eq` wherever chains are unencoded read it `sat`.
#[test]
fn ml2t_stays_unsat_with_the_encoding_off() {
    let off = [("RUSTDL_NONSIMPLE_ENCODE", "0")];
    for (name, sat) in [("ml2t", false), ("ml2t_ctl", true)] {
        let (v, _) = sat_expr_json(name, "http://ex/#Q", &off, 60);
        assert_eq!(v["satisfiable"], sat, "{name}: {v}");
        assert_eq!(v["unencoded_chain_block_sats"], 0, "{name}: {v}");
    }
}

/// #712: a merge that gives the blocker's edge a chain-`sup` role. Under OWL 2 DL no merge
/// can: it comes from `≤`, `Functional` or `InverseFunctional` on a simple role, whose
/// sub-roles are simple. `ml2t_sup` breaks that restriction (`S` transitive under
/// `≤1 S2`; `HermiT` refuses it, #692 reports 2 axioms), so the filter is off on such input
/// and `Q` reads unsat as on main, which `ml2t ⊆ ml2t_sup` makes right. With a (symmetric)
/// filter on there it read sat, flagged.
#[test]
fn out_of_profile_input_keeps_the_full_edge_comparison() {
    for (name, unsat) in [("ml2t_sup", true), ("ml2t_sup_ctl", false)] {
        for env in [&[][..], &[("RUSTDL_NONSIMPLE_ENCODE", "0")][..]] {
            let (v, _) = sat_expr_json(name, "http://ex/#Q", env, 60);
            assert_eq!(v["satisfiable"], !unsat, "{name} {env:?}: {v}");
            assert_eq!(v["unencoded_chain_block_sats"], 0, "{name} {env:?}: {v}");
        }
    }
    let (code, out, err) = run_bounded(&["classify", "--json", &fixture("ml2t_sup")], &[], 60);
    assert_eq!(code, Some(0), "{err}");
    let c: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(c["nonsimple_out_of_profile"], 2, "{c}");
}

/// A CLI command's JSON, bounded; exit 0 required.
fn cli_json(args: &[&str], env: &[(&str, &str)], secs: u64) -> serde_json::Value {
    let (code, out, err) = run_bounded(args, env, secs);
    assert_eq!(code, Some(0), "{args:?} {env:?}: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?} {env:?}: {e}: {out}"))
}

/// #712 (Fable's review of #714, `lp1`): a chain can put a `sup` role on the blocked node's
/// parent edge from the parent's side. `a⁻∘a ⊑ q` gives the `P` node a `q`-loop, `q∘r ⊑ s`
/// then puts `s` on the edge `(P, X)` beside `r`, and `s∘r ⊑ t` with `P ⊑ ∀t.C` needs `C` on
/// the `Z` below `X`, disjoint from it. `HermiT`: `Q`, `P` and `X` unsat, and with `Q(i)` the
/// KB is inconsistent. A symmetric filter compared the blocker's `{r}` with the blocked
/// node's `{r, s}` as equal and read `Q` sat (flagged): an in-profile miss. The one-sided
/// comparison refuses that block. `cap_lp1*` add 2,100 unused transitive roles, which push
/// the #671 encoding over its state cap, so they are unencoded at the defaults (as `ro`).
/// Pre-existing and not #712: `classify` at the defaults reports only `X` on `cap_lp1` (it
/// trusts the wedge's `Sat`, #661) with `completeness_guaranteed: false`; under
/// `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` it gives `HermiT`'s set.
#[test]
fn a_chain_role_on_the_blocked_edge_must_be_on_the_blockers_edge() {
    let off: &[(&str, &str)] = &[("RUSTDL_NONSIMPLE_ENCODE", "0")];
    let q = "<http://ex/#Q>";
    for (name, env, classes) in [
        ("lp1", off, &["Q", "P", "X"][..]),
        ("lp1", &[][..], &["Q", "P", "X"][..]),
        ("cap_lp1", &[][..], &["Q", "P", "X"][..]),
    ] {
        for c in classes {
            let (v, _) = sat_expr_json(name, &format!("http://ex/#{c}"), env, 60);
            assert_eq!(v["satisfiable"], false, "{name} {c} {env:?}: {v}");
            assert_eq!(
                v["unencoded_chain_block_sats"], 0,
                "{name} {c} {env:?}: {v}"
            );
        }
    }
    let path = fixture("cap_lp1");
    let v = cli_json(
        &["subclass-expr", "--json", &path, q, "<http://ex/#Z>"],
        &[],
        60,
    );
    assert_eq!(v["entailed"], true, "{v}");
    assert_eq!(v["unencoded_chain_block_sats"], 0, "{v}");
    let verify = [("RUSTDL_CLASSIFY_VERIFY_REFUTATIONS", "1")];
    // Unbounded per pair: a debug build can run past the default pair budget here.
    let args = ["classify", "--json", "--pair-timeout-ms", "0", &path];
    let v = cli_json(&args, &verify, 120);
    assert_eq!(v["incomplete"], false, "{v}");
    let mut unsat: Vec<_> = v["unsatisfiable"].as_array().unwrap().iter().collect();
    unsat.sort_by_key(|x| x.as_str().unwrap().to_string());
    assert_eq!(
        unsat,
        ["http://ex/#P", "http://ex/#Q", "http://ex/#X"],
        "{v}"
    );
    let v = cli_json(&["classify", "--json", &path], &[], 60);
    assert_eq!(v["unencoded_chain_block_sats"], 0, "{v}");
    assert!(
        v["unsatisfiable"].as_array().unwrap().len() == 3 || v["completeness_guaranteed"] == false,
        "{v}"
    );
    // `HermiT`: inconsistent. The symmetric filter read `true` here (flagged).
    let path = fixture("cap_lp1a");
    for cmd in ["consistent", "classify"] {
        let v = cli_json(&[cmd, "--json", &path], &[], 60);
        assert_eq!(v["consistent"], false, "{cmd}: {v}");
    }
    // Controls: no `a⁻∘a ⊑ q`, so no `s`/`t` edge. `HermiT`: nothing unsat, `X ⊑ M`.
    for (name, env) in [
        ("lp1_ctl", off),
        ("lp1_ctl", &[][..]),
        ("cap_lp1_ctl", &[][..]),
    ] {
        let (v, _) = sat_expr_json(name, "http://ex/#Q", env, 60);
        assert_eq!(v["satisfiable"], true, "{name} {env:?}: {v}");
        let path = fixture(name);
        let args = [
            "subclass-expr",
            "--json",
            &path,
            "<http://ex/#X>",
            "<http://ex/#M>",
        ];
        let v = cli_json(&args, env, 60);
        assert_eq!(v["entailed"], true, "{name} {env:?}: {v}");
    }
}

/// #712: the count is on every surface that can rest on such a block, not only `sat-expr`
/// and `consistent`. With the encoding off: `uc1`'s `A ⊑ B` is not entailed (`A ⊑ B ⊔ C`),
/// found on the filtered block (main ran to its deadline); `classify` and `realize` on
/// `uc1a` decide the KB's consistency on the main tableau, and keep it flagged.
#[test]
fn every_surface_reports_the_unencoded_chain_block_count() {
    let off = [("RUSTDL_NONSIMPLE_ENCODE", "0")];
    let (uc1, uc1a) = (fixture("uc1"), fixture("uc1a"));
    let v = cli_json(
        &[
            "subclass-expr",
            "--json",
            &uc1,
            "<http://t/A>",
            "<http://t/B>",
        ],
        &off,
        60,
    );
    assert_eq!(v["entailed"], false, "{v}");
    assert!(
        v["unencoded_chain_block_sats"].as_u64().unwrap() >= 1,
        "{v}"
    );
    for cmd in ["classify", "realize"] {
        let v = cli_json(&[cmd, "--json", &uc1a], &off, 60);
        assert!(
            v["unencoded_chain_block_sats"].as_u64().unwrap() >= 1,
            "{cmd}: {v}"
        );
        assert_eq!(v["relies_on_trusted_consistency"], true, "{cmd}: {v}");
    }
}
