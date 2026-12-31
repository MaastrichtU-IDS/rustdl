//! #661, the consistency half: the consistency wedge's `Sat` is not trusted when its graph
//! holds a non-equality block (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`, default on).
//!
//! The wedge's pair-blocking is a subset condition. In `pair2_abox` the graph blocks
//! `{A}` (the `R`-child of the `S`-child) with `{A, B}`. Unravelled, the copy carries `B`,
//! so `∃R.B ⊑ X` needs `X` at the `S`-child and `∃S.X ⊑ ⊥` makes `Q` unsatisfiable. The
//! graph is not a model, and `consistent` used to trust it. Verdicts are `HermiT`'s
//! (2026-12-11):
//! - `pair2_abox` (`pair2` plus `Q(a)`): inconsistent;
//! - `pair2_abox_ctl` (the same without `∃S.X ⊑ ⊥`): consistent. Its graph has the same
//!   non-equality block, so the main tableau decides it and must still say consistent;
//! - `d28` (from #686's recheck): inconsistent. The main tableau does not decide it within
//!   the check's budget (`RUSTDL_WEDGE_BLOCK_VERIFY_MS`, nor in 10 s), so the wedge's
//!   `consistent` is kept, flagged `relies_on_trusted_consistency`. What is pinned is that
//!   it never answers an unflagged `consistent`.
//!
//! Every surface that reads consistency is checked: `consistent`, classify's `consistent`,
//! realize, and the single queries' check (`sat owl:Thing`, `subclass owl:Thing
//! owl:Nothing`). Python's `is_consistent` takes `consistent`'s route
//! (`is_consistent_with_stats`). The helper removes every inherited `RUSTDL_*`, so these run
//! at the defaults.
#![allow(clippy::unwrap_used)]

use std::fmt::Write as _;
use std::process::{Command, Output};

const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/wedge_consistency_blocks/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// One `rustdl` call at the defaults (every inherited `RUSTDL_*` removed). The exit status
/// is not checked: a give-up exits 3 and realize refuses an inconsistent ontology.
fn rustdl(args: &[&str]) -> Output {
    rustdl_env(args, &[])
}

/// [`rustdl`], with `env` set on top of the defaults.
fn rustdl_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    cmd.args(args).envs(env.iter().copied()).output().unwrap()
}

fn json(args: &[&str]) -> serde_json::Value {
    json_env(args, &[])
}

fn json_env(args: &[&str], env: &[(&str, &str)]) -> serde_json::Value {
    let out = rustdl_env(args, env);
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stderr)))
}

fn first_line(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

/// `pair2_abox` is inconsistent on every surface. With the parent-label guard off (#754) the
/// wedge still builds the graph that used to be trusted, and it is counted as re-verified (also
/// without the check of the models, #896, whose second search finds the clash first);
/// with the guard on, the default, the wedge finds the clash itself.
#[test]
fn a_wedge_graph_with_a_subset_block_is_not_trusted_for_consistency() {
    let path = fixture("pair2_abox");
    let v = json(&["consistent", "--json", &path]);
    assert_eq!(v["consistent"], false, "consistent: {v}");
    let v = json_env(
        &["consistent", "--json", &path],
        &[
            ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0"),
            ("RUSTDL_WEDGE_DISTRUST_INVALID", "0"),
        ],
    );
    assert_eq!(v["consistent"], false, "consistent, guard off: {v}");
    assert!(
        v["consistency_wedge_blocks_reverified"].as_u64().unwrap() >= 1,
        "consistent: {v}"
    );
    let v = json(&["classify", "--json", &path]);
    assert_eq!(v["consistent"], false, "classify: {v}");
    let out = rustdl(&["realize", "--json", &path]);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("ontology is inconsistent"),
        "realize: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(first_line(&rustdl(&["sat", &path, THING])), "unsat");
    assert_eq!(
        first_line(&rustdl(&["subclass", &path, THING, NOTHING])),
        "yes"
    );
}

/// The control: the same non-equality block, but consistent. The main tableau decides it,
/// so the answer is `consistent` and no longer rests on the wedge's trusted `Sat`.
#[test]
fn a_consistent_kb_with_a_subset_block_stays_consistent() {
    let path = fixture("pair2_abox_ctl");
    let v = json(&["consistent", "--json", &path]);
    assert_eq!(v["consistent"], true, "consistent: {v}");
    assert_eq!(v["incomplete"], false, "consistent: {v}");
    assert_eq!(v["relies_on_trusted_consistency"], false, "consistent: {v}");
    assert!(
        v["consistency_wedge_blocks_reverified"].as_u64().unwrap() >= 1,
        "the detector must fire on the control too: {v}"
    );
    let v = json(&["classify", "--json", &path]);
    assert_eq!(v["consistent"], true, "classify: {v}");
    assert_eq!(v["consistency_undetermined"], false, "classify: {v}");
    let v = json(&["realize", "--json", &path]);
    assert_eq!(v["incomplete"], false, "realize: {v}");
    assert_eq!(first_line(&rustdl(&["sat", &path, THING])), "sat");
    assert_eq!(
        first_line(&rustdl(&["subclass", &path, THING, NOTHING])),
        "no"
    );
}

/// `d28` is inconsistent (`HermiT`, #661). The main tableau gives up within the check's
/// budget, and a give-up keeps the wedge's answer (rustdl-manager's decision, 2026-12-11:
/// a give-up must lose no answer). So no surface may answer an unflagged `consistent`: it
/// is either `false` or flagged `relies_on_trusted_consistency`.
#[test]
fn d28_never_reads_an_unflagged_consistent() {
    let path = fixture("d28");
    let v = json(&["consistent", "--json", &path]);
    assert!(
        v["consistent"] == false || v["relies_on_trusted_consistency"] == true,
        "consistent: {v}"
    );
    assert!(
        v["consistency_wedge_blocks_reverified"].as_u64().unwrap() >= 1,
        "consistent: {v}"
    );
    let v = json(&["classify", "--json", &path]);
    assert!(
        v["consistent"] == false || v["relies_on_trusted_consistency"] == true,
        "classify: {v}"
    );
}

/// Fable's #708 review, F1: realize keeps the wedge graph as its pseudo-model witness, as
/// before the check (without it realize did not finish on `ore_ont_16750`), and reports
/// that the witness has a non-equality block, so it may be a wrong model.
#[test]
fn realize_keeps_the_witness_and_reports_its_block() {
    let v = json(&["realize", "--json", &fixture("pair2_abox_ctl")]);
    assert_eq!(v["witness_prune_active"], true, "realize: {v}");
    assert_eq!(v["witness_prune_may_drop"], true, "realize: {v}");
    let reasons: Vec<&str> = v["witness_prune_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    assert!(
        reasons.contains(&"wedge_model_non_equality_block"),
        "realize: {v}"
    );
}

/// The s708 sweep: the scan for a non-equality block is bounded by
/// `RUSTDL_WEDGE_BLOCK_VERIFY_MS`, and a scan that runs out counts as finding one.
/// `equality_blocks_only` holds only equality blocks, so the check does not fire at the
/// default; with a zero budget the scan stops at once and the `Sat` goes to the check (the
/// conservative route), which at that budget keeps the flagged answer.
#[test]
fn a_scan_out_of_budget_counts_as_a_block() {
    let path = fixture("equality_blocks_only");
    let v = json(&["consistent", "--json", &path]);
    assert_eq!(v["consistent"], true, "default: {v}");
    assert_eq!(v["consistency_wedge_blocks_reverified"], 0, "default: {v}");
    let v = json_env(
        &["consistent", "--json", &path],
        &[("RUSTDL_WEDGE_BLOCK_VERIFY_MS", "0")],
    );
    assert_eq!(v["consistent"], true, "budget 0: {v}");
    assert_eq!(v["relies_on_trusted_consistency"], true, "budget 0: {v}");
    assert_eq!(
        v["consistency_wedge_blocks_reverified"], 1,
        "budget 0: the scan ran out, so the Sat must be routed to the check: {v}"
    );
}

/// `inv1t` (`nonsimple_tableau`) plus `Q(abx)`, inconsistent per `HermiT`, with `extra`
/// axioms added; written to a temporary file.
fn inv1t_abx(tag: &str, extra: &str) -> String {
    let src = std::fs::read_to_string(format!(
        "{}/tests/fixtures/nonsimple_tableau/inv1t.ofn",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let end = src.trim_end().rfind(')').unwrap();
    let path =
        std::env::temp_dir().join(format!("rustdl-661-inv1t-{tag}-{}.ofn", std::process::id()));
    std::fs::write(
        &path,
        format!(
            "{}{extra}\nDeclaration(NamedIndividual(:abx)) ClassAssertion(:Q :abx)\n)\n",
            &src[..end]
        ),
    )
    .unwrap();
    path.to_str().unwrap().to_string()
}

/// Fable's #708 review, F2: outside the #664 blocking regime the main tableau's `Sat` is
/// not a model either, so it verifies nothing and the answer stays flagged. `cap_inv1t`
/// (Fable's canary) is `inv1t` plus `Q(abx)` plus 2,100 unused transitive properties,
/// which trip the #671 encoding's state cap: no encoding, chains, inverse reading, so no
/// regime. The same with the regime's gate lift off and with the encoding off.
/// `HermiT`: inconsistent in every case. Before the review fix the main tableau's `Sat`
/// cleared `relies_on_trusted_consistency`, an unflagged wrong `consistent`.
#[test]
fn a_main_tableau_sat_outside_the_regime_verifies_nothing() {
    let mut unused = String::new();
    for i in 0..2100 {
        writeln!(
            unused,
            "Declaration(ObjectProperty(:t{i})) TransitiveObjectProperty(:t{i})"
        )
        .unwrap();
    }
    let cap = inv1t_abx("cap", &unused);
    let plain = inv1t_abx("plain", "");
    for (path, env) in [
        (&cap, &[][..]),
        (&plain, &[("RUSTDL_NONSIMPLE_REGIME", "0")][..]),
        (&plain, &[("RUSTDL_NONSIMPLE_ENCODE", "0")][..]),
    ] {
        for cmd in ["consistent", "classify"] {
            let v = json_env(&[cmd, "--json", path], env);
            assert!(
                v["consistent"] == false || v["relies_on_trusted_consistency"] == true,
                "{cmd} {path} {env:?}: an unflagged consistent: {v}"
            );
        }
    }
}

/// #794: both r-children are C, but only one parent carries A.
/// The scoped rule refuses the block. The ordinary subset candidate
/// must still trigger the independent check, even with caches disabled.
#[test]
fn scoped_generation_keeps_the_consistency_recheck() {
    let path = fixture("scoped_parents");
    for refire in ["0", "1"] {
        for cache in ["0", "1"] {
            let flags = [
                ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                ("RUSTDL_WEDGE_REFIRE_ALL", refire),
                ("RUSTDL_WEDGE_BLOCK_WITNESS", cache),
                ("RUSTDL_WEDGE_BLOCK_MEMO", cache),
            ];
            for cmd in ["consistent", "classify"] {
                let v = json_env(&[cmd, "--json", &path], &flags);
                assert_eq!(v["consistent"], true, "{cmd}: {v}");
                assert_eq!(v["relies_on_trusted_consistency"], false, "{cmd}: {v}");
                assert_eq!(v["consistency_wedge_blocks_reverified"], 1, "{cmd}: {v}");
            }
        }
    }
    // A check with no time to decide must retain the trust flag.
    let v = json_env(
        &["consistent", "--json", &path],
        &[
            ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
            ("RUSTDL_WEDGE_BLOCK_VERIFY_MS", "0"),
        ],
    );
    assert_eq!(v["relies_on_trusted_consistency"], true, "{v}");
    let ctl = fixture("equality_blocks_only");
    let v = json_env(
        &["consistent", "--json", &ctl],
        &[("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1")],
    );
    assert_eq!(v["consistency_wedge_blocks_reverified"], 0, "{v}");
}

/// A T-successor can lack its sibling's disjunct until later in the
/// decision. At SAT both branches have caught up, and the final scan
/// alone cannot see the earlier obligation.
#[test]
fn scoped_pair2_keeps_transient_verification_trigger() {
    let path = fixture("pair2_abox_ctl");
    for refire in ["0", "1"] {
        for cache in ["0", "1"] {
            let flags = [
                ("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"),
                ("RUSTDL_WEDGE_REFIRE_ALL", refire),
                ("RUSTDL_WEDGE_BLOCK_WITNESS", cache),
                ("RUSTDL_WEDGE_BLOCK_MEMO", cache),
            ];
            for cmd in ["consistent", "classify", "realize"] {
                let mut args = vec![cmd, "--json", &path];
                if cmd == "classify" {
                    // A pair cut by the clock on a busy machine changes the count.
                    args.extend(["--pair-timeout-ms", "0"]);
                }
                let v = json_env(&args, &flags);
                if cmd != "realize" {
                    assert_eq!(v["consistent"], true, "{cmd}: {v}");
                }
                assert_eq!(v["relies_on_trusted_consistency"], false, "{cmd}: {v}");
                assert_eq!(v["consistency_wedge_blocks_reverified"], 1, "{cmd}: {v}");
            }
        }
    }
    for option in [
        "RUSTDL_WEDGE_BLOCK_VERIFY_MS",
        "RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS",
    ] {
        let v = json_env(
            &["consistent", "--json", &path],
            &[("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "1"), (option, "0")],
        );
        assert_eq!(v["relies_on_trusted_consistency"], true, "{option}: {v}");
    }
}
