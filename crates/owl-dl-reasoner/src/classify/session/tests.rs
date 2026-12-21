use super::*;
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use std::io::BufReader;

impl ElSession {
    // Test-only differential switch. Compare by IRI, never by the two
    // classifiers' potentially different report positions.
    pub(super) fn assert_fresh(&self) {
        let fresh = crate::classify(&self.source).expect("fresh");
        let got = self.classification();
        assert_eq!(got.classes.len(), fresh.classes.len());
        assert_eq!(got.stats.inconsistent, fresh.stats.inconsistent);
        assert_eq!(
            got.completeness_guaranteed(),
            fresh.completeness_guaranteed()
        );
        assert_eq!(got.unsatisfiable_classes(), fresh.unsatisfiable_classes());
        let positions: Vec<_> = fresh.classes.iter().map(|name| got.index[name]).collect();
        for (i, name) in fresh.classes.iter().enumerate() {
            let mut row: Vec<_> = fresh
                .entailed
                .row_ascending(i)
                .into_iter()
                .map(|j| positions[j])
                .collect();
            row.sort_unstable();
            assert_eq!(got.entailed.row_ascending(positions[i]), row, "row {name}");
            let mut a = got.equivalent_classes(name);
            let mut b = fresh.equivalent_classes(name);
            a.sort_unstable();
            b.sort_unstable();
            assert_eq!(a, b, "equivalence {name}");
        }
    }
}

fn ontology(body: &str) -> Onto {
    let text = format!("Prefix(:=<urn:session:>) Ontology({body})");
    read(&mut text.as_bytes(), ParserConfiguration::default())
        .expect("parse")
        .0
}

fn base() -> ElSession {
    let mut s = ElSession::new(ontology(
        "SubClassOf(:A :B) SubClassOf(:B :C)
        SubClassOf(:U :V) SubClassOf(:V :W) SubClassOf(:W :X)
        SubClassOf(:X :Y) SubClassOf(:Y :Z) SubClassOf(:P :Q)",
    ))
    .expect("session");
    s.check_fresh = true;
    s
}

#[test]
fn existing_and_new_unsat() {
    let mut s = base();
    for ax in ["DisjointClasses(:B :C)", "SubClassOf(:New :A)"] {
        let update = s.add(&ontology(ax)).expect("update");
        assert!(matches!(update, Update::Local { .. }), "{update:?}");
    }
    assert_eq!(
        s.result.unsatisfiable_classes(),
        ["urn:session:A", "urn:session:B", "urn:session:New"]
    );
}

#[test]
fn retain_rows_across_equivalence_and_signature_growth() {
    let mut s = base();
    assert_eq!(
        s.result.direct_subsumers("urn:session:A"),
        ["urn:session:B"]
    );
    for ax in [
        "Declaration(NamedIndividual(:individual)) Declaration(ObjectProperty(:r)) SubClassOf(:D ObjectSomeValuesFrom(:r :C))",
        "EquivalentClasses(:New :B)",
        "SubClassOf(:C :B)",
    ] {
        let update = s.add(&ontology(ax)).expect("update");
        assert!(matches!(update, Update::Local { .. }), "{update:?}");
    }
    assert!(s.result.is_subclass("urn:session:A", "urn:session:New"));
}

#[test]
fn rebuild_boundaries() {
    for (delta, reason) in [
        ("Declaration(ObjectProperty(:A))", Rebuild::EntityType),
        (
            "DisjointClasses(ObjectSomeValuesFrom(:r :A) :B)",
            Rebuild::Fragment,
        ),
        ("SubClassOf(:B ObjectUnionOf(:U :W))", Rebuild::Fragment),
        ("SubClassOf(owl:Thing :A)", Rebuild::Global),
        ("SubClassOf(:Z :A)", Rebuild::LargeModule),
    ] {
        let mut s = base();
        assert_eq!(
            s.add(&ontology(delta)).expect("add"),
            Update::Fresh(reason),
            "{delta}"
        );
    }
    let mut s = base();
    assert_eq!(
        s.apply(&Onto::new(), &ontology("SubClassOf(:A :B)"))
            .expect("remove"),
        Update::Fresh(Rebuild::Removal)
    );
    assert!(!s.result.is_subclass("urn:session:A", "urn:session:C"));
}

fn sequence(source: Onto, check: bool) {
    let mut s = ElSession::new(source).expect("session");
    s.check_fresh = check;
    assert!(
        s.index.is_some(),
        "expected clean EL base, stats {:?}",
        s.result.stats()
    );
    let mut names = s.result.classes.clone();
    names.sort_unstable();
    let mut local = 0;
    for step in 0..50 {
        // First change an existing parent of a newly committed leaf.
        // Then arrange for a prior witness to match only the SECOND
        // trigger of a new equivalence. Disjointness must reach both.
        let batch = step / 5;
        let a = &names[(batch * 137 + 3) % names.len()];
        let b = &names[(batch * 71 + 4) % names.len()];
        let c = &names[(batch * 43 + 7) % names.len()];
        let delta = match step % 5 {
            0 => format!("SubClassOf(:leaf{batch} <{a}>)"),
            1 => format!("SubClassOf(<{a}> <{c}>)"),
            2 => format!(
                "SubClassOf(:w{batch} <{a}>) SubClassOf(:w{batch} ObjectSomeValuesFrom(:r{batch} <{b}>))"
            ),
            3 => format!(
                "EquivalentClasses(:def{batch} ObjectIntersectionOf(<{a}> ObjectSomeValuesFrom(:r{batch} <{b}>)))"
            ),
            _ => format!("DisjointClasses(:def{batch} <{a}>)"),
        };
        let update = s.add(&ontology(&delta)).expect("commit");
        if matches!(update, Update::Local { .. }) {
            local += 1;
        }
        eprintln!("step {step} {update:?}");
    }
    assert!(local >= 25, "only {local} local updates");
}

#[test]
fn committed_sequence() {
    sequence(base().source, true);
}

fn corpus() -> Onto {
    let file =
        std::fs::File::open(std::env::var("RUSTDL_SESSION_OFN").expect("set RUSTDL_SESSION_OFN"))
            .expect("open");
    read(&mut BufReader::new(file), ParserConfiguration::default())
        .expect("parse")
        .0
}

#[test]
#[ignore = "set RUSTDL_SESSION_OFN to GO-basic or an ORE EL input"]
fn corpus_sequence() {
    sequence(corpus(), true);
}

#[test]
#[ignore = "session-only RSS, no fresh comparison"]
fn corpus_rss() {
    sequence(corpus(), false);
}

#[test]
fn dropped_axioms_are_reported_until_removed() {
    let mut s = base();
    let delta = ontology("Declaration(DataProperty(:dp)) DataPropertyRange(:dp xsd:date)");
    assert_eq!(
        s.add(&delta).expect("add"),
        Update::Fresh(Rebuild::Conversion)
    );
    assert!(!s.result.stats().dropped.is_empty());
    assert!(!s.result.completeness_guaranteed());
    assert_eq!(
        s.apply(&Onto::new(), &delta).expect("remove"),
        Update::Fresh(Rebuild::Removal)
    );
    assert!(s.result.stats().dropped.is_empty());
    assert!(matches!(
        s.add(&ontology("SubClassOf(:Leaf :C)"))
            .expect("clean again"),
        Update::Local { .. }
    ));
}

#[test]
fn failed_revision_preserves_committed_answers() {
    // Change the conversion limit only in the child test process.
    if std::env::var_os("RUSTDL_SESSION_ROLLBACK_TEST").is_none() {
        let status = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "classify::session::tests::failed_revision_preserves_committed_answers",
            ])
            .env("RUSTDL_SESSION_ROLLBACK_TEST", "1")
            .env("RUSTDL_MAX_NESTING", "2")
            .status()
            .expect("spawn child");
        assert!(status.success());
        return;
    }
    let mut s = base();
    let deep = ontology(
        "SubClassOf(:D ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:r :C))))",
    );
    assert!(s.apply(&deep, &ontology("SubClassOf(:A :B)")).is_err());
    s.assert_fresh();
    assert!(s.result.is_subclass("urn:session:A", "urn:session:B"));
    assert!(matches!(
        s.add(&ontology("SubClassOf(:Leaf :A)")).expect("next edit"),
        Update::Local { .. }
    ));
}

#[test]
fn batch_reaches_new_names_and_a_second_component() {
    let mut s = base();
    let delta = ontology("SubClassOf(:C :New) SubClassOf(:New :Q)");
    assert!(matches!(
        s.add(&delta).expect("batch"),
        Update::Local { .. }
    ));
    assert!(s.result.is_subclass("urn:session:A", "urn:session:Q"));
    // A later edit to Q must now reach A through the retained new signature.
    assert!(s.add(&ontology("SubClassOf(:Q :R)")).is_ok());
    assert!(s.result.is_subclass("urn:session:A", "urn:session:R"));
}

#[test]
fn source_type_change_survives_lowering() {
    let mut s = ElSession::new(ontology(
        "Declaration(AnnotationProperty(:tag)) SubClassOf(:A :B)",
    ))
    .expect("session");
    s.check_fresh = true;
    assert_eq!(
        s.add(&ontology("Declaration(Class(:tag))")).expect("add"),
        Update::Fresh(Rebuild::EntityType)
    );
}

#[test]
fn labelled_term_batch_stays_local() {
    let mut s = base();
    let delta = ontology(
        r#"<urn:terms>
        Declaration(Class(:Term))
        Declaration(DataProperty(:dp))
        Declaration(AnnotationProperty(:note))
        AnnotationAssertion(rdfs:label :Term "new term")
        SubClassOf(:Term :A)"#,
    );
    let update = s.add(&delta).expect("add term");
    assert!(matches!(update, Update::Local { .. }), "{update:?}");
    assert!(s.result.is_subclass("urn:session:Term", "urn:session:C"));
}

#[test]
fn data_existential_survives_local_updates() {
    let mut s = ElSession::new(ontology(
        "Declaration(DataProperty(:dp))
        SubClassOf(:A DataSomeValuesFrom(:dp xsd:string))
        SubClassOf(:P :Q) SubClassOf(:Q :R) SubClassOf(:R :S)
        SubClassOf(:T :U) SubClassOf(:V :W)",
    ))
    .expect("session");
    s.check_fresh = true;
    for delta in [
        "SubClassOf(:B :A)",
        "SubClassOf(:A :C)",
        "SubClassOf(:D :B)",
    ] {
        let update = s.add(&ontology(delta)).expect("add");
        assert!(matches!(update, Update::Local { .. }), "{update:?}");
        assert!(s.result.completeness_guaranteed());
    }
    assert!(s.result.is_subclass("urn:session:D", "urn:session:C"));
}

#[test]
fn new_name_makes_existing_class_empty() {
    let mut s = base();
    let update = s
        .add(&ontology("SubClassOf(:A :N) DisjointClasses(:N :B)"))
        .expect("add");
    assert!(matches!(update, Update::Local { .. }), "{update:?}");
    assert_eq!(s.result.unsatisfiable_classes(), ["urn:session:A"]);
}

#[test]
fn inconsistent_revision_cannot_supply_reusable_rows() {
    let mut s = base();
    let update = s
        .add(&ontology("SubClassOf(owl:Thing owl:Nothing)"))
        .expect("add");
    assert_eq!(update, Update::Fresh(Rebuild::Global));
    assert!(s.result.stats().inconsistent);
    assert_eq!(
        s.add(&ontology("SubClassOf(:N :B)")).expect("add"),
        Update::Fresh(Rebuild::NoCleanBase)
    );
}
