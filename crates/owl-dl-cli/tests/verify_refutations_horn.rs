//! #584 item 1: `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` exempted `Horn` from the
//! label-prune verification and never verified the unsat probe's label `Sat`, so on
//! these two `Horn` shapes (an inverse-functional role reached through its inverse,
//! #564) the wedge's trusted `Sat` lost an answer with the flag on. The misses are
//! reproduced with `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0` (#564's fix off), which keeps
//! the wedge blind to the derived functionality.
//!
//! - `UNSAT`: `C ⊑ ∃S.A ⊓ ∃S.B`, `S = G⁻`, `G` inverse functional, `A ⊓ B ⊑ ⊥`: `C` is
//!   unsatisfiable. The unsat probe took the wedge's label `Sat`.
//! - `PRUNE`: the same, with `∃S.(A ⊓ B) ⊑ E` instead of the disjointness: `D ⊑ E`.
//!   `D` and `E` are same-tier, so only the same-tier pass can ask the pair, and it
//!   nominated `D`'s supers from the unverified wedge label, which lacks `E`.
//! - `PRUNE_LATER`: as `PRUNE` with `E ⊑ T`, so `E` is in a later tier than `D` and
//!   the tier walk never meets it either.
//! - `PRUNE_WALK`: as `PRUNE` with `D ⊑ T`, so `E` is in an earlier tier and the tier
//!   walk asks `(D, E)`: a label prune, which `verify_prunes` now verifies on `Horn`.
//!
//! - `NODE_CAP`: Fable's `cap4` (review of this change): `X ⊑ Y` through a deep `∀r` chain
//!   over the `PRUNE` shape. Under `RUSTDL_MAX_NODES=5` the deadline-free tier-walk probe
//!   is cut by the node cap, and the cut must read `incomplete` (it was folded into
//!   "satisfiable" with nothing counted).
//!
//! Each runs with no per-pair budget (`--pair-timeout-ms 0`). The same-tier pass still
//! asks its pairs at its own 200 ms budget; a cut there would read `incomplete` and fail
//! the `classify` helper loudly, never pass silently.
#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use std::path::PathBuf;
use std::process::Command;

const HEAD: &str = "Prefix(:=<http://e#>)\nOntology(<http://e/o>\n\
    Declaration(ObjectProperty(:G)) Declaration(ObjectProperty(:S))\n\
    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
    Declaration(Class(:D)) Declaration(Class(:E))\n\
    InverseFunctionalObjectProperty(:G)\n\
    InverseObjectProperties(:G :S)\n";

const UNSAT: &str = "SubClassOf(:C ObjectIntersectionOf(ObjectSomeValuesFrom(:S :A) \
    ObjectSomeValuesFrom(:S :B)))\nDisjointClasses(:A :B)\n";

const PRUNE: &str = "SubClassOf(:D ObjectIntersectionOf(ObjectSomeValuesFrom(:S :A) \
    ObjectSomeValuesFrom(:S :B)))\n\
    SubClassOf(ObjectSomeValuesFrom(:S ObjectIntersectionOf(:A :B)) :E)\n";

const PRUNE_LATER: &str = "SubClassOf(:D ObjectIntersectionOf(ObjectSomeValuesFrom(:S :A) \
    ObjectSomeValuesFrom(:S :B)))\n\
    SubClassOf(ObjectSomeValuesFrom(:S ObjectIntersectionOf(:A :B)) :E)\n\
    Declaration(Class(:T)) SubClassOf(:E :T)\n";

const PRUNE_WALK: &str = "SubClassOf(:D ObjectIntersectionOf(ObjectSomeValuesFrom(:S :A) \
    ObjectSomeValuesFrom(:S :B)))\n\
    SubClassOf(ObjectSomeValuesFrom(:S ObjectIntersectionOf(:A :B)) :E)\n\
    Declaration(Class(:T)) SubClassOf(:D :T)\n";

const NODE_CAP: &str = "Declaration(ObjectProperty(:r)) Declaration(Class(:T))\n\
    Declaration(Class(:X)) Declaration(Class(:Y))\n\
    DisjointClasses(:A :B)\nSubClassOf(:X :T)\n\
    SubClassOf(ObjectIntersectionOf(:X ObjectAllValuesFrom(:r ObjectAllValuesFrom(:r \
    ObjectAllValuesFrom(:r ObjectAllValuesFrom(:r ObjectAllValuesFrom(:r ObjectAllValuesFrom(:r \
    ObjectUnionOf(ObjectAllValuesFrom(:S ObjectComplementOf(:A)) \
    ObjectAllValuesFrom(:S ObjectComplementOf(:B)))))))))) :Y)\n";

const NO_IF_BOUND: (&str, &str) = ("RUSTDL_CLASSIFY_WEDGE_IF_BOUND", "0");
const VERIFY: (&str, &str) = ("RUSTDL_CLASSIFY_VERIFY_REFUTATIONS", "1");

struct Fixture(PathBuf);

impl Fixture {
    fn new(body: &str, tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-verify-refutations-horn-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(&path, format!("{HEAD}{body})\n")).unwrap();
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    // On by default since the version after 0.9.0; they answer before the engine under test.
    cmd.env("RUSTDL_SHARED_MODEL", "0")
        .env("RUSTDL_SAT_INVERSE", "0");
    cmd.args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output().unwrap()
}

fn classify_any(f: &Fixture, env: &[(&str, &str)]) -> serde_json::Value {
    let out = run(
        &["classify", "--json", "--pair-timeout-ms", "0", f.path()],
        env,
    );
    assert!(out.status.success(), "{env:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn classify(f: &Fixture, env: &[(&str, &str)]) -> serde_json::Value {
    let v = classify_any(f, env);
    assert_eq!(v["incomplete"], false, "{env:?}: {v}");
    v
}

fn unsat(v: &serde_json::Value, class: &str) -> bool {
    v["unsatisfiable"]
        .as_array()
        .unwrap()
        .contains(&serde_json::json!(format!("http://e#{class}")))
}

fn has_row(v: &serde_json::Value, sub: &str, sup: &str) -> bool {
    let want = serde_json::json!([format!("http://e#{sub}"), format!("http://e#{sup}")]);
    v["direct_subsumptions"].as_array().unwrap().contains(&want)
}

/// The shapes are `Horn`, the fragment the flag used to exempt.
fn fragment(f: &Fixture) -> String {
    let out = run(&["classify", "--pair-timeout-ms", "0", f.path()], &[]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    text.lines()
        .find(|l| l.starts_with("# fragment:"))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn the_flag_verifies_the_unsat_probe_on_horn() {
    let f = Fixture::new(UNSAT, "unsat");
    assert!(fragment(&f).contains("Horn"), "{}", fragment(&f));
    assert!(
        unsat(&classify(&f, &[]), "C"),
        "default: #564's fix finds it"
    );
    let v = classify(&f, &[NO_IF_BOUND]);
    assert!(
        !unsat(&v, "C"),
        "precondition: the trusted label Sat misses it: {v}"
    );
    let v = classify(&f, &[NO_IF_BOUND, VERIFY]);
    assert!(unsat(&v, "C"), "the flag verifies the label Sat: {v}");
    assert_eq!(v["trusted_sat_refutations"], 0, "nothing left trusted: {v}");
}

/// A verification the node cap cuts is a cut probe: the run reads `incomplete`,
/// never a silent "satisfiable".
#[test]
fn a_cut_verification_reads_incomplete() {
    let f = Fixture::new(UNSAT, "unsat-cut");
    let v = classify_any(&f, &[NO_IF_BOUND, VERIFY, ("RUSTDL_MAX_NODES", "2")]);
    assert_eq!(v["incomplete"], true, "{v}");
}

/// Prune verification is budgeted (`PruneVerifyGauge`). With no budget the prunes stay
/// trusted, and are counted in `trusted_sat_refutations`, so the claim "flag on and
/// nothing trusted" is not made; the pair is still found by the verified same-tier pass.
#[test]
fn unpaid_prunes_are_counted() {
    let f = Fixture::new(PRUNE_WALK, "prune-unpaid");
    let v = classify(
        &f,
        &[NO_IF_BOUND, VERIFY, ("RUSTDL_PRUNE_VERIFY_BUDGET_MS", "0")],
    );
    assert!(has_row(&v, "D", "E"), "{v}");
    assert!(
        v["trusted_sat_refutations"].as_u64().unwrap() > 0,
        "an unpaid prune is counted: {v}"
    );
}

/// A deadline-free tier-walk probe cut by the node cap reads `incomplete` (Fable's
/// `cap4`; same-tier off, so only the tier walk asks `X ⊑ Y`). Before, the cut was
/// folded into "satisfiable" with nothing counted: `X ⊑ Y` lost, `incomplete: false`,
/// `trusted_sat_refutations: 0`.
#[test]
fn a_node_cap_cut_of_a_deadline_free_probe_reads_incomplete() {
    let f = Fixture::new(NODE_CAP, "node-cap");
    let env = [NO_IF_BOUND, VERIFY, ("RUSTDL_CLASSIFY_SAME_TIER", "0")];
    let v = classify(&f, &env);
    assert!(has_row(&v, "X", "Y"), "uncapped, it is found: {v}");
    let mut capped = env.to_vec();
    capped.push(("RUSTDL_MAX_NODES", "5"));
    let v = classify_any(&f, &capped);
    assert!(!has_row(&v, "X", "Y"), "precondition: the cap cuts it: {v}");
    assert_eq!(v["incomplete"], true, "the cut is recorded: {v}");
}

#[test]
fn the_flag_verifies_label_prunes_on_horn() {
    for (tag, body) in [
        ("prune", PRUNE),
        ("prune-later", PRUNE_LATER),
        ("prune-walk", PRUNE_WALK),
    ] {
        let f = Fixture::new(body, tag);
        same_tier_case(&f);
    }
}

fn same_tier_case(f: &Fixture) {
    assert!(fragment(f).contains("Horn"), "{}", fragment(f));
    assert!(
        has_row(&classify(f, &[]), "D", "E"),
        "default: #564's fix finds it"
    );
    let v = classify(f, &[NO_IF_BOUND]);
    assert!(
        !has_row(&v, "D", "E"),
        "precondition: the wedge label lacks E: {v}"
    );
    let v = classify(f, &[NO_IF_BOUND, VERIFY]);
    assert!(has_row(&v, "D", "E"), "the flag verifies D's model: {v}");
    assert_eq!(v["trusted_sat_refutations"], 0, "nothing left trusted: {v}");
}

/// The node-cap fix is not tied to the flag: the deadline-free tier-walk probe is the
/// same with it off. Here `RUSTDL_HYPERTABLEAU_TRUST_SAT=0` makes the tableau probe run
/// (the wedge's `Sat` is not trusted); main lost `X ⊑ Y` with `incomplete: false` under
/// the cap, with `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` unset.
#[test]
fn the_node_cap_fix_holds_with_the_flag_off() {
    let f = Fixture::new(NODE_CAP, "node-cap-flag-off");
    let env = [
        NO_IF_BOUND,
        ("RUSTDL_HYPERTABLEAU_TRUST_SAT", "0"),
        ("RUSTDL_CLASSIFY_SAME_TIER", "0"),
    ];
    let v = classify(&f, &env);
    assert!(has_row(&v, "X", "Y"), "uncapped, it is found: {v}");
    let mut capped = env.to_vec();
    capped.push(("RUSTDL_MAX_NODES", "5"));
    let v = classify_any(&f, &capped);
    assert!(!has_row(&v, "X", "Y"), "precondition: the cap cuts it: {v}");
    assert_eq!(v["incomplete"], true, "the cut is recorded, flag off: {v}");
}
