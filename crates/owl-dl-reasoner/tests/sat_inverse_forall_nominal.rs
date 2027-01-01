//! #274 `RUSTDL_SAT_INVERSE_FORALL_NOMINAL` (default ON): an inverse-role edge into a
//! top-level `∀R.{a₁…aₙ}`.
//!
//! `A ⊑ ∀R.{a}`, `S ≡ R⁻`, `C ⊑ ∃S.A`, `a : D` entails `C ⊑ D`: a `C` is an
//! `R`-successor of an `A`, so it is `a`. `classify` missed it while reporting
//! `incomplete: false`, because the inverse-`∀` lowering visited only the atomic-filler
//! keys and never the nominal-set key `ForallKey(R, {a})`.
//!
//! The saturator cannot assert the disjunction `{a₁…aₙ}`, so the trigger is headed by
//! the classes every member is asserted to. Konclude and `HermiT` agree with every verdict
//! below (2026-10-16), including the three FP guards, where both stay silent.
//!
//! Run: `cargo test -p owl-dl-reasoner --test sat_inverse_forall_nominal`

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

// Serialize env mutation; restore on Drop. Every test locks, including the
// read-only ones, so none observes another test's setting.
static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct SetEnvGuard {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}
impl SetEnvGuard {
    #[allow(unsafe_code)]
    fn set(key: &'static str, value: &str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: set_var is unsafe under edition 2024. Serialized via ENV_MUTEX,
        // restored on Drop.
        unsafe {
            std::env::set_var(key, value);
        }
        Self { key, prior }
    }
}
impl Drop for SetEnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see set.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var(self.key, v),
                None => std::env::remove_var(self.key),
            }
        }
    }
}

const DECLS: &str = "    Declaration(Class(:A)) Declaration(Class(:C)) Declaration(Class(:D))
    Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G))
    Declaration(Class(:B)) Declaration(Class(:Z))
    Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:T))
    Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
";

/// The issue's reproducer.
const SINGLE: &str = "    SubClassOf(:A ObjectAllValuesFrom(:R ObjectOneOf(:a)))
    InverseObjectProperties(:S :R)
    SubClassOf(:C ObjectSomeValuesFrom(:S :A))
    ClassAssertion(:D :a)";

/// Two members: `C ⊑ G`, the one class both are typed into (through told
/// `D ⊑ G`, `E ⊑ G`). `D` and `F` hold of `a` only, so `C ⊑ D` and `C ⊑ F` do not.
const MULTI: &str = "    SubClassOf(:A ObjectAllValuesFrom(:R ObjectOneOf(:a :b)))
    InverseObjectProperties(:S :R)
    SubClassOf(:C ObjectSomeValuesFrom(:S :A))
    ClassAssertion(:D :a)
    ClassAssertion(:E :b)
    ClassAssertion(:F :a)
    SubClassOf(:D :G)
    SubClassOf(:E :G)";

/// Classify with `extra` env settings and report `C ⊑ sup`.
fn c_subsumed_by(body: &str, sup: &str, extra: &[(&'static str, &str)]) -> bool {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _flags: Vec<SetEnvGuard> = extra.iter().map(|(k, v)| SetEnvGuard::set(k, v)).collect();
    let src = format!("Prefix(:=<http://t/>)\nOntology(<http://t/x>\n{DECLS}{body}\n)\n");
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    // #667: D' (the full-ABox re-decision) also derives these entailments and would
    // mask the rule this file isolates, so it is off here; it is pinned in
    // `dprime_abox_recovery.rs`.
    let _no_dprime = SetEnvGuard::set("RUSTDL_CLASSIFY_DPRIME", "0");
    let c = owl_dl_reasoner::classify(&onto).expect("classify");
    c.is_subclass("http://t/C", &format!("http://t/{sup}"))
}

// ---------------------------------------------------------------- positives

#[test]
fn inverse_edge_into_a_singleton_forall_is_derived() {
    assert!(c_subsumed_by(SINGLE, "D", &[]));
}

/// Also with Layer A off, the above-cap condition where the wedge cannot read the
/// inverse, so only the saturator rule can answer.
#[test]
fn singleton_is_derived_with_layer_a_off() {
    assert!(c_subsumed_by(
        SINGLE,
        "D",
        &[("RUSTDL_CLASSIFY_ROLE_HIERARCHY", "0")]
    ));
}

#[test]
fn inverse_edge_into_a_set_forall_gets_the_shared_type() {
    assert!(c_subsumed_by(MULTI, "G", &[]));
}

/// The same key, seeded by path (b) instead of told: `B ⊑ ∃R.{a}` with `R`
/// functional gives `B ⊑ ∀R.{a}`, so a `C` with an `S`-successor in `B` is `a`.
#[test]
fn a_key_seeded_through_a_functional_role_is_used() {
    let body = "    FunctionalObjectProperty(:R)
    EquivalentClasses(:Z ObjectAllValuesFrom(:R ObjectOneOf(:a)))
    SubClassOf(:B ObjectHasValue(:R :a))
    InverseObjectProperties(:S :R)
    SubClassOf(:C ObjectSomeValuesFrom(:S :B))
    ClassAssertion(:D :a)";
    assert!(c_subsumed_by(body, "D", &[]));
}

/// Path (b) through `B ⊑ ≤1 R` in place of functionality.
#[test]
fn a_key_seeded_through_at_most_one_is_used() {
    let body = "    EquivalentClasses(:Z ObjectAllValuesFrom(:R ObjectOneOf(:a)))
    SubClassOf(:B ObjectMaxCardinality(1 :R))
    SubClassOf(:B ObjectHasValue(:R :a))
    InverseObjectProperties(:S :R)
    SubClassOf(:C ObjectSomeValuesFrom(:S :B))
    ClassAssertion(:D :a)";
    assert!(c_subsumed_by(body, "D", &[]));
}

/// A symmetric `R` is its own inverse, so an `R`-edge into the key works too.
#[test]
fn a_symmetric_role_is_its_own_inverse() {
    let body = "    SymmetricObjectProperty(:R)
    SubClassOf(:A ObjectAllValuesFrom(:R ObjectOneOf(:a)))
    SubClassOf(:C ObjectSomeValuesFrom(:R :A))
    ClassAssertion(:D :a)";
    assert!(c_subsumed_by(body, "D", &[]));
}

// ---------------------------------------------------------------- negatives

/// FP guard: a type of only ONE member must not be asserted of the source.
#[test]
fn a_type_of_one_member_is_not_derived() {
    assert!(!c_subsumed_by(MULTI, "D", &[]));
    assert!(!c_subsumed_by(MULTI, "F", &[]));
}

/// FP guard: a member with no asserted type empties the intersection.
#[test]
fn an_untyped_member_blocks_the_shared_type() {
    let body = MULTI.replace("ClassAssertion(:E :b)", "");
    assert!(!c_subsumed_by(&body, "G", &[]));
}

/// FP guard: a FORWARD sub-role edge into `∀R.{a}` says nothing about its source.
/// `R ≡ T⁻` keeps the rule live (it runs only when some axiom crosses polarity);
/// without it this guard passes with the polarity check deleted.
#[test]
fn a_forward_edge_entails_nothing() {
    let body = SINGLE.replace(
        "InverseObjectProperties(:S :R)",
        "SubObjectPropertyOf(:S :R)\n    InverseObjectProperties(:R :T)",
    );
    assert!(!c_subsumed_by(&body, "D", &[]));
}

// ------------------------------------------------- the flag is load-bearing

/// `=0` loses both positives, so they are this rule's doing. Since #277 the classify
/// wedge derives them too, so that is pinned off here; each engine alone derives them.
#[test]
fn flag_off_loses_the_entailments() {
    let both_off = [
        ("RUSTDL_SAT_INVERSE_FORALL_NOMINAL", "0"),
        ("RUSTDL_CLASSIFY_NOMINAL_TYPES", "0"),
    ];
    assert!(!c_subsumed_by(SINGLE, "D", &both_off));
    assert!(!c_subsumed_by(MULTI, "G", &both_off));
    let saturator_only = [("RUSTDL_CLASSIFY_NOMINAL_TYPES", "0")];
    assert!(c_subsumed_by(SINGLE, "D", &saturator_only));
    assert!(c_subsumed_by(MULTI, "G", &saturator_only));
    let wedge_only = [("RUSTDL_SAT_INVERSE_FORALL_NOMINAL", "0")];
    assert!(c_subsumed_by(SINGLE, "D", &wedge_only));
    assert!(c_subsumed_by(MULTI, "G", &wedge_only));
}

// ------------------------------------------------- the inverse-role variant

/// The same shape one polarity over (#277): `A ⊑ ∀R⁻.{a}` and `C ⊑ ∃R.A` entail
/// `C ⊑ D` (Konclude and `HermiT` both derive it). The saturator does not key a `∀`
/// over an inverse role, so this was a pinned miss; since #277 the classify wedge
/// derives it from `a`'s class assertion (`RUSTDL_CLASSIFY_NOMINAL_TYPES`). With that
/// off the miss is back, which pins the attribution.
#[test]
fn an_inverse_role_forall_is_derived_by_the_wedge() {
    let body = "    SubClassOf(:A ObjectAllValuesFrom(ObjectInverseOf(:R) ObjectOneOf(:a)))
    InverseObjectProperties(:S :R)
    SubClassOf(:C ObjectSomeValuesFrom(:R :A))
    ClassAssertion(:D :a)";
    assert!(c_subsumed_by(body, "D", &[]));
    // The contexts of the saturation derive it as well: off, to see the wedge alone.
    let no_contexts = ("RUSTDL_SAT_INVERSE", "0");
    assert!(c_subsumed_by(body, "D", &[no_contexts]));
    assert!(!c_subsumed_by(
        body,
        "D",
        &[no_contexts, ("RUSTDL_CLASSIFY_NOMINAL_TYPES", "0")]
    ));
}
