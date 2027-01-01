//! SOUNDNESS regression: a report position must never be confused with an
//! `owl_dl_core::ClassId`.
//!
//! `classify()` reports only *user* classes — the synthetic `DKey(range)`
//! filler classes minted by the integer-facet data lowering are excluded.
//! That exclusion used to be a `.filter()` applied AFTER enumerating
//! `0..num_classes()`, so report position `i` stopped being `ClassId::new(i)`
//! as soon as a `DKey` id was dropped from below it, and every reported class
//! above that `DKey` read its subsumption row off a NEIGHBOUR — producing
//! false positives in the public API.
//!
//! Why the curated corpus never caught it: `convert_ontology` sorts components
//! before lowering, and every `DeclareClass` sorts before every axiom, so in a
//! fully-`Declaration`-ed ontology all named classes are interned before any
//! axiom can mint a `DKey`. `bench-corpus/mie.ofn` declares all 84 of its
//! classes, so its 17 `DKey`s land at ids 84..=100 — above everything, where
//! the aliasing is invisible. The fixtures below instead reference classes
//! that are NOT declared, so they are interned *after* a `DKey`.
//!
//! `bench-corpus/pizza.ofn` DOES have the hazardous layout (five user classes
//! above its first `DKey`), but every one of them is hierarchy-isolated, so it
//! shows no observable difference either way — see
//! `inert_declarations_do_not_change_the_hierarchy_pizza`. No tracked corpus
//! file can currently fail on this bug class; the hand-built fixtures are the
//! real net.
//!
//! Run: `cargo test -p owl-dl-reasoner --test dkey_id_aliasing`.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::{Build, DeclareClass, MutableOntology, RcStr};
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

const PFX: &str = r"Prefix(:=<http://t/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
";

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!("{PFX}Ontology(<http://t/x>\n{body}\n)\n");
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

/// A `DKey` is minted while lowering the FIRST axiom (its `sup` is the
/// earliest-sorting `ClassExpression::Class`, and `SubClassOf` derives `Ord`
/// over `(sup, sub)`), so it takes class id 0. `Zzz`/`Yy`/`Uu` are undeclared
/// and get ids 1.. — every one of them above the `DKey`.
///
/// Ground truth: `Uu ⊑ Zzz ⊑ Yy` and nothing else.
const EL_BODY: &str = r"
SubClassOf(ObjectSomeValuesFrom(:op DataSomeValuesFrom(:dp xsd:integer)) :Aaa)
SubClassOf(:Zzz :Yy)
SubClassOf(:Uu :Zzz)
";

/// Same shape, but a disjointness axiom drags the input out of the EL /
/// saturator-complete fragment so the tier walk + tableau path runs instead of
/// the pure-EL fast path. Keeps the `DKey`-below-user-classes hazard.
const HYBRID_BODY: &str = r"
SubClassOf(ObjectSomeValuesFrom(:op DataSomeValuesFrom(:dp xsd:integer)) :Aaa)
SubClassOf(:Zzz ObjectUnionOf(:Yy :Ww))
SubClassOf(:Uu :Zzz)
SubClassOf(:Yy :Ww)
DisjointClasses(:Uu :Ppp)
";

/// Same `DKey`-at-id-0 shape, plus an **unsatisfiable** class.
///
/// This is the fixture the first round of this file was missing, and the gap
/// let a live false positive survive the fix: `classify_pure_el`'s Pass 1 read
/// `Subsumers::unsatisfiable_bitset()` — which is `ClassId`-indexed ("bit `i`
/// set iff `class_i ⊑ ⊥`") — with a REPORT POSITION. A satisfiable class
/// inherited its neighbour's `⊥` flag, its row was elided, and
/// `Classification::entails` then supplied `⊥ ⊑ *` for it, so EVERY pair
/// involving it became a false positive and `unsatisfiable_classes()` named
/// the wrong class.
///
/// Ground truth: `Aaa ⊑ ⊥` (and only `Aaa`), `Ccc ⊑ Ddd ⊑ Eee`.
const UNSAT_BODY: &str = r"
SubClassOf(ObjectSomeValuesFrom(:op DataSomeValuesFrom(:dp xsd:integer)) :Aaa)
SubClassOf(:Aaa owl:Nothing)
SubClassOf(:Ccc :Ddd)
SubClassOf(:Ddd :Eee)
";

/// The `probe_says_inconsistent` fixture — a THIRD conflation shape, found while
/// rebasing this fix onto `main` (2026-08-21).
///
/// `classify`'s gated consistency probe (`RUSTDL_CLASSIFY_CONSISTENCY_PROBE`,
/// **default ON**) walks the asserted `ClassAssertion`s and asks whether the
/// asserted class is one classify already proved unsatisfiable. It asked with a
/// raw `ClassId` against `unsatisfiable_idxs`, which is REPORT-indexed. On a
/// `DKey`-below-a-user-class layout the two disagree, a satisfiable class
/// inherits a stranger's `⊥`, and the probe answers "the KB is inconsistent" —
/// which returns `classify_inconsistent`, i.e. EVERY class unsatisfiable and
/// therefore (via the `entails` short-circuit) EVERY pair a false positive.
///
/// The layout this fixture pins, and why each line is load-bearing:
///
/// | id | report pos | class |
/// |----|-----------|-------|
/// | 0  | —         | `DKey` (minted by the first axiom) |
/// | 1  | 0         | `Aaa` |
/// | 2  | 1         | `Ccc` |
/// | 3  | 2         | **`Fff`** — satisfiable, and the ASSERTED class |
/// | 4  | 3         | **`Eee`** — the only unsatisfiable class |
/// | 5  | 4         | `Bbb` |
/// | 6  | 5         | `Ddd` |
///
/// `Fff`'s `ClassId` is 3 and `Eee`'s REPORT POSITION is 3, so the misread hits.
/// The `ObjectUnionOf` keeps the ontology off the pure-EL fast path (the probe
/// runs only on the hybrid path); `Eee ⊑ ⊥` satisfies the probe's admission gate
/// (it declines outright on an empty unsat set); and the `ClassAssertion` is what
/// the misread loop iterates.
///
/// Ground truth: the KB is CONSISTENT and `Eee` is the ONLY unsatisfiable class.
const CONSISTENCY_PROBE_BODY: &str = r"
SubClassOf(ObjectSomeValuesFrom(:op DataSomeValuesFrom(:dp xsd:integer)) :Aaa)
SubClassOf(:Bbb ObjectUnionOf(:Ccc :Ddd))
SubClassOf(:Eee owl:Nothing)
SubClassOf(:Ccc :Fff)
ClassAssertion(:Fff :ind)
";

/// Add `Declaration(Class(C))` for every class the ontology already mentions.
///
/// Semantically inert (OWL 2 treats a used class as declared), but it moves
/// every named class BELOW every `DKey` in the id space — every `DeclareClass`
/// component sorts before every axiom — i.e. into the configuration where the
/// aliasing is invisible. Generated from the lowered vocabulary rather than
/// hand-listed so this works on a real corpus file too.
fn with_all_classes_declared(onto: &SetOntology<RcStr>) -> SetOntology<RcStr> {
    let internal = owl_dl_core::convert::convert_ontology(onto).expect("convert");
    let build: Build<RcStr> = Build::new();
    let mut out = onto.clone();
    for i in 0..internal.vocabulary.num_classes() {
        let iri = internal
            .vocabulary
            .class_iri(owl_dl_core::ClassId::new(u32::try_from(i).unwrap()));
        if iri.starts_with(owl_dl_core::DKEY_IRI_PREFIX) {
            continue;
        }
        out.insert(DeclareClass(build.class(iri)));
    }
    out
}

/// Load a tracked `bench-corpus/` fixture.
fn corpus(name: &str) -> SetOntology<RcStr> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../bench-corpus")
        .join(name);
    let src = std::fs::read_to_string(&path).expect("read corpus fixture");
    let mut reader = Cursor::new(src);
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse corpus fixture");
    onto
}

/// `true` iff some `DKey` id sits BELOW some user-class id — the configuration
/// in which a report position stops equalling its `ClassId`.
///
/// NOTE the predicate: `first_dkey < last_user`, NOT `last_dkey < last_user`.
/// Round 1 of this file used the latter, which is wrong — a run of `DKey`s that
/// *straddles* the top of the user range (pizza: first `DKey` at 87, last user
/// class at 95, last `DKey` at 103) is hazardous but reports `false` under it.
fn dkey_sits_below_a_user_class(onto: &SetOntology<RcStr>) -> bool {
    let internal = owl_dl_core::convert::convert_ontology(onto).expect("convert");
    let iris: Vec<String> = (0..internal.vocabulary.num_classes())
        .map(|i| {
            internal
                .vocabulary
                .class_iri(owl_dl_core::ClassId::new(u32::try_from(i).unwrap()))
                .to_string()
        })
        .collect();
    let is_dkey = |s: &String| s.starts_with(owl_dl_core::DKEY_IRI_PREFIX);
    match (
        iris.iter().position(is_dkey),
        iris.iter().rposition(|s| !is_dkey(s)),
    ) {
        (Some(first_dkey), Some(last_user)) => first_dkey < last_user,
        _ => false,
    }
}

/// NON-VACUITY GUARD for [`CONSISTENCY_PROBE_BODY`], kept separate from the
/// oracle below so a layout drift is reported as a layout failure rather than as
/// a soundness pass. If interning order ever changes, the oracle would still be
/// GREEN while testing nothing — this is what fails instead.
#[test]
fn consistency_probe_fixture_really_aliases_the_asserted_class() {
    let onto = parse(CONSISTENCY_PROBE_BODY);
    let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
    let mut report_pos_of = std::collections::HashMap::new();
    let mut id_of = std::collections::HashMap::new();
    let mut pos = 0usize;
    for i in 0..internal.vocabulary.num_classes() {
        let iri = internal
            .vocabulary
            .class_iri(owl_dl_core::ClassId::new(u32::try_from(i).unwrap()))
            .to_string();
        if iri.starts_with(owl_dl_core::DKEY_IRI_PREFIX) {
            continue;
        }
        id_of.insert(iri.clone(), i);
        report_pos_of.insert(iri, pos);
        pos += 1;
    }
    let asserted_id = id_of["http://t/Fff"];
    let unsat_pos = report_pos_of["http://t/Eee"];
    assert_ne!(
        "http://t/Fff", "http://t/Eee",
        "the aliased pair must be two DIFFERENT classes"
    );
    assert_eq!(
        asserted_id, unsat_pos,
        "fixture no longer aliases: the asserted class `Fff` has ClassId \
         {asserted_id} and the unsatisfiable class `Eee` has report position \
         {unsat_pos}. They must COINCIDE for the consistency probe's misread to \
         be observable — see CONSISTENCY_PROBE_BODY for the required layout."
    );
    assert!(
        dkey_sits_below_a_user_class(&onto),
        "fixture puts every DKey above every user class, so report position and \
         ClassId agree and the hazard cannot fire"
    );
}

/// SOUNDNESS ORACLE: the gated consistency probe must not turn one aliased bit
/// into "the whole KB is inconsistent".
///
/// Before the fix this returned all SIX classes as unsatisfiable on both hybrid
/// entry points — and an unsatisfiable class subsumes everything, so that is
/// every pair in the ontology reported as an entailment that does not hold.
#[test]
fn consistency_probe_does_not_invent_an_inconsistency() {
    let onto = parse(CONSISTENCY_PROBE_BODY);
    let expected = vec!["http://t/Eee"];
    let variants: Vec<(&str, owl_dl_reasoner::Classification)> = vec![
        (
            "classify",
            owl_dl_reasoner::classify(&onto).expect("classify"),
        ),
        (
            "classify_n2",
            owl_dl_reasoner::classify_n2(&onto).expect("classify_n2"),
        ),
        (
            "classify_top_down",
            owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(5))
                .expect("classify_top_down"),
        ),
    ];
    for (name, cls) in &variants {
        let mut unsat = cls.unsatisfiable_classes();
        unsat.sort_unstable();
        assert_eq!(
            unsat, expected,
            "[{name}] the consistency probe read the report-indexed unsat set \
             with a raw ClassId and declared the KB inconsistent, so every class \
             is now ⊥ and every pair is a false positive"
        );
        assert!(
            !cls.stats().inconsistent,
            "[{name}] KB reported inconsistent; it is consistent (only `Eee` is ⊥)"
        );
        assert!(
            !cls.is_subclass("http://t/Aaa", "http://t/Ddd"),
            "[{name}] false positive Aaa ⊑ Ddd — no such entailment holds"
        );
    }
}

/// The whole point of the fixtures: they must actually place a `DKey` BELOW at
/// least one reported class. If a future change to `convert_ontology`'s
/// component ordering pushes every `DKey` to the top of the id space again,
/// the oracles below would still pass — but they would be VACUOUS. This test
/// is the non-vacuity guard, and it is what to look at first if the oracles
/// ever go green for a suspicious reason.
#[test]
fn fixtures_really_put_a_dkey_below_a_user_class() {
    for (name, body) in [
        ("EL", EL_BODY),
        ("hybrid", HYBRID_BODY),
        ("unsat", UNSAT_BODY),
    ] {
        let onto = parse(body);
        assert!(
            dkey_sits_below_a_user_class(&onto),
            "{name} fixture puts every DKey ABOVE every user class, so report \
             position == ClassId and the aliasing oracles below are VACUOUS"
        );
    }
}

/// The corpus counterpart. `bench-corpus/pizza.ofn` exhibits the hazard in its
/// id layout (first `DKey` at id 87, five user classes interned above it, last
/// user class at 95); `mie.ofn` does not (all 84 classes declared, so all 17
/// `DKey`s land at ids 84..=100, above everything).
///
/// Neither can currently FAIL on this bug class — see
/// `inert_declarations_do_not_change_the_hierarchy_pizza` for why pizza's
/// hazard is inert. This test pins the two structural facts so that a future
/// change to either file, or to `convert_ontology`'s ordering, is visible
/// rather than silent.
#[test]
fn pizza_corpus_exhibits_the_hazard_and_mie_does_not() {
    assert!(
        dkey_sits_below_a_user_class(&corpus("pizza.ofn")),
        "pizza.ofn no longer interns a user class above a DKey — the corpus \
         oracle `inert_declarations_do_not_change_the_hierarchy_pizza` is now \
         VACUOUS and needs a new corpus fixture"
    );
    assert!(
        !dkey_sits_below_a_user_class(&corpus("mie.ofn")),
        "mie.ofn now exhibits the hazard — it is worth promoting back to a \
         reproducer (round 1 verified it did NOT, contradicting the original \
         finding)"
    );
}

/// Oracle 1 — `classify()` must agree with `is_subclass_of()`.
///
/// `is_subclass_of` resolves both IRIs to `ClassId`s itself and never goes
/// through the report projection, so a disagreement is the projection lying.
/// Both directions are checked: a `classify`-yes / direct-no is a FALSE
/// POSITIVE (unacceptable), a `classify`-no / direct-yes is a MISSED
/// subsumption.
fn assert_classify_agrees_with_direct_query(
    label: &str,
    onto: &SetOntology<RcStr>,
    cls: &owl_dl_reasoner::Classification,
    check_missed: bool,
) {
    // `check_missed == false` also means "only probe the pairs classify reported"
    // — on a real ontology the full n² of fresh `is_subclass_of` calls is
    // minutes of tableau work, and the FP direction only needs the positives.
    let names: Vec<String> = cls.classes().iter().map(|s| (*s).clone()).collect();
    let mut fps: Vec<(String, String)> = Vec::new();
    let mut missed: Vec<(String, String)> = Vec::new();
    for sub in &names {
        for sup in &names {
            if sub == sup {
                continue;
            }
            let reported = cls.is_subclass(sub, sup);
            if !reported && !check_missed {
                continue;
            }
            let direct = owl_dl_reasoner::is_subclass_of(onto, sub, sup).expect("is_subclass_of");
            if reported && !direct {
                fps.push((sub.clone(), sup.clone()));
            } else if direct && !reported {
                missed.push((sub.clone(), sup.clone()));
            }
        }
    }
    assert!(
        fps.is_empty(),
        "[{label}] classify() reported subsumptions that is_subclass_of() denies \
         — FALSE POSITIVES: {fps:#?}"
    );
    if check_missed {
        assert!(
            missed.is_empty(),
            "[{label}] classify() lost subsumptions is_subclass_of() confirms \
             — MISSED: {missed:#?}"
        );
    }
}

#[test]
fn classify_agrees_with_direct_query_on_el_fixture() {
    let onto = parse(EL_BODY);
    let cls = owl_dl_reasoner::classify(&onto).expect("classify");
    assert_classify_agrees_with_direct_query("classify/EL", &onto, &cls, true);
}

#[test]
fn classify_agrees_with_direct_query_on_hybrid_fixture() {
    let onto = parse(HYBRID_BODY);
    let cls = owl_dl_reasoner::classify(&onto).expect("classify");
    assert_classify_agrees_with_direct_query("classify/hybrid", &onto, &cls, true);
}

#[test]
fn classify_agrees_with_direct_query_on_unsat_fixture() {
    let onto = parse(UNSAT_BODY);
    let cls = owl_dl_reasoner::classify(&onto).expect("classify");
    assert_classify_agrees_with_direct_query("classify/unsat", &onto, &cls, true);
}

/// The naive `n²` pair sweep has its own copy of the report-index → `ClassId`
/// mapping, so it needs its own cross-check.
#[test]
fn classify_n2_agrees_with_direct_query() {
    for (label, body) in [
        ("n2/EL", EL_BODY),
        ("n2/hybrid", HYBRID_BODY),
        ("n2/unsat", UNSAT_BODY),
    ] {
        let onto = parse(body);
        let cls = owl_dl_reasoner::classify_n2(&onto).expect("classify_n2");
        assert_classify_agrees_with_direct_query(label, &onto, &cls, true);
    }
}

/// The saturation-only path is a documented sound UNDER-approximation, so only
/// the false-positive direction is asserted.
#[test]
fn classify_saturation_only_has_no_false_positives() {
    for (label, body) in [
        ("sat/EL", EL_BODY),
        ("sat/hybrid", HYBRID_BODY),
        ("sat/unsat", UNSAT_BODY),
    ] {
        let onto = parse(body);
        let cls =
            owl_dl_reasoner::classify_saturation_only(&onto).expect("classify_saturation_only");
        assert_classify_agrees_with_direct_query(label, &onto, &cls, false);
    }
}

#[test]
fn classify_top_down_agrees_with_direct_query() {
    for (label, body) in [
        ("td/EL", EL_BODY),
        ("td/hybrid", HYBRID_BODY),
        ("td/unsat", UNSAT_BODY),
    ] {
        let onto = parse(body);
        let cls = owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(5))
            .expect("classify_top_down");
        assert_classify_agrees_with_direct_query(label, &onto, &cls, true);
    }
}

fn classify_for_comparison(
    onto: &SetOntology<RcStr>,
) -> Result<owl_dl_reasoner::Classification, owl_dl_reasoner::ReasonError> {
    // Even classify() with no pair deadline caps the defined-superclass sweep at 200 ms.
    owl_dl_reasoner::classify_with_timeout(onto, Duration::from_secs(10))
}

/// Oracle 2 — the INERT-DECLARATION property, and the one that generalises.
///
/// `Declaration(Class(:C))` for a `C` the ontology already mentions entails
/// NOTHING: OWL 2 treats a used-but-undeclared class as declared, so the two
/// ontologies have identical models. A correct classifier must therefore
/// report the identical hierarchy. Adding the declarations *does* change
/// `ClassId` assignment though — `DeclareClass` sorts before every axiom, so
/// the declared classes are interned first and every `DKey` moves above them,
/// which is exactly the configuration where the aliasing is invisible. So
/// under the bug the declared variant is CORRECT and the undeclared one is
/// BROKEN, and the two hierarchies differ.
///
/// This is the strongest oracle in the file: it needs no ground truth, no
/// second reasoner, and it generalises to any future id-assignment-sensitive
/// defect. It is also cheap enough to run on a real corpus file, which the
/// `is_subclass_of` cross-check is NOT (its n² of fresh tableau probes is
/// minutes of work on pizza).
///
/// `classifier` is a parameter so the same property can be pinned on whichever
/// entry point is actually runnable in the profile CI uses — see
/// `inert_declarations_do_not_change_the_hierarchy_pizza_saturation_only`.
fn assert_inert_declarations_are_inert(
    label: &str,
    bare: &SetOntology<RcStr>,
    classifier: fn(
        &SetOntology<RcStr>,
    ) -> Result<owl_dl_reasoner::Classification, owl_dl_reasoner::ReasonError>,
) {
    let declared = with_all_classes_declared(bare);

    let bare_cls = classifier(bare).expect("classify bare");
    let declared_cls = classifier(&declared).expect("classify declared");

    // Same predicate as classify --json's incomplete. completeness_guaranteed()
    // also depends on the fragment and would reject a finished pizza run.
    for (arm, cls) in [("bare", &bare_cls), ("declared", &declared_cls)] {
        let cuts = cls.stats().timed_out_pairs;
        assert_eq!(
            cuts,
            0,
            "[{label}/{arm}] budget-truncated, not an aliasing defect: {cuts} cut(s), first undecided pair {:?}",
            cls.undecided_pairs().first()
        );
    }

    let mut bare_names: Vec<String> = bare_cls.classes().iter().map(|s| (*s).clone()).collect();
    let mut declared_names: Vec<String> = declared_cls
        .classes()
        .iter()
        .map(|s| (*s).clone())
        .collect();
    bare_names.sort();
    declared_names.sort();
    assert_eq!(
        bare_names, declared_names,
        "[{label}] inert declarations changed the reported CLASS SET"
    );

    let mut bare_unsat = bare_cls.unsatisfiable_classes();
    let mut declared_unsat = declared_cls.unsatisfiable_classes();
    bare_unsat.sort_unstable();
    declared_unsat.sort_unstable();
    assert_eq!(
        bare_unsat, declared_unsat,
        "[{label}] inert declarations changed the UNSATISFIABLE set"
    );

    let mut differences: Vec<String> = Vec::new();
    for sub in &bare_names {
        for sup in &bare_names {
            let before = bare_cls.is_subclass(sub, sup);
            let after = declared_cls.is_subclass(sub, sup);
            if before != after {
                differences.push(format!(
                    "{sub} <= {sup}: without declarations = {before}, with = {after}"
                ));
            }
        }
    }
    assert!(
        differences.is_empty(),
        "[{label}] adding Declaration(Class(..)) axioms that entail NOTHING changed \
         the reported hierarchy — impossible for a correct classifier ({} pair(s), \
         first 40 shown):\n{}",
        differences.len(),
        differences
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

// Two equally truncated runs could otherwise pass the equality check.
#[test]
#[should_panic(expected = "budget-truncated, not an aliasing defect")]
fn inert_declarations_reject_truncated_runs() {
    let onto = parse(
        "SubClassOf(:A :P)
         SubClassOf(:A ObjectUnionOf(:B :C))
         EquivalentClasses(:D ObjectIntersectionOf(:P ObjectUnionOf(:B :C)))
         SubClassOf(:H ObjectHasValue(:r :i))",
    );
    // `:H` keeps the shared model away, which would answer without a search to cut.
    assert_inert_declarations_are_inert("forced cut", &onto, |onto| {
        owl_dl_reasoner::classify_with_timeout(onto, Duration::ZERO)
    });
}

#[test]
fn inert_declarations_do_not_change_the_hierarchy_el() {
    assert_inert_declarations_are_inert("EL", &parse(EL_BODY), classify_for_comparison);
}

#[test]
fn inert_declarations_do_not_change_the_hierarchy_hybrid() {
    assert_inert_declarations_are_inert("hybrid", &parse(HYBRID_BODY), classify_for_comparison);
}

#[test]
fn inert_declarations_do_not_change_the_hierarchy_unsat() {
    assert_inert_declarations_are_inert("unsat", &parse(UNSAT_BODY), classify_for_comparison);
}

/// Same three fixtures through `classify_saturation_only`, i.e. through
/// `classify_pure_el` specifically — the function the round-2 unsat-projection
/// false positive lived in.
#[test]
fn inert_declarations_do_not_change_the_saturation_only_hierarchy() {
    for (label, body) in [
        ("sat/EL", EL_BODY),
        ("sat/hybrid", HYBRID_BODY),
        ("sat/unsat", UNSAT_BODY),
    ] {
        assert_inert_declarations_are_inert(
            label,
            &parse(body),
            owl_dl_reasoner::classify_saturation_only,
        );
    }
}

/// Five user classes in `bench-corpus/pizza.ofn` are interned above the first
/// `DKey`. The original bug happened to read empty rows for isolated classes,
/// but aliasing every lookup in `ReportedClasses::class_id` to its report
/// position produces ten spurious differences on this corpus.
///
/// Deliberately the inert-declaration oracle and not the `is_subclass_of`
/// cross-check: the latter's n² of fresh tableau probes does not finish on
/// pizza inside any reasonable test budget.
///
/// # Runs in debug too
///
/// It was `ignore`d under `debug_assertions` because `classify()` on `pizza.ofn`
/// tripped a `debug_assert!` in `owl-dl-tableau/src/hyper.rs` ("≤1 violation
/// reached `find_open_at_most` under `inverse_func_merge`"). That assertion is
/// still live in `find_open_at_most` (other tests rely on it), but pizza no longer
/// trips it (#137, #509), and the test passes in a debug build (6.9 s wall), so
/// the gate only hid it from debug CI.
#[test]
fn inert_declarations_do_not_change_the_hierarchy_pizza() {
    // Disable the adaptive label deadline only in this test. Mutating the
    // process environment alongside other libtest threads would be unsafe.
    const CACHE: &str = "RUSTDL_LABEL_CACHE_TIMEOUT_MS";
    if std::env::var_os(CACHE).as_deref() != Some(std::ffi::OsStr::new("0")) {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "inert_declarations_do_not_change_the_hierarchy_pizza",
                "--nocapture",
            ])
            .env(CACHE, "0")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("pizza comparison passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    assert_inert_declarations_are_inert("pizza", &corpus("pizza.ofn"), classify_for_comparison);
    println!("pizza comparison passed");
}

/// The same canary through the saturation-only entry point.
///
/// `.github/workflows/ci.yml` runs `cargo test --workspace --all-targets
/// --exclude owl-dl-py` — **debug only, no release job**. This test was added
/// while the `classify` variant above was gated off under `debug_assertions`
/// (pizza then tripped `find_open_at_most`'s `≤1` assert), so that some pizza
/// canary ran in CI. Both run in CI now.
///
/// `classify_saturation_only` does not reach the hypertableau, and it runs over
/// the same 92-class pizza file in ~0.04 s in debug. It routes straight through
/// `classify_pure_el` — the exact function the round-2 unsat-projection false
/// positive lived in — so this is the corpus-level guard on the more recently
/// broken path, in the profile CI actually builds.
///
/// Sound to compare for equality even though `classify_saturation_only` is a
/// documented under-approximation: the property asserted is not "the hierarchy
/// is complete" but "adding semantically inert axioms does not change whatever
/// this entry point reports". An under-approximation must still be STABLE under
/// an inert change.
#[test]
fn inert_declarations_do_not_change_the_hierarchy_pizza_saturation_only() {
    assert_inert_declarations_are_inert(
        "pizza/saturation_only",
        &corpus("pizza.ofn"),
        owl_dl_reasoner::classify_saturation_only,
    );
}

/// The unsatisfiable set must name the class that is ACTUALLY `⊑ ⊥`.
///
/// A projection bug here is worse than a wrong subsumption: `Classification::
/// entails` short-circuits on `unsatisfiable_idxs`, so a class wrongly flagged
/// `⊥` is reported as subsuming EVERY other class — an unbounded fan-out of
/// false positives from one mis-indexed bit. Pinned on all four entry points
/// because each builds the unsat set through a different path.
#[test]
fn unsatisfiable_set_names_the_right_class() {
    let onto = parse(UNSAT_BODY);
    let expected = vec!["http://t/Aaa"];
    let variants: Vec<(&str, owl_dl_reasoner::Classification)> = vec![
        (
            "classify",
            owl_dl_reasoner::classify(&onto).expect("classify"),
        ),
        (
            "classify_n2",
            owl_dl_reasoner::classify_n2(&onto).expect("classify_n2"),
        ),
        (
            "classify_saturation_only",
            owl_dl_reasoner::classify_saturation_only(&onto).expect("classify_saturation_only"),
        ),
        (
            "classify_top_down",
            owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(5))
                .expect("classify_top_down"),
        ),
    ];
    for (name, cls) in &variants {
        let mut unsat = cls.unsatisfiable_classes();
        unsat.sort_unstable();
        assert_eq!(
            unsat, expected,
            "[{name}] wrong unsatisfiable set — a satisfiable class flagged ⊥ \
             subsumes everything, so every pair involving it is a false positive"
        );
    }
}

/// Downstream blast radius: `realize` builds its unsatisfiable-class filter
/// from `classify_saturation_only_internal` (`realize.rs:669`), so the same
/// mis-indexed bit silently deletes a satisfiable class from every
/// individual's entailed types.
#[test]
fn realize_types_survive_the_unsat_projection() {
    let onto = parse(&format!(
        "{UNSAT_BODY}Declaration(NamedIndividual(:i1))\nClassAssertion(:Ccc :i1)\n"
    ));
    let r = owl_dl_reasoner::realize(&onto).expect("realize");
    let types = r.entailed_types("http://t/i1");
    for expected in ["http://t/Ccc", "http://t/Ddd", "http://t/Eee"] {
        assert!(
            types.contains(&expected.to_string()),
            "realize() lost the entailed type {expected} for :i1 — got {types:?}"
        );
    }
    assert!(
        !types.iter().any(|t| t == "http://t/Aaa"),
        "realize() reported the genuinely unsatisfiable Aaa as a type — got {types:?}"
    );
    assert!(
        !types
            .iter()
            .any(|t| t.starts_with(owl_dl_core::DKEY_IRI_PREFIX)),
        "realize() leaked a synthetic DKey IRI into the entailed types — got {types:?}"
    );
}

/// Mechanical guard: the two raw spellings that re-arm this bug —
/// `ClassId::new(...)` over a report position, and `id.index() as usize` used
/// as one — must appear ONLY inside `classify.rs`'s declared conversion
/// boundary (the `ReportedClasses` struct + impl). Anywhere else in the
/// production body of that file they are the bug.
///
/// The file's own inline `mod tests` is excluded: its hand-built fixtures are
/// declaration-only, so report position and `ClassId` genuinely coincide there
/// and it indexes by `id.index()` deliberately.
///
/// # This guard is NOT a proof — know exactly what it misses
///
/// It matches TWO TEXTUAL SPELLINGS. It says nothing about the many ways the
/// same conflation can be written with **no cast at all**: handing a report
/// position to anything that is `ClassId`-indexed under the hood. That is not
/// hypothetical — it is how a live false positive survived round 1 of this
/// fix:
///
/// ```ignore
/// let unsat_bs = closure.unsatisfiable_bitset();  // bit i <=> class_i ⊑ ⊥
/// for i in 0..n {                                // i is a REPORT POSITION
///     if i < unsat_bs.len() && unsat_bs.contains(i) { /* wrong class */ }
/// ```
///
/// No `ClassId::new`, no `as usize`, guard green, hierarchy unsound. Other
/// invisible shapes: indexing any `Vec`/bitset/slice that the saturator or
/// tableau sized and filled by `ClassId`; passing a report position to a
/// function whose `usize` parameter means a class id; arithmetic that
/// reconstructs an id.
///
/// So treat this as a lint against the *known* regression, and treat the
/// behavioural oracles above — the `is_subclass_of` cross-check and especially
/// `assert_inert_declarations_are_inert` — as the actual safety net. Only they
/// caught the bitset bug. Only they can catch the next one.
#[test]
fn report_positions_are_never_cast_to_class_ids() {
    const BEGIN: &str = "BEGIN report-position ↔ ClassId conversion boundary";
    const END: &str = "END report-position ↔ ClassId conversion boundary";
    let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/classify.rs"));

    // Skip `#[cfg(test)]` modules WITHOUT truncating the file.
    //
    // This used to be `src.split_once("\n#[cfg(test)]")`, which stops at the
    // FIRST test module. classify.rs has an inline one at ~line 1039, so the
    // scan silently covered 1,038 of 6,800 lines and passed vacuously — it
    // missed two real report-position/`ClassId` conflations that were sitting
    // in plain sight further down. A scanner that can go blind without failing
    // is worse than no scanner, so the coverage floor below is asserted too.
    let total_lines = src.lines().count();
    let mut scanned_lines = 0usize;
    let mut skipping_test_mod = false;

    let mut inside_boundary = false;
    let mut offenders: Vec<String> = Vec::new();
    for (lineno, line) in src.lines().enumerate() {
        // Both test modules in this file are top level, so their closing brace
        // is a `}` in column 0. An INDENTED `#[cfg(test)]` would break that
        // assumption, so fail loudly rather than guess.
        if skipping_test_mod {
            if line == "}" {
                skipping_test_mod = false;
            }
            continue;
        }
        if line == "#[cfg(test)]" {
            skipping_test_mod = true;
            continue;
        }
        assert!(
            line.trim_start() != "#[cfg(test)]",
            "classify.rs:{}: indented `#[cfg(test)]` — this scanner only knows \
             how to skip TOP-LEVEL test modules (it finds their end by a `}}` in \
             column 0). Teach it the nested case before landing this.",
            lineno + 1
        );
        scanned_lines += 1;
        if line.contains(BEGIN) {
            inside_boundary = true;
            continue;
        }
        if line.contains(END) {
            inside_boundary = false;
            continue;
        }
        if inside_boundary {
            continue;
        }
        let code = line.trim_start();
        if code.starts_with("//") {
            continue; // doc comment / prose
        }
        // Split so this test's own source never matches itself.
        let mint = concat!("ClassId::new", "(");
        let cast = concat!(".index() as", " usize");
        if code.contains(mint) || code.contains(cast) {
            offenders.push(format!("classify.rs:{}: {}", lineno + 1, line.trim_end()));
        }
    }
    assert!(
        offenders.is_empty(),
        "raw report-position ↔ ClassId conversion(s) outside the declared \
         boundary in classify.rs. A report position is NOT a ClassId (DKey \
         filler classes are removed from the report vector, so the two spaces \
         differ as soon as a DKey id sits below a user class — that is the \
         false-positive bug this file guards). Use \
         `ReportedClasses::class_id` / `ReportedClasses::report_pos` instead, \
         or move the code inside the boundary sentinels if it genuinely \
         operates in id space.\n{}",
        offenders.join("\n")
    );

    // COVERAGE FLOOR — the guard on the guard. If a future edit makes the
    // skip logic swallow the file again, this fails instead of passing empty.
    assert!(
        scanned_lines * 100 >= total_lines * 60,
        "the conversion scan covered only {scanned_lines} of {total_lines} \
         lines of classify.rs — it has gone (partly) blind. Fix the \
         `#[cfg(test)]` skip before trusting a green result here."
    );
}
