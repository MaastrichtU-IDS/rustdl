use super::*;
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use std::io::BufReader;

impl ElSession {
    // Test-only differential switch. Compare by IRI, never by the two
    // classifiers' potentially different report positions.
    pub(super) fn assert_fresh(&self) {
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
    assert!(s.apply(&deep, &ontology("SubClassOf(:A :B)")).is_err());
    s.assert_fresh();
    assert!(s.result.is_subclass("urn:session:A", "urn:session:B"));
    assert!(matches!(
        s.add(&ontology("SubClassOf(:Leaf :A)")).expect("next edit"),
        Update::Local { .. }
    ));
    let before = s.source.clone();
    assert!(s.replace(deep).is_err());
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
    for (dest, plus, minus) in [(&to, &add, &del), (&from, &del, &add)] {
        let now = std::time::Instant::now();
        let update = s.apply(plus, minus).expect("apply");
        eprintln!("apply {:?} {update:?}", now.elapsed());
        assert!(s.source.i() == dest.i());
        s.assert_fresh();
    }
    for dest in [to, from] {
        let now = std::time::Instant::now();
        let update = s.replace(dest).expect("replace");
        eprintln!("replace {:?} {update:?}", now.elapsed());
        s.assert_fresh();
    }
}

fn mixed(mut source: Onto) {
    let mut s = ElSession::new(source.clone()).expect("session");
    assert!(s.index.is_some(), "expected clean EL base");
    s.check_fresh = true;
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
fn snapshot_tracks_metadata_types_and_rebuilds_on_role_removal() {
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
    s.add(&role).expect("add role");
    assert_eq!(
        s.apply(&Onto::new(), &role).expect("remove role"),
        Update::Fresh(Rebuild::Removal)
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
    let eq = ontology("EquivalentClasses(:D :E)");
    s.add(&eq).expect("new equivalence");
    assert_eq!(
        s.apply(&Onto::new(), &eq).expect("remove equivalence"),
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
#[ignore]
fn churn() {
    for mode in ["metadata", "logical", "cycle"] {
        let mut s=base();
        let static_source=s.source.clone();
        let mut last=Onto::new();
        let mut peak=[0;4];let mut fresh=0;let mut compact=0;
        let mut old=s.index.as_ref().unwrap().sizes();
        eprintln!("{mode} initial {old:?}");
        for step in 0..10000 {
            let name=if mode=="cycle"{step%2}else{step};
            let delta=if mode=="metadata" { ontology(&format!(r#"AnnotationAssertion(:prop{name} :A "foo")"#)) } else {ontology(&format!("SubClassOf(:Leaf{name} :B)"))};
            let u=if mode=="metadata"{let mut next=static_source.clone();edit_source(&mut next,&delta,&Onto::new());s.replace(next)}else{s.apply(&delta,&last)}.unwrap();
            if matches!(u,Update::Fresh(_)){fresh+=1;}
            let size=s.index.as_ref().unwrap().sizes();
            if size[1]<old[1]||size[2]<old[2]{compact+=1;}
            for i in 0..4{peak[i]=peak[i].max(size[i]);}
            old=size;last=delta;
        }
        eprintln!("{mode} peak {peak:?} end {old:?} fresh {fresh} drops {compact}");
    }
}

fn extended(mut source: Onto) {
    let rules=[
        ("equiv","EquivalentClasses(:E :F)","SubClassOf(:A :F)"),
        ("and","SubClassOf(ObjectIntersectionOf(:B :C) :D)","SubClassOf(:A :B) SubClassOf(:A :C)"),
        ("some","SubClassOf(ObjectSomeValuesFrom(:r :B) :R)","SubClassOf(:A ObjectSomeValuesFrom(:r :B))"),
        ("disjoint","DisjointClasses(:B :C :K)","SubClassOf(:A :K)"),
        ("complex","EquivalentClasses(:H ObjectIntersectionOf(:F ObjectSomeValuesFrom(:r :B)))",""),
        ("incl","SubObjectPropertyOf(:r :s)","SubClassOf(ObjectSomeValuesFrom(:s :B) :Y)"),
        ("trans","TransitiveObjectProperty(:r)","SubClassOf(:B ObjectSomeValuesFrom(:r :J)) SubClassOf(ObjectSomeValuesFrom(:r :J) :Z)"),
        ("chain","SubObjectPropertyOf(ObjectPropertyChain(:r :r) :t)","SubClassOf(ObjectSomeValuesFrom(:t :J) :W)"),
    ];
    let empty=Onto::new();
    for (_,r,support) in rules {edit_source(&mut source,&ontology(&format!("{r} {support}")),&empty);}
    let mut s=ElSession::new(source.clone()).unwrap();
    assert!(s.index.is_some(),"expected clean EL base");
    s.check_fresh=true;
    for (name,r,_) in rules {
        let d=ontology(r);
        edit_source(&mut source,&empty,&d);
        let u=s.apply(&empty,&d).unwrap();
        eprintln!("delete {name} {u:?}");
        edit_source(&mut source,&d,&empty);
        s.replace(source.clone()).unwrap();
    }
}
#[test]
#[ignore]
fn extended_corpus(){extended(corpus());}

#[test]
fn semantics_3c(){
 for (rule,support,sup) in [
 ("EquivalentClasses(:E :F)","SubClassOf(:A :F)","E"),
 ("SubClassOf(ObjectIntersectionOf(:B :C) :D)","SubClassOf(:A :B) SubClassOf(:A :C)","D"),
 ("SubClassOf(ObjectSomeValuesFrom(:r :B) :D)","SubClassOf(:A ObjectSomeValuesFrom(:r :B))","D"),
 ("EquivalentClasses(:H ObjectIntersectionOf(:F ObjectSomeValuesFrom(:r :B)))","SubClassOf(:A :F) SubClassOf(:A ObjectSomeValuesFrom(:r :B))","H"),
 ("SubObjectPropertyOf(:r :s)","SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(ObjectSomeValuesFrom(:s :B) :D)","D"),
 ("TransitiveObjectProperty(:r)","SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B ObjectSomeValuesFrom(:r :J)) SubClassOf(ObjectSomeValuesFrom(:r :J) :D)","D"),
 ("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)","SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B ObjectSomeValuesFrom(:s :J)) SubClassOf(ObjectSomeValuesFrom(:t :J) :D)","D"),
 ] {
 let filler=(0..35).map(|i|format!("SubClassOf(:p{i} :q{i})")).collect::<Vec<_>>().join(" ");
 let mut s=ElSession::new(ontology(&format!("Declaration(Class(:{sup})) {rule} {support} {filler}"))).unwrap();
 s.check_fresh=true;
 let iri=format!("urn:session:{sup}");
 assert!(s.result.is_subclass("urn:session:A",&iri),"{rule}");
 let u=s.apply(&Onto::new(),&ontology(rule)).unwrap();
 assert!(matches!(u,Update::Local{..}),"{rule} {u:?}");
 assert!(!s.result.is_subclass("urn:session:A",&iri),"{rule}");
 }
 let mut s=base();
 let d=ontology("DisjointClasses(:B :C)");
 s.add(&d).unwrap();
 assert!(s.result.unsatisfiable_classes().len()>=2);
 let u=s.apply(&Onto::new(),&d).unwrap();
 assert!(matches!(u,Update::Local{..}));
 assert!(s.result.unsatisfiable_classes().is_empty());
}

#[test]
#[ignore]
fn go_repack_cost(){
    let mut s=ElSession::new(corpus()).unwrap();
    let mut old=Onto::new();
    let mut tms=Vec::new();
    for step in 0..6{
        let d=ontology(&format!("SubClassOf(:Leaf{step} <http://purl.obolibrary.org/obo/GO_0000001>)"));
        let i=s.index.as_mut().unwrap();
        if step%2==1{i.limit=0;}
        let now=std::time::Instant::now();
        let u=s.apply(&d,&old).unwrap();
        tms.push((u,now.elapsed()));
        assert!(s.index.as_ref().unwrap().limit>0);
        s.assert_fresh();
        old=d;
    }
    eprintln!("times {tms:?}");
}

#[test]
#[ignore]
fn multi_churn(){
    let mut s=base();
    let mut last=Onto::new();
    let mut state=777_u64;
    let mut local=0;
    for step in 0..10000 {
        state=state.wrapping_mul(6364136223846793005).wrapping_add(1);
        let c=format!(":D{step}");
        let d=ontology(&match (state>>32)%5 {
          0=>format!("EquivalentClasses({c} :B)"),
          1=>format!("DisjointClasses(:B :C {c})"),
          2=>format!("SubClassOf(ObjectIntersectionOf(:A :B) {c})"),
          3=>format!("SubClassOf(ObjectSomeValuesFrom(:r :B) {c})"),
          _=>format!("EquivalentClasses({c} ObjectIntersectionOf(:B :C))"),
        });
        let u=s.apply(&d,&last).unwrap();if matches!(u,Update::Local{..}){local+=1;}
        last=d;
        if let Some(ix)=s.index.as_ref() {ix.check_links();}
    }
    eprintln!("multi local {local} of 10000");
}
#[test]
#[ignore]
fn native_corpus(){
    let source=corpus();
    let mut s=ElSession::new(source.clone()).unwrap();
    assert!(s.index.is_some(),"expected clean EL base");
    s.check_fresh=true;
    let mut bins=std::collections::BTreeMap::new();
    for a in &source {
      let name=match &a.component {
        Component::EquivalentClasses(_)=>"eq",
        Component::DisjointClasses(_)=>"dis",
        Component::SubClassOf(a) if !matches!(&a.sub,Ce::Class(_))=>"lhs",
        Component::TransitiveObjectProperty(_)=>"trans",
        Component::SubObjectPropertyOf(a)=>if matches!(a.sub,horned_owl::model::SubObjectPropertyExpression::ObjectPropertyChain(_)){"chain"}else{"incl"},
        _=>continue
      };
      bins.entry(name).or_insert(Vec::new()).push(a.clone());
    }
    for (name,mut group) in bins {
      group.sort_unstable();
      for ax in group.into_iter().take(3){
         let mut del=Onto::new();del.insert(ax);
         let u=s.apply(&Onto::new(),&del).unwrap();
         eprintln!("native {name} {u:?}");
         if let Some(ix)=s.index.as_ref(){ix.check_links();}
         let v=s.replace(source.clone()).unwrap();
         eprintln!("restore {name} {v:?}");
         if let Some(ix)=s.index.as_ref(){ix.check_links();}
      }
    }
}
