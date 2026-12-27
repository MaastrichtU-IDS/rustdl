use super::*;
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use std::io::BufReader;

impl ElSession {
    // Test-only differential switch. Compare by IRI, never by the two
    // classifiers' potentially different report positions.
    pub(super) fn assert_fresh(&self) {
        self.checked_classification();
    }

    fn checked_classification(&self) -> Classification {
        let got = self.classification();
        // Every reusable revision, including one built by converting just
        // the batch, must still be a valid base for the next update.
        if self.index.is_some() {
            let full = convert_ontology(&self.source).expect("convert committed revision");
            eligible(&full).expect("reusable revision must remain eligible");
            let reported = ReportedClasses::collect(&full);
            assert_eq!(
                reported.iris.iter().collect::<HashSet<_>>(),
                got.classes.iter().collect::<HashSet<_>>(),
                "reported class vocabulary drifted"
            );
        }
        let fresh = crate::classify(&self.source).expect("fresh");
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
            // Compare by IRI and prime the lazy index for the next edit.
            let mut a = got.direct_subsumers(name);
            let mut b = fresh.direct_subsumers(name);
            a.sort_unstable();
            b.sort_unstable();
            assert_eq!(a, b, "direct subsumers of {name}");
        }
        fresh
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
        Update::Local {
            subjects: 1,
            axioms: 0
        }
    );
    assert!(!s.result.is_subclass("urn:session:A", "urn:session:C"));
}

fn sequence(source: Onto, check: bool) {
    let local = run_sequence(source, check, false);
    assert!(local >= 25, "only {local} local updates");
}

fn run_sequence(source: Onto, check: bool, force_full: bool) -> usize {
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
    let mut elapsed = Vec::new();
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
        let additions = ontology(&delta);
        if force_full && let Some(ix) = &mut s.index {
            ix.requires_full_conversion = true;
        }
        let start = std::time::Instant::now();
        let update = s.add(&additions).expect("commit");
        elapsed.push(start.elapsed());
        if matches!(update, Update::Local { .. }) {
            local += 1;
        }
        eprintln!("step {step} {update:?}");
    }
    eprintln!("delta conversions {}", s.delta_updates);
    if !check {
        elapsed.sort_unstable();
        let median = (elapsed[24] + elapsed[25]) / 2;
        eprintln!("force_full={force_full} median={median:?}");
    }
    local
}

#[test]
#[ignore = "differential only, no minimum locality rate on arbitrary EL inputs"]
fn corpus_differential() {
    run_sequence(corpus(), true, false);
}

#[test]
#[ignore = "compare full and incremental conversion on RUSTDL_SESSION_OFN"]
fn corpus_conversion_comparison() {
    for full in [true, false] {
        run_sequence(corpus(), false, full);
    }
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
    assert_eq!(s.revision(), 1);
    assert!(s.apply(&deep, &ontology("SubClassOf(:A :B)")).is_err());
    s.assert_fresh();
    assert!(s.result.is_subclass("urn:session:A", "urn:session:B"));
    assert!(matches!(
        s.add(&ontology("SubClassOf(:Leaf :A)")).expect("next edit"),
        Update::Local { .. }
    ));
    assert_eq!(s.revision(), 2);
    let before = s.source.clone();
    let delta = format!("{:?}", s.taxonomy(Some(1)));
    assert!(s.replace(deep).is_err());
    assert_eq!(s.revision(), 2);
    assert_eq!(delta, format!("{:?}", s.taxonomy(Some(1))));
    assert!(s.source.i() == before.i());
    s.assert_fresh();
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

#[test]
fn newly_read_symmetric_role_requires_full_conversion() {
    // The declaration alone is eligible with the bare-role gate. The
    // isolated addition is also EL, but their union needs the tableau.
    let mut source = base().source;
    for a in &ontology("SymmetricObjectProperty(:r)") {
        source.insert(a.clone());
    }
    let mut s = ElSession::new(source).expect("bare role");
    s.check_fresh = true;
    let d = ontology("SubClassOf(:A ObjectSomeValuesFrom(:r :C))");
    assert!(eligible(&convert_ontology(&d).expect("session test")).is_ok());
    assert_eq!(
        s.add(&d).expect("session test"),
        Update::Fresh(Rebuild::Fragment)
    );
    assert_eq!(s.delta_updates, 0);
}

#[test]
fn delta_respects_types_across_revisions() {
    let mut s = base();
    s.add(&ontology("Declaration(DataProperty(:p))"))
        .expect("session test");
    assert_eq!(s.delta_updates, 1);
    let change = ontology("SubClassOf(:N ObjectSomeValuesFrom(:p :C))");
    assert_eq!(
        s.add(&change).expect("session test"),
        Update::Fresh(Rebuild::EntityType)
    );
    assert_eq!(s.delta_updates, 1);
}

#[test]
fn delta_role_inclusions_and_transitivity() {
    let mut source = base().source;
    for a in &ontology(
        "TransitiveObjectProperty(:r) SubObjectPropertyOf(:s :r)
        SubClassOf(:M ObjectSomeValuesFrom(:s :N))
        SubClassOf(ObjectSomeValuesFrom(:r :C) :Goal)",
    ) {
        source.insert(a.clone());
    }
    let mut s = ElSession::new(source).expect("session test");
    s.check_fresh = true;
    s.add(&ontology("SubClassOf(:N ObjectSomeValuesFrom(:r :C))"))
        .expect("session test");
    assert!(s.result.is_subclass("urn:session:M", "urn:session:Goal"));
    assert_eq!(s.delta_updates, 1);
}

#[test]
fn fallback_classifies_the_entire_revision_then_resumes() {
    let mut s = base();
    assert_eq!(
        s.add(&ontology("SubClassOf(:Z :A)")).expect("session test"),
        Update::Fresh(Rebuild::LargeModule)
    );
    assert!(s.result.is_subclass("urn:session:U", "urn:session:C"));
    s.add(&ontology("SubClassOf(:Leaf :Q)"))
        .expect("session test");
    assert_eq!(s.delta_updates, 1);
}

#[test]
fn collapsed_delta_invalidates_reuse() {
    let mut s = base();
    assert_eq!(
        s.add(&ontology("DisjointClasses(:A :A)"))
            .expect("session test"),
        Update::Fresh(Rebuild::Conversion)
    );
    assert!(s.index.is_none());
}

/// A rule that says nothing yet can speak up about any later individual.
#[test]
fn a_rule_prevents_reuse() {
    let mut s = base();
    let rule = "DLSafeRule(Body(ClassAtom(:A Variable(<urn:x>))) \
                Head(ClassAtom(:Leaf Variable(<urn:x>))))";
    assert_eq!(
        s.add(&ontology(rule)).expect("session test"),
        Update::Fresh(Rebuild::Conversion)
    );
    assert!(s.index.is_none());
}

#[test]
fn existing_binary_chain_reads_new_edge() {
    let mut source = base().source;
    for a in &ontology(
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
        SubClassOf(:M ObjectSomeValuesFrom(:r :N))
        SubClassOf(ObjectSomeValuesFrom(:t :C) :Goal)",
    ) {
        source.insert(a.clone());
    }
    let mut s = ElSession::new(source).expect("session");
    s.check_fresh = true;
    s.add(&ontology("SubClassOf(:N ObjectSomeValuesFrom(:s :C))"))
        .expect("add");
    assert!(s.result.is_subclass("urn:session:M", "urn:session:Goal"));
    assert_eq!(s.delta_updates, 1);
}

fn edit_source(source: &mut Onto, add: &Onto, del: &Onto) {
    for a in del {
        source.remove(a);
    }
    for a in add {
        source.insert(a.clone());
    }
}

#[test]
#[ignore = "RUSTDL_SESSION_OFN and RUSTDL_SESSION_NEXT are consecutive EL snapshots"]
fn corpus_snapshots() {
    let from = corpus();
    let mut file = BufReader::new(
        std::fs::File::open(std::env::var("RUSTDL_SESSION_NEXT").expect("next")).expect("file"),
    );
    let to: Onto = read(&mut file, ParserConfiguration::default())
        .expect("parse")
        .0;
    let difference = |a: &Onto, b: &Onto| {
        let mut d = Onto::new();
        for ax in a {
            if !b.i().contains(ax) {
                d.insert(ax.clone());
            }
        }
        d
    };
    for source in [&from, &to] {
        let start = std::time::Instant::now();
        let full = crate::classify(source).expect("baseline");
        eprintln!(
            "fresh {:?} classes {}",
            start.elapsed(),
            full.classes().len()
        );
    }
    let add = difference(&to, &from);
    let del = difference(&from, &to);
    let mut s = ElSession::new(from.clone()).expect("session");
    let mut client = Client::new(&s);
    for (dest, plus, minus) in [(&to, &add, &del), (&from, &del, &add)] {
        let now = std::time::Instant::now();
        let update = s.apply(plus, minus).expect("apply");
        eprintln!("apply {:?} {update:?}", now.elapsed());
        assert!(s.source.i() == dest.i());
        eprintln!("receipt {:?}", s.last_receipt());
        client.replay(&s);
    }
    for dest in [to, from] {
        let now = std::time::Instant::now();
        let update = s.replace(dest).expect("replace");
        eprintln!("replace {:?} {update:?}", now.elapsed());
        eprintln!("receipt {:?}", s.last_receipt());
        client.replay(&s);
    }
}

fn mixed(mut source: Onto) {
    let mut s = ElSession::new(source.clone()).expect("session");
    assert!(s.index.is_some(), "expected clean EL base");
    let mut client = Client::new(&s);
    let mut edges: Vec<_> = source
        .iter()
        .filter(
            |ax| matches!(&ax.component,Component::SubClassOf(a) if matches!(a.sub,Ce::Class(_))),
        )
        .cloned()
        .collect();
    edges.sort_unstable();
    let mut names = s.result.classes.clone();
    names.sort_unstable();
    let mut local = 0;
    let mut removed_local = 0;
    assert!(!names.is_empty());
    for i in 0..10 {
        let a = &names[(i * 71 + 3) % names.len()];
        let b = &names[(i * 137 + 4) % names.len()];
        let mut edge = Onto::new();
        if !edges.is_empty() {
            edge.insert(edges[i * edges.len() / 10].clone());
        }
        let left = ontology(&format!("SubClassOf(:tmp{i} <{a}>)"));
        let right = ontology(&format!("SubClassOf(:tmp{i} <{b}>)"));
        let empty = Onto::new();
        let mut both = left.clone();
        edit_source(&mut both, &right, &empty);
        for (n, (add, del)) in [
            (&left, &edge),
            (&right, &left),
            (&edge, &empty),
            (&left, &empty),
            (&empty, &both),
        ]
        .into_iter()
        .enumerate()
        {
            edit_source(&mut source, add, del);
            let u = if (n + i) % 2 == 0 {
                s.apply(add, del)
            } else {
                s.replace(source.clone())
            }
            .expect("mixed");
            client.replay(&s);
            assert!(s.source.i() == source.i());
            if matches!(u, Update::Local { .. }) {
                local += 1;
                if del.iter().next().is_some() {
                    removed_local += 1;
                }
            }
        }
    }
    eprintln!("mixed local {local}/50 with deletions {removed_local}");
}

#[test]
fn mixed_edits() {
    mixed(base().source);
}

#[test]
#[ignore = "set RUSTDL_SESSION_OFN to an EL ontology"]
fn corpus_mixed() {
    mixed(corpus());
}

#[test]
fn deletion_splits_equivalence_and_preserves_alternate_support() {
    let mut s = base();
    let reverse = ontology("SubClassOf(:C :B)");
    s.add(&reverse).expect("cycle");
    assert!(s.result.is_subclass("urn:session:C", "urn:session:B"));
    let _ = s.result.direct_subsumers("urn:session:A");
    let edit = s
        .apply(&ontology("SubClassOf(:A :C)"), &reverse)
        .expect("split");
    assert!(matches!(edit, Update::Local { .. }));
    assert!(!s.result.is_subclass("urn:session:C", "urn:session:B"));
    s.apply(&Onto::new(), &ontology("SubClassOf(:B :C)"))
        .expect("remove path");
    assert_eq!(
        s.result.direct_subsumers("urn:session:A"),
        ["urn:session:B", "urn:session:C"]
    );
}

#[test]
fn retraction_restores_satisfiability() {
    let mut s = base();
    s.add(&ontology("SubClassOf(:A :P) DisjointClasses(:B :P)"))
        .expect("clash");
    assert_eq!(s.result.unsatisfiable_classes(), ["urn:session:A"]);
    let edit = s
        .apply(&Onto::new(), &ontology("SubClassOf(:A :P)"))
        .expect("repair");
    assert!(matches!(edit, Update::Local { .. }));
    assert!(s.result.unsatisfiable_classes().is_empty());
}

#[test]
fn annotated_support_and_class_retirement() {
    let mut s = base();
    let plain = ontology("SubClassOf(:N :B)");
    let tagged = ontology(r#"SubClassOf(Annotation(rdfs:label "test") :N :B)"#);
    s.add(&plain).expect("plain");
    s.add(&tagged).expect("tagged");
    s.apply(&Onto::new(), &tagged).expect("one support");
    assert!(s.result.is_subclass("urn:session:N", "urn:session:C"));
    let decl = ontology("Declaration(Class(:N))");
    s.apply(&decl, &plain).expect("still declared");
    assert!(s.result.index.contains_key("urn:session:N"));
    s.apply(&Onto::new(), &decl).expect("retire");
    assert!(!s.result.index.contains_key("urn:session:N"));
    s.add(&plain).expect("reintroduce");
    assert!(s.result.is_subclass("urn:session:N", "urn:session:C"));
}

#[test]
fn snapshot_tracks_metadata_types_and_unused_roles() {
    let mut s = base();
    let mut next = s.source.clone();
    let conflict = ontology(r#"AnnotationAssertion(:A :B "label")"#);
    edit_source(&mut next, &conflict, &Onto::new());
    assert_eq!(
        s.replace(next).expect("type conflict"),
        Update::Fresh(Rebuild::EntityType)
    );
    let mut s = base();
    let role = ontology("TransitiveObjectProperty(:r)");
    require_local(s.add(&role).expect("add role"));
    assert_eq!(
        s.apply(&Onto::new(), &role).expect("remove role"),
        Update::Local {
            subjects: 0,
            axioms: 0
        }
    );
}

#[test]
fn retire_middle_position_and_remap_unsatisfiable_rows() {
    let mut s = base();
    let delta = ontology("Declaration(Class(:Unused)) SubClassOf(:Dead owl:Nothing)");
    s.add(&delta).expect("extend");
    let mut next = s.source.clone();
    edit_source(
        &mut next,
        &ontology("SubClassOf(:After :B)"),
        &ontology("Declaration(Class(:Unused)) SubClassOf(:V :W) SubClassOf(:U :V)"),
    );
    let u = s.replace(next).expect("snapshot");
    assert!(matches!(u, Update::Local { .. }));
    assert_eq!(s.result.unsatisfiable_classes(), ["urn:session:Dead"]);
    assert!(!s.result.index.contains_key("urn:session:V"));
    assert!(s.result.is_subclass("urn:session:After", "urn:session:C"));
}

#[test]
fn unsupported_removal_and_global_mixed_update_rebuild() {
    let mut s = base();
    let eq = ontology("Declaration(ObjectProperty(:r))");
    s.add(&eq).expect("role declaration");
    assert_eq!(
        s.apply(&Onto::new(), &eq).expect("remove role declaration"),
        Update::Fresh(Rebuild::Removal)
    );
    assert_eq!(
        s.apply(
            &ontology("SubClassOf(owl:Thing :New)"),
            &ontology("SubClassOf(:B :C)")
        )
        .expect("global"),
        Update::Fresh(Rebuild::Global)
    );
}

#[test]
fn direct_subsumers_after_declaration_only_retirement() {
    // No logical trigger fires, so only compaction can invalidate the cache.
    let mut source = base().source;
    let decl = ontology("Declaration(Class(:AA))");
    edit_source(&mut source, &decl, &Onto::new());
    let mut s = ElSession::new(source).expect("session");
    s.check_fresh = true;
    s.assert_fresh();
    assert_eq!(
        s.apply(&Onto::new(), &decl).expect("retire"),
        Update::Local {
            subjects: 0,
            axioms: 0
        }
    );
}

#[test]
fn global_rule_survives_edge_removals() {
    let global = ontology("SubClassOf(owl:Thing :G)");
    let mut source = global.clone();
    let edges: Vec<_> = (0..8)
        .map(|i| ontology(&format!("SubClassOf(:L{i} :R{i})")))
        .collect();
    for edge in &edges {
        edit_source(&mut source, edge, &Onto::new());
    }
    let mut s = ElSession::new(source).expect("session");
    s.check_fresh = true;
    // Force the global rule into the last slot regardless of set iteration
    // order, so the very first swap_remove must repair its reference.
    let mut ix = Index::default();
    for ax in edges.iter().chain([&global]).flat_map(|o| o.iter()) {
        ix.add(&ax.component);
    }
    let mut scratch = Scratch::default();
    for name in s.result.classes() {
        let sig = ix.extract(Some(name), &mut scratch);
        ix.signatures.push(sig);
    }
    s.index = Some(ix);
    for edge in &edges[..7] {
        let update = s.apply(&Onto::new(), edge).expect("delete edge");
        assert!(matches!(update, Update::Local { .. }), "{update:?}");
        assert!(s.result.is_subclass("urn:session:L7", "urn:session:G"));
    }
    assert_eq!(
        s.apply(&Onto::new(), &global).expect("remove global"),
        Update::Fresh(Rebuild::Removal)
    );
}

#[test]
fn cumulative_removals_compact_once_then_resume() {
    let mut s = base();
    s.check_fresh = false;
    let edge = ontology("SubClassOf(:A :B)");
    let empty = Onto::new();
    for n in 1..=4098 {
        let update = s.apply(&empty, &edge).expect("remove");
        require_local(update);
        // Reusing the same names keeps key_count constant. Only the
        // retirement threshold can regenerate the index here.
        assert_eq!(
            s.index.as_ref().expect("index").retirement_count(),
            n % 4097
        );
        if n >= 4096 {
            s.assert_fresh();
        }
        assert!(matches!(
            s.add(&edge).expect("restore"),
            Update::Local { .. }
        ));
    }
}

#[test]
fn logical_edits_after_compaction() {
    rotate(600, "mixed");
}

#[test]
fn one_global_equivalence_trigger_forces_rebuild() {
    let mut s = base();
    let global = ontology("EquivalentClasses(:A owl:Thing)");
    s.add(&global).expect("add");
    assert_eq!(
        s.apply(&Onto::new(), &global).expect("remove"),
        Update::Fresh(Rebuild::Removal)
    );
}

#[test]
#[ignore = "session-only peak RSS, set RUSTDL_SESSION_OFN to GO-basic"]
fn corpus_index_rss() {
    let count = std::env::var("RUSTDL_SESSION_STEPS")
        .map_or(10_000, |n| n.parse::<usize>().expect("steps"));
    let mut s = ElSession::new(corpus()).expect("session");
    let keys = |s: &ElSession| s.index.as_ref().expect("index").key_count();
    let initial = keys(&s);
    let mut peak = initial;
    let mut compactions = 0;
    let mut previous = Onto::new();
    let start = std::time::Instant::now();
    for step in 0..count {
        let next = ontology(&format!("EquivalentClasses(:L{step} :R{step})"));
        let before = keys(&s);
        let change = s.apply(&next, &previous).expect("rotate equivalence");
        assert!(matches!(change, Update::Local { .. }));
        let after = keys(&s);
        peak = peak.max(after);
        compactions += usize::from(after < before);
        previous = next;
    }
    eprintln!(
        "{count} steps in {:?}, keys initial={initial} peak={peak} final={} compactions={compactions}",
        start.elapsed(),
        keys(&s)
    );
}

fn require_local(u: Update) {
    assert!(matches!(u, Update::Local { .. }), "{u:?}");
}

#[test]
fn remove_each_class_shape() {
    // Keep the conclusion declared. A stale entailment must not be hidden
    // by the retirement of either endpoint.
    for (rule, support) in [
        ("EquivalentClasses(:D :E :F)", "SubClassOf(:A :F)"),
        (
            "SubClassOf(ObjectIntersectionOf(:B :C) :D)",
            "SubClassOf(:A :B) SubClassOf(:A :C)",
        ),
        (
            "SubClassOf(ObjectSomeValuesFrom(:r :B) :D)",
            "SubClassOf(:A ObjectSomeValuesFrom(:r :B))",
        ),
        (
            "EquivalentClasses(:D ObjectIntersectionOf(:F ObjectSomeValuesFrom(:r :B)))",
            "SubClassOf(:A :F) SubClassOf(:A ObjectSomeValuesFrom(:r :B))",
        ),
    ] {
        let d = ontology(rule);
        let mut source = base().source;
        edit_source(&mut source, &d, &Onto::new());
        edit_source(
            &mut source,
            &ontology(&format!("Declaration(Class(:D)) {support}")),
            &Onto::new(),
        );
        let mut s = ElSession::new(source).expect("session");
        s.check_fresh = true;
        assert!(
            s.result.is_subclass("urn:session:A", "urn:session:D"),
            "{rule}"
        );
        require_local(s.apply(&Onto::new(), &d).expect("remove"));
        assert!(
            !s.result.is_subclass("urn:session:A", "urn:session:D"),
            "{rule}"
        );
        s.index.as_ref().expect("index").check_links();
    }
}

#[test]
fn disjoint_supports_are_unlinked_one_occurrence_at_a_time() {
    let mut s = base();
    let plain = ontology("DisjointClasses(:K :B :C)");
    let tagged = ontology(r#"DisjointClasses(Annotation(rdfs:label "copy") :K :B :C)"#);
    s.add(&plain).expect("first");
    s.add(&tagged).expect("second");
    require_local(s.apply(&Onto::new(), &tagged).expect("one remains"));
    assert_eq!(
        s.result.unsatisfiable_classes(),
        ["urn:session:A", "urn:session:B"]
    );
    s.index.as_ref().expect("index").check_links();
    require_local(s.apply(&Onto::new(), &plain).expect("remove last"));
    assert!(s.result.unsatisfiable_classes().is_empty());
}

fn rotate(steps: usize, mode: &str) {
    let mut s = base();
    let source = s.source.clone();
    let empty = Onto::new();
    let mut previous = Onto::new();
    let keys = |s: &ElSession| s.index.as_ref().expect("index").key_count();
    let start = keys(&s);
    let mut peak = start;
    let mut drops = 0;
    for step in 0..steps {
        let name = if mode == "reuse" { step % 2 } else { step };
        let text = match mode {
            "metadata" => format!(r#"AnnotationAssertion(:prop{name} :A "label")"#),
            "mixed" => match step % 5 {
                0 => format!("EquivalentClasses(:D{name} :B)"),
                1 => format!("DisjointClasses(:B :C :D{name})"),
                2 => format!("SubClassOf(ObjectIntersectionOf(:A :B) :D{name})"),
                3 => format!("SubClassOf(ObjectSomeValuesFrom(:r :B) :D{name})"),
                _ => format!("EquivalentClasses(:D{name} ObjectIntersectionOf(:B :C))"),
            },
            _ => format!("SubClassOf(:Leaf{name} :B)"),
        };
        let delta = ontology(&text);
        let before = keys(&s);
        let u = if mode == "metadata" || (mode == "mixed" && step % 2 == 0) {
            let mut next = source.clone();
            edit_source(&mut next, &delta, &empty);
            s.replace(next)
        } else {
            s.apply(&delta, &previous)
        }
        .expect("edit");
        require_local(u);
        let current = keys(&s);
        peak = peak.max(current);
        if current < before {
            assert!(s.last_receipt().expect("receipt").compacted);
            drops += 1;
        }
        s.index.as_ref().expect("index").check_links();
        previous = delta;
    }
    // This small ontology has at most two new live names at a time.
    assert!(peak <= start + 4 + 256, "{mode}: {peak}");
    if mode != "reuse" {
        assert!(drops > 0);
    }
    eprintln!(
        "{mode} keys initial={start} peak={peak} final={} drops={drops}",
        keys(&s)
    );
}

#[test]
fn metadata_alone_triggers_compaction() {
    rotate(300, "metadata");
}

#[test]
#[ignore = "40,000 committed edits with full comparisons"]
fn long_index_sequences() {
    for mode in ["metadata", "logical", "reuse", "mixed"] {
        rotate(10000, mode);
    }
}

#[test]
#[ignore = "sample native class removals from RUSTDL_SESSION_OFN"]
fn corpus_class_removals() {
    sample_removals(false);
}

#[test]
#[ignore = "sample native role changes from RUSTDL_SESSION_OFN"]
fn corpus_role_changes() {
    sample_removals(true);
}

fn sample_removals(roles: bool) {
    use horned_owl::model::SubObjectPropertyExpression as Sub;
    let source = corpus();
    let mut s = ElSession::new(source.clone()).expect("session");
    assert!(s.index.is_some(), "expected clean EL base");
    let mut client = Client::new(&s);
    let mut groups = std::collections::BTreeMap::new();
    for a in &source {
        let kind = match &a.component {
            Component::SubObjectPropertyOf(x) if roles && independent(&a.component) => {
                match x.sub {
                    Sub::ObjectPropertyChain(_) => "chain",
                    Sub::ObjectPropertyExpression(_) => "inclusion",
                }
            }
            Component::TransitiveObjectProperty(_) if roles && independent(&a.component) => {
                "transitive"
            }
            _ if roles => continue,
            Component::EquivalentClasses(_) => "equivalence",
            Component::DisjointClasses(_) => "disjointness",
            Component::SubClassOf(a) if !matches!(a.sub, Ce::Class(_)) => "complex",
            _ => continue,
        };
        groups.entry(kind).or_insert(Vec::new()).push(a.clone());
    }
    for (name, mut group) in groups {
        group.sort_unstable();
        for ax in group.into_iter().take(3) {
            let mut del = Onto::new();
            del.insert(ax);
            let u = s.apply(&Onto::new(), &del).expect("delete");
            client.replay(&s);
            eprintln!("native {name} {u:?}");
            if let Some(ix) = s.index.as_ref() {
                ix.check_links();
            }
            let v = s.replace(source.clone()).expect("restore");
            eprintln!("restore {name} {v:?}");
            client.replay(&s);
            assert!(s.source.i() == source.i());
        }
    }
}

#[test]
fn role_changes_toggle_unsatisfiability() {
    for (edit, edge, goal) in [
        (
            "SubObjectPropertyOf(:r :t)",
            "",
            "ObjectSomeValuesFrom(:t :N)",
        ),
        (
            "TransitiveObjectProperty(:r)",
            "SubClassOf(:N ObjectSomeValuesFrom(:r :O))",
            "ObjectSomeValuesFrom(:r :O)",
        ),
        (
            "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)",
            "SubClassOf(:N ObjectSomeValuesFrom(:s :O))",
            "ObjectSomeValuesFrom(:t :O)",
        ),
        (
            "SubObjectPropertyOf(ObjectPropertyChain(:r :r) :t)",
            "SubClassOf(:N ObjectSomeValuesFrom(:r :O))",
            "ObjectSomeValuesFrom(:t :O)",
        ),
    ] {
        let mut s = base();
        require_local(
            s.add(&ontology(&format!(
                "SubClassOf(:M ObjectSomeValuesFrom(:r :N)) {edge}
             SubClassOf({goal} :Goal) DisjointClasses(:M :Goal)"
            )))
            .expect("setup"),
        );
        let delta = ontology(edit);
        for _ in 0..10 {
            require_local(s.add(&delta).expect("activate"));
            assert_eq!(s.result.unsatisfiable_classes(), ["urn:session:M"]);
            require_local(s.apply(&Onto::new(), &delta).expect("deactivate"));
            assert!(s.result.unsatisfiable_classes().is_empty());
            s.index.as_ref().expect("index").check_links();
        }
    }
}

#[test]
fn cyclic_roles_and_annotated_alternate_support() {
    let mut s = base();
    let plain = ontology("SubObjectPropertyOf(:r :t)");
    let tagged = ontology(r#"SubObjectPropertyOf(Annotation(rdfs:label "copy") :r :t)"#);
    let path = ontology("SubObjectPropertyOf(:s :t)");
    require_local(
        s.add(&ontology(
            "SubClassOf(:M ObjectSomeValuesFrom(:r :N))
         SubClassOf(ObjectSomeValuesFrom(:t :N) :Goal)
         SubObjectPropertyOf(:r :s) SubObjectPropertyOf(:s :r)",
        ))
        .expect("setup"),
    );
    for support in [&plain, &tagged, &path] {
        require_local(s.add(support).expect("support"));
    }
    for support in [&tagged, &plain] {
        require_local(s.apply(&Onto::new(), support).expect("alternate path"));
        assert!(s.result.is_subclass("urn:session:M", "urn:session:Goal"));
        s.index.as_ref().expect("index").check_links();
    }
    require_local(s.apply(&Onto::new(), &path).expect("cycle alone"));
    assert!(!s.result.is_subclass("urn:session:M", "urn:session:Goal"));
}

#[test]
fn mixed_role_and_class_changes_recompute_signatures() {
    let mut s = base();
    require_local(
        s.add(&ontology(
            "SubClassOf(:M ObjectSomeValuesFrom(:r :N))
         SubClassOf(ObjectSomeValuesFrom(:t :O) :Goal)",
        ))
        .expect("setup"),
    );
    let chain = ontology("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)");
    // The old signature only has r. A later class edit must fire the chain.
    assert_eq!(
        s.add(&chain).expect("dormant"),
        Update::Local {
            subjects: 0,
            axioms: 0
        }
    );
    let edge = ontology("SubClassOf(:N ObjectSomeValuesFrom(:s :O))");
    let direct = ontology(
        "SubClassOf(:N ObjectSomeValuesFrom(:p :O))
        SubObjectPropertyOf(ObjectPropertyChain(:r :p) :t)",
    );
    for _ in 0..10 {
        require_local(s.add(&edge).expect("wake chain"));
        assert!(s.result.is_subclass("urn:session:M", "urn:session:Goal"));
        let mut next = s.source.clone();
        edit_source(&mut next, &direct, &edge);
        require_local(s.replace(next).expect("swap paths"));
        assert!(s.result.is_subclass("urn:session:M", "urn:session:Goal"));
        require_local(s.apply(&Onto::new(), &direct).expect("remove path"));
        assert!(!s.result.is_subclass("urn:session:M", "urn:session:Goal"));
        s.index.as_ref().expect("index").check_links();
    }
}

#[test]
fn role_edits_keep_conversion_and_size_guards() {
    for text in [
        "ObjectPropertyDomain(:r :A)",
        "ObjectPropertyRange(:r :B)",
        "SubObjectPropertyOf(ObjectInverseOf(:r) :s)",
        "SubObjectPropertyOf(:r owl:topObjectProperty)",
        "SubObjectPropertyOf(owl:bottomObjectProperty :s)",
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s :t) :u)",
        "SubObjectPropertyOf(:A :s)",
    ] {
        let mut s = base();
        let delta = ontology(text);
        assert!(
            matches!(s.add(&delta).expect("add"), Update::Fresh(_)),
            "{text}"
        );
        assert!(
            matches!(
                s.apply(&Onto::new(), &delta).expect("remove"),
                Update::Fresh(_)
            ),
            "{text}"
        );
    }
    let mut s = base();
    s.add(&ontology("ObjectPropertyDomain(:r :B)"))
        .expect("domain");
    let role = ontology("SubObjectPropertyOf(:s :r)");
    assert!(matches!(s.add(&role).expect("full base"), Update::Fresh(_)));
    assert_eq!(
        s.apply(&Onto::new(), &role).expect("retract"),
        Update::Fresh(Rebuild::Removal)
    );
    let mut s =
        ElSession::new(ontology("SubClassOf(:M ObjectSomeValuesFrom(:s :N))")).expect("small");
    s.check_fresh = true;
    assert_eq!(
        s.add(&role).expect("large"),
        Update::Fresh(Rebuild::LargeModule)
    );
    assert_eq!(
        s.apply(&Onto::new(), &role).expect("large"),
        Update::Fresh(Rebuild::LargeModule)
    );
}

// A client owns only the previously published taxonomy. Never obtain a
// replacement row from the session's internal classification.
struct Client {
    revision: u64,
    rows: std::collections::BTreeMap<String, Vec<String>>,
}

impl Client {
    fn new(s: &ElSession) -> Self {
        let snapshot = s.taxonomy(None);
        assert!(snapshot.base_revision.is_none());
        let mut client = Self {
            revision: snapshot.revision,
            rows: std::collections::BTreeMap::new(),
        };
        client.consume(snapshot, s.classification());
        client
    }

    fn replay(&mut self, s: &ElSession) {
        let patch = s.taxonomy(Some(self.revision));
        assert_eq!(patch.base_revision, Some(self.revision));
        assert_eq!(patch.revision, self.revision + 1);
        let receipt = s.last_receipt().expect("receipt");
        assert_eq!(receipt.revision, patch.revision);
        assert_eq!(receipt.base_revision, self.revision);
        assert_eq!(receipt.changed, patch.rows.len());
        assert_eq!(receipt.added, patch.added.len());
        assert_eq!(receipt.retired, patch.retired.len());
        self.consume(patch, &s.checked_classification());
        assert_eq!(receipt.reused + receipt.reclassified, self.rows.len());
        assert!(receipt.changed <= receipt.reclassified);
        if matches!(receipt.update, Update::Fresh(_)) {
            assert_eq!(receipt.reused, 0);
        }
    }

    fn consume(&mut self, msg: Taxonomy<'_>, fresh: &Classification) {
        self.revision = msg.revision;
        for name in msg.retired {
            assert!(self.rows.remove(name).is_some());
        }
        let mut added = Vec::new();
        for (name, supers) in msg.rows {
            let previous = self.rows.insert(
                name.to_owned(),
                supers.into_iter().map(str::to_owned).collect(),
            );
            if let Some(old) = previous {
                assert_ne!(old, self.rows[name], "unchanged row sent for {name}");
            } else {
                added.push(name);
            }
        }
        assert_eq!(added, msg.added);
        assert_eq!(msg.unsatisfiable, fresh.unsatisfiable_classes());
        assert_eq!(msg.inconsistent, fresh.stats.inconsistent);
        assert_eq!(
            msg.consistency_undetermined,
            fresh.stats.consistency_undetermined
        );
        assert_eq!(msg.completeness_guaranteed, fresh.completeness_guaranteed());
        assert_eq!(msg.dropped, fresh.stats.dropped.total());
        assert_eq!(self.rows.len(), fresh.classes.len());
        // Derive query views using only the reconstructed rows, including
        // changes to direct parents of subjects with unchanged closure.
        let classes: Vec<_> = self.rows.keys().cloned().collect();
        let index: HashMap<_, _> = classes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i))
            .collect();
        let rows = self
            .rows
            .values()
            .map(|supers| {
                supers
                    .iter()
                    .map(|n| u32::try_from(index[n]).expect("row index"))
                    .collect()
            })
            .collect();
        let rebuilt = Classification {
            unsatisfiable_idxs: msg.unsatisfiable.iter().map(|n| index[*n]).collect(),
            classes,
            index,
            entailed: EntailmentMatrix::Sparse(rows),
            stats: crate::ClassificationStats::default(),
            direct_index: std::sync::OnceLock::new(),
            skip_covered_supers: false,
        };
        for (i, name) in fresh.classes.iter().enumerate() {
            let mut expected = Vec::new();
            if !fresh.unsatisfiable_idxs.contains(&i) {
                for j in fresh.entailed.row_ascending(i) {
                    expected.push(fresh.classes[j].as_str());
                }
            }
            expected.sort_unstable();
            assert_eq!(self.rows[name], expected, "reconstructed row {name}");
            let mut direct = fresh.direct_subsumers(name);
            direct.sort_unstable();
            assert_eq!(rebuilt.direct_subsumers(name), direct, "parents of {name}");
            let mut peers = fresh.equivalent_classes(name);
            peers.sort_unstable();
            assert_eq!(rebuilt.equivalent_classes(name), peers, "peers of {name}");
        }
    }
}

#[test]
fn revision_recovery_and_minimal_changes() {
    let mut s = base();
    assert!(s.last_receipt().is_none());
    assert!(s.taxonomy(Some(0)).base_revision.is_none());
    let mut client = Client::new(&s);
    let redundant = ontology("SubClassOf(:A :C)");
    require_local(s.add(&redundant).expect("redundant"));
    let r = s.last_receipt().expect("receipt");
    assert_eq!((r.reclassified, r.changed), (1, 0));
    assert!(r.batch_conversion);
    client.replay(&s);
    require_local(s.add(&redundant).expect("no-op"));
    assert_eq!(s.last_receipt().expect("receipt").reclassified, 0);
    client.replay(&s);
    for base in [1, 3, 99] {
        let full = s.taxonomy(Some(base));
        assert_eq!(full.base_revision, None);
        assert_eq!(full.rows.len(), client.rows.len());
    }
    let declaration = ontology("Declaration(Class(:AA))");
    require_local(s.add(&declaration).expect("add declaration"));
    client.replay(&s);
    require_local(s.apply(&Onto::new(), &declaration).expect("retire"));
    client.replay(&s);
    assert_eq!(s.last_receipt().expect("receipt").changed, 0);
    let edge = ontology("SubClassOf(:B :C)");
    require_local(s.apply(&Onto::new(), &edge).expect("remove"));
    client.replay(&s);
    assert!(s.result.is_subclass("urn:session:A", "urn:session:C"));
}

#[test]
fn replay_global_flags_and_unsatisfiable_rows() {
    let mut s = base();
    let mut client = Client::new(&s);
    for text in [
        "DisjointClasses(:A :C)",
        "EquivalentClasses(:A :B)",
        "Declaration(DataProperty(:dp)) DataPropertyRange(:dp xsd:date)",
        "SubClassOf(owl:Thing owl:Nothing)",
    ] {
        let edit = ontology(text);
        s.add(&edit).expect("add");
        client.replay(&s);
        s.apply(&Onto::new(), &edit).expect("remove");
        client.replay(&s);
    }
}
