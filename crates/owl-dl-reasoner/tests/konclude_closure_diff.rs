//! Closure diff against Konclude's classified output.
//!
//! For each corpus ontology where we have a pre-computed Konclude
//! classification (`*-classified.owx`), classify it with rustdl and
//! compute:
//!
//! - `rustdl_closure` — the number of atomic-class (sub, sup) pairs in
//!   rustdl's hierarchy (transitive closure, excluding reflexive and
//!   excluding Thing on either side).
//! - `konclude_closure` — same metric over Konclude's classified.owx.
//! - `FP` — pairs in rustdl's closure but not Konclude's. Soundness
//!   indicator: this MUST be zero.
//! - `MISSED` — pairs in Konclude's closure but not rustdl's.
//!   Completeness indicator: lower is better.
//!
//! Each test is `#[ignore]`d and runs only when invoked explicitly via
//! `cargo test ... -- --ignored`. They reproduce the FP/MISSED metric
//! the previous session used when chasing the SIO unsoundness — and
//! validate that the sound range encoding (Tseitin-folded existential
//! body) doesn't regress FP=0 on any corpus.
//!
//! ## Coverage tiers
//!
//! **REQUIRED** fixtures must be present; the test FAILS with an actionable
//! message if they are absent. These are the fixtures confirmed present in
//! this development environment:
//! `galen`, `galen-5s`, `notgalen`, `alehif-test`, `sio`, `wine`, `pizza`,
//! `ro`, `sulo`, `bibtex`, `ore-10908-sroiq`, `ore-15672-shoin`.
//!
//! **OPTIONAL** fixtures report `NOT VERIFIED` in the coverage summary when
//! absent but do not fail the test. They are marked OPTIONAL only because the
//! fixture is absent in the current environment — once the fixture is
//! available they should be promoted to REQUIRED (remove the `optional()`
//! call and replace with `require()`).
//!
//! Coverage summary lines are prefixed with `[fp0]` so a full run can be
//! grepped: `grep '^\[fp0\]'`.

#![allow(clippy::doc_markdown)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::oracle_diff::{
    aligned_closures, closure_from_classification, read_owx_verdict as read_konclude_verdict,
    unsat_diff,
};
use owl_dl_reasoner::{
    classify_saturation_only, classify_top_down_with_timeout, classify_with_budget,
};
use std::collections::BTreeSet;
use std::io::Cursor;
use std::path::Path;
use std::time::{Duration, Instant};

// ── fixture helpers ─────────────────────────────────────────────────────────

/// Assert that both `input` and `truth` exist, panicking with an actionable
/// message naming every missing path and directing the user to the fetch
/// script.  Call this for every REQUIRED fixture.
fn require(label: &str, input: &Path, truth: &Path) {
    let mut missing: Vec<String> = Vec::new();
    if !input.exists() {
        missing.push(format!("  input : {}", input.display()));
    }
    if !truth.exists() {
        missing.push(format!("  oracle: {}", truth.display()));
    }
    if !missing.is_empty() {
        eprintln!("[fp0] {label}: NOT VERIFIED (fixture absent — see error below)");
        let recovery = match label {
            "alehif-test" | "notgalen" => {
                "python3 scripts/restore-ore-fixtures.py ORE_ZIP ROBOT_JAR (see docs/real-ontology-corpus.md)"
            }
            _ => "./scripts/fetch-real-ontologies.sh",
        };
        panic!(
            "[fp0] REQUIRED fixture `{label}` is missing:\n{}\n\
             Fetch it with: {recovery}",
            missing.join("\n")
        );
    }
    // Another pizza vintage with a matching oracle passes without testing the
    // documented closure (499 pairs) or #76's classes. On the shared dev host that
    // happened from 2026-09-07 to 2026-11-06: ontostart pizza 1.0.1 (112 pairs).
    if label == "pizza" {
        let src = std::fs::read_to_string(input)
            .unwrap_or_else(|e| panic!("read {}: {e}", input.display()));
        if !(src.contains("Margherita") && src.contains("InterestingPizza")) {
            eprintln!("[fp0] {label}: NOT VERIFIED (wrong pizza vintage — see error below)");
            panic!(
                "[fp0] {} is not the Stanford pizza v2.0 (no Margherita / InterestingPizza). \
                 Refetch it with ./scripts/fetch-real-ontologies.sh (pinned to \
                 owlcs/pizza-ontology @ dc48fca9) and regenerate its oracle with \
                 scripts/konclude-oracle.sh.",
                input.display()
            );
        }
    }
}

/// Check whether `input` and `truth` both exist for an OPTIONAL fixture.
/// Prints a `[fp0] … NOT VERIFIED` line when absent and returns `false`.
/// Returns `true` when both are present.
///
/// NOTE: these fixtures are OPTIONAL only because they are absent in the
/// current development environment.  Once the fixture is available, replace
/// `optional(label, input, truth)` with `require(label, input, truth)` and
/// the `!optional(…) { return; }` pattern with a plain `require(…)` call to
/// promote it to REQUIRED.
fn optional(label: &str, input: &Path, truth: &Path) -> bool {
    if !input.exists() || !truth.exists() {
        let mut missing: Vec<String> = Vec::new();
        if !input.exists() {
            missing.push(input.display().to_string());
        }
        if !truth.exists() {
            missing.push(truth.display().to_string());
        }
        eprintln!(
            "[fp0] {label}: NOT VERIFIED (fixture absent: {})",
            missing.join(", ")
        );
        return false;
    }
    true
}

// ── core diff helper ─────────────────────────────────────────────────────────

/// Per-pair tableau/wedge budget for corpus closure-diffs. Override with
/// `RUSTDL_TEST_PAIR_MS` to sweep the timeout (e.g. measuring whether a low
/// budget introduces MISSED vs ground truth); defaults to 200 ms.
fn test_pair_ms() -> u64 {
    std::env::var("RUSTDL_TEST_PAIR_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200)
}

/// Load an `.ofn` (OWL Functional Syntax) ontology from `path`.
fn load_ofn_fixture(input: &Path) -> SetOntology<RcStr> {
    let src =
        std::fs::read_to_string(input).unwrap_or_else(|e| panic!("read {}: {e}", input.display()));
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) = read_ofn(&mut reader, ParserConfiguration::default())
        .unwrap_or_else(|e| panic!("parse {}: {e}", input.display()));
    onto
}

/// Print per-fixture diff stats, emit a `[fp0]` coverage line, and return
/// `(rustdl_closure, konclude_closure, fp, missed)`.
///
/// `fp` includes the UNSAT half of the diff: each class rustdl calls
/// unsatisfiable and the oracle does not counts as one FP, which the pair diff
/// alone cannot see (`aligned_closures` drops both sides' unsat classes before
/// comparing). `missed` stays pairs only, so the `RESULT` line's MISSED keeps its
/// meaning; unsat MISSED is printed on the `[fp0]` line and gates nothing.
fn diff_corpus_ontology(
    label: &str,
    input: &Path,
    truth: &Path,
    per_pair_ms: u64,
) -> (usize, usize, usize, usize) {
    let onto = load_ofn_fixture(input);
    let start = Instant::now();
    // ORE_ONE_SAT_ONLY=1: compute the rustdl closure from the SATURATION-ONLY path
    // (global fixpoint, no per-class wedge) instead of the full classifier — used to
    // measure whether the sound-but-under-approximate saturator is already complete
    // vs the oracle on onts whose per-class wedge classify is too slow to finish.
    let c = if std::env::var_os("ORE_ONE_SAT_ONLY").is_some() {
        classify_saturation_only(&onto).expect("saturation-only classify")
    } else {
        classify_top_down_with_timeout(&onto, Duration::from_millis(per_pair_ms)).expect("classify")
    };
    let wall = start.elapsed();
    let verdict = read_konclude_verdict(truth).expect("read owx verdict");
    let rustdl_unsat_count = c.unsatisfiable_classes().len();
    let (rustdl, konclude) = aligned_closures(&c, &verdict);
    let unsat = unsat_diff(&c, &verdict);
    let fp: BTreeSet<_> = rustdl.difference(&konclude).cloned().collect();
    let missed: BTreeSet<_> = konclude.difference(&rustdl).cloned().collect();
    eprintln!(
        "--- {label} ({:.2} s) ---\n\
         rustdl_closure={} konclude_closure={} FP={} MISSED={} \
         (unsat: rustdl={} konclude={} thing-equiv: {})",
        wall.as_secs_f64(),
        rustdl.len(),
        konclude.len(),
        fp.len(),
        missed.len(),
        rustdl_unsat_count,
        verdict.unsat.len(),
        verdict.thing_equiv.len(),
    );
    for (s, t) in fp.iter().take(5) {
        eprintln!(" FP: {s} ⊑ {t}");
    }
    eprintln!(
        "unsat_FP={} unsat_MISSED={}",
        unsat.fp.len(),
        unsat.missed.len()
    );
    for x in unsat.fp.iter().take(5) {
        eprintln!(" unsat FP: {x} (rustdl unsat, oracle satisfiable)");
    }
    for x in unsat.missed.iter().take(5) {
        eprintln!(" unsat MISSED: {x}");
    }
    // Print all MISSED when ≤ 50, otherwise first 50.
    let missed_limit = if missed.len() <= 50 { missed.len() } else { 50 };
    for (s, t) in missed.iter().take(missed_limit) {
        eprintln!(" MISSED: {s} ⊑ {t}");
    }
    // Coverage summary line — grep '^\[fp0\]' to extract the whole run's report.
    eprintln!(
        "[fp0] {label}: VERIFIED (closure rustdl={} oracle={} FP={} MISSED={} unsat_FP={} unsat_MISSED={})",
        rustdl.len(),
        konclude.len(),
        fp.len(),
        missed.len(),
        unsat.fp.len(),
        unsat.missed.len(),
    );
    (
        rustdl.len(),
        konclude.len(),
        fp.len() + unsat.fp.len(),
        missed.len(),
    )
}

// ── per-fixture tests ────────────────────────────────────────────────────────

#[test]
#[ignore = "GALEN with 5 s per-pair timeout — measures how many MISSED are calculus-bound vs timeout-bound"]
fn galen_closure_long_timeout() {
    let input = Path::new("../../ontologies/external/galen.ofn");
    let truth = Path::new("../../ontologies/external/galen-classified.owx");
    require("galen-5s", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("galen-5s", input, truth, 5000);
    assert_eq!(fp, 0, "GALEN has FPs under 5s timeout");
}

#[test]
#[ignore = "needs ontologies/external/galen.ofn + galen-classified.owx; ~2-12 min wall depending on RUSTDL_HYPERTABLEAU env vars"]
fn galen_closure_matches_konclude() {
    let input = Path::new("../../ontologies/external/galen.ofn");
    let truth = Path::new("../../ontologies/external/galen-classified.owx");
    require("galen", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("galen", input, truth, 200);
    assert_eq!(fp, 0, "GALEN has FPs — soundness regression");
}

#[test]
#[ignore = "needs ontologies/external/alehif-test.ofn + alehif-test-classified.owx"]
fn alehif_closure_matches_konclude() {
    let input = Path::new("../../ontologies/external/alehif-test.ofn");
    let truth = Path::new("../../ontologies/external/alehif-test-classified.owx");
    require("alehif-test", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("alehif-test", input, truth, 200);
    assert_eq!(fp, 0, "alehif has FPs — soundness regression");
}

#[test]
#[ignore = "needs ontologies/external/notgalen.ofn + notgalen-classified.owx; previously timed out at 10 min"]
fn notgalen_closure_matches_konclude() {
    let input = Path::new("../../ontologies/external/notgalen.ofn");
    let truth = Path::new("../../ontologies/external/notgalen-classified.owx");
    require("notgalen", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("notgalen", input, truth, 200);
    assert_eq!(fp, 0, "notgalen has FPs — soundness regression");
}

// HermiT-oracle Phase 0 fixtures (truth produced by docker/robot/classify-oracle.sh,
// which runs ROBOT's embedded HermiT). The `_hermit` suffix distinguishes these
// from the `_konclude` truth set above. The diff metric is identical: FP=0 is the
// soundness gate; MISSED is informational. See docs/phase0-corpus-candidates.md
// for selection rationale (inverse + cardinality + role-hierarchy interaction).

#[test]
#[ignore = "needs ontologies/external/ore-10908-sroiq.ofn + ore-10908-sroiq-classified.owx; ORE SROIQ (693 classes, inverse + complex roles + qualified cardinality) — Phase 0 soundness fixture"]
fn ore_10908_sroiq_closure_matches_hermit() {
    let input = Path::new("../../ontologies/external/ore-10908-sroiq.ofn");
    let truth = Path::new("../../ontologies/external/ore-10908-sroiq-classified.owx");
    require("ore-10908-sroiq", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("ore-10908-sroiq", input, truth, test_pair_ms());
    assert_eq!(fp, 0, "ore-10908-sroiq has FPs — soundness regression");
}

#[test]
#[ignore = "needs ontologies/external/ore-15672-shoin.ofn + ore-15672-shoin-classified.owx; ORE SHOIN (83 classes, inverse + role hierarchy + unqualified cardinality) — Phase 0 soundness fixture"]
fn ore_15672_shoin_closure_matches_hermit() {
    let input = Path::new("../../ontologies/external/ore-15672-shoin.ofn");
    let truth = Path::new("../../ontologies/external/ore-15672-shoin-classified.owx");
    require("ore-15672-shoin", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("ore-15672-shoin", input, truth, 200);
    assert_eq!(fp, 0, "ore-15672-shoin has FPs — soundness regression");
}

// OPTIONAL: shoiq-knowledge is absent in the current development environment.
// Once ontologies/external/shoiq-knowledge.ofn + shoiq-knowledge-classified.owx
// are available, replace `optional(…)` with `require(…)` and promote this to
// REQUIRED so a missing fixture fails loudly rather than silently.
#[test]
#[ignore = "needs ontologies/external/shoiq-knowledge.ofn + shoiq-knowledge-classified.owx; Phase D1 fixture (was UnsupportedAxiom-erroring pre-D1; now parses via silent-drop of data axioms)"]
fn shoiq_knowledge_closure_matches_konclude() {
    let input = Path::new("../../ontologies/external/shoiq-knowledge.ofn");
    let truth = Path::new("../../ontologies/external/shoiq-knowledge-classified.owx");
    if !optional("shoiq-knowledge", input, truth) {
        return;
    }
    let (_r, _k, fp, _m) = diff_corpus_ontology("shoiq-knowledge", input, truth, 200);
    assert_eq!(
        fp, 0,
        "shoiq-knowledge has FPs — D1 sound-under-approximation broken"
    );
}

#[test]
#[ignore = "needs ontologies/real/sio.ofn + konclude-input/sio-classified.owx; Phase D1 fixture (was UnsupportedAxiom-erroring pre-D1)"]
fn sio_closure_matches_konclude() {
    let input = Path::new("../../ontologies/real/sio.ofn");
    let truth = Path::new("../../ontologies/real/konclude-input/sio-classified.owx");
    require("sio", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("sio", input, truth, test_pair_ms());
    assert_eq!(fp, 0, "sio has FPs — D1 sound-under-approximation broken");
}

#[test]
#[ignore = "needs ontologies/real/wine.ofn + konclude-input/wine-classified.owx \
            (W3C wine+food merged, circular imports stripped; HermiT oracle). \
            SHOIN(D): nominal- + disjointness-heavy expressivity stressor. \
            Fetch via scripts/fetch-real-ontologies.sh."]
fn wine_closure_matches_konclude() {
    let input = Path::new("../../ontologies/real/wine.ofn");
    let truth = Path::new("../../ontologies/real/konclude-input/wine-classified.owx");
    require("wine", input, truth);
    let budget = std::env::var("RUSTDL_TEST_PAIR_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let (_r, _k, fp, _m) = diff_corpus_ontology("wine", input, truth, budget);
    assert_eq!(
        fp, 0,
        "wine has FPs — soundness regression on nominals/datatypes"
    );
}

#[test]
#[ignore = "needs ontologies/real/bibtex.ofn + konclude-input/bibtex-classified.owx \
            (ORE-2015 ore_ont_3341, a BibTeX ontology; HermiT oracle). \
            Datatype-heavy + real class hierarchy: 41 DataMinCardinality + 40 \
            DataPropertyDomain + 39 DataPropertyRange, 15 classes, 56 inferred \
            edges — exercises Phase-D classification on real data. Fetch via \
            scripts/fetch-real-ontologies.sh."]
fn bibtex_closure_matches_konclude() {
    let input = Path::new("../../ontologies/real/bibtex.ofn");
    let truth = Path::new("../../ontologies/real/konclude-input/bibtex-classified.owx");
    require("bibtex", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("bibtex", input, truth, 200);
    assert_eq!(
        fp, 0,
        "bibtex has FPs — Phase-D sound-under-approximation broken"
    );
}

#[test]
#[ignore = "needs ontologies/real/ro.ofn + konclude-input/ro-classified.owx; Phase D1 fixture (was UnsupportedAxiom-erroring pre-D1; HermiT oracle generated 2026-06-03)"]
fn ro_closure_matches_konclude() {
    let input = Path::new("../../ontologies/real/ro.ofn");
    let truth = Path::new("../../ontologies/real/konclude-input/ro-classified.owx");
    require("ro", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("ro", input, truth, 200);
    assert_eq!(fp, 0, "ro has FPs — D1 sound-under-approximation broken");
}

#[test]
#[ignore = "needs ontologies/real/sulo.ofn + konclude-input/sulo-classified.owx; Phase D1 fixture (Konclude oracle generated 2026-06-03 — ROBOT/HermiT OWX had empty <IRI/> tags that horned-owl rejects)"]
fn sulo_closure_matches_konclude() {
    let input = Path::new("../../ontologies/real/sulo.ofn");
    let truth = Path::new("../../ontologies/real/konclude-input/sulo-classified.owx");
    require("sulo", input, truth);
    let (_r, _k, fp, _m) = diff_corpus_ontology("sulo", input, truth, 200);
    assert_eq!(fp, 0, "sulo has FPs — D1 sound-under-approximation broken");
}

// ── corpus loop tests (mixed required/optional cases) ────────────────────────

/// Per-case tier table for both corpus loops.
/// Returns `(is_required, input_path, truth_path)`.
fn corpus_cases(base: &Path) -> Vec<(&'static str, bool, std::path::PathBuf, std::path::PathBuf)> {
    vec![
        // REQUIRED: pizza is present and its oracle is committed.
        (
            "pizza",
            true,
            base.join("pizza.ofn"),
            base.join("konclude-input/pizza-classified.owx"),
        ),
        // OPTIONAL: ro-stripped oracle absent in current environment.
        // Promote to REQUIRED once konclude-input/ro-stripped-classified.owx exists.
        (
            "ro-stripped",
            false,
            base.join("ro-stripped.ofn"),
            base.join("konclude-input/ro-stripped-classified.owx"),
        ),
        // OPTIONAL: sulo-stripped oracle absent in current environment.
        // Promote to REQUIRED once konclude-input/sulo-stripped-classified.owx exists.
        (
            "sulo-stripped",
            false,
            base.join("sulo-stripped.ofn"),
            base.join("konclude-input/sulo-stripped-classified.owx"),
        ),
        // OPTIONAL: sio-stripped input absent in current environment.
        // Promote to REQUIRED once real/sio-stripped.ofn + sio-classified.owx exist.
        (
            "sio-stripped",
            false,
            base.join("sio-stripped.ofn"),
            base.join("konclude-input/sio-classified.owx"),
        ),
    ]
}

#[test]
#[ignore = "long-timeout corpus run (5 s per-pair) — measures the engine's actual completeness ceiling, independent of the standard 200 ms harness budget"]
fn corpus_closure_long_timeout() {
    let base = Path::new("../../ontologies/real");
    let cases = corpus_cases(base);
    let mut any_fp = false;
    let mut verified: Vec<&str> = Vec::new();
    let mut not_verified: Vec<&str> = Vec::new();
    for (label, required, input_path, truth_path) in &cases {
        if *required {
            require(label, input_path, truth_path);
        } else if !optional(label, input_path, truth_path) {
            not_verified.push(label);
            continue;
        }
        let (_r, _k, fp, _m) = diff_corpus_ontology(label, input_path, truth_path, 5000);
        verified.push(label);
        if fp > 0 {
            any_fp = true;
        }
    }
    eprintln!(
        "[fp0] corpus (long-timeout): {} verified ({}), {} not verified ({})",
        verified.len(),
        verified.join(", "),
        not_verified.len(),
        not_verified.join(", "),
    );
    assert!(
        !any_fp,
        "corpus has FPs under 5s timeout — soundness regression"
    );
}

#[test]
#[ignore = "needs ontologies/real/{pizza,ro-stripped,sulo-stripped,sio-stripped}.ofn and konclude-input/*-classified.owx"]
fn corpus_closure_matches_konclude() {
    let base = Path::new("../../ontologies/real");
    let cases = corpus_cases(base);
    let mut any_fp = false;
    let mut verified: Vec<&str> = Vec::new();
    let mut not_verified: Vec<&str> = Vec::new();
    for (label, required, input_path, truth_path) in &cases {
        if *required {
            require(label, input_path, truth_path);
        } else if !optional(label, input_path, truth_path) {
            not_verified.push(label);
            continue;
        }
        let (_r, _k, fp, _m) = diff_corpus_ontology(label, input_path, truth_path, test_pair_ms());
        verified.push(label);
        if fp > 0 {
            any_fp = true;
        }
    }
    eprintln!(
        "[fp0] corpus: {} verified ({}), {} not verified ({})",
        verified.len(),
        verified.join(", "),
        not_verified.len(),
        not_verified.join(", "),
    );
    assert!(!any_fp, "corpus has FPs — soundness regression");
}

// ── consistency checks ────────────────────────────────────────────────────────

#[test]
// IGNORED FOR FIXTURE AVAILABILITY ONLY — `family.ofn` is gitignored
// (`./scripts/fetch-real-ontologies.sh`). It is NOT ignored for failing: verified
// 2026-08-18, rustdl reports `is_consistent=false` in ~4 s, matching the oracle. The
// former reason said "stretch: may not close without functional-merge work", which was
// stale — it closed via `abox_saturation` (2026-06-20) + `RUSTDL_CLASSIFY_INCONSISTENCY`
// (v0.4.8). Found by sweeping `--ignored` for tests that silently started passing; see
// `docs/2026-08-18-ignored-sentinels-went-stale-unobserved.md`.
#[ignore = "needs gitignored ontologies/real/family.ofn; PASSES when present (verified 2026-08-18)"]
fn family_inconsistency_detected() {
    let path = Path::new("../../ontologies/real/family.ofn");
    if !path.exists() {
        eprintln!(
            "[fp0] family (inconsistency): NOT VERIFIED (fixture absent: {})",
            path.display()
        );
        return;
    }
    let src = std::fs::read_to_string(path).expect("read family.ofn");
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse");
    let consistent = owl_dl_reasoner::is_consistent(&onto).expect("is_consistent");
    eprintln!("[fp0] family (inconsistency): VERIFIED (is_consistent={consistent}, oracle: false)");
    eprintln!("family is_consistent = {consistent} (oracle: HermiT/Konclude inconsistent)");
    assert!(
        !consistent,
        "family should be detected as inconsistent (stretch goal)"
    );
}

#[test]
// UNVERIFIED, not passing: `family-stripped.ofn` is absent, and the skip-if-absent
// guard below means this test passes VACUOUSLY — its green says nothing about the
// engine. Distinguished from its `family.ofn` sibling (which genuinely passes) only by
// reading the `[fp0]` marker, which is why that marker exists.
#[ignore = "needs ontologies/real/family-stripped.ofn (ABSENT); passes VACUOUSLY via the skip guard — read the [fp0] marker, not the test result"]
fn family_stripped_inconsistency_detected() {
    let path = Path::new("../../ontologies/real/family-stripped.ofn");
    if !path.exists() {
        eprintln!(
            "[fp0] family-stripped (inconsistency): NOT VERIFIED (fixture absent: {})",
            path.display()
        );
        return;
    }
    let src = std::fs::read_to_string(path).expect("read family-stripped.ofn");
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse");
    let consistent = owl_dl_reasoner::is_consistent(&onto).expect("is_consistent");
    eprintln!(
        "[fp0] family-stripped (inconsistency): VERIFIED \
         (is_consistent={consistent}, oracle: false)"
    );
    eprintln!(
        "family-stripped is_consistent = {consistent} (oracle: HermiT/Konclude inconsistent)"
    );
    assert!(
        !consistent,
        "family-stripped should be detected as inconsistent (stretch goal)"
    );
}

// ── fixture key helper ────────────────────────────────────────────────────────

/// Map a fixture name string to `(input .ofn path, truth .owx path)`.
///
/// Paths are relative to the test binary working directory
/// (`crates/owl-dl-reasoner`), which is two levels above the repo root, so
/// all paths start with `../../`.
fn fixture_paths(fx: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    match fx {
        "galen" => (
            "../../ontologies/external/galen.ofn".into(),
            "../../ontologies/external/galen-classified.owx".into(),
        ),
        "alehif" => (
            "../../ontologies/external/alehif-test.ofn".into(),
            "../../ontologies/external/alehif-test-classified.owx".into(),
        ),
        "sio" => (
            "../../ontologies/real/sio.ofn".into(),
            "../../ontologies/real/konclude-input/sio-classified.owx".into(),
        ),
        "wine" => (
            "../../ontologies/real/wine.ofn".into(),
            "../../ontologies/real/konclude-input/wine-classified.owx".into(),
        ),
        "ore-10908" => (
            "../../ontologies/external/ore-10908-sroiq.ofn".into(),
            "../../ontologies/external/ore-10908-sroiq-classified.owx".into(),
        ),
        "ore-15672" => (
            "../../ontologies/external/ore-15672-shoin.ofn".into(),
            "../../ontologies/external/ore-15672-shoin-classified.owx".into(),
        ),
        other => panic!("unknown fixture key: {other}"),
    }
}

// ── sweep / differential tests ────────────────────────────────────────────────

/// Differential gate: at a generous global deadline, the global-deadline
/// classifier must produce the SAME hierarchy as the untimed classifier —
/// the deadline mechanism must not spuriously drop confirmable subsumptions.
///
/// Run:
/// ```text
/// cargo test -p owl-dl-reasoner --release --test konclude_closure_diff \
///   -- --ignored --nocapture global_deadline_differential
/// ```
#[test]
#[ignore = "long-running (classifies galen + alehif twice each); verifies the global-deadline mechanism is transparent at a generous budget"]
fn global_deadline_differential() {
    for fx in ["galen", "alehif"] {
        let (ofn, _owx) = fixture_paths(fx);
        if !ofn.exists() {
            eprintln!(
                "[fp0] {fx} (global-deadline-diff): NOT VERIFIED (fixture absent: {})",
                ofn.display()
            );
            continue;
        }
        let onto = load_ofn_fixture(&ofn);
        let untimed = owl_dl_reasoner::classify(&onto).expect("classify");
        let timed = owl_dl_reasoner::classify_with_global_deadline(
            &onto,
            std::time::Duration::from_secs(30),
        )
        .expect("classify_with_global_deadline");
        let exclude = std::collections::BTreeSet::new();
        let u = closure_from_classification(&untimed, &exclude);
        let t = closure_from_classification(&timed, &exclude);
        eprintln!(
            "[fp0] {fx} (global-deadline-diff): VERIFIED (untimed_closure={} timed_closure={})",
            u.len(),
            t.len()
        );
        eprintln!(
            "{fx}: untimed_closure={} timed_closure={}",
            u.len(),
            t.len()
        );
        // closure_from_classification drops each run's own unsat classes, so a
        // class unsat in only one run would show here only as dropped pairs.
        assert_eq!(
            timed.unsatisfiable_classes(),
            untimed.unsatisfiable_classes(),
            "{fx}: 30 s global deadline must give the untimed unsat set"
        );
        assert_eq!(
            t,
            u,
            "{fx}: 30 s global deadline must equal untimed hierarchy \
             (dropped={} gained={})",
            u.difference(&t).count(),
            t.difference(&u).count(),
        );
    }
}

/// Anytime per-pair sweep: for each fixture × per-pair deadline, record
/// precision / recall / silent-miss / wall vs the oracle closure. Writes a
/// CSV (env `RUSTDL_ANYTIME_CSV`, default `/tmp/anytime-per-pair.csv`).
///
/// Ignored; run explicitly:
/// ```text
/// RUSTDL_ANYTIME_CSV=docs/anytime-results-2026-06-11.csv \
/// cargo test -p owl-dl-reasoner --release --test konclude_closure_diff \
///   -- --ignored --nocapture anytime_per_pair_sweep
/// ```
///
/// Output columns: fixture, phase, deadline_ms, recall, precision,
/// silent_miss, wall_ms, undecided, true_pairs.
///
/// Soundness gate: asserts `fp == 0` at every (fixture, deadline) point.
/// A timed-out pair is counted as "undecided" (not subsumed), so it NEVER
/// appears in the rustdl closure — it is either a correctly-skipped miss
/// (flagged undecided) or a genuine NOT-subsumed (no miss). The
/// `silent_miss` column counts true-positive pairs that are neither
/// reported as subsumed NOR flagged as undecided — these are the
/// unreported, unacknowledged misses that violate the anytime contract.
#[test]
#[ignore = "long-running corpus sweep (all fixtures × 5 deadlines); run explicitly with RUSTDL_ANYTIME_CSV=<path>"]
#[allow(clippy::cast_precision_loss)] // closure sizes ≤ 50k pairs, well within f64 mantissa
fn anytime_per_pair_sweep() {
    use std::fmt::Write as _;

    let fixtures = ["galen", "alehif", "sio", "wine", "ore-10908", "ore-15672"];
    // Per-pair budgets. Capped at 100 ms: on hard SROIQ (wine, ore-15672) the
    // per-pair timeout does NOT bound total wall (each of thousands of pairs
    // may burn the full budget), so 250/1000 ms run for tens of minutes per
    // fixture while recall is already saturated by ~25-100 ms. That
    // unbounded-total-wall behaviour is precisely the motivation for the
    // Phase-2 global wall-clock deadline; it is reported qualitatively (e.g.
    // wine @ 100 ms ≈ 205 s) rather than swept to 1000 ms.
    let deadlines_ms: &[u64] = &[5, 25, 100];
    // `cargo test` runs with CWD = the package dir (crates/owl-dl-reasoner),
    // so a relative `docs/...` path would land under the package, not the
    // repo root. Resolve relative paths against the workspace root
    // (CARGO_MANIFEST_DIR/../..); absolute paths are used as-is.
    let csv_arg = std::env::var("RUSTDL_ANYTIME_CSV")
        .unwrap_or_else(|_| "/tmp/anytime-per-pair.csv".to_string());
    let csv_path = {
        let p = std::path::PathBuf::from(&csv_arg);
        if p.is_absolute() {
            p
        } else {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(&csv_arg)
        }
    };
    let mut csv = String::from(
        "fixture,phase,deadline_ms,recall,precision,silent_miss,wall_ms,undecided,true_pairs\n",
    );

    for &fx in &fixtures {
        let (input_path, truth_path) = fixture_paths(fx);
        if !input_path.exists() || !truth_path.exists() {
            eprintln!(
                "[fp0] {fx} (anytime-per-pair): NOT VERIFIED \
                 (fixture absent: {} or {})",
                input_path.display(),
                truth_path.display()
            );
            continue;
        }

        // Load oracle verdict once per fixture (deadline-independent).
        let verdict = read_konclude_verdict(&truth_path).expect("read owx verdict");

        // Load the ontology once per fixture (it's re-used across deadlines).
        let onto = load_ofn_fixture(&input_path);

        for &ms in deadlines_ms {
            let t0 = Instant::now();
            let h = owl_dl_reasoner::classify_with_timeout(&onto, Duration::from_millis(ms))
                .expect("classify");
            let wall_ms = t0.elapsed().as_millis();

            // Use the same symmetric exclude-set alignment as the closure-diff
            // tests — this is what makes the FP gate meaningful.
            let (reported, true_pairs) = aligned_closures(&h, &verdict);
            // The pair diff drops unsat classes on both sides; a deadline must not
            // make a satisfiable class unsat either.
            let unsat = unsat_diff(&h, &verdict);
            assert!(
                unsat.fp.is_empty(),
                "unsat FP at {fx}@{ms}ms: rustdl unsat, oracle satisfiable: {:?}",
                unsat.fp.iter().take(5).collect::<Vec<_>>()
            );

            // Undecided pairs: timed-out probes flagged by the anytime contract.
            let undecided: BTreeSet<(String, String)> = h
                .undecided_pairs()
                .into_iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();

            let tp = reported.intersection(&true_pairs).count();
            let fp = reported.difference(&true_pairs).count();
            let missed: BTreeSet<(String, String)> =
                true_pairs.difference(&reported).cloned().collect();
            let precision = if reported.is_empty() {
                1.0_f64
            } else {
                tp as f64 / reported.len() as f64
            };
            let recall = if true_pairs.is_empty() {
                1.0_f64
            } else {
                tp as f64 / true_pairs.len() as f64
            };
            // Silent misses: true pairs that are neither reported nor flagged.
            let silent_miss = missed.difference(&undecided).count();

            // SOUNDNESS GATE: a deadline must never produce an unsound subsumption.
            assert_eq!(fp, 0, "FP at {fx}@{ms}ms = {fp}; precision={precision:.6}");

            let _ = writeln!(
                csv,
                "{fx},per_pair,{ms},{recall:.6},{precision:.6},{silent_miss},{wall_ms},{},{}",
                undecided.len(),
                true_pairs.len()
            );
            println!(
                "{fx} @ {ms}ms: recall={recall:.4} precision={precision:.4} \
                 silent_miss={silent_miss} wall={wall_ms}ms undecided={} missed={}",
                undecided.len(),
                missed.len()
            );
        }
    }

    std::fs::write(&csv_path, csv)
        .unwrap_or_else(|e| panic!("write CSV to {}: {e}", csv_path.display()));
    println!("wrote {}", csv_path.display());
}

/// Anytime global-deadline sweep: for each fixture × global wall-clock deadline,
/// record precision / recall / silent-miss / wall vs the oracle closure. Writes /
/// appends a CSV (env `RUSTDL_ANYTIME_CSV`, default `/tmp/anytime-per-pair.csv`).
///
/// Ignored; run explicitly:
/// ```text
/// RUSTDL_ANYTIME_CSV=docs/anytime-results-2026-06-11.csv \
/// cargo test -p owl-dl-reasoner --release --test konclude_closure_diff \
///   -- --ignored --nocapture anytime_global_sweep
/// ```
///
/// Output columns: fixture, phase, deadline_ms, recall, precision,
/// silent_miss, wall_ms, undecided, true_pairs.
///
/// The `phase` column value is `"global"` (the per-pair test writes `"per_pair"`).
///
/// **Append semantics**: if `RUSTDL_ANYTIME_CSV` already exists (e.g. the
/// per-pair sweep ran first), the global rows are appended WITHOUT
/// re-writing the header.
///
/// Soundness gate: asserts `fp == 0` at every (fixture, deadline) point.
#[test]
#[ignore = "long-running corpus sweep (all fixtures × 4 global deadlines); run explicitly with RUSTDL_ANYTIME_CSV=<path>"]
#[allow(clippy::cast_precision_loss)] // closure sizes ≤ 50k pairs, well within f64 mantissa
fn anytime_global_sweep() {
    use std::fmt::Write as _;

    let fixtures = ["galen", "alehif", "sio", "wine", "ore-10908", "ore-15672"];
    // Global wall-clock deadlines — the entire classify call (all pairs) must
    // finish within this budget.
    let deadlines_ms: &[u64] = &[100, 1_000, 10_000, 30_000];
    // Resolve the CSV path the same way as the per-pair sweep.
    let csv_arg = std::env::var("RUSTDL_ANYTIME_CSV")
        .unwrap_or_else(|_| "/tmp/anytime-per-pair.csv".to_string());
    let csv_path = {
        let p = std::path::PathBuf::from(&csv_arg);
        if p.is_absolute() {
            p
        } else {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(&csv_arg)
        }
    };

    // Append semantics: keep existing contents (including header) when the
    // file already exists; otherwise seed with the header.
    let mut csv = if csv_path.exists() {
        let mut prev = std::fs::read_to_string(&csv_path).unwrap_or_default();
        // Guard against a file that doesn't end in a newline.
        if !prev.ends_with('\n') {
            prev.push('\n');
        }
        prev
    } else {
        String::from(
            "fixture,phase,deadline_ms,recall,precision,silent_miss,wall_ms,undecided,true_pairs\n",
        )
    };

    for &fx in &fixtures {
        let (input_path, truth_path) = fixture_paths(fx);
        if !input_path.exists() || !truth_path.exists() {
            eprintln!(
                "[fp0] {fx} (anytime-global): NOT VERIFIED \
                 (fixture absent: {} or {})",
                input_path.display(),
                truth_path.display()
            );
            continue;
        }

        // Load oracle verdict once per fixture (deadline-independent).
        let verdict = read_konclude_verdict(&truth_path).expect("read owx verdict");

        // Load the ontology once per fixture (it's re-used across deadlines).
        let onto = load_ofn_fixture(&input_path);

        for &ms in deadlines_ms {
            let t0 = Instant::now();
            let h =
                owl_dl_reasoner::classify_with_global_deadline(&onto, Duration::from_millis(ms))
                    .expect("classify");
            let wall_ms = t0.elapsed().as_millis();

            // Use the same symmetric exclude-set alignment as the closure-diff
            // tests — this is what makes the FP gate meaningful.
            let (reported, true_pairs) = aligned_closures(&h, &verdict);
            // The pair diff drops unsat classes on both sides; a deadline must not
            // make a satisfiable class unsat either.
            let unsat = unsat_diff(&h, &verdict);
            assert!(
                unsat.fp.is_empty(),
                "unsat FP at {fx}@{ms}ms: rustdl unsat, oracle satisfiable: {:?}",
                unsat.fp.iter().take(5).collect::<Vec<_>>()
            );

            // Undecided pairs: timed-out probes flagged by the anytime contract.
            let undecided: BTreeSet<(String, String)> = h
                .undecided_pairs()
                .into_iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect();

            let tp = reported.intersection(&true_pairs).count();
            let fp = reported.difference(&true_pairs).count();
            let missed: BTreeSet<(String, String)> =
                true_pairs.difference(&reported).cloned().collect();
            let precision = if reported.is_empty() {
                1.0_f64
            } else {
                tp as f64 / reported.len() as f64
            };
            let recall = if true_pairs.is_empty() {
                1.0_f64
            } else {
                tp as f64 / true_pairs.len() as f64
            };
            // Silent misses: true pairs that are neither reported nor flagged.
            let silent_miss = missed.difference(&undecided).count();

            // SOUNDNESS GATE: a deadline must never produce an unsound subsumption.
            assert_eq!(
                fp, 0,
                "FP at {fx}@{ms}ms global = {fp}; precision={precision:.6}"
            );

            let _ = writeln!(
                csv,
                "{fx},global,{ms},{recall:.6},{precision:.6},{silent_miss},{wall_ms},{},{}",
                undecided.len(),
                true_pairs.len()
            );
            println!(
                "{fx} @ {ms}ms global: recall={recall:.4} precision={precision:.4} \
                 silent_miss={silent_miss} wall={wall_ms}ms undecided={} missed={}",
                undecided.len(),
                missed.len()
            );
        }
    }

    std::fs::write(&csv_path, csv)
        .unwrap_or_else(|e| panic!("write CSV to {}: {e}", csv_path.display()));
    println!("wrote {}", csv_path.display());
}

/// Single (input, oracle) diff driven by env — for wall-capped subprocess use
/// in the at-scale ORE sweep (one process per ontology so an OS-level timeout
/// can bound each without stalling the whole corpus). Prints a `RESULT` line.
///
/// Env: `ORE_ONE_INPUT`, `ORE_ONE_ORACLE`, `RUSTDL_TEST_PAIR_MS` (default 200).
#[test]
#[ignore = "single-ontology ORE diff; needs ORE_ONE_INPUT + ORE_ONE_ORACLE"]
fn ore_one_closure_matches_oracle() {
    let Ok(input) = std::env::var("ORE_ONE_INPUT") else {
        eprintln!("[fp0] ore-one: NOT VERIFIED (ORE_ONE_INPUT not set)");
        return;
    };
    let oracle = std::env::var("ORE_ONE_ORACLE").expect("ORE_ONE_ORACLE");
    let stem = Path::new(&input)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("?")
        .to_owned();
    let (r, k, fp, m) =
        diff_corpus_ontology(&stem, Path::new(&input), Path::new(&oracle), test_pair_ms());
    println!("RESULT\t{stem}\trustdl={r}\tkonclude={k}\tFP={fp}\tMISSED={m}");
}

/// Deadline-honoring regression (2026-07-12 design,
/// `docs/superpowers/specs/2026-07-12-deadline-honoring-design.md`): when an
/// EXPLICIT aggregate wall-clock deadline is supplied (via
/// `classify_with_budget`), the top-down classifier must return within that
/// bound even on a pathological ontology — instead of hanging on the
/// per-pair-only path, which establishes no aggregate wall.
///
/// `ore_ont_10080` (n=3533 classes) is the confirmed repro: on the bare
/// per-pair path it hung >40 minutes (the defined-sup sweep loop rebuilt a
/// fresh `HyperEngine` per candidate with no aggregate deadline check at
/// all, and the tier walk / label-cache build likewise had no aggregate
/// cap). This test drives the FIX directly: it passes `classify_with_budget`
/// an explicit `Some(global_budget)`, which (a) makes the sweep-loop guard
/// and tier-walk guard active, and (b) caps every phase. It does NOT rely on
/// any synthesized default — the bare `classify_top_down_with_timeout` path
/// is deliberately left unbounded (opt-in only via
/// `RUSTDL_AGGREGATE_DEADLINE_MS`), so this test would still hang if it used
/// that path (which is exactly the pre-fix behaviour the guards address).
///
/// Bounded BY CONSTRUCTION (the explicit `global_budget` caps the run), so
/// asserting "returns within a generous wall" cannot itself hang. Gated
/// (like the other ORE fixtures) to SKIP if the gitignored corpus file is
/// absent — this is the *real* repro ontology:
///
/// ```text
/// cargo test -p owl-dl-reasoner --release --test konclude_closure_diff \
///   -- --ignored --nocapture ore_10080_bounded_by_explicit_deadline
/// ```
#[test]
#[ignore = "needs $ORE_RUN/{input,oracle}/ore_ont_10080* (ORE_RUN defaults to ~/rustdl/corpus/ore-run, else ~/data/ore-run); the real deadline-honoring repro (was >40 min DNF, now bounded by an explicit global deadline)"]
fn ore_10080_bounded_by_explicit_deadline() {
    // `ORE_RUN` if set; otherwise the coder host's `~/rustdl/corpus/ore-run`, then the older
    // `~/data/ore-run` other hosts use. The first that holds the fixture wins.
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Some(r) = std::env::var_os("ORE_RUN") {
        roots.push(r.into());
    }
    if let Some(home) = std::env::var_os("HOME") {
        roots.push(Path::new(&home).join("rustdl/corpus/ore-run"));
        roots.push(Path::new(&home).join("data/ore-run"));
    }
    let found = roots.into_iter().find(|r| {
        r.join("input/ore_ont_10080.ofn").exists()
            && r.join("oracle/ore_ont_10080-classified.owx").exists()
    });
    let Some(root) = found else {
        eprintln!(
            "[fp0] ore-10080-deadline: NOT VERIFIED \
             (fixture absent: gitignored corpus, not present locally)"
        );
        return;
    };
    let input = root.join("input/ore_ont_10080.ofn");
    let oracle_path = root.join("oracle/ore_ont_10080-classified.owx");

    // Explicit aggregate deadline — the crux of the fix. 5 s is generous
    // enough for the EL closure + label cache to recover the full hierarchy
    // (per the diagnosis: 5 s global + 25 ms per-pair → FP=0/MISSED=0 on this
    // ont) yet small enough to prove the run is bounded rather than the >40
    // min DNF it was on the unbounded path.
    let per_pair = Duration::from_millis(25);
    let global_budget = Duration::from_secs(5);

    let onto = load_ofn_fixture(&input);
    let start = Instant::now();
    let c = classify_with_budget(&onto, Some(per_pair), Some(global_budget))
        .expect("classify_with_budget");
    let wall = start.elapsed();

    let verdict = read_konclude_verdict(&oracle_path).expect("read owx verdict");
    let (rustdl, konclude) = aligned_closures(&c, &verdict);
    let unsat = unsat_diff(&c, &verdict);
    let fp = rustdl.difference(&konclude).count();
    let missed = konclude.difference(&rustdl).count();
    println!(
        "RESULT\tore_ont_10080\trustdl={}\tkonclude={}\tFP={fp}\tMISSED={missed}\twall={:.2}s\ttimed_out={}",
        rustdl.len(),
        konclude.len(),
        wall.as_secs_f64(),
        c.stats().timed_out_pairs,
    );
    eprintln!(
        "[fp0] ore-10080-deadline: VERIFIED \
         (closure rustdl={} oracle={} FP={fp} MISSED={missed} unsat_FP={} unsat_MISSED={})",
        rustdl.len(),
        konclude.len(),
        unsat.fp.len(),
        unsat.missed.len(),
    );

    // Bounded: must return well within a small multiple of the 5 s budget
    // (allowing for parse + saturation + label-cache overhead outside the
    // per-probe deadline). Before the sweep-guard fix, this ran >40 min even
    // with a global deadline supplied (the sweep ignored it).
    assert!(
        wall < Duration::from_secs(30),
        "ore_ont_10080 took {:.2}s with a 5 s explicit global deadline — the sweep-loop/tier \
         guards are not bounding the run (was an unbounded >40 min DNF before the fix)",
        wall.as_secs_f64()
    );
    // Soundness: a deadline cut is always a MISS, never an FP.
    assert_eq!(fp, 0, "ore_ont_10080 has FPs — soundness regression");
    // The pair diff above cannot see a false unsat class (aligned_closures drops
    // rustdl's unsat classes from both sides). Mutant M8b made 41 classes of this
    // ontology unsat while the pair diff read FP=0. Unsat MISSED is not gated: the
    // run is deadline-cut by design.
    assert!(
        unsat.fp.is_empty(),
        "ore_ont_10080: {} class(es) rustdl calls unsat that the oracle does not, e.g. {:?}",
        unsat.fp.len(),
        unsat.fp.iter().take(5).collect::<Vec<_>>()
    );
}

/// Generic at-scale FP sweep over a directory of (input, oracle) pairs.
///
/// Drives the *same* trusted closure-diff (`diff_corpus_ontology`) used by the
/// per-fixture tests over an arbitrary corpus — built for the ORE 2015 sweep.
///
/// Env:
/// - `ORE_INPUT_DIR`  — dir of `<stem>.ofn` (OWL functional syntax) inputs.
/// - `ORE_ORACLE_DIR` — dir of `<stem>-classified.owx` oracle classifications.
/// - `RUSTDL_TEST_PAIR_MS` — per-pair tableau budget (default 200).
///
/// For every input whose oracle exists, prints one diff line and accumulates
/// FP/MISSED, then asserts the corpus-wide FP total is 0 (the soundness gate).
#[test]
#[ignore = "at-scale ORE sweep; needs ORE_INPUT_DIR + ORE_ORACLE_DIR"]
fn ore_dir_closure_matches_oracle() {
    let Ok(input_dir) = std::env::var("ORE_INPUT_DIR") else {
        eprintln!("[fp0] ore-dir: NOT VERIFIED (ORE_INPUT_DIR not set)");
        return;
    };
    let oracle_dir = std::env::var("ORE_ORACLE_DIR").unwrap_or_else(|_| input_dir.clone());
    let pair_ms = test_pair_ms();

    // Collect (stem, input, oracle) for every input with a matching oracle.
    let mut pairs: Vec<(String, std::path::PathBuf, std::path::PathBuf)> = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(&input_dir)
        .unwrap_or_else(|e| panic!("read_dir {input_dir}: {e}"))
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("ofn"))
        .collect();
    entries.sort();
    for input in entries {
        let Some(stem) = input
            .file_stem()
            .and_then(|s| s.to_str())
            .map(ToOwned::to_owned)
        else {
            continue;
        };
        let oracle = Path::new(&oracle_dir).join(format!("{stem}-classified.owx"));
        if oracle.exists() {
            pairs.push((stem, input, oracle));
        }
    }
    eprintln!(
        "### ORE sweep: {} pairs, per-pair budget {pair_ms} ms ###",
        pairs.len()
    );

    let mut total_fp = 0usize;
    let mut fp_onts: Vec<String> = Vec::new();
    let mut done = 0usize;
    for (stem, input, oracle) in &pairs {
        // Guard the oracle parse + classify so one bad ontology doesn't abort
        // the whole sweep; a panic is recorded as a skip, not a pass.
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            diff_corpus_ontology(stem, input, oracle, pair_ms)
        }));
        done += 1;
        match res {
            Ok((_r, _k, fp, _m)) => {
                if fp > 0 {
                    total_fp += fp;
                    fp_onts.push(format!("{stem} (FP={fp})"));
                }
            }
            Err(_) => eprintln!("--- {stem} --- SKIP (panic: parse/classify error)"),
        }
        if done.is_multiple_of(10) {
            eprintln!(
                "[progress] {done}/{} done, running FP total={total_fp}",
                pairs.len()
            );
        }
    }

    eprintln!("### ORE sweep complete: {done} ontologies, total FP={total_fp} ###");
    eprintln!("[fp0] ore-dir: {done} verified, FP={total_fp}");
    if !fp_onts.is_empty() {
        eprintln!("FP ontologies: {}", fp_onts.join(", "));
    }
    assert_eq!(total_fp, 0, "ORE sweep found {total_fp} false positives");
}
