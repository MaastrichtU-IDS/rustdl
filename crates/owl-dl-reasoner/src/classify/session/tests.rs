use super::*;
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use std::io::BufReader;

impl ElSession {
    // Test-only differential switch. Compare by IRI, never by the two
    // classifiers' potentially different report positions.
    pub(super) fn assert_fresh(&self) {
        let now=std::time::Instant::now();let fresh = crate::classify(&self.source).expect("fresh");
        eprintln!("fresh {:?}",now.elapsed());let got = self.classification();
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

#[test]
#[ignore]
fn go_replay(){
 use horned_owl::model::Kinded;
 use std::time::Instant;
 let parse=|path:&str| -> Onto { read(&mut BufReader::new(std::fs::File::open(path).unwrap()),ParserConfiguration::default()).unwrap().0 };
 let old=parse("../../../m32026-06-19.ofn"); let new=parse("../../../m32026-08-05.ofn");
 let diff=|a:&Onto,b:&Onto| {
  let mut d=Onto::new();for ax in a {if !b.i().contains(ax){d.insert(ax.clone());}}d
 };
 let relevant=|ax:&horned_owl::model::AnnotatedComponent<RcStr>| !matches!(ax.component,Component::AnnotationAssertion(_)|Component::OntologyAnnotation(_)|Component::OntologyID(_));
 let project=|a:&Onto,b:&Onto| {
  let mut d=Onto::new();for ax in a {if relevant(ax)&& !b.i().contains(ax){d.insert(ax.clone());}}d
 };
 for i in 0..3 {
 let t=Instant::now();
 let plus=project(&new,&old);let minus=project(&old,&new);
 eprintln!("projected {:?} add {} remove {}",t.elapsed(),plus.iter().count(),minus.iter().count());
 let t=Instant::now();
 let allplus=diff(&new,&old);let allminus=diff(&old,&new);
 eprintln!("diff {:?} add {} remove {}",t.elapsed(),allplus.iter().count(),allminus.iter().count());
 for (a,b) in [(&allplus,&plus),(&allminus,&minus)] {assert!(a.iter().filter(|ax|relevant(ax)).all(|ax|b.i().contains(ax)));assert!(b.iter().all(|ax|a.i().contains(ax)));}
 }
 let plus=project(&new,&old);let minus=project(&old,&new);
 let mut other=new;
 for d in [&plus,&minus]{
 let mut cnt=std::collections::BTreeMap::new();
 for a in d{*cnt.entry(format!("{:?}",a.component.kind())).or_insert(0)+=1;}
 eprintln!("kinds {cnt:?}");
 }
 let mut s=ElSession::new(old).unwrap();
 for turn in 0..6{
 let (add,del)=if turn%2==0{(&plus,&minus)}else{(&minus,&plus)};
 let t=Instant::now();
 let ix=s.index.as_mut().unwrap();
 assert!(!ix.requires_full_conversion);
 let mut gone=HashSet::new();
 for ax in del{
 assert!(s.source.i().contains(ax));
 ix.remove_go(&ax.component);
 if let Component::DeclareClass(d)=&ax.component {gone.insert(d.0.0.to_string());}
 }
 let mut batch=Onto::new();
 for ax in add{
 assert!(other.i().contains(ax));
 if crate::justify::is_logical(&ax.component)||matches!(ax.component,Component::DeclareClass(_)){
 assert!(allowed(&ax.component)); batch.insert(ax.clone());
 ix.add(&ax.component);ix.mark_go(&ax.component);
 }}
 let first=ix.len();
 let part=convert_ontology(&batch).unwrap();eligible(&part).unwrap();
 let prep=t.elapsed();
 let outcome=update_rows(ix,&mut s.result,first,&part,true).unwrap();
 let update=t.elapsed();
 if !gone.is_empty(){
 let r=&mut s.result;
 let mut map=Vec::new();let mut j=0;
 for name in &r.classes {if gone.contains(name){map.push(None)}else{map.push(Some(j));j+=1;}}
 let EntailmentMatrix::Sparse(rows)=&mut r.entailed else{panic!()};
 for i in (0..map.len()).rev(){if map[i].is_none(){rows.remove(i);ix.signatures.remove(i);r.classes.remove(i);}}
 for row in rows {for v in row {*v=map[*v as usize].unwrap() as u32;}}
 r.unsatisfiable_idxs=r.unsatisfiable_idxs.iter().filter_map(|&i|map[i]).collect();
 r.index=r.classes.iter().enumerate().map(|(i,c)|(c.clone(),i)).collect();
 r.direct_index.take();
 }
 let total=t.elapsed();
 eprintln!("{turn} {outcome:?} prep {prep:?} update {update:?} total {total:?} gone {} classes {}",gone.len(),s.result.classes.len());
 std::mem::swap(&mut s.source,&mut other);
 s.assert_fresh();
 }
}
