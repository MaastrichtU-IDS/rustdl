//! Canaries for `RUSTDL_CLASSIFY_INCONSISTENCY` — `classify` must not report
//! `"consistent": true` on a KB the sibling `is_consistent` calls inconsistent.
//!
//! Two assertions carry this file:
//!
//! * **Positive canary** — `family.ofn` is inconsistent (`HermiT`, Konclude and
//!   rustdl's own `is_consistent` all agree, sub-second). With the flag on,
//!   `classify` must agree AND mark every class unsatisfiable (Konclude's
//!   behaviour, and rustdl's own Phase A1 handling via `classify_inconsistent`).
//!
//! * **Negative control** — `{A ⊑ ⊥, B ⊑ ⊥}` empties every named class yet has a
//!   perfectly good non-empty model. *All-named-classes-unsat is NOT an
//!   inconsistency signal*; only `⊤` being unsatisfiable is. This is the
//!   assertion most likely to catch an implementation that infers inconsistency
//!   from an empty class list.
//!
//! Both are differential against `is_consistent` on the same input, so the two
//! surfaces cannot silently drift apart again.
//!
//! Spec: the `classify_inconsistency_precheck` doc comment in `lib.rs`.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{Classification, classify, is_consistent};
use std::io::Cursor;
use std::path::Path;

// Env-mutation plumbing: serialize the flag against other env-mutating tests,
// restore on Drop. Mirrors the pattern in `adaptive_budget.rs`.
static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct SetEnvGuard {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}

impl SetEnvGuard {
    #[allow(unsafe_code)]
    fn set(key: &'static str, value: &str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: set_var is unsafe under edition 2024. Held only for one test,
        // serialized via ENV_MUTEX, restored on Drop.
        unsafe {
            std::env::set_var(key, value);
        }
        Self { key, prior }
    }
}

impl Drop for SetEnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see SetEnvGuard::set.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

fn parse(src: &str) -> SetOntology<RcStr> {
    let mut reader = Cursor::new(src.to_owned());
    let (onto, _) = read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

/// `classify`'s view of consistency — exactly what `classify --json` serialises
/// into its `"consistent"` field (`json_out.rs`: `consistent: !stats.inconsistent`).
fn classify_says_consistent(c: &Classification) -> bool {
    !c.stats().inconsistent
}

// ── Positive canary: family.ofn ────────────────────────────────────────────

/// The bug this flag fixes, verbatim: `classify --json ontologies/real/family.ofn`
/// reported `"consistent": true, "unsatisfiable": []` while `rustdl consistent`
/// on the same file reported `inconsistent`.
///
/// The corpus is gitignored (`./scripts/fetch-real-ontologies.sh`), so the test
/// skips loudly rather than failing when the fixture is absent — but it must NOT
/// skip silently, because a skipped canary is not a canary.
#[test]
fn family_classify_agrees_with_is_consistent() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = Path::new("../../ontologies/real/family.ofn");
    let Ok(src) = std::fs::read_to_string(path) else {
        eprintln!(
            "SKIP family_classify_agrees_with_is_consistent: {} absent \
             (run ./scripts/fetch-real-ontologies.sh)",
            path.display()
        );
        return;
    };
    let onto = parse(&src);

    let consistent_verdict = is_consistent(&onto).expect("is_consistent succeeds");
    assert!(
        !consistent_verdict,
        "precondition: family.ofn IS inconsistent (HermiT + Konclude agree). \
         If this fires, the ABox-saturation pre-check regressed, not classify."
    );

    let _flag = SetEnvGuard::set("RUSTDL_CLASSIFY_INCONSISTENCY", "1");
    // Pin the classify-path budget OFF (`0` = unbounded). `family.ofn` needs
    // ~2.0 s of ABox saturation in a RELEASE build (506 individuals, but a
    // 267k-edge role-chain closure) and several times that in the unoptimized
    // test profile, so under the shipped 3000 ms default this canary would be
    // measuring the host rather than the code. What it must pin is the
    // *signal*: that classify consults the ABox-saturation clash at all.
    // That the shipped DEFAULT budget suffices in a release build is gated
    // separately — at the CLI, and profile-independently by
    // `classify_inconsistency_budget::default_budget_still_detects_small_abox_inconsistency`.
    let _budget = SetEnvGuard::set("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "0");
    let classification = classify(&onto).expect("classify succeeds");

    assert!(
        !classify_says_consistent(&classification),
        "classify reported consistent on family.ofn while is_consistent reported \
         inconsistent — the two CLI surfaces contradict each other"
    );
    // On an inconsistent KB every class is unsatisfiable (Konclude's behaviour,
    // and rustdl's own A1 handling). An empty list alongside `consistent: false`
    // would be a second wrong answer.
    let n_classes = classification.classes().len();
    assert!(n_classes > 0, "family.ofn should expose named classes");
    assert_eq!(
        classification.unsatisfiable_classes().len(),
        n_classes,
        "inconsistent KB: every one of the {n_classes} named classes must be \
         reported unsatisfiable"
    );
}

// ── Negative control: every named class unsat, KB still consistent ─────────

/// `{A ⊑ ⊥, B ⊑ ⊥}` — every named class is empty, yet the KB has a non-empty
/// model and is CONSISTENT. The correct inconsistency test is that `⊤` is
/// unsatisfiable, never that the unsatisfiable-class list covers everything.
///
/// This is the soundness subtlety of the whole change; an implementation that
/// derives inconsistency from "all classes unsat" passes the family canary and
/// fails here.
const ALL_CLASSES_UNSAT: &str = r"Prefix(:=<http://example.org/allunsat#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/allunsat>
  Declaration(Class(:A))
  Declaration(Class(:B))
  SubClassOf(:A owl:Nothing)
  SubClassOf(:B owl:Nothing)
)
";

#[test]
fn all_classes_unsat_is_still_consistent() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let onto = parse(ALL_CLASSES_UNSAT);

    assert!(
        is_consistent(&onto).expect("is_consistent succeeds"),
        "precondition: {{A ⊑ ⊥, B ⊑ ⊥}} is CONSISTENT (non-empty domain, all \
         named classes merely empty)"
    );

    let _flag = SetEnvGuard::set("RUSTDL_CLASSIFY_INCONSISTENCY", "1");
    let classification = classify(&onto).expect("classify succeeds");

    // The load-bearing assertion: every class is unsatisfiable …
    assert_eq!(
        classification.unsatisfiable_classes().len(),
        classification.classes().len(),
        "both A and B should be unsatisfiable"
    );
    // … and the KB is nonetheless consistent.
    assert!(
        classify_says_consistent(&classification),
        "all-named-classes-unsat is NOT an inconsistency signal — classify must \
         still report consistent, matching is_consistent"
    );
}

/// `⊤ ⊑ ⊥` IS the real signal: same shape as above but genuinely inconsistent.
/// Pins the discriminator between the two cases.
const TOP_UNSAT: &str = r"Prefix(:=<http://example.org/topunsat#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/topunsat>
  Declaration(Class(:A))
  Declaration(Class(:B))
  SubClassOf(owl:Thing owl:Nothing)
)
";

#[test]
fn top_unsat_is_inconsistent() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let onto = parse(TOP_UNSAT);

    assert!(
        !is_consistent(&onto).expect("is_consistent succeeds"),
        "precondition: ⊤ ⊑ ⊥ is inconsistent"
    );

    let _flag = SetEnvGuard::set("RUSTDL_CLASSIFY_INCONSISTENCY", "1");
    let classification = classify(&onto).expect("classify succeeds");
    assert!(
        !classify_says_consistent(&classification),
        "⊤ unsatisfiable ⟹ classify must report inconsistent"
    );
}

// ── The wedge-tier clash, reached from classify (#97) ───────────────────────

/// `docs/family-mech4-ddmin-core.ofn` is inconsistent (Konclude, `HermiT`), and the clash
/// is derived only by the **wedge consistency route** (`consistency: wedge Unsat`), not by
/// the saturator or `abox_saturation` (whose `family_core_detected_by_saturation` sentinel
/// still fails). This test was an `#[ignore]`d record of that residual ("classify's
/// pre-checks do not reach this wedge-tier clash").
///
/// 21d815da (#97, 2026-09-03) made classify's inconsistency pre-check consult the wedge
/// consistency route (`RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY`, default on), which closed it;
/// the test kept passing under `#[ignore]` unobserved until 2026-11-29. With `RUSTDL_TRACE`
/// classify now prints `classify: KB inconsistent (wedge Unsat)`. The flag-off contrast
/// (`=0` brings the miss back) is in the CLI suite, `wedge_tier_inconsistency_cli.rs`, as a
/// subprocess: this binary does not set the variable.
#[test]
fn ddmin_core_wedge_tier_inconsistency_found_by_classify() {
    let path = Path::new("../../docs/family-mech4-ddmin-core.ofn");
    let src = std::fs::read_to_string(path).expect("committed fixture");
    let onto = parse(&src);
    assert!(!is_consistent(&onto).expect("is_consistent succeeds"));

    // No variable is set: both RUSTDL_CLASSIFY_INCONSISTENCY and
    // RUSTDL_CLASSIFY_WEDGE_INCONSISTENCY are on by default (pinned in `tests/flag_defaults.rs`
    // and `internal_flag_defaults` in `src/lib.rs`). The lock
    // keeps this file's env-setting tests from changing them underneath.
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let classification = classify(&onto).expect("classify succeeds");
    assert!(
        !classify_says_consistent(&classification),
        "classify's pre-check consults the wedge consistency route (#97), which finds this clash"
    );
}

/// #437 reproducer B, a `TBox`-only inconsistency that needs the main tableau
/// (`ObjectHasSelf(ObjectInverseOf(…))`, `∀`, `⊔`, `DisjointUnion`). classify's
/// consistency probe is admitted here (four classes are unsatisfiable), and its
/// bounded `⊤`-satisfiability check (layer 3) used to hit the self-loop livelock and
/// run out its budget, so `classify` reported `consistent`. Konclude, `HermiT` and
/// `is_consistent` say inconsistent; now `classify` agrees.
#[test]
fn a_tbox_only_tableau_inconsistency_is_found_by_classify() {
    let onto = parse(REPRO_B);
    assert!(!is_consistent(&onto).expect("is_consistent reaches a verdict"));

    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The probe's default 200 ms is ample in release (0.01 s) but not guaranteed in
    // the debug test profile; a cut probe would read as the fix regressing. (`0` is a
    // zero budget for this flag, not unbounded.)
    let _budget = SetEnvGuard::set("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "30000");
    let c = classify(&onto).expect("classify succeeds");
    assert!(
        !classify_says_consistent(&c),
        "classify's consistency probe must find the clash"
    );
    // An inconsistent result is built afresh (`classify_inconsistent`), so the probe's
    // admission is not carried over; only the verdict and the flag are asserted.
    assert!(!c.stats().consistency_undetermined, "the probe decided");
}

/// #437 reproducer B: `TBox` only, inconsistent (Konclude and `HermiT`).
const REPRO_B: &str = "Prefix(:=<http://gen.rustdl/o#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://gen.rustdl/o>
Declaration(Class(:C1)) Declaration(Class(:C2)) Declaration(Class(:C4)) Declaration(Class(:C5))
Declaration(ObjectProperty(:r0)) Declaration(ObjectProperty(:r1))
SubClassOf(ObjectSomeValuesFrom(:r1 owl:Thing) :C4)
DisjointUnion(:C2 :C1 :C4)
SubClassOf(:C5 :C4)
EquivalentClasses(:C5 ObjectAllValuesFrom(:r1 ObjectUnionOf(:C5 :C2)))
SubClassOf(:C2 ObjectSomeValuesFrom(:r0 ObjectHasSelf(ObjectInverseOf(:r1))))
EquivalentClasses(:C1 ObjectSomeValuesFrom(:r0 :C4))
)
";

/// #446: the consistency probe is admitted on B (four classes are unsatisfiable),
/// and with no budget its `⊤` check is cut. `classify` then says consistent, which is
/// only "no clash found", so it must report `consistency_undetermined`. Before #446
/// that flag stayed false here.
#[test]
fn a_consistency_probe_that_gives_up_reports_undetermined() {
    let onto = parse(REPRO_B);
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _budget = SetEnvGuard::set("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "0");
    let c = classify(&onto).expect("classify succeeds");
    assert!(classify_says_consistent(&c), "a cut probe finds no clash");
    assert!(c.stats().consistency_probe_admitted);
    assert!(c.stats().consistency_probe_gave_up);
    assert!(c.stats().consistency_undetermined);
    assert!(!c.completeness_guaranteed());
}

/// A CONSISTENT ontology the probe is admitted on (an unsatisfiable class, and a `∀`
/// so it leaves the EL fast path, which never runs the probe). With a budget the
/// probe finds a model and nothing is undetermined; with none it gives up and says
/// so. The flag tracks the give-up, not the admission.
#[test]
fn the_undetermined_flag_tracks_the_give_up_not_the_admission() {
    let onto = parse(
        "Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/c>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:U))
Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectAllValuesFrom(:r :B))
SubClassOf(:U owl:Nothing)
)",
    );
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (ms, gave_up) in [("30000", false), ("0", true)] {
        let _budget = SetEnvGuard::set("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", ms);
        let c = classify(&onto).expect("classify succeeds");
        assert!(classify_says_consistent(&c), "{ms}: consistent");
        assert!(c.stats().consistency_probe_admitted, "{ms}: admitted");
        assert_eq!(c.stats().consistency_probe_gave_up, gave_up, "{ms}");
        assert_eq!(c.stats().consistency_undetermined, gave_up, "{ms}");
    }
}

/// Not admitted (no unsatisfiable class, `TBox` only): the budget is irrelevant,
/// because the probe never runs.
#[test]
fn a_probe_that_is_not_admitted_reports_nothing() {
    let onto = parse(
        "Prefix(:=<http://ex/#>)
Ontology(<http://ex/n>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectAllValuesFrom(:r :B))
)",
    );
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _budget = SetEnvGuard::set("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "0");
    let c = classify(&onto).expect("classify succeeds");
    assert!(!c.stats().consistency_probe_admitted);
    assert!(!c.stats().consistency_probe_gave_up);
    assert!(!c.stats().consistency_undetermined);
}
