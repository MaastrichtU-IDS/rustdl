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
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    cmd.args(args).output().unwrap()
}

fn json(args: &[&str]) -> serde_json::Value {
    let out = rustdl(args);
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

/// `pair2_abox` is inconsistent on every surface, and the graph that used to be trusted is
/// counted as re-verified.
#[test]
fn a_wedge_graph_with_a_subset_block_is_not_trusted_for_consistency() {
    let path = fixture("pair2_abox");
    let v = json(&["consistent", "--json", &path]);
    assert_eq!(v["consistent"], false, "consistent: {v}");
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
