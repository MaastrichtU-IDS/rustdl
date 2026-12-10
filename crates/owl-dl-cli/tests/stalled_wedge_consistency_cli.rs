//! #571: when classify's consistency wedge returns `Stalled`, the pre-check runs the
//! main tableau in what is left of the wedge's deadline. A model decides the KB
//! consistent (`consistency_undetermined: false`); a give-up of the main tableau
//! keeps `consistency_undetermined: true`.
//!
//! The fixture is the #564 r-cycle with `A(d)`: the merge-churn guard stops the
//! consistency wedge, and `HermiT` says the KB is consistent (with `Q ≡ ⊥`). Since
//! #570 that churn happens only on the old generation order, so every run here sets
//! `RUSTDL_WEDGE_NOMINAL_GEN_FIRST=0`.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

const R_CYCLE_A: &str = r"Prefix(:=<http://x.org/f#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://x.org/f>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:Q))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:d))
SubClassOf(:Q ObjectMinCardinality(2 :r :A))
SubClassOf(:A ObjectSomeValuesFrom(:t :B))
SubClassOf(:B ObjectSomeValuesFrom(ObjectInverseOf(:s) ObjectOneOf(:a)))
SubClassOf(:B ObjectSomeValuesFrom(:r :A))
FunctionalObjectProperty(:s)
InverseFunctionalObjectProperty(:t)
ClassAssertion(:A :d)
)
";

/// Writes the fixture to a per-test file (tests run in parallel).
struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-stalled-wedge-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(&path, R_CYCLE_A).unwrap();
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

/// `classify --json` with no inherited `RUSTDL_*` settings, plus `env`.
fn classify_json(path: &str, env: &[(&str, &str)]) -> serde_json::Value {
    classify_run(path, env).0
}

/// [`classify_json`]'s JSON and stderr.
fn classify_run(path: &str, env: &[(&str, &str)]) -> (serde_json::Value, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    // #570 removes the fixture's churn: pin the old generation order so the wedge
    // stalls, which is what these tests exercise. A test may override it.
    cmd.env("RUSTDL_WEDGE_NOMINAL_GEN_FIRST", "0");
    // #675's merge rule also ends the churn, so it is off to keep the stall.
    cmd.env("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "0");
    let out = cmd
        .args(["classify", "--json", path])
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let v = serde_json::from_str(&stdout)
        .unwrap_or_else(|e| panic!("{env:?}: {e}: {stdout} / {stderr}"));
    (v, stderr)
}

/// [`classify_json`]'s `(consistent, consistency_undetermined)`.
fn classify(path: &str, env: &[(&str, &str)]) -> (bool, bool) {
    let v = classify_json(path, env);
    (
        v["consistent"].as_bool().unwrap(),
        v["consistency_undetermined"].as_bool().unwrap(),
    )
}

/// The diagnostics that count fallback firings: the wedge stalled on the
/// merge-churn guard, and the fallback's verdict, `null` when it did not run.
#[test]
fn the_json_reports_the_stall_and_the_fallback_verdict() {
    let f = Fixture::new("json");
    let fields = |env: &[(&str, &str)]| {
        let v = classify_json(f.path(), env);
        (
            v["consistency_wedge_stalled"].as_bool().unwrap(),
            v["consistency_wedge_merge_churn_stops"].as_u64().unwrap() > 0,
            v["stalled_wedge_fallback"].clone(),
        )
    };
    assert_eq!(
        fields(&[]),
        (true, true, serde_json::json!("consistent")),
        "default"
    );
    assert_eq!(
        fields(&[
            ("RUSTDL_MAX_NODES", "1"),
            ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0")
        ]),
        (true, true, serde_json::json!("gave_up")),
        "node cap"
    );
    assert_eq!(
        fields(&[("RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK", "0")]),
        (true, true, serde_json::Value::Null),
        "fallback off"
    );
}

/// #675: with its merge rule on (the default) the wedge no longer stalls on the
/// r-cycle, even on the old generation order: it decides the KB consistent itself
/// (`HermiT` agrees), so no fallback runs.
#[test]
fn the_675_merge_rule_ends_the_stall() {
    let f = Fixture::new("675");
    let v = classify_json(f.path(), &[("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "1")]);
    assert!(!v["consistency_wedge_stalled"].as_bool().unwrap(), "{v}");
    assert!(v["consistent"].as_bool().unwrap(), "{v}");
    assert!(!v["consistency_undetermined"].as_bool().unwrap(), "{v}");
}

#[test]
fn a_stalled_wedge_is_decided_by_the_main_tableau() {
    let f = Fixture::new("decided");
    assert_eq!(classify(f.path(), &[]), (true, false), "default: decided");
    assert_eq!(
        classify(f.path(), &[("RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK", "0")]),
        (true, true),
        "fallback off: undetermined"
    );
}

/// The give-up arm, made deterministic with a node cap rather than a tiny deadline
/// (which would race the wedge's own entry check): the main tableau stops at one
/// node and answers no verdict, so the pre-check stays undetermined, never a
/// guessed `consistent` or `inconsistent`. Classify's later consistency probe
/// (#446) is switched off: under the same cap it gives up too and would set
/// `consistency_undetermined` on its own, hiding a fallback that read its give-up
/// as a model.
#[test]
fn a_main_tableau_give_up_keeps_the_kb_undetermined() {
    let f = Fixture::new("give-up");
    assert_eq!(
        classify(
            f.path(),
            &[
                ("RUSTDL_MAX_NODES", "1"),
                ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0"),
            ]
        ),
        (true, true),
        "node cap: undetermined"
    );
}

/// The no-deadline cap. With `RUSTDL_CLASSIFY_INCONSISTENCY_MS=0` the pre-check
/// routes have no budget of their own (and the CLI sets no global deadline), so the
/// fallback is capped at `RUSTDL_CONSISTENCY_FALLBACK_MS` instead of running
/// unbounded. A zero cap leaves it no time, so the KB stays undetermined; a fallback
/// that ran with no deadline would decide it. The #446 probe is off as above.
#[test]
fn with_no_route_budget_the_fallback_is_capped() {
    let f = Fixture::new("cap");
    let no_budget = ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "0");
    let no_probe = ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0");
    assert_eq!(
        classify(f.path(), &[no_budget, no_probe]),
        (true, false),
        "no route budget, default cap: decided"
    );
    assert_eq!(
        classify(
            f.path(),
            &[no_budget, no_probe, ("RUSTDL_CONSISTENCY_FALLBACK_MS", "0")]
        ),
        (true, true),
        "no route budget, zero cap: undetermined"
    );
}

/// The trace line of a skipped probe search (#674).
const SKIPPED: &str = "classify consistency probe: layer 3 skipped";
/// The trace line of a probe search that ran and gave up.
const SEARCHED_GAVE_UP: &str = "classify consistency probe: gave up (layer 3";

/// What a caller reads about consistency and the closure: every answer field and every
/// consistency signal, without timings.
fn signals(v: &serde_json::Value) -> serde_json::Value {
    serde_json::json!([
        v["consistent"],
        v["consistency_undetermined"],
        v["incomplete"],
        v["completeness_guaranteed"],
        v["stalled_wedge_fallback"],
        v["unsatisfiable"],
        v["equivalent_groups"],
        v["direct_subsumptions"],
    ])
}

/// #674: the node cap cuts the fallback's main-tableau search, so it gives up. The
/// consistency probe (on, as by default) is admitted and would run the same search again;
/// it skips it and records the same give-up. Every answer and signal reads as it does with
/// the skip off (`RUSTDL_CLASSIFY_PROBE_SKIP_AFTER_FALLBACK=0`), where the trace shows the
/// probe's own search giving up.
#[test]
fn after_a_fallback_give_up_the_probe_skips_its_search_and_no_signal_changes() {
    let f = Fixture::new("skip");
    let cut = ("RUSTDL_MAX_NODES", "1");
    let trace = ("RUSTDL_TRACE", "1");
    let (on, on_err) = classify_run(f.path(), &[cut, trace]);
    let (off, off_err) = classify_run(
        f.path(),
        &[
            cut,
            trace,
            ("RUSTDL_CLASSIFY_PROBE_SKIP_AFTER_FALLBACK", "0"),
        ],
    );
    assert_eq!(on["stalled_wedge_fallback"], "gave_up", "{on}");
    assert!(on_err.contains(SKIPPED), "{on_err}");
    assert!(!off_err.contains(SKIPPED), "{off_err}");
    assert!(off_err.contains(SEARCHED_GAVE_UP), "{off_err}");
    assert_eq!(
        signals(&on),
        signals(&off),
        "the skip changes nothing a caller reads"
    );
    assert_eq!(on["consistency_undetermined"], true, "{on}");
}

/// #674: a fallback given less than the probe's budget does not count. With no route
/// budget (`RUSTDL_CLASSIFY_INCONSISTENCY_MS=0`) the fallback is capped at
/// `RUSTDL_CONSISTENCY_FALLBACK_MS`, here 0, so it gives up without searching; the probe,
/// with its own 200 ms, then runs its search as before.
#[test]
fn a_fallback_given_less_than_the_probes_budget_does_not_skip_the_probe() {
    let f = Fixture::new("noskip");
    let (v, err) = classify_run(
        f.path(),
        &[
            ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "0"),
            ("RUSTDL_CONSISTENCY_FALLBACK_MS", "0"),
            ("RUSTDL_TRACE", "1"),
        ],
    );
    assert_eq!(v["stalled_wedge_fallback"], "gave_up", "{v}");
    assert!(!err.contains(SKIPPED), "the probe searched: {err}");
}
