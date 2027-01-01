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
    // The fallback runs in what is left of the pre-check's time, and the later checks have
    // limits of their own. Give all plenty, so a busy machine cannot turn "decided" into
    // "undetermined".
    for limit in [
        "CLASSIFY_INCONSISTENCY_MS",
        "CLASSIFY_CONSISTENCY_PROBE_MS",
        "CLASSIFY_DERIVED_SAME_MS",
        "CONSISTENCY_DATA_COUNTING_VERIFY_MS",
        "LABEL_CACHE_TIMEOUT_MS",
        "WEDGE_BLOCK_VERIFY_MS",
        "WEDGE_RECHECK_MS",
    ] {
        cmd.env(format!("RUSTDL_{limit}"), "600000");
    }
    let out = cmd
        .args(["classify", "--json", path])
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    serde_json::from_str(&stdout).unwrap_or_else(|e| {
        panic!(
            "{env:?}: {e}: {stdout} / {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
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

/// Whether `classify` ran the pre-check a second time, by its trace.
fn second_try(path: &str, env: &[(&str, &str)]) -> (serde_json::Value, bool) {
    let (json, tries) = second_tries(path, env);
    assert!(tries <= 1);
    (json, tries == 1)
}

/// How many second tries `classify` ran.
fn second_tries(path: &str, env: &[(&str, &str)]) -> (serde_json::Value, usize) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("RUSTDL_") {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .args(["classify", "--json", path])
        .envs(env.iter().copied())
        .env("RUSTDL_TRACE", "1")
        .output()
        .unwrap();
    let trace = String::from_utf8_lossy(&out.stderr);
    let json = serde_json::from_slice(&out.stdout).unwrap();
    (json, trace.matches("second try of the pre-check").count())
}

/// As much time as the second try can use, on any machine.
const PLENTY: (&str, &str) = ("RUSTDL_CLASSIFY_INCONSISTENCY_RETRY", "1000000000000");

/// More time would not change a give-up that the clock had no part in: here the main tableau
/// stops at its node cap, with the pre-check's budget hardly touched.
#[test]
fn no_second_try_after_a_give_up_that_was_not_the_clocks() {
    let f = Fixture::new("no-second-try");
    let (v, again) = second_try(
        f.path(),
        &[
            ("RUSTDL_WEDGE_NOMINAL_GEN_FIRST", "0"),
            ("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "0"),
            ("RUSTDL_MAX_NODES", "1"),
            ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000"),
            PLENTY,
        ],
    );
    assert_eq!(v["consistency_undetermined"], true);
    assert!(!again);
}

/// A chain of `n` edges of a transitive role.
fn chain(tag: &str, n: usize) -> Fixture {
    chain_and(tag, n, "")
}

/// The same with more axioms.
fn chain_and(tag: &str, n: usize, more: &str) -> Fixture {
    use std::fmt::Write as _;
    let mut text = format!("Ontology(TransitiveObjectProperty(<urn:r>) {more}\n");
    for i in 0..n {
        let next = i + 1;
        let _ = writeln!(
            text,
            "ObjectPropertyAssertion(<urn:r> <urn:i{i}> <urn:i{next}>)"
        );
    }
    text.push(')');
    let f = Fixture::new(tag);
    std::fs::write(f.path(), text).unwrap();
    f
}

const ONE_MS: (&str, &str) = ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "1");

/// A wedge that the pre-check's budget cut runs again after the classification. A budget that
/// is set outright stays as it is, and so does a check that is not cut.
#[test]
fn a_wedge_cut_by_the_clock_runs_again_at_the_end() {
    // The wedge takes some 13 ms in a release build.
    let f = chain("second-try", 5_000);
    let only_wedge = ("RUSTDL_ABOX_SATURATION", "0");

    let (v, again) = second_try(f.path(), &[only_wedge, ONE_MS]);
    assert_eq!(v["consistency_undetermined"], true);
    assert!(!again, "an explicit budget is final");

    let (v, again) = second_try(f.path(), &[only_wedge, ONE_MS, PLENTY]);
    assert_eq!(v["consistent"], true);
    assert_eq!(v["consistency_undetermined"], false);
    assert!(again);

    let ample = ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000");
    let (v, again) = second_try(f.path(), &[only_wedge, ample, PLENTY]);
    assert_eq!(v["consistency_undetermined"], false);
    assert!(!again, "nothing was cut");
}

/// Where the `ABox` saturation was cut too, the check is too far from its end.
#[test]
fn no_second_try_after_a_cut_abox_saturation() {
    // Its closure of 31,375 edges takes more than 1 ms in any build.
    let f = chain("no-second-try-abox", 250);
    let (v, again) = second_try(f.path(), &[ONE_MS, PLENTY]);
    assert_eq!(v["consistency_undetermined"], true);
    assert!(!again);
}

const ONLY_WEDGE: (&str, &str) = ("RUSTDL_ABOX_SATURATION", "0");
const AMPLE: (&str, &str) = ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000");

/// What the process counts is what the result rests on: a second try without an answer adds
/// nothing, one with an answer does not count its saturation again.
#[test]
fn a_second_try_does_not_add_to_the_counts() {
    // `RUSTDL_SAT_INVERSE_MAX=1` stops each saturation of this, and each is counted.
    let inverse = "SubClassOf(<urn:A> ObjectSomeValuesFrom(<urn:s> <urn:T>))
         SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(<urn:s>) <urn:A>) <urn:D>)
         SubClassOf(ObjectIntersectionOf(<urn:T> <urn:D>) <urn:H>)
         SubClassOf(ObjectSomeValuesFrom(<urn:s> <urn:H>) <urn:I>)
         SubClassOf(<urn:E> ObjectUnionOf(<urn:F> <urn:G>))";
    let f = chain_and("second-counts", 5_000, inverse);
    let bound = ("RUSTDL_SAT_INVERSE_MAX", "1");
    let cuts = |v: &serde_json::Value| v["saturation_inverse_cuts"]["bound"].as_u64().unwrap();

    let (v, again) = second_try(f.path(), &[bound, ONLY_WEDGE, ONE_MS]);
    assert!(!again && cuts(&v) > 0, "{v}");
    let once = cuts(&v);

    let (v, again) = second_try(f.path(), &[bound, ONLY_WEDGE, ONE_MS, PLENTY]);
    assert!(again && v["consistency_undetermined"] == false, "{v}");
    assert_eq!(cuts(&v), once);

    // Here the second try ends at the node cap, as in
    // `no_second_try_after_a_give_up_that_was_not_the_clocks`.
    let more = chain_and("second-counts-more", 150, inverse);
    let more = std::fs::read_to_string(more.path()).unwrap();
    let more = more.strip_prefix("Ontology(").unwrap();
    let stalls = Fixture::new("second-counts-stall");
    let text = R_CYCLE_A.trim_end().strip_suffix(')').unwrap();
    std::fs::write(stalls.path(), format!("{text}\n{more}")).unwrap();
    let env = [
        bound,
        ONLY_WEDGE,
        ONE_MS,
        ("RUSTDL_WEDGE_NOMINAL_GEN_FIRST", "0"),
        ("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "0"),
        ("RUSTDL_MAX_NODES", "1"),
    ];
    let (v, again) = second_try(stalls.path(), &env);
    assert!(!again && cuts(&v) > 0, "{v}");
    let once = cuts(&v);
    let (v, again) = second_try(stalls.path(), &[&env[..], &[PLENTY]].concat());
    assert!(again && v["consistency_undetermined"] == true, "{v}");
    assert_eq!(cuts(&v), once);
}

/// Nothing in the report describes the classification that a late inconsistency discards.
#[test]
fn a_late_inconsistency_is_reported_as_an_early_one() {
    let core = include_str!("../../../docs/family-mech4-ddmin-core.ofn");
    let f = chain("late", 5_000);
    let chain = std::fs::read_to_string(f.path()).unwrap();
    let axioms = chain.strip_prefix("Ontology(").unwrap();
    let core = core.trim_end().strip_suffix(')').unwrap();
    std::fs::write(f.path(), format!("{core}\n{axioms}")).unwrap();
    let model = ("RUSTDL_SHARED_MODEL", "1");
    let report = ("RUSTDL_WEDGE_BLOCK_VALIDATE", "1");

    let (v, again) = second_try(f.path(), &[model, report, ONLY_WEDGE, ONE_MS]);
    assert!(!again && v["consistent"] == true, "{v}");
    let early = second_try(f.path(), &[model, report, ONLY_WEDGE, AMPLE]);
    assert!(!early.1 && early.0["consistent"] == false, "{}", early.0);
    let late = second_try(f.path(), &[model, report, ONLY_WEDGE, ONE_MS, PLENTY]);
    assert!(late.1);
    for field in [
        "consistent",
        "unsatisfiable",
        "incomplete",
        "completeness_guaranteed",
        "consistency_undetermined",
        "relies_on_trusted_consistency",
        "shared_model",
        "wedge_block_validation",
        "consistency_wedge_blocks_reverified",
        "saturation_inverse_cuts",
    ] {
        assert!(!early.0[field].is_null(), "{field}");
        assert_eq!(late.0[field], early.0[field], "{field}");
        // They would differ if they were those of the classification.
        if ["shared_model", "wedge_block_validation"].contains(&field) {
            assert_ne!(v[field], early.0[field], "{field}");
        }
    }
}

/// Classified without the axioms that nothing reads and then, as consistency is open, with them:
/// the second try comes after the last run.
#[test]
fn a_reduced_run_has_no_second_try() {
    // Fewer would be too small a part of the ontology.
    let unread = |i| format!("SubClassOf(<urn:A{i}> ObjectSomeValuesFrom(<urn:s> <urn:B>))");
    let unread: Vec<String> = (0..300).map(unread).collect();
    let f = chain_and("second-unread", 5_000, &unread.join("\n"));
    let unread = [
        ("RUSTDL_UNREAD_ROLES", "1"),
        ("RUSTDL_UNREAD_ROLES_MIN", "1"),
    ];
    let (v, tries) = second_tries(
        f.path(),
        &[unread[0], unread[1], ONLY_WEDGE, ONE_MS, PLENTY],
    );
    assert_eq!(v["unread_existentials"]["full_run"], true, "{v}");
    assert_eq!(v["consistency_undetermined"], false, "{v}");
    assert_eq!(tries, 1);
}

/// `report` does not call an ontology consistent when nothing decided it.
#[test]
fn the_report_says_that_consistency_is_undetermined() {
    let f = Fixture::new("report");
    let report = |env: &[(&str, &str)]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RUSTDL_") {
                cmd.env_remove(key);
            }
        }
        let out = cmd
            .args(["report", f.path()])
            .env("RUSTDL_WEDGE_NOMINAL_GEN_FIRST", "0")
            .env("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "0")
            .env("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000")
            .env("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "600000")
            .envs(env.iter().copied())
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let claim = "<span class=\"n ok\">consistent</span>";
    let note = "Consistency undetermined:";
    let html = report(&[]);
    assert!(html.contains(claim) && !html.contains(note), "{html}");
    // The pre-check's wedge stalls, and nothing takes over.
    let html = report(&[
        ("RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK", "0"),
        ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0"),
    ]);
    assert!(!html.contains(claim) && html.contains(note), "{html}");
    assert!(!html.contains("ontology is consistent"), "{html}");
}
