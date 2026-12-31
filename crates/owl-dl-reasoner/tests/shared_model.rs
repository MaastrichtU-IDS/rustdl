//! `RUSTDL_SHARED_MODEL` (on by default; `src/shared_model.rs`): non-subsumptions from one checked model.
//!
//! Every case compares the classification with and without the flag, and pins which part of
//! the wiring decided it: a certified class must skip its search, and an open pair, an empty
//! class or an uncertified class must still get the usual one.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fmt::Write;
use std::io::Cursor;
use std::sync::Mutex;
use std::time::Duration;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    Classification, SharedModelStats, classify_top_down_with_timeout, classify_with_budget,
};

static ENV: Mutex<()> = Mutex::new(());

/// Keeps every case off the saturation fast path.
const COMMON: &str = "SubClassOf(:N ObjectUnionOf(:N1 :N2))\n";

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/x>\n{body}\n)\n"
    );
    let mut reader = Cursor::new(src);
    let (onto, _) = read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

#[allow(unsafe_code)]
fn with_env<R>(vars: &[(&str, &str)], run: impl FnOnce() -> R) -> R {
    let _lock = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: every environment access of this test binary happens under `ENV`.
    vars.iter()
        .for_each(|(k, v)| unsafe { std::env::set_var(k, v) });
    let out = run();
    // SAFETY: as above.
    vars.iter()
        .for_each(|(k, _)| unsafe { std::env::remove_var(k) });
    out
}

const ON: (&str, &str) = ("RUSTDL_SHARED_MODEL", "1");
const OFF: (&str, &str) = ("RUSTDL_SHARED_MODEL", "0");

fn classify(body: &str, vars: &[(&str, &str)]) -> Classification {
    let onto = parse(&format!("{COMMON}{body}"));
    with_env(vars, || {
        classify_top_down_with_timeout(&onto, Duration::from_secs(10)).expect("classify")
    })
}

/// Everything the hierarchy says, as text.
fn content(c: &Classification) -> BTreeSet<String> {
    let name = |iri: &str| iri.trim_start_matches("http://t/").to_owned();
    let mut out = BTreeSet::new();
    for a in c.unsatisfiable_classes() {
        out.insert(format!("{} is empty", name(a)));
    }
    for a in c.classes() {
        for b in c.classes() {
            if a != b && c.is_subclass(a, b) {
                out.insert(format!("{} below {}", name(a), name(b)));
            }
        }
    }
    out
}

fn model(c: &Classification) -> SharedModelStats {
    c.stats().shared_model.clone().expect("the flag is on")
}

/// Both runs, without the contexts of the saturation (`RUSTDL_SAT_INVERSE`), which would find
/// some of the empty classes first. Equal in content; `facts` must be among it.
fn both(body: &str, facts: &[&str]) -> Classification {
    let plain = ("RUSTDL_SAT_INVERSE", "0");
    let (off, on) = (classify(body, &[plain, OFF]), classify(body, &[plain, ON]));
    assert_eq!(off.stats().shared_model, None);
    assert_eq!(
        off.stats().shared_model_pruned + off.stats().shared_model_sat_hits,
        0
    );
    assert_eq!(content(&on), content(&off), "{body}");
    for fact in facts {
        assert!(content(&on).contains(*fact), "{fact}\n{:?}", content(&on));
    }
    assert_eq!(on.stats().timed_out_pairs, 0);
    // `:N` is outside the fragment, so no certificate may claim completeness.
    assert!(!on.stats().completeness_guaranteed());
    on
}

#[test]
fn it_is_on_by_default() {
    let c = classify("SubClassOf(:A :B)", &[]);
    assert_eq!(model(&c).certified, c.classes().len());
}

/// The time limit of the construction itself. What it has no time for is searched, so nothing
/// is cut.
#[test]
fn a_construction_that_takes_too_long_leaves_the_answer() {
    let mut body = String::from("SubClassOf(:X0 ObjectUnionOf(:N1 :N2))");
    for i in 0..400 {
        let _ = writeln!(body, "SubClassOf(:X{} :X{i})", i + 1);
    }
    let onto = parse(&format!("{COMMON}{body}"));
    let run =
        |vars: &[(&str, &str)]| with_env(vars, || classify_with_budget(&onto, None, None).unwrap());
    let (cut, off) = (run(&[("RUSTDL_SHARED_MODEL_MAX_MS", "1")]), run(&[OFF]));
    let why = model(&cut).not_used.unwrap();
    assert!(why.contains("the deadline passed"), "{why}");
    assert_eq!(cut.stats().timed_out_pairs, 0);
    let row = |c: &Classification, a: &str| -> Vec<bool> {
        let sup = |b: &String| c.is_subclass(&format!("http://t/{a}"), b);
        c.classes().iter().map(sup).collect()
    };
    for a in ["X400", "X0", "N"] {
        assert_eq!(row(&cut, a), row(&off, a), "{a}");
    }
}

#[test]
fn certified_classes_need_no_search() {
    let on = both(
        "SubClassOf(:A :B) SubClassOf(:B ObjectSomeValuesFrom(:r :C)) SubClassOf(:D :B)",
        &["A below B"],
    );
    let stats = on.stats();
    let n = on.classes().len();
    assert_eq!(model(&on).certified, n);
    assert_eq!((model(&on).open_pairs, model(&on).not_used), (0, None));
    assert_eq!(stats.shared_model_sat_hits, n);
    assert!(stats.shared_model_pruned > 0);
    // Nothing is trusted, and nothing left to test.
    assert_eq!(stats.trusted_sat_refutations(), 0);
    assert_eq!(stats.label_cache_misses + stats.label_cache_pass_through, 0);
    assert_eq!(stats.tableau_unsat_calls, 0);
}

/// `:A` and `:Q` are below `:Up`, `:Def`, `:P` by cases, which saturation does not see.
const BY_CASES: &str = "
    SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:A :G) SubClassOf(:A ObjectUnionOf(:M :N))
    SubClassOf(ObjectIntersectionOf(:B :G) :Up) SubClassOf(ObjectIntersectionOf(:C :M) :Up)
    SubClassOf(ObjectIntersectionOf(:C :N) :Up)
    EquivalentClasses(:Def ObjectSomeValuesFrom(:r :D))
    SubClassOf(ObjectIntersectionOf(:B :G) ObjectSomeValuesFrom(:r :D))
    SubClassOf(ObjectIntersectionOf(:C :M) ObjectSomeValuesFrom(:r :D))
    SubClassOf(ObjectIntersectionOf(:C :N) ObjectSomeValuesFrom(:r :D))
    SubClassOf(:Q ObjectUnionOf(:B :C)) SubClassOf(:Q :G) SubClassOf(:Q ObjectUnionOf(:M :N)) SubClassOf(:P :Q)
    SubClassOf(ObjectIntersectionOf(:B :G) :P) SubClassOf(ObjectIntersectionOf(:C :M) :P)
    SubClassOf(ObjectIntersectionOf(:C :N) :P)
";

/// The checker and conversion number the classes differently: names connect them, not
/// positions.
#[test]
fn certificates_go_by_name() {
    const SORT: (&str, &str) = ("RUSTDL_CONVERT_HASH_SORT", "1");
    let (off, on) = (
        classify(BY_CASES, &[SORT, OFF]),
        classify(BY_CASES, &[SORT, ON]),
    );
    assert_eq!(content(&on), content(&off));
    assert_eq!(content(&on), content(&classify(BY_CASES, &[OFF])));
    assert_eq!(model(&on).certified, on.classes().len());
}

#[test]
fn open_pairs_are_tested() {
    let facts = [
        "A below Up",
        "A below Def",
        "P below Q",
        "Q below P",
        "A below Q",
    ];
    let on = both(BY_CASES, &facts);
    let stats = on.stats();
    assert_eq!(model(&on).certified, on.classes().len());
    assert!(model(&on).open_pairs >= 5);
    assert!(stats.label_cache_pass_through > 0);
    assert_eq!(stats.label_cache_pruned, 0, "no wedge model was asked");
}

#[test]
fn an_open_pair_is_no_subsumption() {
    // The two orders of choices take `:B`, `:D` and `:C`, `:E`; no model has a mixed pair.
    let on = both(
        "SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:A ObjectUnionOf(:D :E))
         SubClassOf(ObjectIntersectionOf(:B :D) :Up)
         SubClassOf(ObjectIntersectionOf(:C :E) :Up)",
        &[],
    );
    assert_eq!(model(&on).open_pairs, 1);
    assert!(!content(&on).contains("A below Up"));
}

#[test]
fn empty_classes_are_found() {
    let on = both(
        "SubClassOf(:X ObjectUnionOf(:A :B)) SubClassOf(:X :G) DisjointClasses(:A :G)
         SubClassOf(:B ObjectAllValuesFrom(:r :Z)) DisjointClasses(:Z :H)
         SubClassOf(:G ObjectSomeValuesFrom(:r :H)) SubClassOf(:Y :X)
         SubClassOf(:U ObjectSomeValuesFrom(:s :X))",
        &["X is empty", "Y is empty", "U is empty"],
    );
    let certified = model(&on).certified;
    assert!(certified > 0 && certified <= on.classes().len() - 3);
    assert_eq!(on.stats().shared_model_sat_hits, certified);
}

#[test]
fn an_abox_is_part_of_the_model() {
    let on = both(
        "ClassAssertion(:A :i) ObjectPropertyAssertion(:r :i :j) SubClassOf(:A :B)
         SubClassOf(:B ObjectAllValuesFrom(:r ObjectUnionOf(:C :D)))
         SubClassOf(:C :E) SubClassOf(:D :E)",
        &["A below B"],
    );
    assert_eq!(model(&on).certified, on.classes().len());
}

#[test]
fn an_inconsistent_ontology_certifies_nothing() {
    // Found by saturation, and only by cases.
    for body in [
        "ClassAssertion(:A :i) SubClassOf(:A :B) DisjointClasses(:A :B)",
        "ClassAssertion(:A :i) SubClassOf(:A ObjectUnionOf(:B :C))
         ClassAssertion(ObjectComplementOf(:B) :i) ClassAssertion(ObjectComplementOf(:C) :i)",
    ] {
        let on = both(body, &["N is empty", "A is empty"]);
        assert!(on.stats().inconsistent);
        assert_eq!(model(&on).certified, 0);
        assert!(model(&on).not_used.is_some());
        assert_eq!(on.stats().shared_model_sat_hits, 0);
    }
}

#[test]
fn a_refused_ontology_is_classified_as_before() {
    for (body, why) in [
        ("SubClassOf(:A :B) SameIndividual(:i :j)", "refused"),
        (
            "SubClassOf(:A DataSomeValuesFrom(:d xsd:integer)) SubClassOf(:A :B)",
            "refused",
        ),
    ] {
        let on = both(body, &["A below B"]);
        let not_used = model(&on).not_used.unwrap();
        assert!(not_used.starts_with(why), "{not_used}");
        assert_eq!(on.stats().shared_model_pruned, 0);
        assert!(on.stats().trusted_sat_refutations() > 0, "the usual path");
    }
}

#[test]
fn a_rule_is_checked_although_conversion_drops_it() {
    let rule = "DLSafeRule(Body(ClassAtom(:A Variable(<urn:swrl:var#x>)))
                Head(ClassAtom(:B Variable(<urn:swrl:var#x>))))";
    let on = both(
        &format!("{rule} SubClassOf(:A :C) ClassAssertion(:B :i)"),
        &[],
    );
    assert_eq!(model(&on).certified, on.classes().len());
}

/// `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` verifies what is trusted; the model is not.
#[test]
fn refuted_pairs_are_not_verified() {
    let verify = ("RUSTDL_CLASSIFY_VERIFY_REFUTATIONS", "1");
    let off = classify(BY_CASES, &[verify, OFF]);
    assert!(off.stats().label_cache_prunes_verified > 0);
    let on = classify(BY_CASES, &[verify, ON]);
    assert_eq!(content(&on), content(&off));
    assert_eq!(model(&on).certified, on.classes().len());
    assert_eq!(on.stats().label_cache_prunes_verified, 0);
    assert_eq!(on.stats().tableau_unsat_calls, 0);
    // The sweep without its index counts pair by pair, with the same result.
    let indexed = classify(BY_CASES, &[ON]);
    let pruned = |c: &Classification| c.stats().shared_model_pruned;
    assert_eq!(pruned(&on), pruned(&indexed));
}

/// Classes that count carry a verification of a wedge `Sat`; the checker counts itself.
#[test]
fn counting_classes_are_not_probed_again() {
    let on = both(
        "SubClassOf(:A ObjectMinCardinality(2 :r ObjectIntersectionOf(:B :C)))
         SubClassOf(:A ObjectMaxCardinality(3 :r ObjectIntersectionOf(:B :C)))",
        &[],
    );
    assert_eq!(model(&on).certified, on.classes().len());
    assert_eq!(on.stats().tableau_unsat_calls, 0);
}

#[test]
fn both_tiers_of_complex_disjointness_use_the_model() {
    let on = both(
        "DisjointClasses(ObjectUnionOf(:A ObjectAllValuesFrom(:r :B)) ObjectUnionOf(:C :D))
         SubClassOf(:C :E)",
        &["C below E"],
    );
    assert!(model(&on).certified > 0);
    assert!(on.stats().shared_model_pruned > 0);
}

#[test]
fn a_deadline_stops_the_construction_visibly() {
    let onto = parse(&format!("{COMMON}SubClassOf(:A :B)"));
    let on = with_env(&[ON], || {
        classify_with_budget(&onto, None, Some(Duration::ZERO)).expect("classify")
    });
    let why = model(&on).not_used.unwrap();
    assert!(why.contains("the deadline passed"), "{why}");
    assert_eq!(on.stats().shared_model_sat_hits, 0);
    assert!(content(&on).contains("A below B"));
}

/// The cost guard: nothing to gain where few classes need a search.
#[test]
fn the_model_is_not_built_for_few_searches() {
    let mut body = String::new();
    for i in 0..4_000 {
        let _ = writeln!(body, "ClassAssertion(:A :i{i})");
    }
    let on = both(&body, &[]);
    let why = model(&on).not_used;
    assert_eq!(why.as_deref(), Some("too few classes need a search"));
    // Classes that saturation finds empty need none.
    let mut body = String::new();
    for i in 0..200 {
        let _ = writeln!(body, "SubClassOf(:X{i} owl:Nothing) SubClassOf(:X{i} :A)");
    }
    assert_eq!(model(&both(&body, &[])).not_used, why);
    // Nor on the saturation fast path.
    let onto = parse("SubClassOf(:A :B)");
    let on = with_env(&[ON], || {
        classify_top_down_with_timeout(&onto, Duration::from_secs(10)).expect("classify")
    });
    assert_eq!(
        model(&on).not_used.as_deref(),
        Some("no class needed a search")
    );
    assert!(on.stats().completeness_guaranteed());
}

#[test]
fn clash_candidates_are_proved_empty() {
    let on = both(
        "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :C)
         SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C))",
        &["A is empty"],
    );
    let model = model(&on);
    assert_eq!((model.proved_empty, model.clash_candidates), (1, 0));
    assert_eq!(on.unsatisfiable_classes().len(), 1);
}
