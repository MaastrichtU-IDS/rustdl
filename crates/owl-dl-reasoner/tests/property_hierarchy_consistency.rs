//! #732 — `property-hierarchy` (`classify_property_hierarchies`, and the Python
//! `*_property_hierarchy` functions) checked consistency with the cheap query guard
//! alone (the `ABox` saturation, the EL closure, `abox_check`), which does not see an
//! inconsistency only the consistency wedge or the main tableau finds. On a KB that
//! is inconsistent through a union, a `∀`, an object or data count, or a TBox-only
//! clash it printed the hierarchy with exit 0 and no flag. A bounded consistency
//! decision now runs after the guard (`RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY`,
//! default ON): a clash is an error, a give-up keeps the hierarchy and sets
//! `consistency_undetermined`.
//!
//! ORACLE: `HermiT` and Konclude agree on every verdict below.
//!
//! Every test locks the env mutex, since some tests set flags.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    PropertyClassification, PropertyHierarchies, ReasonError, classify_data_property_hierarchy,
    classify_object_property_hierarchy, classify_property_hierarchies, is_consistent_with_stats,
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

fn onto(body: &str) -> SetOntology<RcStr> {
    let ofn = format!(
        "Prefix(:=<http://ex.org/t#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/t>\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
         Declaration(Class(:D)) Declaration(ObjectProperty(:r))\n\
         Declaration(ObjectProperty(:s)) Declaration(DataProperty(:p))\n\
         Declaration(DataProperty(:q)) Declaration(NamedIndividual(:i))\n\
         Declaration(NamedIndividual(:j)) Declaration(NamedIndividual(:a))\n\
         Declaration(NamedIndividual(:b))\n\
         SubObjectPropertyOf(:s :r) SubDataPropertyOf(:q :p)\n{body}\n)\n"
    );
    let mut reader = Cursor::new(ofn);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

fn hierarchy(body: &str) -> Result<PropertyHierarchies, ReasonError> {
    classify_property_hierarchies(&onto(body))
}

fn consistent(body: &str) -> bool {
    is_consistent_with_stats(&onto(body)).expect("consistent").0
}

/// The hierarchy's content: object and data direct subsumptions.
type Pairs = Vec<(String, String)>;

fn content(h: &PropertyHierarchies) -> (Pairs, Pairs) {
    (
        h.object.direct_subsumptions().to_vec(),
        h.data.direct_subsumptions().to_vec(),
    )
}

/// Inconsistent, and the cheap guard missed every one of them before the fix.
const MISSED: [&str; 5] = [
    // A union in the ABox.
    "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i)\n\
     DisjointClasses(:A :D) DisjointClasses(:B :D)",
    // A universal.
    "ObjectPropertyAssertion(:r :i :j) ClassAssertion(ObjectAllValuesFrom(:r :A) :i)\n\
     ClassAssertion(:D :j) DisjointClasses(:A :D)",
    // An object count.
    "ClassAssertion(ObjectMaxCardinality(1 :r) :i) ObjectPropertyAssertion(:r :i :a)\n\
     ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
    // A data count (#344's case).
    "ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)) :i)\n\
     DataPropertyAssertion(:p :i \"1\"^^xsd:integer) DataPropertyAssertion(:p :i \"2\"^^xsd:integer)",
    // TBox only: no individual.
    "SubClassOf(owl:Thing ObjectUnionOf(:A :B)) SubClassOf(owl:Thing :D)\n\
     DisjointClasses(:A :D) DisjointClasses(:B :D)",
];

/// Inconsistent cases the cheap guard already caught; they must stay errors.
const CAUGHT: [&str; 3] = [
    "SubClassOf(:C ObjectUnionOf(:A :B)) SubClassOf(:A :D) SubClassOf(:B :D)\n\
     DisjointClasses(:C :D) ClassAssertion(:C :i)",
    "SubClassOf(:A ObjectComplementOf(:B)) ClassAssertion(:A :i) ClassAssertion(:B :i)",
    "FunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :i :a)\n\
     ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
];

/// Consistent: an `ABox` with a union (needs the wedge to see it is fine), the same
/// with a data count, an EL `TBox` with no individual, and a bare hierarchy.
const CONSISTENT: [&str; 4] = [
    "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) DisjointClasses(:A :D)\n\
     ObjectPropertyAssertion(:s :i :j)",
    "ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)) :i)\n\
     DataPropertyAssertion(:q :i \"1\"^^xsd:integer)",
    "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B :C)",
    "",
];

#[test]
fn inconsistencies_the_guard_missed_are_errors() {
    let _g = lock();
    for body in MISSED.iter().chain(&CAUGHT) {
        assert!(
            matches!(hierarchy(body), Err(ReasonError::Inconsistent)),
            "{body}"
        );
        assert!(!consistent(body), "consistent disagrees: {body}");
    }
}

#[test]
fn consistent_kbs_keep_their_hierarchy_unflagged() {
    let _g = lock();
    for body in CONSISTENT {
        let h = hierarchy(body).expect("consistent KB");
        assert!(!h.consistency_undetermined, "{body}");
        assert_eq!(
            content(&h),
            (
                vec![("http://ex.org/t#s".into(), "http://ex.org/t#r".into())],
                vec![("http://ex.org/t#q".into(), "http://ex.org/t#p".into())]
            ),
            "{body}"
        );
        assert!(consistent(body), "consistent disagrees: {body}");
    }
}

/// 500 pairs `r(x, y)`, `x : ∀r.A`, `y : B`, with `A` disjoint from `D`: consistent,
/// decided by the wedge without branching, and too large to decide in 1 ms. With
/// `clash`, one more pair has `y : D`: inconsistent. (500 independent unions instead
/// stall the wedge, and `consistent` only decides those by splitting the `ABox` into
/// components, which this bounded decision does not do: an honest give-up.)
fn many(clash: bool) -> String {
    let mut body = String::from("DisjointClasses(:A :D)\n");
    for k in 0..500 {
        let _ = write!(
            body,
            "Declaration(NamedIndividual(:x{k})) Declaration(NamedIndividual(:y{k}))\n\
             ObjectPropertyAssertion(:r :x{k} :y{k}) ClassAssertion(ObjectAllValuesFrom(:r :A) :x{k})\n\
             ClassAssertion(:B :y{k})\n"
        );
    }
    if clash {
        body.push_str(
            "ObjectPropertyAssertion(:r :i :j) ClassAssertion(ObjectAllValuesFrom(:r :A) :i)\n\
             ClassAssertion(:D :j)",
        );
    }
    body
}

/// A give-up keeps the hierarchy and says so; it never makes the KB inconsistent.
/// The KB is too large for the 1 ms budget, so the decision gives up
/// deterministically (a tiny KB can be decided inside 1 ms).
#[test]
fn a_give_up_is_undetermined_never_an_error() {
    let _g = lock();
    let body = many(false);
    assert!(consistent(&body), "the fixture is consistent");
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1");
    let h = hierarchy(&body).expect("a give-up is not an error");
    assert!(
        h.consistency_undetermined,
        "the 1 ms budget gave no verdict"
    );
    // Inconsistent and over budget: an error or a flagged answer, never a clean one.
    let body = many(true);
    match hierarchy(&body) {
        Err(ReasonError::Inconsistent) => {}
        Ok(h) => assert!(h.consistency_undetermined, "an unflagged answer"),
        Err(e) => panic!("{e}"),
    }
}

/// With the default budget the same KBs are decided.
#[test]
fn a_large_kb_is_decided_at_the_default_budget() {
    let _g = lock();
    assert!(
        !hierarchy(&many(false))
            .expect("consistent")
            .consistency_undetermined
    );
    assert!(matches!(
        hierarchy(&many(true)),
        Err(ReasonError::Inconsistent)
    ));
}

/// `=0` restores the old answer; `=report` runs the decision but changes nothing.
#[test]
fn off_and_report_modes_leave_the_answer_alone() {
    let _g = lock();
    for mode in ["0", "report"] {
        let _f = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", mode);
        for body in MISSED {
            let h = hierarchy(body).expect("the old answer");
            assert!(!h.consistency_undetermined, "mode {mode}: {body}");
        }
    }
}

/// (KB body, whether `consistent` takes it as consistent on a trusted wedge `Sat`).
const TRUST: [(&str, bool); 5] = [
    (
        "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) DisjointClasses(:A :D)\n\
         ObjectPropertyAssertion(:s :i :j)",
        true,
    ),
    (
        "ObjectPropertyAssertion(:r :i :j) ClassAssertion(ObjectAllValuesFrom(:r :A) :i)\n\
         ClassAssertion(:B :j)",
        true,
    ),
    (
        "ClassAssertion(ObjectSomeValuesFrom(:r ObjectUnionOf(:A :B)) :i)\n\
         SubClassOf(:A :C) SubClassOf(:B :C)",
        true,
    ),
    // #344: the wedge's `Sat` is verified on the main tableau, so nothing is trusted.
    (
        "ClassAssertion(DataMinCardinality(2 :p xsd:integer) :i)",
        false,
    ),
    // No individual: the closure decides, no wedge.
    (
        "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B :C)",
        false,
    ),
];

/// The trusted-`Sat` signal means the same on `consistent`, `classify` and
/// `property-hierarchy`: the same KBs raise it, and with the consistency wedge off
/// (decided on the main tableau) none does without `data_case_split_risk`.
#[test]
fn trusted_consistency_matches_consistent_and_classify() {
    let _g = lock();
    for wedge_off in [false, true] {
        let _w = wedge_off.then(|| SetEnvGuard::set("RUSTDL_WEDGE_CONSISTENCY", "0"));
        // #918: no engine splits data values by cases, so this one is trusted either way.
        let cases = "ClassAssertion(DataMaxCardinality(1 :p DataOneOf(\"1\"^^xsd:integer \
             \"2\"^^xsd:integer)) :i) DataPropertyAssertion(:q :i \"1\"^^xsd:integer)";
        let wanted = TRUST.map(|(body, trusted)| (body, trusted && !wedge_off));
        for (body, want) in wanted.into_iter().chain([(cases, true)]) {
            let o = onto(body);
            let (ok, cs) = owl_dl_reasoner::is_consistent_with_stats(&o).expect("consistent");
            assert!(ok, "{body}");
            let cl = owl_dl_reasoner::classify(&o).expect("classify");
            let h = hierarchy(body).expect("property-hierarchy");
            assert!(!h.consistency_undetermined, "{body}");
            assert_eq!(
                (
                    cs.relies_on_trusted_consistency,
                    cl.stats().relies_on_trusted_consistency,
                    h.relies_on_trusted_consistency,
                ),
                (want, want, want),
                "consistent, classify, property-hierarchy on (wedge off: {wedge_off})\n{body}"
            );
        }
    }
}

fn lp3_tbox() -> SetOntology<RcStr> {
    let src = include_str!("../../owl-dl-cli/tests/fixtures/prophier/lp3_tbox.ofn");
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

/// Fable's #735 review, F1: `lp3_tbox` is inconsistent (`HermiT` and Konclude), decided
/// so under the per-query scope `consistent` holds (#674). Since #736 every
/// property-hierarchy function holds that scope itself, so a library caller holds none,
/// and the scope is released after the call.
#[test]
fn lp3_tbox_is_inconsistent_on_every_property_hierarchy_function() {
    let _g = lock();
    // Debug builds can exceed the property deadline. Bound the search by live nodes.
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "0");
    let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(50_000));
    let o = lp3_tbox();
    assert!(matches!(
        classify_property_hierarchies(&o),
        Err(ReasonError::Inconsistent)
    ));
    assert!(matches!(
        classify_object_property_hierarchy(&o),
        Err(ReasonError::Inconsistent)
    ));
    assert!(matches!(
        classify_data_property_hierarchy(&o),
        Err(ReasonError::Inconsistent)
    ));
    assert!(!owl_dl_core::nonsimple::per_query_scope_active());
}

/// #736: with the encoding off, `lp3_tbox`'s main-tableau model rests on a pair block
/// under unencoded role chains (#712): trusted, with the count, on every function.
#[test]
fn an_unencoded_chain_block_is_trusted_and_counted() {
    let _g = lock();
    // Debug builds can exceed the property deadline. Bound the search by live nodes.
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "0");
    let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(50_000));
    let _e = SetEnvGuard::set("RUSTDL_NONSIMPLE_ENCODE", "0");
    // With it the saturation proves the inconsistency, encoding or not.
    let _i = SetEnvGuard::set("RUSTDL_SAT_INVERSE", "0");
    let o = lp3_tbox();
    let h = classify_property_hierarchies(&o).expect("trusted, not decided");
    assert!(h.relies_on_trusted_consistency && !h.consistency_undetermined);
    assert!(h.unencoded_chain_block_sats > 0);
    for side in [
        classify_object_property_hierarchy(&o).unwrap(),
        classify_data_property_hierarchy(&o).unwrap(),
        h.object,
        h.data,
    ] {
        assert!(side.relies_on_trusted_consistency() && !side.consistency_undetermined());
        assert!(side.unencoded_chain_block_sats() > 0);
    }
}

/// #736: `classify_object_property_hierarchy` / `classify_data_property_hierarchy`
/// took the light lazy route, which already erred on `MISSED[0..3]` (an `ABox` union,
/// a `∀`, an object count) but answered, unflagged, on the data count (`MISSED[3]`) and
/// the `TBox`-only clash (W8, `MISSED[4]`). Every case is an error now.
#[test]
fn single_side_functions_error_where_the_guard_missed() {
    let _g = lock();
    for body in MISSED.iter().chain(&CAUGHT) {
        let o = onto(body);
        assert!(
            matches!(
                classify_object_property_hierarchy(&o),
                Err(ReasonError::Inconsistent)
            ),
            "object: {body}"
        );
        assert!(
            matches!(
                classify_data_property_hierarchy(&o),
                Err(ReasonError::Inconsistent)
            ),
            "data: {body}"
        );
    }
}

fn signals(c: &PropertyClassification) -> (bool, bool, u64) {
    (
        c.consistency_undetermined(),
        c.relies_on_trusted_consistency(),
        c.unencoded_chain_block_sats(),
    )
}

/// #736: on consistent KBs (trusted or not) each single-side function gives the pair's
/// side, with the pair's signals.
#[test]
fn single_side_functions_match_the_pair() {
    let _g = lock();
    let bodies = CONSISTENT.iter().chain(TRUST.iter().map(|(b, _)| b));
    for body in bodies {
        let o = onto(body);
        let h = classify_property_hierarchies(&o).expect("consistent");
        let pair = (
            h.consistency_undetermined,
            h.relies_on_trusted_consistency,
            h.unencoded_chain_block_sats,
        );
        let obj = classify_object_property_hierarchy(&o).expect("consistent");
        let data = classify_data_property_hierarchy(&o).expect("consistent");
        for (side, of_pair) in [(&obj, &h.object), (&data, &h.data)] {
            assert_eq!(
                side.direct_subsumptions(),
                of_pair.direct_subsumptions(),
                "{body}"
            );
            assert_eq!(
                side.equivalent_groups(),
                of_pair.equivalent_groups(),
                "{body}"
            );
            assert_eq!(signals(side), pair, "{body}");
            assert_eq!(signals(of_pair), pair, "{body}");
        }
    }
    for (body, trusted) in TRUST {
        let o = onto(body);
        assert_eq!(
            classify_object_property_hierarchy(&o)
                .unwrap()
                .relies_on_trusted_consistency(),
            trusted,
            "{body}"
        );
    }
}

/// #736: a give-up on a single-side function keeps the hierarchy and flags it.
#[test]
fn a_single_side_give_up_is_undetermined_never_an_error() {
    let _g = lock();
    let o = onto(&many(false));
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1");
    let obj = classify_object_property_hierarchy(&o).expect("a give-up is not an error");
    assert!(obj.consistency_undetermined() && !obj.relies_on_trusted_consistency());
    let data = classify_data_property_hierarchy(&o).expect("a give-up is not an error");
    assert!(data.consistency_undetermined());
}

/// Fable's #735 review, F2: the trust flag is reset on every decision, so a trusted
/// answer never leaks into the next one on the same thread.
#[test]
fn a_trusted_answer_does_not_leak_into_the_next() {
    let _g = lock();
    let trusted = TRUST[0].0;
    let first = hierarchy(trusted).expect("consistent");
    assert!(first.relies_on_trusted_consistency, "precondition");
    {
        // The main tableau decides the same KB: a model, not a trusted `Sat`.
        let _w = SetEnvGuard::set("RUSTDL_WEDGE_CONSISTENCY", "0");
        let h = hierarchy(trusted).expect("consistent");
        assert!(
            !h.relies_on_trusted_consistency,
            "the previous decision's flag leaked"
        );
        assert!(!h.consistency_undetermined);
    }
    assert!(
        hierarchy(trusted).unwrap().relies_on_trusted_consistency,
        "precondition"
    );
    // 500 independent unions stall the wedge; the main tableau's `Sat` is not a model,
    // so the decision gives up: never trusted.
    let mut body = String::from("DisjointClasses(:A :D)\n");
    for k in 0..500 {
        let _ = writeln!(
            body,
            "ClassAssertion(ObjectUnionOf(:A :B) :u{k}) ClassAssertion(:D :u{k})"
        );
    }
    let h = hierarchy(&body).expect("a give-up is not an error");
    assert!(
        h.consistency_undetermined,
        "precondition: the decision gave up"
    );
    assert!(
        !h.relies_on_trusted_consistency,
        "the previous decision's flag leaked"
    );
}

/// #736 (Fable's #738 review, F1): with `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY=0` the
/// single-side functions keep 0.6's light lazy check, which errs on an `ABox` union, a
/// `∀` and an object count (`MISSED[0..3]`), so `=0` is never weaker than 0.6.
#[test]
fn the_flag_off_keeps_the_light_check_on_single_side_functions() {
    let _g = lock();
    let _f = SetEnvGuard::set("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "0");
    for body in &MISSED[..3] {
        let o = onto(body);
        assert!(
            matches!(
                classify_object_property_hierarchy(&o),
                Err(ReasonError::Inconsistent)
            ),
            "object: {body}"
        );
        assert!(
            matches!(
                classify_data_property_hierarchy(&o),
                Err(ReasonError::Inconsistent)
            ),
            "data: {body}"
        );
    }
    for body in CONSISTENT {
        let o = onto(body);
        assert!(classify_object_property_hierarchy(&o).is_ok(), "{body}");
        assert!(classify_data_property_hierarchy(&o).is_ok(), "{body}");
    }
}

/// #736 (Fable's #738 review, F2): the functions' own per-query scope nests inside a
/// caller's. Whatever they answer (consistent, trusted, an error), the caller's scope is
/// still held after each call, and none is left behind once the caller's is dropped.
#[test]
fn the_functions_scope_nests_inside_a_callers() {
    use owl_dl_core::nonsimple::{per_query_scope, per_query_scope_active};
    let _g = lock();
    // Debug builds can exceed the property deadline. Bound the search by live nodes.
    let _ms = SetEnvGuard::set("RUSTDL_PROPERTY_CONSISTENCY_MS", "0");
    let _cap = owl_dl_tableau::NodeCapOverride::enter(Some(50_000));
    assert!(!per_query_scope_active());
    let mut kbs: Vec<SetOntology<RcStr>> = CONSISTENT
        .iter()
        .chain(&MISSED)
        .chain(&CAUGHT)
        .chain(TRUST.iter().map(|(b, _)| b))
        .map(|b| onto(b))
        .collect();
    kbs.push(lp3_tbox());
    {
        let _outer = per_query_scope();
        for (k, o) in kbs.iter().enumerate() {
            let _ = classify_property_hierarchies(o);
            assert!(
                per_query_scope_active(),
                "pair ended the caller's scope: kb {k}"
            );
            let _ = classify_object_property_hierarchy(o);
            assert!(
                per_query_scope_active(),
                "object ended the caller's scope: kb {k}"
            );
            let _ = classify_data_property_hierarchy(o);
            assert!(
                per_query_scope_active(),
                "data ended the caller's scope: kb {k}"
            );
        }
        assert!(matches!(
            classify_object_property_hierarchy(kbs.last().unwrap()),
            Err(ReasonError::Inconsistent)
        ));
    }
    assert!(!per_query_scope_active());
    for o in &kbs {
        let _ = classify_object_property_hierarchy(o);
        assert!(!per_query_scope_active(), "a call left the scope behind");
    }
}
