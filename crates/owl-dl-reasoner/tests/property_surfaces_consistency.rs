//! #739 — the property disjointness and property materialization surfaces
//! (`disjoint_{object,data}_properties_reporting`,
//! `materialize_{object,data}_property_assertions_reporting`,
//! `materialize_sub{object,data}property_axioms_reporting` and the two combined
//! functions) took 0.6's light route: the cheap guard, then #369's light lazy check
//! on a non-empty answer only. On #732's wedge-only inconsistencies most of them
//! answered (often empty) with no flag. They now decide consistency as
//! `property-hierarchy` does (#732/#736): the guard, then the same bounded decision,
//! under the per-query scope, on an empty answer too. `RUSTDL_PROPERTY_CONSISTENCY=0`
//! (or its old name `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY=0`) restores the light
//! route exactly.
//!
//! ORACLE: `HermiT` and Konclude agree on every verdict below (W1-W8 and `lp3_tbox`
//! inconsistent, N1 consistent).
//!
//! Every test locks the env mutex, since some tests set flags.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    ConsistencySignals, ReasonError, disjoint_data_properties_reporting,
    disjoint_object_properties_reporting, disjoint_properties_reporting,
    materialize_data_property_assertions_reporting,
    materialize_object_property_assertions_reporting, materialize_property_assertions_reporting,
    materialize_subdataproperty_axioms_reporting, materialize_subobjectproperty_axioms_reporting,
};
use std::fmt::Write as _;
use std::io::Cursor;

static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets an env var for one test and restores it on drop; callers hold [`lock`].
struct SetEnvGuard {
    key: &'static str,
    prior: Option<std::ffi::OsString>,
}

impl SetEnvGuard {
    #[allow(unsafe_code)]
    fn set(key: &'static str, value: &str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: set_var is unsafe under edition 2024. Held only for one test,
        // serialised via ENV_MUTEX, restored on Drop.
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
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

fn onto(body: &str) -> SetOntology<RcStr> {
    parse(&format!(
        "Prefix(:=<http://ex.org/t#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/t>\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(Class(:D)) Declaration(ObjectProperty(:r))\n\
         Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))\n\
         Declaration(DataProperty(:p)) Declaration(NamedIndividual(:i))\n\
         Declaration(NamedIndividual(:j)) Declaration(NamedIndividual(:a))\n\
         Declaration(NamedIndividual(:b))\n\
         SubObjectPropertyOf(:s :r)\n{body}\n)\n"
    ))
}

/// #732's wedge-only (or main-tableau-only) inconsistencies.
const W: [(&str, &str); 8] = [
    (
        "W1 union",
        "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) \
         DisjointClasses(:A :D) DisjointClasses(:B :D)",
    ),
    (
        "W2 forall",
        "ObjectPropertyAssertion(:r :i :j) ClassAssertion(ObjectAllValuesFrom(:r :A) :i) \
         ClassAssertion(:D :j) DisjointClasses(:A :D)",
    ),
    (
        "W3 at-most",
        "ClassAssertion(ObjectMaxCardinality(1 :r) :i) ObjectPropertyAssertion(:r :i :a) \
         ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
    ),
    (
        "W4 TBox union",
        "SubClassOf(:C ObjectUnionOf(:A :B)) SubClassOf(:A :D) SubClassOf(:B :D) \
         DisjointClasses(:C :D) ClassAssertion(:C :i)",
    ),
    (
        "W5 negation",
        "SubClassOf(:A ObjectComplementOf(:B)) ClassAssertion(:A :i) ClassAssertion(:B :i)",
    ),
    (
        "W6 data count",
        "ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \
         \"2\"^^xsd:integer)) :i) DataPropertyAssertion(:p :i \"1\"^^xsd:integer) \
         DataPropertyAssertion(:p :i \"2\"^^xsd:integer)",
    ),
    (
        "W7 functional",
        "FunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :i :a) \
         ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
    ),
    (
        "W8 TBox only",
        "SubClassOf(owl:Thing ObjectUnionOf(:A :B)) DisjointClasses(:A :D) \
         DisjointClasses(:B :D) SubClassOf(owl:Thing :D)",
    ),
];

const N1: &str =
    "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) DisjointClasses(:A :D)";

fn lp3_tbox() -> SetOntology<RcStr> {
    parse(include_str!(
        "../../owl-dl-cli/tests/fixtures/prophier/lp3_tbox.ofn"
    ))
}

/// One surface's outcome: the answer's size and its signals, or the error.
type Outcome = Result<(usize, ConsistencySignals), ReasonError>;

/// Every #739 surface on `o`, by name.
fn all(o: &SetOntology<RcStr>) -> Vec<(&'static str, Outcome)> {
    vec![
        (
            "disjoint object",
            disjoint_object_properties_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
        (
            "disjoint data",
            disjoint_data_properties_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
        (
            "disjoint both",
            disjoint_properties_reporting(o).map(|(a, b, s)| (a.len() + b.len(), s)),
        ),
        (
            "materialize object",
            materialize_object_property_assertions_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
        (
            "materialize data",
            materialize_data_property_assertions_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
        (
            "materialize both",
            materialize_property_assertions_reporting(o).map(|(a, b, s)| (a.len() + b.len(), s)),
        ),
        (
            "sub-object",
            materialize_subobjectproperty_axioms_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
        (
            "sub-data",
            materialize_subdataproperty_axioms_reporting(o).map(|(v, s)| (v.len(), s)),
        ),
    ]
}

/// The canary: every surface errors on every W case, including those where the
/// answer is empty (W1: five of the six 0.6 surfaces answered empty and unflagged).
#[test]
fn every_surface_errors_on_every_wedge_only_inconsistency() {
    let _g = lock();
    for (case, body) in W {
        for (name, r) in all(&onto(body)) {
            assert!(
                matches!(r, Err(ReasonError::Inconsistent)),
                "{case} / {name}: {r:?}"
            );
        }
    }
}

/// `lp3_tbox` (`TBox` only, no individual) is inconsistent and decided so only under
/// the per-query scope (#674), which every surface takes itself and releases.
#[test]
fn lp3_tbox_is_inconsistent_on_every_surface() {
    let _g = lock();
    // Debug builds can exceed the property deadline. Bound the search by live nodes.
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "0");
    let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(50_000));
    for (name, r) in all(&lp3_tbox()) {
        assert!(matches!(r, Err(ReasonError::Inconsistent)), "{name}: {r:?}");
        assert!(
            !owl_dl_core::nonsimple::per_query_scope_active(),
            "{name} left the scope held"
        );
    }
}

/// With the encoding off, `lp3_tbox`'s model rests on a pair block under unencoded
/// role chains (#712): trusted and counted on every surface, as on
/// `property-hierarchy`.
#[test]
fn an_unencoded_chain_block_is_trusted_on_every_surface() {
    let _g = lock();
    // Debug builds can exceed the property deadline. Bound the search by live nodes.
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "0");
    let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(50_000));
    let _e = SetEnvGuard::set("RUSTDL_NONSIMPLE_ENCODE", "0");
    // With it the saturation proves the inconsistency, encoding or not.
    let _i = SetEnvGuard::set("RUSTDL_SAT_INVERSE", "0");
    for (name, r) in all(&lp3_tbox()) {
        let (_, s) = r.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            s.relies_on_trusted_consistency && s.unencoded_chain_block_sats > 0,
            "{name}: {s:?}"
        );
        assert!(!s.consistency_undetermined, "{name}: {s:?}");
    }
}

/// The consistent control: answers equal the light route's; the only signal is the
/// trusted wedge `Sat`, raised exactly when `consistent` raises it (N1's union: yes;
/// with the consistency wedge off the main tableau decides it: no).
#[test]
fn a_consistent_kb_keeps_the_light_routes_answers_and_matches_consistent() {
    let _g = lock();
    let o = onto(N1);
    for wedge_off in [false, true] {
        let _w = wedge_off.then(|| SetEnvGuard::set("RUSTDL_WEDGE_CONSISTENCY", "0"));
        let (ok, cs) = owl_dl_reasoner::is_consistent_with_stats(&o).unwrap();
        assert!(ok);
        assert_eq!(cs.relies_on_trusted_consistency, !wedge_off, "precondition");
        let decided = all(&o);
        let light = {
            let _off = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY", "0");
            all(&o)
        };
        for ((name, d), (_, l)) in decided.into_iter().zip(light) {
            let (n, s) = d.unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(n, l.unwrap().0, "{name}");
            assert!(!s.consistency_undetermined, "{name}");
            assert_eq!(
                s.relies_on_trusted_consistency, cs.relies_on_trusted_consistency,
                "{name} (wedge off: {wedge_off})"
            );
        }
    }
}

/// 500 `t(x, y)`, `x : ∀t.A`, `y : B` with `A` disjoint from `D`: consistent, and
/// too large to decide in 1 ms (`property_hierarchy_consistency.rs`'s shape). Every
/// answer is empty but the sub-object closure (`s ⊑ r`).
fn many() -> SetOntology<RcStr> {
    let mut body = String::from("DisjointClasses(:A :D)\n");
    for k in 0..500 {
        let _ = writeln!(
            body,
            "ObjectPropertyAssertion(:t :x{k} :y{k}) \
             ClassAssertion(ObjectAllValuesFrom(:t :A) :x{k}) ClassAssertion(:B :y{k})"
        );
    }
    onto(&body)
}

/// Decision 2 of #739: an empty answer is decided too, so a give-up flags it. On the
/// light route an empty answer was never checked.
#[test]
fn an_empty_answer_is_decided_and_a_give_up_flags_it() {
    let _g = lock();
    let o = many();
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "1");
    for (name, r) in all(&o) {
        let (_, s) = r.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(
            s.consistency_undetermined,
            "{name}: the 1 ms budget gave no verdict"
        );
    }
    let (rows, s) = disjoint_object_properties_reporting(&o).unwrap();
    assert!(rows.is_empty() && s.consistency_undetermined);
}

/// Decision 3: `=0`, under either name, is 0.6's light route exactly. On W1 the five
/// empty answers are unchecked and unflagged (the miss this issue fixes); the
/// non-empty sub-object closure runs the light check, whose wedge finds the clash.
/// `=report` answers the same (Fable's #740 review, F4: report mode traces the decision
/// and never changes or weakens an answer).
#[test]
fn the_flag_off_and_report_are_the_light_route_under_either_name() {
    let _g = lock();
    let o = onto(W[0].1);
    for (key, value) in [
        ("RUSTDL_PROPERTY_CONSISTENCY", "0"),
        ("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "0"),
        ("RUSTDL_PROPERTY_CONSISTENCY", "report"),
        ("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "report"),
    ] {
        let _off = SetEnvGuard::set(key, value);
        for (name, r) in all(&o) {
            if name == "sub-object" {
                assert!(
                    matches!(r, Err(ReasonError::Inconsistent)),
                    "{key}={value} {name}"
                );
            } else {
                assert_eq!(
                    r.unwrap(),
                    (0, ConsistencySignals::default()),
                    "{key}={value} {name}"
                );
            }
        }
        assert!(!owl_dl_core::nonsimple::per_query_scope_active());
    }
}

/// The new name wins over the old one, both ways (Fable's #740 review, F5).
#[test]
fn the_new_flag_name_wins_over_the_old_one() {
    let _g = lock();
    let o = onto(W[0].1);
    {
        let _old = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "0");
        let _new = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY", "1");
        let r = disjoint_object_properties_reporting(&o);
        assert!(
            matches!(r, Err(ReasonError::Inconsistent)),
            "old=0 new=1: {r:?}"
        );
    }
    let _old = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "1");
    let _new = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY", "0");
    let (rows, s) = disjoint_object_properties_reporting(&o).expect("old=1 new=0: light");
    assert!(rows.is_empty() && s == ConsistencySignals::default());
}

/// The new budget name wins over the old one (F5): with the old one at 1 ms and the new
/// one generous, `many` is decided.
#[test]
fn the_new_budget_name_wins_over_the_old_one() {
    let _g = lock();
    let o = many();
    let _old = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1");
    let _new = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "60000");
    let (_, s) = disjoint_object_properties_reporting(&o).unwrap();
    assert!(!s.consistency_undetermined, "{s:?}");
}

/// The old budget name still bounds the decision.
#[test]
fn the_old_budget_name_is_an_alias() {
    let _g = lock();
    let o = many();
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1");
    let (_, s) = disjoint_object_properties_reporting(&o).unwrap();
    assert!(s.consistency_undetermined);
}

/// #722 stage 3b (#737's fixture): `x : ≥677 p.[a-z]{2}` puts 677 values in a 676-word
/// language, inconsistent per `HermiT`.
const STRING_COUNT: &str = "Prefix(:=<http://e/>)\n\
    Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
    Ontology(<http://e/sci739>\n\
    Declaration(DataProperty(:p)) Declaration(NamedIndividual(:x))\n\
    ClassAssertion(DataMinCardinality(677 :p DatatypeRestriction(xsd:string \
    xsd:pattern \"[a-z]{2}\")) :x)\n)\n";

/// #739 after #737: the decision's string-language cut reaches every surface's signals.
/// At the default budget the decision finds the clash; at one work unit it is cut, the
/// answer stands and `string_check_incomplete` says so.
#[test]
fn a_string_check_cut_reaches_every_surface() {
    let _g = lock();
    let o = parse(STRING_COUNT);
    for (name, r) in all(&o) {
        assert!(
            matches!(r, Err(ReasonError::Inconsistent)),
            "default {name}: {r:?}"
        );
    }
    let _w = SetEnvGuard::set("RUSTDL_STRING_CHECK_WORK", "1");
    for (name, r) in all(&o) {
        let (_, s) = r.unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert!(s.string_check_incomplete > 0, "{name}: {s:?}");
    }
}
