//! `realize` uses ASSERTED individual equality but ignores DERIVED equality.
//!
//! See `docs/known-limitations/realize-drops-derived-individual-equality.md`.
//!
//! `InverseFunctionalObjectProperty(:r)` with `r(x,z)` and `r(y,z)` entails `x = y`, so
//! `x` and `y` must share types. `rustdl individuals` DOES derive
//! `same_groups: [["x","y"]]`; `rustdl realize` reports `x : A` and `y : B` only, and
//! `realize --json` carries no `incomplete` field, so the miss is silent. The tableau
//! path (`RUSTDL_REALIZE_SATURATION=0`) misses it too, so that flag is not a
//! workaround.
//!
//! The asserted-equality control below documents that the machinery works when the
//! equality is written down — it passes today and must keep passing.

use owl_dl_reasoner::realize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// Serialises every test below: each one holds it for its whole body through [`Env`].
/// Cargo runs tests in one binary CONCURRENTLY, and an earlier version of the sibling
/// `realize_incomplete_signal.rs` lost a debugging cycle to exactly this: one test set a
/// budget var mid-realize in another and the failure pointed at the wrong cause.
static ENV_MUTEX: Mutex<()> = Mutex::new(());

/// One test's environment: holds [`ENV_MUTEX`] and pins `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`
/// (no per-probe deadline) for the test's lifetime; every variable set through it is
/// restored on drop.
///
/// Why the budget is pinned: these tests assert types that only an instance probe
/// proves (a merge forced by an equality). At realize's default per-probe budget a
/// loaded host cuts that probe, a cut probe reads as "not an instance", and the type
/// goes missing: three tests here failed together inside a busy `cargo test` run, and
/// with `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=1` they fail every time. The tests are about
/// what realize derives, not about its budget.
struct Env {
    _lock: MutexGuard<'static, ()>,
    saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl Env {
    fn new() -> Self {
        let mut env = Self {
            _lock: ENV_MUTEX
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            saved: Vec::new(),
        };
        env.set("RUSTDL_REALIZE_PAIR_TIMEOUT_MS", Some("0"));
        env
    }

    /// Set (`Some`) or remove (`None`) `key` until the drop, which restores the value the
    /// test started with.
    fn set(&mut self, key: &'static str, value: Option<&str>) {
        if !self.saved.iter().any(|(k, _)| *k == key) {
            self.saved.push((key, std::env::var_os(key)));
        }
        // SAFETY: `ENV_MUTEX` is held for this `Env`'s lifetime, and every test in this
        // binary reads env only while holding it.
        #[allow(unsafe_code)]
        unsafe {
            match value {
                Some(v) => std::env::set_var(key, v),
                None => std::env::remove_var(key),
            }
        }
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        for (key, prior) in self.saved.drain(..).rev() {
            // SAFETY: as in `set`; the lock is released after this body.
            #[allow(unsafe_code)]
            unsafe {
                match prior {
                    Some(v) => std::env::set_var(key, v),
                    None => std::env::remove_var(key),
                }
            }
        }
    }
}

/// Realize a fixture. The caller holds an [`Env`].
fn types_of(_env: &Env, fixture: &str) -> BTreeMap<String, BTreeSet<String>> {
    types_of_impl(fixture)
}

/// As [`types_of`], with `RUSTDL_INVERSE_FUNC_MAX` set explicitly for this realize.
///
/// Both arms set it EXPLICITLY. `false` used to `remove_var`, which expressed "off" as
/// "absent": correct only while the default was OFF. The flip to default-ON (house
/// idiom `is_none_or(|v| v != "0")`, so absent ENABLES) silently turned that arm into
/// "on" and the negative control asserted against itself.
fn types_of_with_inverse_func_max(
    env: &mut Env,
    fixture: &str,
    inverse_func_max: bool,
) -> BTreeMap<String, BTreeSet<String>> {
    env.set(
        "RUSTDL_INVERSE_FUNC_MAX",
        Some(if inverse_func_max { "1" } else { "0" }),
    );
    types_of(env, fixture)
}

fn types_of_impl(fixture: &str) -> BTreeMap<String, BTreeSet<String>> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/realize_derived_same")
        .join(fixture);
    let src = std::fs::read_to_string(&path).expect("read fixture");
    let (onto, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = horned_owl::io::ofn::reader::read(
        &mut std::io::Cursor::new(src),
        horned_owl::io::ParserConfiguration::default(),
    )
    .expect("parse fixture");
    let r = realize(&onto).expect("realize");
    let strip = |s: &str| s.replace("http://t/", "");
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for ind in r.individuals() {
        out.insert(
            strip(ind),
            r.entailed_types(ind).iter().map(|c| strip(c)).collect(),
        );
    }
    out
}

/// CONTROL — an explicit `SameIndividual(x,y)` is folded correctly. This is what makes
/// the ignored test below a genuine gap rather than an unimplemented feature: the
/// merge machinery exists and works, it just is not reached by a derived equality.
#[test]
fn asserted_equality_shares_types() {
    let env = Env::new();
    let t = types_of(&env, "asserted-same.ofn");
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    assert!(
        t.get("x").is_some_and(|s| both.is_subset(s)),
        "asserted SameIndividual(x,y) must give x both types, got {:?}",
        t.get("x")
    );
    assert!(
        t.get("y").is_some_and(|s| both.is_subset(s)),
        "asserted SameIndividual(x,y) must give y both types, got {:?}",
        t.get("y")
    );
}

/// CLOSED 2026-08-18 by `RUSTDL_INVERSE_FUNC_MAX` — was `#[ignore]`d for failing.
///
/// `InverseFunctional(r) + r(x,z) + r(y,z) ⊨ x = y`, so `realize` must give both
/// individuals both types. The fix emits the entailed `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤` GCI in
/// `convert.rs`, which is what triggers the wedge's predecessor-walking merge
/// (`hyper.rs`, `RUSTDL_INVERSE_FUNC_MERGE`) — that merge was already implemented and
/// default-ON, but nothing ever gave node `z` the `≤1` constraint that fires it.
///
/// **The flag is default OFF**, so this test sets it. See
/// `is_derived_inverse_functional_max` for why the fast path is not lost, and the
/// known-limitation doc for the sweep this default awaits.
#[test]
fn derived_equality_should_share_types() {
    let mut env = Env::new();
    let t = types_of_with_inverse_func_max(&mut env, "inverse-functional.ofn", true);
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    assert!(
        t.get("x").is_some_and(|s| both.is_subset(s)),
        "x = y is entailed by inverse-functionality, so x must have both types, got {:?}",
        t.get("x")
    );
    assert!(
        t.get("y").is_some_and(|s| both.is_subset(s)),
        "x = y is entailed by inverse-functionality, so y must have both types, got {:?}",
        t.get("y")
    );
}

/// FUNCTIONAL-forced equality on the DEFAULT path. **FIXED 2026-08-18** by option A of
/// `docs/superpowers/specs/2026-08-18-realize-derived-equality-design.md`:
/// `realize_saturation_eligible` now refuses an ontology carrying a functional /
/// inverse-functional role together with any `ObjectPropertyAssertion`, exactly as it
/// already refused `SameIndividual`, so the tableau — which DOES fold
/// functional-forced equality — realizes it.
///
/// Was `y : A` and `z : B`; now both individuals carry both types.
/// `Functional(r) + r(x,y) + r(x,z) ⊨ y = z`.
#[test]
fn derived_functional_equality_should_share_types() {
    let env = Env::new();
    let t = types_of(&env, "functional.ofn");
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    for i in ["y", "z"] {
        assert!(
            t.get(i).is_some_and(|s| both.is_subset(s)),
            "y = z is entailed by functionality, so {i} must have both types, got {:?}",
            t.get(i)
        );
    }
}

/// The ASYMMETRY between the two engines, pinned as a fact rather than left in prose:
/// the TABLEAU path handles functional-forced equality correctly. This is what makes
/// `RUSTDL_REALIZE_SATURATION=0` a usable workaround for the functional case and NOT
/// for the inverse-functional one.
///
/// Runs (not ignored) because it asserts behaviour that is correct today. If it ever
/// fails, the tableau has regressed and the functional workaround is gone.
#[test]
fn tableau_path_does_handle_functional_equality() {
    let mut env = Env::new();
    env.set("RUSTDL_REALIZE_SATURATION", Some("0"));
    let t = types_of(&env, "functional.ofn");
    env.set("RUSTDL_REALIZE_SATURATION", None);
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    for i in ["y", "z"] {
        assert!(
            t.get(i).is_some_and(|s| both.is_subset(s)),
            "the TABLEAU realize path does fold functional-forced equality today; {i} should \
             have both types, got {:?}. If this fails, the only workaround for the functional \
             case has regressed.",
            t.get(i)
        );
    }
}

/// ROOT CAUSE of the inverse-functional half: the **pseudo-model prune**, not the
/// tableau. `RUSTDL_PSEUDO_MODEL=0` returns the correct answer, and
/// `rustdl justify … instance x B` proves the membership with a 4-axiom minimal
/// justification — so the engine derives it and this prune discards it.
///
/// This **falsifies the prune's documented "sound by construction" argument**
/// (`realize.rs`: *"an entailed type is in every model, hence in the witness, hence
/// never pruned"*). That needs the witness to BE a model; on an inverse-functional
/// `ABox` it is not, because the witness build applies FUNCTIONAL merges but not
/// INVERSE-functional ones.
///
/// Subtractive, so FP=0 is intact — but the falsified clause is the stated basis for
/// shipping `RUSTDL_PSEUDO_MODEL` default-ON without the ORE bake-off, so that
/// bake-off is now load-bearing.
#[test]
fn pseudo_model_prunes_entailed_type() {
    let mut env = Env::new();
    env.set("RUSTDL_PSEUDO_MODEL", Some("0"));
    let with_prune_off = types_of(&env, "inverse-functional.ofn");
    env.set("RUSTDL_PSEUDO_MODEL", None);
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    for i in ["x", "y"] {
        assert!(
            with_prune_off.get(i).is_some_and(|s| both.is_subset(s)),
            "with the pseudo-model prune OFF the entailed merge must be reported for {i}, \
             got {:?}. If this fails the root cause has moved and the attribution in \
             `realize.rs` needs re-checking.",
            with_prune_off.get(i)
        );
    }
    // FLIPPED 2026-08-22. `RUSTDL_INVERSE_FUNC_MAX` is now default ON, so the GCI that
    // triggers the predecessor-walking merge is emitted, the merge fires in the witness
    // completion too, and the prune no longer discards this entailment.
    //
    // The prior assertion here said the default STILL prunes, and instructed that if it
    // ever stopped, "both this test and the falsification note in `realize.rs` should be
    // retired". **Only half of that is correct, and the instruction predates the
    // evidence.** The INVERSE-FUNCTIONAL arm is fixed; the falsification is NOT retired,
    // because two other mechanisms sustain it at the default — measured 2026-08-22 with
    // this flag ON: `ore_ont_10009` still loses 2 types (`ObjectMaxCardinality`/
    // `ObjectExactCardinality`) and `ore_ont_3892` still loses 3 with **no** merge
    // construct at all (21 `ObjectUnionOf` + 171 `DisjointClasses`, lost by case
    // analysis). See docs/known-limitations/realize-drops-derived-individual-equality.md.
    let with_prune_on = types_of(&env, "inverse-functional.ofn");
    assert!(
        with_prune_on.get("x").is_some_and(|s| both.is_subset(s)),
        "at the DEFAULT the inverse-functional entailment must now be reported — the \
         RUSTDL_INVERSE_FUNC_MAX flip is what fixes it. If this fails, the flip regressed \
         or the GCI stopped triggering the merge. got {:?}",
        with_prune_on.get("x")
    );
}

/// The flag is provably load-bearing: with it OFF (the default), the same fixture
/// still loses the types. Without this control, `derived_equality_should_share_types`
/// would keep passing if the flag were silently made a no-op, and the fix's whole
/// mechanism could rot unnoticed.
///
/// Retargeted 2026-08-22 when the flag flipped default-ON: it now pins that `=0` still
/// REVERTS, which keeps the mechanism guarded without asserting the bug at the default.
#[test]
fn explicit_off_still_drops_derived_inverse_functional_equality() {
    let mut env = Env::new();
    let t = types_of_with_inverse_func_max(&mut env, "inverse-functional.ofn", false);
    let both: BTreeSet<String> = ["A", "B"].iter().map(|s| (*s).to_string()).collect();
    assert!(
        !t.get("x").is_some_and(|s| both.is_subset(s)),
        "RUSTDL_INVERSE_FUNC_MAX is default OFF, so this SHOULD still be incomplete. \
         If it now passes, the flag became a no-op or was flipped ON — in the latter \
         case delete this test; in the former, the fix has rotted. got {:?}",
        t.get("x")
    );
}
